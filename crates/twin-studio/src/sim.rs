//! The simulation session thread. It owns the [`Twin`], paces it against the
//! wall clock, executes commands, serves GDB requests and publishes TWF1
//! frames to every subscriber through a broadcast channel.

use crate::frames::{self, SessionView};
use bytes::Bytes;
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, oneshot, watch};
use twin_core::StopReason;
use twin_engine::faults::LinkState;
use twin_engine::{Command, CommandResult, Pacer, Twin, TwinSnapshot};
use twin_gdb::StopEvent;
use twin_gdb::machine_target::{read_mem, read_regs, stop_event, write_mem, write_reg};
use twin_proto::{Encoder, RunState};

pub const FRAME_INTERVAL: Duration = Duration::from_millis(33);

#[derive(Clone, Debug, Serialize)]
pub struct FirmwareInfo {
    pub name: Option<String>,
    pub hash: Option<String>,
    pub format: Option<String>,
    pub entry: Option<u32>,
    pub flash_bytes: u32,
    pub ram_bytes: u32,
    pub sections: Vec<(String, u32, u32)>,
    pub symbols: Vec<SymbolInfo>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SymbolInfo {
    pub name: String,
    pub addr: u32,
    pub size: u32,
    pub func: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum ReportKind {
    PowerCsv,
    PowerJson,
    PowerHtml,
    BoardSvg,
}

#[derive(Debug)]
pub enum GdbOp {
    Attach(bool),
    ReadRegs,
    WriteReg(usize, u32),
    ReadMem(u32, usize),
    WriteMem(u32, Vec<u8>),
    Step,
    Resume,
    PollStop,
    Halt,
    Breakpoint(u32, bool),
    Monitor(String),
}

#[derive(Debug)]
pub enum GdbReply {
    Regs([u32; 23]),
    Mem(Option<Vec<u8>>),
    Done(bool),
    Stop(Option<StopEvent>),
    Text(String),
}

pub enum SimRequest {
    Command(Command, oneshot::Sender<CommandResult>),
    LoadFirmware { name: String, bytes: Vec<u8>, reply: oneshot::Sender<Result<FirmwareInfo, String>> },
    FirmwareInfo(oneshot::Sender<FirmwareInfo>),
    Snapshot(oneshot::Sender<TwinSnapshot>),
    Report(ReportKind, oneshot::Sender<String>),
    Disasm { addr: Option<u32>, count: usize, reply: oneshot::Sender<Value> },
    Memory { addr: u32, len: usize, reply: oneshot::Sender<Option<Vec<u8>>> },
    History(oneshot::Sender<Value>),
    Metrics(oneshot::Sender<Metrics>),
    Gdb(GdbOp, oneshot::Sender<GdbReply>),
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Metrics {
    pub sim_time_s: f64,
    pub cycles: u64,
    pub instructions: u64,
    pub realtime_ratio: f64,
    pub mips: f64,
    pub running: bool,
    pub supply_current_ma: f64,
    pub avg_current_ma: f64,
    pub junction_c: f64,
    pub resets: usize,
    pub subscribers: usize,
    pub dropped_events: u64,
}

/// Handle to the session thread.
#[derive(Clone)]
pub struct SimHandle {
    tx: mpsc::Sender<SimRequest>,
    pub frames: broadcast::Sender<Bytes>,
    pub link: watch::Receiver<LinkState>,
}

impl SimHandle {
    pub fn from_parts(tx: mpsc::Sender<SimRequest>, frames: broadcast::Sender<Bytes>, link: watch::Receiver<LinkState>) -> Self {
        SimHandle { tx, frames, link }
    }

    pub fn send(&self, req: SimRequest) -> bool {
        self.tx.send(req).is_ok()
    }

    /// Send a request built around a fresh oneshot and await its reply.
    pub async fn ask<T>(&self, make: impl FnOnce(oneshot::Sender<T>) -> SimRequest) -> Option<T> {
        let (tx, rx) = oneshot::channel();
        if !self.send(make(tx)) {
            return None;
        }
        rx.await.ok()
    }

    /// Blocking variant for non-async threads (GDB bridge).
    pub fn ask_blocking<T>(&self, make: impl FnOnce(oneshot::Sender<T>) -> SimRequest) -> Option<T> {
        let (tx, rx) = oneshot::channel();
        if !self.send(make(tx)) {
            return None;
        }
        rx.blocking_recv().ok()
    }
}

struct Session {
    twin: Twin,
    running: bool,
    halted: Option<StopReason>,
    pacer: Pacer,
    enc: Encoder,
    frames: broadcast::Sender<Bytes>,
    link: watch::Sender<LinkState>,
    sent_faults: usize,
    gdb_attached: bool,
    gdb_waiting: bool,
    gdb_stop: Option<StopEvent>,
    last_frame: Instant,
    mips: f64,
    /// Effective simulated-seconds per wall-second over the last window.
    effective: f64,
    last_instr: u64,
    last_sim_ps: u64,
    last_mips_at: Instant,
    dirty: bool,
}

pub fn spawn(twin: Twin, speed: f64, start_running: bool) -> SimHandle {
    let (tx, rx) = mpsc::channel();
    let (frames, _) = broadcast::channel(2048);
    let (link_tx, link_rx) = watch::channel(LinkState::default());
    let handle = SimHandle { tx, frames: frames.clone(), link: link_rx };
    std::thread::Builder::new()
        .name("twin-sim".into())
        .spawn(move || {
            let running = start_running && twin.firmware_name.is_some();
            let mut s = Session {
                last_instr: twin.machine.cpu.instr_count,
                last_sim_ps: twin.time_ps(),
                effective: 0.0,
                twin,
                running,
                halted: None,
                pacer: Pacer::new(speed),
                enc: Encoder::new(),
                frames,
                link: link_tx,
                sent_faults: 0,
                gdb_attached: false,
                gdb_waiting: false,
                gdb_stop: None,
                last_frame: Instant::now(),
                mips: 0.0,
                last_mips_at: Instant::now(),
                dirty: true,
            };
            s.run(rx);
        })
        .expect("spawn sim thread");
    handle
}

impl Session {
    fn run_state(&self) -> RunState {
        if self.twin.firmware_name.is_none() {
            RunState::NoFirmware
        } else if self.running {
            RunState::Running
        } else if self.halted.is_some() {
            RunState::Halted
        } else {
            RunState::Paused
        }
    }

    fn run(&mut self, rx: mpsc::Receiver<SimRequest>) {
        loop {
            let timeout = if self.running { Duration::ZERO } else { Duration::from_millis(20) };
            match rx.recv_timeout(timeout) {
                Ok(req) => {
                    self.handle(req);
                    while let Ok(req) = rx.try_recv() {
                        self.handle(req);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            if self.running {
                let slice = self.pacer.plan();
                if slice > 0 {
                    let t0 = Instant::now();
                    let before = self.twin.time_ps();
                    let r = self.twin.advance(slice);
                    self.pacer.report(self.twin.time_ps() - before, t0.elapsed());
                    if r != StopReason::Budget {
                        self.stopped(r);
                    }
                }
                if self.pacer.speed > 0.0 && self.last_frame.elapsed() < FRAME_INTERVAL {
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
            let _ = self.link.send_if_modified(|l| {
                if *l != self.twin.faults.link {
                    *l = self.twin.faults.link.clone();
                    true
                } else {
                    false
                }
            });
            let interval = if self.running { FRAME_INTERVAL } else { Duration::from_millis(250) };
            if self.dirty || self.last_frame.elapsed() >= interval {
                self.publish();
            }
        }
    }

    fn stopped(&mut self, r: StopReason) {
        self.running = false;
        self.halted = Some(r);
        if self.gdb_waiting {
            self.gdb_stop = Some(stop_event(r));
            self.gdb_waiting = false;
        }
        let pc = self.twin.machine.cpu.pc();
        let sym = self.twin.machine.symbolize(pc);
        self.log(json!({ "type": "stop", "reason": r, "pc": pc, "symbol": sym }));
        self.dirty = true;
    }

    fn log(&mut self, v: Value) {
        let f = self.enc.log(&v);
        let _ = self.frames.send(f);
    }

    fn publish(&mut self) {
        let listeners = self.frames.receiver_count() > 0;
        let elapsed = self.last_mips_at.elapsed().as_secs_f64();
        if elapsed >= 0.25 {
            let instr = self.twin.machine.cpu.instr_count;
            let rate = instr.saturating_sub(self.last_instr) as f64 / elapsed / 1e6;
            self.mips = if self.running { rate } else { 0.0 };
            let sim = self.twin.time_ps();
            let eff = sim.saturating_sub(self.last_sim_ps) as f64 / 1e12 / elapsed;
            self.effective = if self.running { eff } else { 0.0 };
            self.last_instr = instr;
            self.last_sim_ps = sim;
            self.last_mips_at = Instant::now();
        }
        let frames = frames::drain(&mut self.twin, &mut self.enc, &mut self.sent_faults, listeners);
        if listeners {
            let view = SessionView {
                run_state: self.run_state() as u8,
                gdb_attached: self.gdb_attached,
                speed: self.pacer.speed as f32,
                realtime: self.effective as f32,
                mips: self.mips as f32,
            };
            let t = frames::telemetry(&mut self.twin, &view);
            let _ = self.frames.send(self.enc.telemetry(&t));
            for f in frames {
                let _ = self.frames.send(f);
            }
        }
        self.last_frame = Instant::now();
        self.dirty = false;
    }

    fn firmware_info(&self) -> FirmwareInfo {
        let img = self.twin.machine.image.as_ref();
        FirmwareInfo {
            name: self.twin.firmware_name.clone(),
            hash: self.twin.firmware_hash.clone(),
            format: img.map(|i| i.format.to_string()),
            entry: img.map(|i| i.entry),
            flash_bytes: img.map(|i| i.usage.flash).unwrap_or(0),
            ram_bytes: img.map(|i| i.usage.ram).unwrap_or(0),
            sections: img.map(|i| i.usage.sections.clone()).unwrap_or_default(),
            symbols: img
                .map(|i| {
                    i.symbols.iter().map(|s| SymbolInfo { name: s.name.clone(), addr: s.addr, size: s.size, func: s.is_func }).collect()
                })
                .unwrap_or_default(),
        }
    }

    fn handle(&mut self, req: SimRequest) {
        self.dirty = true;
        match req {
            SimRequest::Command(cmd, reply) => {
                let res = self.command(&cmd);
                let _ = reply.send(res);
            }
            SimRequest::LoadFirmware { name, bytes, reply } => {
                let res = self.twin.load_firmware(&name, &bytes).map(|_| {
                    self.halted = None;
                    self.sent_faults = self.twin.faults.history.len();
                    self.firmware_info()
                });
                if let Ok(info) = &res {
                    self.log(json!({ "type": "firmware", "name": info.name, "hash": info.hash, "flash_bytes": info.flash_bytes, "ram_bytes": info.ram_bytes }));
                }
                let _ = reply.send(res);
            }
            SimRequest::FirmwareInfo(reply) => {
                let _ = reply.send(self.firmware_info());
            }
            SimRequest::Snapshot(reply) => {
                let _ = reply.send(TwinSnapshot::capture(&mut self.twin));
            }
            SimRequest::Report(kind, reply) => {
                use twin_engine::report;
                let body = match kind {
                    ReportKind::PowerCsv => report::power_csv(&self.twin),
                    ReportKind::PowerJson => report::power_json(&self.twin).to_string(),
                    ReportKind::PowerHtml => report::power_html(&self.twin),
                    ReportKind::BoardSvg => report::board_svg(&self.twin),
                };
                let _ = reply.send(body);
            }
            SimRequest::Disasm { addr, count, reply } => {
                let pc = self.twin.machine.cpu.pc();
                let start = addr.unwrap_or_else(|| pc.saturating_sub(16));
                let lines = self.twin.machine.disassemble(start, count.min(512));
                let _ = reply.send(json!({ "pc": pc, "lines": lines, "breakpoints": self.twin.machine.breakpoints }));
            }
            SimRequest::Memory { addr, len, reply } => {
                let _ = reply.send(read_mem(&mut self.twin.machine, addr, len.min(64 * 1024)));
            }
            SimRequest::History(reply) => {
                let r = &self.twin.recorder;
                let edges: Vec<_> = r.edges.iter().rev().take(20_000).rev().collect();
                let bus: Vec<_> = r.bus.iter().rev().take(5_000).rev().collect();
                let power: Vec<_> = r.power_recent.iter().collect();
                let _ = reply.send(json!({
                    "console": r.console_tail(64 * 1024),
                    "semihost": String::from_utf8_lossy(&r.semihost),
                    "edges": edges,
                    "bus": bus,
                    "power": power,
                    "diagnostics": self.twin.machine.soc.trace.all_diagnostics,
                    "faults": self.twin.faults.history,
                    "active_faults": self.twin.faults.active,
                    "environment": self.twin.env,
                }));
            }
            SimRequest::Metrics(reply) => {
                let m = &self.twin.machine;
                let _ = reply.send(Metrics {
                    sim_time_s: m.time_ps() as f64 / 1e12,
                    cycles: m.cycles(),
                    instructions: m.cpu.instr_count,
                    realtime_ratio: self.pacer.achieved,
                    mips: self.mips,
                    running: self.running,
                    supply_current_ma: self.twin.last_power.total_ma,
                    avg_current_ma: self.twin.avg_current_ma(),
                    junction_c: self.twin.thermal.junction_c,
                    resets: m.resets.len(),
                    subscribers: self.frames.receiver_count(),
                    dropped_events: self.twin.recorder.dropped_events,
                });
            }
            SimRequest::Gdb(op, reply) => {
                let r = self.gdb(op);
                let _ = reply.send(r);
            }
        }
    }

    fn command(&mut self, cmd: &Command) -> CommandResult {
        match cmd {
            Command::Run => {
                if self.twin.firmware_name.is_none() {
                    return CommandResult::err("no firmware loaded");
                }
                self.running = true;
                self.halted = None;
                self.pacer.resync();
                CommandResult::ok("running")
            }
            Command::Pause => {
                self.running = false;
                if self.gdb_waiting {
                    self.gdb_stop = Some(StopEvent::Interrupted);
                    self.gdb_waiting = false;
                }
                CommandResult::ok("paused")
            }
            Command::SetSpeed { speed } => {
                self.pacer.speed = speed.clamp(0.0, 1000.0);
                self.pacer.resync();
                CommandResult::ok(format!("speed {}", self.pacer.speed))
            }
            Command::Step { .. } => {
                self.running = false;
                let r = self.twin.execute(cmd);
                self.halted = Some(StopReason::Step);
                r
            }
            Command::Reset => {
                let r = self.twin.execute(cmd);
                self.halted = None;
                r
            }
            other => self.twin.execute(other),
        }
    }

    fn gdb(&mut self, op: GdbOp) -> GdbReply {
        let m = &mut self.twin.machine;
        match op {
            GdbOp::Attach(on) => {
                self.gdb_attached = on;
                if on {
                    self.running = false;
                    self.log(json!({ "type": "gdb", "attached": true }));
                } else {
                    self.gdb_waiting = false;
                    self.log(json!({ "type": "gdb", "attached": false }));
                }
                GdbReply::Done(true)
            }
            GdbOp::ReadRegs => GdbReply::Regs(read_regs(m)),
            GdbOp::WriteReg(n, v) => {
                write_reg(m, n, v);
                GdbReply::Done(true)
            }
            GdbOp::ReadMem(a, l) => GdbReply::Mem(read_mem(m, a, l)),
            GdbOp::WriteMem(a, d) => GdbReply::Done(write_mem(m, a, &d)),
            GdbOp::Step => {
                self.running = false;
                let r = self.twin.step_instruction();
                self.halted = Some(r);
                GdbReply::Stop(Some(stop_event(r)))
            }
            GdbOp::Resume => {
                self.gdb_stop = None;
                self.gdb_waiting = true;
                self.running = true;
                self.halted = None;
                self.pacer.resync();
                GdbReply::Done(true)
            }
            GdbOp::PollStop => GdbReply::Stop(self.gdb_stop.take()),
            GdbOp::Halt => {
                self.running = false;
                self.gdb_waiting = false;
                self.gdb_stop = None;
                GdbReply::Stop(Some(StopEvent::Interrupted))
            }
            GdbOp::Breakpoint(a, set) => {
                if set {
                    m.breakpoints.insert(a & !1);
                } else {
                    m.breakpoints.remove(&(a & !1));
                }
                GdbReply::Done(true)
            }
            GdbOp::Monitor(cmd) => GdbReply::Text(twin_gdb::machine_target::monitor(m, &cmd)),
        }
    }
}
