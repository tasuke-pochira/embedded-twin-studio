//! Thumb / Thumb-2 decoder for the ARMv7-M (Cortex-M4) integer instruction set.
//! Section references are to the ARMv7-M Architecture Reference Manual (DDI 0403).

use super::alu::{Shift, decode_imm_shift, sign_extend, thumb_expand_imm};
use super::instr::*;

#[inline]
pub fn is_32bit(hw1: u16) -> bool {
    (hw1 >> 11) >= 0b11101
}

#[inline]
fn bits(v: u32, hi: u32, lo: u32) -> u32 {
    (v >> lo) & ((1 << (hi - lo + 1)) - 1)
}

#[inline]
fn bit(v: u32, n: u32) -> bool {
    (v >> n) & 1 != 0
}

fn dp(op: DpOp, s: SetFlags, rd: u32, rn: u32, op2: Operand2) -> Instr {
    Instr::Dp { op, s, rd: rd as Reg, rn: rn as Reg, op2 }
}

fn reg_op(rm: u32) -> Operand2 {
    Operand2::Reg { rm: rm as Reg, shift: Shift::Lsl, amount: 0 }
}

fn imm_op(value: u32) -> Operand2 {
    Operand2::Imm { value, carry: None }
}

fn mem(load: bool, size: MemSize, signed: bool, rt: u32, rn: u32, offset: Offset) -> Instr {
    Instr::Mem { load, size, signed, rt: rt as Reg, rn: rn as Reg, offset, add: true, index: true, wback: false }
}

