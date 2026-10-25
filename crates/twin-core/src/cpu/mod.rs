//! ARMv7-M (Cortex-M4, integer ISA) processor core.

pub mod alu;
pub mod decode;
mod exception;
mod exec;
pub mod instr;

use crate::scs::Scs;
use instr::{Instr, MemSize};
use serde::Serialize;

/// Error returned by the bus for an access that hits no device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BusError {
    pub addr: u32,
}

/// The memory system as seen by the core.
pub trait Bus {
    fn read(&mut self, addr: u32, size: MemSize) -> Result<u32, BusError>;
    fn write(&mut self, addr: u32, size: MemSize, value: u32) -> Result<(), BusError>;
    fn fetch16(&mut self, addr: u32) -> Result<u16, BusError>;
    fn scs(&mut self) -> &mut Scs;
    /// Monotonic counter bumped whenever executable memory is modified, used
    /// to invalidate the decoded-instruction cache.
    fn code_generation(&self) -> u64;
    /// Current core cycle count.
    fn now(&self) -> u64;
    fn add_cycles(&mut self, n: u64);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum CpuState {
    Running,
    /// WFI / WFE sleep. `deep` reflects SCR.SLEEPDEEP at entry.
    Sleeping {
        wfe: bool,
        deep: bool,
    },
    /// Unrecoverable fault escalation (fault inside HardFault/NMI).
    Lockup,
}

/// Synchronous fault raised while executing an instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Fault {
    Undefined,
    InvState,
    InvPc,
    NoCp,
    Unaligned(u32),
    DivByZero,
    /// Precise data bus error at the given address.
    Bus(u32),
    /// Instruction fetch bus error.
    IBus(u32),
}

/// Something the machine needs to handle after an instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    /// BKPT #imm executed (PC still points at the BKPT).
    Breakpoint(u8),
    /// Entered sleep via WFI/WFE.
    Sleep,
    /// Processor locked up.
    Lockup,
}

/// Snapshot of the architectural register file, for UI / GDB / snapshots.
#[derive(Clone, Debug, Serialize, Default, PartialEq)]
pub struct CoreRegs {
    pub r: [u32; 16],
    pub xpsr: u32,
    pub msp: u32,
    pub psp: u32,
    pub primask: u32,
    pub basepri: u32,
    pub faultmask: u32,
    pub control: u32,
}

#[derive(Clone, Debug)]
pub struct Cpu {
    /// r0..r12, r13 slot unused (see `msp`/`psp`), lr, pc.
    pub r: [u32; 16],
    pub msp: u32,
    pub psp: u32,
    pub n: bool,
    pub z: bool,
    pub c: bool,
    pub v: bool,
    pub q: bool,
    pub ge: u8,
    pub t: bool,
    pub it: u8,
    pub ipsr: u32,
    pub primask: bool,
    pub faultmask: bool,
    pub basepri: u8,
    pub control: u32,
    pub handler_mode: bool,
    pub state: CpuState,
    pub event_register: bool,
    exclusive: Option<u32>,
    pub instr_count: u64,
    /// Address of the instruction currently executing.
    cur_pc: u32,
    /// Halt on BKPT instead of escalating to HardFault (a debugger is attached).
    pub bkpt_halts: bool,
    pub lockup_reason: Option<String>,
    cache: DecodeCache,
}

#[derive(Clone, Debug, Default)]
struct DecodeCache {
    base: u32,
    generation: u64,
    entries: Vec<Option<(Instr, u8)>>,
}

impl DecodeCache {
    fn get(&self, pc: u32) -> Option<(Instr, u8)> {
        let idx = (pc.wrapping_sub(self.base) >> 1) as usize;
        self.entries.get(idx).copied().flatten()
    }

    fn put(&mut self, pc: u32, v: (Instr, u8)) {
        let idx = (pc.wrapping_sub(self.base) >> 1) as usize;
        if let Some(slot) = self.entries.get_mut(idx) {
            *slot = Some(v);
        }
    }
}

impl Default for Cpu {
    fn default() -> Self {
        Self::new()
    }
}

impl Cpu {
    pub fn new() -> Self {
        Cpu {
            r: [0; 16],
            msp: 0,
            psp: 0,
            n: false,
            z: false,
            c: false,
            v: false,
            q: false,
            ge: 0,
            t: true,
            it: 0,
            ipsr: 0,
            primask: false,
            faultmask: false,
            basepri: 0,
            control: 0,
            handler_mode: false,
            state: CpuState::Running,
            event_register: false,
            exclusive: None,
            instr_count: 0,
            cur_pc: 0,
            bkpt_halts: true,
            lockup_reason: None,
            cache: DecodeCache::default(),
        }
    }

