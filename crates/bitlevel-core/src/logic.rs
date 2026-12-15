//! Four-state digital logic primitives (`0`, `1`, `X`, `Z`) and arbitrary-width bit vectors.

use serde::{Deserialize, Serialize};
use std::fmt;

/// IEEE 1364 / Verilog-compatible four-state logic value for a single wire bit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default)]
pub enum LogicBit {
    /// Logic low (`0`).
    #[default]
    Zero,
    /// Logic high (`1`).
    One,
    /// Unknown, uninitialized, or contention (`X`).
    X,
    /// High-impedance / floating / tri-stated (`Z`).
    Z,
}

impl LogicBit {
    /// Construct from a boolean (`false` -> `Zero`, `true` -> `One`).
    #[inline]
    pub const fn from_bool(b: bool) -> Self {
        if b { Self::One } else { Self::Zero }
    }

    /// Convert known `Zero`/`One` to `Some(bool)`, returning `None` for `X`/`Z`.
    #[inline]
    pub const fn to_bool(self) -> Option<bool> {
        match self {
            Self::Zero => Some(false),
            Self::One => Some(true),
            Self::X | Self::Z => None,
        }
    }

    /// Returns `true` if the bit is `Zero` or `One`.
    #[inline]
    pub const fn is_known(self) -> bool {
        matches!(self, Self::Zero | Self::One)
    }

    /// Four-state logical inversion (`~a`).
    #[inline]
    pub const fn not(self) -> Self {
        match self {
            Self::Zero => Self::One,
            Self::One => Self::Zero,
            Self::X | Self::Z => Self::X,
        }
    }

    /// Four-state logical AND (`a & b`), where `0` dominates `X`/`Z`.
    #[inline]
    pub const fn and(self, rhs: Self) -> Self {
        match (self, rhs) {
            (Self::Zero, _) | (_, Self::Zero) => Self::Zero,
            (Self::One, Self::One) => Self::One,
            _ => Self::X,
        }
    }

    /// Four-state logical OR (`a | b`), where `1` dominates `X`/`Z`.
    #[inline]
    pub const fn or(self, rhs: Self) -> Self {
        match (self, rhs) {
            (Self::One, _) | (_, Self::One) => Self::One,
            (Self::Zero, Self::Zero) => Self::Zero,
            _ => Self::X,
        }
    }

    /// Four-state logical XOR (`a ^ b`).
    #[inline]
    pub const fn xor(self, rhs: Self) -> Self {
        match (self, rhs) {
            (Self::Zero, Self::Zero) | (Self::One, Self::One) => Self::Zero,
            (Self::Zero, Self::One) | (Self::One, Self::Zero) => Self::One,
            _ => Self::X,
        }
    }

    /// Four-state logical NAND (`~(a & b)`).
    #[inline]
    pub const fn nand(self, rhs: Self) -> Self {
        self.and(rhs).not()
    }

    /// Four-state logical NOR (`~(a | b)`).
    #[inline]
    pub const fn nor(self, rhs: Self) -> Self {
        self.or(rhs).not()
    }

    /// Four-state logical XNOR (`~(a ^ b)`).
    #[inline]
    pub const fn xnor(self, rhs: Self) -> Self {
        self.xor(rhs).not()
    }

    /// Resolve two drivers connected to the same multi-driver net (tri-state / open-drain bus).
    ///
    /// - `Z` yields to any active driver.
    /// - Conflicting `0` and `1` produces contention (`X`).
    #[inline]
    pub const fn resolve_wired(self, rhs: Self) -> Self {
        match (self, rhs) {
            (Self::Z, other) | (other, Self::Z) => other,
            (Self::Zero, Self::Zero) => Self::Zero,
            (Self::One, Self::One) => Self::One,
            _ => Self::X,
        }
    }

    /// Single-character Verilog representation (`0`, `1`, `x`, `z`).
    #[inline]
    pub const fn to_char(self) -> char {
        match self {
            Self::Zero => '0',
            Self::One => '1',
            Self::X => 'x',
            Self::Z => 'z',
        }
    }