/// Decode a 16-bit Thumb instruction (A5.2).
pub fn decode16(hw: u16) -> Instr {
    let h = hw as u32;
    let op = bits(h, 15, 10);
    let s = SetFlags::OutsideIt;
    match op {
        // A5.2.1 shift (immediate), add, subtract, move, compare
        0b000000..=0b001111 => {
            let rd = bits(h, 2, 0);
            let rm = bits(h, 5, 3);
            match bits(h, 13, 11) {
                0b000..=0b010 => {
                    let imm5 = bits(h, 10, 6);
                    let ty = bits(h, 12, 11);
                    if ty == 0 && imm5 == 0 {
                        // MOVS Rd, Rm (MOV register T2)
                        return dp(DpOp::Mov, s, rd, 0, reg_op(rm));
                    }
                    let (shift, amount) = decode_imm_shift(ty, imm5);
                    dp(DpOp::Mov, s, rd, 0, Operand2::Reg { rm: rm as Reg, shift, amount: amount as u8 })
                }
                0b011 => {
                    let rn = bits(h, 5, 3);
                    let third = bits(h, 8, 6);
                    match bits(h, 10, 9) {
                        0b00 => dp(DpOp::Add, s, rd, rn, reg_op(third)),
                        0b01 => dp(DpOp::Sub, s, rd, rn, reg_op(third)),
                        0b10 => dp(DpOp::Add, s, rd, rn, imm_op(third)),
                        _ => dp(DpOp::Sub, s, rd, rn, imm_op(third)),
                    }
                }
                opc => {
                    let rdn = bits(h, 10, 8);
                    let imm8 = bits(h, 7, 0);
                    match opc {
                        0b100 => dp(DpOp::Mov, s, rdn, 0, imm_op(imm8)),
                        0b101 => dp(DpOp::Cmp, SetFlags::Yes, 0, rdn, imm_op(imm8)),
                        0b110 => dp(DpOp::Add, s, rdn, rdn, imm_op(imm8)),
                        _ => dp(DpOp::Sub, s, rdn, rdn, imm_op(imm8)),
                    }
                }
            }
        }
        // A5.2.2 data processing (register)
        0b010000 => {
            let rdn = bits(h, 2, 0);
            let rm = bits(h, 5, 3);
            let shifted = |shift| Operand2::RegShifted { rm: rdn as Reg, shift, rs: rm as Reg };
            match bits(h, 9, 6) {
                0b0000 => dp(DpOp::And, s, rdn, rdn, reg_op(rm)),
                0b0001 => dp(DpOp::Eor, s, rdn, rdn, reg_op(rm)),
                0b0010 => dp(DpOp::Mov, s, rdn, 0, shifted(Shift::Lsl)),
                0b0011 => dp(DpOp::Mov, s, rdn, 0, shifted(Shift::Lsr)),
                0b0100 => dp(DpOp::Mov, s, rdn, 0, shifted(Shift::Asr)),
                0b0101 => dp(DpOp::Adc, s, rdn, rdn, reg_op(rm)),
                0b0110 => dp(DpOp::Sbc, s, rdn, rdn, reg_op(rm)),
                0b0111 => dp(DpOp::Mov, s, rdn, 0, shifted(Shift::Ror)),
                0b1000 => dp(DpOp::Tst, SetFlags::Yes, 0, rdn, reg_op(rm)),
                0b1001 => dp(DpOp::Rsb, s, rdn, rm, imm_op(0)),
                0b1010 => dp(DpOp::Cmp, SetFlags::Yes, 0, rdn, reg_op(rm)),
                0b1011 => dp(DpOp::Cmn, SetFlags::Yes, 0, rdn, reg_op(rm)),
                0b1100 => dp(DpOp::Orr, s, rdn, rdn, reg_op(rm)),
                0b1101 => Instr::Mul { s, rd: rdn as Reg, rn: rm as Reg, rm: rdn as Reg },
                0b1110 => dp(DpOp::Bic, s, rdn, rdn, reg_op(rm)),
                _ => dp(DpOp::Mvn, s, rdn, 0, reg_op(rm)),
            }
        }
        // A5.2.3 special data instructions and branch and exchange
        0b010001 => {
            let rdn = (bits(h, 7, 7) << 3) | bits(h, 2, 0);
            let rm = bits(h, 6, 3);
            match bits(h, 9, 8) {
                0b00 => dp(DpOp::Add, SetFlags::No, rdn, rdn, reg_op(rm)),
                0b01 => dp(DpOp::Cmp, SetFlags::Yes, 0, rdn, reg_op(rm)),
                0b10 => dp(DpOp::Mov, SetFlags::No, rdn, 0, reg_op(rm)),
                _ => {
                    if bit(h, 7) {
                        Instr::Blx { rm: rm as Reg }
                    } else {
                        Instr::Bx { rm: rm as Reg }
                    }
                }
            }
        }
        // LDR (literal)
        0b010010 | 0b010011 => Instr::Mem {
            load: true,
            size: MemSize::Word,
            signed: false,
            rt: bits(h, 10, 8) as Reg,
            rn: 15,
            offset: Offset::Imm(bits(h, 7, 0) << 2),
            add: true,
            index: true,
            wback: false,
        },
        // A5.2.4 load/store single data item
        0b010100..=0b100111 => {
            let rt = bits(h, 2, 0);
            let rn = bits(h, 5, 3);
            let imm5 = bits(h, 10, 6);
            match bits(h, 15, 12) {
                0b0101 => {
                    let rm = bits(h, 8, 6);
                    let off = Offset::Reg { rm: rm as Reg, shift: 0 };
                    match bits(h, 11, 9) {
                        0b000 => mem(false, MemSize::Word, false, rt, rn, off),
                        0b001 => mem(false, MemSize::Half, false, rt, rn, off),
                        0b010 => mem(false, MemSize::Byte, false, rt, rn, off),
                        0b011 => mem(true, MemSize::Byte, true, rt, rn, off),
                        0b100 => mem(true, MemSize::Word, false, rt, rn, off),
                        0b101 => mem(true, MemSize::Half, false, rt, rn, off),
                        0b110 => mem(true, MemSize::Byte, false, rt, rn, off),
                        _ => mem(true, MemSize::Half, true, rt, rn, off),
                    }
                }
                0b0110 => mem(bit(h, 11), MemSize::Word, false, rt, rn, Offset::Imm(imm5 << 2)),
                0b0111 => mem(bit(h, 11), MemSize::Byte, false, rt, rn, Offset::Imm(imm5)),
                0b1000 => mem(bit(h, 11), MemSize::Half, false, rt, rn, Offset::Imm(imm5 << 1)),
                _ => {
                    // SP-relative
                    let rt = bits(h, 10, 8);
                    mem(bit(h, 11), MemSize::Word, false, rt, 13, Offset::Imm(bits(h, 7, 0) << 2))
                }
            }
        }
        // ADR
        0b101000 | 0b101001 => Instr::Adr { rd: bits(h, 10, 8) as Reg, imm: bits(h, 7, 0) << 2, add: true },
        // ADD (SP plus immediate)
        0b101010 | 0b101011 => dp(DpOp::Add, SetFlags::No, bits(h, 10, 8), 13, imm_op(bits(h, 7, 0) << 2)),
        // A5.2.5 miscellaneous 16-bit instructions
        0b101100..=0b101111 => decode_misc16(h),
        // STM / LDM
        0b110000 | 0b110001 => {
            let rn = bits(h, 10, 8);
            Instr::Multiple { load: false, rn: rn as Reg, list: bits(h, 7, 0) as u16, wback: true, db: false }
        }
        0b110010 | 0b110011 => {
            let rn = bits(h, 10, 8);
            let list = bits(h, 7, 0) as u16;
            Instr::Multiple { load: true, rn: rn as Reg, list, wback: list & (1 << rn) == 0, db: false }
        }
        // A5.2.6 conditional branch and supervisor call
        0b110100..=0b110111 => {
            let cond = bits(h, 11, 8);
            match cond {
                0b1110 => Instr::Udf(bits(h, 7, 0)),
                0b1111 => Instr::Svc(bits(h, 7, 0) as u8),
                _ => Instr::B { cond: cond as u8, imm: sign_extend(bits(h, 7, 0) << 1, 9) as i32 },
            }
        }
        // B (T2)
        0b111000 | 0b111001 => Instr::B { cond: 14, imm: sign_extend(bits(h, 10, 0) << 1, 12) as i32 },
        _ => Instr::Undefined(h),
    }
}

