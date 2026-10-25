//! Cross-peripheral glue: register dispatch, the event scheduler, interrupt
//! lines, pin multiplexing and the electrical interface to board devices.

use super::map::*;
use super::*;
use crate::devices::{DeviceFault, I2cSlot};
use crate::periph::adc::{VREFINT_VOLTS, temp_sensor_volts};
use crate::periph::gpio::{PinMode, pin_name};
use crate::periph::i2c::{I2cEvent, I2cTarget};
use crate::periph::rcc::BusId;
use crate::periph::spi::SpiDone;
use crate::periph::timer::OutputChange;
use crate::periph::usart::{RxByte, RxDone, TxDone, resample_8n1};
use crate::trace::{BusEvent, PinEdge};

/// I2C bus as seen from a controller: routes transactions to board devices.
struct I2cBusView<'a> {
    slots: &'a mut [I2cSlot],
    num: u8,
    active: Option<usize>,
    pins_ok: bool,
}

impl I2cTarget for I2cBusView<'_> {
    fn start(&mut self, addr: u8, read: bool) -> bool {
        self.active = None;
        if !self.pins_ok {
            return false;
        }
        let idx = self.slots.iter().position(|s| s.i2c == self.num && s.address == addr && s.fault != DeviceFault::Disconnected);
        match idx {
            Some(i) => {
                self.active = Some(i);
                self.slots[i].dev.start(read)
            }
            None => false,
        }
    }

    fn write(&mut self, byte: u8) -> bool {
        match self.active {
            Some(i) => self.slots[i].dev.write(byte),
            None => false,
        }
    }

    fn read(&mut self) -> u8 {
        match self.active {
            Some(i) => {
                let v = self.slots[i].dev.read();
                match self.slots[i].fault {
                    DeviceFault::StuckData { value } => value,
                    _ => v,
                }
            }
            None => 0xFF,
        }
    }

    fn stop(&mut self) {
        if let Some(i) = self.active.take() {
            self.slots[i].dev.stop();
        }
    }
}

impl Soc {
    // ------------------------------------------------------------ register dispatch

    pub(super) fn periph_read(&mut self, addr: u32, side_effects: bool) -> Result<u32, BusError> {
        let (id, base) = decode_periph(addr).ok_or(BusError { addr })?;
        let off = addr - base;
        if let Some((bus, bit)) = clock_gate(id)
            && !self.rcc.enabled(bus, bit)
        {
            if side_effects {
                self.diag(
                    Severity::Warning,
                    &id.name(),
                    format!("read from {} while its clock is disabled (RCC enable bit {bit} on {bus:?}); returns 0", id.name()),
                );
            }
            return Ok(0);
        }
        let now = self.now;
        Ok(match id {
            PeriphId::Tim(n) => self.tim[n as usize - 1].read(off, now),
            PeriphId::Spi(n) => self.spi[n as usize - 1].read(off, side_effects),
            PeriphId::Usart(n) => self.usart[usart_index(n).unwrap()].read(off, side_effects),
            PeriphId::I2c(n) => self.i2c[n as usize - 1].read(off, side_effects, now),
            PeriphId::Adc => self.adc.read(off, side_effects),
            PeriphId::AdcCommon => self.adc.read_common(off),
            PeriphId::Gpio(p) => self.gpio[p as usize].read(off, side_effects),
            PeriphId::Rcc => self.rcc.read(off),
            PeriphId::FlashIf => self.flash_if.read(off),
            PeriphId::Pwr => self.pwr.read(off),
            PeriphId::Crc => self.crc.read(off),
            PeriphId::Iwdg => self.iwdg.read(off),
            PeriphId::Exti => self.exti.read(off),
            PeriphId::Syscfg => self.syscfg.read(off),
            PeriphId::Unmodeled(name) => {
                if side_effects {
                    self.note_unmodeled(name, addr);
                }
                0
            }
        })
    }

    fn note_unmodeled(&mut self, name: &str, addr: u32) {
        *self.unmodeled_hits.entry(name.to_string()).or_default() += 1;
        self.diag(
            Severity::Info,
            name,
            format!("access to unmodelled peripheral {name} (0x{addr:08x}): reads return 0, writes are ignored"),
        );
    }

    pub(super) fn mmio_write(&mut self, addr: u32, size: MemSize, value: u32) -> Result<(), BusError> {
        let word = addr & !3;
        let (id, base) = decode_periph(word).ok_or(BusError { addr })?;
        let off = word - base;
        if let Some((bus, bit)) = clock_gate(id)
            && !self.rcc.enabled(bus, bit)
        {
            self.diag(
                Severity::Warning,
                &id.name(),
                format!("write to {} while its clock is disabled (RCC enable bit {bit} on {bus:?}); ignored", id.name()),
            );
            return Ok(());
        }
        let shift = 8 * (addr & 3);
        let mask = size_mask(size) << shift;
        let val = value << shift;
        if let PeriphId::Gpio(p) = id {
            self.gpio[p as usize].write(off, val, mask);
            self.after_gpio_change(p);
            return Ok(());
        }
        let full = if size == MemSize::Word { val } else { (self.periph_read(word, false)? & !mask) | (val & mask) };
        self.periph_write(id, off, full, word);
        Ok(())
    }

