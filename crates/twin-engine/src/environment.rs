//! Physical environment around the board: ambient temperature, orientation,
//! vibration, supply voltage and potentiometer positions. Drives the device
//! models' physical inputs every simulation sub-step.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use twin_core::rng::Rng;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Environment {
    pub ambient_c: f64,
    /// Rotation about X (roll) and Y (pitch), degrees.
    pub roll_deg: f64,
    pub pitch_deg: f64,
    /// Sinusoidal vibration along Z: amplitude (g) and frequency (Hz).
    pub vibration_g: f64,
    pub vibration_hz: f64,
    /// White accelerometer noise, g RMS.
    pub accel_noise_g: f64,
    /// Supply voltage (VDD = VDDA).
    pub vdd: f64,
    /// Potentiometer wiper positions (0..1 of VDD), by device id.
    pub pots: BTreeMap<String, f64>,
}

impl Default for Environment {
    fn default() -> Self {
        Environment {
            ambient_c: 25.0,
            roll_deg: 0.0,
            pitch_deg: 0.0,
            vibration_g: 0.0,
            vibration_hz: 0.0,
            accel_noise_g: 0.0,
            vdd: 3.3,
            pots: BTreeMap::new(),
        }
    }
}

/// Partial update applied from the UI or a scenario.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct EnvUpdate {
    pub ambient_c: Option<f64>,
    pub roll_deg: Option<f64>,
    pub pitch_deg: Option<f64>,
    pub vibration_g: Option<f64>,
    pub vibration_hz: Option<f64>,
    pub accel_noise_g: Option<f64>,
    pub vdd: Option<f64>,
}

impl Environment {
    pub fn apply(&mut self, u: &EnvUpdate) {
        if let Some(v) = u.ambient_c {
            self.ambient_c = v.clamp(-40.0, 125.0);
        }
        if let Some(v) = u.roll_deg {
            self.roll_deg = v.clamp(-180.0, 180.0);
        }
        if let Some(v) = u.pitch_deg {
            self.pitch_deg = v.clamp(-90.0, 90.0);
        }
        if let Some(v) = u.vibration_g {
            self.vibration_g = v.clamp(0.0, 16.0);
        }
        if let Some(v) = u.vibration_hz {
            self.vibration_hz = v.clamp(0.0, 2000.0);
        }
        if let Some(v) = u.accel_noise_g {
            self.accel_noise_g = v.clamp(0.0, 2.0);
        }
        if let Some(v) = u.vdd {
            self.vdd = v.clamp(0.0, 3.6);
        }
    }

    /// Acceleration in g at time `t_s`: gravity rotated by roll/pitch, plus
    /// vibration and noise.
    pub fn acceleration(&self, t_s: f64, rng: &mut Rng) -> [f64; 3] {
        let (r, p) = (self.roll_deg.to_radians(), self.pitch_deg.to_radians());
        let mut a = [-p.sin(), r.sin() * p.cos(), r.cos() * p.cos()];
        if self.vibration_g > 0.0 && self.vibration_hz > 0.0 {
            a[2] += self.vibration_g * (2.0 * std::f64::consts::PI * self.vibration_hz * t_s).sin();
        }
        if self.accel_noise_g > 0.0 {
            for v in a.iter_mut() {
                *v += self.accel_noise_g * rng.gauss();
            }
        }
        a
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gravity_follows_orientation() {
        let mut rng = Rng::new(1);
        let mut e = Environment::default();
        let a = e.acceleration(0.0, &mut rng);
        assert!((a[2] - 1.0).abs() < 1e-12 && a[0].abs() < 1e-12);
        e.apply(&EnvUpdate { pitch_deg: Some(90.0), ..Default::default() });
        let a = e.acceleration(0.0, &mut rng);
        assert!((a[0] + 1.0).abs() < 1e-9 && a[2].abs() < 1e-9);
        e.apply(&EnvUpdate { pitch_deg: Some(0.0), roll_deg: Some(30.0), ..Default::default() });
        let a = e.acceleration(0.0, &mut rng);
        assert!((a[1] - 0.5).abs() < 1e-9);
    }
}
