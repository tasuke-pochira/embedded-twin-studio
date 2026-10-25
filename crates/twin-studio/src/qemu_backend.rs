//! QEMU backend: the firmware runs in `qemu-system-arm` (netduinoplus2,
//! STM32F405) and the Studio observes it through QEMU's GDB stub — CPU
//! registers, peripheral registers, memory, disassembly, breakpoints and the
//! routed USART console. Physics, power, waveforms and fault injection need
//! the native twin and are reported as unavailable.

use crate::sim::{FirmwareInfo, GdbReply, Metrics, SimHandle, SimRequest, SymbolInfo};
use bytes::Bytes;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, watch};
use twin_core::cpu::decode::{decode16, decode32, is_32bit};
use twin_core::{BoardConfig, FirmwareImage};
use twin_engine::{Command, CommandResult, TwinSnapshot};
use twin_gdb::RspClient;
use twin_gdb::qemu::{QemuInstance, QemuOptions};
use twin_proto::{Encoder, RunState, Telemetry};

struct QemuSession {
    opts: QemuOptions,
    elf: Option<PathBuf>,
    image: Option<FirmwareImage>,
    fw_name: Option<String>,
    qemu: Option<QemuInstance>,
    client: Option<RspClient>,
    running: bool,
    enc: Encoder,
    frames: broadcast::Sender<Bytes>,
    console_sent: usize,
    regs: Vec<u32>,
    started: Instant,
    error: Option<String>,
    /// Link-impairment channel; the QEMU backend never degrades the link.
    _link: watch::Sender<twin_engine::faults::LinkState>,
}

pub fn spawn(board: &BoardConfig, elf: Option<(String, Vec<u8>)>, binary: PathBuf, start_running: bool) -> SimHandle {
    let (tx, rx) = mpsc::channel();
    let (frames, _) = broadcast::channel(2048);
    let (link_tx, link_rx) = watch::channel(Default::default());
    let handle = SimHandle::from_parts(tx, frames.clone(), link_rx);
    let console_usart = board.consoles.first().map(|c| twin_core::soc::map::usart_index(c.usart).unwrap_or(1)).unwrap_or(1);
    std::thread::Builder::new()
        .name("twin-qemu".into())
        .spawn(move || {
            let mut s = QemuSession {
                opts: QemuOptions { binary, console_usart, ..Default::default() },
                elf: None,
                image: None,
                fw_name: None,
                qemu: None,
                client: None,
                running: false,
                enc: Encoder::new(),
                frames,
                console_sent: 0,
                regs: vec![0; 17],
                started: Instant::now(),
                error: None,
                _link: link_tx,
            };
            if let Some((name, bytes)) = elf {
                if let Err(e) = s.load(&name, &bytes) {
                    tracing::error!(error = %e, "QEMU backend: loading firmware failed");
                }
                s.running = start_running && s.client.is_some();
            }
            s.run(rx);
        })
        .expect("spawn qemu thread");
    handle
}

impl QemuSession {
    fn load(&mut self, name: &str, bytes: &[u8]) -> Result<FirmwareInfo, String> {
        let img = FirmwareImage::parse(bytes, 0x0800_0000).map_err(|e| e.to_string())?;
        if img.format != "elf" {
            return Err("the QEMU backend needs an ELF image (-kernel)".into());
        }
        let path = std::env::temp_dir().join(format!("twin-qemu-{}.elf", std::process::id()));
        std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
        self.client = None;
        self.qemu = None;
        let q = QemuInstance::launch(&path, &self.opts).map_err(|e| e.to_string())?;
        let c = q.connect().map_err(|e| format!("connecting to QEMU gdbstub: {e}"))?;
        self.qemu = Some(q);
        self.client = Some(c);
        self.elf = Some(path);
        self.image = Some(img);
        self.fw_name = Some(name.to_string());
        self.console_sent = 0;
        self.started = Instant::now();
        self.error = None;
        Ok(self.info())
    }