    /// Configure the region covered by the decoded-instruction cache.
    pub fn set_code_region(&mut self, base: u32, len: u32) {
        self.cache = DecodeCache { base, generation: 0, entries: vec![None; (len as usize).div_ceil(2)] };
    }

    /// Architectural reset: load SP and PC from the vector table at `vtor`.
    pub fn reset<B: Bus>(&mut self, bus: &mut B, vtor: u32) {
        let cache = std::mem::take(&mut self.cache);
        let bkpt = self.bkpt_halts;
        let count = self.instr_count;
        *self = Cpu::new();
        self.cache = cache;
        self.bkpt_halts = bkpt;
        self.instr_count = count;
        bus.scs().reset();
        bus.scs().vtor = vtor;
        let sp = bus.read(vtor, MemSize::Word).unwrap_or(0);
        let pc = bus.read(vtor + 4, MemSize::Word).unwrap_or(0);
        self.msp = sp & !3;
        self.t = pc & 1 != 0;
        self.r[15] = pc & !1;
        self.r[14] = 0xFFFF_FFFF;
    }

    #[inline]
    pub fn pc(&self) -> u32 {
        self.r[15]
    }

    pub fn set_pc(&mut self, pc: u32) {
        self.r[15] = pc & !1;
    }

    /// Whether the active stack pointer is the process stack.
    #[inline]
    pub fn using_psp(&self) -> bool {
        !self.handler_mode && self.control & 2 != 0
    }

    #[inline]
    pub fn sp(&self) -> u32 {
        if self.using_psp() { self.psp } else { self.msp }
    }

    #[inline]
    pub fn set_sp(&mut self, v: u32) {
        if self.using_psp() {
            self.psp = v & !3;
        } else {
            self.msp = v & !3;
        }
    }

    /// Read a general-purpose register as seen by software (r13 = active SP).
    pub fn reg(&self, n: usize) -> u32 {
        match n {
            13 => self.sp(),
            _ => self.r[n],
        }
    }

    /// Write a general-purpose register (writes to r15 set the PC directly).
    pub fn set_reg(&mut self, n: usize, v: u32) {
        match n {
            13 => self.set_sp(v),
            15 => self.set_pc(v),
            _ => self.r[n] = v,
        }
    }

    pub fn privileged(&self) -> bool {
        self.handler_mode || self.control & 1 == 0
    }

    pub fn apsr(&self) -> u32 {
        ((self.n as u32) << 31)
            | ((self.z as u32) << 30)
            | ((self.c as u32) << 29)
            | ((self.v as u32) << 28)
            | ((self.q as u32) << 27)
            | ((self.ge as u32) << 16)
    }

    pub fn set_apsr_nzcvq(&mut self, v: u32) {
        self.n = v & (1 << 31) != 0;
        self.z = v & (1 << 30) != 0;
        self.c = v & (1 << 29) != 0;
        self.v = v & (1 << 28) != 0;
        self.q = v & (1 << 27) != 0;
    }

    /// Combined xPSR including the EPSR IT/T bits.
    pub fn xpsr(&self) -> u32 {
        let it = self.it as u32;
        self.apsr() | ((self.t as u32) << 24) | ((it & 0x3) << 25) | ((it >> 2) << 10) | (self.ipsr & 0x1FF)
    }

    pub fn set_xpsr(&mut self, v: u32) {
        self.set_apsr_nzcvq(v);
        self.ge = ((v >> 16) & 0xF) as u8;
        self.t = v & (1 << 24) != 0;
        self.it = (((v >> 25) & 3) | (((v >> 10) & 0x3F) << 2)) as u8;
        self.ipsr = v & 0x1FF;
    }

    pub fn in_it_block(&self) -> bool {
        self.it & 0xF != 0
    }

    pub fn regs(&self) -> CoreRegs {
        let mut r = self.r;
        r[13] = self.sp();
        CoreRegs {
            r,
            xpsr: self.xpsr(),
            msp: self.msp,
            psp: self.psp,
            primask: self.primask as u32,
            basepri: self.basepri as u32,
            faultmask: self.faultmask as u32,
            control: self.control,
        }
    }

    pub fn is_sleeping(&self) -> bool {
        matches!(self.state, CpuState::Sleeping { .. })
    }

