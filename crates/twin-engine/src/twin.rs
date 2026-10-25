//! The digital twin: machine + environment + physics + faults, stepped in
//! sub-steps so the physical world and the firmware stay synchronised.

use crate::environment::{EnvUpdate, Environment};
use crate::faults::{FaultInjector, FaultSpec};
use crate::power::{PowerModel, PowerSample};
use crate::recorder::Recorder;
use crate::thermal::ThermalModel;
use serde::{Deserialize, Serialize};
use serde_json::json;
use twin_core::devices::inputs;
use twin_core::periph::rcc::ResetCause;
use twin_core::rng::Rng;
use twin_core::{BoardConfig, FirmwareImage, Machine, StopReason};

pub const PS_PER_MS: u64 = 1_000_000_000;

/// Board-level stimulus (user interaction or scenario step).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Stimulus {
    Button {
        id: String,
        pressed: bool,
    },
    /// Press and release after `ms`.
    Press {
        id: String,
        ms: f64,
    },
    /// Potentiometer wiper position 0..1 (fraction of VDD).
    Pot {
        id: String,
        position: f64,
    },
    UartSend {
        #[serde(default)]
        console: Option<String>,
        text: String,
    },
    Env(EnvUpdate),
    Reset,
}

#[derive(Clone, Debug)]
pub struct TwinOptions {
    pub seed: u64,
    /// Physics/firmware synchronisation step.
    pub substep_ps: u64,
}

impl Default for TwinOptions {
    fn default() -> Self {
        TwinOptions { seed: 1, substep_ps: PS_PER_MS / 2 }
    }
}

pub struct Twin {
    pub machine: Machine,
    pub board: BoardConfig,
    pub env: Environment,
    pub power: PowerModel,
    pub thermal: ThermalModel,
    pub faults: FaultInjector,
    pub recorder: Recorder,
    pub firmware_name: Option<String>,
    pub firmware_hash: Option<String>,
    pub last_power: PowerSample,
    pub opts: TwinOptions,
    rng: Rng,
    stimuli: Vec<(u64, Stimulus)>,
}