    fn periph_write(&mut self, id: PeriphId, off: u32, v: u32, addr: u32) {
        let now = self.now;
        match id {
            PeriphId::Tim(n) => {
                let idx = n as usize - 1;
                self.tim[idx].write(off, v, now);
                self.route_af_outputs();
                self.refresh_timer_pins(idx, now);
            }
            PeriphId::Spi(n) => {
                if self.spi[n as usize - 1].write(off, v, now) {
                    self.diag(Severity::Warning, &id.name(), format!("{} DR written while SPE/MSTR are clear; frame not sent", id.name()));
                }
                if off == 0x00 {
                    self.route_af_outputs();
                    self.check_spi_pins(n);
                }
            }
            PeriphId::Usart(n) => {
                let idx = usart_index(n).unwrap();
                if self.usart[idx].write(off, v, now) {
                    self.diag(Severity::Warning, &id.name(), format!("{} DR written while UE/TE are clear; byte held in TDR", id.name()));
                }
                if off == 0x0C {
                    self.route_af_outputs();
                    self.check_usart_config(n);
                }
            }
            PeriphId::I2c(n) => {
                self.i2c[n as usize - 1].write(off, v, now);
                if off == 0x00 && v & 1 != 0 {
                    self.check_i2c_pins(n);
                }
            }
            PeriphId::Adc => self.adc.write(off, v, now),
            PeriphId::AdcCommon => self.adc.write_common(off, v),
            PeriphId::Rcc => {
                let eff = self.rcc.write(off, v);
                for (bus, mask) in eff.resets {
                    for bit in 0..32 {
                        if mask & (1 << bit) != 0
                            && let Some(target) = reset_target(bus, bit)
                        {
                            self.reset_peripheral(target);
                        }
                    }
                }
                if eff.clocks_changed {
                    self.apply_clocks();
                }
            }
            PeriphId::FlashIf => {
                if let Some(op) = self.flash_if.write(off, v) {
                    let (sector, dur_ms) = match op {
                        FlashOp::EraseSector(s) => match flash_sector(s) {
                            Some((_, size)) => (
                                Some(s),
                                if size <= 0x4000 {
                                    400
                                } else if size <= 0x1_0000 {
                                    1100
                                } else {
                                    2000
                                },
                            ),
                            None => {
                                self.flash_if.sr |= 1 << 7;
                                return;
                            }
                        },
                        FlashOp::MassErase => (None, 16_000),
                    };
                    let cycles = self.time.cycles_for_ps(dur_ms * 1_000_000_000);
                    self.flash_if.busy_until = Some((sector.or(Some(u32::MAX)), now + cycles));
                }
                if off == 0x00 {
                    self.check_flash_latency();
                }
            }
            PeriphId::Pwr => self.pwr.write(off, v),
            PeriphId::Crc => self.crc.write(off, v),
            PeriphId::Iwdg => {
                let t = self.time.ps_at(now);
                let was = self.iwdg.running;
                self.iwdg.write(off, v, t);
                if !was && self.iwdg.running {
                    let ms = self.iwdg.remaining_ms(t).unwrap_or(0.0);
                    self.diag(Severity::Info, "IWDG", format!("independent watchdog started, timeout {ms:.1} ms"));
                }
            }
            PeriphId::Exti => self.exti.write(off, v),
            PeriphId::Syscfg => self.syscfg.write(off, v),
            PeriphId::Gpio(_) => unreachable!("handled with byte-lane mask"),
            PeriphId::Unmodeled(name) => self.note_unmodeled(name, addr),
        }
    }

    fn reset_peripheral(&mut self, id: PeriphId) {
        match id {
            PeriphId::Tim(n) => self.tim[n as usize - 1].reset(),
            PeriphId::Spi(n) => self.spi[n as usize - 1].reset(),
            PeriphId::Usart(n) => self.usart[usart_index(n).unwrap()].reset(),
            PeriphId::I2c(n) => self.i2c[n as usize - 1].reset(),
            PeriphId::Adc => self.adc.reset(),
            PeriphId::Gpio(p) => {
                self.gpio[p as usize].reset();
                self.after_gpio_change(p);
            }
            PeriphId::Crc => self.crc = Crc::default(),
            PeriphId::Syscfg => self.syscfg = Syscfg::default(),
            PeriphId::Pwr => self.pwr = Pwr::default(),
            _ => {}
        }
        self.route_af_outputs();
    }

    // ------------------------------------------------------------ clocks

    pub fn set_hse_ppm(&mut self, ppm: f64) {
        self.hse_ppm = ppm;
        self.rcc.hse_hz = (self.hse_nominal_hz as f64 * (1.0 + ppm * 1e-6)).round() as u64;
        let now = self.now;
        self.advance_all(now);
        self.apply_clocks();
    }

    /// Recompute the clock tree and propagate it to time base and peripherals.
    pub fn apply_clocks(&mut self) {
        let now = self.now;
        let (clocks, problems) = self.rcc.compute_clocks();
        for p in problems {
            self.diag(Severity::Error, "RCC", p);
        }
        self.time.set_hclk(now, clocks.hclk);
        for (i, t) in self.tim.iter_mut().enumerate() {
            let div = if i == 0 { clocks.tim_apb2_div } else { clocks.tim_apb1_div };
            t.set_clk_div(now, div);
        }
        for u in self.usart.iter_mut() {
            u.apb_div = if u.num == 1 || u.num == 6 { clocks.apb2_div } else { clocks.apb1_div };
        }
        for s in self.spi.iter_mut() {
            s.apb_div = if s.num == 1 { clocks.apb2_div } else { clocks.apb1_div };
        }
        for i in self.i2c.iter_mut() {
            i.apb_div = clocks.apb1_div;
            i.pclk = clocks.pclk1;
        }
        self.adc.apb_div = clocks.apb2_div;
        // Far-end UART transmitters run at the console's nominal baud rate.
        for c in self.devices.consoles.iter() {
            if let Some(idx) = usart_index(c.usart) {
                self.usart[idx].ext_frame_cycles = (clocks.hclk * 10).div_ceil(c.baud as u64);
            }
        }
        let changed = clocks != self.clocks;
        self.clocks = clocks;
        if changed {
            self.check_flash_latency();
        }
        self.mark_dirty();
    }

