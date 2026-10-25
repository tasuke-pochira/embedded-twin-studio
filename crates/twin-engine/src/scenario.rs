//! Deterministic scenarios: firmware + stimuli + faults + assertions, run
//! headless (CI) to produce a pass/fail report and a snapshot.

use crate::environment::EnvUpdate;
use crate::faults::FaultSpec;
use crate::snapshot::TwinSnapshot;
use crate::twin::{PS_PER_MS, Stimulus, Twin, TwinOptions};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use twin_core::BoardConfig;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Board file, relative to the scenario file. Defaults to the bundled board.
    #[serde(default)]
    pub board: Option<PathBuf>,
    /// Firmware image, relative to the scenario file.
    pub firmware: PathBuf,
    pub duration_ms: f64,
    #[serde(default = "default_seed")]
    pub seed: u64,
    #[serde(default)]
    pub environment: Option<EnvUpdate>,
    #[serde(default)]
    pub stimulus: Vec<TimedStimulus>,
    #[serde(default)]
    pub fault: Vec<TimedFault>,
    #[serde(default)]
    pub expect: Vec<Expectation>,
}

fn default_seed() -> u64 {
    1
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimedStimulus {
    pub at_ms: f64,
    pub action: Stimulus,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimedFault {
    pub at_ms: f64,
    #[serde(default)]
    pub duration_ms: Option<f64>,
    pub kind: FaultSpec,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Expectation {
    UartContains {
        text: String,
        #[serde(default = "one")]
        count_at_least: usize,
    },
    UartNotContains {
        text: String,
    },
    ResetCount {
        #[serde(default)]
        min: Option<usize>,
        #[serde(default)]
        max: Option<usize>,
    },
    ResetCause {
        cause: String,
    },
    NoLockup,
    MaxAvgCurrentMa {
        value: f64,
    },
    MaxJunctionC {
        value: f64,
    },
    NoErrorDiagnostics,
    DiagnosticContains {
        text: String,
    },
    LedDuty {
        led: String,
        min: f64,
        max: f64,
    },
    CpuState {
        state: String,
    },
}

fn one() -> usize {
    1
}

#[derive(Clone, Debug, Serialize)]
pub struct AssertionResult {
    pub expectation: Expectation,
    pub passed: bool,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ScenarioReport {
    pub name: String,
    pub passed: bool,
    pub wall_ms: f64,
    pub realtime_factor: f64,
    pub assertions: Vec<AssertionResult>,
    pub snapshot: TwinSnapshot,
}

impl Scenario {
    pub fn from_file(path: &Path) -> Result<(Scenario, PathBuf), String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let s: Scenario = toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
        Ok((s, dir))
    }

    pub fn build_twin(&self, base_dir: &Path) -> Result<Twin, String> {
        let board = match &self.board {
            Some(p) => {
                let p = base_dir.join(p);
                let text = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
                BoardConfig::from_toml(&text).map_err(|e| e.to_string())?
            }
            None => BoardConfig::default_board(),
        };
        let fw_path = base_dir.join(&self.firmware);
        let bytes = std::fs::read(&fw_path).map_err(|e| format!("{}: {e}", fw_path.display()))?;
        let mut twin = Twin::new(board, TwinOptions { seed: self.seed, ..Default::default() });
        if let Some(env) = &self.environment {
            twin.apply(&Stimulus::Env(env.clone()));
            twin.soak();
        }
        let name = fw_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        twin.load_firmware(&name, &bytes)?;
        for s in &self.stimulus {
            twin.schedule((s.at_ms * PS_PER_MS as f64) as u64, s.action.clone());
        }
        for f in &self.fault {
            twin.faults.schedule((f.at_ms * PS_PER_MS as f64) as u64, f.kind.clone(), f.duration_ms.map(|d| (d * PS_PER_MS as f64) as u64));
        }
        Ok(twin)
    }

    pub fn run(&self, base_dir: &Path) -> Result<ScenarioReport, String> {
        let mut twin = self.build_twin(base_dir)?;
        let start = std::time::Instant::now();
        let total = (self.duration_ms * PS_PER_MS as f64) as u64;
        // Debug stops (BKPT, semihosting exit) end the run early.
        let _ = twin.advance(total);
        Ok(self.report(&mut twin, start.elapsed().as_secs_f64()))
    }

    /// Evaluate the expectations against a twin that has already been run.
    pub fn report(&self, twin: &mut Twin, wall_s: f64) -> ScenarioReport {
        let assertions = self.expect.iter().map(|e| evaluate(e, twin)).collect::<Vec<_>>();
        let snapshot = TwinSnapshot::capture(twin);
        ScenarioReport {
            name: self.name.clone(),
            passed: assertions.iter().all(|a| a.passed),
            wall_ms: wall_s * 1000.0,
            realtime_factor: (twin.time_ps() as f64 / 1e12) / wall_s.max(1e-9),
            assertions,
            snapshot,
        }
    }
}

fn evaluate(e: &Expectation, t: &mut Twin) -> AssertionResult {
    let console = t.recorder.console_text();
    let (passed, detail) = match e {
        Expectation::UartContains { text, count_at_least } => {
            let n = console.matches(text.as_str()).count();
            (n >= *count_at_least, format!("found {n} occurrence(s)"))
        }
        Expectation::UartNotContains { text } => {
            let n = console.matches(text.as_str()).count();
            (n == 0, format!("found {n} occurrence(s)"))
        }
        Expectation::ResetCount { min, max } => {
            // The initial power-on reset is not counted.
            let n = t.machine.resets.len().saturating_sub(1);
            (min.is_none_or(|m| n >= m) && max.is_none_or(|m| n <= m), format!("{n} reset(s) after power-on"))
        }
        Expectation::ResetCause { cause } => {
            let causes: Vec<&str> = t.machine.resets.iter().skip(1).map(|r| r.cause.name()).collect();
            (causes.contains(&cause.as_str()), format!("causes: {causes:?}"))
        }
        Expectation::NoLockup => {
            let locked = t.machine.cpu.state == twin_core::cpu::CpuState::Lockup;
            (!locked, t.machine.cpu.lockup_reason.clone().unwrap_or_else(|| "no lockup".into()))
        }
        Expectation::MaxAvgCurrentMa { value } => {
            let avg = t.avg_current_ma();
            (avg <= *value, format!("average {avg:.3} mA"))
        }
        Expectation::MaxJunctionC { value } => (t.thermal.junction_c <= *value, format!("junction {:.2} °C", t.thermal.junction_c)),
        Expectation::NoErrorDiagnostics => {
            let errs: Vec<String> = t
                .machine
                .soc
                .trace
                .all_diagnostics
                .iter()
                .filter(|d| d.severity == twin_core::trace::Severity::Error)
                .map(|d| format!("{}: {}", d.source, d.message))
                .collect();
            (errs.is_empty(), if errs.is_empty() { "none".into() } else { errs.join("; ") })
        }
        Expectation::DiagnosticContains { text } => {
            let hit = t.machine.soc.trace.all_diagnostics.iter().any(|d| d.message.contains(text.as_str()));
            (hit, if hit { "present".into() } else { "absent".into() })
        }
        Expectation::LedDuty { led, min, max } => match t.machine.soc.devices.leds.iter().find(|l| &l.id == led).cloned() {
            Some(l) => {
                let d = t.machine.soc.led_duty(&l);
                (d >= *min && d <= *max, format!("duty {d:.3}"))
            }
            None => (false, format!("no LED {led}")),
        },
        Expectation::CpuState { state } => {
            let s = TwinSnapshot::capture(t).cpu.state;
            (&s == state, format!("state {s}"))
        }
    };
    AssertionResult { expectation: e.clone(), passed, detail }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scenario_toml_parses() {
        let text = r#"
            name = "brownout"
            firmware = "../firmware/build/demo.elf"
            duration_ms = 1500
            [environment]
            ambient_c = 40.0
            [[stimulus]]
            at_ms = 200
            action = { type = "press", id = "B1", ms = 30 }
            [[fault]]
            at_ms = 500
            duration_ms = 20
            kind = { type = "brownout", vdd = 1.6 }
            [[expect]]
            type = "reset_cause"
            cause = "brownout"
            [[expect]]
            type = "uart_contains"
            text = "reset="
            count_at_least = 2
        "#;
        let s: Scenario = toml::from_str(text).unwrap();
        assert_eq!(s.fault[0].kind, FaultSpec::Brownout { vdd: 1.6 });
        assert_eq!(s.expect.len(), 2);
        assert_eq!(s.environment.unwrap().ambient_c, Some(40.0));
    }
}