/// FNV-1a 64-bit, used to fingerprint firmware images in snapshots.
pub fn fnv1a64(data: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in data {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

impl Twin {
    pub fn new(board: BoardConfig, opts: TwinOptions) -> Twin {
        let machine = Machine::new(&board, opts.seed);
        let mut env = Environment { vdd: board.board.vdd, ..Default::default() };
        for p in &board.pots {
            env.pots.insert(p.id.clone(), (p.initial_volts / board.board.vdd).clamp(0.0, 1.0));
        }
        let thermal = ThermalModel::new(&board.thermal, env.ambient_c);
        let mut t = Twin {
            machine,
            board,
            env,
            power: PowerModel::default(),
            thermal,
            faults: FaultInjector::default(),
            recorder: Recorder::default(),
            firmware_name: None,
            firmware_hash: None,
            last_power: PowerSample::default(),
            rng: Rng::new(opts.seed ^ 0x005E_ED0F_E11F),
            opts,
            stimuli: Vec::new(),
        };
        t.drive_inputs();
        t
    }

    pub fn load_firmware(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let img = FirmwareImage::parse(bytes, 0x0800_0000).map_err(|e| e.to_string())?;
        self.machine.load(img)?;
        self.firmware_name = Some(name.to_string());
        self.firmware_hash = Some(fnv1a64(bytes));
        self.power.reset_counters(&self.machine);
        self.drive_inputs();
        Ok(())
    }

    pub fn time_ps(&self) -> u64 {
        self.machine.time_ps()
    }

    /// Put the thermal network in equilibrium with the current ambient
    /// (board soaked at temperature before the run starts).
    pub fn soak(&mut self) {
        self.thermal.junction_c = self.env.ambient_c;
        self.thermal.board_c = self.env.ambient_c;
        self.drive_inputs();
    }

    /// Schedule a stimulus at absolute simulated time.
    pub fn schedule(&mut self, at_ps: u64, s: Stimulus) {
        self.stimuli.push((at_ps, s));
        self.stimuli.sort_by_key(|x| x.0);
    }

    pub fn inject(&mut self, spec: FaultSpec, duration_ms: Option<f64>) -> u64 {
        let now = self.time_ps();
        let id = self.faults.schedule(now, spec, duration_ms.map(|d| (d * PS_PER_MS as f64) as u64));
        self.service_events();
        id
    }

    pub fn clear_faults(&mut self) {
        let vdd = self.env.vdd;
        self.faults.clear(&mut self.machine, vdd);
        self.drive_inputs();
    }

    /// Apply a stimulus immediately.
    pub fn apply(&mut self, s: &Stimulus) {
        match s {
            Stimulus::Button { id, pressed } => {
                self.machine.soc.set_button(id, *pressed);
            }
            Stimulus::Press { id, ms } => {
                self.machine.soc.set_button(id, true);
                let at = self.time_ps() + (*ms * PS_PER_MS as f64) as u64;
                self.schedule(at, Stimulus::Button { id: id.clone(), pressed: false });
            }
            Stimulus::Pot { id, position } => {
                self.env.pots.insert(id.clone(), position.clamp(0.0, 1.0));
                self.drive_inputs();
            }
            Stimulus::UartSend { console, text } => {
                let id = console.clone().or_else(|| self.board.consoles.first().map(|c| c.id.clone()));
                if let Some(id) = id {
                    self.machine.soc.console_send(&id, text.as_bytes());
                }
            }
            Stimulus::Env(u) => {
                let vdd_before = self.env.vdd;
                self.env.apply(u);
                if (self.env.vdd - vdd_before).abs() > f64::EPSILON && self.faults.nominal_vdd.is_none() {
                    self.machine.set_vdd(self.env.vdd);
                }
                self.drive_inputs();
            }
            Stimulus::Reset => self.machine.reset(ResetCause::Pin),
        }
    }

    fn service_events(&mut self) {
        let now = self.time_ps();
        while self.stimuli.first().is_some_and(|s| s.0 <= now) {
            let (_, s) = self.stimuli.remove(0);
            self.apply(&s);
        }
        let vdd = self.env.vdd;
        self.faults.service(&mut self.machine, &mut self.rng, vdd);
    }

    /// Push the physical world into the device models.
    fn drive_inputs(&mut self) {
        let t_s = self.time_ps() as f64 / 1e12;
        let accel = self.env.acceleration(t_s, &mut self.rng);
        let board_c = self.thermal.board_c;
        let soc = &mut self.machine.soc;
        soc.die_temp_c = self.thermal.junction_c;
        let stuck = &self.faults.stuck;
        let is_stuck = |dev: &str, key: &str| stuck.iter().any(|(d, k, _)| d == dev && k == key);
        let ids: Vec<(String, String)> = soc
            .devices
            .spi
            .iter()
            .map(|s| (s.id.clone(), s.dev.kind().to_string()))
            .chain(soc.devices.i2c.iter().map(|s| (s.id.clone(), s.dev.kind().to_string())))
            .collect();
        for (id, _kind) in ids {
            if !is_stuck(&id, inputs::ACCEL_G) {
                soc.set_device_input(&id, inputs::ACCEL_G, &json!(accel));
            }
            if !is_stuck(&id, inputs::TEMPERATURE_C) {
                soc.set_device_input(&id, inputs::TEMPERATURE_C, &json!(board_c));
            }
        }
        let vdd = soc.vdd;
        let pots: Vec<(String, f64)> = self.env.pots.iter().map(|(k, v)| (k.clone(), *v)).collect();
        for (id, pos) in pots {
            soc.set_pot(&id, pos * vdd);
        }
    }

    /// Advance simulated time by `ps`, returning early on a debug stop.
    pub fn advance(&mut self, ps: u64) -> StopReason {
        let target = self.time_ps() + ps;
        loop {
            let now = self.time_ps();
            if now >= target {
                return StopReason::Budget;
            }
            self.service_events();
            let mut end = (now + self.opts.substep_ps).min(target);
            if let Some(t) = self.faults.next_due() {
                end = end.min(t.max(now + 1));
            }
            if let Some((t, _)) = self.stimuli.first() {
                end = end.min((*t).max(now + 1));
            }
            self.drive_inputs();
            let r = self.machine.run_for_ps(end - now);
            self.after_slice(now);
            if r != StopReason::Budget {
                return r;
            }
        }
    }

    /// Single-step one instruction (debugger), keeping physics consistent.
    pub fn step_instruction(&mut self) -> StopReason {
        let before = self.time_ps();
        let r = self.machine.step();
        self.after_slice(before);
        r
    }

    fn after_slice(&mut self, start_ps: u64) {
        let now = self.time_ps();
        let dt_ps = now.saturating_sub(start_ps);
        let dt_s = dt_ps as f64 / 1e12;
        let sample = self.power.sample(&self.machine, self.thermal.junction_c, self.board.power.quiescent_ma, dt_s);
        if dt_s > 0.0 {
            let watts = PowerModel::mcu_watts(&sample, self.machine.soc.vdd);
            self.thermal.step(watts, self.env.ambient_c, dt_s);
            self.recorder.record_power(sample.clone(), dt_ps);
        }
        self.last_power = sample;
        let soc = &mut self.machine.soc;
        let mut itm = std::mem::take(&mut soc.scs.itm_out);
        self.recorder.collect(&mut soc.trace, &mut itm);
    }

    pub fn avg_current_ma(&self) -> f64 {
        self.power.totals.avg_ma(self.machine.soc.vdd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stimulus_json_shapes() {
        let s: Stimulus = serde_json::from_str(r#"{"type":"press","id":"B1","ms":50}"#).unwrap();
        assert_eq!(s, Stimulus::Press { id: "B1".into(), ms: 50.0 });
        let s: Stimulus = serde_json::from_str(r#"{"type":"env","ambient_c":60}"#).unwrap();
        assert_eq!(s, Stimulus::Env(EnvUpdate { ambient_c: Some(60.0), ..Default::default() }));
        assert_eq!(fnv1a64(b"a"), "af63dc4c8601ec8c");
    }

    #[test]
    fn twin_without_firmware_advances_and_heats_nothing() {
        let mut t = Twin::new(BoardConfig::default_board(), TwinOptions::default());
        // Empty flash: the core faults immediately and locks up; time still advances.
        t.advance(5 * PS_PER_MS);
        assert!(t.time_ps() >= 5 * PS_PER_MS);
        assert!(t.thermal.junction_c >= 25.0);
    }
}
