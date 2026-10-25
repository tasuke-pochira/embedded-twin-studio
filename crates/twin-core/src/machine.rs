//! The complete virtual board: CPU + SoC, with the run loop, breakpoints,
//! semihosting, reset handling and brown-out behaviour.

use crate::board::BoardConfig;
use crate::cpu::instr::{Instr, MemSize};
use crate::cpu::{Bus, Cpu, CpuState, Event};
use crate::elf::FirmwareImage;
use crate::periph::rcc::ResetCause;
use crate::soc::Soc;
use crate::trace::{BusEvent, Severity};
use serde::Serialize;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum StopReason {
    /// Ran for the requested time.
    Budget,
    /// Hit a debugger breakpoint at `pc`.
    Breakpoint {
        pc: u32,
    },
    /// Executed a BKPT instruction.
    Bkpt {
        pc: u32,
        imm: u8,
    },
    /// Single step completed.
    Step,
    Lockup,
    /// Semihosting SYS_EXIT with exit code.
    Exit {
        code: u32,
    },
}

#[derive(Clone, Debug, Serialize)]
pub struct ResetRecord {
    pub t_ps: u64,
    pub cause: ResetCause,
}

#[derive(Clone, Debug, Serialize)]
pub struct DisasmLine {
    pub addr: u32,
    pub len: u8,
    pub text: String,
    pub symbol: Option<String>,
    pub branch: bool,
}

pub struct Machine {
    pub cpu: Cpu,
    pub soc: Soc,
    pub image: Option<FirmwareImage>,
    pub breakpoints: BTreeSet<u32>,
    pub resets: Vec<ResetRecord>,
    /// Supply above the brown-out threshold.
    pub powered: bool,
    pub halt_on_lockup: bool,
    pub semihosting: bool,
    pub exit_code: Option<u32>,
    lockup_reported: bool,
    skip_bp_at: Option<u32>,
    skip_bkpt_at: Option<u32>,
    pub bor_threshold_v: f64,
}

const BOR_HYSTERESIS_V: f64 = 0.05;

impl Machine {
    pub fn new(board: &BoardConfig, seed: u64) -> Machine {
        let mut m = Machine {
            cpu: Cpu::new(),
            soc: Soc::new(board, seed),
            image: None,
            breakpoints: BTreeSet::new(),
            resets: Vec::new(),
            powered: true,
            halt_on_lockup: false,
            semihosting: true,
            exit_code: None,
            lockup_reported: false,
            skip_bp_at: None,
            skip_bkpt_at: None,
            bor_threshold_v: board.board.bor_threshold_v,
        };
        m.cpu.set_code_region(0x0800_0000, crate::periph::misc::FLASH_SIZE);
        m
    }

    pub fn load(&mut self, img: FirmwareImage) -> Result<(), String> {
        self.soc.flash.fill(0xFF);
        self.soc.load_image(&img)?;
        if !img.segments.iter().any(|s| s.addr == 0x0800_0000 || s.addr == 0) {
            self.soc.trace.diag(
                0,
                Severity::Warning,
                "loader",
                "image has no segment at 0x08000000: no vector table where the core boots from",
            );
        }
        self.image = Some(img);
        self.exit_code = None;
        self.reset(ResetCause::PowerOn);
        Ok(())
    }

    pub fn reset(&mut self, cause: ResetCause) {
        let t_ps = self.soc.now_ps();
        self.soc.reset(cause);
        // BOOT0=0: flash is aliased at 0x0000_0000.
        self.cpu.reset(&mut self.soc, 0);
        self.lockup_reported = false;
        self.skip_bp_at = None;
        self.skip_bkpt_at = None;
        self.resets.push(ResetRecord { t_ps, cause });
        self.soc.trace.bus(t_ps, BusEvent::Reset { cause: cause.name().into() });
        if cause != ResetCause::PowerOn {
            self.soc.trace.diag(t_ps, Severity::Info, "RCC", format!("{} reset", cause.name()));
        }
    }

    pub fn time_ps(&self) -> u64 {
        self.soc.now_ps()
    }

