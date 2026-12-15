//! Instruction Set Architectures (`BL-16` 16-bit RISC CPU & `BitPIO` 9-instruction deterministic
//! pin-timing Protocol Engine) plus assembled program & source-map structures.

use crate::diagnostics::Diagnostic;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

// ---------------------------------------------------------------------------
// BL-16 16-bit Load/Store RISC ISA (Tiers 4 & 5)
// ---------------------------------------------------------------------------

/// 4-bit primary opcode field (`[15:12]`) for the `BL-16` 16-bit RISC architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Bl16Opcode {
    Alu,        // 0x0 (R-Type)
    Addi,       // 0x1 (I-Type)
    Lui,        // 0x2 (J/LUI-Type)
    Load,       // 0x3 (I-Type)
    Store,      // 0x4 (I-Type)
    Branch,     // 0x5 (B-Type)
    Jal,        // 0x6 (J-Type)
    Jalr,       // 0x7 (I-Type)
    In,         // 0x8 (I-Type)
    Out,        // 0x9 (I-Type)
    Halt,       // 0xA
    Custom(u8), // 0xB..=0xF (Tier 4.06 Custom ISA Lab)
}

impl Bl16Opcode {
    pub const fn to_nibble(self) -> u8 {
        match self {
            Self::Alu => 0x0,
            Self::Addi => 0x1,
            Self::Lui => 0x2,
            Self::Load => 0x3,
            Self::Store => 0x4,
            Self::Branch => 0x5,
            Self::Jal => 0x6,
            Self::Jalr => 0x7,
            Self::In => 0x8,
            Self::Out => 0x9,
            Self::Halt => 0xA,
            Self::Custom(n) => 0xB + (n % 5),
        }
    }

    pub const fn from_nibble(n: u8) -> Self {
        match n & 0xF {
            0x0 => Self::Alu,
            0x1 => Self::Addi,
            0x2 => Self::Lui,
            0x3 => Self::Load,
            0x4 => Self::Store,
            0x5 => Self::Branch,
            0x6 => Self::Jal,
            0x7 => Self::Jalr,
            0x8 => Self::In,
            0x9 => Self::Out,
            0xA => Self::Halt,
            other => Self::Custom(other - 0xB),
        }
    }
}

/// 3-bit ALU sub-function (`[2:0]`) for `BL-16` R-Type instructions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Bl16AluFunc {
    Add = 0,
    Sub = 1,
    And = 2,
    Or = 3,
    Xor = 4,
    Shl = 5,
    Shr = 6,
    Slt = 7,
}

impl Bl16AluFunc {
    pub const fn from_bits(bits: u8) -> Self {
        match bits & 0x7 {
            0 => Self::Add,
            1 => Self::Sub,
            2 => Self::And,
            3 => Self::Or,
            4 => Self::Xor,
            5 => Self::Shl,
            6 => Self::Shr,
            _ => Self::Slt,
        }
    }
}

/// 3-bit branch condition (`[11:9]`) for `BL-16` B-Type instructions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Bl16BranchCond {
    Eq = 0,
    Ne = 1,
    Lt = 2,
    Ge = 3,
    Ltu = 4,
    Geu = 5,
}

impl Bl16BranchCond {
    pub const fn from_bits(bits: u8) -> Option<Self> {
        match bits & 0x7 {
            0 => Some(Self::Eq),
            1 => Some(Self::Ne),
            2 => Some(Self::Lt),
            3 => Some(Self::Ge),
            4 => Some(Self::Ltu),
            5 => Some(Self::Geu),
            _ => None,
        }
    }
}

