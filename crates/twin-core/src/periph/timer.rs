//! TIM1–TIM7: advanced, general-purpose and basic timers (RM0090 §17–20).
//!
//! The counter is evaluated lazily: between events it advances linearly, so
//! only overflow/underflow and compare matches that someone observes
//! (interrupt enabled or channel routed to a pin) are scheduled.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum TimerKind {
    Advanced,
    General32,
    General16,
    Basic,
}

/// Output compare modes (OCxM).
const OC_FROZEN: u32 = 0;
const OC_ACTIVE: u32 = 1;
const OC_INACTIVE: u32 = 2;
const OC_TOGGLE: u32 = 3;
const OC_FORCE_LOW: u32 = 4;
const OC_FORCE_HIGH: u32 = 5;
const OC_PWM1: u32 = 6;
const OC_PWM2: u32 = 7;

/// Counter periods shorter than this (in HCLK cycles) are not simulated edge
/// by edge for pin outputs; the output is treated analytically (duty only).
pub const MIN_EDGE_PERIOD_CYCLES: u64 = 64;

#[derive(Clone, Debug, Serialize)]
pub struct Timer {
    pub num: u8,
    pub kind: TimerKind,
    pub cr1: u32,
    pub cr2: u32,
    pub smcr: u32,
    pub dier: u32,
    pub sr: u32,
    pub ccmr: [u32; 2],
    pub ccer: u32,
    pub psc: u32,
    pub arr: u32,
    pub rcr: u32,
    pub ccr: [u32; 4],
    pub bdtr: u32,
    pub dcr: u32,
    pub or: u32,
    psc_active: u32,
    arr_active: u32,
    ccr_active: [u32; 4],
    cnt0: u32,
    sync: u64,
    /// HCLK cycles per timer kernel-clock tick.
    pub clk_div: u64,
    /// OCxREF levels.
    oc_ref: [bool; 4],
    /// Channels whose output is routed to a pin (set by the SoC).
    pub routed: u8,
    pub updates: u64,
}

/// An output level change produced while advancing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputChange {
    pub cycle: u64,
    pub channel: u8,
}

impl Timer {
    pub fn new(num: u8) -> Self {
        let kind = match num {
            1 | 8 => TimerKind::Advanced,
            2 | 5 => TimerKind::General32,
            6 | 7 => TimerKind::Basic,
            _ => TimerKind::General16,
        };
        let arr = if kind == TimerKind::General32 { 0xFFFF_FFFF } else { 0xFFFF };
        Timer {
            num,
            kind,
            cr1: 0,
            cr2: 0,
            smcr: 0,
            dier: 0,
            sr: 0,
            ccmr: [0; 2],
            ccer: 0,
            psc: 0,
            arr,
            rcr: 0,
            ccr: [0; 4],
            bdtr: 0,
            dcr: 0,
            or: 0,
            psc_active: 0,
            arr_active: arr,
            ccr_active: [0; 4],
            cnt0: 0,
            sync: 0,
            clk_div: 1,
            oc_ref: [false; 4],
            routed: 0,
            updates: 0,
        }
    }

    pub fn reset(&mut self) {
        let clk = self.clk_div;
        let routed = self.routed;
        *self = Timer::new(self.num);
        self.clk_div = clk;
        self.routed = routed;
    }

    fn width_mask(&self) -> u32 {
        if self.kind == TimerKind::General32 { 0xFFFF_FFFF } else { 0xFFFF }
    }

    pub fn channels(&self) -> usize {
        match self.kind {
            TimerKind::Basic => 0,
            _ => 4,
        }
    }

    fn enabled(&self) -> bool {
        self.cr1 & 1 != 0
    }

    fn down(&self) -> bool {
        self.cr1 & 0x10 != 0 && self.kind != TimerKind::Basic
    }

    /// HCLK cycles per counter tick.
    pub fn tick(&self) -> u64 {
        self.clk_div * (self.psc_active as u64 + 1)
    }

    /// Counter period in HCLK cycles.
    pub fn period_cycles(&self) -> u64 {
        self.tick() * (self.arr_active as u64 + 1)
    }

    pub fn period_hz(&self, hclk: u64) -> f64 {
        hclk as f64 / self.period_cycles().max(1) as f64
    }

    pub fn oc_mode(&self, ch: usize) -> u32 {
        let reg = self.ccmr[ch / 2] >> (8 * (ch % 2));
        // CCxS != 00 means input capture.
        if reg & 3 != 0 { OC_FROZEN } else { (reg >> 4) & 7 }
    }