    pub fn cycles(&self) -> u64 {
        self.soc.now
    }

    /// Change the supply voltage; below the BOR threshold the MCU is held in reset.
    pub fn set_vdd(&mut self, v: f64) {
        self.soc.vdd = v;
        self.soc.apply_board_inputs();
        if self.powered && v < self.bor_threshold_v {
            self.powered = false;
            let t = self.time_ps();
            self.soc.trace.diag(
                t,
                Severity::Error,
                "PWR",
                format!("brown-out: VDD {v:.2} V below BOR {:.2} V, MCU held in reset", self.bor_threshold_v),
            );
        } else if !self.powered && v >= self.bor_threshold_v + BOR_HYSTERESIS_V {
            self.powered = true;
            self.reset(ResetCause::Brownout);
        }
    }

    /// Run for `ps` picoseconds of simulated time.
    pub fn run_for_ps(&mut self, ps: u64) -> StopReason {
        let target_ps = self.time_ps() + ps;
        loop {
            let now_ps = self.time_ps();
            if now_ps >= target_ps {
                return StopReason::Budget;
            }
            let cycles = self.soc.time.cycles_for_ps(target_ps - now_ps).max(1);
            let hclk = self.soc.time.hclk_hz;
            let r = self.run_until(self.soc.now + cycles);
            if r != StopReason::Budget {
                return r;
            }
            // A clock switch mid-slice changes the cycle↔time ratio; loop to settle.
            if self.soc.time.hclk_hz == hclk && self.time_ps() >= target_ps {
                return StopReason::Budget;
            }
        }
    }

    pub fn run_cycles(&mut self, n: u64) -> StopReason {
        self.run_until(self.soc.now + n)
    }

    fn handle_pending_reset(&mut self) -> bool {
        if let Some(cause) = self.soc.reset_request.take() {
            self.reset(cause);
            return true;
        }
        false
    }

    fn skip_resumed_bkpt(&mut self) {
        if let Some(pc) = self.skip_bkpt_at.take()
            && self.cpu.pc() == pc
            && matches!(Cpu::peek_instr(&mut self.soc, pc), Some((Instr::Bkpt(_), _)))
        {
            self.cpu.set_pc(pc + 2);
        }
    }

    /// Run until cycle `target` or a stop condition.
    pub fn run_until(&mut self, target: u64) -> StopReason {
        self.skip_resumed_bkpt();
        while self.soc.now < target {
            let now = self.soc.now;
            self.soc.advance_all(now);
            if self.handle_pending_reset() {
                continue;
            }
            if !self.powered {
                self.soc.now = target;
                return StopReason::Budget;
            }
            self.soc.update_irqs();
            match self.cpu.state {
                CpuState::Lockup => {
                    if !self.lockup_reported {
                        self.lockup_reported = true;
                        let t = self.time_ps();
                        let reason = self.cpu.lockup_reason.clone().unwrap_or_default();
                        self.soc.trace.diag(t, Severity::Error, "CPU", format!("core LOCKUP: {reason}"));
                        self.soc.trace.bus(t, BusEvent::Fault { message: format!("LOCKUP: {reason}") });
                        if self.halt_on_lockup {
                            return StopReason::Lockup;
                        }
                    }
                    // Peripherals (notably the watchdog) keep running.
                    let next = self.soc.next_event().min(target).max(now + 1);
                    self.soc.now = next;
                    continue;
                }
                CpuState::Sleeping { deep, .. } => {
                    if self.cpu.should_wake(&self.soc.scs) {
                        self.cpu.wake();
                    } else {
                        let next = self.soc.next_event().min(target).max(now + 1);
                        let dt = next - now;
                        self.soc.stats.sleep_cycles += dt;
                        if deep {
                            self.soc.stats.deep_sleep_cycles += dt;
                        }
                        self.soc.now = next;
                        continue;
                    }
                }
                CpuState::Running => {}
            }
            let budget = self.soc.next_event().min(target).max(now + 1);
            let check_bp = !self.breakpoints.is_empty();
            loop {
                if check_bp {
                    let pc = self.cpu.pc();
                    if self.skip_bp_at.take() != Some(pc)
                        && self.breakpoints.contains(&pc)
                        && self.cpu.deliverable_exception(&self.soc.scs).is_none()
                    {
                        self.skip_bp_at = Some(pc);
                        return StopReason::Breakpoint { pc };
                    }
                }
                let active_before = self.soc.scs.active;
                match self.cpu.step(&mut self.soc) {
                    Event::None => {}
                    Event::Sleep | Event::Lockup => break,
                    Event::Breakpoint(imm) => {
                        let pc = self.cpu.pc();
                        if imm == 0xAB && self.semihosting {
                            if let Some(code) = self.semihost() {
                                self.exit_code = Some(code);
                                return StopReason::Exit { code };
                            }
                            continue;
                        }
                        self.skip_bkpt_at = Some(pc);
                        return StopReason::Bkpt { pc, imm };
                    }
                }
                if self.soc.scs.active != active_before {
                    self.soc.irq_dirty = true;
                    if self.soc.trace.record_irqs && self.cpu.handler_mode {
                        let exc = self.cpu.ipsr as u16;
                        if self.soc.scs.active.count_ones() > active_before.count_ones() || self.soc.scs.active & !active_before != 0 {
                            let t = self.time_ps();
                            self.soc.trace.bus(t, BusEvent::Irq { exc });
                        }
                    }
                }
                self.soc.update_irqs();
                if self.soc.now >= budget
                    || self.soc.schedule_dirty()
                    || self.cpu.state != CpuState::Running
                    || self.soc.reset_request.is_some()
                {
                    break;
                }
            }
        }
        StopReason::Budget
    }

