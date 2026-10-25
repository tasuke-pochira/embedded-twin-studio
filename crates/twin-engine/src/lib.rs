//! twin-engine: the physical world around the emulated board (environment,
//! power, thermal), fault injection, deterministic scenarios, snapshots and
//! reports, and the real-time synchroniser.

pub mod environment;
pub mod faults;
pub mod pacer;
pub mod power;
pub mod recorder;
pub mod report;
pub mod scenario;
pub mod snapshot;
pub mod thermal;
pub mod twin;

pub use environment::{EnvUpdate, Environment};
pub use faults::{BitFlipTarget, FaultSpec};
pub use pacer::Pacer;
pub use scenario::{Scenario, ScenarioReport};
pub use snapshot::{TwinSnapshot, diff};
pub use twin::{PS_PER_MS, Stimulus, Twin, TwinOptions};

use serde::{Deserialize, Serialize};
use twin_core::cpu::instr::MemSize;

/// Control commands accepted from Studio clients (JSON over WebSocket/REST).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    Run,
    Pause,
    /// Execute `count` instructions (default 1).
    Step {
        #[serde(default)]
        count: Option<u32>,
    },
    Reset,
    /// Simulated seconds per wall second; 0 = as fast as possible.
    SetSpeed {
        speed: f64,
    },
    Stimulus {
        stimulus: Stimulus,
    },
    InjectFault {
        fault: FaultSpec,
        #[serde(default)]
        duration_ms: Option<f64>,
    },
    ClearFaults,
    SetBreakpoint {
        addr: u32,
    },
    ClearBreakpoint {
        addr: u32,
    },
    WriteMemory {
        addr: u32,
        value: u32,
        #[serde(default = "word")]
        size: u8,
    },
}

fn word() -> u8 {
    4
}

/// Outcome of a command for the caller.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct CommandResult {
    pub ok: bool,
    pub message: String,
}

impl CommandResult {
    pub fn ok(msg: impl Into<String>) -> Self {
        CommandResult { ok: true, message: msg.into() }
    }
    pub fn err(msg: impl Into<String>) -> Self {
        CommandResult { ok: false, message: msg.into() }
    }
}

impl Twin {
    /// Execute commands that act on the twin itself. Run/Pause/SetSpeed are
    /// session state owned by the caller and are reported back unchanged.
    pub fn execute(&mut self, cmd: &Command) -> CommandResult {
        match cmd {
            Command::Run | Command::Pause | Command::SetSpeed { .. } => CommandResult::ok("session"),
            Command::Step { count } => {
                let n = count.unwrap_or(1).clamp(1, 1_000_000);
                let mut last = twin_core::StopReason::Step;
                for _ in 0..n {
                    last = self.step_instruction();
                    if !matches!(last, twin_core::StopReason::Step) {
                        break;
                    }
                }
                CommandResult::ok(format!("{last:?} at 0x{:08x}", self.machine.cpu.pc()))
            }
            Command::Reset => {
                self.apply(&Stimulus::Reset);
                CommandResult::ok("reset")
            }
            Command::Stimulus { stimulus } => {
                self.apply(stimulus);
                CommandResult::ok("applied")
            }
            Command::InjectFault { fault, duration_ms } => {
                let label = fault.label();
                let id = self.inject(fault.clone(), *duration_ms);
                let detail = self.faults.history.iter().find(|h| h.id == id).map(|h| h.detail.clone()).unwrap_or_default();
                CommandResult::ok(format!("{label}: {detail}"))
            }
            Command::ClearFaults => {
                self.clear_faults();
                CommandResult::ok("faults cleared")
            }
            Command::SetBreakpoint { addr } => {
                self.machine.breakpoints.insert(*addr & !1);
                CommandResult::ok(format!("breakpoint at 0x{:08x}", addr & !1))
            }
            Command::ClearBreakpoint { addr } => {
                self.machine.breakpoints.remove(&(*addr & !1));
                CommandResult::ok("breakpoint cleared")
            }
            Command::WriteMemory { addr, value, size } => {
                let sz = match size {
                    1 => MemSize::Byte,
                    2 => MemSize::Half,
                    _ => MemSize::Word,
                };
                if self.machine.soc.poke(*addr, sz, *value) {
                    CommandResult::ok("written")
                } else {
                    CommandResult::err(format!("0x{addr:08x} is not writable"))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_json() {
        let c: Command = serde_json::from_str(r#"{"cmd":"inject_fault","fault":{"type":"brownout","vdd":1.5},"duration_ms":10}"#).unwrap();
        assert_eq!(c, Command::InjectFault { fault: FaultSpec::Brownout { vdd: 1.5 }, duration_ms: Some(10.0) });
        let c: Command = serde_json::from_str(r#"{"cmd":"stimulus","stimulus":{"type":"uart_send","text":"m"}}"#).unwrap();
        assert!(matches!(c, Command::Stimulus { .. }));
    }
}