    fn check_flash_latency(&mut self) {
        let need = FlashIf::required_latency(self.clocks.hclk);
        let have = self.flash_if.latency();
        if have < need {
            self.diag(
                Severity::Error,
                "FLASH",
                format!(
                    "FLASH_ACR.LATENCY={have} is too low for HCLK {:.0} MHz (needs ≥{need} wait states at 3.3 V); real silicon fetches corrupt instructions",
                    self.clocks.hclk as f64 / 1e6
                ),
            );
        }
    }

    // ------------------------------------------------------------ pin configuration checks

    fn pin_has(&self, (port, pin): (u8, u8), sig: AfSignal) -> bool {
        match self.gpio[port as usize].mode(pin) {
            PinMode::Alternate(af) => af_signal(port, pin, af) == Some(sig),
            _ => false,
        }
    }

    fn check_usart_config(&mut self, num: u8) {
        let idx = usart_index(num).unwrap();
        if !self.usart[idx].tx_enabled() {
            return;
        }
        let Some(console) = self.devices.consoles.iter().find(|c| c.usart == num).cloned() else { return };
        if !self.pin_has(console.tx, AfSignal::UsartTx(num)) {
            let af = af_for(console.tx.0, console.tx.1, AfSignal::UsartTx(num)).unwrap_or(0);
            self.diag(
                Severity::Warning,
                &format!("USART{num}"),
                format!(
                    "USART{num} TX enabled but {} is not in AF{af} (USART{num}_TX); bytes will not reach {}",
                    pin_name(console.tx.0, console.tx.1),
                    console.id
                ),
            );
        }
        let pclk = if num == 1 || num == 6 { self.clocks.pclk2 } else { self.clocks.pclk1 };
        let baud = self.usart[idx].baud(pclk);
        let err = (baud / console.baud as f64 - 1.0).abs();
        if baud > 0.0 && err > 0.025 {
            self.diag(
                Severity::Warning,
                &format!("USART{num}"),
                format!(
                    "USART{num} baud {baud:.0} differs {:.1}% from {} at {} baud; expect framing errors",
                    err * 100.0,
                    console.id,
                    console.baud
                ),
            );
        }
    }

    fn check_spi_pins(&mut self, num: u8) {
        if !self.spi[num as usize - 1].master_enabled() {
            return;
        }
        let slots: Vec<(String, [(u8, u8); 3])> =
            self.devices.spi.iter().filter(|s| s.spi == num).map(|s| (s.id.clone(), s.pins)).collect();
        for (id, pins) in slots {
            for (p, sig) in pins.iter().zip([AfSignal::SpiSck(num), AfSignal::SpiMiso(num), AfSignal::SpiMosi(num)]) {
                if !self.pin_has(*p, sig) {
                    self.diag(
                        Severity::Warning,
                        &format!("SPI{num}"),
                        format!("SPI{num} enabled but {} is not muxed to {sig:?}; {id} cannot communicate", pin_name(p.0, p.1)),
                    );
                }
            }
        }
    }

    fn check_i2c_pins(&mut self, num: u8) {
        let slots: Vec<(String, [(u8, u8); 2])> =
            self.devices.i2c.iter().filter(|s| s.i2c == num).map(|s| (s.id.clone(), s.pins)).collect();
        for (id, pins) in slots {
            for (p, sig) in pins.iter().zip([AfSignal::I2cScl(num), AfSignal::I2cSda(num)]) {
                if !self.pin_has(*p, sig) {
                    self.diag(
                        Severity::Warning,
                        &format!("I2C{num}"),
                        format!("I2C{num} enabled but {} is not muxed to {sig:?}; {id} will NACK", pin_name(p.0, p.1)),
                    );
                } else if !self.gpio[p.0 as usize].open_drain(p.1) {
                    self.diag(
                        Severity::Warning,
                        &format!("I2C{num}"),
                        format!("{} carries I2C{num} but is push-pull; I2C lines must be open-drain", pin_name(p.0, p.1)),
                    );
                }
            }
        }
    }

    fn i2c_pins_ok(&self, num: u8) -> bool {
        self.devices
            .i2c
            .iter()
            .filter(|s| s.i2c == num)
            .all(|s| self.pin_has(s.pins[0], AfSignal::I2cScl(num)) && self.pin_has(s.pins[1], AfSignal::I2cSda(num)))
    }

    // ------------------------------------------------------------ pins

    /// Recompute alternate-function outputs driven by peripherals.
    pub(super) fn route_af_outputs(&mut self) {
        self.timer_routes.clear();
        for t in self.tim.iter_mut() {
            t.routed = 0;
        }
        for port in 0..9u8 {
            for pin in 0..16u8 {
                let out = match self.gpio[port as usize].mode(pin) {
                    PinMode::Alternate(af) => match af_signal(port, pin, af) {
                        Some(AfSignal::TimCh(t, ch)) if (t as usize) <= self.tim.len() => {
                            let idx = t as usize - 1;
                            self.tim[idx].routed |= 1 << ch;
                            self.timer_routes.push((idx, ch as usize, port, pin));
                            self.tim[idx].output_level(ch as usize)
                        }
                        Some(AfSignal::UsartTx(n)) => self.usart[usart_index(n).unwrap()].tx_enabled().then_some(true),
                        Some(AfSignal::SpiSck(n)) => {
                            let s = &self.spi[n as usize - 1];
                            s.master_enabled().then_some(s.cr1 & 2 != 0)
                        }
                        Some(AfSignal::SpiMosi(n)) => self.spi[n as usize - 1].master_enabled().then_some(true),
                        Some(AfSignal::I2cScl(_)) | Some(AfSignal::I2cSda(_)) => Some(true),
                        _ => None,
                    },
                    _ => None,
                };
                self.gpio[port as usize].af_out[pin as usize] = out;
            }
        }
    }

