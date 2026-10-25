//! Decoded instruction representation and UAL disassembly.

use super::alu::Shift;
use std::fmt::Write;

pub type Reg = u8;

/// Whether an instruction updates the APSR flags. 16-bit Thumb data-processing
/// instructions set flags only outside an IT block, so the decoder records that
/// as `OutsideIt` and the executor resolves it against the live ITSTATE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetFlags {
    No,
    Yes,
    OutsideIt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operand2 {
    Imm { value: u32, carry: Option<bool> },
    Reg { rm: Reg, shift: Shift, amount: u8 },
    RegShifted { rm: Reg, shift: Shift, rs: Reg },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DpOp {
    And,
    Eor,
    Sub,
    Rsb,
    Add,
    Adc,
    Sbc,
    Tst,
    Teq,
    Cmp,
    Cmn,
    Orr,
    Mov,
    Bic,
    Mvn,
    Orn,
}

impl DpOp {
    pub fn mnemonic(self) -> &'static str {
        match self {
            DpOp::And => "and",
            DpOp::Eor => "eor",
            DpOp::Sub => "sub",
            DpOp::Rsb => "rsb",
            DpOp::Add => "add",
            DpOp::Adc => "adc",
            DpOp::Sbc => "sbc",
            DpOp::Tst => "tst",
            DpOp::Teq => "teq",
            DpOp::Cmp => "cmp",
            DpOp::Cmn => "cmn",
            DpOp::Orr => "orr",
            DpOp::Mov => "mov",
            DpOp::Bic => "bic",
            DpOp::Mvn => "mvn",
            DpOp::Orn => "orn",
        }
    }

    /// Compare/test operations write no destination register.
    pub fn is_test(self) -> bool {
        matches!(self, DpOp::Tst | DpOp::Teq | DpOp::Cmp | DpOp::Cmn)
    }

    /// Operations with a single source operand.
    pub fn is_move(self) -> bool {
        matches!(self, DpOp::Mov | DpOp::Mvn)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemSize {
    Byte,
    Half,
    Word,
}

impl MemSize {
    pub fn bytes(self) -> u32 {
        match self {
            MemSize::Byte => 1,
            MemSize::Half => 2,
            MemSize::Word => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offset {
    Imm(u32),
    /// Register offset, shifted left by `shift` (0..=3).
    Reg {
        rm: Reg,
        shift: u8,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtendKind {
    Sxtb,
    Sxth,
    Uxtb,
    Uxth,
    Sxtb16,
    Uxtb16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LongMulOp {
    Umull,
    Smull,
    Umlal,
    Smlal,
    Umaal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hint {
    Nop,
    Yield,
    Wfe,
    Wfi,
    Sev,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Barrier {
    Dsb,
    Dmb,
    Isb,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Instr {
    Dp {
        op: DpOp,
        s: SetFlags,
        rd: Reg,
        rn: Reg,
        op2: Operand2,
    },
    Adr {
        rd: Reg,
        imm: u32,
        add: bool,
    },
    MovW {
        rd: Reg,
        imm: u16,
    },
    MovT {
        rd: Reg,
        imm: u16,
    },
    Mul {
        s: SetFlags,
        rd: Reg,
        rn: Reg,
        rm: Reg,
    },
    Mla {
        rd: Reg,
        rn: Reg,
        rm: Reg,
        ra: Reg,
        sub: bool,
    },
    LongMul {
        op: LongMulOp,
        rdlo: Reg,
        rdhi: Reg,
        rn: Reg,
        rm: Reg,
    },
    Div {
        signed: bool,
        rd: Reg,
        rn: Reg,
        rm: Reg,
    },
    /// SMULxy / SMLAxy (16x16 halfword multiplies).
    SmulXy {
        rd: Reg,
        rn: Reg,
        rm: Reg,
        n_top: bool,
        m_top: bool,
        ra: Option<Reg>,
    },
    /// SMULWy / SMLAWy (32x16 multiplies).
    SmulWy {
        rd: Reg,
        rn: Reg,
        rm: Reg,
        m_top: bool,
        ra: Option<Reg>,
    },
    /// SMMUL / SMMLA / SMMLS (most-significant-word multiplies).
    Smmul {
        rd: Reg,
        rn: Reg,
        rm: Reg,
        ra: Option<Reg>,
        sub: bool,
        round: bool,
    },
    Clz {
        rd: Reg,
        rm: Reg,
    },
    Rbit {
        rd: Reg,
        rm: Reg,
    },
    Rev {
        rd: Reg,
        rm: Reg,
    },
    Rev16 {
        rd: Reg,
        rm: Reg,
    },
    Revsh {
        rd: Reg,
        rm: Reg,
    },
    Bfi {
        rd: Reg,
        rn: Reg,
        lsb: u8,
        width: u8,
    },
    Bfc {
        rd: Reg,
        lsb: u8,
        width: u8,
    },
    Ubfx {
        rd: Reg,
        rn: Reg,
        lsb: u8,
        width: u8,
    },
    Sbfx {
        rd: Reg,
        rn: Reg,
        lsb: u8,
        width: u8,
    },
    Ssat {
        rd: Reg,
        sat: u8,
        rn: Reg,
        shift: Shift,
        amount: u8,
    },
    Usat {
        rd: Reg,
        sat: u8,
        rn: Reg,
        shift: Shift,
        amount: u8,
    },
    Extend {
        kind: ExtendKind,
        rd: Reg,
        rn: Option<Reg>,
        rm: Reg,
        rot: u8,
    },
    Pkh {
        rd: Reg,
        rn: Reg,
        rm: Reg,
        tb: bool,
        amount: u8,
    },
    Qadd {
        rd: Reg,
        rm: Reg,
        rn: Reg,
        sub: bool,
        double: bool,
    },
    Mem {
        load: bool,
        size: MemSize,
        signed: bool,
        rt: Reg,
        rn: Reg,
        offset: Offset,
        add: bool,
        index: bool,
        wback: bool,
    },
    MemDual {
        load: bool,
        rt: Reg,
        rt2: Reg,
        rn: Reg,
        imm: u32,
        add: bool,
        index: bool,
        wback: bool,
    },
    /// LDM/STM/PUSH/POP. `db` selects decrement-before addressing (STMDB/LDMDB/PUSH).
    Multiple {
        load: bool,
        rn: Reg,
        list: u16,
        wback: bool,
        db: bool,
    },
    Ldrex {
        size: MemSize,
        rt: Reg,
        rn: Reg,
        imm: u32,
    },
    Strex {
        size: MemSize,
        rd: Reg,
        rt: Reg,
        rn: Reg,
        imm: u32,
    },
    Clrex,
    B {
        cond: u8,
        imm: i32,
    },
    Bl {
        imm: i32,
    },
    Bx {
        rm: Reg,
    },
    Blx {
        rm: Reg,
    },
    Cbz {
        nonzero: bool,
        rn: Reg,
        imm: u32,
    },
    Tb {
        half: bool,
        rn: Reg,
        rm: Reg,
    },
    It {
        firstcond: u8,
        mask: u8,
    },
    Mrs {
        rd: Reg,
        sysm: u8,
    },
    Msr {
        rn: Reg,
        sysm: u8,
        mask: u8,
    },
    Cps {
        disable: bool,
        i: bool,
        f: bool,
    },
    Hint(Hint),
    Barrier(Barrier),
    Svc(u8),
    Bkpt(u8),
    Udf(u32),
    /// Coprocessor / FPU encodings. Not emulated: they raise a NOCP UsageFault,
    /// which is what silicon does while CPACR leaves the FPU disabled.
    Coproc(u32),
    Undefined(u32),
}

pub const COND_NAMES: [&str; 16] = ["eq", "ne", "cs", "cc", "mi", "pl", "vs", "vc", "hi", "ls", "ge", "lt", "gt", "le", "", ""];

pub fn reg_name(r: Reg) -> &'static str {
    const NAMES: [&str; 16] = ["r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12", "sp", "lr", "pc"];
    NAMES[(r & 15) as usize]
}

fn reglist(list: u16) -> String {
    let mut s = String::from("{");
    let mut first = true;
    for r in 0..16 {
        if list & (1 << r) != 0 {
            if !first {
                s.push_str(", ");
            }
            s.push_str(reg_name(r as u8));
            first = false;
        }
    }
    s.push('}');
    s
}

fn sysm_name(sysm: u8) -> String {
    match sysm {
        0 => "apsr".into(),
        1 => "iapsr".into(),
        2 => "eapsr".into(),
        3 => "xpsr".into(),
        5 => "ipsr".into(),
        6 => "epsr".into(),
        7 => "iepsr".into(),
        8 => "msp".into(),
        9 => "psp".into(),
        16 => "primask".into(),
        17 => "basepri".into(),
        18 => "basepri_max".into(),
        19 => "faultmask".into(),
        20 => "control".into(),
        n => format!("sysm{n}"),
    }
}

fn fmt_op2(op2: &Operand2) -> String {
    match *op2 {
        Operand2::Imm { value, .. } => format!("#{}", imm_str(value)),
        Operand2::Reg { rm, shift, amount } => {
            if amount == 0 && shift == Shift::Lsl {
                reg_name(rm).to_string()
            } else if shift == Shift::Rrx {
                format!("{}, rrx", reg_name(rm))
            } else {
                format!("{}, {} #{}", reg_name(rm), shift.mnemonic(), amount)
            }
        }
        Operand2::RegShifted { rm, shift, rs } => {
            format!("{}, {} {}", reg_name(rm), shift.mnemonic(), reg_name(rs))
        }
    }
}

fn imm_str(v: u32) -> String {
    if v < 10 { format!("{v}") } else { format!("{v}\t; 0x{v:x}") }
}

fn sflag(s: SetFlags) -> &'static str {
    if s == SetFlags::No { "" } else { "s" }
}

impl Instr {
    /// Render the instruction in (approximately) GNU UAL syntax. `addr` is the
    /// instruction address, used to resolve PC-relative targets.
    pub fn disasm(&self, addr: u32) -> String {
        let pc = addr.wrapping_add(4);
        let r = reg_name;
        match *self {
            Instr::Dp { op, s, rd, rn, op2 } => {
                if op.is_test() {
                    format!("{} {}, {}", op.mnemonic(), r(rn), fmt_op2(&op2))
                } else if op.is_move() {
                    // Shifts by immediate/register are canonically shown as lsl/lsr/...
                    match op2 {
                        Operand2::Reg { rm, shift, amount } if op == DpOp::Mov && (amount != 0 || shift == Shift::Rrx) => {
                            if shift == Shift::Rrx {
                                format!("rrx{} {}, {}", sflag(s), r(rd), r(rm))
                            } else {
                                format!("{}{} {}, {}, #{}", shift.mnemonic(), sflag(s), r(rd), r(rm), amount)
                            }
                        }
                        Operand2::RegShifted { rm, shift, rs } if op == DpOp::Mov => {
                            format!("{}{} {}, {}, {}", shift.mnemonic(), sflag(s), r(rd), r(rm), r(rs))
                        }
                        _ => format!("{}{} {}, {}", op.mnemonic(), sflag(s), r(rd), fmt_op2(&op2)),
                    }
                } else {
                    format!("{}{} {}, {}, {}", op.mnemonic(), sflag(s), r(rd), r(rn), fmt_op2(&op2))
                }
            }
            Instr::Adr { rd, imm, add } => {
                let target = if add { (pc & !3).wrapping_add(imm) } else { (pc & !3).wrapping_sub(imm) };
                format!("adr {}, 0x{:08x}", r(rd), target)
            }
            Instr::MovW { rd, imm } => format!("movw {}, #{}", r(rd), imm_str(imm as u32)),
            Instr::MovT { rd, imm } => format!("movt {}, #{}", r(rd), imm_str(imm as u32)),
            Instr::Mul { s, rd, rn, rm } => format!("mul{} {}, {}, {}", sflag(s), r(rd), r(rn), r(rm)),
            Instr::Mla { rd, rn, rm, ra, sub } => {
                format!("{} {}, {}, {}, {}", if sub { "mls" } else { "mla" }, r(rd), r(rn), r(rm), r(ra))
            }
            Instr::LongMul { op, rdlo, rdhi, rn, rm } => {
                let m = match op {
                    LongMulOp::Umull => "umull",
                    LongMulOp::Smull => "smull",
                    LongMulOp::Umlal => "umlal",
                    LongMulOp::Smlal => "smlal",
                    LongMulOp::Umaal => "umaal",
                };
                format!("{m} {}, {}, {}, {}", r(rdlo), r(rdhi), r(rn), r(rm))
            }
            Instr::Div { signed, rd, rn, rm } => {
                format!("{} {}, {}, {}", if signed { "sdiv" } else { "udiv" }, r(rd), r(rn), r(rm))
            }
            Instr::SmulXy { rd, rn, rm, n_top, m_top, ra } => {
                let x = if n_top { 't' } else { 'b' };
                let y = if m_top { 't' } else { 'b' };
                match ra {
                    Some(ra) => format!("smla{x}{y} {}, {}, {}, {}", r(rd), r(rn), r(rm), r(ra)),
                    None => format!("smul{x}{y} {}, {}, {}", r(rd), r(rn), r(rm)),
                }
            }
            Instr::SmulWy { rd, rn, rm, m_top, ra } => {
                let y = if m_top { 't' } else { 'b' };
                match ra {
                    Some(ra) => format!("smlaw{y} {}, {}, {}, {}", r(rd), r(rn), r(rm), r(ra)),
                    None => format!("smulw{y} {}, {}, {}", r(rd), r(rn), r(rm)),
                }
            }
            Instr::Smmul { rd, rn, rm, ra, sub, round } => {
                let rr = if round { "r" } else { "" };
                match ra {
                    Some(ra) => format!("smml{}{rr} {}, {}, {}, {}", if sub { "s" } else { "a" }, r(rd), r(rn), r(rm), r(ra)),
                    None => format!("smmul{rr} {}, {}, {}", r(rd), r(rn), r(rm)),
                }
            }
            Instr::Clz { rd, rm } => format!("clz {}, {}", r(rd), r(rm)),
            Instr::Rbit { rd, rm } => format!("rbit {}, {}", r(rd), r(rm)),
            Instr::Rev { rd, rm } => format!("rev {}, {}", r(rd), r(rm)),
            Instr::Rev16 { rd, rm } => format!("rev16 {}, {}", r(rd), r(rm)),
            Instr::Revsh { rd, rm } => format!("revsh {}, {}", r(rd), r(rm)),
            Instr::Bfi { rd, rn, lsb, width } => format!("bfi {}, {}, #{lsb}, #{width}", r(rd), r(rn)),
            Instr::Bfc { rd, lsb, width } => format!("bfc {}, #{lsb}, #{width}", r(rd)),
            Instr::Ubfx { rd, rn, lsb, width } => format!("ubfx {}, {}, #{lsb}, #{width}", r(rd), r(rn)),
            Instr::Sbfx { rd, rn, lsb, width } => format!("sbfx {}, {}, #{lsb}, #{width}", r(rd), r(rn)),
            Instr::Ssat { rd, sat, rn, shift, amount } | Instr::Usat { rd, sat, rn, shift, amount } => {
                let m = if matches!(self, Instr::Ssat { .. }) { "ssat" } else { "usat" };
                let mut s = format!("{m} {}, #{sat}, {}", r(rd), r(rn));
                if amount != 0 {
                    let _ = write!(s, ", {} #{amount}", shift.mnemonic());
                }
                s
            }
            Instr::Extend { kind, rd, rn, rm, rot } => {
                let base = match kind {
                    ExtendKind::Sxtb => "sxt?b",
                    ExtendKind::Sxth => "sxt?h",
                    ExtendKind::Uxtb => "uxt?b",
                    ExtendKind::Uxth => "uxt?h",
                    ExtendKind::Sxtb16 => "sxt?b16",
                    ExtendKind::Uxtb16 => "uxt?b16",
                };
                let mut s = match rn {
                    Some(rn) => format!("{} {}, {}, {}", base.replace('?', "a"), r(rd), r(rn), r(rm)),
                    None => format!("{} {}, {}", base.replace('?', ""), r(rd), r(rm)),
                };
                if rot != 0 {
                    let _ = write!(s, ", ror #{rot}");
                }
                s
            }
            Instr::Pkh { rd, rn, rm, tb, amount } => {
                if tb {
                    format!("pkhtb {}, {}, {}, asr #{amount}", r(rd), r(rn), r(rm))
                } else {
                    format!("pkhbt {}, {}, {}, lsl #{amount}", r(rd), r(rn), r(rm))
                }
            }
            Instr::Qadd { rd, rm, rn, sub, double } => {
                let m = match (double, sub) {
                    (false, false) => "qadd",
                    (true, false) => "qdadd",
                    (false, true) => "qsub",
                    (true, true) => "qdsub",
                };
                format!("{m} {}, {}, {}", r(rd), r(rm), r(rn))
            }
            Instr::Mem { load, size, signed, rt, rn, offset, add, index, wback } => {
                let base = if load { "ldr" } else { "str" };
                let sfx = match (size, signed) {
                    (MemSize::Word, _) => "",
                    (MemSize::Byte, false) => "b",
                    (MemSize::Half, false) => "h",
                    (MemSize::Byte, true) => "sb",
                    (MemSize::Half, true) => "sh",
                };
                let sign = if add { "" } else { "-" };
                let addr_s = match offset {
                    Offset::Imm(imm) => {
                        if rn == 15 {
                            let t = if add { (pc & !3).wrapping_add(imm) } else { (pc & !3).wrapping_sub(imm) };
                            return format!("{base}{sfx} {}, [pc, #{sign}{imm}]\t; 0x{t:08x}", r(rt));
                        }
                        if !index {
                            format!("[{}], #{sign}{imm}", r(rn))
                        } else if imm == 0 && add {
                            format!("[{}]{}", r(rn), if wback { "!" } else { "" })
                        } else {
                            format!("[{}, #{sign}{imm}]{}", r(rn), if wback { "!" } else { "" })
                        }
                    }
                    Offset::Reg { rm, shift } => {
                        if shift == 0 {
                            format!("[{}, {}]", r(rn), r(rm))
                        } else {
                            format!("[{}, {}, lsl #{shift}]", r(rn), r(rm))
                        }
                    }
                };
                format!("{base}{sfx} {}, {addr_s}", r(rt))
            }
            Instr::MemDual { load, rt, rt2, rn, imm, add, index, wback } => {
                let base = if load { "ldrd" } else { "strd" };
                let sign = if add { "" } else { "-" };
                if !index {
                    format!("{base} {}, {}, [{}], #{sign}{imm}", r(rt), r(rt2), r(rn))
                } else {
                    format!("{base} {}, {}, [{}, #{sign}{imm}]{}", r(rt), r(rt2), r(rn), if wback { "!" } else { "" })
                }
            }
            Instr::Multiple { load, rn, list, wback, db } => {
                if rn == 13 && wback && load && !db {
                    format!("pop {}", reglist(list))
                } else if rn == 13 && wback && !load && db {
                    format!("push {}", reglist(list))
                } else {
                    let m = match (load, db) {
                        (true, false) => "ldmia",
                        (true, true) => "ldmdb",
                        (false, false) => "stmia",
                        (false, true) => "stmdb",
                    };
                    format!("{m} {}{}, {}", r(rn), if wback { "!" } else { "" }, reglist(list))
                }
            }
            Instr::Ldrex { size, rt, rn, imm } => {
                let sfx = match size {
                    MemSize::Byte => "b",
                    MemSize::Half => "h",
                    MemSize::Word => "",
                };
                format!("ldrex{sfx} {}, [{}, #{imm}]", r(rt), r(rn))
            }
            Instr::Strex { size, rd, rt, rn, imm } => {
                let sfx = match size {
                    MemSize::Byte => "b",
                    MemSize::Half => "h",
                    MemSize::Word => "",
                };
                format!("strex{sfx} {}, {}, [{}, #{imm}]", r(rd), r(rt), r(rn))
            }
            Instr::Clrex => "clrex".into(),
            Instr::B { cond, imm } => {
                format!("b{} 0x{:08x}", COND_NAMES[cond as usize], pc.wrapping_add(imm as u32))
            }
            Instr::Bl { imm } => format!("bl 0x{:08x}", pc.wrapping_add(imm as u32)),
            Instr::Bx { rm } => format!("bx {}", r(rm)),
            Instr::Blx { rm } => format!("blx {}", r(rm)),
            Instr::Cbz { nonzero, rn, imm } => {
                format!("cb{}z {}, 0x{:08x}", if nonzero { "n" } else { "" }, r(rn), pc.wrapping_add(imm))
            }
            Instr::Tb { half, rn, rm } => {
                if half {
                    format!("tbh [{}, {}, lsl #1]", r(rn), r(rm))
                } else {
                    format!("tbb [{}, {}]", r(rn), r(rm))
                }
            }
            Instr::It { firstcond, mask } => {
                let mut s = String::from("i");
                let fc0 = firstcond & 1;
                let tz = mask.trailing_zeros();
                s.push('t');
                for bit in (tz + 1..4).rev() {
                    s.push(if (mask >> bit) & 1 == fc0 { 't' } else { 'e' });
                }
                format!("{s} {}", COND_NAMES[firstcond as usize])
            }
            Instr::Mrs { rd, sysm } => format!("mrs {}, {}", r(rd), sysm_name(sysm)),
            Instr::Msr { rn, sysm, .. } => format!("msr {}, {}", sysm_name(sysm), r(rn)),
            Instr::Cps { disable, i, f } => {
                format!("cps{} {}{}", if disable { "id" } else { "ie" }, if i { "i" } else { "" }, if f { "f" } else { "" })
            }
            Instr::Hint(h) => match h {
                Hint::Nop => "nop",
                Hint::Yield => "yield",
                Hint::Wfe => "wfe",
                Hint::Wfi => "wfi",
                Hint::Sev => "sev",
            }
            .into(),
            Instr::Barrier(b) => match b {
                Barrier::Dsb => "dsb sy",
                Barrier::Dmb => "dmb sy",
                Barrier::Isb => "isb sy",
            }
            .into(),
            Instr::Svc(n) => format!("svc {n}"),
            Instr::Bkpt(n) => format!("bkpt 0x{n:02x}"),
            Instr::Udf(n) => format!("udf #{n}"),
            Instr::Coproc(w) => format!("<coproc 0x{w:08x}>"),
            Instr::Undefined(w) => format!("<undefined 0x{w:08x}>"),
        }
    }

    /// True for instructions that may change the program counter.
    pub fn is_branch(&self) -> bool {
        match *self {
            Instr::B { .. } | Instr::Bl { .. } | Instr::Bx { .. } | Instr::Blx { .. } | Instr::Cbz { .. } | Instr::Tb { .. } => true,
            Instr::Dp { rd, op, .. } => rd == 15 && !op.is_test(),
            Instr::Mem { load: true, rt: 15, .. } => true,
            Instr::Multiple { load: true, list, .. } => list & 0x8000 != 0,
            _ => false,
        }
    }
}