/// Decoded 16-bit `BL-16` RISC instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Bl16Instruction {
    /// R-Type: `[15:12] 0x0 | [11:9] rd | [8:6] rs1 | [5:3] rs2 | [2:0] func`
    Alu {
        rd: u8,
        rs1: u8,
        rs2: u8,
        func: Bl16AluFunc,
    },
    /// I-Type: `[15:12] opcode | [11:9] rd | [8:6] rs1 | [5:0] imm6 (signed -32..=31)`
    Addi { rd: u8, rs1: u8, imm6: i8 },
    Load { rd: u8, rs1: u8, imm6: i8 },
    Store { rs2: u8, rs1: u8, imm6: i8 },
    Jalr { rd: u8, rs1: u8, imm6: i8 },
    In { rd: u8, rs1: u8, imm6: i8 },
    Out { rs2: u8, rs1: u8, imm6: i8 },
    /// J/LUI-Type: `[15:12] opcode | [11:9] rd | [8:0] imm9`
    Lui { rd: u8, imm9: u16 },
    Jal { rd: u8, offset9: i16 },
    /// B-Type: `[15:12] 0x5 | [11:9] cond | [8:0] offset9 (signed -256..=255)`
    Branch { cond: Bl16BranchCond, offset9: i16 },
    /// Halt execution.
    Halt,
    /// Player-defined custom instruction (`0xB..=0xF`) carrying raw 12-bit payload.
    Custom { slot: u8, payload: u16 },
}

impl Bl16Instruction {
    /// Encode this instruction into its canonical 16-bit machine word.
    pub const fn encode(self) -> u16 {
        match self {
            Self::Alu { rd, rs1, rs2, func } => {
                ((Bl16Opcode::Alu.to_nibble() as u16) << 12)
                    | (((rd & 0x7) as u16) << 9)
                    | (((rs1 & 0x7) as u16) << 6)
                    | (((rs2 & 0x7) as u16) << 3)
                    | ((func as u16) & 0x7)
            }
            Self::Addi { rd, rs1, imm6 } => Self::encode_i(Bl16Opcode::Addi, rd, rs1, imm6),
            Self::Load { rd, rs1, imm6 } => Self::encode_i(Bl16Opcode::Load, rd, rs1, imm6),
            Self::Store { rs2, rs1, imm6 } => Self::encode_i(Bl16Opcode::Store, rs2, rs1, imm6),
            Self::Jalr { rd, rs1, imm6 } => Self::encode_i(Bl16Opcode::Jalr, rd, rs1, imm6),
            Self::In { rd, rs1, imm6 } => Self::encode_i(Bl16Opcode::In, rd, rs1, imm6),
            Self::Out { rs2, rs1, imm6 } => Self::encode_i(Bl16Opcode::Out, rs2, rs1, imm6),
            Self::Lui { rd, imm9 } => {
                ((Bl16Opcode::Lui.to_nibble() as u16) << 12)
                    | (((rd & 0x7) as u16) << 9)
                    | (imm9 & 0x1FF)
            }
            Self::Jal { rd, offset9 } => {
                ((Bl16Opcode::Jal.to_nibble() as u16) << 12)
                    | (((rd & 0x7) as u16) << 9)
                    | ((offset9 as u16) & 0x1FF)
            }
            Self::Branch { cond, offset9 } => {
                ((Bl16Opcode::Branch.to_nibble() as u16) << 12)
                    | (((cond as u16) & 0x7) << 9)
                    | ((offset9 as u16) & 0x1FF)
            }
            Self::Halt => (Bl16Opcode::Halt.to_nibble() as u16) << 12,
            Self::Custom { slot, payload } => {
                ((Bl16Opcode::Custom(slot).to_nibble() as u16) << 12) | (payload & 0x0FFF)
            }
        }
    }

    const fn encode_i(op: Bl16Opcode, rd_or_rs2: u8, rs1: u8, imm6: i8) -> u16 {
        ((op.to_nibble() as u16) << 12)
            | (((rd_or_rs2 & 0x7) as u16) << 9)
            | (((rs1 & 0x7) as u16) << 6)
            | ((imm6 as u16) & 0x3F)
    }