    fn info(&self) -> FirmwareInfo {
        let img = self.image.as_ref();
        FirmwareInfo {
            name: self.fw_name.clone(),
            hash: None,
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

    fn run(&mut self, rx: mpsc::Receiver<SimRequest>) {
        let mut last_frame = Instant::now() - Duration::from_secs(1);
        loop {
            let wait = if self.running { Duration::from_millis(5) } else { Duration::from_millis(100) };
            match rx.recv_timeout(wait) {
                Ok(req) => {
                    self.handle(req);
                    while let Ok(r) = rx.try_recv() {
                        self.handle(r);
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            if self.running {
                self.run_slice(Duration::from_millis(50));
            }
            if last_frame.elapsed() >= Duration::from_millis(100) {
                self.publish();
                last_frame = Instant::now();
            }
        }
    }

    /// Let QEMU run for `dur`, then halt it to sample state.
    fn run_slice(&mut self, dur: Duration) {
        let Some(c) = self.client.as_mut() else { return };
        if c.cont().is_err() {
            self.fail("QEMU connection lost");
            return;
        }
        match c.wait_stop(dur) {
            Ok(Some(stop)) => {
                // Stopped on its own (breakpoint / exit).
                self.running = false;
                let pc = c.read_register(15).unwrap_or(0);
                let v = json!({ "type": "stop", "reason": { "reason": "breakpoint", "pc": pc }, "pc": pc, "detail": stop });
                let f = self.enc.log(&v);
                let _ = self.frames.send(f);
            }
            Ok(None) => {
                if c.interrupt().is_err() {
                    self.fail("QEMU did not halt");
                }
            }
            Err(e) => self.fail(&format!("QEMU: {e}")),
        }
    }

    fn fail(&mut self, msg: &str) {
        self.running = false;
        self.error = Some(msg.to_string());
        self.client = None;
        let f = self.enc.log(&json!({ "type": "diag", "severity": "error", "source": "qemu", "message": msg, "t_ps": 0 }));
        let _ = self.frames.send(f);
    }

    fn read_block(&mut self, lo: u32, hi: u32) -> Vec<u32> {
        let len = (hi - lo + 4) as usize;
        match self.client.as_mut().map(|c| c.read_memory(lo, len)) {
            Some(Ok(b)) => b
                .chunks(4)
                .map(|w| u32::from_le_bytes([w[0], w[1], w.get(2).copied().unwrap_or(0), w.get(3).copied().unwrap_or(0)]))
                .collect(),
            _ => vec![0; len / 4],
        }
    }

    fn peripheral_registers(&mut self) -> Vec<u32> {
        let list = twin_core::regmap::register_list();
        let mut values = vec![0u32; list.len()];
        let mut idx = 0;
        for p in twin_core::regmap::peripherals() {
            let addrs: Vec<u32> = p.registers.iter().map(|r| r.addr).collect();
            let (lo, hi) = (*addrs.iter().min().unwrap_or(&p.base), *addrs.iter().max().unwrap_or(&p.base));
            let block = self.read_block(lo, hi);
            for a in addrs {
                values[idx] = block.get(((a - lo) / 4) as usize).copied().unwrap_or(0);
                idx += 1;
            }
        }
        values
    }

    /// QEMU is halted between run slices, so registers can be read directly.
    fn refresh_regs(&mut self) {
        if let Some(Ok((core, xpsr))) = self.client.as_mut().map(|c| c.read_core_registers()) {
            self.regs = core.to_vec();
            self.regs.push(xpsr);
        }
    }

    fn publish(&mut self) {
        if self.frames.receiver_count() == 0 || self.client.is_none() {
            return;
        }
        self.refresh_regs();
        let mut regs = [0u32; 23];
        for (i, v) in self.regs.iter().take(17).enumerate() {
            regs[i] = *v;
        }
        let registers = self.peripheral_registers();
        let t = Telemetry {
            t_ps: (self.started.elapsed().as_secs_f64() * 1e12) as u64,
            run_state: if self.running { RunState::Running as u8 } else { RunState::Paused as u8 },
            hclk_hz: 16_000_000,
            regs,
            speed: 1.0,
            realtime: if self.running { 1.0 } else { 0.0 },
            vdd: 3.3,
            ambient_c: 25.0,
            junction_c: 25.0,
            board_c: 25.0,
            flags: 1, // bit0: QEMU backend (no physics / power / waveforms)
            registers,
            ..Default::default()
        };
        let f = self.enc.telemetry(&t);
        let _ = self.frames.send(f);
        if let Some(q) = &self.qemu {
            let out = q.output.lock().unwrap();
            if out.len() > self.console_sent {
                let console_ch = (self.opts.console_usart as u8 + 1).min(6);
                let data: Vec<(u8, u8)> = out[self.console_sent..].iter().map(|b| (console_ch, *b)).collect();
                self.console_sent = out.len();
                drop(out);
                let f = self.enc.console(&data);
                let _ = self.frames.send(f);
            }
        }
    }

    fn disasm(&mut self, addr: Option<u32>, count: usize) -> Value {
        self.refresh_regs();
        let pc = self.regs.get(15).copied().unwrap_or(0);
        let start = addr.unwrap_or(pc.saturating_sub(16)) & !1;
        let bytes = self.client.as_mut().and_then(|c| c.read_memory(start, count * 4 + 4).ok()).unwrap_or_default();
        let mut lines = Vec::new();
        let mut off = 0usize;
        while lines.len() < count && off + 2 <= bytes.len() {
            let hw1 = u16::from_le_bytes([bytes[off], bytes[off + 1]]);
            let a = start + off as u32;
            let (instr, len) = if is_32bit(hw1) && off + 4 <= bytes.len() {
                (decode32(hw1, u16::from_le_bytes([bytes[off + 2], bytes[off + 3]])), 4)
            } else {
                (decode16(hw1), 2)
            };
            let symbol = self.image.as_ref().and_then(|i| i.symbols.iter().find(|s| s.is_func && s.addr == a).map(|s| s.name.clone()));
            lines.push(json!({ "addr": a, "len": len, "text": instr.disasm(a), "symbol": symbol, "branch": instr.is_branch() }));
            off += len;
        }
        json!({ "pc": pc, "lines": lines, "breakpoints": [] })
    }

    fn command(&mut self, cmd: &Command) -> CommandResult {
        let Some(c) = self.client.as_mut() else {
            return CommandResult::err(self.error.clone().unwrap_or_else(|| "no firmware loaded".into()));
        };
        let res = match cmd {
            Command::Run => {
                self.running = true;
                Ok("running".into())
            }
            Command::Pause => {
                self.running = false;
                Ok("paused".into())
            }
            Command::Step { count } => {
                self.running = false;
                (0..count.unwrap_or(1).min(10_000)).try_for_each(|_| c.step().map(|_| ())).map(|_| "stepped".to_string())
            }
            Command::Reset => c.monitor("system_reset").map(|_| "reset".to_string()),
            Command::SetBreakpoint { addr } => c.set_breakpoint(*addr, true).map(|_| "breakpoint set".to_string()),
            Command::ClearBreakpoint { addr } => c.set_breakpoint(*addr, false).map(|_| "breakpoint cleared".to_string()),
            Command::WriteMemory { addr, value, size } => {
                let b = value.to_le_bytes();
                c.write_memory(*addr, &b[..(*size as usize).clamp(1, 4)]).map(|_| "written".to_string())
            }
            Command::SetSpeed { .. } => Ok("QEMU runs at its own speed".into()),
            _ => {
                return CommandResult::err(
                    "not available with the QEMU backend (physics, stimuli and fault injection need the native twin)",
                );
            }
        };
        match res {
            Ok(m) => CommandResult::ok(m),
            Err(e) => CommandResult::err(e.to_string()),
        }
    }

    fn snapshot(&mut self) -> TwinSnapshot {
        self.refresh_regs();
        let pc = self.regs.get(15).copied().unwrap_or(0);
        let registers = self.peripheral_registers();
        let mut by_periph: BTreeMap<String, BTreeMap<String, u32>> = BTreeMap::new();
        for ((p, r, _), v) in twin_core::regmap::register_list().iter().zip(registers) {
            by_periph.entry(p.clone()).or_default().insert(r.clone(), v);
        }
        TwinSnapshot {
            schema: twin_engine::snapshot::SNAPSHOT_SCHEMA,
            board: "QEMU netduinoplus2 (STM32F405)".into(),
            firmware: self.fw_name.clone(),
            firmware_hash: None,
            sim_time_ms: self.started.elapsed().as_secs_f64() * 1000.0,
            cycles: 0,
            hclk_hz: 16_000_000,
            cpu: twin_engine::snapshot::CpuSnapshot {
                state: if self.running { "running".into() } else { "halted".into() },
                pc,
                pc_symbol: self.image.as_ref().and_then(|i| i.symbolize(pc).map(|(n, o)| format!("{n}+0x{o:x}"))),
                sp: self.regs.get(13).copied().unwrap_or(0),
                xpsr: self.regs.get(16).copied().unwrap_or(0),
                regs: self.regs.iter().take(16).copied().collect(),
                instructions: 0,
                lockup_reason: None,
            },
            flash_bytes: self.image.as_ref().map(|i| i.usage.flash).unwrap_or(0),
            ram_bytes: self.image.as_ref().map(|i| i.usage.ram).unwrap_or(0),
            power: twin_engine::snapshot::PowerSummary {
                avg_ma: 0.0,
                peak_ma: 0.0,
                energy_mj: 0.0,
                energy_by_domain_mj: BTreeMap::new(),
                battery_mah: 0.0,
                battery_hours: None,
                last_total_ma: 0.0,
                cpu_active_pct: 0.0,
            },
            junction_c: 25.0,
            board_c: 25.0,
            resets: vec![],
            exceptions: BTreeMap::new(),
            leds: BTreeMap::new(),
            registers: by_periph,
            diagnostics: vec![],
            faults: vec![],
            unmodeled: BTreeMap::new(),
            console_tail: self.qemu.as_ref().map(|q| q.output_text()).unwrap_or_default(),
        }
    }

    fn handle(&mut self, req: SimRequest) {
        match req {
            SimRequest::Command(cmd, reply) => {
                let r = self.command(&cmd);
                let _ = reply.send(r);
            }
            SimRequest::LoadFirmware { name, bytes, reply } => {
                let r = self.load(&name, &bytes);
                let _ = reply.send(r);
            }
            SimRequest::FirmwareInfo(reply) => {
                let _ = reply.send(self.info());
            }
            SimRequest::Snapshot(reply) => {
                let _ = reply.send(self.snapshot());
            }
            SimRequest::Report(_, reply) => {
                let _ = reply.send("reports need the native twin backend\n".into());
            }
            SimRequest::Disasm { addr, count, reply } => {
                let _ = reply.send(self.disasm(addr, count));
            }
            SimRequest::Memory { addr, len, reply } => {
                let _ = reply.send(self.client.as_mut().and_then(|c| c.read_memory(addr, len).ok()));
            }
            SimRequest::History(reply) => {
                let console = self.qemu.as_ref().map(|q| q.output_text()).unwrap_or_default();
                let _ = reply.send(json!({ "console": console, "edges": [], "bus": [], "power": [], "diagnostics": [], "faults": [], "active_faults": [] }));
            }
            SimRequest::Metrics(reply) => {
                let _ = reply.send(Metrics { running: self.running, subscribers: self.frames.receiver_count(), ..Default::default() });
            }
            SimRequest::Gdb(_, reply) => {
                let _ = reply.send(GdbReply::Done(false));
            }
        }
    }
}
