//! ADC1 regular-group conversions and the ADC common block (RM0090 §13).
//! Injected channels and multi-ADC modes are not modelled.

use serde::Serialize;

const SR_AWD: u32 = 1 << 0;
const SR_EOC: u32 = 1 << 1;
const SR_STRT: u32 = 1 << 4;
const SR_OVR: u32 = 1 << 5;

const CR2_ADON: u32 = 1 << 0;
const CR2_CONT: u32 = 1 << 1;
const CR2_EOCS: u32 = 1 << 10;
const CR2_ALIGN: u32 = 1 << 11;
const CR2_SWSTART: u32 = 1 << 30;

const SAMPLE_CYCLES: [u64; 8] = [3, 15, 28, 56, 84, 112, 144, 480];

/// Internal temperature sensor (DS8626 §5.3.22): V25 = 0.76 V, 2.5 mV/°C.
pub fn temp_sensor_volts(temp_c: f64) -> f64 {
    0.76 + 0.0025 * (temp_c - 25.0)
}

pub const VREFINT_VOLTS: f64 = 1.21;

#[derive(Clone, Debug, Serialize)]
pub struct Adc {
    pub sr: u32,
    pub cr1: u32,
    pub cr2: u32,
    pub smpr: [u32; 2],
    pub jofr: [u32; 4],
    pub htr: u32,
    pub ltr: u32,
    pub sqr: [u32; 3],
    pub jsqr: u32,
    pub dr: u32,
    pub ccr: u32,
    seq_pos: usize,
    conv: Option<(u8, u64)>,
    pub apb_div: u64,
    pub conversions: u64,
    /// Last raw 12-bit code per channel (for the UI).
    #[serde(skip)]
    pub last_code: [u16; 19],
}

impl Default for Adc {
    fn default() -> Self {
        Adc {
            sr: 0,
            cr1: 0,
            cr2: 0,
            smpr: [0; 2],
            jofr: [0; 4],
            htr: 0xFFF,
            ltr: 0,
            sqr: [0; 3],
            jsqr: 0,
            dr: 0,
            ccr: 0,
            seq_pos: 0,
            conv: None,
            apb_div: 1,
            conversions: 0,
            last_code: [0; 19],
        }
    }
}

impl Adc {
    pub fn reset(&mut self) {
        let apb = self.apb_div;
        *self = Adc::default();
        self.apb_div = apb;
    }

    pub fn enabled(&self) -> bool {
        self.cr2 & CR2_ADON != 0
    }

    pub fn temp_sensor_enabled(&self) -> bool {
        self.ccr & (1 << 23) != 0
    }

    pub fn seq_len(&self) -> usize {
        (((self.sqr[0] >> 20) & 0xF) + 1) as usize
    }

    pub fn seq_channel(&self, i: usize) -> u8 {
        let (reg, slot) = match i {
            0..=5 => (2, i),
            6..=11 => (1, i - 6),
            _ => (0, i - 12),
        };
        ((self.sqr[reg] >> (5 * slot)) & 0x1F) as u8
    }

    fn resolution_bits(&self) -> u32 {
        [12, 10, 8, 6][((self.cr1 >> 24) & 3) as usize]
    }

    fn sample_time(&self, ch: u8) -> u64 {
        let (reg, slot) = if ch < 10 { (1, ch as u32) } else { (0, ch as u32 - 10) };
        SAMPLE_CYCLES[((self.smpr[reg] >> (3 * slot)) & 7) as usize]
    }

    /// HCLK cycles per ADC clock (PCLK2 / ADCPRE).
    fn adc_div(&self) -> u64 {
        self.apb_div * 2 * (((self.ccr >> 16) & 3) as u64 + 1)
    }

    pub fn conversion_cycles(&self, ch: u8) -> u64 {
        (self.sample_time(ch) + self.resolution_bits() as u64) * self.adc_div()
    }

    pub fn next_event(&self) -> Option<u64> {
        self.conv.map(|c| c.1)
    }

    fn start(&mut self, now: u64) {
        self.seq_pos = 0;
        let ch = self.seq_channel(0);
        self.conv = Some((ch, now + self.conversion_cycles(ch)));
        self.sr |= SR_STRT;
        self.cr2 &= !CR2_SWSTART;
    }

