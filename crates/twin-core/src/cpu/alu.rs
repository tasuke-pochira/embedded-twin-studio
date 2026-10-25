//! Pure ALU helpers implementing the ARMv7-M pseudocode primitives
//! (`Shift_C`, `AddWithCarry`, `ThumbExpandImm_C`, saturation).

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shift {
    Lsl,
    Lsr,
    Asr,
    Ror,
    Rrx,
}

impl Shift {
    pub fn from_bits(ty: u32) -> Shift {
        match ty & 3 {
            0 => Shift::Lsl,
            1 => Shift::Lsr,
            2 => Shift::Asr,
            _ => Shift::Ror,
        }
    }

    pub fn mnemonic(self) -> &'static str {
        match self {
            Shift::Lsl => "lsl",
            Shift::Lsr => "lsr",
            Shift::Asr => "asr",
            Shift::Ror => "ror",
            Shift::Rrx => "rrx",
        }
    }
}

/// `DecodeImmShift(type, imm5)`.
pub fn decode_imm_shift(ty: u32, imm5: u32) -> (Shift, u32) {
    match ty & 3 {
        0 => (Shift::Lsl, imm5),
        1 => (Shift::Lsr, if imm5 == 0 { 32 } else { imm5 }),
        2 => (Shift::Asr, if imm5 == 0 { 32 } else { imm5 }),
        _ => {
            if imm5 == 0 {
                (Shift::Rrx, 1)
            } else {
                (Shift::Ror, imm5)
            }
        }
    }
}

/// `Shift_C(value, type, amount, carry_in)`.
pub fn shift_c(value: u32, ty: Shift, amount: u32, carry_in: bool) -> (u32, bool) {
    if amount == 0 && ty != Shift::Rrx {
        return (value, carry_in);
    }
    match ty {
        Shift::Lsl => match amount {
            1..=31 => (value << amount, (value >> (32 - amount)) & 1 != 0),
            32 => (0, value & 1 != 0),
            _ => (0, false),
        },
        Shift::Lsr => match amount {
            1..=31 => (value >> amount, (value >> (amount - 1)) & 1 != 0),
            32 => (0, value >> 31 != 0),
            _ => (0, false),
        },
        Shift::Asr => {
            if amount < 32 {
                let v = value as i32;
                ((v >> amount) as u32, (v >> (amount - 1)) & 1 != 0)
            } else {
                let r = ((value as i32) >> 31) as u32;
                (r, r & 1 != 0)
            }
        }
        Shift::Ror => {
            let r = value.rotate_right(amount % 32);
            (r, r >> 31 != 0)
        }
        Shift::Rrx => (((carry_in as u32) << 31) | (value >> 1), value & 1 != 0),
    }
}

/// `AddWithCarry(x, y, carry_in)` → (result, carry_out, overflow).
#[inline]
pub fn add_with_carry(x: u32, y: u32, carry_in: bool) -> (u32, bool, bool) {
    let unsigned = x as u64 + y as u64 + carry_in as u64;
    let signed = x as i32 as i64 + y as i32 as i64 + carry_in as i64;
    let result = unsigned as u32;
    (result, unsigned >> 32 != 0, result as i32 as i64 != signed)
}

/// `ThumbExpandImm_C(imm12, carry_in)`. Returns the value and the carry-out
/// (`None` when the carry flag is left unchanged).
pub fn thumb_expand_imm(imm12: u32) -> (u32, Option<bool>) {
    if imm12 >> 10 == 0 {
        let imm8 = imm12 & 0xFF;
        let v = match (imm12 >> 8) & 3 {
            0 => imm8,
            1 => (imm8 << 16) | imm8,
            2 => (imm8 << 24) | (imm8 << 8),
            _ => imm8 * 0x0101_0101,
        };
        (v, None)
    } else {
        let unrotated = 0x80 | (imm12 & 0x7F);
        let v = unrotated.rotate_right((imm12 >> 7) & 0x1F);
        (v, Some(v >> 31 != 0))
    }
}

/// `SignedSatQ(i, n)` → (result, saturated).
pub fn signed_sat(value: i64, n: u32) -> (u32, bool) {
    let max = (1i64 << (n - 1)) - 1;
    let min = -(1i64 << (n - 1));
    if value > max {
        (max as u32, true)
    } else if value < min {
        (min as u32, true)
    } else {
        (value as u32, false)
    }
}

/// `UnsignedSatQ(i, n)` → (result, saturated).
pub fn unsigned_sat(value: i64, n: u32) -> (u32, bool) {
    let max = if n == 32 { u32::MAX as i64 } else { (1i64 << n) - 1 };
    if value > max {
        (max as u32, true)
    } else if value < 0 {
        (0, true)
    } else {
        (value as u32, false)
    }
}

#[inline]
pub fn sign_extend(value: u32, bits: u32) -> u32 {
    let shift = 32 - bits;
    (((value << shift) as i32) >> shift) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_imm_patterns() {
        assert_eq!(thumb_expand_imm(0x0AB), (0xAB, None));
        assert_eq!(thumb_expand_imm(0x1AB), (0x00AB_00AB, None));
        assert_eq!(thumb_expand_imm(0x2AB), (0xAB00_AB00, None));
        assert_eq!(thumb_expand_imm(0x3AB), (0xABAB_ABAB, None));
        // rot=8 of 0x80|0x7F → 0xFF000000, carry set.
        assert_eq!(thumb_expand_imm(0x47F), (0xFF00_0000, Some(true)));
    }

    #[test]
    fn add_with_carry_flags() {
        assert_eq!(add_with_carry(0xFFFF_FFFF, 1, false), (0, true, false));
        assert_eq!(add_with_carry(0x7FFF_FFFF, 1, false), (0x8000_0000, false, true));
        // SUBS 5 - 7 = AddWithCarry(5, !7, 1)
        assert_eq!(add_with_carry(5, !7, true), (0xFFFF_FFFE, false, false));
    }

    #[test]
    fn shifts() {
        assert_eq!(shift_c(0x8000_0001, Shift::Lsl, 1, false), (2, true));
        assert_eq!(shift_c(0x8000_0001, Shift::Lsr, 32, false), (0, true));
        assert_eq!(shift_c(0x8000_0000, Shift::Asr, 40, false), (0xFFFF_FFFF, true));
        assert_eq!(shift_c(0x1, Shift::Rrx, 1, true), (0x8000_0000, true));
        assert_eq!(shift_c(0x8000_0001, Shift::Ror, 32, false), (0x8000_0001, true));
    }

    #[test]
    fn saturation() {
        assert_eq!(signed_sat(200, 8), (127, true));
        assert_eq!(signed_sat(-200, 8), ((-128i32) as u32, true));
        assert_eq!(unsigned_sat(-5, 8), (0, true));
        assert_eq!(unsigned_sat(300, 8), (255, true));
    }
}
