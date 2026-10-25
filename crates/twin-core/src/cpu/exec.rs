//! Instruction execution.
//!
//! Cycle counts follow the Cortex-M4 TRM (DDI 0439) table 3-1 with the
//! pipeline-refill cost P fixed at 2 and zero flash wait states (ART hit).

use super::alu::*;
use super::decode::{decode16, decode32, is_32bit};
use super::instr::*;
use super::*;

/// How control continues after an executed instruction.
enum Flow {
    Next,
    Branched,
    Event(Event),
}

type ExecResult = Result<(u32, Flow), Fault>;

const P: u32 = 2;

impl Cpu {
    /// Execute one instruction (or take one pending exception).
    pub fn step<B: Bus>(&mut self, bus: &mut B) -> Event {
        match self.state {
            CpuState::Lockup => return Event::Lockup,
            CpuState::Sleeping { .. } => return Event::Sleep,
            CpuState::Running => {}
        }
        if let Some(exc) = self.deliverable_exception(bus.scs()) {
            let ret = self.r[15];
            bus.add_cycles(12);
            return self.exception_entry(bus, exc, ret);
        }
        self.execute_one(bus)
    }

    fn fetch_decode<B: Bus>(&mut self, bus: &mut B, pc: u32) -> Result<(Instr, u8), Fault> {
        let generation = bus.code_generation();
        if generation != self.cache.generation {
            self.cache.entries.iter_mut().for_each(|e| *e = None);
            self.cache.generation = generation;
        }
        if let Some(hit) = self.cache.get(pc) {
            return Ok(hit);
        }
        let hw1 = bus.fetch16(pc).map_err(|_| Fault::IBus(pc))?;
        let decoded = if is_32bit(hw1) {
            let hw2 = bus.fetch16(pc.wrapping_add(2)).map_err(|_| Fault::IBus(pc.wrapping_add(2)))?;
            (decode32(hw1, hw2), 4)
        } else {
            (decode16(hw1), 2)
        };
        self.cache.put(pc, decoded);
        Ok(decoded)
    }

    fn execute_one<B: Bus>(&mut self, bus: &mut B) -> Event {
        let pc = self.r[15];
        self.cur_pc = pc;
        if !self.t {
            return self.take_fault(bus, Fault::InvState, pc);
        }
        let (instr, len) = match self.fetch_decode(bus, pc) {
            Ok(d) => d,
            Err(f) => return self.take_fault(bus, f, pc),
        };
        let it_before = self.it;
        let in_it = self.in_it_block();
        let cond = match instr {
            Instr::B { cond, .. } => cond,
            _ if in_it => self.it >> 4,
            _ => 14,
        };
        if !matches!(instr, Instr::It { .. }) {
            self.it_advance();
        }
        self.instr_count += 1;
        let next_pc = pc.wrapping_add(len as u32);
        if !self.condition_passed(cond) {
            self.r[15] = next_pc;
            bus.add_cycles(1);
            return Event::None;
        }
        match self.exec(bus, instr, next_pc, in_it) {
            Ok((cycles, flow)) => {
                bus.add_cycles(cycles as u64);
                match flow {
                    Flow::Next => {
                        self.r[15] = next_pc;
                        Event::None
                    }
                    Flow::Branched => Event::None,
                    Flow::Event(Event::Breakpoint(n)) => {
                        // The BKPT is not considered executed: PC and ITSTATE stay put.
                        self.it = it_before;
                        self.r[15] = pc;
                        self.instr_count -= 1;
                        Event::Breakpoint(n)
                    }
                    Flow::Event(e) => {
                        if self.r[15] == pc {
                            self.r[15] = next_pc;
                        }
                        e
                    }
                }
            }
            Err(fault) => {
                self.it = it_before;
                self.r[15] = pc;
                bus.add_cycles(1);
                self.take_fault(bus, fault, pc)
            }
        }
    }

    pub(crate) fn it_advance(&mut self) {
        if self.it & 0x7 == 0 {
            self.it = 0;
        } else {
            self.it = (self.it & 0xE0) | ((self.it << 1) & 0x1F);
        }
    }