    fn after_gpio_change(&mut self, port: u8) {
        self.route_af_outputs();
        let now = self.now;
        let changed = self.gpio[port as usize].resolve();
        self.on_pin_changes(port, changed, now);
        let contention = self.gpio[port as usize].contention();
        if contention != 0 {
            for pin in 0..16u8 {
                if contention & (1 << pin) != 0 {
                    self.diag(
                        Severity::Error,
                        "GPIO",
                        format!("electrical contention on {}: MCU drives against an external driver", pin_name(port, pin)),
                    );
                }
            }
        }
    }

    /// Record edges and propagate pin changes to EXTI and SPI chip selects.
    pub(super) fn on_pin_changes(&mut self, port: u8, changed: u16, cycle: u64) {
        if changed == 0 {
            return;
        }
        let t_ps = self.time.ps_at(cycle);
        let level = self.gpio[port as usize].level;
        for pin in 0..16u8 {
            if changed & (1 << pin) == 0 {
                continue;
            }
            let high = level & (1 << pin) != 0;
            self.trace.edge(PinEdge { t_ps, port, pin, level: high });
            if self.syscfg.exti_port(pin) == port {
                self.exti.edge(pin as u32, high);
            }
            for slot in self.devices.spi.iter_mut() {
                if slot.cs == (port, pin) {
                    let sel = !high;
                    if sel != slot.selected {
                        slot.selected = sel;
                        if slot.fault != DeviceFault::Disconnected {
                            slot.dev.select(sel);
                        }
                        let ev = if sel {
                            BusEvent::SpiSelect { spi: slot.spi, device: slot.id.clone() }
                        } else {
                            BusEvent::SpiDeselect { spi: slot.spi, device: slot.id.clone() }
                        };
                        self.trace.bus(t_ps, ev);
                    }
                }
            }
        }
        self.irq_dirty = true;
    }

    fn refresh_timer_pins(&mut self, idx: usize, cycle: u64) {
        let routes: Vec<(usize, u8, u8)> = self.timer_routes.iter().filter(|r| r.0 == idx).map(|r| (r.1, r.2, r.3)).collect();
        for (ch, port, pin) in routes {
            self.gpio[port as usize].af_out[pin as usize] = self.tim[idx].output_level(ch);
            let changed = self.gpio[port as usize].resolve();
            self.on_pin_changes(port, changed, cycle);
        }
    }

    fn apply_timer_changes(&mut self, idx: usize, changes: &[OutputChange]) {
        for c in changes {
            let routes: Vec<(u8, u8)> =
                self.timer_routes.iter().filter(|r| r.0 == idx && r.1 == c.channel as usize).map(|r| (r.2, r.3)).collect();
            for (port, pin) in routes {
                self.gpio[port as usize].af_out[pin as usize] = self.tim[idx].output_level(c.channel as usize);
                let changed = self.gpio[port as usize].resolve();
                self.on_pin_changes(port, changed, c.cycle);
            }
        }
    }

    /// Synthesize serial waveform edges on a pin (logic-analyser view only).
    fn synth_edges(&mut self, (port, pin): (u8, u8), start_ps: u64, bit_ps: u64, bits: &[bool], idle: bool) {
        let mut prev = idle;
        for (i, &b) in bits.iter().enumerate() {
            if b != prev {
                self.trace.edge(PinEdge { t_ps: start_ps + i as u64 * bit_ps, port, pin, level: b });
                prev = b;
            }
        }
        if prev != idle {
            self.trace.edge(PinEdge { t_ps: start_ps + bits.len() as u64 * bit_ps, port, pin, level: idle });
        }
    }

    // ------------------------------------------------------------ scheduler

    pub fn schedule_dirty(&self) -> bool {
        self.schedule_dirty
    }

    pub fn next_event(&mut self) -> u64 {
        if self.schedule_dirty {
            self.next_ev_cache = self.compute_next_event();
            self.schedule_dirty = false;
        }
        self.next_ev_cache
    }

    fn compute_next_event(&self) -> u64 {
        let mut next = u64::MAX;
        let mut take = |o: Option<u64>| {
            if let Some(t) = o {
                next = next.min(t);
            }
        };
        take(self.scs.next_event());
        for t in &self.tim {
            take(t.next_event());
        }
        for u in &self.usart {
            take(u.next_event());
        }
        for s in &self.spi {
            take(s.next_event());
        }
        for i in &self.i2c {
            take(i.next_event());
        }
        take(self.adc.next_event());
        take(self.flash_if.busy_until.map(|b| b.1));
        if let Some(exp) = self.iwdg.expiry_ps() {
            let now_ps = self.time.ps_at(self.now);
            take(Some(self.now + self.time.cycles_for_ps(exp.saturating_sub(now_ps))));
        }
        next
    }

