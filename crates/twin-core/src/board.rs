//! Board description ("schematic import"): which devices hang off which MCU
//! pins and buses, plus the PCB layout used by the Studio views.

use crate::devices::*;
use crate::periph::gpio::parse_pin;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardConfig {
    pub board: BoardInfo,
    #[serde(default)]
    pub layout: Layout,
    #[serde(default)]
    pub leds: Vec<LedCfg>,
    #[serde(default)]
    pub buttons: Vec<ButtonCfg>,
    #[serde(default)]
    pub pots: Vec<PotCfg>,
    #[serde(default)]
    pub consoles: Vec<ConsoleCfg>,
    #[serde(default)]
    pub spi_devices: Vec<SpiDevCfg>,
    #[serde(default)]
    pub i2c_devices: Vec<I2cDevCfg>,
    #[serde(default)]
    pub pullups: Vec<PullCfg>,
    #[serde(default)]
    pub power: PowerCfg,
    #[serde(default)]
    pub thermal: ThermalCfg,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardInfo {
    pub name: String,
    #[serde(default = "default_mcu")]
    pub mcu: String,
    #[serde(default)]
    pub description: String,
    /// Crystal frequency in Hz; 0 when no HSE crystal is fitted.
    #[serde(default)]
    pub hse_hz: u64,
    #[serde(default = "default_vdd")]
    pub vdd: f64,
    #[serde(default = "default_lsi")]
    pub lsi_hz: u64,
    /// Brown-out reset threshold (BOR level, volts).
    #[serde(default = "default_bor")]
    pub bor_threshold_v: f64,
}

fn default_mcu() -> String {
    "STM32F407VG".into()
}
fn default_vdd() -> f64 {
    3.3
}
fn default_lsi() -> u64 {
    32_000
}
fn default_bor() -> f64 {
    2.1
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    #[serde(default = "default_w")]
    pub width_mm: f64,
    #[serde(default = "default_h")]
    pub height_mm: f64,
    #[serde(default)]
    pub mcu_at: [f64; 2],
    #[serde(default = "default_mcu_size")]
    pub mcu_size_mm: f64,
    #[serde(default = "default_board_color")]
    pub color: String,
}

fn default_w() -> f64 {
    100.0
}
fn default_h() -> f64 {
    70.0
}
fn default_mcu_size() -> f64 {
    14.0
}
fn default_board_color() -> String {
    "#0f5132".into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LedCfg {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default = "default_led_color")]
    pub color: String,
    pub pin: String,
    #[serde(default = "default_true")]
    pub active_high: bool,
    #[serde(default = "default_r")]
    pub resistor_ohm: f64,
    #[serde(default = "default_vf")]
    pub vf: f64,
    #[serde(default)]
    pub at: [f64; 2],
}