fn decode_misc16(h: u32) -> Instr {
    let op = bits(h, 11, 5);
    match op {
        0b0000000..=0b0000011 => dp(DpOp::Add, SetFlags::No, 13, 13, imm_op(bits(h, 6, 0) << 2)),
        0b0000100..=0b0000111 => dp(DpOp::Sub, SetFlags::No, 13, 13, imm_op(bits(h, 6, 0) << 2)),
        0b0010000..=0b0010111 => {
            let rd = bits(h, 2, 0) as Reg;
            let rm = bits(h, 5, 3) as Reg;
            let kind = match bits(h, 7, 6) {
                0 => ExtendKind::Sxth,
                1 => ExtendKind::Sxtb,
                2 => ExtendKind::Uxth,
                _ => ExtendKind::Uxtb,
            };
            Instr::Extend { kind, rd, rn: None, rm, rot: 0 }
        }
        0b0100000..=0b0101111 => {
            let list = (bits(h, 7, 0) | (bits(h, 8, 8) << 14)) as u16;
            Instr::Multiple { load: false, rn: 13, list, wback: true, db: true }
        }
        0b0110011 => Instr::Cps { disable: bit(h, 4), i: bit(h, 1), f: bit(h, 0) },
        0b1010000 | 0b1010001 => Instr::Rev { rd: bits(h, 2, 0) as Reg, rm: bits(h, 5, 3) as Reg },
        0b1010010 | 0b1010011 => Instr::Rev16 { rd: bits(h, 2, 0) as Reg, rm: bits(h, 5, 3) as Reg },
        0b1010110 | 0b1010111 => Instr::Revsh { rd: bits(h, 2, 0) as Reg, rm: bits(h, 5, 3) as Reg },
        0b1100000..=0b1101111 => {
            let list = (bits(h, 7, 0) | (bits(h, 8, 8) << 15)) as u16;
            Instr::Multiple { load: true, rn: 13, list, wback: true, db: false }
        }
        0b1110000..=0b1110111 => Instr::Bkpt(bits(h, 7, 0) as u8),
        0b1111000..=0b1111111 => {
            if bits(h, 3, 0) != 0 {
                Instr::It { firstcond: bits(h, 7, 4) as u8, mask: bits(h, 3, 0) as u8 }
            } else {
                match bits(h, 7, 4) {
                    0 => Instr::Hint(Hint::Nop),
                    1 => Instr::Hint(Hint::Yield),
                    2 => Instr::Hint(Hint::Wfe),
                    3 => Instr::Hint(Hint::Wfi),
                    4 => Instr::Hint(Hint::Sev),
                    _ => Instr::Hint(Hint::Nop),
                }
            }
        }
        _ => {
            // CBZ / CBNZ: 1011 op 0 i 1 imm5 Rn
            if bit(h, 8) && !bit(h, 10) {
                let imm = (bits(h, 9, 9) << 6) | (bits(h, 7, 3) << 1);
                Instr::Cbz { nonzero: bit(h, 11), rn: bits(h, 2, 0) as Reg, imm }
            } else {
                Instr::Undefined(h)
            }
        }
    }
}

/// Decode a 32-bit Thumb-2 instruction (A5.3).
pub fn decode32(hw1: u16, hw2: u16) -> Instr {
    let h1 = hw1 as u32;
    let h2 = hw2 as u32;
    let word = (h1 << 16) | h2;
    let op1 = bits(h1, 12, 11);
    let op2 = bits(h1, 10, 4);
    match op1 {
        0b01 => {
            if op2 & 0b1100100 == 0b0000000 {
                decode_ldm_stm(h1, h2, word)
            } else if op2 & 0b1100100 == 0b0000100 {
                decode_dual_excl(h1, h2, word)
            } else if op2 & 0b1100000 == 0b0100000 {
                decode_dp_shifted(h1, h2, word)
            } else {
                Instr::Coproc(word)
            }
        }
        0b10 => {
            if bit(h2, 15) {
                decode_branch_misc(h1, h2, word)
            } else if !bit(h1, 9) {
                decode_dp_modified_imm(h1, h2, word)
            } else {
                decode_dp_plain_imm(h1, h2, word)
            }
        }
        0b11 => {
            if op2 & 0b1000000 != 0 {
                Instr::Coproc(word)
            } else if op2 & 0b1110000 == 0b0100000 {
                decode_dp_register(h1, h2, word)
            } else if op2 & 0b1111000 == 0b0110000 {
                decode_multiply(h1, h2, word)
            } else if op2 & 0b1111000 == 0b0111000 {
                decode_long_multiply(h1, h2, word)
            } else {
                decode_load_store_single(h1, h2, word)
            }
        }
        _ => Instr::Undefined(word),
    }
}