    /// Decode a 16-bit machine word into a [`Bl16Instruction`].
    pub const fn decode(word: u16) -> Option<Self> {
        let op = Bl16Opcode::from_nibble(((word >> 12) & 0xF) as u8);
        let rd = ((word >> 9) & 0x7) as u8;
        let rs1 = ((word >> 6) & 0x7) as u8;
        let rs2 = ((word >> 3) & 0x7) as u8;
        let func = (word & 0x7) as u8;
        let imm6 = sign_extend_i8((word & 0x3F) as u8, 6);
        let imm9 = word & 0x1FF;
        let offset9 = sign_extend_i16(imm9, 9);

        Some(match op {
            Bl16Opcode::Alu => Self::Alu {
                rd,
                rs1,
                rs2,
                func: Bl16AluFunc::from_bits(func),
            },
            Bl16Opcode::Addi => Self::Addi { rd, rs1, imm6 },
            Bl16Opcode::Lui => Self::Lui { rd, imm9 },
            Bl16Opcode::Load => Self::Load { rd, rs1, imm6 },
            Bl16Opcode::Store => Self::Store {
                rs2: rd,
                rs1,
                imm6,
            },
            Bl16Opcode::Branch => {
                let Some(cond) = Bl16BranchCond::from_bits(rd) else {
                    return None;
                };
                Self::Branch { cond, offset9 }
            }
            Bl16Opcode::Jal => Self::Jal { rd, offset9 },
            Bl16Opcode::Jalr => Self::Jalr { rd, rs1, imm6 },
            Bl16Opcode::In => Self::In { rd, rs1, imm6 },
            Bl16Opcode::Out => Self::Out {
                rs2: rd,
                rs1,
                imm6,
            },
            Bl16Opcode::Halt => Self::Halt,
            Bl16Opcode::Custom(slot) => Self::Custom {
                slot,
                payload: word & 0x0FFF,
            },
        })
    }
}

const fn sign_extend_i8(raw: u8, bits: u8) -> i8 {
    let shift = 8 - bits;
    ((raw << shift) as i8) >> shift
}

const fn sign_extend_i16(raw: u16, bits: u8) -> i16 {
    let shift = 16 - bits;
    ((raw << shift) as i16) >> shift
}

/// Entry in a player-defined Custom ISA Table (Tier 4.06 Custom ISA Lab).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomIsaEntry {
    pub mnemonic: String,
    pub opcode_slot: u8,
    pub format: String,
    pub description: String,
}

/// Player-customizable opcode extension table for `BL-16` (`0xB..=0xF`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CustomIsaTable {
    pub entries: Vec<CustomIsaEntry>,
}

// ---------------------------------------------------------------------------
// BitPIO 9-Instruction Deterministic Pin-Timing ISA (Tier 6 Protocol ASIC)
// ---------------------------------------------------------------------------

/// `JMP` condition selector for `BitPIO`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BitPioJmpCond {
    Always = 0,
    XZero = 1,
    XDecNonZero = 2,
    YZero = 3,
    YDecNonZero = 4,
    XNotEqY = 5,
    PinHigh = 6,
    OsrNotEmpty = 7,
}

/// `WAIT` event source for `BitPIO`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BitPioWaitSrc {
    Gpio = 0,
    Pin = 1,
    Irq = 2,
}

/// `IN` bit-shift source for `BitPIO`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BitPioInSrc {
    Pins = 0,
    X = 1,
    Y = 2,
    Null = 3,
    Isr = 6,
    Osr = 7,
}

/// `OUT` bit-shift destination for `BitPIO`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BitPioOutDst {
    Pins = 0,
    X = 1,
    Y = 2,
    Null = 3,
    PinDirs = 4,
    Pc = 5,
    Isr = 6,
    Exec = 7,
}

/// `MOV` destination register for `BitPIO`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BitPioMovDst {
    Pins = 0,
    X = 1,
    Y = 2,
    Exec = 4,
    Pc = 5,
    Isr = 6,
    Osr = 7,
}

/// `MOV` source register for `BitPIO`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BitPioMovSrc {
    Pins = 0,
    X = 1,
    Y = 2,
    Null = 3,
    Status = 5,
    Isr = 6,
    Osr = 7,
}

/// Optional unary transform applied by `BitPIO` `MOV`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BitPioMovOp {
    None = 0,
    Invert = 1,
    BitReverse = 2,
}

/// `SET` destination for `BitPIO`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BitPioSetDst {
    Pins = 0,
    X = 1,
    Y = 2,
    PinDirs = 4,
}