    /// Execute exactly one instruction (or take one exception).
    pub fn step(&mut self) -> StopReason {
        self.skip_resumed_bkpt();
        self.skip_bp_at = None;
        for _ in 0..1_000_000 {
            let now = self.soc.now;
            self.soc.advance_all(now);
            if self.handle_pending_reset() {
                return StopReason::Step;
            }
            self.soc.update_irqs();
            match self.cpu.state {
                CpuState::Lockup => return StopReason::Lockup,
                CpuState::Sleeping { .. } => {
                    if self.cpu.should_wake(&self.soc.scs) {
                        self.cpu.wake();
                    } else {
                        let next = self.soc.next_event().max(now + 1);
                        if next == u64::MAX {
                            return StopReason::Step;
                        }
                        self.soc.stats.sleep_cycles += next - now;
                        self.soc.now = next;
                        continue;
                    }
                }
                CpuState::Running => {}
            }
            return match self.cpu.step(&mut self.soc) {
                Event::Breakpoint(imm) => {
                    let pc = self.cpu.pc();
                    if imm == 0xAB && self.semihosting {
                        if let Some(code) = self.semihost() {
                            self.exit_code = Some(code);
                            return StopReason::Exit { code };
                        }
                        return StopReason::Step;
                    }
                    self.skip_bkpt_at = Some(pc);
                    StopReason::Bkpt { pc, imm }
                }
                Event::Lockup => StopReason::Lockup,
                _ => {
                    self.soc.irq_dirty = true;
                    self.soc.update_irqs();
                    StopReason::Step
                }
            };
        }
        StopReason::Step
    }

    // ------------------------------------------------------------ semihosting

    fn read_cstr(&mut self, mut addr: u32, max: usize) -> Vec<u8> {
        let mut out = Vec::new();
        while out.len() < max {
            match self.soc.read(addr, MemSize::Byte) {
                Ok(0) | Err(_) => break,
                Ok(b) => out.push(b as u8),
            }
            addr += 1;
        }
        out
    }

    fn arg(&mut self, base: u32, i: u32) -> u32 {
        self.soc.read(base + 4 * i, MemSize::Word).unwrap_or(0)
    }