    /// Bring every peripheral up to cycle `now`.
    pub fn advance_all(&mut self, now: u64) {
        if now < self.next_event() {
            return;
        }
        self.scs.advance(now);

        let mut changes = Vec::new();
        for idx in 0..self.tim.len() {
            changes.clear();
            self.tim[idx].advance(now, &mut changes);
            if !changes.is_empty() {
                self.apply_timer_changes(idx, &changes);
            }
        }

        for idx in 0..self.usart.len() {
            let (mut tx, mut rx) = (Vec::new(), Vec::new());
            self.usart[idx].advance(now, &mut tx, &mut rx);
            for done in tx {
                self.on_uart_tx(idx, done);
            }
            for done in rx {
                self.on_uart_rx(idx, done);
            }
        }

        for idx in 0..self.spi.len() {
            if self.spi[idx].next_event().is_none_or(|t| t > now) {
                continue;
            }
            let num = (idx + 1) as u8;
            let pins_ok = |soc: &Soc, s: &crate::devices::SpiSlot| {
                soc.pin_has(s.pins[0], AfSignal::SpiSck(num)) && soc.pin_has(s.pins[2], AfSignal::SpiMosi(num))
            };
            let usable: Vec<bool> = self.devices.spi.iter().map(|s| pins_ok(self, s)).collect();
            let miso_ok: Vec<bool> = self.devices.spi.iter().map(|s| self.pin_has(s.pins[1], AfSignal::SpiMiso(num))).collect();
            let mut done: Vec<SpiDone> = Vec::new();
            let mut who: Vec<Option<String>> = Vec::new();
            {
                let slots = &mut self.devices.spi;
                let mut exchange = |mosi: u8| -> u8 {
                    let sel = slots.iter().position(|s| s.spi == num && s.selected && s.fault != DeviceFault::Disconnected);
                    who.push(sel.map(|i| slots[i].id.clone()));
                    match sel {
                        Some(i) if usable[i] => {
                            let v = slots[i].dev.transfer(mosi);
                            let v = match slots[i].fault {
                                DeviceFault::StuckData { value } => value,
                                _ => v,
                            };
                            if miso_ok[i] { v } else { 0xFF }
                        }
                        _ => 0xFF,
                    }
                };
                self.spi[idx].advance(now, &mut exchange, &mut done);
            }
            let sck_hz = self.spi[idx].sck_hz(if num == 1 { self.clocks.pclk2 } else { self.clocks.pclk1 }).max(1);
            let bit_ps = 1_000_000_000_000 / sck_hz;
            let sixteen = self.spi[idx].cr1 & (1 << 11) != 0;
            for (i, d) in done.iter().enumerate() {
                let t_ps = self.time.ps_at(d.cycle);
                let device = who.get(if sixteen { 2 * i } else { i }).cloned().flatten();
                if sixteen {
                    self.trace.bus(
                        t_ps,
                        BusEvent::SpiXfer { spi: num, mosi: (d.mosi >> 8) as u8, miso: (d.miso >> 8) as u8, device: device.clone() },
                    );
                }
                self.trace.bus(t_ps, BusEvent::SpiXfer { spi: num, mosi: d.mosi as u8, miso: d.miso as u8, device });
                // Logic-analyser view of SCK / MOSI / MISO for the board's SPI pins.
                if let Some(slot) = self.devices.spi.iter().find(|s| s.spi == num) {
                    let pins = slot.pins;
                    let nbits = if sixteen { 16 } else { 8 };
                    let start = t_ps.saturating_sub(nbits as u64 * bit_ps);
                    let half = bit_ps / 2;
                    let cpol = self.spi[idx].cr1 & 2 != 0;
                    let mut sck = Vec::with_capacity(2 * nbits);
                    for _ in 0..nbits {
                        sck.push(!cpol);
                        sck.push(cpol);
                    }
                    let msb = |v: u16, i: usize| (v >> (nbits - 1 - i)) & 1 != 0;
                    let mosi_bits: Vec<bool> = (0..nbits).flat_map(|i| [msb(d.mosi, i), msb(d.mosi, i)]).collect();
                    let miso_bits: Vec<bool> = (0..nbits).flat_map(|i| [msb(d.miso, i), msb(d.miso, i)]).collect();
                    self.synth_edges(pins[0], start, half, &sck, cpol);
                    self.synth_edges(pins[2], start, half, &mosi_bits, true);
                    self.synth_edges(pins[1], start, half, &miso_bits, true);
                }
            }
        }

        for idx in 0..self.i2c.len() {
            if self.i2c[idx].next_event().is_none_or(|t| t > now) {
                continue;
            }
            let num = (idx + 1) as u8;
            let pins_ok = self.i2c_pins_ok(num);
            let mut events = Vec::new();
            {
                let mut view = I2cBusView { slots: &mut self.devices.i2c, num, active: self.i2c_active[idx], pins_ok };
                self.i2c[idx].advance(now, &mut view, &mut events);
                self.i2c_active[idx] = view.active;
            }
            for (cycle, ev) in events {
                let t_ps = self.time.ps_at(cycle);
                let bus_ev = match ev {
                    I2cEvent::Start { repeated } => BusEvent::I2cStart { i2c: num, repeated },
                    I2cEvent::Addr { addr, read, ack } => BusEvent::I2cAddr { i2c: num, addr, read, ack },
                    I2cEvent::Data { byte, write, ack } => BusEvent::I2cData { i2c: num, byte, write, ack },
                    I2cEvent::Stop => BusEvent::I2cStop { i2c: num },
                };
                self.trace.bus(t_ps, bus_ev);
                self.synth_i2c(num, cycle, ev);
            }
        }

        if self.adc.next_event().is_some_and(|t| t <= now) {
            let mut done = Vec::new();
            let vdda = self.vdd;
            let noise = self.adc_noise_lsb * vdda / 4095.0;
            let temp_en = self.adc.temp_sensor_enabled();
            let vbat_en = self.adc.ccr & (1 << 22) != 0;
            let die = self.die_temp_c;
            let vbat = self.vbat;
            let mut wrong_mode = Vec::new();
            {
                let gpio = &self.gpio;
                let rng = &mut self.rng;
                let mut sample = |ch: u8| -> f64 {
                    let v = match ch {
                        0..=15 => {
                            let (port, pin) = ADC_PINS[ch as usize];
                            let g = &gpio[port as usize];
                            if g.mode(pin) != PinMode::Analog {
                                wrong_mode.push(ch);
                            }
                            (g.analog[pin as usize] as f64).min(vdda)
                        }
                        16 if temp_en => temp_sensor_volts(die),
                        17 if temp_en => VREFINT_VOLTS,
                        18 if vbat_en => vbat / 2.0,
                        _ => 0.0,
                    };
                    v + noise * rng.gauss()
                };
                self.adc.advance(now, vdda, &mut sample, &mut done);
            }
            for ch in wrong_mode {
                let (port, pin) = ADC_PINS[ch as usize];
                self.diag(
                    Severity::Warning,
                    "ADC1",
                    format!("ADC1_IN{ch} sampled but {} is not in analog mode (MODER=11)", pin_name(port, pin)),
                );
            }
            if (16..=17).any(|c| self.adc.seq_channel(0) == c) && !temp_en {
                self.diag(Severity::Warning, "ADC1", "internal channel sampled with ADC_CCR.TSVREFE clear; reads 0");
            }
        }

        if let Some((sector, t)) = self.flash_if.busy_until
            && t <= now
        {
            self.flash_if.busy_until = None;
            if let Some(s) = sector {
                let range = if s == u32::MAX { Some((0, FLASH_SIZE)) } else { flash_sector(s) };
                if let Some((off, size)) = range {
                    self.flash[off as usize..(off + size) as usize].fill(0xFF);
                    self.code_generation += 1;
                }
            }
            self.flash_if.sr |= 1; // EOP
        }

        if let Some(exp) = self.iwdg.expiry_ps()
            && exp <= self.time.ps_at(now)
            && self.reset_request.is_none()
        {
            self.reset_request = Some(ResetCause::IndependentWatchdog);
            self.iwdg.running = false;
        }
        if self.scs.reset_request {
            self.scs.reset_request = false;
            self.reset_request.get_or_insert(ResetCause::Software);
        }

        self.irq_dirty = true;
        self.schedule_dirty = true;
    }

