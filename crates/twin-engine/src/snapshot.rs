//! Point-in-time twin snapshots (CI artefacts) and snapshot diffs rendered
//! as Markdown for pull-request comments.

use crate::faults::FaultRecord;
use crate::power::battery_hours;
use crate::twin::Twin;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use twin_core::cpu::instr::MemSize;
use twin_core::soc::map::{clock_gate, decode_periph, exception_name};

pub const SNAPSHOT_SCHEMA: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct CpuSnapshot {
    pub state: String,
    pub pc: u32,
    pub pc_symbol: Option<String>,
    pub sp: u32,
    pub xpsr: u32,
    pub regs: Vec<u32>,
    pub instructions: u64,
    pub lockup_reason: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PowerSummary {
    pub avg_ma: f64,
    pub peak_ma: f64,
    pub energy_mj: f64,
    pub energy_by_domain_mj: BTreeMap<String, f64>,
    pub battery_mah: f64,
    pub battery_hours: Option<f64>,
    pub last_total_ma: f64,
    pub cpu_active_pct: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DiagnosticSummary {
    pub severity: String,
    pub source: String,
    pub message: String,
    pub count: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct TwinSnapshot {
    pub schema: u32,
    pub board: String,
    pub firmware: Option<String>,
    pub firmware_hash: Option<String>,
    pub sim_time_ms: f64,
    pub cycles: u64,
    pub hclk_hz: u64,
    pub cpu: CpuSnapshot,
    pub flash_bytes: u32,
    pub ram_bytes: u32,
    pub power: PowerSummary,
    pub junction_c: f64,
    pub board_c: f64,
    pub resets: Vec<(f64, String)>,
    pub exceptions: BTreeMap<String, u64>,
    pub leds: BTreeMap<String, f64>,
    pub registers: BTreeMap<String, BTreeMap<String, u32>>,
    pub diagnostics: Vec<DiagnosticSummary>,
    pub faults: Vec<(f64, String, String)>,
    pub unmodeled: BTreeMap<String, u64>,
    pub console_tail: String,
}

impl TwinSnapshot {
    pub fn capture(t: &mut Twin) -> TwinSnapshot {
        let m = &mut t.machine;
        let regs = m.cpu.regs();
        let pc = m.cpu.pc();
        let state = if !m.powered {
            "held-in-reset (brown-out)".to_string()
        } else {
            match m.cpu.state {
                twin_core::cpu::CpuState::Running => "running".into(),
                twin_core::cpu::CpuState::Sleeping { deep: true, .. } => "deep-sleep".into(),
                twin_core::cpu::CpuState::Sleeping { .. } => "sleep".into(),
                twin_core::cpu::CpuState::Lockup => "lockup".into(),
            }
        };
        let cpu = CpuSnapshot {
            state,
            pc,
            pc_symbol: m.symbolize(pc),
            sp: regs.r[13],
            xpsr: regs.xpsr,
            regs: regs.r.to_vec(),
            instructions: m.cpu.instr_count,
            lockup_reason: m.cpu.lockup_reason.clone(),
        };
        let (flash_bytes, ram_bytes) = m.image.as_ref().map(|i| (i.usage.flash, i.usage.ram)).unwrap_or((0, 0));
        let mut registers: BTreeMap<String, BTreeMap<String, u32>> = BTreeMap::new();
        for p in twin_core::regmap::peripherals() {
            // Skip peripherals whose bus clock is off: their registers read as 0.
            if let Some((id, _)) = decode_periph(p.base)
                && let Some((bus, bit)) = clock_gate(id)
                && !m.soc.rcc.enabled(bus, bit)
            {
                continue;
            }
            let mut regs = BTreeMap::new();
            for r in &p.registers {
                if let Some(v) = m.soc.peek(r.addr, MemSize::Word) {
                    regs.insert(r.name.clone(), v);
                }
            }
            registers.insert(p.name.clone(), regs);
        }
        let exceptions = m.soc.scs.entry_count.iter().enumerate().filter(|(_, c)| **c > 0).map(|(e, c)| (exception_name(e), *c)).collect();
        let leds = m.soc.devices.leds.clone().iter().map(|l| (l.id.clone(), (m.soc.led_duty(l) * 1000.0).round() / 1000.0)).collect();
        let diagnostics = m
            .soc
            .trace
            .all_diagnostics
            .iter()
            .map(|d| DiagnosticSummary {
                severity: format!("{:?}", d.severity).to_lowercase(),
                source: d.source.clone(),
                message: d.message.clone(),
                count: d.count,
            })
            .collect();
        let vdd = m.soc.vdd;
        let avg = t.power.totals.avg_ma(vdd);
        let active = {
            let total = m.cycles().max(1) as f64;
            100.0 * (1.0 - m.soc.stats.sleep_cycles as f64 / total)
        };
        let power = PowerSummary {
            avg_ma: round3(avg),
            peak_ma: round3(t.power.totals.peak_ma),
            energy_mj: round3(t.power.totals.total_mj),
            energy_by_domain_mj: t.power.totals.by_domain_mj.iter().map(|(k, v)| (k.clone(), round3(*v))).collect(),
            battery_mah: t.board.power.battery_mah,
            battery_hours: battery_hours(t.board.power.battery_mah, avg).map(round3),
            last_total_ma: round3(t.last_power.total_ma),
            cpu_active_pct: round3(active),
        };
        let resets = m.resets.iter().map(|r| (r.t_ps as f64 / 1e9, r.cause.name().to_string())).collect();
        let faults = t.faults.history.iter().map(|f: &FaultRecord| (f.t_ps as f64 / 1e9, f.label.clone(), f.detail.clone())).collect();
        TwinSnapshot {
            schema: SNAPSHOT_SCHEMA,
            board: t.board.board.name.clone(),
            firmware: t.firmware_name.clone(),
            firmware_hash: t.firmware_hash.clone(),
            sim_time_ms: round3(m.time_ps() as f64 / 1e9),
            cycles: m.cycles(),
            hclk_hz: m.soc.clocks.hclk,
            cpu,
            flash_bytes,
            ram_bytes,
            power,
            junction_c: round3(t.thermal.junction_c),
            board_c: round3(t.thermal.board_c),
            resets,
            exceptions,
            leds,
            registers,
            diagnostics,
            faults,
            unmodeled: m.soc.unmodeled_hits.clone(),
            console_tail: t.recorder.console_tail(4096),
        }
    }
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

#[derive(Clone, Debug, Serialize)]
pub struct MetricDelta {
    pub metric: String,
    pub base: String,
    pub head: String,
    pub delta: String,
    /// "better", "worse" or "neutral"
    pub verdict: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct SnapshotDiff {
    pub metrics: Vec<MetricDelta>,
    pub register_changes: Vec<(String, String, u32, u32)>,
    pub new_diagnostics: Vec<DiagnosticSummary>,
    pub resolved_diagnostics: Vec<DiagnosticSummary>,
    pub regressions: usize,
}

fn metric(name: &str, base: f64, head: f64, unit: &str, lower_is_better: bool, tolerance: f64) -> MetricDelta {
    metric_fmt(name, base, head, unit, lower_is_better, tolerance, 3)
}

fn count(name: &str, base: f64, head: f64, unit: &str) -> MetricDelta {
    metric_fmt(name, base, head, unit, true, 0.0, 0)
}

fn metric_fmt(name: &str, base: f64, head: f64, unit: &str, lower_is_better: bool, tolerance: f64, decimals: usize) -> MetricDelta {
    let delta = head - base;
    let rel = if base.abs() > 1e-12 {
        delta / base.abs()
    } else if delta.abs() > 1e-12 {
        1.0
    } else {
        0.0
    };
    let verdict = if rel.abs() <= tolerance {
        "neutral"
    } else if (delta < 0.0) == lower_is_better {
        "better"
    } else {
        "worse"
    };
    let pct = if base.abs() > 1e-12 && delta.abs() > 1e-12 { format!(" ({:+.1}%)", rel * 100.0) } else { String::new() };
    let unit = if unit.is_empty() { String::new() } else { format!(" {unit}") };
    MetricDelta {
        metric: name.into(),
        base: format!("{base:.decimals$}{unit}"),
        head: format!("{head:.decimals$}{unit}"),
        delta: format!("{delta:+.decimals$}{unit}{pct}"),
        verdict,
    }
}

pub fn diff(base: &TwinSnapshot, head: &TwinSnapshot) -> SnapshotDiff {
    let mut metrics = vec![
        metric("Average current", base.power.avg_ma, head.power.avg_ma, "mA", true, 0.02),
        metric("Peak current", base.power.peak_ma, head.power.peak_ma, "mA", true, 0.05),
        metric(
            "Energy / simulated second",
            base.power.energy_mj / (base.sim_time_ms / 1000.0).max(1e-9),
            head.power.energy_mj / (head.sim_time_ms / 1000.0).max(1e-9),
            "mJ/s",
            true,
            0.02,
        ),
        metric("CPU active time", base.power.cpu_active_pct, head.power.cpu_active_pct, "%", true, 0.05),
        metric("Junction temperature", base.junction_c, head.junction_c, "°C", true, 0.02),
        count("Flash usage", base.flash_bytes as f64, head.flash_bytes as f64, "B"),
        count("Static RAM", base.ram_bytes as f64, head.ram_bytes as f64, "B"),
        count("Resets", base.resets.len() as f64, head.resets.len() as f64, ""),
    ];
    let errors = |s: &TwinSnapshot| s.diagnostics.iter().filter(|d| d.severity == "error").count() as f64;
    metrics.push(count("Error diagnostics", errors(base), errors(head), ""));
    if let (Some(b), Some(h)) = (base.power.battery_hours, head.power.battery_hours) {
        metrics.push(metric("Battery life", b, h, "h", false, 0.02));
    }
    let mut register_changes = Vec::new();
    for (p, regs) in &head.registers {
        for (r, v) in regs {
            let old = base.registers.get(p).and_then(|m| m.get(r)).copied().unwrap_or(0);
            // Free-running counters change every run; they are noise in a diff.
            let volatile = matches!(
                r.as_str(),
                "CNT" | "VAL" | "DR" | "SR" | "SR1" | "SR2" | "IDR" | "ICSR" | "ISPR0" | "ISPR1" | "ISPR2" | "IABR0" | "IABR1" | "IABR2"
            );
            if *v != old && !volatile {
                register_changes.push((p.clone(), r.clone(), old, *v));
            }
        }
    }
    let key = |d: &DiagnosticSummary| (d.source.clone(), d.message.clone());
    let base_keys: std::collections::BTreeSet<_> = base.diagnostics.iter().map(key).collect();
    let head_keys: std::collections::BTreeSet<_> = head.diagnostics.iter().map(key).collect();
    let new_diagnostics = head.diagnostics.iter().filter(|d| !base_keys.contains(&key(d))).cloned().collect();
    let resolved_diagnostics = base.diagnostics.iter().filter(|d| !head_keys.contains(&key(d))).cloned().collect();
    let regressions = metrics.iter().filter(|m| m.verdict == "worse").count();
    SnapshotDiff { metrics, register_changes, new_diagnostics, resolved_diagnostics, regressions }
}

impl SnapshotDiff {
    pub fn to_markdown(&self, base: &TwinSnapshot, head: &TwinSnapshot) -> String {
        let mut s = String::new();
        s.push_str("## Embedded Digital Twin snapshot\n\n");
        s.push_str(&format!(
            "Board **{}**, {:.0} ms simulated. Base firmware `{}` → head `{}`.\n\n",
            head.board,
            head.sim_time_ms,
            base.firmware_hash.as_deref().unwrap_or("?"),
            head.firmware_hash.as_deref().unwrap_or("?")
        ));
        s.push_str("| Metric | Base | Head | Δ | |\n|---|---:|---:|---:|---|\n");
        for m in &self.metrics {
            let icon = match m.verdict {
                "better" => "🟢",
                "worse" => "🔴",
                _ => "⚪",
            };
            s.push_str(&format!("| {} | {} | {} | {} | {} |\n", m.metric, m.base, m.head, m.delta, icon));
        }
        if !self.new_diagnostics.is_empty() {
            s.push_str("\n### New diagnostics\n\n");
            for d in &self.new_diagnostics {
                s.push_str(&format!("- **{}** `{}`: {}\n", d.severity, d.source, d.message));
            }
        }
        if !self.resolved_diagnostics.is_empty() {
            s.push_str("\n### Resolved diagnostics\n\n");
            for d in &self.resolved_diagnostics {
                s.push_str(&format!("- ~~`{}`: {}~~\n", d.source, d.message));
            }
        }
        if !self.register_changes.is_empty() {
            s.push_str("\n<details><summary>Configuration register changes (");
            s.push_str(&self.register_changes.len().to_string());
            s.push_str(")</summary>\n\n| Register | Base | Head |\n|---|---|---|\n");
            for (p, r, a, b) in self.register_changes.iter().take(80) {
                s.push_str(&format!("| {p}.{r} | `0x{a:08X}` | `0x{b:08X}` |\n"));
            }
            s.push_str("\n</details>\n");
        }
        s.push_str(&format!(
            "\n{}\n",
            if self.regressions == 0 {
                "✅ No regressions beyond tolerance.".to_string()
            } else {
                format!("⚠️ {} metric(s) regressed.", self.regressions)
            }
        ));
        s
    }
}
