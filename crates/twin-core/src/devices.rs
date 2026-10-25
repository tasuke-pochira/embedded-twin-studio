//! External devices on the board: sensors on SPI/I2C, LEDs, buttons,
//! potentiometers and the UART console.

use serde::Serialize;
use serde_json::{Value, json};

/// Physical-input keys understood by device models.
pub mod inputs {
    pub const TEMPERATURE_C: &str = "temperature_c";
    pub const ACCEL_G: &str = "accel_g";
}

pub trait SpiDevice: Send {
    fn kind(&self) -> &'static str;
    fn select(&mut self, active: bool);
    fn transfer(&mut self, mosi: u8) -> u8;
    fn state(&self) -> Value;
    fn current_ma(&self) -> f64;
    fn set_input(&mut self, key: &str, value: &Value) -> bool;
}

pub trait I2cDevice: Send {
    fn kind(&self) -> &'static str;
    fn start(&mut self, read: bool) -> bool;
    fn write(&mut self, byte: u8) -> bool;
    fn read(&mut self) -> u8;
    fn stop(&mut self);
    fn state(&self) -> Value;
    fn current_ma(&self) -> f64;
    fn set_input(&mut self, key: &str, value: &Value) -> bool;
}

// ---------------------------------------------------------------- LIS3DSH

/// ST LIS3DSH 3-axis accelerometer (SPI mode, 4-wire).
pub struct Lis3dsh {
    regs: [u8; 0x80],
    addr: u8,
    read: bool,
    first: bool,
    selected: bool,
    accel_g: [f64; 3],
    temp_c: f64,
}

impl Default for Lis3dsh {
    fn default() -> Self {
        let mut regs = [0u8; 0x80];
        regs[0x0D] = 0x21; // INFO1
        regs[0x0F] = 0x3F; // WHO_AM_I
        regs[0x20] = 0x07; // CTRL_REG4: XYZ enabled, power-down
        regs[0x25] = 0x10; // CTRL_REG6: ADD_INC
        Lis3dsh { regs, addr: 0, read: false, first: true, selected: false, accel_g: [0.0, 0.0, 1.0], temp_c: 25.0 }
    }
}

impl Lis3dsh {
    pub fn odr_hz(&self) -> f64 {
        [0.0, 3.125, 6.25, 12.5, 25.0, 50.0, 100.0, 400.0, 800.0, 1600.0][((self.regs[0x20] >> 4) as usize).min(9)]
    }

    fn sensitivity_mg(&self) -> f64 {
        match (self.regs[0x24] >> 3) & 7 {
            0 => 0.06,
            1 => 0.12,
            2 => 0.18,
            3 => 0.24,
            _ => 0.73,
        }
    }

    fn axis_raw(&self, axis: usize) -> i16 {
        if self.odr_hz() == 0.0 || self.regs[0x20] & (1 << axis) == 0 {
            return 0;
        }
        let offset = self.regs[0x10 + axis] as i8 as f64 * 32.0 * self.sensitivity_mg();
        let counts = (self.accel_g[axis] * 1000.0 - offset) / self.sensitivity_mg();
        counts.round().clamp(-32768.0, 32767.0) as i16
    }

    fn reg_read(&self, a: u8) -> u8 {
        match a {
            0x0C => (self.temp_c - 25.0).round().clamp(-128.0, 127.0) as i8 as u8,
            0x27 => {
                if self.odr_hz() > 0.0 {
                    0x0F
                } else {
                    0
                }
            }
            0x28..=0x2D => {
                let axis = ((a - 0x28) / 2) as usize;
                let raw = self.axis_raw(axis) as u16;
                if a & 1 == 0 { raw as u8 } else { (raw >> 8) as u8 }
            }
            _ => self.regs[(a & 0x7F) as usize],
        }
    }

    fn writable(a: u8) -> bool {
        matches!(a, 0x10..=0x12 | 0x19..=0x1B | 0x20..=0x26 | 0x2E | 0x40..=0x7F)
    }
}