    fn synth_i2c(&mut self, num: u8, cycle: u64, ev: I2cEvent) {
        let Some(slot) = self.devices.i2c.iter().find(|s| s.i2c == num) else { return };
        let (scl, sda) = (slot.pins[0], slot.pins[1]);
        let scl_ps = self.time.duration_ps(self.i2c[num as usize - 1].scl_cycles());
        let t_ps = self.time.ps_at(cycle);
        let half = scl_ps / 2;
        match ev {
            I2cEvent::Start { .. } => {
                self.synth_edges(sda, t_ps.saturating_sub(scl_ps), half, &[false], true);
            }
            I2cEvent::Stop => {
                self.synth_edges(sda, t_ps.saturating_sub(half), half, &[false], true);
            }
            I2cEvent::Addr { addr, read, ack } => {
                let byte = (addr << 1) | read as u8;
                self.synth_i2c_byte(scl, sda, t_ps, scl_ps, byte, ack);
            }
            I2cEvent::Data { byte, ack, .. } => self.synth_i2c_byte(scl, sda, t_ps, scl_ps, byte, ack),
        }
    }

    fn synth_i2c_byte(&mut self, scl: (u8, u8), sda: (u8, u8), end_ps: u64, scl_ps: u64, byte: u8, ack: bool) {
        let start = end_ps.saturating_sub(9 * scl_ps);
        let half = scl_ps / 2;
        let mut clk = Vec::new();
        let mut data = Vec::new();
        for i in 0..9 {
            let bit = if i < 8 { (byte >> (7 - i)) & 1 != 0 } else { !ack };
            clk.extend([false, true]);
            data.extend([bit, bit]);
        }
        self.synth_edges(scl, start, half, &clk, true);
        self.synth_edges(sda, start, half, &data, true);
    }

    fn on_uart_tx(&mut self, idx: usize, done: TxDone) {
        let num = self.usart[idx].num;
        let t_ps = self.time.ps_at(done.cycle);
        let byte = done.data as u8;
        self.trace.bus(t_ps, BusEvent::UartTx { usart: num, byte });
        let Some(console) = self.devices.consoles.iter().find(|c| c.usart == num).cloned() else { return };
        if !self.pin_has(console.tx, AfSignal::UsartTx(num)) {
            self.diag(
                Severity::Warning,
                &format!("USART{num}"),
                format!("USART{num} transmitted but {} is not muxed to USART{num}_TX; byte lost", pin_name(console.tx.0, console.tx.1)),
            );
            return;
        }
        let pclk = if num == 1 || num == 6 { self.clocks.pclk2 } else { self.clocks.pclk1 };
        let baud = self.usart[idx].baud(pclk).max(1.0);
        let tx_bit = 1.0 / baud;
        let bit_ps = (tx_bit * 1e12) as u64;
        let mut bits = vec![false];
        bits.extend((0..8).map(|i| (byte >> i) & 1 != 0));
        bits.push(true);
        self.synth_edges(console.tx, t_ps.saturating_sub(10 * bit_ps), bit_ps, &bits, true);
        let (mut out, framing) = resample_8n1(byte, tx_bit, 1.0 / console.baud as f64);
        let fault = self.line_faults[idx];
        if self.rng.chance(fault.drop_prob) {
            return;
        }
        if self.rng.chance(fault.bitflip_prob) {
            out ^= 1 << self.rng.below(8);
        }
        if framing {
            self.diag(
                Severity::Warning,
                &console.id,
                format!("framing error receiving from USART{num} ({baud:.0} baud vs {} expected)", console.baud),
            );
        }
        self.trace.console_out.push((num, out));
    }