    /// Parse a single bit character (`0`, `1`, `x`/`X`, `z`/`Z`/`?`).
    pub const fn from_char(c: char) -> Option<Self> {
        match c {
            '0' => Some(Self::Zero),
            '1' => Some(Self::One),
            'x' | 'X' => Some(Self::X),
            'z' | 'Z' | '?' => Some(Self::Z),
            _ => None,
        }
    }
}

impl fmt::Display for LogicBit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_char())
    }
}

/// Arbitrary-width four-state logic vector (stored LSB-first: index `0` is bit `0`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LogicVec {
    bits: Vec<LogicBit>,
}

impl LogicVec {
    /// Create a zero-initialized vector of `width` bits (at least 1 bit).
    pub fn zeros(width: usize) -> Self {
        Self {
            bits: vec![LogicBit::Zero; width.max(1)],
        }
    }

    /// Create an all-`1` vector of `width` bits.
    pub fn ones(width: usize) -> Self {
        Self {
            bits: vec![LogicBit::One; width.max(1)],
        }
    }

    /// Create an all-`X` (unknown) vector of `width` bits.
    pub fn unknown(width: usize) -> Self {
        Self {
            bits: vec![LogicBit::X; width.max(1)],
        }
    }

    /// Create an all-`Z` (high-impedance) vector of `width` bits.
    pub fn high_z(width: usize) -> Self {
        Self {
            bits: vec![LogicBit::Z; width.max(1)],
        }
    }

    /// Construct from a single `LogicBit` (1-bit vector).
    pub fn from_bit(bit: LogicBit) -> Self {
        Self { bits: vec![bit] }
    }

    /// Construct from a `Vec<LogicBit>` in LSB-first order.
    pub fn from_bits_lsb(bits: Vec<LogicBit>) -> Self {
        if bits.is_empty() {
            Self::zeros(1)
        } else {
            Self { bits }
        }
    }

    /// Construct from a `u64` value with the specified bit width (truncated or zero-extended).
    pub fn from_u64(value: u64, width: usize) -> Self {
        Self::from_u128(value as u128, width)
    }

    /// Construct from a `u128` value with the specified bit width.
    pub fn from_u128(value: u128, width: usize) -> Self {
        let w = width.max(1);
        let mut bits = Vec::with_capacity(w);
        for i in 0..w {
            if i < 128 && ((value >> i) & 1) != 0 {
                bits.push(LogicBit::One);
            } else {
                bits.push(LogicBit::Zero);
            }
        }
        Self { bits }
    }

    /// Construct from a signed `i64` using two's complement representation.
    pub fn from_i64(value: i64, width: usize) -> Self {
        Self::from_u64(value as u64, width)
    }

    /// Parse a binary string (MSB-first, underscores allowed), e.g. `"1010_01xz"`.
    pub fn from_bin_str(s: &str) -> Option<Self> {
        let mut bits_msb = Vec::new();
        for ch in s.chars() {
            if ch == '_' {
                continue;
            }
            bits_msb.push(LogicBit::from_char(ch)?);
        }
        if bits_msb.is_empty() {
            return None;
        }
        bits_msb.reverse();
        Some(Self { bits: bits_msb })
    }

    /// Parse a hex string (MSB-first, underscores allowed) into `width` bits.
    /// Supports `x`/`X` and `z`/`Z` nibbles.
    pub fn from_hex_str(s: &str, width: usize) -> Option<Self> {
        let cleaned: String = s.chars().filter(|&c| c != '_').collect();
        if cleaned.is_empty() {
            return None;
        }
        let mut bits_msb = Vec::with_capacity(cleaned.len() * 4);
        for ch in cleaned.chars() {
            match ch {
                'x' | 'X' => bits_msb.extend([LogicBit::X; 4]),
                'z' | 'Z' => bits_msb.extend([LogicBit::Z; 4]),
                _ => {
                    let nibble = ch.to_digit(16)?;
                    for shift in (0..4).rev() {
                        bits_msb.push(LogicBit::from_bool(((nibble >> shift) & 1) != 0));
                    }
                }
            }
        }
        bits_msb.reverse();
        let raw = Self { bits: bits_msb };
        Some(raw.resize_zero(width))
    }

    /// Bit width of this vector.
    #[inline]
    pub fn width(&self) -> usize {
        self.bits.len()
    }

