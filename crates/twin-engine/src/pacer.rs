//! Real-time synchroniser: decides how much simulated time to advance per
//! wall-clock tick for a requested speed, and measures the achieved ratio.

use std::time::{Duration, Instant};

#[derive(Debug)]
pub struct Pacer {
    /// Simulated seconds per wall second (1.0 = real time). 0 = unthrottled.
    pub speed: f64,
    last: Instant,
    carry_ps: f64,
    /// Upper bound on one slice, so the loop stays responsive to commands.
    pub max_slice_ps: u64,
    /// Exponential moving average of achieved sim/wall ratio.
    pub achieved: f64,
}

impl Pacer {
    pub fn new(speed: f64) -> Self {
        Pacer { speed, last: Instant::now(), carry_ps: 0.0, max_slice_ps: 50_000_000_000, achieved: 0.0 }
    }

    /// Restart timing (after pause/resume) so idle time is not "owed".
    pub fn resync(&mut self) {
        self.last = Instant::now();
        self.carry_ps = 0.0;
    }

    /// Simulated picoseconds to run now.
    pub fn plan(&mut self) -> u64 {
        let now = Instant::now();
        let wall = now.duration_since(self.last);
        self.last = now;
        if self.speed <= 0.0 {
            return self.max_slice_ps;
        }
        self.carry_ps += wall.as_secs_f64() * self.speed * 1e12;
        // Never accumulate more than a few slices of debt (we fell behind).
        let cap = (self.max_slice_ps * 4) as f64;
        if self.carry_ps > cap {
            self.carry_ps = cap;
        }
        let slice = self.carry_ps.min(self.max_slice_ps as f64);
        self.carry_ps -= slice;
        slice as u64
    }

    /// Record that `sim_ps` were simulated in `wall`.
    pub fn report(&mut self, sim_ps: u64, wall: Duration) {
        let ratio = (sim_ps as f64 / 1e12) / wall.as_secs_f64().max(1e-6);
        self.achieved = if self.achieved == 0.0 { ratio } else { 0.9 * self.achieved + 0.1 * ratio };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans_proportionally_and_caps_debt() {
        let mut p = Pacer::new(1.0);
        p.max_slice_ps = 10_000_000_000; // 10 ms
        std::thread::sleep(Duration::from_millis(5));
        let s = p.plan();
        assert!((4_000_000_000..=10_000_000_000).contains(&s), "{s}");
        std::thread::sleep(Duration::from_millis(80));
        let total: u64 = (0..8).map(|_| p.plan()).sum();
        assert!(total <= 50_000_000_000, "debt is capped: {total}");
        let mut fast = Pacer::new(0.0);
        assert_eq!(fast.plan(), fast.max_slice_ps);
    }
}