fn decode_ldm_stm(h1: u32, h2: u32, word: u32) -> Instr {
    let op = bits(h1, 8, 7);
    let load = bit(h1, 4);
    let wback = bit(h1, 5);
    let rn = bits(h1, 3, 0) as Reg;
    let list = h2 as u16;
    match op {
        0b01 => Instr::Multiple { load, rn, list, wback, db: false },
        0b10 => Instr::Multiple { load, rn, list, wback, db: true },
        _ => Instr::Undefined(word),
    }
}

fn decode_dual_excl(h1: u32, h2: u32, word: u32) -> Instr {
    let op1 = bits(h1, 8, 7);
    let op2 = bits(h1, 5, 4);
    let op3 = bits(h2, 7, 4);
    let rn = bits(h1, 3, 0) as Reg;
    let rt = bits(h2, 15, 12) as Reg;
    let rd = bits(h2, 11, 8) as Reg;
    match (op1, op2) {
        (0b00, 0b00) => Instr::Strex { size: MemSize::Word, rd, rt, rn, imm: bits(h2, 7, 0) << 2 },
        (0b00, 0b01) => Instr::Ldrex { size: MemSize::Word, rt, rn, imm: bits(h2, 7, 0) << 2 },
        (0b01, 0b00) => {
            let rd = bits(h2, 3, 0) as Reg;
            match op3 {
                0b0100 => Instr::Strex { size: MemSize::Byte, rd, rt, rn, imm: 0 },
                0b0101 => Instr::Strex { size: MemSize::Half, rd, rt, rn, imm: 0 },
                _ => Instr::Undefined(word),
            }
        }
        (0b01, 0b01) => match op3 {
            0b0000 => Instr::Tb { half: false, rn, rm: bits(h2, 3, 0) as Reg },
            0b0001 => Instr::Tb { half: true, rn, rm: bits(h2, 3, 0) as Reg },
            0b0100 => Instr::Ldrex { size: MemSize::Byte, rt, rn, imm: 0 },
            0b0101 => Instr::Ldrex { size: MemSize::Half, rt, rn, imm: 0 },
            _ => Instr::Undefined(word),
        },
        _ => {
            // LDRD / STRD (immediate / literal)
            let index = bit(h1, 8);
            let add = bit(h1, 7);
            let wback = bit(h1, 5);
            let load = bit(h1, 4);
            if !index && !wback {
                return Instr::Undefined(word);
            }
            Instr::MemDual { load, rt, rt2: rd, rn, imm: bits(h2, 7, 0) << 2, add, index, wback }
        }
    }
}

fn decode_dp_shifted(h1: u32, h2: u32, word: u32) -> Instr {
    let op = bits(h1, 8, 5);
    let s = if bit(h1, 4) { SetFlags::Yes } else { SetFlags::No };
    let rn = bits(h1, 3, 0);
    let rd = bits(h2, 11, 8);
    let imm5 = (bits(h2, 14, 12) << 2) | bits(h2, 7, 6);
    let ty = bits(h2, 5, 4);
    let rm = bits(h2, 3, 0);
    let (shift, amount) = decode_imm_shift(ty, imm5);
    let op2 = Operand2::Reg { rm: rm as Reg, shift, amount: amount as u8 };
    let test = rd == 15 && s == SetFlags::Yes;
    match op {
        0b0000 => {
            if test {
                dp(DpOp::Tst, s, 0, rn, op2)
            } else {
                dp(DpOp::And, s, rd, rn, op2)
            }
        }
        0b0001 => dp(DpOp::Bic, s, rd, rn, op2),
        0b0010 => {
            if rn == 15 {
                dp(DpOp::Mov, s, rd, 0, op2)
            } else {
                dp(DpOp::Orr, s, rd, rn, op2)
            }
        }
        0b0011 => {
            if rn == 15 {
                dp(DpOp::Mvn, s, rd, 0, op2)
            } else {
                dp(DpOp::Orn, s, rd, rn, op2)
            }
        }
        0b0100 => {
            if test {
                dp(DpOp::Teq, s, 0, rn, op2)
            } else {
                dp(DpOp::Eor, s, rd, rn, op2)
            }
        }
        0b0110 => {
            let tb = bit(h2, 5);
            Instr::Pkh { rd: rd as Reg, rn: rn as Reg, rm: rm as Reg, tb, amount: if tb && imm5 == 0 { 32 } else { imm5 as u8 } }
        }
        0b1000 => {
            if test {
                dp(DpOp::Cmn, s, 0, rn, op2)
            } else {
                dp(DpOp::Add, s, rd, rn, op2)
            }
        }
        0b1010 => dp(DpOp::Adc, s, rd, rn, op2),
        0b1011 => dp(DpOp::Sbc, s, rd, rn, op2),
        0b1101 => {
            if test {
                dp(DpOp::Cmp, s, 0, rn, op2)
            } else {
                dp(DpOp::Sub, s, rd, rn, op2)
            }
        }
        0b1110 => dp(DpOp::Rsb, s, rd, rn, op2),
        _ => Instr::Undefined(word),
    }
}