    /// Slice of bits in LSB-first order.
    #[inline]
    pub fn bits_lsb(&self) -> &[LogicBit] {
        &self.bits
    }

    /// Read bit at index `idx` (`0` = LSB). Out-of-bounds returns `LogicBit::Zero`.
    #[inline]
    pub fn get(&self, idx: usize) -> LogicBit {
        self.bits.get(idx).copied().unwrap_or(LogicBit::Zero)
    }

    /// Set bit at index `idx` if within bounds.
    #[inline]
    pub fn set(&mut self, idx: usize, bit: LogicBit) {
        if let Some(slot) = self.bits.get_mut(idx) {
            *slot = bit;
        }
    }

    /// Returns `true` if every bit is `Zero` or `One`.
    pub fn is_fully_known(&self) -> bool {
        self.bits.iter().all(|b| b.is_known())
    }

    /// Returns `true` if any bit is `X`.
    pub fn has_unknown(&self) -> bool {
        self.bits.contains(&LogicBit::X)
    }

    /// Returns `true` if any bit is `Z`.
    pub fn has_high_z(&self) -> bool {
        self.bits.contains(&LogicBit::Z)
    }

    /// Convert to `u64` if all bits are known (`0`/`1`) and width fits in 64 bits.
    pub fn to_u64(&self) -> Option<u64> {
        if self.width() > 64 {
            return None;
        }
        self.to_u128().map(|v| v as u64)
    }

    /// Convert to `u128` if all bits are known (`0`/`1`) and width fits in 128 bits.
    pub fn to_u128(&self) -> Option<u128> {
        if self.width() > 128 {
            return None;
        }
        let mut acc: u128 = 0;
        for (i, &b) in self.bits.iter().enumerate() {
            match b {
                LogicBit::Zero => {}
                LogicBit::One => acc |= 1u128 << i,
                LogicBit::X | LogicBit::Z => return None,
            }
        }
        Some(acc)
    }

    /// Convert to signed `i64` using two's complement sign-extension from MSB.
    pub fn to_i64(&self) -> Option<i64> {
        let w = self.width();
        if w > 64 {
            return None;
        }
        let raw = self.to_u64()?;
        if w == 64 {
            Some(raw as i64)
        } else {
            let sign_bit = 1u64 << (w - 1);
            if (raw & sign_bit) != 0 {
                let mask = !((1u64 << w) - 1);
                Some((raw | mask) as i64)
            } else {
                Some(raw as i64)
            }
        }
    }

    /// Extract inclusive slice `[msb:lsb]` (Verilog convention: `msb >= lsb`).
    pub fn slice(&self, msb: usize, lsb: usize) -> Self {
        let (hi, lo) = if msb >= lsb { (msb, lsb) } else { (lsb, msb) };
        let mut out = Vec::with_capacity(hi - lo + 1);
        for i in lo..=hi {
            out.push(self.get(i));
        }
        Self { bits: out }
    }

    /// Concatenate vectors in Verilog order `{msb_part, ..., lsb_part}`.
    pub fn concat(parts_msb_first: &[&LogicVec]) -> Self {
        let total: usize = parts_msb_first.iter().map(|p| p.width()).sum();
        let mut bits = Vec::with_capacity(total.max(1));
        for part in parts_msb_first.iter().rev() {
            bits.extend_from_slice(&part.bits);
        }
        Self::from_bits_lsb(bits)
    }

    /// Resize with zero-extension (or truncation of MSBs).
    pub fn resize_zero(&self, new_width: usize) -> Self {
        let w = new_width.max(1);
        let mut bits = Vec::with_capacity(w);
        for i in 0..w {
            bits.push(self.get(i));
        }
        Self { bits }
    }

    /// Resize with sign-extension from the current MSB (or truncation).
    pub fn resize_sign(&self, new_width: usize) -> Self {
        let w = new_width.max(1);
        let sign = self.bits.last().copied().unwrap_or(LogicBit::Zero);
        let mut bits = Vec::with_capacity(w);
        for i in 0..w {
            if i < self.bits.len() {
                bits.push(self.bits[i]);
            } else {
                bits.push(sign);
            }
        }
        Self { bits }
    }

