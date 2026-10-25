//! GPIO ports with electrical pin resolution (RM0090 §8).

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum PinMode {
    Input,
    Output,
    Alternate(u8),
    Analog,
}

#[derive(Clone, Debug, Serialize)]
pub struct Gpio {
    pub port: u8,
    pub moder: u32,
    pub otyper: u32,
    pub ospeedr: u32,
    pub pupdr: u32,
    pub odr: u32,
    pub lckr: u32,
    pub afr: [u32; 2],
    lock_seq: u8,
    /// Level driven onto the pin by external circuitry (`None` = high impedance).
    #[serde(skip)]
    pub ext_drive: [Option<bool>; 16],
    /// External pull resistor on the board.
    #[serde(skip)]
    pub ext_pull: [Option<bool>; 16],
    /// Level driven by the alternate-function peripheral output, if any.
    #[serde(skip)]
    pub af_out: [Option<bool>; 16],
    /// Analog voltage presented to the pin.
    #[serde(skip)]
    pub analog: [f32; 16],
    /// Resolved pin levels.
    pub level: u16,
}

impl Gpio {
    pub fn new(port: u8) -> Self {
        let (moder, pupdr, ospeedr) = match port {
            0 => (0xA800_0000, 0x6400_0000, 0x0C00_0000),
            1 => (0x0000_0280, 0x0000_0100, 0x0000_00C0),
            _ => (0, 0, 0),
        };
        Gpio {
            port,
            moder,
            otyper: 0,
            ospeedr,
            pupdr,
            odr: 0,
            lckr: 0,
            afr: [0; 2],
            lock_seq: 0,
            ext_drive: [None; 16],
            ext_pull: [None; 16],
            af_out: [None; 16],
            analog: [0.0; 16],
            level: 0,
        }
    }

    /// Reset registers while keeping the board-side electrical state.
    pub fn reset(&mut self) {
        let mut fresh = Gpio::new(self.port);
        fresh.ext_drive = self.ext_drive;
        fresh.ext_pull = self.ext_pull;
        fresh.analog = self.analog;
        fresh.level = self.level;
        *self = fresh;
    }

    pub fn mode(&self, pin: u8) -> PinMode {
        match (self.moder >> (2 * pin)) & 3 {
            0 => PinMode::Input,
            1 => PinMode::Output,
            2 => PinMode::Alternate(((self.afr[(pin / 8) as usize] >> (4 * (pin % 8))) & 0xF) as u8),
            _ => PinMode::Analog,
        }
    }

    pub fn open_drain(&self, pin: u8) -> bool {
        self.otyper & (1 << pin) != 0
    }

    fn internal_pull(&self, pin: u8) -> Option<bool> {
        match (self.pupdr >> (2 * pin)) & 3 {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        }
    }

    /// Level the pin settles at when nothing drives it actively.
    fn passive_level(&self, pin: u8) -> bool {
        let p = pin as usize;
        self.ext_drive[p].or(self.ext_pull[p]).or(self.internal_pull(pin)).unwrap_or(false)
    }

    fn pin_level(&self, pin: u8) -> bool {
        let p = pin as usize;
        let driven = |out: bool| {
            if self.open_drain(pin) && out {
                self.passive_level(pin)
            } else if self.open_drain(pin) {
                false
            } else {
                out
            }
        };
        match self.mode(pin) {
            PinMode::Output => driven(self.odr & (1 << pin) != 0),
            PinMode::Alternate(_) => match self.af_out[p] {
                Some(out) => driven(out),
                None => self.passive_level(pin),
            },
            PinMode::Input | PinMode::Analog => self.passive_level(pin),
        }
    }

    /// Pins where the MCU actively drives against an external driver.
    pub fn contention(&self) -> u16 {
        let mut m = 0;
        for pin in 0..16u8 {
            let p = pin as usize;
            let Some(ext) = self.ext_drive[p] else { continue };
            let mcu = match self.mode(pin) {
                PinMode::Output => Some(self.odr & (1 << pin) != 0),
                PinMode::Alternate(_) => self.af_out[p],
                _ => None,
            };
            if let Some(out) = mcu {
                let actively_driven = !self.open_drain(pin) || !out;
                if actively_driven && out != ext {
                    m |= 1 << pin;
                }
            }
        }
        m
    }

    /// Recompute pin levels; returns the mask of pins that changed.
    pub fn resolve(&mut self) -> u16 {
        let mut level = 0u16;
        for pin in 0..16u8 {
            if self.pin_level(pin) {
                level |= 1 << pin;
            }
        }
        let changed = level ^ self.level;
        self.level = level;
        changed
    }

    pub fn idr(&self) -> u32 {
        let mut v = self.level as u32;
        for pin in 0..16u8 {
            if self.mode(pin) == PinMode::Analog {
                v &= !(1 << pin);
            }
        }
        v
    }

    pub fn read(&mut self, off: u32, side_effects: bool) -> u32 {
        match off {
            0x00 => self.moder,
            0x04 => self.otyper,
            0x08 => self.ospeedr,
            0x0C => self.pupdr,
            0x10 => self.idr(),
            0x14 => self.odr,
            0x18 => 0,
            0x1C => {
                if side_effects && self.lock_seq == 3 {
                    self.lock_seq = 4;
                } else if side_effects && self.lock_seq == 4 {
                    self.lock_seq = 0;
                }
                self.lckr
            }
            0x20 => self.afr[0],
            0x24 => self.afr[1],
            _ => 0,
        }
    }

