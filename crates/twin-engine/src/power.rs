//! Supply-current model of the board.
//!
//! Coefficients approximate the STM32F407 datasheet (DS8626, tables 20–27,
//! typical values at 25 °C, VDD = 3.3 V, ART accelerator on): core current
//! scales linearly with HCLK in Run and Sleep modes, every clocked peripheral
//! adds a per-MHz term, the ADC adds its analog current while powered, and
//! static leakage roughly doubles every 12 °C of junction temperature.
//! Board loads (LEDs through their resistors, sensors, regulator quiescent
//! current) are added on top. The model is meant for relative comparisons
//! (firmware A vs B, sleep strategy, clock choice), not for sign-off.

use serde::Serialize;
use std::collections::BTreeMap;
use twin_core::Machine;
use twin_core::periph::rcc::BusId;

/// Run mode: mA = RUN_BASE + RUN_PER_MHZ * f.
const RUN_BASE_MA: f64 = 0.6;
const RUN_PER_MHZ_MA: f64 = 0.27;
/// Sleep mode (WFI, clocks running).
const SLEEP_BASE_MA: f64 = 0.4;
const SLEEP_PER_MHZ_MA: f64 = 0.075;
/// Stop-mode floor used when SLEEPDEEP is set.
const STOP_MA: f64 = 0.30;
const LEAKAGE_25C_MA: f64 = 0.20;
const ADC_ANALOG_MA: f64 = 1.6;
const FLASH_PROGRAM_MA: f64 = 10.0;