    fn on_uart_rx(&mut self, idx: usize, done: RxDone) {
        let num = self.usart[idx].num;
        let t_ps = self.time.ps_at(done.cycle);
        self.trace.bus(
            t_ps,
            BusEvent::UartRx { usart: num, byte: done.byte.data as u8, framing_error: done.byte.framing_error, overrun: done.overrun },
        );
        if done.overrun {
            self.diag(
                Severity::Warning,
                &format!("USART{num}"),
                format!("USART{num} overrun: byte received while RXNE still set (firmware too slow)"),
            );
        }
        if done.dropped {
            self.diag(Severity::Info, &format!("USART{num}"), format!("USART{num} receiver disabled; incoming byte dropped"));
        }
        if let Some(console) = self.devices.consoles.iter().find(|c| c.usart == num).cloned() {
            let bit_ps = (1e12 / console.baud as f64) as u64;
            let byte = done.byte.data as u8;
            let mut bits = vec![false];
            bits.extend((0..8).map(|i| (byte >> i) & 1 != 0));
            bits.push(true);
            self.synth_edges(console.rx, t_ps.saturating_sub(10 * bit_ps), bit_ps, &bits, true);
        }
    }

    // ------------------------------------------------------------ interrupts

    /// Pend NVIC lines for asserted level-sensitive peripheral interrupts.
    pub fn update_irqs(&mut self) {
        if !self.irq_dirty {
            return;
        }
        self.irq_dirty = false;
        let mut lines: Vec<usize> = Vec::new();
        let t1 = &self.tim[0];
        if t1.sr & t1.dier & 1 != 0 {
            lines.push(irq::TIM1_UP);
        }
        if t1.sr & t1.dier & 0x1E != 0 {
            lines.push(irq::TIM1_CC);
        }
        for (i, line) in [(1, irq::TIM2), (2, irq::TIM3), (3, irq::TIM4), (4, irq::TIM5), (5, irq::TIM6), (6, irq::TIM7)] {
            if self.tim[i].irq_asserted() {
                lines.push(line);
            }
        }
        for (i, line) in [(0, irq::USART1), (1, irq::USART2), (2, irq::USART3), (3, irq::USART6)] {
            if self.usart[i].irq_asserted() {
                lines.push(line);
            }
        }
        for (i, line) in [(0, irq::SPI1), (1, irq::SPI2), (2, irq::SPI3)] {
            if self.spi[i].irq_asserted() {
                lines.push(line);
            }
        }
        for (i, ev, er) in [(0, irq::I2C1_EV, irq::I2C1_ER), (1, irq::I2C2_EV, irq::I2C2_ER), (2, irq::I2C3_EV, irq::I2C3_ER)] {
            if self.i2c[i].ev_irq() {
                lines.push(ev);
            }
            if self.i2c[i].er_irq() {
                lines.push(er);
            }
        }
        if self.adc.irq_asserted() {
            lines.push(irq::ADC);
        }
        if self.flash_if.sr & 1 != 0 && self.flash_if.cr & (1 << 24) != 0 {
            lines.push(irq::FLASH);
        }
        lines.extend(self.exti.irq_lines());
        for line in lines {
            if !self.scs.is_active(16 + line) {
                self.scs.pend_irq(line);
            }
        }
    }

    // ------------------------------------------------------------ board interface

    /// Push board-side electrical state (buttons, pots) onto the pins.
    pub fn apply_board_inputs(&mut self) {
        let mut touched = [0u16; 9];
        for b in &self.devices.buttons {
            let (port, pin) = b.pin;
            let drive = if b.pressed { Some(b.active_high) } else { None };
            self.gpio[port as usize].ext_drive[pin as usize] = drive;
            touched[port as usize] |= 1 << pin;
        }
        for p in &self.devices.pots {
            let (port, pin) = p.pin;
            self.gpio[port as usize].analog[pin as usize] = p.volts.min(self.vdd) as f32;
        }
        let now = self.now;
        for port in 0..9u8 {
            if touched[port as usize] != 0 {
                let changed = self.gpio[port as usize].resolve();
                self.on_pin_changes(port, changed, now);
            }
        }
        self.mark_dirty();
    }

    pub fn set_button(&mut self, id: &str, pressed: bool) -> bool {
        let Some(b) = self.devices.buttons.iter_mut().find(|b| b.id == id) else { return false };
        b.pressed = pressed;
        self.apply_board_inputs();
        true
    }

    pub fn set_pot(&mut self, id: &str, volts: f64) -> bool {
        let vdd = self.vdd;
        let Some(p) = self.devices.pots.iter_mut().find(|p| p.id == id) else { return false };
        p.volts = volts.clamp(0.0, vdd);
        self.apply_board_inputs();
        true
    }

    /// Bytes typed into a console: transmitted by the far end at its nominal
    /// baud and decoded by the MCU at whatever baud it configured.
    pub fn console_send(&mut self, id: &str, bytes: &[u8]) -> bool {
        let Some(console) = self.devices.consoles.iter().find(|c| c.id == id).cloned() else { return false };
        let Some(idx) = usart_index(console.usart) else { return false };
        let num = console.usart;
        if !self.pin_has(console.rx, AfSignal::UsartRx(num)) {
            self.diag(
                Severity::Warning,
                &format!("USART{num}"),
                format!("{} sent data but {} is not muxed to USART{num}_RX", console.id, pin_name(console.rx.0, console.rx.1)),
            );
            return true;
        }
        let pclk = if num == 1 || num == 6 { self.clocks.pclk2 } else { self.clocks.pclk1 };
        let mcu_bit = 1.0 / self.usart[idx].baud(pclk).max(1.0);
        let ext_bit = 1.0 / console.baud as f64;
        let fault = self.line_faults[idx];
        let mut out = Vec::new();
        for &b in bytes {
            if self.rng.chance(fault.drop_prob) {
                continue;
            }
            let mut b = b;
            if self.rng.chance(fault.bitflip_prob) {
                b ^= 1 << self.rng.below(8);
            }
            let (data, framing_error) = resample_8n1(b, ext_bit, mcu_bit);
            out.push(RxByte { data: data as u16, framing_error });
        }
        let now = self.now;
        self.usart[idx].inject_rx(now, out);
        self.mark_dirty();
        true
    }