    fn preload(&self, ch: usize) -> bool {
        (self.ccmr[ch / 2] >> (8 * (ch % 2))) & 0x8 != 0
    }

    /// Whether channel output is enabled (CCxE, and MOE for advanced timers).
    pub fn output_enabled(&self, ch: usize) -> bool {
        let ccxe = self.ccer & (1 << (4 * ch)) != 0;
        let moe = self.kind != TimerKind::Advanced || self.bdtr & (1 << 15) != 0;
        ccxe && moe && self.kind != TimerKind::Basic
    }

    fn polarity(&self, ch: usize) -> bool {
        self.ccer & (2 << (4 * ch)) != 0
    }

    /// Pin level for channel `ch`, or `None` when the output is disabled.
    pub fn output_level(&self, ch: usize) -> Option<bool> {
        self.output_enabled(ch).then(|| self.oc_ref[ch] ^ self.polarity(ch))
    }

    /// Fraction of the period the pin is high, for PWM modes; otherwise the
    /// static level as 0/1.
    pub fn duty(&self, ch: usize) -> Option<f32> {
        if !self.output_enabled(ch) {
            return None;
        }
        let pol = self.polarity(ch);
        let mode = self.oc_mode(ch);
        let d = if self.enabled() && (mode == OC_PWM1 || mode == OC_PWM2) {
            let period = self.arr_active as f64 + 1.0;
            let active = (self.ccr_active[ch] as f64).min(period);
            let frac = if self.down() { (active + 1.0).min(period) / period } else { active / period };
            if mode == OC_PWM1 { frac } else { 1.0 - frac }
        } else {
            self.oc_ref[ch] as u8 as f64
        };
        Some(if pol { 1.0 - d as f32 } else { d as f32 })
    }

    fn pwm_ref(&self, ch: usize, cnt: u32) -> Option<bool> {
        let ccr = self.ccr_active[ch];
        let active = if self.down() { cnt <= ccr } else { cnt < ccr };
        match self.oc_mode(ch) {
            OC_PWM1 => Some(active),
            OC_PWM2 => Some(!active),
            OC_FORCE_LOW => Some(false),
            OC_FORCE_HIGH => Some(true),
            _ => None,
        }
    }

    /// Counter value at `now` (assumes events up to `now` were processed).
    pub fn cnt(&self, now: u64) -> u32 {
        if !self.enabled() {
            return self.cnt0;
        }
        let ticks = (now.saturating_sub(self.sync) / self.tick()) as u64;
        let period = self.arr_active as u64 + 1;
        if self.down() {
            (self.cnt0 as i64 - (ticks % period) as i64).rem_euclid(period as i64) as u32
        } else {
            ((self.cnt0 as u64 + ticks) % period) as u32
        }
    }

    fn resync(&mut self, now: u64) {
        let c = self.cnt(now);
        // Keep the tick phase: anchor at the last tick boundary.
        let tick = self.tick();
        if self.enabled() {
            let elapsed = now.saturating_sub(self.sync);
            self.sync += elapsed - elapsed % tick;
        } else {
            self.sync = now;
        }
        self.cnt0 = c;
    }

    fn observed(&self, ch: usize) -> bool {
        self.dier & (2 << ch) != 0 || (self.routed & (1 << ch) != 0 && self.output_enabled(ch))
    }

    fn edges_simulated(&self) -> bool {
        self.period_cycles() >= MIN_EDGE_PERIOD_CYCLES
    }

    /// Next scheduled event cycle.
    pub fn next_event(&self) -> Option<u64> {
        if !self.enabled() {
            return None;
        }
        let tick = self.tick();
        let c = self.cnt0;
        let fast = !self.edges_simulated();
        let mut best: Option<u64> = None;
        // Fast counters without update consumers are evaluated analytically.
        if !fast || self.dier & 1 != 0 || self.cr1 & 8 != 0 {
            let to_update = if self.down() { c as u64 + 1 } else { (self.arr_active as u64).saturating_sub(c as u64) + 1 };
            best = Some(self.sync + to_update * tick);
        }
        for ch in 0..self.channels() {
            if !self.observed(ch) || (fast && self.dier & (2 << ch) == 0) {
                continue;
            }
            let ccr = self.ccr_active[ch];
            let ticks = if self.down() {
                if ccr < c { Some((c - ccr) as u64) } else { None }
            } else if ccr > c && ccr <= self.arr_active {
                Some((ccr - c) as u64)
            } else {
                None
            };
            if let Some(t) = ticks {
                let at = self.sync + t * tick;
                best = Some(best.map_or(at, |b| b.min(at)));
            }
        }
        best
    }