impl SpiDevice for Lis3dsh {
    fn kind(&self) -> &'static str {
        "lis3dsh"
    }

    fn select(&mut self, active: bool) {
        self.selected = active;
        self.first = true;
    }

    fn transfer(&mut self, mosi: u8) -> u8 {
        if !self.selected {
            return 0xFF;
        }
        if self.first {
            self.first = false;
            self.read = mosi & 0x80 != 0;
            self.addr = mosi & 0x7F;
            return 0xFF;
        }
        let a = self.addr;
        let out = if self.read {
            self.reg_read(a)
        } else {
            if Self::writable(a) {
                self.regs[a as usize] = mosi;
            }
            0xFF
        };
        if self.regs[0x25] & 0x10 != 0 {
            self.addr = (self.addr + 1) & 0x7F;
        }
        out
    }

    fn state(&self) -> Value {
        json!({
            "odr_hz": self.odr_hz(),
            "accel_g": self.accel_g,
            "raw": [self.axis_raw(0), self.axis_raw(1), self.axis_raw(2)],
            "ctrl_reg4": self.regs[0x20],
        })
    }

    fn current_ma(&self) -> f64 {
        let odr = self.odr_hz();
        if odr == 0.0 { 0.002 } else { 0.011 + 0.000_134 * odr }
    }

    fn set_input(&mut self, key: &str, value: &Value) -> bool {
        match key {
            inputs::ACCEL_G => {
                if let Some(arr) = value.as_array() {
                    for (i, v) in arr.iter().take(3).enumerate() {
                        self.accel_g[i] = v.as_f64().unwrap_or(0.0);
                    }
                    return true;
                }
                false
            }
            inputs::TEMPERATURE_C => {
                self.temp_c = value.as_f64().unwrap_or(25.0);
                true
            }
            _ => false,
        }
    }
}

// ---------------------------------------------------------------- TMP102

/// TI TMP102 digital temperature sensor.
pub struct Tmp102 {
    pointer: u8,
    regs: [u16; 4],
    write_index: u8,
    read_index: u8,
    temp_c: f64,
}

impl Default for Tmp102 {
    fn default() -> Self {
        let mut t = Tmp102 { pointer: 0, regs: [0, 0x60A0, 0x4B00, 0x5000], write_index: 0, read_index: 0, temp_c: 25.0 };
        t.convert();
        t
    }
}

impl Tmp102 {
    fn shutdown(&self) -> bool {
        self.regs[1] & 0x0100 != 0
    }

    fn convert(&mut self) {
        let counts = (self.temp_c / 0.0625).round().clamp(-2048.0, 2047.0) as i16;
        self.regs[0] = (counts << 4) as u16;
        // Comparator-mode alert flag (AL, active low by default).
        let t = self.regs[0] as i16;
        let al = if t >= self.regs[3] as i16 {
            0
        } else if t < self.regs[2] as i16 {
            1
        } else {
            (self.regs[1] >> 5) & 1
        };
        self.regs[1] = (self.regs[1] & !0x0020) | (al << 5);
    }
}

impl I2cDevice for Tmp102 {
    fn kind(&self) -> &'static str {
        "tmp102"
    }

    fn start(&mut self, _read: bool) -> bool {
        self.write_index = 0;
        self.read_index = 0;
        true
    }

    fn write(&mut self, byte: u8) -> bool {
        if self.write_index == 0 {
            self.pointer = byte & 3;
        } else if self.pointer != 0 {
            let r = &mut self.regs[self.pointer as usize];
            *r = if self.write_index == 1 { (*r & 0x00FF) | ((byte as u16) << 8) } else { (*r & 0xFF00) | byte as u16 };
            if self.pointer == 1 && self.write_index == 1 && byte & 0x80 != 0 && self.shutdown() {
                self.convert(); // one-shot
            }
        }
        self.write_index = self.write_index.saturating_add(1);
        true
    }

    fn read(&mut self) -> u8 {
        if !self.shutdown() {
            self.convert();
        }
        let v = self.regs[self.pointer as usize];
        let b = if self.read_index.is_multiple_of(2) { (v >> 8) as u8 } else { v as u8 };
        self.read_index = self.read_index.wrapping_add(1);
        b
    }

    fn stop(&mut self) {}

    fn state(&self) -> Value {
        json!({ "temperature_c": self.temp_c, "register": self.regs[0], "config": self.regs[1], "shutdown": self.shutdown() })
    }

    fn current_ma(&self) -> f64 {
        if self.shutdown() { 0.0005 } else { 0.010 }
    }

    fn set_input(&mut self, key: &str, value: &Value) -> bool {
        if key == inputs::TEMPERATURE_C {
            self.temp_c = value.as_f64().unwrap_or(25.0);
            if !self.shutdown() {
                self.convert();
            }
            return true;
        }
        false
    }
}