fn default_led_color() -> String {
    "#22c55e".into()
}
fn default_true() -> bool {
    true
}
fn default_r() -> f64 {
    680.0
}
fn default_vf() -> f64 {
    2.0
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ButtonCfg {
    pub id: String,
    #[serde(default)]
    pub label: String,
    pub pin: String,
    #[serde(default = "default_true")]
    pub active_high: bool,
    /// Board pull resistor: "up", "down" or "none".
    #[serde(default = "default_pull")]
    pub pull: String,
    #[serde(default)]
    pub at: [f64; 2],
}

fn default_pull() -> String {
    "down".into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PotCfg {
    pub id: String,
    #[serde(default)]
    pub label: String,
    pub pin: String,
    #[serde(default)]
    pub initial_volts: f64,
    #[serde(default)]
    pub at: [f64; 2],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsoleCfg {
    pub id: String,
    pub usart: u8,
    #[serde(default = "default_baud")]
    pub baud: u32,
    pub tx: String,
    pub rx: String,
    #[serde(default)]
    pub at: [f64; 2],
}

fn default_baud() -> u32 {
    115_200
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpiDevCfg {
    pub id: String,
    pub kind: String,
    pub spi: u8,
    pub cs: String,
    pub sck: String,
    pub miso: String,
    pub mosi: String,
    #[serde(default)]
    pub at: [f64; 2],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct I2cDevCfg {
    pub id: String,
    pub kind: String,
    pub i2c: u8,
    pub address: u8,
    pub scl: String,
    pub sda: String,
    #[serde(default)]
    pub at: [f64; 2],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PullCfg {
    pub pin: String,
    /// "up" or "down"
    pub to: String,
}

/// Board-level power parameters for the power model.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PowerCfg {
    /// Regulator / supervisor quiescent current, mA.
    #[serde(default = "default_quiescent")]
    pub quiescent_ma: f64,
    /// Battery capacity for runtime estimates, mAh.
    #[serde(default = "default_battery")]
    pub battery_mah: f64,
}

impl Default for PowerCfg {
    fn default() -> Self {
        PowerCfg { quiescent_ma: default_quiescent(), battery_mah: default_battery() }
    }
}

fn default_quiescent() -> f64 {
    0.08
}
fn default_battery() -> f64 {
    2000.0
}

/// Lumped thermal network parameters.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThermalCfg {
    /// Junction-to-ambient thermal resistance, °C/W (LQFP100: 43).
    #[serde(default = "default_rth")]
    pub rth_ja: f64,
    /// Die + package heat capacity, J/°C.
    #[serde(default = "default_cth")]
    pub cth_j_per_c: f64,
    /// Board sensor coupling to the die temperature rise (0..1).
    #[serde(default = "default_coupling")]
    pub board_coupling: f64,
    #[serde(default = "default_board_tau")]
    pub board_tau_s: f64,
}

impl Default for ThermalCfg {
    fn default() -> Self {
        ThermalCfg {
            rth_ja: default_rth(),
            cth_j_per_c: default_cth(),
            board_coupling: default_coupling(),
            board_tau_s: default_board_tau(),
        }
    }
}

fn default_rth() -> f64 {
    43.0
}
fn default_cth() -> f64 {
    0.15
}
fn default_coupling() -> f64 {
    0.35
}
fn default_board_tau() -> f64 {
    20.0
}

#[derive(Debug)]
pub struct BoardError(pub String);

impl std::fmt::Display for BoardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BoardError {}

fn pin(name: &str, what: &str) -> Result<(u8, u8), BoardError> {
    parse_pin(name).ok_or_else(|| BoardError(format!("{what}: invalid pin name '{name}'")))
}

pub const DEFAULT_BOARD_TOML: &str = include_str!("../../../boards/twinboard-f407.toml");

impl BoardConfig {
    pub fn from_toml(text: &str) -> Result<BoardConfig, BoardError> {
        let cfg: BoardConfig = toml::from_str(text).map_err(|e| BoardError(format!("board file: {e}")))?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn default_board() -> BoardConfig {
        BoardConfig::from_toml(DEFAULT_BOARD_TOML).expect("bundled board file is valid")
    }

    pub fn validate(&self) -> Result<(), BoardError> {
        if !self.board.mcu.to_ascii_uppercase().starts_with("STM32F407") && !self.board.mcu.to_ascii_uppercase().starts_with("STM32F405") {
            return Err(BoardError(format!("unsupported MCU '{}': only STM32F405/407 are modelled", self.board.mcu)));
        }
        let mut used = std::collections::BTreeMap::new();
        let mut claim = |p: &str, who: &str| -> Result<(), BoardError> {
            let key = pin(p, who)?;
            if let Some(prev) = used.insert(key, who.to_string()) {
                return Err(BoardError(format!("pin {p} used by both {prev} and {who}")));
            }
            Ok(())
        };
        for l in &self.leds {
            claim(&l.pin, &l.id)?;
        }
        for b in &self.buttons {
            claim(&b.pin, &b.id)?;
        }
        for p in &self.pots {
            claim(&p.pin, &p.id)?;
        }
        for c in &self.consoles {
            if ![1, 2, 3, 6].contains(&c.usart) {
                return Err(BoardError(format!("{}: USART{} is not modelled (1, 2, 3, 6)", c.id, c.usart)));
            }
            claim(&c.tx, &format!("{}.tx", c.id))?;
            claim(&c.rx, &format!("{}.rx", c.id))?;
        }
        for s in &self.spi_devices {
            if !(1..=3).contains(&s.spi) {
                return Err(BoardError(format!("{}: SPI{} does not exist", s.id, s.spi)));
            }
            if make_spi_device(&s.kind).is_none() {
                return Err(BoardError(format!("{}: unknown SPI device kind '{}'", s.id, s.kind)));
            }
            claim(&s.cs, &format!("{}.cs", s.id))?;
            for (n, p) in [("sck", &s.sck), ("miso", &s.miso), ("mosi", &s.mosi)] {
                pin(p, &format!("{}.{n}", s.id))?;
            }
        }
        for d in &self.i2c_devices {
            if !(1..=3).contains(&d.i2c) {
                return Err(BoardError(format!("{}: I2C{} does not exist", d.id, d.i2c)));
            }
            if make_i2c_device(&d.kind).is_none() {
                return Err(BoardError(format!("{}: unknown I2C device kind '{}'", d.id, d.kind)));
            }
            pin(&d.scl, &d.id)?;
            pin(&d.sda, &d.id)?;
        }
        Ok(())
    }

    pub fn build_devices(&self) -> Devices {
        let p = |s: &str| parse_pin(s).expect("validated");
        Devices {
            leds: self
                .leds
                .iter()
                .map(|l| Led {
                    id: l.id.clone(),
                    label: l.label.clone(),
                    color: l.color.clone(),
                    pin: p(&l.pin),
                    active_high: l.active_high,
                    resistor_ohm: l.resistor_ohm,
                    vf: l.vf,
                })
                .collect(),
            buttons: self
                .buttons
                .iter()
                .map(|b| Button { id: b.id.clone(), label: b.label.clone(), pin: p(&b.pin), active_high: b.active_high, pressed: false })
                .collect(),
            pots: self
                .pots
                .iter()
                .map(|x| Pot { id: x.id.clone(), label: x.label.clone(), pin: p(&x.pin), volts: x.initial_volts })
                .collect(),
            consoles: self
                .consoles
                .iter()
                .map(|c| Console { id: c.id.clone(), usart: c.usart, baud: c.baud, tx: p(&c.tx), rx: p(&c.rx) })
                .collect(),
            spi: self
                .spi_devices
                .iter()
                .map(|s| SpiSlot {
                    id: s.id.clone(),
                    spi: s.spi,
                    cs: p(&s.cs),
                    pins: [p(&s.sck), p(&s.miso), p(&s.mosi)],
                    selected: false,
                    fault: DeviceFault::None,
                    dev: make_spi_device(&s.kind).expect("validated"),
                })
                .collect(),
            i2c: self
                .i2c_devices
                .iter()
                .map(|d| I2cSlot {
                    id: d.id.clone(),
                    i2c: d.i2c,
                    address: d.address,
                    pins: [p(&d.scl), p(&d.sda)],
                    fault: DeviceFault::None,
                    dev: make_i2c_device(&d.kind).expect("validated"),
                })
                .collect(),
        }
    }

    /// External pull resistors implied by the board (button pulls, I2C pull-ups, explicit pulls).
    pub fn external_pulls(&self) -> Vec<((u8, u8), bool)> {
        let p = |s: &str| parse_pin(s).expect("validated");
        let mut v = Vec::new();
        for b in &self.buttons {
            match b.pull.as_str() {
                "up" => v.push((p(&b.pin), true)),
                "down" => v.push((p(&b.pin), false)),
                _ => {}
            }
        }
        for d in &self.i2c_devices {
            v.push((p(&d.scl), true));
            v.push((p(&d.sda), true));
        }
        for s in &self.spi_devices {
            v.push((p(&s.cs), true));
        }
        for c in &self.consoles {
            v.push((p(&c.rx), true));
        }
        for x in &self.pullups {
            v.push((p(&x.pin), x.to == "up"));
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_board_parses() {
        let b = BoardConfig::default_board();
        assert_eq!(b.leds.len(), 4);
        assert!(b.board.hse_hz > 0);
        let d = b.build_devices();
        assert_eq!(d.spi.len(), 1);
        assert_eq!(d.i2c.len(), 1);
    }

    #[test]
    fn pin_conflicts_are_rejected() {
        let text = DEFAULT_BOARD_TOML.replace("pin = \"PD13\"", "pin = \"PD12\"");
        let e = BoardConfig::from_toml(&text).unwrap_err();
        assert!(e.0.contains("PD12"), "{e}");
    }
}
