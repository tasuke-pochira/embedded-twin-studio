//! Time base and the event recorder that feeds waveforms, the bus monitor and
//! diagnostics.

use serde::Serialize;
use std::collections::HashMap;

/// Converts between core cycles and simulated picoseconds across HCLK changes.
#[derive(Clone, Debug, Serialize)]
pub struct TimeBase {
    base_cycles: u64,
    base_ps: u64,
    pub hclk_hz: u64,
}

impl TimeBase {
    pub fn new(hclk_hz: u64) -> Self {
        TimeBase { base_cycles: 0, base_ps: 0, hclk_hz }
    }

    #[inline]
    pub fn ps_at(&self, cycles: u64) -> u64 {
        let dc = cycles.saturating_sub(self.base_cycles) as u128;
        self.base_ps + (dc * 1_000_000_000_000u128 / self.hclk_hz as u128) as u64
    }

    /// Duration of `cycles` at the current HCLK.
    pub fn duration_ps(&self, cycles: u64) -> u64 {
        (cycles as u128 * 1_000_000_000_000u128 / self.hclk_hz as u128) as u64
    }

    /// Number of cycles (rounded up) covering `ps` picoseconds at the current HCLK.
    pub fn cycles_for_ps(&self, ps: u64) -> u64 {
        ((ps as u128 * self.hclk_hz as u128).div_ceil(1_000_000_000_000u128)) as u64
    }

    /// Change HCLK at cycle `now`, preserving continuity of simulated time.
    pub fn set_hclk(&mut self, now: u64, hz: u64) {
        if hz == self.hclk_hz || hz == 0 {
            return;
        }
        self.base_ps = self.ps_at(now);
        self.base_cycles = now;
        self.hclk_hz = hz;
    }
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
pub struct PinEdge {
    pub t_ps: u64,
    pub port: u8,
    pub pin: u8,
    pub level: bool,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BusEvent {
    UartTx { usart: u8, byte: u8 },
    UartRx { usart: u8, byte: u8, framing_error: bool, overrun: bool },
    SpiSelect { spi: u8, device: String },
    SpiDeselect { spi: u8, device: String },
    SpiXfer { spi: u8, mosi: u8, miso: u8, device: Option<String> },
    I2cStart { i2c: u8, repeated: bool },
    I2cAddr { i2c: u8, addr: u8, read: bool, ack: bool },
    I2cData { i2c: u8, byte: u8, write: bool, ack: bool },
    I2cStop { i2c: u8 },
    Irq { exc: u16 },
    Reset { cause: String },
    Fault { message: String },
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct TimedBusEvent {
    pub t_ps: u64,
    #[serde(flatten)]
    pub event: BusEvent,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Diagnostic {
    pub t_ps: u64,
    pub severity: Severity,
    pub source: String,
    pub message: String,
    pub count: u64,
}

/// Bounded recorder drained by the engine every telemetry frame.
#[derive(Debug, Default)]
pub struct Trace {
    pub edges: Vec<PinEdge>,
    pub bus: Vec<TimedBusEvent>,
    /// Bytes that left a UART TX pin, per USART index (decoded by the far end).
    pub console_out: Vec<(u8, u8)>,
    pub semihost_out: Vec<u8>,
    pub diagnostics: Vec<Diagnostic>,
    /// All distinct diagnostics seen this session, with counts.
    seen: HashMap<(String, String), usize>,
    pub all_diagnostics: Vec<Diagnostic>,
    pub record_irqs: bool,
    pub max_events: usize,
    pub dropped: u64,
}

impl Trace {
    pub fn new() -> Self {
        Trace { max_events: 200_000, record_irqs: true, ..Default::default() }
    }

    pub fn edge(&mut self, e: PinEdge) {
        if self.edges.len() < self.max_events {
            self.edges.push(e);
        } else {
            self.dropped += 1;
        }
    }

    pub fn bus(&mut self, t_ps: u64, event: BusEvent) {
        if self.bus.len() < self.max_events {
            self.bus.push(TimedBusEvent { t_ps, event });
        } else {
            self.dropped += 1;
        }
    }

    /// Record a diagnostic; repeats of the same (source, message) are counted
    /// rather than re-emitted.
    pub fn diag(&mut self, t_ps: u64, severity: Severity, source: &str, message: impl Into<String>) {
        let message = message.into();
        let key = (source.to_string(), message.clone());
        if let Some(&idx) = self.seen.get(&key) {
            self.all_diagnostics[idx].count += 1;
            return;
        }
        let d = Diagnostic { t_ps, severity, source: source.to_string(), message, count: 1 };
        self.seen.insert(key, self.all_diagnostics.len());
        self.all_diagnostics.push(d.clone());
        self.diagnostics.push(d);
    }

    pub fn clear_session(&mut self) {
        *self = Trace { max_events: self.max_events, record_irqs: self.record_irqs, ..Default::default() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timebase_is_continuous_across_clock_changes() {
        let mut tb = TimeBase::new(16_000_000);
        assert_eq!(tb.ps_at(16_000_000), 1_000_000_000_000);
        tb.set_hclk(16_000_000, 168_000_000);
        assert_eq!(tb.ps_at(16_000_000), 1_000_000_000_000);
        assert_eq!(tb.ps_at(16_000_000 + 168_000_000), 2_000_000_000_000);
        assert_eq!(tb.cycles_for_ps(1_000_000), 168);
    }

    #[test]
    fn diagnostics_are_deduplicated() {
        let mut t = Trace::new();
        t.diag(0, Severity::Warning, "rcc", "x");
        t.diag(5, Severity::Warning, "rcc", "x");
        assert_eq!(t.diagnostics.len(), 1);
        assert_eq!(t.all_diagnostics[0].count, 2);
    }
}
