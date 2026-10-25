//! Small peripherals: EXTI, SYSCFG, PWR, CRC, FLASH interface, IWDG.

use serde::Serialize;

// ---------------------------------------------------------------- EXTI

#[derive(Clone, Debug, Default, Serialize)]
pub struct Exti {
    pub imr: u32,
    pub emr: u32,
    pub rtsr: u32,
    pub ftsr: u32,
    pub swier: u32,
    pub pr: u32,
}

/// NVIC line for each EXTI group.
pub const EXTI_IRQS: [(u32, usize); 7] = [
    (1 << 0, 6),
    (1 << 1, 7),
    (1 << 2, 8),
    (1 << 3, 9),
    (1 << 4, 10),
    (0x3E0, 23),
    (0xFC00, 40),
];

impl Exti {
    pub fn read(&self, off: u32) -> u32 {
        match off {
            0x00 => self.imr,
            0x04 => self.emr,
            0x08 => self.rtsr,
            0x0C => self.ftsr,
            0x10 => self.swier,
            0x14 => self.pr,
            _ => 0,
        }
    }

    pub fn write(&mut self, off: u32, v: u32) {
        let v = v & 0x007F_FFFF;
        match off {
            0x00 => self.imr = v,
            0x04 => self.emr = v,
            0x08 => self.rtsr = v,
            0x0C => self.ftsr = v,
            0x10 => {
                let rising = v & !self.swier;
                self.pr |= rising & self.imr;
                self.swier = v;
            }
            0x14 => {
                self.pr &= !v;
                self.swier &= !v;
            }
            _ => {}
        }
    }

    /// Edge on EXTI line `line`.
    pub fn edge(&mut self, line: u32, rising: bool) {
        let bit = 1 << line;
        let sel = if rising { self.rtsr } else { self.ftsr };
        if sel & bit != 0 {
            self.pr |= bit;
        }
    }

    pub fn irq_lines(&self) -> impl Iterator<Item = usize> + '_ {
        let active = self.pr & self.imr;
        EXTI_IRQS.iter().filter(move |(m, _)| active & m != 0).map(|(_, irq)| *irq)
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Syscfg {
    pub memrmp: u32,
    pub pmc: u32,
    pub exticr: [u32; 4],
    pub cmpcr: u32,
}

impl Syscfg {
    pub fn read(&self, off: u32) -> u32 {
        match off {
            0x00 => self.memrmp,
            0x04 => self.pmc,
            0x08..=0x14 => self.exticr[((off - 8) / 4) as usize],
            0x20 => self.cmpcr | if self.cmpcr & 1 != 0 { 1 << 8 } else { 0 },
            _ => 0,
        }
    }

    pub fn write(&mut self, off: u32, v: u32) {
        match off {
            0x00 => self.memrmp = v & 3,
            0x04 => self.pmc = v & (1 << 23),
            0x08..=0x14 => self.exticr[((off - 8) / 4) as usize] = v & 0xFFFF,
            0x20 => self.cmpcr = v & 1,
            _ => {}
        }
    }

    /// GPIO port routed to EXTI line `line` (0..15).
    pub fn exti_port(&self, line: u8) -> u8 {
        ((self.exticr[(line / 4) as usize] >> (4 * (line % 4))) & 0xF) as u8
    }
}

// ---------------------------------------------------------------- PWR

#[derive(Clone, Debug, Serialize)]
pub struct Pwr {
    pub cr: u32,
    pub csr: u32,
}

impl Default for Pwr {
    fn default() -> Self {
        Pwr { cr: 0x4000, csr: 0x4000 }
    }
}

impl Pwr {
    pub fn read(&self, off: u32) -> u32 {
        match off {
            0x00 => self.cr,
            0x04 => self.csr,
            _ => 0,
        }
    }

    pub fn write(&mut self, off: u32, v: u32) {
        match off {
            0x00 => {
                if v & (1 << 2) != 0 {
                    self.csr &= !1; // CWUF
                }
                if v & (1 << 3) != 0 {
                    self.csr &= !2; // CSBF
                }
                self.cr = v & 0x0000_43F3;
            }
            0x04 => self.csr = (self.csr & !0x0300) | (v & 0x0300),
            _ => {}
        }
    }
}

// ---------------------------------------------------------------- CRC

#[derive(Clone, Debug, Serialize)]
pub struct Crc {
    pub dr: u32,
    pub idr: u32,
}

impl Default for Crc {
    fn default() -> Self {
        Crc { dr: 0xFFFF_FFFF, idr: 0 }
    }
}

impl Crc {
    pub fn read(&self, off: u32) -> u32 {
        match off {
            0x00 => self.dr,
            0x04 => self.idr,
            _ => 0,
        }
    }