    /// Complete conversions up to `now`. `sample(ch)` returns the input voltage
    /// (including noise); `vdda` is the analog reference.
    pub fn advance(&mut self, now: u64, vdda: f64, sample: &mut dyn FnMut(u8) -> f64, done: &mut Vec<(u64, u8, u16)>) {
        while let Some((ch, t)) = self.conv {
            if t > now {
                break;
            }
            let v = sample(ch);
            let code12 = ((v / vdda.max(0.1)) * 4095.0).round().clamp(0.0, 4095.0) as u16;
            if (ch as usize) < self.last_code.len() {
                self.last_code[ch as usize] = code12;
            }
            let bits = self.resolution_bits();
            let code = (code12 >> (12 - bits)) as u32;
            let eocs = self.cr2 & CR2_EOCS != 0;
            let last = self.seq_pos + 1 >= self.seq_len() || self.cr1 & (1 << 8) == 0;
            if (eocs || last) && self.sr & SR_EOC != 0 && eocs {
                self.sr |= SR_OVR;
            }
            self.dr = if self.cr2 & CR2_ALIGN != 0 { code << (16 - bits) } else { code };
            if eocs || last {
                self.sr |= SR_EOC;
            }
            if self.cr1 & (1 << 23) != 0 {
                let single = self.cr1 & (1 << 9) != 0;
                let watched = !single || (self.cr1 & 0x1F) as u8 == ch;
                if watched && (code12 as u32 > self.htr || (code12 as u32) < self.ltr) {
                    self.sr |= SR_AWD;
                }
            }
            self.conversions += 1;
            done.push((t, ch, code12));
            if !last {
                self.seq_pos += 1;
                let next = self.seq_channel(self.seq_pos);
                self.conv = Some((next, t + self.conversion_cycles(next)));
            } else if self.cr2 & CR2_CONT != 0 && self.enabled() {
                self.start(t);
            } else {
                self.conv = None;
                self.sr &= !SR_STRT;
            }
        }
    }

    pub fn irq_asserted(&self) -> bool {
        (self.sr & SR_EOC != 0 && self.cr1 & (1 << 5) != 0)
            || (self.sr & SR_AWD != 0 && self.cr1 & (1 << 6) != 0)
            || (self.sr & SR_OVR != 0 && self.cr1 & (1 << 26) != 0)
    }

    pub fn read(&mut self, off: u32, side_effects: bool) -> u32 {
        match off {
            0x00 => self.sr,
            0x04 => self.cr1,
            0x08 => self.cr2,
            0x0C => self.smpr[0],
            0x10 => self.smpr[1],
            0x14..=0x20 => self.jofr[((off - 0x14) / 4) as usize],
            0x24 => self.htr,
            0x28 => self.ltr,
            0x2C => self.sqr[0],
            0x30 => self.sqr[1],
            0x34 => self.sqr[2],
            0x38 => self.jsqr,
            0x4C => {
                if side_effects {
                    self.sr &= !SR_EOC;
                }
                self.dr
            }
            _ => 0,
        }
    }

    pub fn write(&mut self, off: u32, v: u32, now: u64) {
        match off {
            0x00 => self.sr &= v | !0x3F,
            0x04 => self.cr1 = v & 0x07C0_FFFF,
            0x08 => {
                let was_on = self.enabled();
                self.cr2 = v & 0x7F7F_0F03;
                if !self.enabled() {
                    self.conv = None;
                    self.sr &= !SR_STRT;
                } else if was_on && v & CR2_SWSTART != 0 && self.conv.is_none() {
                    self.start(now);
                } else if v & CR2_SWSTART != 0 && self.conv.is_none() {
                    // SWSTART in the same write that sets ADON is ignored (tSTAB).
                    self.cr2 &= !CR2_SWSTART;
                }
            }
            0x0C => self.smpr[0] = v & 0x07FF_FFFF,
            0x10 => self.smpr[1] = v & 0x3FFF_FFFF,
            0x14..=0x20 => self.jofr[((off - 0x14) / 4) as usize] = v & 0xFFF,
            0x24 => self.htr = v & 0xFFF,
            0x28 => self.ltr = v & 0xFFF,
            0x2C => self.sqr[0] = v & 0x00FF_FFFF,
            0x30 => self.sqr[1] = v & 0x3FFF_FFFF,
            0x34 => self.sqr[2] = v & 0x3FFF_FFFF,
            0x38 => self.jsqr = v & 0x003F_FFFF,
            _ => {}
        }
    }

    pub fn read_common(&self, off: u32) -> u32 {
        match off {
            0x00 => self.sr & 0x3F,
            0x04 => self.ccr,
            _ => 0,
        }
    }

    pub fn write_common(&mut self, off: u32, v: u32) {
        if off == 0x04 {
            self.ccr = v & 0x00C3_EF1F;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_conversion() {
        let mut a = Adc { apb_div: 2, ..Default::default() };
        a.write(0x08, CR2_ADON, 0);
        a.write(0x34, 1, 0); // SQ1 = ch1
        a.write(0x10, 0b111 << 3, 0); // ch1 480 cycles
        a.write(0x08, CR2_ADON | CR2_SWSTART, 0);
        let conv = a.conversion_cycles(1);
        assert_eq!(conv, (480 + 12) * 4);
        let mut done = vec![];
        a.advance(conv, 3.3, &mut |_| 1.65, &mut done);
        assert_eq!(done, vec![(conv, 1, 2048)]);
        assert!(a.sr & SR_EOC != 0);
        assert_eq!(a.read(0x4C, true), 2048);
        assert_eq!(a.sr & SR_EOC, 0);
    }

    #[test]
    fn brownout_shifts_ratiometric_reading() {
        let mut a = Adc::default();
        a.write(0x08, CR2_ADON, 0);
        a.write(0x34, 17, 0); // VREFINT
        a.write(0x08, CR2_ADON | CR2_SWSTART, 0);
        let mut done = vec![];
        a.advance(u64::MAX / 2, 2.4, &mut |_| VREFINT_VOLTS, &mut done);
        assert_eq!(done[0].2, (1.21f64 / 2.4 * 4095.0).round() as u16);
    }
}
