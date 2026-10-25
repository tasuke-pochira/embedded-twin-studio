//! SPI master (RM0090 §28). Slave mode and I2S are not modelled.

use serde::Serialize;

const SR_RXNE: u32 = 1 << 0;
const SR_TXE: u32 = 1 << 1;
const SR_MODF: u32 = 1 << 5;
const SR_OVR: u32 = 1 << 6;
const SR_BSY: u32 = 1 << 7;

#[derive(Clone, Debug, Serialize)]
pub struct Spi {
    pub num: u8,
    pub cr1: u32,
    pub cr2: u32,
    pub sr: u32,
    rx: u16,
    txbuf: Option<u16>,
    xfer: Option<(u16, u64)>,
    pub crcpr: u32,
    pub i2scfgr: u32,
    pub i2spr: u32,
    sr_read: bool,
    pub apb_div: u64,
    pub transfers: u64,
}

/// A completed frame exchange.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpiDone {
    pub cycle: u64,
    pub mosi: u16,
    pub miso: u16,
}

impl Spi {
    pub fn new(num: u8) -> Self {
        Spi {
            num,
            cr1: 0,
            cr2: 0,
            sr: SR_TXE,
            rx: 0,
            txbuf: None,
            xfer: None,
            crcpr: 7,
            i2scfgr: 0,
            i2spr: 2,
            sr_read: false,
            apb_div: 1,
            transfers: 0,
        }
    }

    pub fn reset(&mut self) {
        let apb = self.apb_div;
        *self = Spi::new(self.num);
        self.apb_div = apb;
    }

    pub fn master_enabled(&self) -> bool {
        self.cr1 & 0x44 == 0x44
    }

    fn sixteen_bit(&self) -> bool {
        self.cr1 & (1 << 11) != 0
    }

    /// SCK frequency in Hz for a given PCLK.
    pub fn sck_hz(&self, pclk: u64) -> u64 {
        pclk >> (((self.cr1 >> 3) & 7) + 1)
    }

    pub fn frame_cycles(&self) -> u64 {
        let bits = if self.sixteen_bit() { 16 } else { 8 };
        bits * (2u64 << ((self.cr1 >> 3) & 7)) * self.apb_div
    }

    pub fn next_event(&self) -> Option<u64> {
        self.xfer.map(|x| x.1)
    }

    /// Complete transfers up to `now`; `exchange` shifts one byte through the
    /// selected slave and returns MISO.
    pub fn advance(&mut self, now: u64, exchange: &mut dyn FnMut(u8) -> u8, done: &mut Vec<SpiDone>) {
        while let Some((tx, t)) = self.xfer {
            if t > now {
                break;
            }
            let lsb_first = self.cr1 & (1 << 7) != 0;
            let miso = if self.sixteen_bit() {
                let (first, second) = if lsb_first { (tx as u8, (tx >> 8) as u8) } else { ((tx >> 8) as u8, tx as u8) };
                let a = exchange(first) as u16;
                let b = exchange(second) as u16;
                if lsb_first { a | (b << 8) } else { (a << 8) | b }
            } else {
                exchange(tx as u8) as u16
            };
            if self.sr & SR_RXNE != 0 {
                self.sr |= SR_OVR;
            } else {
                self.rx = miso;
                self.sr |= SR_RXNE;
            }
            self.transfers += 1;
            done.push(SpiDone { cycle: t, mosi: tx, miso });
            match self.txbuf.take() {
                Some(next) => {
                    self.xfer = Some((next, t + self.frame_cycles()));
                    self.sr |= SR_TXE;
                }
                None => {
                    self.xfer = None;
                    self.sr &= !SR_BSY;
                }
            }
        }
    }

    pub fn irq_asserted(&self) -> bool {
        (self.sr & SR_TXE != 0 && self.cr2 & (1 << 7) != 0)
            || (self.sr & SR_RXNE != 0 && self.cr2 & (1 << 6) != 0)
            || (self.sr & (SR_OVR | SR_MODF) != 0 && self.cr2 & (1 << 5) != 0)
    }

    pub fn read(&mut self, off: u32, side_effects: bool) -> u32 {
        match off {
            0x00 => self.cr1,
            0x04 => self.cr2,
            0x08 => {
                if side_effects {
                    self.sr_read = true;
                }
                self.sr
            }
            0x0C => {
                if side_effects {
                    self.sr &= !SR_RXNE;
                    if self.sr_read {
                        self.sr &= !SR_OVR;
                    }
                    self.sr_read = false;
                }
                self.rx as u32
            }
            0x10 => self.crcpr,
            0x1C => self.i2scfgr,
            0x20 => self.i2spr,
            _ => 0,
        }
    }

    /// Returns true when DR was written while the SPI is not an enabled master.
    pub fn write(&mut self, off: u32, v: u32, now: u64) -> bool {
        match off {
            0x00 => self.cr1 = v & 0xFFFF,
            0x04 => self.cr2 = v & 0xF7,
            0x08 => self.sr &= !(!v & (1 << 4)),
            0x0C => {
                let data = (v & 0xFFFF) as u16;
                if !self.master_enabled() {
                    return true;
                }
                if self.xfer.is_none() {
                    self.xfer = Some((data, now + self.frame_cycles()));
                    self.sr |= SR_TXE | SR_BSY;
                } else {
                    self.txbuf = Some(data);
                    self.sr &= !SR_TXE;
                }
            }
            0x10 => self.crcpr = v & 0xFFFF,
            0x1C => self.i2scfgr = v,
            0x20 => self.i2spr = v,
            _ => {}
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn master_exchange_timing() {
        let mut s = Spi::new(1);
        s.apb_div = 2;
        s.write(0x00, 0x44 | (2 << 3), 0); // master, enable, BR=/8
        assert_eq!(s.frame_cycles(), 8 * 8 * 2);
        s.write(0x0C, 0x8F, 0);
        let mut done = vec![];
        let mut slave = |b: u8| b ^ 0xFF;
        s.advance(127, &mut slave, &mut done);
        assert!(done.is_empty());
        s.advance(128, &mut slave, &mut done);
        assert_eq!(done[0].miso, 0x70);
        assert_eq!(s.read(0x0C, true), 0x70);
        assert_eq!(s.sr & SR_BSY, 0);
    }
}
