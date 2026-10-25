//! Bounded histories of everything the twin produces, plus "pending" queues
//! that the transport drains each frame.

use crate::power::PowerSample;
use serde::Serialize;
use std::collections::VecDeque;
use twin_core::trace::{Diagnostic, PinEdge, TimedBusEvent, Trace};

/// Power history with adaptive decimation: when full, adjacent bins are
/// averaged and the bin width doubles, so arbitrarily long runs fit in a
/// fixed budget while keeping the overall shape and the exact energy.
#[derive(Clone, Debug, Serialize)]
pub struct PowerTrace {
    pub bin_ps: u64,
    pub samples: Vec<PowerBin>,
    max_bins: usize,
    acc: Option<PowerBin>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq)]
pub struct PowerBin {
    pub t_ps: u64,
    pub total_ma: f32,
    pub core_ma: f32,
    pub peripherals_ma: f32,
    pub leds_ma: f32,
    pub devices_ma: f32,
    pub board_ma: f32,
    pub cpu_active: f32,
    pub max_ma: f32,
    #[serde(skip)]
    weight_ps: u64,
}

impl PowerBin {
    fn from_sample(s: &PowerSample, dt_ps: u64) -> Self {
        PowerBin {
            t_ps: s.t_ps,
            total_ma: s.total_ma as f32,
            core_ma: s.core_ma as f32,
            peripherals_ma: s.peripherals_ma as f32,
            leds_ma: s.leds_ma as f32,
            devices_ma: s.devices_ma as f32,
            board_ma: s.board_ma as f32,
            cpu_active: s.cpu_active as f32,
            max_ma: s.total_ma as f32,
            weight_ps: dt_ps.max(1),
        }
    }

    fn merge(&mut self, o: &PowerBin) {
        let (wa, wb) = (self.weight_ps as f64, o.weight_ps as f64);
        let mix = |a: f32, b: f32| ((a as f64 * wa + b as f64 * wb) / (wa + wb)) as f32;
        self.total_ma = mix(self.total_ma, o.total_ma);
        self.core_ma = mix(self.core_ma, o.core_ma);
        self.peripherals_ma = mix(self.peripherals_ma, o.peripherals_ma);
        self.leds_ma = mix(self.leds_ma, o.leds_ma);
        self.devices_ma = mix(self.devices_ma, o.devices_ma);
        self.board_ma = mix(self.board_ma, o.board_ma);
        self.cpu_active = mix(self.cpu_active, o.cpu_active);
        self.max_ma = self.max_ma.max(o.max_ma);
        self.t_ps = self.t_ps.max(o.t_ps);
        self.weight_ps += o.weight_ps;
    }
}

impl PowerTrace {
    pub fn new(bin_ps: u64, max_bins: usize) -> Self {
        PowerTrace { bin_ps, samples: Vec::new(), max_bins: max_bins.max(16), acc: None }
    }

    pub fn push(&mut self, s: &PowerSample, dt_ps: u64) {
        let bin = PowerBin::from_sample(s, dt_ps);
        match &mut self.acc {
            Some(acc) => acc.merge(&bin),
            None => self.acc = Some(bin),
        }
        if self.acc.as_ref().is_some_and(|a| a.weight_ps >= self.bin_ps) {
            self.samples.push(self.acc.take().unwrap());
            if self.samples.len() >= self.max_bins {
                let merged: Vec<PowerBin> = self
                    .samples
                    .chunks(2)
                    .map(|c| {
                        let mut a = c[0];
                        if let Some(b) = c.get(1) {
                            a.merge(b);
                        }
                        a
                    })
                    .collect();
                self.samples = merged;
                self.bin_ps *= 2;
            }
        }
    }
}