/// The 9 core operations of the `BitPIO` deterministic pin-timing protocol ISA
/// (RP2040 PIO / TI PRU inspired).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BitPioOp {
    Jmp {
        cond: BitPioJmpCond,
        target: u8,
    },
    Wait {
        polarity: bool,
        src: BitPioWaitSrc,
        index: u8,
    },
    In {
        src: BitPioInSrc,
        bit_count: u8,
    },
    Out {
        dst: BitPioOutDst,
        bit_count: u8,
    },
    Push {
        if_full: bool,
        block: bool,
    },
    Pull {
        if_empty: bool,
        block: bool,
    },
    Mov {
        dst: BitPioMovDst,
        op: BitPioMovOp,
        src: BitPioMovSrc,
    },
    Irq {
        clear: bool,
        wait: bool,
        index: u8,
    },
    Set {
        dst: BitPioSetDst,
        value: u8,
    },
}

/// A single 16-bit `BitPIO` instruction with deterministic inline `[delay]` and optional `.side()`
/// simultaneous pin update.
///
/// Encoding layout (16 bits, RP2040-PIO-compatible):
/// - `[15:13]` primary opcode (`0..=7`, with `Push`/`Pull` sharing opcode `4` via bit `[7]`)
/// - `[12:8]` 5-bit shared `side_set | delay` field
/// - `[7:0]` instruction-specific operands
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BitPioInstruction {
    pub op: BitPioOp,
    /// Extra stall cycles (`0..=31`, reduced when `side_set_bits > 0`).
    pub delay: u8,
    /// Optional simultaneous side-set pin value (`.side(val)`).
    pub side_set: Option<u8>,
}

impl BitPioInstruction {
    pub const fn new(op: BitPioOp) -> Self {
        Self {
            op,
            delay: 0,
            side_set: None,
        }
    }

    pub const fn with_delay(mut self, delay: u8) -> Self {
        self.delay = delay;
        self
    }

    pub const fn with_side_set(mut self, val: u8) -> Self {
        self.side_set = Some(val);
        self
    }

    /// Encode this `BitPIO` instruction into a 16-bit word given the program's configured
    /// `side_set_bits` (`0..=5`) and optional side-set enable flag (`side_set_opt`).
    pub fn encode(&self, side_set_bits: u8, side_set_opt: bool) -> Result<u16, String> {
        let reserved = side_set_bits + u8::from(side_set_opt);
        if reserved > 5 {
            return Err(format!(
                "side_set bits ({side_set_bits}) + optional bit exceeds 5-bit delay/side-set field"
            ));
        }
        let delay_bits = 5 - reserved;
        let max_delay = (1u8 << delay_bits) - 1;
        if self.delay > max_delay {
            return Err(format!(
                "delay [{}] exceeds maximum [{max_delay}] for {side_set_bits} side-set bits",
                self.delay
            ));
        }

        let mut ds_field: u8 = self.delay & max_delay;
        if let Some(val) = self.side_set {
            let max_side = (1u8 << side_set_bits).saturating_sub(1);
            if val > max_side {
                return Err(format!(
                    "side-set value {val} exceeds {side_set_bits}-bit limit ({max_side})"
                ));
            }
            ds_field |= val << delay_bits;
            if side_set_opt {
                ds_field |= 1 << 4;
            }
        } else if side_set_bits > 0 && !side_set_opt {
            return Err("side-set value is required when side_set_opt is false".into());
        }

        let (opcode, low8): (u16, u16) = match self.op {
            BitPioOp::Jmp { cond, target } => (0, (((cond as u16) & 0x7) << 5) | ((target as u16) & 0x1F)),
            BitPioOp::Wait {
                polarity,
                src,
                index,
            } => (
                1,
                ((u16::from(polarity)) << 7) | (((src as u16) & 0x3) << 5) | ((index as u16) & 0x1F),
            ),
            BitPioOp::In { src, bit_count } => {
                (2, (((src as u16) & 0x7) << 5) | ((bit_count as u16) & 0x1F))
            }
            BitPioOp::Out { dst, bit_count } => {
                (3, (((dst as u16) & 0x7) << 5) | ((bit_count as u16) & 0x1F))
            }
            BitPioOp::Push { if_full, block } => (
                4,
                ((u16::from(if_full)) << 6) | ((u16::from(block)) << 5),
            ),
            BitPioOp::Pull { if_empty, block } => (
                4,
                (1 << 7) | ((u16::from(if_empty)) << 6) | ((u16::from(block)) << 5),
            ),
            BitPioOp::Mov { dst, op, src } => (
                5,
                (((dst as u16) & 0x7) << 5) | (((op as u16) & 0x3) << 3) | ((src as u16) & 0x7),
            ),
            BitPioOp::Irq { clear, wait, index } => (
                6,
                ((u16::from(clear)) << 6) | ((u16::from(wait)) << 5) | ((index as u16) & 0x1F),
            ),
            BitPioOp::Set { dst, value } => {
                (7, (((dst as u16) & 0x7) << 5) | ((value as u16) & 0x1F))
            }
        };

        Ok((opcode << 13) | (((ds_field as u16) & 0x1F) << 8) | low8)
    }
}