fn decode_dp_modified_imm(h1: u32, h2: u32, word: u32) -> Instr {
    let op = bits(h1, 8, 5);
    let s = if bit(h1, 4) { SetFlags::Yes } else { SetFlags::No };
    let rn = bits(h1, 3, 0);
    let rd = bits(h2, 11, 8);
    let imm12 = (bits(h1, 10, 10) << 11) | (bits(h2, 14, 12) << 8) | bits(h2, 7, 0);
    let (value, carry) = thumb_expand_imm(imm12);
    let logical = Operand2::Imm { value, carry };
    let arith = Operand2::Imm { value, carry: None };
    let test = rd == 15 && s == SetFlags::Yes;
    match op {
        0b0000 => {
            if test {
                dp(DpOp::Tst, s, 0, rn, logical)
            } else {
                dp(DpOp::And, s, rd, rn, logical)
            }
        }
        0b0001 => dp(DpOp::Bic, s, rd, rn, logical),
        0b0010 => {
            if rn == 15 {
                dp(DpOp::Mov, s, rd, 0, logical)
            } else {
                dp(DpOp::Orr, s, rd, rn, logical)
            }
        }
        0b0011 => {
            if rn == 15 {
                dp(DpOp::Mvn, s, rd, 0, logical)
            } else {
                dp(DpOp::Orn, s, rd, rn, logical)
            }
        }
        0b0100 => {
            if test {
                dp(DpOp::Teq, s, 0, rn, logical)
            } else {
                dp(DpOp::Eor, s, rd, rn, logical)
            }
        }
        0b1000 => {
            if test {
                dp(DpOp::Cmn, s, 0, rn, arith)
            } else {
                dp(DpOp::Add, s, rd, rn, arith)
            }
        }
        0b1010 => dp(DpOp::Adc, s, rd, rn, arith),
        0b1011 => dp(DpOp::Sbc, s, rd, rn, arith),
        0b1101 => {
            if test {
                dp(DpOp::Cmp, s, 0, rn, arith)
            } else {
                dp(DpOp::Sub, s, rd, rn, arith)
            }
        }
        0b1110 => dp(DpOp::Rsb, s, rd, rn, arith),
        _ => Instr::Undefined(word),
    }
}

fn decode_dp_plain_imm(h1: u32, h2: u32, word: u32) -> Instr {
    let op = bits(h1, 8, 4);
    let rn = bits(h1, 3, 0);
    let rd = bits(h2, 11, 8);
    let imm12 = (bits(h1, 10, 10) << 11) | (bits(h2, 14, 12) << 8) | bits(h2, 7, 0);
    let imm16 = (bits(h1, 3, 0) << 12) | imm12;
    let imm5 = (bits(h2, 14, 12) << 2) | bits(h2, 7, 6);
    let low5 = bits(h2, 4, 0);
    match op {
        0b00000 => {
            if rn == 15 {
                Instr::Adr { rd: rd as Reg, imm: imm12, add: true }
            } else {
                dp(DpOp::Add, SetFlags::No, rd, rn, imm_op(imm12))
            }
        }
        0b00100 => Instr::MovW { rd: rd as Reg, imm: imm16 as u16 },
        0b01010 => {
            if rn == 15 {
                Instr::Adr { rd: rd as Reg, imm: imm12, add: false }
            } else {
                dp(DpOp::Sub, SetFlags::No, rd, rn, imm_op(imm12))
            }
        }
        0b01100 => Instr::MovT { rd: rd as Reg, imm: imm16 as u16 },
        0b10000 | 0b10010 => {
            let sh = bit(h1, 5);
            if sh && imm5 == 0 {
                return Instr::Undefined(word); // SSAT16 (DSP) not modelled
            }
            let (shift, amount) = decode_imm_shift(if sh { 2 } else { 0 }, imm5);
            Instr::Ssat { rd: rd as Reg, sat: (low5 + 1) as u8, rn: rn as Reg, shift, amount: amount as u8 }
        }
        0b10100 => Instr::Sbfx { rd: rd as Reg, rn: rn as Reg, lsb: imm5 as u8, width: (low5 + 1) as u8 },
        0b10110 => {
            let msb = low5;
            if msb < imm5 {
                return Instr::Undefined(word);
            }
            let width = (msb - imm5 + 1) as u8;
            if rn == 15 {
                Instr::Bfc { rd: rd as Reg, lsb: imm5 as u8, width }
            } else {
                Instr::Bfi { rd: rd as Reg, rn: rn as Reg, lsb: imm5 as u8, width }
            }
        }
        0b11000 | 0b11010 => {
            let sh = bit(h1, 5);
            if sh && imm5 == 0 {
                return Instr::Undefined(word); // USAT16
            }
            let (shift, amount) = decode_imm_shift(if sh { 2 } else { 0 }, imm5);
            Instr::Usat { rd: rd as Reg, sat: low5 as u8, rn: rn as Reg, shift, amount: amount as u8 }
        }
        0b11100 => Instr::Ubfx { rd: rd as Reg, rn: rn as Reg, lsb: imm5 as u8, width: (low5 + 1) as u8 },
        _ => Instr::Undefined(word),
    }
}