    pub fn set_device_input(&mut self, id: &str, key: &str, value: &serde_json::Value) -> bool {
        if let Some(s) = self.devices.spi.iter_mut().find(|s| s.id == id) {
            return s.dev.set_input(key, value);
        }
        if let Some(s) = self.devices.i2c.iter_mut().find(|s| s.id == id) {
            return s.dev.set_input(key, value);
        }
        false
    }

    pub fn set_device_fault(&mut self, id: &str, fault: DeviceFault) -> bool {
        if let Some(s) = self.devices.spi.iter_mut().find(|s| s.id == id) {
            s.fault = fault;
            return true;
        }
        if let Some(s) = self.devices.i2c.iter_mut().find(|s| s.id == id) {
            s.fault = fault;
            return true;
        }
        false
    }

    /// Fraction of time an LED is lit (PWM duty, or static level).
    pub fn led_duty(&self, led: &crate::devices::Led) -> f64 {
        let (port, pin) = led.pin;
        let g = &self.gpio[port as usize];
        let high_frac = match g.mode(pin) {
            PinMode::Alternate(af) => match af_signal(port, pin, af) {
                Some(AfSignal::TimCh(t, ch)) => self.tim[t as usize - 1].duty(ch as usize).map(|d| d as f64),
                _ => None,
            },
            _ => None,
        }
        .unwrap_or(if g.level & (1 << pin) != 0 { 1.0 } else { 0.0 });
        if led.active_high { high_frac } else { 1.0 - high_frac }
    }

    /// Names of peripherals whose RCC clock enable is set (for the power model).
    pub fn clocked_peripherals(&self) -> Vec<(String, BusId)> {
        let mut v = Vec::new();
        let regs = [
            (BusId::Ahb1, self.rcc.ahb1enr),
            (BusId::Ahb2, self.rcc.ahb2enr),
            (BusId::Apb1, self.rcc.apb1enr),
            (BusId::Apb2, self.rcc.apb2enr),
        ];
        for (bus, reg) in regs {
            for bit in 0..32 {
                if reg & (1 << bit) != 0 {
                    v.push((rcc_bit_name(bus, bit), bus));
                }
            }
        }
        v
    }
}

/// Names of RCC clock-enable bits (RM0090 §7.3.10–7.3.14).
pub fn rcc_bit_name(bus: BusId, bit: u32) -> String {
    let name = match (bus, bit) {
        (BusId::Ahb1, 0..=8) => return format!("GPIO{}", (b'A' + bit as u8) as char),
        (BusId::Ahb1, 12) => "CRC",
        (BusId::Ahb1, 18) => "BKPSRAM",
        (BusId::Ahb1, 20) => "CCMDATARAM",
        (BusId::Ahb1, 21) => "DMA1",
        (BusId::Ahb1, 22) => "DMA2",
        (BusId::Ahb1, 25) => "ETHMAC",
        (BusId::Ahb1, 29) => "OTGHS",
        (BusId::Ahb2, 0) => "DCMI",
        (BusId::Ahb2, 6) => "RNG",
        (BusId::Ahb2, 7) => "OTGFS",
        (BusId::Apb1, 0..=5) => return format!("TIM{}", bit + 2),
        (BusId::Apb1, 6) => "TIM12",
        (BusId::Apb1, 7) => "TIM13",
        (BusId::Apb1, 8) => "TIM14",
        (BusId::Apb1, 11) => "WWDG",
        (BusId::Apb1, 14) => "SPI2",
        (BusId::Apb1, 15) => "SPI3",
        (BusId::Apb1, 17) => "USART2",
        (BusId::Apb1, 18) => "USART3",
        (BusId::Apb1, 19) => "UART4",
        (BusId::Apb1, 20) => "UART5",
        (BusId::Apb1, 21) => "I2C1",
        (BusId::Apb1, 22) => "I2C2",
        (BusId::Apb1, 23) => "I2C3",
        (BusId::Apb1, 25) => "CAN1",
        (BusId::Apb1, 26) => "CAN2",
        (BusId::Apb1, 28) => "PWR",
        (BusId::Apb1, 29) => "DAC",
        (BusId::Apb2, 0) => "TIM1",
        (BusId::Apb2, 1) => "TIM8",
        (BusId::Apb2, 4) => "USART1",
        (BusId::Apb2, 5) => "USART6",
        (BusId::Apb2, 8) => "ADC1",
        (BusId::Apb2, 9) => "ADC2",
        (BusId::Apb2, 10) => "ADC3",
        (BusId::Apb2, 11) => "SDIO",
        (BusId::Apb2, 12) => "SPI1",
        (BusId::Apb2, 14) => "SYSCFG",
        (BusId::Apb2, 16) => "TIM9",
        (BusId::Apb2, 17) => "TIM10",
        (BusId::Apb2, 18) => "TIM11",
        _ => return format!("{bus:?}[{bit}]"),
    };
    name.into()
}
