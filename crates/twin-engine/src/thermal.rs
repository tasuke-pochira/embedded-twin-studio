//! Lumped-capacitance thermal network: junction ← (R_th, C_th) → ambient, and
//! a slower board node near the temperature sensor coupled to the junction
//! rise. Integrated with the exact exponential solution, so it is stable for
//! any step size.

use serde::Serialize;
use twin_core::board::ThermalCfg;

#[derive(Clone, Debug, Serialize)]
pub struct ThermalModel {
    pub junction_c: f64,
    pub board_c: f64,
    pub cfg_rth: f64,
    pub cfg_cth: f64,
    pub coupling: f64,
    pub board_tau_s: f64,
}

impl ThermalModel {
    pub fn new(cfg: &ThermalCfg, ambient_c: f64) -> Self {
        ThermalModel {
            junction_c: ambient_c,
            board_c: ambient_c,
            cfg_rth: cfg.rth_ja,
            cfg_cth: cfg.cth_j_per_c,
            coupling: cfg.board_coupling,
            board_tau_s: cfg.board_tau_s,
        }
    }

    pub fn tau_s(&self) -> f64 {
        self.cfg_rth * self.cfg_cth
    }

    /// Advance by `dt_s` with `watts` dissipated in the die.
    pub fn step(&mut self, watts: f64, ambient_c: f64, dt_s: f64) {
        let t_inf = ambient_c + watts * self.cfg_rth;
        self.junction_c = t_inf + (self.junction_c - t_inf) * (-dt_s / self.tau_s()).exp();
        let board_target = ambient_c + self.coupling * (self.junction_c - ambient_c);
        self.board_c = board_target + (self.board_c - board_target) * (-dt_s / self.board_tau_s).exp();
    }

    /// Steady-state junction temperature for a constant dissipation.
    pub fn steady_state(&self, watts: f64, ambient_c: f64) -> f64 {
        ambient_c + watts * self.cfg_rth
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converges_to_steady_state_and_is_step_independent() {
        let cfg = ThermalCfg::default();
        let mut a = ThermalModel::new(&cfg, 25.0);
        let mut b = ThermalModel::new(&cfg, 25.0);
        for _ in 0..1000 {
            a.step(0.2, 25.0, 0.01);
        }
        b.step(0.2, 25.0, 10.0);
        assert!((a.junction_c - b.junction_c).abs() < 1e-9);
        for _ in 0..100 {
            a.step(0.2, 25.0, 10.0);
        }
        assert!((a.junction_c - a.steady_state(0.2, 25.0)).abs() < 1e-6);
        assert!((a.junction_c - 33.6).abs() < 1e-6);
        assert!(a.board_c > 25.0 && a.board_c < a.junction_c);
    }
}