    /// Bitwise NOT.
    pub fn bit_not(&self) -> Self {
        Self {
            bits: self.bits.iter().map(|b| b.not()).collect(),
        }
    }

    /// Bitwise AND (result width matches `max(self.width(), rhs.width())`).
    pub fn bit_and(&self, rhs: &Self) -> Self {
        let w = self.width().max(rhs.width());
        let bits = (0..w).map(|i| self.get(i).and(rhs.get(i))).collect();
        Self { bits }
    }

    /// Bitwise OR.
    pub fn bit_or(&self, rhs: &Self) -> Self {
        let w = self.width().max(rhs.width());
        let bits = (0..w).map(|i| self.get(i).or(rhs.get(i))).collect();
        Self { bits }
    }

    /// Bitwise XOR.
    pub fn bit_xor(&self, rhs: &Self) -> Self {
        let w = self.width().max(rhs.width());
        let bits = (0..w).map(|i| self.get(i).xor(rhs.get(i))).collect();
        Self { bits }
    }

    /// Resolve two drivers across every bit of a multi-driver bus.
    pub fn resolve_wired(&self, rhs: &Self) -> Self {
        let w = self.width().max(rhs.width());
        let bits = (0..w)
            .map(|i| self.get(i).resolve_wired(rhs.get(i)))
            .collect();
        Self { bits }
    }

    /// Wrapping addition (`self + rhs`) returning `(sum, carry_out)`.
    /// Per Verilog semantics, any `X` or `Z` bit yields an all-`X` result.
    pub fn wrapping_add_with_carry(&self, rhs: &Self, carry_in: LogicBit) -> (Self, LogicBit) {
        let w = self.width().max(rhs.width());
        if !self.is_fully_known() || !rhs.is_fully_known() || !carry_in.is_known() {
            return (Self::unknown(w), LogicBit::X);
        }
        let mut bits = Vec::with_capacity(w);
        let mut carry = carry_in == LogicBit::One;
        for i in 0..w {
            let a = self.get(i) == LogicBit::One;
            let b = rhs.get(i) == LogicBit::One;
            let sum = a ^ b ^ carry;
            carry = (a && b) || (b && carry) || (a && carry);
            bits.push(LogicBit::from_bool(sum));
        }
        (Self { bits }, LogicBit::from_bool(carry))
    }

    /// Wrapping addition (`self + rhs`).
    pub fn wrapping_add(&self, rhs: &Self) -> Self {
        self.wrapping_add_with_carry(rhs, LogicBit::Zero).0
    }

    /// Wrapping subtraction (`self - rhs`).
    pub fn wrapping_sub(&self, rhs: &Self) -> Self {
        let w = self.width().max(rhs.width());
        if !self.is_fully_known() || !rhs.is_fully_known() {
            return Self::unknown(w);
        }
        let rhs_inv = rhs.resize_zero(w).bit_not();
        self.resize_zero(w)
            .wrapping_add_with_carry(&rhs_inv, LogicBit::One)
            .0
    }

    /// Logical shift left by `amount` bits (fills with `Zero`).
    pub fn shl(&self, amount: usize) -> Self {
        let w = self.width();
        let mut bits = vec![LogicBit::Zero; w];
        if amount < w {
            bits[amount..w].copy_from_slice(&self.bits[..w - amount]);
        }
        Self { bits }
    }

    /// Logical shift right by `amount` bits (fills with `Zero`).
    pub fn shr_logical(&self, amount: usize) -> Self {
        let w = self.width();
        let mut bits = vec![LogicBit::Zero; w];
        if amount < w {
            bits[..w - amount].copy_from_slice(&self.bits[amount..w]);
        }
        Self { bits }
    }

    /// Arithmetic shift right by `amount` bits (fills with sign bit / MSB).
    pub fn shr_arith(&self, amount: usize) -> Self {
        let w = self.width();
        let sign = self.bits.last().copied().unwrap_or(LogicBit::Zero);
        let mut bits = vec![sign; w];
        if amount < w {
            bits[..w - amount].copy_from_slice(&self.bits[amount..w]);
        }
        Self { bits }
    }