    fn update_event(&mut self, software: bool) {
        self.psc_active = self.psc;
        self.arr_active = self.arr;
        for ch in 0..4 {
            self.ccr_active[ch] = self.ccr[ch];
        }
        // URS=1 suppresses UIF for software-generated updates.
        if !(software && self.cr1 & 4 != 0) {
            self.sr |= 1;
        }
        self.updates += 1;
    }

    fn apply_compare(&mut self, ch: usize) {
        self.sr |= 2 << ch;
        match self.oc_mode(ch) {
            OC_ACTIVE => self.oc_ref[ch] = true,
            OC_INACTIVE => self.oc_ref[ch] = false,
            OC_TOGGLE => self.oc_ref[ch] = !self.oc_ref[ch],
            _ => {}
        }
    }

    fn refresh_pwm(&mut self, cnt: u32) {
        for ch in 0..self.channels() {
            if let Some(r) = self.pwm_ref(ch, cnt) {
                self.oc_ref[ch] = r;
            }
        }
    }

    /// Process events up to `now`, collecting output changes.
    pub fn advance(&mut self, now: u64, changes: &mut Vec<OutputChange>) {
        let mut guard = 0u32;
        while let Some(t) = self.next_event() {
            if t > now {
                break;
            }
            guard += 1;
            if guard > 100_000 {
                // Pathological configuration; resync and give up for this slice.
                self.resync(now);
                break;
            }
            let before: [Option<bool>; 4] = std::array::from_fn(|ch| self.output_level(ch));
            let tick = self.tick();
            let ticks = ((t - self.sync) / tick) as u32;
            let c = if self.down() { self.cnt0.wrapping_sub(ticks) } else { self.cnt0.wrapping_add(ticks) };
            let wrapped = if self.down() { self.cnt0 < ticks } else { c > self.arr_active };
            self.sync = t;
            if wrapped {
                let opm = self.cr1 & 8 != 0;
                self.update_event(false);
                self.cnt0 = if self.down() { self.arr_active } else { 0 };
                if opm {
                    self.cr1 &= !1;
                }
                for ch in 0..self.channels() {
                    if self.ccr_active[ch] == self.cnt0 && self.observed(ch) {
                        self.apply_compare(ch);
                    }
                }
            } else {
                self.cnt0 = c;
                for ch in 0..self.channels() {
                    if self.ccr_active[ch] == c {
                        self.apply_compare(ch);
                    }
                }
            }
            let cnt = self.cnt0;
            self.refresh_pwm(cnt);
            for (ch, b) in before.iter().enumerate().take(self.channels()) {
                if *b != self.output_level(ch) {
                    changes.push(OutputChange { cycle: t, channel: ch as u8 });
                }
            }
        }
    }

    /// Change the kernel clock divider (APB prescaler change).
    pub fn set_clk_div(&mut self, now: u64, div: u64) {
        if div != self.clk_div {
            self.resync(now);
            self.sync = now;
            self.clk_div = div;
        }
    }

    pub fn irq_asserted(&self) -> bool {
        self.sr & self.dier & 0x5F != 0
    }

    pub fn read(&self, off: u32, now: u64) -> u32 {
        match off {
            0x00 => self.cr1,
            0x04 => self.cr2,
            0x08 => self.smcr,
            0x0C => self.dier,
            0x10 => {
                let mut sr = self.sr;
                // Fast unsimulated counters: report UIF lazily.
                if self.enabled() && self.next_event().is_none_or(|t| t <= now) {
                    sr |= 1;
                }
                sr
            }
            0x18 => self.ccmr[0],
            0x1C => self.ccmr[1],
            0x20 => self.ccer,
            0x24 => self.cnt(now),
            0x28 => self.psc,
            0x2C => self.arr,
            0x30 => self.rcr,
            0x34..=0x40 => self.ccr[((off - 0x34) / 4) as usize],
            0x44 => self.bdtr,
            0x48 => self.dcr,
            0x50 => self.or,
            _ => 0,
        }
    }