    /// Write `v` under byte-lane `mask`. Locked configuration bits are preserved.
    pub fn write(&mut self, off: u32, v: u32, mask: u32) {
        let locked = if self.lckr & (1 << 16) != 0 { self.lckr & 0xFFFF } else { 0 };
        let lock2 = spread2(locked);
        let lock4 = |half: usize| -> u32 {
            let mut m = 0;
            for i in 0..8 {
                if locked & (1 << (i + 8 * half)) != 0 {
                    m |= 0xF << (4 * i);
                }
            }
            m
        };
        let merge = |old: u32, lockmask: u32| -> u32 {
            let m = mask & !lockmask;
            (old & !m) | (v & m)
        };
        match off {
            0x00 => self.moder = merge(self.moder, lock2),
            0x04 => self.otyper = merge(self.otyper, locked) & 0xFFFF,
            0x08 => self.ospeedr = merge(self.ospeedr, lock2),
            0x0C => self.pupdr = merge(self.pupdr, lock2),
            0x14 => self.odr = merge(self.odr, 0) & 0xFFFF,
            0x18 => {
                let v = v & mask;
                let set = v & 0xFFFF;
                let reset = (v >> 16) & !set;
                self.odr = (self.odr | set) & !reset & 0xFFFF;
            }
            0x1C => {
                // Lock key sequence: LCKK=1, LCKK=0, LCKK=1 (same LCK bits), then read, read.
                let lckk = v & (1 << 16) != 0;
                self.lock_seq = match (self.lock_seq, lckk) {
                    (0, true) => 1,
                    (1, false) => 2,
                    (2, true) => {
                        self.lckr = v & 0x1_FFFF;
                        3
                    }
                    _ => 0,
                };
                if self.lock_seq != 3 && self.lckr & (1 << 16) == 0 {
                    self.lckr = v & 0xFFFF;
                }
            }
            0x20 => self.afr[0] = merge(self.afr[0], lock4(0)),
            0x24 => self.afr[1] = merge(self.afr[1], lock4(1)),
            _ => {}
        }
    }
}

fn spread2(bits16: u32) -> u32 {
    let mut m = 0;
    for i in 0..16 {
        if bits16 & (1 << i) != 0 {
            m |= 3 << (2 * i);
        }
    }
    m
}

/// "PA5" → (0, 5)
pub fn parse_pin(name: &str) -> Option<(u8, u8)> {
    let name = name.trim().to_ascii_uppercase();
    let rest = name.strip_prefix('P')?;
    let mut chars = rest.chars();
    let port = chars.next()?;
    if !('A'..='I').contains(&port) {
        return None;
    }
    let pin: u8 = chars.as_str().parse().ok()?;
    (pin < 16).then_some((port as u8 - b'A', pin))
}

pub fn pin_name(port: u8, pin: u8) -> String {
    format!("P{}{}", (b'A' + port) as char, pin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bsrr_set_wins_over_reset() {
        let mut g = Gpio::new(3);
        g.write(0x00, 1 << 24, 0xFFFF_FFFF); // PD12 output
        g.write(0x18, (1 << 12) | (1 << 28), 0xFFFF_FFFF);
        assert_eq!(g.odr, 1 << 12);
        g.resolve();
        assert_eq!(g.level & (1 << 12), 1 << 12);
        // Half-word write to the upper half (legacy BSRRH) resets the pin.
        g.write(0x18, 1 << 28, 0xFFFF_0000);
        assert_eq!(g.odr, 0);
    }

    #[test]
    fn input_resolution_and_contention() {
        let mut g = Gpio::new(0);
        g.write(0x00, 0, 0xFFFF_FFFF);
        g.write(0x0C, 0, 0xFFFF_FFFF);
        g.ext_pull[0] = Some(false);
        g.resolve();
        assert_eq!(g.idr() & 1, 0);
        g.ext_drive[0] = Some(true);
        g.resolve();
        assert_eq!(g.idr() & 1, 1);
        // Drive PA0 low as push-pull output while the button holds it high.
        g.write(0x00, 1, 0x3);
        assert_eq!(g.contention(), 1);
    }

    #[test]
    fn open_drain_needs_pullup() {
        let mut g = Gpio::new(1);
        g.write(0x00, 1 << 12, 0xFFFF_FFFF);
        g.write(0x04, 1 << 6, 0xFFFF_FFFF);
        g.write(0x14, 1 << 6, 0xFFFF_FFFF);
        g.resolve();
        assert_eq!(g.level & (1 << 6), 0, "released OD line floats low without pull-up");
        g.ext_pull[6] = Some(true);
        g.resolve();
        assert_eq!(g.level & (1 << 6), 1 << 6);
    }

    #[test]
    fn lock_sequence_freezes_moder() {
        let mut g = Gpio::new(2);
        g.write(0x1C, (1 << 16) | 1, 0xFFFF_FFFF);
        g.write(0x1C, 1, 0xFFFF_FFFF);
        g.write(0x1C, (1 << 16) | 1, 0xFFFF_FFFF);
        g.read(0x1C, true);
        g.write(0x00, 0xFFFF_FFFF, 0xFFFF_FFFF);
        assert_eq!(g.moder & 3, 0, "pin 0 locked");
        assert_eq!(g.moder >> 2, 0x3FFF_FFFF);
    }

    #[test]
    fn pin_names() {
        assert_eq!(parse_pin("PD12"), Some((3, 12)));
        assert_eq!(parse_pin("pa0"), Some((0, 0)));
        assert_eq!(parse_pin("PZ1"), None);
        assert_eq!(pin_name(4, 3), "PE3");
    }
}