// ---------------------------------------------------------------- slots

/// Injected device-level faults.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DeviceFault {
    #[default]
    None,
    /// Device absent from the bus: I2C NACKs, SPI MISO floats high.
    Disconnected,
    /// MISO / read data stuck at a value.
    StuckData { value: u8 },
}

pub struct SpiSlot {
    pub id: String,
    pub spi: u8,
    pub cs: (u8, u8),
    /// SCK, MISO, MOSI pins.
    pub pins: [(u8, u8); 3],
    pub selected: bool,
    pub fault: DeviceFault,
    pub dev: Box<dyn SpiDevice>,
}

pub struct I2cSlot {
    pub id: String,
    pub i2c: u8,
    pub address: u8,
    /// SCL, SDA pins.
    pub pins: [(u8, u8); 2],
    pub fault: DeviceFault,
    pub dev: Box<dyn I2cDevice>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Led {
    pub id: String,
    pub label: String,
    pub color: String,
    pub pin: (u8, u8),
    pub active_high: bool,
    pub resistor_ohm: f64,
    pub vf: f64,
}

impl Led {
    /// Forward current when lit at supply `vdd`.
    pub fn on_current_ma(&self, vdd: f64) -> f64 {
        ((vdd - self.vf).max(0.0) / self.resistor_ohm) * 1000.0
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Button {
    pub id: String,
    pub label: String,
    pub pin: (u8, u8),
    pub active_high: bool,
    pub pressed: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Pot {
    pub id: String,
    pub label: String,
    pub pin: (u8, u8),
    pub volts: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Console {
    pub id: String,
    /// USART number (1, 2, 3, 6).
    pub usart: u8,
    pub baud: u32,
    pub tx: (u8, u8),
    pub rx: (u8, u8),
}

#[derive(Default)]
pub struct Devices {
    pub leds: Vec<Led>,
    pub buttons: Vec<Button>,
    pub pots: Vec<Pot>,
    pub consoles: Vec<Console>,
    pub spi: Vec<SpiSlot>,
    pub i2c: Vec<I2cSlot>,
}

pub fn make_spi_device(kind: &str) -> Option<Box<dyn SpiDevice>> {
    match kind {
        "lis3dsh" => Some(Box::new(Lis3dsh::default())),
        _ => None,
    }
}

pub fn make_i2c_device(kind: &str) -> Option<Box<dyn I2cDevice>> {
    match kind {
        "tmp102" => Some(Box::new(Tmp102::default())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lis3dsh_whoami_and_axes() {
        let mut d = Lis3dsh::default();
        d.select(true);
        d.transfer(0x80 | 0x0F);
        assert_eq!(d.transfer(0), 0x3F);
        d.select(false);
        // Power up: CTRL_REG4 = 0x67 (100 Hz, XYZ)
        d.select(true);
        d.transfer(0x20);
        d.transfer(0x67);
        d.select(false);
        d.set_input(inputs::ACCEL_G, &json!([0.0, -0.5, 1.0]));
        d.select(true);
        d.transfer(0x80 | 0x28);
        let raw: Vec<u8> = (0..6).map(|_| d.transfer(0)).collect();
        d.select(false);
        let y = i16::from_le_bytes([raw[2], raw[3]]);
        let z = i16::from_le_bytes([raw[4], raw[5]]);
        assert_eq!(y, (-500.0f64 / 0.06).round() as i16);
        assert_eq!(z, (1000.0f64 / 0.06).round() as i16);
    }

    #[test]
    fn tmp102_reads_temperature() {
        let mut t = Tmp102::default();
        t.set_input(inputs::TEMPERATURE_C, &json!(31.25));
        assert!(t.start(false));
        t.write(0x00);
        t.stop();
        t.start(true);
        let msb = t.read();
        let lsb = t.read();
        let raw = ((msb as i16) << 8 | lsb as i16) >> 4;
        assert_eq!(raw as f64 * 0.0625, 31.25);
    }
}