    /// Register write. Returns true when outputs may have changed.
    pub fn write(&mut self, off: u32, v: u32, now: u64) -> bool {
        self.resync(now);
        let mask = self.width_mask();
        match off {
            0x00 => {
                let was = self.enabled();
                self.cr1 = v & 0x3FF;
                if !was && self.enabled() {
                    self.sync = now;
                }
            }
            0x04 => self.cr2 = v,
            0x08 => self.smcr = v,
            0x0C => self.dier = v & 0x5F5F,
            0x10 => self.sr &= v | !0x1E7F,
            0x14 => {
                if v & 1 != 0 {
                    self.update_event(true);
                    self.cnt0 = if self.down() { self.arr_active } else { 0 };
                    self.sync = now;
                }
                for ch in 0..4 {
                    if v & (2 << ch) != 0 {
                        self.apply_compare(ch);
                    }
                }
            }
            0x18 => self.ccmr[0] = v,
            0x1C => self.ccmr[1] = v,
            0x20 => self.ccer = v & 0xFFFF,
            0x24 => {
                self.cnt0 = v & mask;
                self.sync = now;
            }
            0x28 => {
                self.psc = v & 0xFFFF;
                if !self.edges_simulated() {
                    self.psc_active = self.psc;
                }
            }
            0x2C => {
                self.arr = v & mask;
                if self.cr1 & 0x80 == 0 || !self.edges_simulated() {
                    self.arr_active = self.arr;
                }
            }
            0x30 => self.rcr = v & 0xFF,
            0x34..=0x40 => {
                let ch = ((off - 0x34) / 4) as usize;
                self.ccr[ch] = v & mask;
                if !self.preload(ch) || !self.edges_simulated() {
                    self.ccr_active[ch] = self.ccr[ch];
                }
            }
            0x44 => self.bdtr = v,
            0x48 => self.dcr = v,
            0x50 => self.or = v,
            _ => return false,
        }
        let cnt = self.cnt0;
        self.refresh_pwm(cnt);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pwm_timer() -> Timer {
        let mut t = Timer::new(4);
        t.clk_div = 1;
        t.write(0x28, 0, 0); // PSC
        t.write(0x2C, 99, 0); // ARR → period 100
        t.write(0x18, (OC_PWM1 << 4) | 0x8, 0); // CH1 PWM1 + preload
        t.write(0x34, 25, 0);
        t.write(0x20, 1, 0); // CC1E
        t.write(0x14, 1, 0); // UG loads shadows
        t.write(0x00, 1, 0); // CEN
        t.routed = 1;
        t
    }

    #[test]
    fn pwm_edges_and_duty() {
        let mut t = pwm_timer();
        assert_eq!(t.output_level(0), Some(true));
        assert!((t.duty(0).unwrap() - 0.25).abs() < 1e-6);
        let mut ch = Vec::new();
        t.advance(250, &mut ch);
        let cycles: Vec<u64> = ch.iter().map(|c| c.cycle).collect();
        // Falls at CNT=25, rises at update (100), falls at 125, rises at 200, falls at 225.
        assert_eq!(cycles, vec![25, 100, 125, 200, 225]);
        assert_eq!(t.cnt(250), 50);
        assert!(t.sr & 1 != 0, "UIF set");
    }

    #[test]
    fn update_interrupt() {
        let mut t = Timer::new(2);
        t.write(0x28, 9, 0); // PSC=9 → tick 10 cycles
        t.write(0x2C, 9, 0); // period 100
        t.write(0x14, 1, 0); // UG loads the prescaler (sets UIF)
        t.write(0x10, 0, 0);
        t.write(0x0C, 1, 0); // UIE
        t.write(0x00, 1, 0);
        assert_eq!(t.next_event(), Some(100));
        let mut ch = Vec::new();
        t.advance(99, &mut ch);
        assert!(!t.irq_asserted());
        t.advance(100, &mut ch);
        assert!(t.irq_asserted());
        t.write(0x10, !1, 100);
        assert!(!t.irq_asserted());
        assert_eq!(t.next_event(), Some(200));
    }

    #[test]
    fn prescaler_buffered_until_update() {
        let mut t = Timer::new(3);
        t.write(0x2C, 99, 0);
        t.write(0x00, 1, 0);
        t.write(0x28, 1, 5); // new PSC applies after the update at 100
        assert_eq!(t.next_event(), Some(100));
        let mut ch = Vec::new();
        t.advance(100, &mut ch);
        assert_eq!(t.next_event(), Some(300));
    }
}