    pub fn condition_passed(&self, cond: u8) -> bool {
        let r = match cond >> 1 {
            0 => self.z,
            1 => self.c,
            2 => self.n,
            3 => self.v,
            4 => self.c && !self.z,
            5 => self.n == self.v,
            6 => self.n == self.v && !self.z,
            _ => true,
        };
        if cond & 1 != 0 && cond != 15 { !r } else { r }
    }

    /// Register read as an operand (PC reads as instruction address + 4).
    #[inline]
    fn op(&self, n: Reg) -> u32 {
        if n == 15 { self.cur_pc.wrapping_add(4) } else { self.reg(n as usize) }
    }

    #[inline]
    fn set_nz(&mut self, v: u32) {
        self.n = v >> 31 != 0;
        self.z = v == 0;
    }

    fn branch_to(&mut self, addr: u32) -> Flow {
        self.r[15] = addr & !1;
        Flow::Branched
    }

    /// `BXWritePC` / `LoadWritePC`: interworking branch, or exception return.
    fn bx_write_pc<B: Bus>(&mut self, bus: &mut B, addr: u32) -> Result<Flow, Fault> {
        if self.handler_mode && addr >> 28 == 0xF {
            self.exception_return(bus, addr)?;
            return Ok(match self.state {
                CpuState::Lockup => Flow::Event(Event::Lockup),
                CpuState::Sleeping { .. } => Flow::Event(Event::Sleep),
                CpuState::Running => Flow::Branched,
            });
        }
        self.t = addr & 1 != 0;
        self.r[15] = addr & !1;
        Ok(Flow::Branched)
    }

    fn mem_read<B: Bus>(&mut self, bus: &mut B, addr: u32, size: MemSize) -> Result<u32, Fault> {
        bus.read(addr, size).map_err(|e| Fault::Bus(e.addr))
    }

    fn mem_write<B: Bus>(&mut self, bus: &mut B, addr: u32, size: MemSize, v: u32) -> Result<(), Fault> {
        bus.write(addr, size, v).map_err(|e| Fault::Bus(e.addr))
    }

    fn check_unaligned_trap<B: Bus>(&self, bus: &mut B, addr: u32, size: MemSize) -> Result<(), Fault> {
        if size != MemSize::Byte && addr & (size.bytes() - 1) != 0 && bus.scs().ccr & 0x8 != 0 {
            return Err(Fault::Unaligned(addr));
        }
        Ok(())
    }