pub struct Recorder {
    pub console: Vec<u8>,
    pub console_pending: Vec<(u8, u8)>,
    pub semihost: Vec<u8>,
    pub semihost_pending: Vec<u8>,
    pub itm_pending: Vec<u8>,
    pub bus: VecDeque<TimedBusEvent>,
    pub bus_pending: Vec<TimedBusEvent>,
    pub edges: VecDeque<PinEdge>,
    pub edges_pending: Vec<PinEdge>,
    pub power_recent: VecDeque<PowerSample>,
    pub power_pending: Vec<PowerSample>,
    pub power_trace: PowerTrace,
    pub diagnostics_pending: Vec<Diagnostic>,
    pub caps: Caps,
    pub dropped_events: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct Caps {
    pub console: usize,
    pub bus: usize,
    pub edges: usize,
    pub power_recent: usize,
    pub pending: usize,
}

impl Default for Caps {
    fn default() -> Self {
        Caps { console: 1 << 20, bus: 50_000, edges: 200_000, power_recent: 4_000, pending: 100_000 }
    }
}

impl Default for Recorder {
    fn default() -> Self {
        Recorder {
            console: Vec::new(),
            console_pending: Vec::new(),
            semihost: Vec::new(),
            semihost_pending: Vec::new(),
            itm_pending: Vec::new(),
            bus: VecDeque::new(),
            bus_pending: Vec::new(),
            edges: VecDeque::new(),
            edges_pending: Vec::new(),
            power_recent: VecDeque::new(),
            power_pending: Vec::new(),
            power_trace: PowerTrace::new(1_000_000_000, 20_000),
            diagnostics_pending: Vec::new(),
            caps: Caps::default(),
            dropped_events: 0,
        }
    }
}

fn push_bounded<T>(q: &mut VecDeque<T>, cap: usize, v: T) {
    if q.len() >= cap {
        q.pop_front();
    }
    q.push_back(v);
}

impl Recorder {
    /// Move everything produced by the core since the last call into histories.
    pub fn collect(&mut self, trace: &mut Trace, itm: &mut Vec<u8>) {
        let cap = self.caps.pending;
        for (u, b) in trace.console_out.drain(..) {
            if self.console.len() < self.caps.console {
                self.console.push(b);
            }
            if self.console_pending.len() < cap {
                self.console_pending.push((u, b));
            }
        }
        let sh: Vec<u8> = trace.semihost_out.drain(..).collect();
        self.semihost.extend_from_slice(&sh);
        self.semihost_pending.extend(sh);
        self.itm_pending.append(itm);
        for e in trace.bus.drain(..) {
            if self.bus_pending.len() < cap {
                self.bus_pending.push(e.clone());
            } else {
                self.dropped_events += 1;
            }
            push_bounded(&mut self.bus, self.caps.bus, e);
        }
        for e in trace.edges.drain(..) {
            if self.edges_pending.len() < cap {
                self.edges_pending.push(e);
            } else {
                self.dropped_events += 1;
            }
            push_bounded(&mut self.edges, self.caps.edges, e);
        }
        self.dropped_events += std::mem::take(&mut trace.dropped);
        self.diagnostics_pending.extend(trace.diagnostics.drain(..));
    }

    pub fn record_power(&mut self, s: PowerSample, dt_ps: u64) {
        self.power_trace.push(&s, dt_ps);
        if self.power_pending.len() < self.caps.pending {
            self.power_pending.push(s.clone());
        }
        push_bounded(&mut self.power_recent, self.caps.power_recent, s);
    }

    pub fn console_text(&self) -> String {
        String::from_utf8_lossy(&self.console).into_owned()
    }

    pub fn console_tail(&self, max: usize) -> String {
        let start = self.console.len().saturating_sub(max);
        String::from_utf8_lossy(&self.console[start..]).into_owned()
    }

    pub fn clear(&mut self) {
        let caps = self.caps;
        *self = Recorder { caps, ..Default::default() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_trace_decimates_and_preserves_mean() {
        let mut t = PowerTrace::new(10, 16);
        for i in 0..1000u64 {
            let s = PowerSample { t_ps: i * 10, total_ma: if i % 2 == 0 { 10.0 } else { 30.0 }, ..Default::default() };
            t.push(&s, 10);
        }
        assert!(t.samples.len() < 16);
        assert!(t.bin_ps > 10);
        let mean: f32 = t.samples.iter().map(|b| b.total_ma).sum::<f32>() / t.samples.len() as f32;
        assert!((mean - 20.0).abs() < 0.5, "{mean}");
        assert!(t.samples.iter().all(|b| b.max_ma == 30.0));
    }
}