/// Per-peripheral consumption in µA per MHz of its bus clock.
fn peripheral_ua_per_mhz(name: &str) -> f64 {
    match name {
        n if n.starts_with("GPIO") => 2.5,
        "CRC" => 1.2,
        "BKPSRAM" => 0.6,
        "CCMDATARAM" => 2.0,
        "DMA1" | "DMA2" => 40.0,
        "TIM1" | "TIM8" => 23.0,
        "TIM2" | "TIM5" => 20.0,
        "TIM3" | "TIM4" => 16.0,
        "TIM6" | "TIM7" => 6.0,
        n if n.starts_with("TIM") => 9.0,
        n if n.starts_with("USART") || n.starts_with("UART") => 3.8,
        n if n.starts_with("SPI") => 3.6,
        n if n.starts_with("I2C") => 3.7,
        n if n.starts_with("ADC") => 4.5,
        "PWR" => 1.0,
        "SYSCFG" => 0.7,
        "WWDG" => 0.8,
        _ => 5.0,
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct PowerSample {
    pub t_ps: u64,
    pub total_ma: f64,
    pub power_mw: f64,
    pub core_ma: f64,
    pub peripherals_ma: f64,
    pub leds_ma: f64,
    pub devices_ma: f64,
    pub board_ma: f64,
    /// Fraction of the interval the core was executing (not sleeping).
    pub cpu_active: f64,
    pub hclk_mhz: f64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct EnergyTotals {
    pub elapsed_s: f64,
    pub total_mj: f64,
    pub by_domain_mj: BTreeMap<String, f64>,
    pub peak_ma: f64,
}

impl EnergyTotals {
    pub fn avg_ma(&self, vdd: f64) -> f64 {
        if self.elapsed_s <= 0.0 || vdd <= 0.0 { 0.0 } else { self.total_mj / self.elapsed_s / vdd }
    }
}

#[derive(Clone, Debug, Default)]
pub struct PowerModel {
    last_cycles: u64,
    last_sleep: u64,
    last_deep: u64,
    pub totals: EnergyTotals,
    /// Last breakdown per peripheral, mA.
    pub peripheral_breakdown: BTreeMap<String, f64>,
    pub device_breakdown: BTreeMap<String, f64>,
}

impl PowerModel {
    pub fn reset_counters(&mut self, m: &Machine) {
        self.last_cycles = m.cycles();
        self.last_sleep = m.soc.stats.sleep_cycles;
        self.last_deep = m.soc.stats.deep_sleep_cycles;
    }

    /// Compute the average supply current over the interval since the last
    /// call and integrate energy over `dt_s`.
    pub fn sample(&mut self, m: &Machine, die_temp_c: f64, quiescent_ma: f64, dt_s: f64) -> PowerSample {
        let soc = &m.soc;
        let cycles = m.cycles() - self.last_cycles;
        let sleep = soc.stats.sleep_cycles - self.last_sleep;
        let deep = soc.stats.deep_sleep_cycles - self.last_deep;
        self.last_cycles = m.cycles();
        self.last_sleep = soc.stats.sleep_cycles;
        self.last_deep = soc.stats.deep_sleep_cycles;
        let vdd = soc.vdd;
        let f_mhz = soc.clocks.hclk as f64 / 1e6;

        if !m.powered {
            // Held in reset below BOR: only the supervisor and board loads draw current.
            let board = quiescent_ma;
            return self.integrate(
                PowerSample {
                    t_ps: m.time_ps(),
                    total_ma: board,
                    power_mw: board * vdd,
                    board_ma: board,
                    hclk_mhz: f_mhz,
                    ..Default::default()
                },
                dt_s,
            );
        }

        let (active, light, deep_frac) = if cycles == 0 {
            if m.cpu.is_sleeping() { (0.0, 1.0, 0.0) } else { (1.0, 0.0, 0.0) }
        } else {
            let d = deep as f64 / cycles as f64;
            let s = (sleep - deep.min(sleep)) as f64 / cycles as f64;
            ((1.0 - d - s).max(0.0), s, d)
        };
        let run_ma = RUN_BASE_MA + RUN_PER_MHZ_MA * f_mhz;
        let sleep_ma = SLEEP_BASE_MA + SLEEP_PER_MHZ_MA * f_mhz;
        let leakage = LEAKAGE_25C_MA * 2f64.powf((die_temp_c - 25.0) / 12.0);
        let core_ma = active * run_ma + light * sleep_ma + deep_frac * STOP_MA + leakage;

        self.peripheral_breakdown.clear();
        let mut periph_ma = 0.0;
        for (name, bus) in soc.clocked_peripherals() {
            let bus_mhz = match bus {
                BusId::Ahb1 | BusId::Ahb2 => soc.clocks.hclk,
                BusId::Apb1 => soc.clocks.pclk1,
                BusId::Apb2 => soc.clocks.pclk2,
            } as f64
                / 1e6;
            // Clocks stop in Stop mode.
            let ma = peripheral_ua_per_mhz(&name) * bus_mhz / 1000.0 * (1.0 - deep_frac);
            periph_ma += ma;
            self.peripheral_breakdown.insert(name, ma);
        }
        if soc.adc.enabled() {
            periph_ma += ADC_ANALOG_MA;
            *self.peripheral_breakdown.entry("ADC1".into()).or_default() += ADC_ANALOG_MA;
        }
        if soc.flash_if.busy_until.is_some() {
            periph_ma += FLASH_PROGRAM_MA;
            self.peripheral_breakdown.insert("FLASH (program/erase)".into(), FLASH_PROGRAM_MA);
        }

        let mut leds_ma = 0.0;
        self.device_breakdown.clear();
        for led in &soc.devices.leds {
            let ma = soc.led_duty(led) * led.on_current_ma(vdd);
            leds_ma += ma;
            self.device_breakdown.insert(led.id.clone(), ma);
        }
        let mut devices_ma = 0.0;
        for s in &soc.devices.spi {
            let ma = s.dev.current_ma();
            devices_ma += ma;
            self.device_breakdown.insert(s.id.clone(), ma);
        }
        for s in &soc.devices.i2c {
            let ma = s.dev.current_ma();
            devices_ma += ma;
            self.device_breakdown.insert(s.id.clone(), ma);
        }
        let total = core_ma + periph_ma + leds_ma + devices_ma + quiescent_ma;
        self.integrate(
            PowerSample {
                t_ps: m.time_ps(),
                total_ma: total,
                power_mw: total * vdd,
                core_ma,
                peripherals_ma: periph_ma,
                leds_ma,
                devices_ma,
                board_ma: quiescent_ma,
                cpu_active: active,
                hclk_mhz: f_mhz,
            },
            dt_s,
        )
    }

    fn integrate(&mut self, s: PowerSample, dt_s: f64) -> PowerSample {
        if dt_s > 0.0 {
            let vdd_mw = |ma: f64| ma * s.power_mw / s.total_ma.max(1e-12);
            self.totals.elapsed_s += dt_s;
            self.totals.total_mj += s.power_mw * dt_s;
            for (k, ma) in [
                ("core", s.core_ma),
                ("peripherals", s.peripherals_ma),
                ("leds", s.leds_ma),
                ("devices", s.devices_ma),
                ("board", s.board_ma),
            ] {
                *self.totals.by_domain_mj.entry(k.into()).or_default() += vdd_mw(ma) * dt_s;
            }
            self.totals.peak_ma = self.totals.peak_ma.max(s.total_ma);
        }
        s
    }

    /// Microcontroller power (W) for the thermal model: core + on-chip peripherals.
    pub fn mcu_watts(s: &PowerSample, vdd: f64) -> f64 {
        (s.core_ma + s.peripherals_ma) * vdd / 1000.0
    }
}

/// Estimated battery runtime in hours at the measured average current.
pub fn battery_hours(capacity_mah: f64, avg_ma: f64) -> Option<f64> {
    (avg_ma > 0.0).then(|| capacity_mah / avg_ma)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn datasheet_anchor_points() {
        // ~46 mA run at 168 MHz with peripherals off, ~13 mA sleep.
        let run = RUN_BASE_MA + RUN_PER_MHZ_MA * 168.0;
        let sleep = SLEEP_BASE_MA + SLEEP_PER_MHZ_MA * 168.0;
        assert!((44.0..48.0).contains(&run), "{run}");
        assert!((11.0..15.0).contains(&sleep), "{sleep}");
        assert_eq!(battery_hours(2000.0, 20.0), Some(100.0));
    }
}