    fn exec<B: Bus>(&mut self, bus: &mut B, instr: Instr, next_pc: u32, in_it: bool) -> ExecResult {
        match instr {
            Instr::Dp { op, s, rd, rn, op2 } => {
                let setflags = match s {
                    SetFlags::No => false,
                    SetFlags::Yes => true,
                    SetFlags::OutsideIt => !in_it,
                };
                let (b, carry, cycles) = match op2 {
                    Operand2::Imm { value, carry } => (value, carry.unwrap_or(self.c), 1),
                    Operand2::Reg { rm, shift, amount } => {
                        let (v, c) = shift_c(self.op(rm), shift, amount as u32, self.c);
                        (v, c, 1)
                    }
                    Operand2::RegShifted { rm, shift, rs } => {
                        let (v, c) = shift_c(self.op(rm), shift, self.op(rs) & 0xFF, self.c);
                        (v, c, 1)
                    }
                };
                let a = if op.is_move() { 0 } else { self.op(rn) };
                let (result, c, v) = match op {
                    DpOp::And | DpOp::Tst => (a & b, carry, self.v),
                    DpOp::Eor | DpOp::Teq => (a ^ b, carry, self.v),
                    DpOp::Orr => (a | b, carry, self.v),
                    DpOp::Orn => (a | !b, carry, self.v),
                    DpOp::Bic => (a & !b, carry, self.v),
                    DpOp::Mov => (b, carry, self.v),
                    DpOp::Mvn => (!b, carry, self.v),
                    DpOp::Add | DpOp::Cmn => add_with_carry(a, b, false),
                    DpOp::Adc => add_with_carry(a, b, self.c),
                    DpOp::Sub | DpOp::Cmp => add_with_carry(a, !b, true),
                    DpOp::Sbc => add_with_carry(a, !b, self.c),
                    DpOp::Rsb => add_with_carry(!a, b, true),
                };
                if setflags {
                    self.set_nz(result);
                    self.c = c;
                    self.v = v;
                }
                if op.is_test() {
                    return Ok((cycles, Flow::Next));
                }
                if rd == 15 {
                    return Ok((cycles + P, self.branch_to(result)));
                }
                self.set_reg(rd as usize, result);
                Ok((cycles, Flow::Next))
            }
            Instr::Adr { rd, imm, add } => {
                let base = self.cur_pc.wrapping_add(4) & !3;
                let v = if add { base.wrapping_add(imm) } else { base.wrapping_sub(imm) };
                self.set_reg(rd as usize, v);
                Ok((1, Flow::Next))
            }
            Instr::MovW { rd, imm } => {
                self.set_reg(rd as usize, imm as u32);
                Ok((1, Flow::Next))
            }
            Instr::MovT { rd, imm } => {
                let v = (self.reg(rd as usize) & 0xFFFF) | ((imm as u32) << 16);
                self.set_reg(rd as usize, v);
                Ok((1, Flow::Next))
            }
            Instr::Mul { s, rd, rn, rm } => {
                let v = self.op(rn).wrapping_mul(self.op(rm));
                let setflags = match s {
                    SetFlags::No => false,
                    SetFlags::Yes => true,
                    SetFlags::OutsideIt => !in_it,
                };
                if setflags {
                    self.set_nz(v);
                }
                self.set_reg(rd as usize, v);
                Ok((1, Flow::Next))
            }
            Instr::Mla { rd, rn, rm, ra, sub } => {
                let p = self.op(rn).wrapping_mul(self.op(rm));
                let a = self.op(ra);
                self.set_reg(rd as usize, if sub { a.wrapping_sub(p) } else { a.wrapping_add(p) });
                Ok((2, Flow::Next))
            }
            Instr::LongMul { op, rdlo, rdhi, rn, rm } => {
                let (n, m) = (self.op(rn), self.op(rm));
                let acc = ((self.op(rdhi) as u64) << 32) | self.op(rdlo) as u64;
                let r: u64 = match op {
                    LongMulOp::Umull => n as u64 * m as u64,
                    LongMulOp::Smull => (n as i32 as i64 * m as i32 as i64) as u64,
                    LongMulOp::Umlal => (n as u64 * m as u64).wrapping_add(acc),
                    LongMulOp::Smlal => ((n as i32 as i64 * m as i32 as i64) as u64).wrapping_add(acc),
                    LongMulOp::Umaal => n as u64 * m as u64 + self.op(rdhi) as u64 + self.op(rdlo) as u64,
                };
                self.set_reg(rdlo as usize, r as u32);
                self.set_reg(rdhi as usize, (r >> 32) as u32);
                Ok((1, Flow::Next))
            }
            Instr::Div { signed, rd, rn, rm } => {
                let (n, m) = (self.op(rn), self.op(rm));
                if m == 0 {
                    if bus.scs().ccr & 0x10 != 0 {
                        return Err(Fault::DivByZero);
                    }
                    self.set_reg(rd as usize, 0);
                    return Ok((2, Flow::Next));
                }
                let q = if signed { (n as i32).wrapping_div(m as i32) as u32 } else { n / m };
                self.set_reg(rd as usize, q);
                // Early-terminating divider: roughly one cycle per 4 quotient bits.
                let cycles = 2 + (32 - q.leading_zeros()).div_ceil(4);
                Ok((cycles.min(12), Flow::Next))
            }
            Instr::SmulXy { rd, rn, rm, n_top, m_top, ra } => {
                let half = |v: u32, top: bool| if top { (v >> 16) as i16 as i32 } else { v as i16 as i32 };
                let p = half(self.op(rn), n_top) * half(self.op(rm), m_top);
                let v = match ra {
                    Some(ra) => {
                        let (r, ovf) = p.overflowing_add(self.op(ra) as i32);
                        if ovf {
                            self.q = true;
                        }
                        r
                    }
                    None => p,
                };
                self.set_reg(rd as usize, v as u32);
                Ok((1, Flow::Next))
            }
            Instr::SmulWy { rd, rn, rm, m_top, ra } => {
                let m = if m_top { (self.op(rm) >> 16) as i16 as i64 } else { self.op(rm) as i16 as i64 };
                let p = ((self.op(rn) as i32 as i64 * m) >> 16) as i32;
                let v = match ra {
                    Some(ra) => {
                        let (r, ovf) = p.overflowing_add(self.op(ra) as i32);
                        if ovf {
                            self.q = true;
                        }
                        r
                    }
                    None => p,
                };
                self.set_reg(rd as usize, v as u32);
                Ok((1, Flow::Next))
            }
            Instr::Smmul { rd, rn, rm, ra, sub, round } => {
                let p = self.op(rn) as i32 as i64 * self.op(rm) as i32 as i64;
                let mut v = match ra {
                    Some(ra) => {
                        let a = (self.op(ra) as i32 as i64) << 32;
                        if sub { a.wrapping_sub(p) } else { a.wrapping_add(p) }
                    }
                    None => p,
                };
                if round {
                    v = v.wrapping_add(0x8000_0000);
                }
                self.set_reg(rd as usize, (v >> 32) as u32);
                Ok((1, Flow::Next))
            }
            Instr::Clz { rd, rm } => self.unary(rd, self.op(rm).leading_zeros()),
            Instr::Rbit { rd, rm } => self.unary(rd, self.op(rm).reverse_bits()),
            Instr::Rev { rd, rm } => self.unary(rd, self.op(rm).swap_bytes()),
            Instr::Rev16 { rd, rm } => {
                let x = self.op(rm);
                self.unary(rd, ((x & 0xFF00_FF00) >> 8) | ((x & 0x00FF_00FF) << 8))
            }
            Instr::Revsh { rd, rm } => self.unary(rd, (self.op(rm) as u16).swap_bytes() as i16 as i32 as u32),
            Instr::Bfi { rd, rn, lsb, width } => {
                let mask = (((1u64 << width) - 1) << lsb) as u32;
                let v = (self.reg(rd as usize) & !mask) | ((self.op(rn) << lsb) & mask);
                self.unary(rd, v)
            }
            Instr::Bfc { rd, lsb, width } => {
                let mask = (((1u64 << width) - 1) << lsb) as u32;
                self.unary(rd, self.reg(rd as usize) & !mask)
            }
            Instr::Ubfx { rd, rn, lsb, width } => {
                let mask = ((1u64 << width) - 1) as u32;
                self.unary(rd, (self.op(rn) >> lsb) & mask)
            }
            Instr::Sbfx { rd, rn, lsb, width } => {
                let mask = ((1u64 << width) - 1) as u32;
                self.unary(rd, sign_extend((self.op(rn) >> lsb) & mask, width as u32))
            }
            Instr::Ssat { rd, sat, rn, shift, amount } => {
                let operand = shift_c(self.op(rn), shift, amount as u32, self.c).0 as i32 as i64;
                let (r, saturated) = signed_sat(operand, sat as u32);
                self.q |= saturated;
                self.unary(rd, r)
            }
            Instr::Usat { rd, sat, rn, shift, amount } => {
                let operand = shift_c(self.op(rn), shift, amount as u32, self.c).0 as i32 as i64;
                let (r, saturated) = unsigned_sat(operand, sat as u32);
                self.q |= saturated;
                self.unary(rd, r)
            }
            Instr::Extend { kind, rd, rn, rm, rot } => {
                let x = self.op(rm).rotate_right(rot as u32);
                let add = rn.map(|n| self.op(n)).unwrap_or(0);
                let v = match kind {
                    ExtendKind::Sxtb => sign_extend(x & 0xFF, 8).wrapping_add(add),
                    ExtendKind::Sxth => sign_extend(x & 0xFFFF, 16).wrapping_add(add),
                    ExtendKind::Uxtb => (x & 0xFF).wrapping_add(add),
                    ExtendKind::Uxth => (x & 0xFFFF).wrapping_add(add),
                    ExtendKind::Sxtb16 | ExtendKind::Uxtb16 => {
                        let ext = |b: u32| if kind == ExtendKind::Sxtb16 { sign_extend(b & 0xFF, 8) } else { b & 0xFF };
                        let lo = ext(x).wrapping_add(add) & 0xFFFF;
                        let hi = ext(x >> 16).wrapping_add(add >> 16) & 0xFFFF;
                        (hi << 16) | lo
                    }
                };
                self.unary(rd, v)
            }
            Instr::Pkh { rd, rn, rm, tb, amount } => {
                let n = self.op(rn);
                let v = if tb {
                    let op2 = shift_c(self.op(rm), Shift::Asr, amount as u32, self.c).0;
                    (n & 0xFFFF_0000) | (op2 & 0xFFFF)
                } else {
                    let op2 = self.op(rm) << amount;
                    (op2 & 0xFFFF_0000) | (n & 0xFFFF)
                };
                self.unary(rd, v)
            }
            Instr::Qadd { rd, rm, rn, sub, double } => {
                let m = self.op(rm) as i32 as i64;
                let mut n = self.op(rn) as i32 as i64;
                if double {
                    let (d, s) = signed_sat(2 * n, 32);
                    self.q |= s;
                    n = d as i32 as i64;
                }
                let (r, s) = signed_sat(if sub { m - n } else { m + n }, 32);
                self.q |= s;
                self.unary(rd, r)
            }
            Instr::Mem { load, size, signed, rt, rn, offset, add, index, wback } => {
                let off = match offset {
                    Offset::Imm(i) => i,
                    Offset::Reg { rm, shift } => self.op(rm) << shift,
                };
                let base = if rn == 15 { self.cur_pc.wrapping_add(4) & !3 } else { self.op(rn) };
                let offset_addr = if add { base.wrapping_add(off) } else { base.wrapping_sub(off) };
                let addr = if index { offset_addr } else { base };
                self.check_unaligned_trap(bus, addr, size)?;
                if load {
                    let raw = self.mem_read(bus, addr, size)?;
                    let data = match (size, signed) {
                        (MemSize::Byte, true) => sign_extend(raw, 8),
                        (MemSize::Half, true) => sign_extend(raw, 16),
                        _ => raw,
                    };
                    if wback {
                        self.set_reg(rn as usize, offset_addr);
                    }
                    if rt == 15 {
                        let flow = self.bx_write_pc(bus, data)?;
                        return Ok((2 + P, flow));
                    }
                    self.set_reg(rt as usize, data);
                    Ok((2, Flow::Next))
                } else {
                    let data = self.op(rt);
                    self.mem_write(bus, addr, size, data)?;
                    if wback {
                        self.set_reg(rn as usize, offset_addr);
                    }
                    Ok((1, Flow::Next))
                }
            }
            Instr::MemDual { load, rt, rt2, rn, imm, add, index, wback } => {
                let base = if rn == 15 { self.cur_pc.wrapping_add(4) & !3 } else { self.op(rn) };
                let offset_addr = if add { base.wrapping_add(imm) } else { base.wrapping_sub(imm) };
                let addr = if index { offset_addr } else { base };
                if addr & 3 != 0 {
                    return Err(Fault::Unaligned(addr));
                }
                if load {
                    let lo = self.mem_read(bus, addr, MemSize::Word)?;
                    let hi = self.mem_read(bus, addr.wrapping_add(4), MemSize::Word)?;
                    if wback {
                        self.set_reg(rn as usize, offset_addr);
                    }
                    self.set_reg(rt as usize, lo);
                    self.set_reg(rt2 as usize, hi);
                } else {
                    let (lo, hi) = (self.op(rt), self.op(rt2));
                    self.mem_write(bus, addr, MemSize::Word, lo)?;
                    self.mem_write(bus, addr.wrapping_add(4), MemSize::Word, hi)?;
                    if wback {
                        self.set_reg(rn as usize, offset_addr);
                    }
                }
                Ok((3, Flow::Next))
            }
            Instr::Multiple { load, rn, list, wback, db } => {
                let count = list.count_ones();
                if count == 0 {
                    return Ok((1, Flow::Next));
                }
                let base = self.op(rn);
                let start = if db { base.wrapping_sub(4 * count) } else { base };
                if start & 3 != 0 {
                    return Err(Fault::Unaligned(start));
                }
                let new_base = if db { base.wrapping_sub(4 * count) } else { base.wrapping_add(4 * count) };
                let mut addr = start;
                if load {
                    let mut values = [0u32; 16];
                    for (r, value) in values.iter_mut().enumerate() {
                        if list & (1 << r) != 0 {
                            *value = self.mem_read(bus, addr, MemSize::Word)?;
                            addr = addr.wrapping_add(4);
                        }
                    }
                    if wback && list & (1 << rn) == 0 {
                        self.set_reg(rn as usize, new_base);
                    }
                    for (r, &value) in values.iter().enumerate().take(15) {
                        if list & (1 << r) != 0 {
                            self.set_reg(r, value);
                        }
                    }
                    if list & 0x8000 != 0 {
                        let flow = self.bx_write_pc(bus, values[15])?;
                        return Ok((1 + count + P, flow));
                    }
                } else {
                    for r in 0..16u8 {
                        if list & (1 << r) != 0 {
                            let v = self.op(r);
                            self.mem_write(bus, addr, MemSize::Word, v)?;
                            addr = addr.wrapping_add(4);
                        }
                    }
                    if wback {
                        self.set_reg(rn as usize, new_base);
                    }
                }
                Ok((1 + count, Flow::Next))
            }
            Instr::Ldrex { size, rt, rn, imm } => {
                let addr = self.op(rn).wrapping_add(imm);
                if addr & (size.bytes() - 1) != 0 {
                    return Err(Fault::Unaligned(addr));
                }
                let v = self.mem_read(bus, addr, size)?;
                self.exclusive = Some(addr);
                self.set_reg(rt as usize, v);
                Ok((2, Flow::Next))
            }
            Instr::Strex { size, rd, rt, rn, imm } => {
                let addr = self.op(rn).wrapping_add(imm);
                if addr & (size.bytes() - 1) != 0 {
                    return Err(Fault::Unaligned(addr));
                }
                let status = if self.exclusive == Some(addr) {
                    let v = self.op(rt);
                    self.mem_write(bus, addr, size, v)?;
                    0
                } else {
                    1
                };
                self.exclusive = None;
                self.set_reg(rd as usize, status);
                Ok((2, Flow::Next))
            }
            Instr::Clrex => {
                self.exclusive = None;
                Ok((1, Flow::Next))
            }
            Instr::B { imm, .. } => Ok((1 + P, self.branch_to(self.cur_pc.wrapping_add(4).wrapping_add(imm as u32)))),
            Instr::Bl { imm } => {
                self.r[14] = next_pc | 1;
                Ok((1 + P, self.branch_to(self.cur_pc.wrapping_add(4).wrapping_add(imm as u32))))
            }
            Instr::Bx { rm } => {
                let target = self.op(rm);
                let flow = self.bx_write_pc(bus, target)?;
                Ok((1 + P, flow))
            }
            Instr::Blx { rm } => {
                let target = self.op(rm);
                self.r[14] = next_pc | 1;
                let flow = self.bx_write_pc(bus, target)?;
                Ok((1 + P, flow))
            }
            Instr::Cbz { nonzero, rn, imm } => {
                if (self.op(rn) != 0) == nonzero {
                    Ok((1 + P, self.branch_to(self.cur_pc.wrapping_add(4).wrapping_add(imm))))
                } else {
                    Ok((1, Flow::Next))
                }
            }
            Instr::Tb { half, rn, rm } => {
                let base = self.op(rn);
                let idx = self.op(rm);
                let off = if half {
                    self.mem_read(bus, base.wrapping_add(idx << 1), MemSize::Half)?
                } else {
                    self.mem_read(bus, base.wrapping_add(idx), MemSize::Byte)?
                };
                Ok((2 + P, self.branch_to(self.cur_pc.wrapping_add(4).wrapping_add(off << 1))))
            }
            Instr::It { firstcond, mask } => {
                self.it = (firstcond << 4) | mask;
                Ok((1, Flow::Next))
            }
            Instr::Mrs { rd, sysm } => {
                let v = match sysm {
                    0..=7 => {
                        let mut v = 0;
                        if sysm & 1 != 0 {
                            v |= self.ipsr & 0x1FF;
                        }
                        if sysm & 4 == 0 {
                            v |= self.apsr();
                        }
                        v
                    }
                    8 => self.msp,
                    9 => self.psp,
                    16 => self.primask as u32,
                    17 | 18 => self.basepri as u32,
                    19 => self.faultmask as u32,
                    20 => self.control,
                    _ => 0,
                };
                self.set_reg(rd as usize, v);
                Ok((1, Flow::Next))
            }
            Instr::Msr { rn, sysm, mask } => {
                let v = self.op(rn);
                let privileged = self.privileged();
                match sysm {
                    0..=3 => {
                        if mask & 2 != 0 {
                            self.set_apsr_nzcvq(v);
                        }
                        if mask & 1 != 0 {
                            self.ge = ((v >> 16) & 0xF) as u8;
                        }
                    }
                    8 if privileged => self.msp = v & !3,
                    9 if privileged => self.psp = v & !3,
                    16 if privileged => self.primask = v & 1 != 0,
                    17 if privileged => self.basepri = (v as u8) & 0xF0,
                    18 if privileged => {
                        let nv = (v as u8) & 0xF0;
                        if nv != 0 && (nv < self.basepri || self.basepri == 0) {
                            self.basepri = nv;
                        }
                    }
                    19 if privileged => {
                        if self.execution_priority(bus.scs()) > -1 || v & 1 == 0 {
                            self.faultmask = v & 1 != 0;
                        }
                    }
                    20 if privileged => {
                        let mut c = (self.control & !1) | (v & 1);
                        if !self.handler_mode {
                            c = (c & !2) | (v & 2);
                        }
                        self.control = (c & !4) | (v & 4);
                    }
                    _ => {}
                }
                Ok((1, Flow::Next))
            }
            Instr::Cps { disable, i, f } => {
                if self.privileged() {
                    if i {
                        self.primask = disable;
                    }
                    if f && (!disable || self.execution_priority(bus.scs()) > -1) {
                        self.faultmask = disable;
                    }
                }
                Ok((1, Flow::Next))
            }
            Instr::Hint(h) => match h {
                Hint::Wfi => {
                    let deep = bus.scs().scr & 4 != 0;
                    self.r[15] = next_pc;
                    self.state = CpuState::Sleeping { wfe: false, deep };
                    Ok((1, Flow::Event(Event::Sleep)))
                }
                Hint::Wfe => {
                    if self.event_register {
                        self.event_register = false;
                        Ok((1, Flow::Next))
                    } else {
                        let deep = bus.scs().scr & 4 != 0;
                        self.r[15] = next_pc;
                        self.state = CpuState::Sleeping { wfe: true, deep };
                        Ok((1, Flow::Event(Event::Sleep)))
                    }
                }
                Hint::Sev => {
                    self.event_register = true;
                    Ok((1, Flow::Next))
                }
                Hint::Nop | Hint::Yield => Ok((1, Flow::Next)),
            },
            Instr::Barrier(_) => Ok((1, Flow::Next)),
            Instr::Svc(_) => {
                self.r[15] = next_pc;
                let ev = self.take_svc(bus, next_pc);
                Ok((12, Flow::Event(ev)))
            }
            Instr::Bkpt(n) => {
                if n == 0xAB || self.bkpt_halts {
                    Ok((1, Flow::Event(Event::Breakpoint(n))))
                } else {
                    bus.scs().hfsr |= crate::scs::HFSR_DEBUGEVT;
                    self.r[15] = self.cur_pc;
                    let ev = self.escalate_to_hardfault(bus, self.cur_pc);
                    Ok((12, Flow::Event(ev)))
                }
            }
            Instr::Udf(_) | Instr::Undefined(_) => Err(Fault::Undefined),
            Instr::Coproc(_) => Err(Fault::NoCp),
        }
    }

    #[inline]
    fn unary(&mut self, rd: Reg, v: u32) -> ExecResult {
        self.set_reg(rd as usize, v);
        Ok((1, Flow::Next))
    }
}