/// Complete assembled `BitPIO` protocol firmware image ready to load into ASIC instruction RAM.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct BitPioProgram {
    pub name: String,
    pub side_set_bits: u8,
    pub side_set_opt: bool,
    pub wrap_target: u8,
    pub wrap: u8,
    pub instructions: Vec<BitPioInstruction>,
    pub words: Vec<u16>,
}

/// Target ISA for an [`AssembledProgram`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProgramTarget {
    Bl16,
    BitPio,
}

/// Mapping between an instruction address (`pc`) and its source file line/column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceMapEntry {
    pub pc: u16,
    pub line: usize,
    pub col: usize,
    pub source_text: String,
}

/// Complete output of assembling `BL-16`, `BitPIO`, or compiling Tiny-C → IR → ASM.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssembledProgram {
    pub target: ProgramTarget,
    pub words: Vec<u16>,
    pub source_map: Vec<SourceMapEntry>,
    pub symbols: BTreeMap<String, u16>,
    /// Optional intermediate representation listing (populated by the Tiny-C compiler).
    pub ir_listing: Option<String>,
    /// Optional generated assembly listing (populated by the Tiny-C compiler).
    pub asm_listing: Option<String>,
    pub diagnostics: Vec<Diagnostic>,
}

impl AssembledProgram {
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|d| d.is_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bl16_encode_decode_roundtrip() {
        let samples = [
            Bl16Instruction::Alu {
                rd: 3,
                rs1: 1,
                rs2: 2,
                func: Bl16AluFunc::Add,
            },
            Bl16Instruction::Addi {
                rd: 6,
                rs1: 6,
                imm6: -4,
            },
            Bl16Instruction::Branch {
                cond: Bl16BranchCond::Ne,
                offset9: -12,
            },
            Bl16Instruction::Jal {
                rd: 7,
                offset9: 42,
            },
            Bl16Instruction::Lui { rd: 4, imm9: 0x1AB },
            Bl16Instruction::Halt,
        ];
        for instr in samples {
            let word = instr.encode();
            assert_eq!(Bl16Instruction::decode(word), Some(instr));
        }
    }

    #[test]
    fn bitpio_instruction_encoding_with_side_set_and_delay() {
        // `out pins, 1 side 1 [3]` with 1 side-set bit (mandatory) -> delay_bits = 4
        let instr = BitPioInstruction::new(BitPioOp::Out {
            dst: BitPioOutDst::Pins,
            bit_count: 1,
        })
        .with_side_set(1)
        .with_delay(3);

        let word = instr.encode(1, false).expect("valid BitPIO encoding");
        assert_eq!((word >> 13) & 0x7, 3); // OUT opcode
        assert_eq!((word >> 12) & 0x1, 1); // side-set = 1
        assert_eq!((word >> 8) & 0xF, 3);  // delay = 3
        assert_eq!(word & 0x1F, 1);        // bit_count = 1

        // Overflowing delay for 1 side-set bit (> 15) must error cleanly
        let bad = instr.with_delay(20);
        assert!(bad.encode(1, false).is_err());
    }
}