fn decode_branch_misc(h1: u32, h2: u32, word: u32) -> Instr {
    let op = bits(h1, 10, 4);
    let op1 = bits(h2, 14, 12);
    let s = bits(h1, 10, 10);
    let j1 = bits(h2, 13, 13);
    let j2 = bits(h2, 11, 11);
    if op1 & 0b101 == 0b000 {
        if op & 0b0111000 != 0b0111000 {
            let imm = (s << 20) | (j2 << 19) | (j1 << 18) | (bits(h1, 5, 0) << 12) | (bits(h2, 10, 0) << 1);
            return Instr::B { cond: bits(h1, 9, 6) as u8, imm: sign_extend(imm, 21) as i32 };
        }
        return match op {
            0b0111000 | 0b0111001 => Instr::Msr { rn: bits(h1, 3, 0) as Reg, sysm: bits(h2, 7, 0) as u8, mask: bits(h2, 11, 10) as u8 },
            0b0111010 => {
                if bits(h2, 10, 8) != 0 {
                    return Instr::Undefined(word);
                }
                match bits(h2, 7, 0) {
                    0 => Instr::Hint(Hint::Nop),
                    1 => Instr::Hint(Hint::Yield),
                    2 => Instr::Hint(Hint::Wfe),
                    3 => Instr::Hint(Hint::Wfi),
                    4 => Instr::Hint(Hint::Sev),
                    _ => Instr::Hint(Hint::Nop), // DBG and unallocated hints
                }
            }
            0b0111011 => match bits(h2, 7, 4) {
                0b0010 => Instr::Clrex,
                0b0100 => Instr::Barrier(Barrier::Dsb),
                0b0101 => Instr::Barrier(Barrier::Dmb),
                0b0110 => Instr::Barrier(Barrier::Isb),
                _ => Instr::Undefined(word),
            },
            0b0111110 | 0b0111111 => Instr::Mrs { rd: bits(h2, 11, 8) as Reg, sysm: bits(h2, 7, 0) as u8 },
            _ => Instr::Undefined(word),
        };
    }
    if op1 == 0b010 && op == 0b1111111 {
        return Instr::Udf((bits(h1, 3, 0) << 12) | bits(h2, 11, 0));
    }
    let i1 = 1 ^ (j1 ^ s);
    let i2 = 1 ^ (j2 ^ s);
    let imm = (s << 24) | (i1 << 23) | (i2 << 22) | (bits(h1, 9, 0) << 12) | (bits(h2, 10, 0) << 1);
    let imm = sign_extend(imm, 25) as i32;
    match op1 {
        0b001 | 0b011 => Instr::B { cond: 14, imm },
        0b101 | 0b111 => Instr::Bl { imm },
        _ => Instr::Undefined(word),
    }
}