    /// Decode the instruction at `addr` without side effects (for disassembly views).
    pub fn peek_instr<B: Bus>(bus: &mut B, addr: u32) -> Option<(Instr, u8)> {
        let hw1 = bus.fetch16(addr).ok()?;
        if decode::is_32bit(hw1) {
            let hw2 = bus.fetch16(addr.wrapping_add(2)).ok()?;
            Some((decode::decode32(hw1, hw2), 4))
        } else {
            Some((decode::decode16(hw1), 2))
        }
    }
}

#[cfg(test)]
pub(crate) mod testbus {
    use super::*;

    /// Flat little-endian memory: flash image at 0x0800_0000 (aliased at 0),
    /// SRAM at 0x2000_0000, plus the SCS.
    pub struct TestBus {
        pub flash: Vec<u8>,
        pub ram: Vec<u8>,
        pub scs: Scs,
        pub cycles: u64,
        pub generation: u64,
    }

    impl TestBus {
        pub fn new(code: &[u16]) -> Self {
            let mut flash = vec![0u8; 0x1000];
            // Vector table: SP=0x20001000, reset=0x08000101 (code at 0x100)
            flash[0..4].copy_from_slice(&0x2000_1000u32.to_le_bytes());
            flash[4..8].copy_from_slice(&0x0800_0101u32.to_le_bytes());
            for (i, hw) in code.iter().enumerate() {
                flash[0x100 + 2 * i..0x102 + 2 * i].copy_from_slice(&hw.to_le_bytes());
            }
            TestBus { flash, ram: vec![0; 0x1000], scs: Scs::new(), cycles: 0, generation: 0 }
        }

        fn slot(&mut self, addr: u32) -> Option<(&mut Vec<u8>, usize)> {
            match addr {
                0x0000_0000..=0x0000_0FFF => Some((&mut self.flash, addr as usize)),
                0x0800_0000..=0x0800_0FFF => Some((&mut self.flash, (addr - 0x0800_0000) as usize)),
                0x2000_0000..=0x2000_0FFF => Some((&mut self.ram, (addr - 0x2000_0000) as usize)),
                _ => None,
            }
        }
    }

    impl Bus for TestBus {
        fn read(&mut self, addr: u32, size: MemSize) -> Result<u32, BusError> {
            if addr >= 0xE000_0000 {
                let now = self.cycles;
                let w = self.scs.read(addr & !3, now, 0).ok_or(BusError { addr })?;
                return Ok((w >> (8 * (addr & 3))) & size_mask(size));
            }
            let n = size.bytes() as usize;
            let (mem, off) = self.slot(addr).ok_or(BusError { addr })?;
            if off + n > mem.len() {
                return Err(BusError { addr });
            }
            let mut v = 0u32;
            for i in 0..n {
                v |= (mem[off + i] as u32) << (8 * i);
            }
            Ok(v)
        }

        fn write(&mut self, addr: u32, size: MemSize, value: u32) -> Result<(), BusError> {
            if addr >= 0xE000_0000 {
                let now = self.cycles;
                return if self.scs.write(addr, value, size.bytes(), now) { Ok(()) } else { Err(BusError { addr }) };
            }
            let n = size.bytes() as usize;
            let (mem, off) = self.slot(addr).ok_or(BusError { addr })?;
            if off + n > mem.len() {
                return Err(BusError { addr });
            }
            for i in 0..n {
                mem[off + i] = (value >> (8 * i)) as u8;
            }
            Ok(())
        }

        fn fetch16(&mut self, addr: u32) -> Result<u16, BusError> {
            self.read(addr, MemSize::Half).map(|v| v as u16)
        }

        fn scs(&mut self) -> &mut Scs {
            &mut self.scs
        }

        fn code_generation(&self) -> u64 {
            self.generation
        }

        fn now(&self) -> u64 {
            self.cycles
        }

        fn add_cycles(&mut self, n: u64) {
            self.cycles += n;
        }
    }

    pub fn size_mask(size: MemSize) -> u32 {
        match size {
            MemSize::Byte => 0xFF,
            MemSize::Half => 0xFFFF,
            MemSize::Word => 0xFFFF_FFFF,
        }
    }

    /// Build a CPU+bus with the given Thumb code at 0x0800_0100 and reset it.
    pub fn setup(code: &[u16]) -> (Cpu, TestBus) {
        let mut bus = TestBus::new(code);
        let mut cpu = Cpu::new();
        cpu.reset(&mut bus, 0);
        (cpu, bus)
    }
}

#[cfg(test)]
mod tests;
