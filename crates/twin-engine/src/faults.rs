//! Fault-injection suite. Faults are applied at a simulated time and, when
//! they have a duration, reverted automatically.

use serde::{Deserialize, Serialize};
use twin_core::Machine;
use twin_core::devices::DeviceFault;
use twin_core::periph::rcc::ResetCause;
use twin_core::rng::Rng;
use twin_core::soc::{LineFault, SRAM_BASE};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "target", rename_all = "snake_case")]
pub enum BitFlipTarget {
    /// A specific memory or register bit.
    Address { addr: u32, bit: u8 },
    /// A bit inside a firmware variable, resolved through the ELF symbol table.
    Symbol {
        name: String,
        #[serde(default)]
        offset: u32,
        bit: u8,
    },
    /// A random bit in the firmware's static RAM (.data/.bss), or all SRAM if unknown.
    RandomRam,
    /// A random bit in the loaded flash image.
    RandomFlash,
    /// A core register (r0..r15).
    CoreRegister { reg: u8, bit: u8 },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FaultSpec {
    /// Single-event upset.
    BitFlip(BitFlipTarget),
    /// Supply dip to `vdd` volts (below the BOR threshold resets the MCU).
    Brownout { vdd: f64 },
    /// Impairments on the line between a USART and its far end.
    UartNoise { usart: u8, drop_prob: f64, bitflip_prob: f64 },
    /// Device-level fault (disconnect / stuck data).
    Device { device: String, fault: DeviceFault },
    /// Freeze a sensor's physical input at a value.
    SensorStuck { device: String, key: String, value: serde_json::Value },
    /// HSE crystal frequency error in ppm (affects every derived clock).
    ClockDrift { ppm: f64 },
    /// LSI oscillator frequency (IWDG timing), Hz.
    LsiFrequency { hz: u64 },
    /// Spurious interrupt: pend IRQn.
    SpuriousIrq { irq: u16 },
    /// NRST pulse.
    ResetPin,
    /// Degrade the telemetry link between twin and Studio clients.
    LinkDegradation { latency_ms: f64, jitter_ms: f64, drop_prob: f64 },
}

impl FaultSpec {
    pub fn label(&self) -> String {
        match self {
            FaultSpec::BitFlip(t) => match t {
                BitFlipTarget::Address { addr, bit } => format!("bit-flip 0x{addr:08x}[{bit}]"),
                BitFlipTarget::Symbol { name, offset, bit } => format!("bit-flip {name}+{offset}[{bit}]"),
                BitFlipTarget::RandomRam => "bit-flip (random RAM)".into(),
                BitFlipTarget::RandomFlash => "bit-flip (random flash)".into(),
                BitFlipTarget::CoreRegister { reg, bit } => format!("bit-flip r{reg}[{bit}]"),
            },
            FaultSpec::Brownout { vdd } => format!("brown-out to {vdd:.2} V"),
            FaultSpec::UartNoise { usart, drop_prob, bitflip_prob } => {
                format!("USART{usart} line noise (drop {:.0}%, flip {:.0}%)", drop_prob * 100.0, bitflip_prob * 100.0)
            }
            FaultSpec::Device { device, fault } => format!("{device}: {fault:?}"),
            FaultSpec::SensorStuck { device, key, value } => format!("{device}.{key} stuck at {value}"),
            FaultSpec::ClockDrift { ppm } => format!("HSE drift {ppm:+.0} ppm"),
            FaultSpec::LsiFrequency { hz } => format!("LSI at {hz} Hz"),
            FaultSpec::SpuriousIrq { irq } => format!("spurious IRQ{irq}"),
            FaultSpec::ResetPin => "NRST pulse".into(),
            FaultSpec::LinkDegradation { latency_ms, jitter_ms, drop_prob } => {
                format!("link latency {latency_ms} ms ±{jitter_ms} ms, drop {:.0}%", drop_prob * 100.0)
            }
        }
    }