    /// Format as MSB-first binary string (without `0b` prefix).
    pub fn to_bin_string(&self) -> String {
        self.bits.iter().rev().map(|b| b.to_char()).collect()
    }

    /// Format as MSB-first uppercase hexadecimal string (without `0x` prefix).
    /// Nibbles containing `X` format as `X`; all-`Z` nibbles format as `Z`.
    pub fn to_hex_string(&self) -> String {
        let nibbles = self.width().div_ceil(4);
        let mut out = String::with_capacity(nibbles);
        for n in (0..nibbles).rev() {
            let base = n * 4;
            let mut has_x = false;
            let mut all_z = true;
            let mut any_z = false;
            let mut val = 0u8;
            for offset in 0..4 {
                let idx = base + offset;
                let bit = if idx < self.width() {
                    self.bits[idx]
                } else {
                    LogicBit::Zero
                };
                match bit {
                    LogicBit::Zero => all_z = false,
                    LogicBit::One => {
                        all_z = false;
                        val |= 1 << offset;
                    }
                    LogicBit::X => {
                        has_x = true;
                        all_z = false;
                    }
                    LogicBit::Z => {
                        any_z = true;
                    }
                }
            }
            if has_x {
                out.push('X');
            } else if all_z {
                out.push('Z');
            } else if any_z {
                out.push('X');
            } else {
                out.push(char::from_digit(val as u32, 16).unwrap().to_ascii_uppercase());
            }
        }
        out
    }
}

impl fmt::Display for LogicVec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.width() == 1 {
            write!(f, "{}", self.bits[0])
        } else if self.width() <= 4 {
            write!(f, "0b{}", self.to_bin_string())
        } else {
            write!(f, "0x{}", self.to_hex_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_state_gate_truth_tables() {
        assert_eq!(LogicBit::Zero.and(LogicBit::X), LogicBit::Zero);
        assert_eq!(LogicBit::One.and(LogicBit::X), LogicBit::X);
        assert_eq!(LogicBit::One.or(LogicBit::Z), LogicBit::One);
        assert_eq!(LogicBit::Zero.or(LogicBit::Z), LogicBit::X);
        assert_eq!(LogicBit::One.nand(LogicBit::One), LogicBit::Zero);
        assert_eq!(LogicBit::One.xor(LogicBit::Zero), LogicBit::One);
        assert_eq!(LogicBit::Z.resolve_wired(LogicBit::One), LogicBit::One);
        assert_eq!(LogicBit::Zero.resolve_wired(LogicBit::One), LogicBit::X);
    }

    #[test]
    fn logic_vec_arith_slice_and_formats() {
        let a = LogicVec::from_u64(0xA5, 8);
        assert_eq!(a.to_hex_string(), "A5");
        assert_eq!(a.to_bin_string(), "10100101");
        assert_eq!(a.slice(7, 4).to_u64(), Some(0xA));
        assert_eq!(a.slice(3, 0).to_u64(), Some(0x5));

        let b = LogicVec::from_u64(0x60, 8);
        let (sum, carry) = a.wrapping_add_with_carry(&b, LogicBit::Zero);
        assert_eq!(sum.to_u64(), Some(0x05));
        assert_eq!(carry, LogicBit::One);

        let neg = LogicVec::from_i64(-5, 8);
        assert_eq!(neg.to_i64(), Some(-5));
        assert_eq!(neg.resize_sign(16).to_i64(), Some(-5));
        assert_eq!(neg.shr_arith(1).to_i64(), Some(-3));

        let joined = LogicVec::concat(&[&LogicVec::from_u64(0xDE, 8), &LogicVec::from_u64(0xAD, 8)]);
        assert_eq!(joined.to_hex_string(), "DEAD");
        assert_eq!(LogicVec::from_hex_str("F_xZ", 12).unwrap().to_hex_string(), "FXZ");
    }

    #[test]
    fn unknown_propagates_through_arithmetic() {
        let a = LogicVec::from_bin_str("101x").unwrap();
        let b = LogicVec::from_u64(1, 4);
        let sum = a.wrapping_add(&b);
        assert!(sum.has_unknown());
        assert_eq!(sum.to_u64(), None);
    }
}