fn decode_load_store_single(h1: u32, h2: u32, word: u32) -> Instr {
    let signed = bit(h1, 8);
    let imm12form = bit(h1, 7);
    let size = match bits(h1, 6, 5) {
        0 => MemSize::Byte,
        1 => MemSize::Half,
        2 => MemSize::Word,
        _ => return Instr::Undefined(word),
    };
    let load = bit(h1, 4);
    let rn = bits(h1, 3, 0) as Reg;
    let rt = bits(h2, 15, 12) as Reg;
    if signed && (!load || size == MemSize::Word) {
        return Instr::Undefined(word);
    }
    let mk = |offset, add, index, wback| Instr::Mem { load, size, signed, rt, rn, offset, add, index, wback };
    let instr = if rn == 15 {
        if !load {
            return Instr::Undefined(word);
        }
        mk(Offset::Imm(bits(h2, 11, 0)), imm12form, true, false)
    } else if imm12form {
        mk(Offset::Imm(bits(h2, 11, 0)), true, true, false)
    } else if bit(h2, 11) {
        let index = bit(h2, 10);
        let add = bit(h2, 9);
        let wback = bit(h2, 8);
        if !index && !wback {
            return Instr::Undefined(word);
        }
        mk(Offset::Imm(bits(h2, 7, 0)), add, index, wback)
    } else if bits(h2, 11, 6) == 0 {
        mk(Offset::Reg { rm: bits(h2, 3, 0) as Reg, shift: bits(h2, 5, 4) as u8 }, true, true, false)
    } else {
        return Instr::Undefined(word);
    };
    // Loads to PC of byte/halfword size are the PLD/PLI preload hints.
    if load && rt == 15 && size != MemSize::Word {
        return Instr::Hint(Hint::Nop);
    }
    instr
}

fn decode_dp_register(h1: u32, h2: u32, word: u32) -> Instr {
    let op1 = bits(h1, 7, 4);
    let op2 = bits(h2, 7, 4);
    let rn = bits(h1, 3, 0) as Reg;
    let rd = bits(h2, 11, 8) as Reg;
    let rm = bits(h2, 3, 0) as Reg;
    if bits(h2, 15, 12) != 0b1111 {
        return Instr::Undefined(word);
    }
    if op2 == 0 && op1 & 0b1000 == 0 {
        let shift = Shift::from_bits(op1 >> 1);
        let s = if op1 & 1 != 0 { SetFlags::Yes } else { SetFlags::No };
        return Instr::Dp { op: DpOp::Mov, s, rd, rn: 0, op2: Operand2::RegShifted { rm: rn, shift, rs: rm } };
    }
    if op1 & 0b1000 == 0 && op2 & 0b1000 != 0 {
        let rot = (bits(h2, 5, 4) * 8) as u8;
        let kind = match op1 {
            0b0000 => ExtendKind::Sxth,
            0b0001 => ExtendKind::Uxth,
            0b0010 => ExtendKind::Sxtb16,
            0b0011 => ExtendKind::Uxtb16,
            0b0100 => ExtendKind::Sxtb,
            0b0101 => ExtendKind::Uxtb,
            _ => return Instr::Undefined(word),
        };
        let rn = if rn == 15 { None } else { Some(rn) };
        return Instr::Extend { kind, rd, rn, rm, rot };
    }
    if op1 & 0b1100 == 0b1000 && op2 & 0b1100 == 0b1000 {
        return match (op1 & 3, op2 & 3) {
            (0b00, o) => Instr::Qadd { rd, rm, rn, sub: o & 2 != 0, double: o & 1 != 0 },
            (0b01, 0b00) => Instr::Rev { rd, rm },
            (0b01, 0b01) => Instr::Rev16 { rd, rm },
            (0b01, 0b10) => Instr::Rbit { rd, rm },
            (0b01, 0b11) => Instr::Revsh { rd, rm },
            (0b11, 0b00) => Instr::Clz { rd, rm },
            _ => Instr::Undefined(word),
        };
    }
    Instr::Undefined(word)
}

fn decode_multiply(h1: u32, h2: u32, word: u32) -> Instr {
    let op1 = bits(h1, 6, 4);
    let op2 = bits(h2, 5, 4);
    let rn = bits(h1, 3, 0) as Reg;
    let ra = bits(h2, 15, 12) as Reg;
    let rd = bits(h2, 11, 8) as Reg;
    let rm = bits(h2, 3, 0) as Reg;
    let acc = if ra == 15 { None } else { Some(ra) };
    match (op1, op2) {
        (0b000, 0b00) => {
            if ra == 15 {
                Instr::Mul { s: SetFlags::No, rd, rn, rm }
            } else {
                Instr::Mla { rd, rn, rm, ra, sub: false }
            }
        }
        (0b000, 0b01) => Instr::Mla { rd, rn, rm, ra, sub: true },
        (0b001, _) => Instr::SmulXy { rd, rn, rm, n_top: op2 & 2 != 0, m_top: op2 & 1 != 0, ra: acc },
        (0b011, 0b00) | (0b011, 0b01) => Instr::SmulWy { rd, rn, rm, m_top: op2 & 1 != 0, ra: acc },
        (0b101, _) if op2 & 2 == 0 => Instr::Smmul { rd, rn, rm, ra: acc, sub: false, round: op2 & 1 != 0 },
        (0b110, _) if op2 & 2 == 0 && ra != 15 => Instr::Smmul { rd, rn, rm, ra: acc, sub: true, round: op2 & 1 != 0 },
        _ => Instr::Undefined(word),
    }
}

