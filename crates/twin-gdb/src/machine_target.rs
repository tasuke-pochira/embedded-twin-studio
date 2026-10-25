//! [`GdbTarget`] over a twin [`Machine`] owned by the caller's thread
//! (headless `twin-studio gdb` mode and tests).

use crate::server::{GdbTarget, NUM_REGS, REG_XPSR, StopEvent};
use twin_core::cpu::instr::MemSize;
use twin_core::periph::rcc::ResetCause;
use twin_core::{Machine, StopReason};

pub struct MachineTarget<'a> {
    pub machine: &'a mut Machine,
    running: bool,
    /// Cycles to execute per poll while running.
    pub slice_cycles: u64,
}

impl<'a> MachineTarget<'a> {
    pub fn new(machine: &'a mut Machine) -> Self {
        MachineTarget { machine, running: false, slice_cycles: 2_000_000 }
    }
}

pub fn stop_event(r: StopReason) -> StopEvent {
    match r {
        StopReason::Exit { code } => StopEvent::Exited(code as u8),
        StopReason::Lockup => StopEvent::Fault,
        _ => StopEvent::Trap,
    }
}

pub fn read_regs(m: &Machine) -> [u32; NUM_REGS] {
    let r = m.cpu.regs();
    let mut out = [0u32; NUM_REGS];
    out[..16].copy_from_slice(&r.r);
    out[REG_XPSR] = r.xpsr;
    out[17] = r.msp;
    out[18] = r.psp;
    out[19] = r.primask;
    out[20] = r.basepri;
    out[21] = r.faultmask;
    out[22] = r.control;
    out
}

pub fn write_reg(m: &mut Machine, n: usize, v: u32) {
    let cpu = &mut m.cpu;
    match n {
        0..=15 => cpu.set_reg(n, v),
        REG_XPSR => cpu.set_xpsr(v),
        17 => cpu.msp = v & !3,
        18 => cpu.psp = v & !3,
        19 => cpu.primask = v & 1 != 0,
        20 => cpu.basepri = v as u8 & 0xF0,
        21 => cpu.faultmask = v & 1 != 0,
        22 => cpu.control = v & 7,
        _ => {}
    }
}

pub fn read_mem(m: &mut Machine, addr: u32, len: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(len);
    for i in 0..len as u32 {
        out.push(m.soc.peek(addr.wrapping_add(i), MemSize::Byte)? as u8);
    }
    Some(out)
}

pub fn write_mem(m: &mut Machine, addr: u32, data: &[u8]) -> bool {
    data.iter().enumerate().all(|(i, b)| m.soc.poke(addr.wrapping_add(i as u32), MemSize::Byte, *b as u32))
}

pub fn monitor(m: &mut Machine, cmd: &str) -> String {
    match cmd {
        "reset" | "reset halt" | "reset init" => {
            m.reset(ResetCause::Pin);
            "target reset (NRST)\n".into()
        }
        "info" | "status" => format!(
            "pc=0x{:08x} ({}) t={:.3} ms cycles={} hclk={} Hz resets={}\n",
            m.cpu.pc(),
            m.symbolize(m.cpu.pc()).unwrap_or_else(|| "?".into()),
            m.time_ps() as f64 / 1e9,
            m.cycles(),
            m.soc.clocks.hclk,
            m.resets.len()
        ),
        _ => "commands: reset, info\n".into(),
    }
}

impl GdbTarget for MachineTarget<'_> {
    fn read_registers(&mut self) -> [u32; NUM_REGS] {
        read_regs(self.machine)
    }

    fn write_register(&mut self, n: usize, value: u32) {
        write_reg(self.machine, n, value);
    }

    fn read_memory(&mut self, addr: u32, len: usize) -> Option<Vec<u8>> {
        read_mem(self.machine, addr, len)
    }

    fn write_memory(&mut self, addr: u32, data: &[u8]) -> bool {
        write_mem(self.machine, addr, data)
    }

    fn step(&mut self) -> StopEvent {
        stop_event(self.machine.step())
    }

    fn resume(&mut self) {
        self.running = true;
    }

    fn poll_stop(&mut self) -> Option<StopEvent> {
        if !self.running {
            return None;
        }
        let r = self.machine.run_cycles(self.slice_cycles);
        if r == StopReason::Budget {
            return None;
        }
        self.running = false;
        Some(stop_event(r))
    }

    fn halt(&mut self) -> StopEvent {
        self.running = false;
        StopEvent::Interrupted
    }

    fn set_breakpoint(&mut self, addr: u32, set: bool) {
        if set {
            self.machine.breakpoints.insert(addr & !1);
        } else {
            self.machine.breakpoints.remove(&(addr & !1));
        }
    }

    fn monitor(&mut self, cmd: &str) -> String {
        monitor(self.machine, cmd)
    }
}