    /// Whether the fault has a persistent effect that can be reverted.
    pub fn is_sustained(&self) -> bool {
        !matches!(self, FaultSpec::BitFlip(_) | FaultSpec::SpuriousIrq { .. } | FaultSpec::ResetPin)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ActiveFault {
    pub id: u64,
    pub spec: FaultSpec,
    pub since_ps: u64,
    pub until_ps: Option<u64>,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct FaultRecord {
    pub id: u64,
    pub t_ps: u64,
    pub label: String,
    pub detail: String,
    pub reverted_ps: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct LinkState {
    pub latency_ms: f64,
    pub jitter_ms: f64,
    pub drop_prob: f64,
}

/// Sensor inputs frozen by `SensorStuck`, consulted when driving device inputs.
pub type StuckInputs = Vec<(String, String, serde_json::Value)>;

#[derive(Default)]
pub struct FaultInjector {
    next_id: u64,
    pending: Vec<(u64, u64, FaultSpec, Option<u64>)>,
    pub active: Vec<ActiveFault>,
    pub history: Vec<FaultRecord>,
    pub stuck: StuckInputs,
    pub link: LinkState,
    /// VDD requested by the environment, restored after a brown-out.
    pub nominal_vdd: Option<f64>,
}

impl FaultInjector {
    /// Schedule `spec` at `at_ps`, lasting `duration_ps` (sustained faults only).
    pub fn schedule(&mut self, at_ps: u64, spec: FaultSpec, duration_ps: Option<u64>) -> u64 {
        self.next_id += 1;
        self.pending.push((self.next_id, at_ps, spec, duration_ps));
        self.pending.sort_by_key(|p| p.1);
        self.next_id
    }

    pub fn next_due(&self) -> Option<u64> {
        let p = self.pending.first().map(|p| p.1);
        let a = self.active.iter().filter_map(|a| a.until_ps).min();
        [p, a].into_iter().flatten().min()
    }

    /// Apply due faults and revert expired ones.
    pub fn service(&mut self, m: &mut Machine, rng: &mut Rng, env_vdd: f64) {
        let now = m.time_ps();
        let expired: Vec<ActiveFault> = {
            let (done, keep): (Vec<_>, Vec<_>) = self.active.drain(..).partition(|a| a.until_ps.is_some_and(|u| u <= now));
            self.active = keep;
            done
        };
        for a in expired {
            self.revert(m, &a, env_vdd);
            if let Some(h) = self.history.iter_mut().find(|h| h.id == a.id) {
                h.reverted_ps = Some(now);
            }
        }
        while self.pending.first().is_some_and(|p| p.1 <= now) {
            let (id, _, spec, dur) = self.pending.remove(0);
            let detail = self.apply(m, rng, &spec);
            self.history.push(FaultRecord { id, t_ps: now, label: spec.label(), detail: detail.clone(), reverted_ps: None });
            if spec.is_sustained() {
                // Replacing a fault of the same kind/target cancels the earlier one.
                self.active.retain(|a| !same_slot(&a.spec, &spec));
                self.active.push(ActiveFault { id, spec, since_ps: now, until_ps: dur.map(|d| now + d), detail });
            }
        }
    }

    fn apply(&mut self, m: &mut Machine, rng: &mut Rng, spec: &FaultSpec) -> String {
        match spec {
            FaultSpec::BitFlip(target) => match bitflip(m, rng, target) {
                Ok(s) => s,
                Err(e) => format!("not applied: {e}"),
            },
            FaultSpec::Brownout { vdd } => {
                self.nominal_vdd.get_or_insert(m.soc.vdd);
                m.set_vdd(*vdd);
                format!("VDD {:.2} V (BOR {:.2} V)", vdd, m.bor_threshold_v)
            }
            FaultSpec::UartNoise { usart, drop_prob, bitflip_prob } => match twin_core::soc::map::usart_index(*usart) {
                Some(i) => {
                    m.soc.line_faults[i] = LineFault { drop_prob: *drop_prob, bitflip_prob: *bitflip_prob };
                    "line impaired".into()
                }
                None => format!("USART{usart} not modelled"),
            },
            FaultSpec::Device { device, fault } => {
                if m.soc.set_device_fault(device, *fault) {
                    "device fault set".into()
                } else {
                    format!("unknown device {device}")
                }
            }
            FaultSpec::SensorStuck { device, key, value } => {
                self.stuck.retain(|(d, k, _)| !(d == device && k == key));
                self.stuck.push((device.clone(), key.clone(), value.clone()));
                m.soc.set_device_input(device, key, value);
                "input frozen".into()
            }
            FaultSpec::ClockDrift { ppm } => {
                m.soc.set_hse_ppm(*ppm);
                format!("HSE = {} Hz", m.soc.rcc.hse_hz)
            }
            FaultSpec::LsiFrequency { hz } => {
                m.soc.iwdg.lsi_hz = (*hz).max(1000);
                m.soc.mark_dirty();
                format!("LSI = {hz} Hz")
            }
            FaultSpec::SpuriousIrq { irq } => {
                m.soc.scs.pend_irq(*irq as usize);
                format!("IRQ{irq} pended")
            }
            FaultSpec::ResetPin => {
                m.reset(ResetCause::Pin);
                "pin reset".into()
            }
            FaultSpec::LinkDegradation { latency_ms, jitter_ms, drop_prob } => {
                self.link = LinkState { latency_ms: *latency_ms, jitter_ms: *jitter_ms, drop_prob: *drop_prob };
                "link degraded".into()
            }
        }
    }

    fn revert(&mut self, m: &mut Machine, a: &ActiveFault, env_vdd: f64) {
        match &a.spec {
            FaultSpec::Brownout { .. } => {
                let v = self.nominal_vdd.take().unwrap_or(env_vdd);
                m.set_vdd(v);
            }
            FaultSpec::UartNoise { usart, .. } => {
                if let Some(i) = twin_core::soc::map::usart_index(*usart) {
                    m.soc.line_faults[i] = LineFault::default();
                }
            }
            FaultSpec::Device { device, .. } => {
                m.soc.set_device_fault(device, DeviceFault::None);
            }
            FaultSpec::SensorStuck { device, key, .. } => {
                self.stuck.retain(|(d, k, _)| !(d == device && k == key));
            }
            FaultSpec::ClockDrift { .. } => m.soc.set_hse_ppm(0.0),
            FaultSpec::LsiFrequency { .. } => {
                m.soc.iwdg.lsi_hz = m.soc.board.board.lsi_hz;
                m.soc.mark_dirty();
            }
            FaultSpec::LinkDegradation { .. } => self.link = LinkState::default(),
            _ => {}
        }
    }

    /// Revert every active fault and drop pending ones.
    pub fn clear(&mut self, m: &mut Machine, env_vdd: f64) {
        let now = m.time_ps();
        let active = std::mem::take(&mut self.active);
        for a in active {
            self.revert(m, &a, env_vdd);
            if let Some(h) = self.history.iter_mut().find(|h| h.id == a.id) {
                h.reverted_ps = Some(now);
            }
        }
        self.pending.clear();
    }
}

fn same_slot(a: &FaultSpec, b: &FaultSpec) -> bool {
    match (a, b) {
        (FaultSpec::UartNoise { usart: x, .. }, FaultSpec::UartNoise { usart: y, .. }) => x == y,
        (FaultSpec::Device { device: x, .. }, FaultSpec::Device { device: y, .. }) => x == y,
        (FaultSpec::SensorStuck { device: x, key: kx, .. }, FaultSpec::SensorStuck { device: y, key: ky, .. }) => x == y && kx == ky,
        _ => std::mem::discriminant(a) == std::mem::discriminant(b),
    }
}

fn bitflip(m: &mut Machine, rng: &mut Rng, target: &BitFlipTarget) -> Result<String, String> {
    match *target {
        BitFlipTarget::Address { addr, bit } => {
            let (old, new) = m.flip_bit(addr, bit)?;
            let sym = m.image.as_ref().and_then(|i| {
                i.symbols
                    .iter()
                    .find(|s| !s.is_func && addr >= s.addr && addr < s.addr + s.size.max(1))
                    .map(|s| format!(" ({}+{})", s.name, addr - s.addr))
            });
            Ok(format!("0x{addr:08x}{}: 0x{old:08x} → 0x{new:08x}", sym.unwrap_or_default()))
        }
        BitFlipTarget::Symbol { ref name, offset, bit } => {
            let sym = m.image.as_ref().and_then(|i| i.symbol(name)).ok_or_else(|| format!("symbol '{name}' not found in firmware"))?;
            if offset >= sym.size.max(1) {
                return Err(format!("offset {offset} outside '{name}' ({} bytes)", sym.size));
            }
            let addr = sym.addr + offset;
            bitflip(m, rng, &BitFlipTarget::Address { addr, bit })
        }
        BitFlipTarget::RandomRam => {
            // Prefer the firmware's static data so the upset hits live state.
            let (lo, hi) = m
                .image
                .as_ref()
                .and_then(|img| {
                    let ram: Vec<_> =
                        img.usage.sections.iter().filter(|(n, a, _)| (n == ".data" || n == ".bss") && *a >= SRAM_BASE).collect();
                    let lo = ram.iter().map(|s| s.1).min()?;
                    let hi = ram.iter().map(|s| s.1 + s.2).max()?;
                    Some((lo, hi))
                })
                .unwrap_or((SRAM_BASE, SRAM_BASE + twin_core::soc::SRAM_SIZE as u32));
            let addr = lo + rng.below((hi - lo) as u64) as u32;
            let bit = rng.below(8) as u8;
            bitflip(m, rng, &BitFlipTarget::Address { addr, bit })
        }
        BitFlipTarget::RandomFlash => {
            let len = m.image.as_ref().map(|i| i.usage.flash).unwrap_or(4096).max(4);
            let addr = 0x0800_0000 + rng.below(len as u64) as u32;
            let bit = rng.below(8) as u8;
            bitflip(m, rng, &BitFlipTarget::Address { addr, bit })
        }
        BitFlipTarget::CoreRegister { reg, bit } => {
            let r = reg as usize & 15;
            let old = m.cpu.reg(r);
            let new = old ^ (1 << (bit & 31));
            m.cpu.set_reg(r, new);
            Ok(format!("r{r}: 0x{old:08x} → 0x{new:08x}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specs_roundtrip_json() {
        let specs = vec![
            FaultSpec::BitFlip(BitFlipTarget::Address { addr: 0x2000_0000, bit: 3 }),
            FaultSpec::Brownout { vdd: 1.7 },
            FaultSpec::Device { device: "U4".into(), fault: DeviceFault::Disconnected },
            FaultSpec::LinkDegradation { latency_ms: 50.0, jitter_ms: 10.0, drop_prob: 0.1 },
        ];
        for s in specs {
            let j = serde_json::to_string(&s).unwrap();
            let back: FaultSpec = serde_json::from_str(&j).unwrap();
            assert_eq!(back, s, "{j}");
        }
        let j = r#"{"type":"bit_flip","target":"random_ram"}"#;
        assert_eq!(serde_json::from_str::<FaultSpec>(j).unwrap(), FaultSpec::BitFlip(BitFlipTarget::RandomRam));
    }
}