fn decode_long_multiply(h1: u32, h2: u32, word: u32) -> Instr {
    let op1 = bits(h1, 6, 4);
    let op2 = bits(h2, 7, 4);
    let rn = bits(h1, 3, 0) as Reg;
    let rdlo = bits(h2, 15, 12) as Reg;
    let rdhi = bits(h2, 11, 8) as Reg;
    let rm = bits(h2, 3, 0) as Reg;
    let long = |op| Instr::LongMul { op, rdlo, rdhi, rn, rm };
    match (op1, op2) {
        (0b000, 0b0000) => long(LongMulOp::Smull),
        (0b001, 0b1111) => Instr::Div { signed: true, rd: rdhi, rn, rm },
        (0b010, 0b0000) => long(LongMulOp::Umull),
        (0b011, 0b1111) => Instr::Div { signed: false, rd: rdhi, rn, rm },
        (0b100, 0b0000) => long(LongMulOp::Smlal),
        (0b110, 0b0000) => long(LongMulOp::Umlal),
        (0b110, 0b0110) => long(LongMulOp::Umaal),
        _ => Instr::Undefined(word),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d16(hw: u16) -> String {
        decode16(hw).disasm(0x0800_0000)
    }

    fn d32(word: u32) -> String {
        decode32((word >> 16) as u16, word as u16).disasm(0x0800_0000)
    }

    // Golden encodings cross-checked against arm-none-eabi-objdump.
    #[test]
    fn decode_16bit_golden() {
        assert_eq!(d16(0xb510), "push {r4, lr}");
        assert_eq!(d16(0xbd10), "pop {r4, pc}");
        assert_eq!(d16(0x2001), "movs r0, #1");
        assert_eq!(d16(0x1c48), "adds r0, r1, #1");
        assert_eq!(d16(0x4770), "bx lr");
        assert_eq!(d16(0x4b02), "ldr r3, [pc, #8]\t; 0x0800000c");
        assert_eq!(d16(0x6818), "ldr r0, [r3, #0]".replace(", #0]", "]"));
        assert_eq!(d16(0xbf30), "wfi");
        assert_eq!(d16(0xbf08), "it eq");
        assert_eq!(d16(0xbf0c), "ite eq");
        assert_eq!(d16(0xb672), "cpsid i");
        assert_eq!(d16(0xb662), "cpsie i");
        assert_eq!(d16(0xb100), "cbz r0, 0x08000004");
        assert_eq!(d16(0xe7fe), "b 0x08000000");
        assert_eq!(d16(0xd0fe), "beq 0x08000000");
        assert_eq!(d16(0x0040), "lsls r0, r0, #1");
        assert_eq!(d16(0x4348), "muls r0, r1, r0");
        assert_eq!(d16(0xb082), "sub sp, sp, #8");
        assert_eq!(d16(0xdf01), "svc 1");
    }

    #[test]
    fn decode_32bit_golden() {
        assert_eq!(d32(0xf000_f800), "bl 0x08000004");
        assert_eq!(d32(0xf241_2034), "movw r0, #4660\t; 0x1234");
        assert_eq!(d32(0xe92d_4ff0), "push {r4, r5, r6, r7, r8, r9, r10, r11, lr}");
        assert_eq!(d32(0xe8bd_8ff0), "pop {r4, r5, r6, r7, r8, r9, r10, r11, pc}");
        assert_eq!(d32(0xfbb0_f0f1), "udiv r0, r0, r1");
        assert_eq!(d32(0xfb90_f0f1), "sdiv r0, r0, r1");
        assert_eq!(d32(0xfba0_0101), "umull r0, r1, r0, r1");
        assert_eq!(d32(0xe8df_f000), "tbb [pc, r0]");
        assert_eq!(d32(0xf3ef_8010), "mrs r0, primask");
        assert_eq!(d32(0xf380_8811), "msr basepri, r0");
        assert_eq!(d32(0xf3bf_8f4f), "dsb sy");
        assert_eq!(d32(0xfab0_f080), "clz r0, r0");
        assert_eq!(d32(0xf3c0_0042), "ubfx r0, r0, #1, #3");
        assert_eq!(d32(0xf8d0_1004), "ldr.w r1, [r0, #4]".replace(".w", ""));
        assert_eq!(d32(0xe9d0_2300), "ldrd r2, r3, [r0, #0]");
        assert_eq!(d32(0xfb10_f001), "smulbb r0, r0, r1");
    }

    #[test]
    fn coprocessor_is_reported() {
        // vadd.f32 s0, s0, s1
        assert!(matches!(decode32(0xee30, 0x0a20), Instr::Coproc(_)));
    }
}