    /// ARM semihosting (BKPT 0xAB). Returns an exit code for SYS_EXIT.
    fn semihost(&mut self) -> Option<u32> {
        let op = self.cpu.r[0];
        let arg = self.cpu.r[1];
        let mut ret: u32 = 0;
        match op {
            0x01 => ret = 1, // SYS_OPEN → handle 1 (console)
            0x02 => ret = 0, // SYS_CLOSE
            0x03 => {
                let c = self.soc.read(arg, MemSize::Byte).unwrap_or(0) as u8;
                self.soc.trace.semihost_out.push(c);
            }
            0x04 => {
                let s = self.read_cstr(arg, 4096);
                self.soc.trace.semihost_out.extend(s);
            }
            0x05 => {
                let buf = self.arg(arg, 1);
                let len = self.arg(arg, 2);
                for i in 0..len.min(65536) {
                    let b = self.soc.read(buf + i, MemSize::Byte).unwrap_or(0) as u8;
                    self.soc.trace.semihost_out.push(b);
                }
                ret = 0;
            }
            0x06 => ret = self.arg(arg, 2),                            // SYS_READ: nothing available (EOF)
            0x09 => ret = 1,                                           // SYS_ISTTY
            0x0C => ret = 0,                                           // SYS_FLEN
            0x10 => ret = (self.time_ps() / 10_000_000_000) as u32,    // SYS_CLOCK, centiseconds
            0x11 => ret = (self.time_ps() / 1_000_000_000_000) as u32, // SYS_TIME
            0x13 => ret = 0,                                           // SYS_ERRNO
            0x15 => ret = u32::MAX,                                    // SYS_GET_CMDLINE unsupported
            0x16 => {
                // SYS_HEAPINFO: heap = upper half of SRAM, stack top = end of SRAM.
                let block = self.arg(arg, 0);
                let vals = [0x2001_0000u32, 0x2001_8000, 0x2002_0000, 0x2001_8000];
                for (i, v) in vals.iter().enumerate() {
                    let _ = self.soc.write(block + 4 * i as u32, MemSize::Word, *v);
                }
            }
            0x18 => {
                // SYS_EXIT: arg is the reason code (or a pointer to {reason, code} on 64-bit).
                let code = if arg == 0x20026 { 0 } else { 1 };
                return Some(code);
            }
            0x20 => {
                let reason = self.arg(arg, 0);
                let code = self.arg(arg, 1);
                return Some(if reason == 0x20026 { code } else { code.max(1) });
            }
            _ => {
                let t = self.time_ps();
                self.soc.trace.diag(t, Severity::Warning, "semihosting", format!("unsupported semihosting operation 0x{op:02x}"));
                ret = u32::MAX;
            }
        }
        self.cpu.r[0] = ret;
        let pc = self.cpu.pc();
        self.cpu.set_pc(pc + 2);
        None
    }

    // ------------------------------------------------------------ inspection

    pub fn disassemble(&mut self, addr: u32, count: usize) -> Vec<DisasmLine> {
        let mut out = Vec::with_capacity(count);
        let mut a = addr & !1;
        for _ in 0..count {
            let Some((instr, len)) = Cpu::peek_instr(&mut self.soc, a) else { break };
            let symbol = self.image.as_ref().and_then(|img| img.symbols.iter().find(|s| s.is_func && s.addr == a).map(|s| s.name.clone()));
            out.push(DisasmLine { addr: a, len, text: instr.disasm(a), symbol, branch: instr.is_branch() });
            a += len as u32;
        }
        out
    }

    pub fn symbolize(&self, addr: u32) -> Option<String> {
        let img = self.image.as_ref()?;
        img.symbolize(addr).map(|(name, off)| if off == 0 { name.to_string() } else { format!("{name}+0x{off:x}") })
    }

    /// Flip one bit of memory or a peripheral register (fault injection).
    pub fn flip_bit(&mut self, addr: u32, bit: u8) -> Result<(u32, u32), String> {
        let word = addr & !3;
        let old = self.soc.peek(word, MemSize::Word).ok_or_else(|| format!("address 0x{word:08x} is not readable"))?;
        let new = old ^ (1 << (bit as u32 + 8 * (addr & 3)));
        if !self.soc.poke(word, MemSize::Word, new) {
            return Err(format!("address 0x{word:08x} is not writable"));
        }
        Ok((old, new))
    }
}
