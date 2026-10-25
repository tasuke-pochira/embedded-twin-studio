//! Reset and clock control (RM0090 §7) and the derived clock tree.

use serde::Serialize;

pub const HSI_HZ: u64 = 16_000_000;

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub enum ClockSource {
    Hsi,
    Hse,
    Pll,
}

/// Derived clock frequencies. Bus dividers are expressed in HCLK cycles per
/// peripheral clock tick, which is always an integer on the STM32F4.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Clocks {
    pub source: ClockSource,
    pub sysclk: u64,
    pub hclk: u64,
    pub pclk1: u64,
    pub pclk2: u64,
    pub apb1_div: u64,
    pub apb2_div: u64,
    pub tim_apb1_div: u64,
    pub tim_apb2_div: u64,
    pub pll_vco: u64,
}

impl Clocks {
    pub fn reset() -> Self {
        Clocks {
            source: ClockSource::Hsi,
            sysclk: HSI_HZ,
            hclk: HSI_HZ,
            pclk1: HSI_HZ,
            pclk2: HSI_HZ,
            apb1_div: 1,
            apb2_div: 1,
            tim_apb1_div: 1,
            tim_apb2_div: 1,
            pll_vco: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BusId {
    Ahb1,
    Ahb2,
    Apb1,
    Apb2,
}

/// Reset cause flags in RCC_CSR.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ResetCause {
    PowerOn,
    Pin,
    Software,
    IndependentWatchdog,
    Brownout,
}

impl ResetCause {
    pub fn csr_bit(self) -> u32 {
        match self {
            ResetCause::Brownout => 1 << 25,
            ResetCause::Pin => 1 << 26,
            ResetCause::PowerOn => 1 << 27,
            ResetCause::Software => 1 << 28,
            ResetCause::IndependentWatchdog => 1 << 29,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            ResetCause::PowerOn => "power-on",
            ResetCause::Pin => "pin",
            ResetCause::Software => "software",
            ResetCause::IndependentWatchdog => "iwdg",
            ResetCause::Brownout => "brownout",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Rcc {
    pub cr: u32,
    pub pllcfgr: u32,
    pub cfgr: u32,
    pub cir: u32,
    pub rstr: [u32; 5],
    pub ahb1enr: u32,
    pub ahb2enr: u32,
    pub ahb3enr: u32,
    pub apb1enr: u32,
    pub apb2enr: u32,
    pub lpenr: [u32; 5],
    pub bdcr: u32,
    pub csr: u32,
    pub sscgr: u32,
    pub plli2scfgr: u32,
    /// Board crystal frequency (0 = not fitted), including injected drift.
    pub hse_hz: u64,
}

/// Side effects of an RCC register write the SoC must act on.
#[derive(Default, Debug)]
pub struct RccEffect {
    pub clocks_changed: bool,
    /// (bus, bitmask) of peripherals whose reset bit was asserted.
    pub resets: Vec<(BusId, u32)>,
}

impl Rcc {
    pub fn new(hse_hz: u64) -> Self {
        Rcc {
            cr: 0x0000_0083,
            pllcfgr: 0x2400_3010,
            cfgr: 0,
            cir: 0,
            rstr: [0; 5],
            ahb1enr: 0x0010_0000,
            ahb2enr: 0,
            ahb3enr: 0,
            apb1enr: 0,
            apb2enr: 0,
            lpenr: [0x7E67_91FF, 0xF1, 0x1, 0x36FE_C9FF, 0x0007_5F33],
            bdcr: 0,
            csr: 0x0E00_0000,
            sscgr: 0,
            plli2scfgr: 0x2000_3000,
            hse_hz,
        }
    }

    /// System reset: everything except the reset flags and backup domain.
    pub fn reset(&mut self, cause: ResetCause) {
        let csr = self.csr;
        let bdcr = self.bdcr;
        *self = Rcc::new(self.hse_hz);
        self.bdcr = bdcr;
        self.csr = if cause == ResetCause::PowerOn {
            0x0E00_0000 // POR + PIN + BOR flags
        } else {
            (csr & 0xFE00_0000) | cause.csr_bit() | (1 << 26)
        };
    }

    pub fn enabled(&self, bus: BusId, bit: u32) -> bool {
        let reg = match bus {
            BusId::Ahb1 => self.ahb1enr,
            BusId::Ahb2 => self.ahb2enr,
            BusId::Apb1 => self.apb1enr,
            BusId::Apb2 => self.apb2enr,
        };
        reg & (1 << bit) != 0
    }

    pub fn read(&self, off: u32) -> u32 {
        match off {
            0x00 => self.cr,
            0x04 => self.pllcfgr,
            0x08 => self.cfgr,
            0x0C => self.cir,
            0x10 => self.rstr[0],
            0x14 => self.rstr[1],
            0x18 => self.rstr[2],
            0x20 => self.rstr[3],
            0x24 => self.rstr[4],
            0x30 => self.ahb1enr,
            0x34 => self.ahb2enr,
            0x38 => self.ahb3enr,
            0x40 => self.apb1enr,
            0x44 => self.apb2enr,
            0x50 => self.lpenr[0],
            0x54 => self.lpenr[1],
            0x58 => self.lpenr[2],
            0x60 => self.lpenr[3],
            0x64 => self.lpenr[4],
            0x70 => self.bdcr,
            0x74 => self.csr,
            0x80 => self.sscgr,
            0x84 => self.plli2scfgr,
            _ => 0,
        }
    }

    pub fn write(&mut self, off: u32, v: u32) -> RccEffect {
        let mut eff = RccEffect::default();
        let rst = |eff: &mut RccEffect, bus, old: u32, new: u32| {
            let rising = new & !old;
            if rising != 0 {
                eff.resets.push((bus, rising));
            }
        };
        match off {
            0x00 => {
                let mut cr = (self.cr & 0x0A0A_0002) | (v & 0x050D_00F9);
                cr = (cr & !0x0002) | if cr & 1 != 0 { 2 } else { 0 }; // HSIRDY follows HSION
                cr = (cr & !(1 << 17)) | if cr & (1 << 16) != 0 && self.hse_hz > 0 { 1 << 17 } else { 0 };
                cr = (cr & !(1 << 25)) | if cr & (1 << 24) != 0 { 1 << 25 } else { 0 };
                cr = (cr & !(1 << 27)) | if cr & (1 << 26) != 0 { 1 << 27 } else { 0 };
                self.cr = cr;
                eff.clocks_changed = true;
            }
            0x04 => {
                // PLL configuration can only change while the PLL is off.
                if self.cr & (1 << 24) == 0 {
                    self.pllcfgr = v & 0x0F43_7FFF;
                }
            }
            0x08 => {
                self.cfgr = (self.cfgr & 0xC) | (v & 0xFFFF_FCF3);
                eff.clocks_changed = true;
            }
            0x0C => self.cir = v & 0x0000_3F00,
            0x10 => {
                rst(&mut eff, BusId::Ahb1, self.rstr[0], v);
                self.rstr[0] = v;
            }
            0x14 => {
                rst(&mut eff, BusId::Ahb2, self.rstr[1], v);
                self.rstr[1] = v;
            }
            0x18 => self.rstr[2] = v,
            0x20 => {
                rst(&mut eff, BusId::Apb1, self.rstr[3], v);
                self.rstr[3] = v;
            }
            0x24 => {
                rst(&mut eff, BusId::Apb2, self.rstr[4], v);
                self.rstr[4] = v;
            }
            0x30 => self.ahb1enr = v,
            0x34 => self.ahb2enr = v,
            0x38 => self.ahb3enr = v,
            0x40 => self.apb1enr = v,
            0x44 => self.apb2enr = v,
            0x50 => self.lpenr[0] = v,
            0x54 => self.lpenr[1] = v,
            0x58 => self.lpenr[2] = v,
            0x60 => self.lpenr[3] = v,
            0x64 => self.lpenr[4] = v,
            0x70 => {
                let lserdy = if v & 1 != 0 { 2 } else { 0 };
                self.bdcr = (v & !2) | lserdy;
            }
            0x74 => {
                let lsirdy = if v & 1 != 0 { 2 } else { 0 };
                let flags = if v & (1 << 24) != 0 { 0 } else { self.csr & 0xFE00_0000 };
                self.csr = flags | (v & 1) | lsirdy;
            }
            0x80 => self.sscgr = v,
            0x84 => self.plli2scfgr = v,
            _ => {}
        }
        eff
    }

    /// Derive the clock tree, returning problems found in the configuration.
    pub fn compute_clocks(&mut self) -> (Clocks, Vec<String>) {
        let mut problems = Vec::new();
        let pll_src_hz = if self.pllcfgr & (1 << 22) != 0 { self.hse_hz } else { HSI_HZ };
        let m = (self.pllcfgr & 0x3F) as u64;
        let n = ((self.pllcfgr >> 6) & 0x1FF) as u64;
        let p = 2 * (((self.pllcfgr >> 16) & 3) as u64 + 1);
        let pll_on = self.cr & (1 << 25) != 0;
        let (vco, pll_out) = if m >= 2 && n >= 2 {
            let vco_in = pll_src_hz / m;
            let vco = vco_in * n;
            if pll_on {
                if !(950_000..=2_100_000).contains(&vco_in) {
                    problems.push(format!("PLL VCO input {:.2} MHz outside 0.95–2.1 MHz (PLLM={m})", vco_in as f64 / 1e6));
                }
                if !(100_000_000..=432_000_000).contains(&vco) {
                    problems.push(format!("PLL VCO {:.1} MHz outside 100–432 MHz (PLLN={n})", vco as f64 / 1e6));
                }
            }
            (vco, vco / p)
        } else {
            if pll_on {
                problems.push(format!("invalid PLL dividers PLLM={m} PLLN={n}"));
            }
            (0, 0)
        };
        let requested = self.cfgr & 3;
        let (source, sysclk) = match requested {
            1 if self.cr & (1 << 17) != 0 => (ClockSource::Hse, self.hse_hz),
            2 if pll_on && pll_out > 0 => (ClockSource::Pll, pll_out),
            1 | 2 => {
                problems.push("SYSCLK switch requested to a clock that is not ready; staying on HSI".into());
                (ClockSource::Hsi, HSI_HZ)
            }
            _ => (ClockSource::Hsi, HSI_HZ),
        };
        let sws = match source {
            ClockSource::Hsi => 0,
            ClockSource::Hse => 1,
            ClockSource::Pll => 2,
        };
        self.cfgr = (self.cfgr & !0xC) | (sws << 2);
        let hpre = (self.cfgr >> 4) & 0xF;
        let ahb_div: u64 = if hpre < 8 { 1 } else { [2, 4, 8, 16, 64, 128, 256, 512][(hpre - 8) as usize] };
        let apb = |bits: u32| -> u64 { if bits < 4 { 1 } else { 1 << (bits - 3) } };
        let apb1_div = apb((self.cfgr >> 10) & 7);
        let apb2_div = apb((self.cfgr >> 13) & 7);
        let hclk = sysclk / ahb_div;
        if sysclk > 168_000_000 {
            problems.push(format!("SYSCLK {:.1} MHz exceeds the 168 MHz maximum", sysclk as f64 / 1e6));
        }
        if hclk / apb1_div > 42_000_000 {
            problems.push(format!("PCLK1 {:.1} MHz exceeds the 42 MHz APB1 maximum", (hclk / apb1_div) as f64 / 1e6));
        }
        if hclk / apb2_div > 84_000_000 {
            problems.push(format!("PCLK2 {:.1} MHz exceeds the 84 MHz APB2 maximum", (hclk / apb2_div) as f64 / 1e6));
        }
        let tim = |div: u64| if div == 1 { 1 } else { div / 2 };
        (
            Clocks {
                source,
                sysclk,
                hclk,
                pclk1: hclk / apb1_div,
                pclk2: hclk / apb2_div,
                apb1_div,
                apb2_div,
                tim_apb1_div: tim(apb1_div),
                tim_apb2_div: tim(apb2_div),
                pll_vco: vco,
            },
            problems,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pll_168mhz_from_8mhz_hse() {
        let mut rcc = Rcc::new(8_000_000);
        rcc.write(0x00, rcc.cr | (1 << 16));
        assert!(rcc.read(0x00) & (1 << 17) != 0, "HSERDY");
        // M=8, N=336, P=2, Q=7, src=HSE
        rcc.write(0x04, 8 | (336 << 6) | (1 << 22) | (7 << 24)); // PLLP=/2 is encoded as 0
        rcc.write(0x00, rcc.cr | (1 << 24));
        // AHB /1, APB1 /4, APB2 /2, SW=PLL
        rcc.write(0x08, 2 | (0b101 << 10) | (0b100 << 13));
        let (c, problems) = rcc.compute_clocks();
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(c.sysclk, 168_000_000);
        assert_eq!(c.pclk1, 42_000_000);
        assert_eq!(c.pclk2, 84_000_000);
        assert_eq!(c.tim_apb1_div, 2); // TIMxCLK = 84 MHz
        assert_eq!(rcc.read(0x08) & 0xC, 0x8, "SWS=PLL");
    }

    #[test]
    fn missing_crystal_never_ready() {
        let mut rcc = Rcc::new(0);
        rcc.write(0x00, rcc.cr | (1 << 16));
        assert_eq!(rcc.read(0x00) & (1 << 17), 0);
    }
}