    pub fn write(&mut self, off: u32, v: u32) {
        match off {
            0x00 => self.dr = crc32_mpeg2_word(self.dr, v),
            0x04 => self.idr = v & 0xFF,
            0x08 => {
                if v & 1 != 0 {
                    self.dr = 0xFFFF_FFFF;
                }
            }
            _ => {}
        }
    }
}

/// One 32-bit step of the STM32 CRC unit (CRC-32/MPEG-2, poly 0x04C11DB7, MSB first).
pub fn crc32_mpeg2_word(mut crc: u32, data: u32) -> u32 {
    crc ^= data;
    for _ in 0..32 {
        crc = if crc & 0x8000_0000 != 0 { (crc << 1) ^ 0x04C1_1DB7 } else { crc << 1 };
    }
    crc
}

// ---------------------------------------------------------------- FLASH interface

pub const FLASH_BASE: u32 = 0x0800_0000;
pub const FLASH_SIZE: u32 = 1024 * 1024;

/// (start offset, size) of each flash sector.
pub fn flash_sector(n: u32) -> Option<(u32, u32)> {
    match n {
        0..=3 => Some((n * 0x4000, 0x4000)),
        4 => Some((0x1_0000, 0x1_0000)),
        5..=11 => Some((0x2_0000 * (n - 4), 0x2_0000)),
        _ => None,
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct FlashIf {
    pub acr: u32,
    pub sr: u32,
    pub cr: u32,
    pub optcr: u32,
    key_stage: u8,
    opt_key_stage: u8,
    /// Pending erase: (sector, completion cycle).
    pub busy_until: Option<(Option<u32>, u64)>,
}

impl Default for FlashIf {
    fn default() -> Self {
        FlashIf { acr: 0, sr: 0, cr: 0x8000_0000, optcr: 0x0FFF_AAED, key_stage: 0, opt_key_stage: 0, busy_until: None }
    }
}

/// Requested flash operation for the SoC to apply to the array.
pub enum FlashOp {
    EraseSector(u32),
    MassErase,
}

impl FlashIf {
    pub fn latency(&self) -> u32 {
        self.acr & 7
    }

    pub fn unlocked(&self) -> bool {
        self.cr & 0x8000_0000 == 0
    }

    pub fn programming(&self) -> bool {
        self.unlocked() && self.cr & 1 != 0
    }

    pub fn read(&self, off: u32) -> u32 {
        match off {
            0x00 => self.acr,
            0x0C => self.sr | if self.busy_until.is_some() { 1 << 16 } else { 0 },
            0x10 => self.cr,
            0x14 => self.optcr,
            _ => 0,
        }
    }

    /// Returns an operation to schedule (erase start).
    pub fn write(&mut self, off: u32, v: u32) -> Option<FlashOp> {
        match off {
            0x00 => self.acr = v & 0x1F07,
            0x04 => {
                self.key_stage = match (self.key_stage, v) {
                    (0, 0x4567_0123) => 1,
                    (1, 0xCDEF_89AB) => {
                        self.cr &= !0x8000_0000;
                        0
                    }
                    _ => {
                        // Wrong sequence locks the interface until reset.
                        self.cr |= 0x8000_0000;
                        0
                    }
                };
            }
            0x08 => {
                self.opt_key_stage = match (self.opt_key_stage, v) {
                    (0, 0x0819_2A3B) => 1,
                    (1, 0x4C5D_6E7F) => {
                        self.optcr &= !1;
                        0
                    }
                    _ => 0,
                };
            }
            0x0C => self.sr &= !(v & 0xF3),
            0x10 => {
                if !self.unlocked() {
                    return None;
                }
                self.cr = v & 0x8301_037F;
                if v & (1 << 16) != 0 {
                    if v & 4 != 0 {
                        return Some(FlashOp::MassErase);
                    }
                    if v & 2 != 0 {
                        return Some(FlashOp::EraseSector((v >> 3) & 0xF));
                    }
                }
            }
            0x14 => {
                if self.optcr & 1 == 0 {
                    self.optcr = (v & 0x0FFF_FFEC) | (self.optcr & 1);
                }
            }
            _ => {}
        }
        None
    }

    /// Minimum wait states for `hclk` at 2.7–3.6 V (RM0090 table 10).
    pub fn required_latency(hclk: u64) -> u32 {
        (hclk.saturating_sub(1) / 30_000_000) as u32
    }
}

// ---------------------------------------------------------------- IWDG

#[derive(Clone, Debug, Serialize)]
pub struct Iwdg {
    pub pr: u32,
    pub rlr: u32,
    pub running: bool,
    write_access: bool,
    /// Counter value at `sync_ps`.
    counter: u32,
    sync_ps: u64,
    /// Nominal LSI is 32 kHz; silicon spreads 17–47 kHz.
    pub lsi_hz: u64,
}

impl Default for Iwdg {
    fn default() -> Self {
        Iwdg { pr: 0, rlr: 0xFFF, running: false, write_access: false, counter: 0xFFF, sync_ps: 0, lsi_hz: 32_000 }
    }
}

impl Iwdg {
    pub fn with_lsi(lsi_hz: u64) -> Self {
        Iwdg { lsi_hz, ..Default::default() }
    }

    fn tick_ps(&self) -> u64 {
        let div = 4u64 << self.pr.min(6);
        div * 1_000_000_000_000 / self.lsi_hz
    }

    fn counter_at(&self, now_ps: u64) -> u32 {
        if !self.running {
            return self.counter;
        }
        let ticks = (now_ps.saturating_sub(self.sync_ps)) / self.tick_ps();
        self.counter.saturating_sub(ticks.min(u32::MAX as u64) as u32)
    }

    pub fn read(&self, off: u32) -> u32 {
        match off {
            0x04 => self.pr,
            0x08 => self.rlr,
            0x0C => 0, // PVU/RVU: updates complete immediately
            _ => 0,
        }
    }

    pub fn write(&mut self, off: u32, v: u32, now_ps: u64) {
        match off {
            0x00 => match v & 0xFFFF {
                0xCCCC => {
                    if !self.running {
                        self.running = true;
                        self.counter = self.rlr;
                        self.sync_ps = now_ps;
                    }
                }
                0xAAAA => {
                    self.counter = self.rlr;
                    self.sync_ps = now_ps;
                    self.write_access = false;
                }
                0x5555 => self.write_access = true,
                _ => self.write_access = false,
            },
            0x04 if self.write_access => {
                self.counter = self.counter_at(now_ps);
                self.sync_ps = now_ps;
                self.pr = v & 7;
            }
            0x08 if self.write_access => self.rlr = v & 0xFFF,
            _ => {}
        }
    }

    /// Simulated time at which the counter reaches zero.
    pub fn expiry_ps(&self) -> Option<u64> {
        self.running.then(|| self.sync_ps + (self.counter as u64 + 1) * self.tick_ps())
    }

    pub fn remaining_ms(&self, now_ps: u64) -> Option<f64> {
        self.expiry_ps().map(|t| t.saturating_sub(now_ps) as f64 / 1e9)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_matches_stm32_reference() {
        // Known value: CRC unit fed 0x12345678 after reset → 0xDF8A8A2B
        assert_eq!(crc32_mpeg2_word(0xFFFF_FFFF, 0x1234_5678), 0xDF8A_8A2B);
    }

    #[test]
    fn iwdg_timeout() {
        let mut w = Iwdg::default();
        w.write(0x00, 0x5555, 0);
        w.write(0x04, 0, 0); // /4 → 8 kHz tick = 125 µs
        w.write(0x08, 79, 0); // 80 ticks = 10 ms
        w.write(0x00, 0xCCCC, 0);
        assert_eq!(w.expiry_ps(), Some(10_000_000_000));
        w.write(0x00, 0xAAAA, 5_000_000_000);
        assert_eq!(w.expiry_ps(), Some(15_000_000_000));
    }

    #[test]
    fn flash_unlock_sequence() {
        let mut f = FlashIf::default();
        assert!(!f.unlocked());
        f.write(0x04, 0x4567_0123);
        f.write(0x04, 0xCDEF_89AB);
        assert!(f.unlocked());
        assert_eq!(FlashIf::required_latency(168_000_000), 5);
        assert_eq!(FlashIf::required_latency(30_000_000), 0);
    }

    #[test]
    fn exti_edges() {
        let mut e = Exti::default();
        e.write(0x00, 1);
        e.write(0x08, 1);
        e.edge(0, false);
        assert_eq!(e.pr, 0);
        e.edge(0, true);
        assert_eq!(e.pr, 1);
        assert_eq!(e.irq_lines().collect::<Vec<_>>(), vec![6]);
        e.write(0x14, 1);
        assert_eq!(e.pr, 0);
    }
}
