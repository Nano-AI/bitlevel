//! Two-pass `BL-16` 16-bit Load/Store RISC Assembler and Disassembler with full
//! `CustomIsaTable` (Tier 4 Custom ISA Lab) and opcode-remapping support.
#![allow(clippy::result_large_err)]

use bitlevel_core::{
    AssembledProgram, Bl16AluFunc, Bl16BranchCond, Bl16Instruction, Bl16Opcode, CustomIsaEntry,
    CustomIsaTable, Diagnostic, ProgramTarget, SourceKind, SourceMapEntry, Span,
};
use std::collections::BTreeMap;

/// Full 4-bit primary opcode remap table allowing players in Tier 4 Custom ISA Lab
/// to reassign any `BL-16` primary opcode nibble (`0x0..=0xF`) while assembling & disassembling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpcodeRemap {
    to_nibble: [u8; 16],
    from_nibble: [u8; 16],
}

impl Default for OpcodeRemap {
    fn default() -> Self {
        Self::identity()
    }
}

impl OpcodeRemap {
    /// Identity mapping matching canonical `Bl16Opcode::to_nibble`.
    pub const fn identity() -> Self {
        Self {
            to_nibble: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
            from_nibble: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
        }
    }

    /// Construct a custom opcode remap by swapping or reassigning canonical opcodes to new nibbles.
    /// Returns `Err` if the mapping is not bijective across `0x0..=0xF`.
    pub fn from_pairs(overrides: &[(Bl16Opcode, u8)]) -> Result<Self, String> {
        let mut map = Self::identity();
        for &(op, new_nib) in overrides {
            if new_nib > 0xF {
                return Err(format!("opcode nibble 0x{new_nib:X} exceeds 4-bit limit 0xF"));
            }
            let canon = op.to_nibble() as usize;
            let old_nib = map.to_nibble[canon];
            if old_nib == new_nib {
                continue;
            }
            // Swap so the table remains a valid bijection
            let other_canon = map.from_nibble[new_nib as usize] as usize;
            map.to_nibble[canon] = new_nib;
            map.to_nibble[other_canon] = old_nib;
            map.from_nibble[new_nib as usize] = canon as u8;
            map.from_nibble[old_nib as usize] = other_canon as u8;
        }
        Ok(map)
    }

    /// Map a canonical 16-bit BL-16 word into the remapped opcode encoding.
    pub const fn encode_word(&self, canonical_word: u16) -> u16 {
        let canon_op = ((canonical_word >> 12) & 0xF) as usize;
        let mapped_op = self.to_nibble[canon_op] as u16;
        (mapped_op << 12) | (canonical_word & 0x0FFF)
    }

    /// Map a remapped 16-bit BL-16 word back into canonical opcode encoding for decoding.
    pub const fn decode_word(&self, remapped_word: u16) -> u16 {
        let mapped_op = ((remapped_word >> 12) & 0xF) as usize;
        let canon_op = self.from_nibble[mapped_op] as u16;
        (canon_op << 12) | (remapped_word & 0x0FFF)
    }

    /// Query the remapped 4-bit nibble for a canonical opcode.
    pub const fn nibble_for(&self, op: Bl16Opcode) -> u8 {
        self.to_nibble[op.to_nibble() as usize]
    }
}

/// Assemble `BL-16` assembly source using the canonical ISA encoding.
pub fn assemble_bl16(source: &str) -> AssembledProgram {
    assemble_bl16_with_isa(source, &CustomIsaTable::default())
}

/// Assemble `BL-16` assembly source with a player-defined [`CustomIsaTable`].
pub fn assemble_bl16_with_isa(source: &str, custom_isa: &CustomIsaTable) -> AssembledProgram {
    assemble_bl16_full(source, custom_isa, &OpcodeRemap::identity())
}

/// Assemble `BL-16` assembly source with both a [`CustomIsaTable`] and a primary [`OpcodeRemap`].
pub fn assemble_bl16_full(
    source: &str,
    custom_isa: &CustomIsaTable,
    remap: &OpcodeRemap,
) -> AssembledProgram {
    let custom_by_mnemonic = index_custom_isa(custom_isa);

    let mut constants: BTreeMap<String, i64> = BTreeMap::new();
    let mut labels: BTreeMap<String, u16> = BTreeMap::new();
    let mut items: Vec<Pass1Item> = Vec::new();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let mut pc: u32 = 0;

    // -----------------------------------------------------------------------
    // Pass 1: `.equ` constants, labels, directives, and instruction word sizing
    // -----------------------------------------------------------------------
    for (idx, raw_line) in source.lines().enumerate() {
        let line_no = idx + 1;
        let stripped = strip_comment_respecting_quotes(raw_line);
        let trimmed = stripped.trim();
        if trimmed.is_empty() {
            continue;
        }
        let leading_col = raw_line.len().saturating_sub(raw_line.trim_start().len()) + 1;
        let span = Span::point(line_no, leading_col);

        let mut rest = trimmed;
        while let Some((label, tail)) = split_leading_label(rest) {
            if labels.contains_key(label) {
                diagnostics.push(
                    Diagnostic::error(
                        SourceKind::Assembly,
                        "ASM-E001",
                        format!("Duplicate label `{label}`"),
                    )
                    .with_span(span)
                    .with_hint("Every label in a BL-16 program must have a unique name."),
                );
            } else if pc > u16::MAX as u32 {
                diagnostics.push(
                    Diagnostic::error(
                        SourceKind::Assembly,
                        "ASM-E002",
                        "Program address exceeds 16-bit address space (65536 words)",
                    )
                    .with_span(span),
                );
            } else {
                labels.insert(label.to_string(), pc as u16);
            }
            rest = tail.trim();
            if rest.is_empty() {
                break;
            }
        }
        if rest.is_empty() {
            continue;
        }

        // Directives
        if rest.starts_with('.') {
            let mut split = rest.splitn(2, char::is_whitespace);
            let dir = split.next().unwrap_or("").to_ascii_lowercase();
            let args = split.next().unwrap_or("").trim();

            match dir.as_str() {
                ".equ" | ".set" | ".const" => {
                    match parse_equ_directive(args, &constants) {
                        Ok((name, val)) => {
                            constants.insert(name, val);
                        }
                        Err(msg) => {
                            diagnostics.push(
                                Diagnostic::error(SourceKind::Assembly, "ASM-E003", msg)
                                    .with_span(span)
                                    .with_hint("Example: `.equ PORT_LED, 0x10`"),
                            );
                        }
                    }
                }
                ".org" => match eval_expr(args, &constants, &labels) {
                    Ok(target) if (0..=u16::MAX as i64).contains(&target) => {
                        let target_u32 = target as u32;
                        if target_u32 < pc {
                            diagnostics.push(
                                Diagnostic::error(
                                    SourceKind::Assembly,
                                    "ASM-E004",
                                    format!(
                                        "`.org 0x{target_u32:04X}` moves backwards from current PC 0x{pc:04X}"
                                    ),
                                )
                                .with_span(span),
                            );
                        } else {
                            let pad = (target_u32 - pc) as usize;
                            if pad > 0 {
                                items.push(Pass1Item {
                                    pc: pc as u16,
                                    word_count: pad,
                                    line: line_no,
                                    col: leading_col,
                                    source_text: raw_line.trim().to_string(),
                                    kind: ItemKind::ZeroPad(pad),
                                });
                                pc = target_u32;
                            }
                        }
                    }
                    _ => {
                        diagnostics.push(
                            Diagnostic::error(
                                SourceKind::Assembly,
                                "ASM-E004",
                                format!("Invalid `.org` address `{args}`"),
                            )
                            .with_span(span),
                        );
                    }
                },
                ".word" | ".dw" => {
                    let exprs = split_csv_respecting_quotes(args);
                    if exprs.is_empty() {
                        diagnostics.push(
                            Diagnostic::error(
                                SourceKind::Assembly,
                                "ASM-E005",
                                "`.word` requires at least one expression",
                            )
                            .with_span(span)
                            .with_hint("Example: `.word 0x1234, 42, my_label`"),
                        );
                        continue;
                    }
                    let count = exprs.len();
                    items.push(Pass1Item {
                        pc: pc as u16,
                        word_count: count,
                        line: line_no,
                        col: leading_col,
                        source_text: raw_line.trim().to_string(),
                        kind: ItemKind::DataWords(exprs),
                    });
                    pc += count as u32;
                }
                ".byte" | ".db" => {
                    let exprs = split_csv_respecting_quotes(args);
                    if exprs.is_empty() {
                        diagnostics.push(
                            Diagnostic::error(
                                SourceKind::Assembly,
                                "ASM-E006",
                                "`.byte` requires at least one byte expression",
                            )
                            .with_span(span)
                            .with_hint("Example: `.byte 0x48, 0x69, 0x00`"),
                        );
                        continue;
                    }
                    let word_count = exprs.len().div_ceil(2);
                    items.push(Pass1Item {
                        pc: pc as u16,
                        word_count,
                        line: line_no,
                        col: leading_col,
                        source_text: raw_line.trim().to_string(),
                        kind: ItemKind::DataBytes(exprs),
                    });
                    pc += word_count as u32;
                }
                ".ascii" | ".asciiz" | ".string" => {
                    let null_term = dir != ".ascii";
                    match parse_string_literal(args) {
                        Ok(mut bytes) => {
                            if null_term {
                                bytes.push(0);
                            }
                            let word_count = bytes.len().div_ceil(2);
                            items.push(Pass1Item {
                                pc: pc as u16,
                                word_count,
                                line: line_no,
                                col: leading_col,
                                source_text: raw_line.trim().to_string(),
                                kind: ItemKind::AsciiBytes(bytes),
                            });
                            pc += word_count as u32;
                        }
                        Err(msg) => {
                            diagnostics.push(
                                Diagnostic::error(SourceKind::Assembly, "ASM-E007", msg)
                                    .with_span(span)
                                    .with_hint(r#"Wrap string data in double quotes, e.g. `.ascii "HELLO"`."#),
                            );
                        }
                    }
                }
                ".space" | ".zero" => match eval_expr(args, &constants, &labels) {
                    Ok(n) if (0..=65536).contains(&n) => {
                        let count = n as usize;
                        items.push(Pass1Item {
                            pc: pc as u16,
                            word_count: count,
                            line: line_no,
                            col: leading_col,
                            source_text: raw_line.trim().to_string(),
                            kind: ItemKind::ZeroPad(count),
                        });
                        pc += count as u32;
                    }
                    _ => {
                        diagnostics.push(
                            Diagnostic::error(
                                SourceKind::Assembly,
                                "ASM-E008",
                                format!("Invalid `.space` word count `{args}`"),
                            )
                            .with_span(span),
                        );
                    }
                },
                ".text" | ".data" | ".global" | ".globl" => {
                    // Accepted standard assembly section/visibility hints (no-op in flat BL-16 RAM).
                }
                other => {
                    diagnostics.push(
                        Diagnostic::error(
                            SourceKind::Assembly,
                            "ASM-E009",
                            format!("Unknown BL-16 directive `{other}`"),
                        )
                        .with_span(span)
                        .with_hint(
                            "Supported directives: `.equ`, `.word`, `.byte`, `.ascii`, `.asciiz`, `.space`, `.org`.",
                        ),
                    );
                }
            }
            continue;
        }

        // Instruction or pseudo-instruction
        let mut split = rest.splitn(2, char::is_whitespace);
        let mnemonic = split.next().unwrap_or("").to_ascii_lowercase();
        let operands = split.next().unwrap_or("").trim().to_string();

        let word_count = estimate_instruction_words(&mnemonic, &operands, &constants);
        items.push(Pass1Item {
            pc: pc as u16,
            word_count,
            line: line_no,
            col: leading_col,
            source_text: raw_line.trim().to_string(),
            kind: ItemKind::Instruction { mnemonic, operands },
        });
        pc += word_count as u32;
    }

    // -----------------------------------------------------------------------
    // Pass 2: Resolve all symbols, encode instructions & data, build source map
    // -----------------------------------------------------------------------
    let mut words: Vec<u16> = Vec::with_capacity(pc as usize);
    let mut source_map: Vec<SourceMapEntry> = Vec::new();

    for item in &items {
        let span = Span::point(item.line, item.col);
        match &item.kind {
            ItemKind::ZeroPad(count) => {
                for i in 0..*count {
                    words.push(0);
                    if i == 0 {
                        source_map.push(SourceMapEntry {
                            pc: item.pc,
                            line: item.line,
                            col: item.col,
                            source_text: item.source_text.clone(),
                        });
                    }
                }
            }
            ItemKind::DataWords(exprs) => {
                for (i, expr) in exprs.iter().enumerate() {
                    match eval_expr(expr, &constants, &labels) {
                        Ok(val) => {
                            let w = (val & 0xFFFF) as u16;
                            words.push(w);
                            source_map.push(SourceMapEntry {
                                pc: item.pc.wrapping_add(i as u16),
                                line: item.line,
                                col: item.col,
                                source_text: item.source_text.clone(),
                            });
                        }
                        Err(msg) => {
                            diagnostics.push(
                                Diagnostic::error(
                                    SourceKind::Assembly,
                                    "ASM-E010",
                                    format!("Invalid `.word` expression `{expr}`: {msg}"),
                                )
                                .with_span(span),
                            );
                            words.push(0);
                        }
                    }
                }
            }
            ItemKind::DataBytes(exprs) => {
                let mut bytes = Vec::with_capacity(exprs.len());
                for expr in exprs {
                    match eval_expr(expr, &constants, &labels) {
                        Ok(val) if (-128..=255).contains(&val) => bytes.push((val & 0xFF) as u8),
                        Ok(val) => {
                            diagnostics.push(
                                Diagnostic::error(
                                    SourceKind::Assembly,
                                    "ASM-E011",
                                    format!("`.byte` value {val} out of 8-bit range (-128..=255)"),
                                )
                                .with_span(span),
                            );
                            bytes.push(0);
                        }
                        Err(msg) => {
                            diagnostics.push(
                                Diagnostic::error(
                                    SourceKind::Assembly,
                                    "ASM-E011",
                                    format!("Invalid `.byte` expression `{expr}`: {msg}"),
                                )
                                .with_span(span),
                            );
                            bytes.push(0);
                        }
                    }
                }
                emit_packed_bytes(&bytes, item, &mut words, &mut source_map);
            }
            ItemKind::AsciiBytes(bytes) => {
                emit_packed_bytes(bytes, item, &mut words, &mut source_map);
            }
            ItemKind::Instruction { mnemonic, operands } => {
                match assemble_instruction(
                    mnemonic,
                    operands,
                    item.pc,
                    item.word_count,
                    &constants,
                    &labels,
                    &custom_by_mnemonic,
                    span,
                ) {
                    Ok(instrs) => {
                        for (i, instr) in instrs.into_iter().enumerate() {
                            let canonical = instr.encode();
                            let encoded = remap.encode_word(canonical);
                            words.push(encoded);
                            source_map.push(SourceMapEntry {
                                pc: item.pc.wrapping_add(i as u16),
                                line: item.line,
                                col: item.col,
                                source_text: item.source_text.clone(),
                            });
                        }
                    }
                    Err(diag) => {
                        diagnostics.push(diag);
                        // Keep word count aligned so subsequent PCs stay accurate for error reporting
                        words.resize(words.len() + item.word_count, 0);
                    }
                }
            }
        }
    }

    let mut symbols: BTreeMap<String, u16> = labels.clone();
    for (k, &v) in &constants {
        if (0..=u16::MAX as i64).contains(&v) {
            symbols.entry(k.clone()).or_insert(v as u16);
        }
    }

    let asm_listing = if diagnostics.iter().any(|d| d.is_error()) {
        None
    } else {
        Some(disassemble_bl16_detailed(&words, &labels, custom_isa, remap))
    };

    AssembledProgram {
        target: ProgramTarget::Bl16,
        words,
        source_map,
        symbols,
        ir_listing: None,
        asm_listing,
        diagnostics,
    }
}

/// Disassemble canonical `BL-16` machine words into a human-readable listing.
pub fn disassemble_bl16(words: &[u16]) -> String {
    disassemble_bl16_with_isa(words, &CustomIsaTable::default())
}

/// Disassemble `BL-16` machine words using a [`CustomIsaTable`] to format custom opcodes.
pub fn disassemble_bl16_with_isa(words: &[u16], custom_isa: &CustomIsaTable) -> String {
    disassemble_bl16_detailed(words, &BTreeMap::new(), custom_isa, &OpcodeRemap::identity())
}

/// Disassemble `BL-16` machine words with labels, [`CustomIsaTable`], and [`OpcodeRemap`].
pub fn disassemble_bl16_detailed(
    words: &[u16],
    labels: &BTreeMap<String, u16>,
    custom_isa: &CustomIsaTable,
    remap: &OpcodeRemap,
) -> String {
    let mut pc_to_label: BTreeMap<u16, String> = BTreeMap::new();
    for (name, &addr) in labels {
        pc_to_label.entry(addr).or_insert_with(|| name.clone());
    }
    let custom_by_slot = index_custom_isa_by_slot(custom_isa);

    let mut out = String::new();
    for (idx, &raw_word) in words.iter().enumerate() {
        let pc = idx as u16;
        if let Some(lbl) = pc_to_label.get(&pc) {
            out.push_str(&format!("{lbl}:\n"));
        }
        let canonical = remap.decode_word(raw_word);
        let text = match Bl16Instruction::decode(canonical) {
            Some(instr) => format_bl16_instruction(instr, pc, &pc_to_label, &custom_by_slot),
            None => format!(".word 0x{raw_word:04X}"),
        };
        out.push_str(&format!("  0x{pc:04X}: 0x{raw_word:04X}  {text}\n"));
    }
    out
}

/// Format a single decoded [`Bl16Instruction`] as canonical `BL-16` assembly syntax.
pub fn format_bl16_instruction(
    instr: Bl16Instruction,
    pc: u16,
    pc_to_label: &BTreeMap<u16, String>,
    custom_by_slot: &BTreeMap<u8, &CustomIsaEntry>,
) -> String {
    match instr {
        Bl16Instruction::Alu { rd, rs1, rs2, func } => {
            let mnem = match func {
                Bl16AluFunc::Add => "add",
                Bl16AluFunc::Sub => "sub",
                Bl16AluFunc::And => "and",
                Bl16AluFunc::Or => "or",
                Bl16AluFunc::Xor => "xor",
                Bl16AluFunc::Shl => "shl",
                Bl16AluFunc::Shr => "shr",
                Bl16AluFunc::Slt => "slt",
            };
            format!("{mnem} r{rd}, r{rs1}, r{rs2}")
        }
        Bl16Instruction::Addi { rd, rs1, imm6 } => format!("addi r{rd}, r{rs1}, {imm6}"),
        Bl16Instruction::Lui { rd, imm9 } => format!("lui r{rd}, 0x{imm9:X}"),
        Bl16Instruction::Load { rd, rs1, imm6 } => format!("load r{rd}, {imm6}(r{rs1})"),
        Bl16Instruction::Store { rs2, rs1, imm6 } => format!("store r{rs2}, {imm6}(r{rs1})"),
        Bl16Instruction::Branch { cond, offset9 } => {
            let mnem = match cond {
                Bl16BranchCond::Eq => "beq",
                Bl16BranchCond::Ne => "bne",
                Bl16BranchCond::Lt => "blt",
                Bl16BranchCond::Ge => "bge",
                Bl16BranchCond::Ltu => "bltu",
                Bl16BranchCond::Geu => "bgeu",
            };
            let target_pc = pc.wrapping_add(offset9 as u16);
            if let Some(lbl) = pc_to_label.get(&target_pc) {
                format!("{mnem} {lbl}")
            } else {
                format!("{mnem} {offset9}")
            }
        }
        Bl16Instruction::Jal { rd, offset9 } => {
            let target_pc = pc.wrapping_add(offset9 as u16);
            if let Some(lbl) = pc_to_label.get(&target_pc) {
                format!("jal r{rd}, {lbl}")
            } else {
                format!("jal r{rd}, {offset9}")
            }
        }
        Bl16Instruction::Jalr { rd, rs1, imm6 } => format!("jalr r{rd}, {imm6}(r{rs1})"),
        Bl16Instruction::In { rd, rs1, imm6 } => format!("in r{rd}, {imm6}(r{rs1})"),
        Bl16Instruction::Out { rs2, rs1, imm6 } => format!("out r{rs2}, {imm6}(r{rs1})"),
        Bl16Instruction::Halt => String::from("halt"),
        Bl16Instruction::Custom { slot, payload } => {
            if let Some(entry) = custom_by_slot.get(&slot) {
                format_custom_instruction(entry, payload)
            } else {
                format!("custom {slot}, 0x{payload:03X}")
            }
        }
    }
}

/// Disassemble a single 16-bit word back to assembly text (convenience helper for UI & tests).
pub fn disassemble_bl16_word(word: u16) -> String {
    match Bl16Instruction::decode(word) {
        Some(instr) => format_bl16_instruction(instr, 0, &BTreeMap::new(), &BTreeMap::new()),
        None => format!(".word 0x{word:04X}"),
    }
}

/// Build a 1-based `source_line -> first_pc` lookup map from an [`AssembledProgram`].
pub fn line_to_pc(program: &AssembledProgram) -> BTreeMap<usize, u16> {
    let mut map = BTreeMap::new();
    for entry in &program.source_map {
        map.entry(entry.line).or_insert(entry.pc);
    }
    map
}

/// Build a `pc -> source_line` lookup map from an [`AssembledProgram`].
pub fn pc_to_line(program: &AssembledProgram) -> BTreeMap<u16, usize> {
    let mut map = BTreeMap::new();
    for entry in &program.source_map {
        map.entry(entry.pc).or_insert(entry.line);
    }
    map
}

/// Default Tier 4 Custom ISA extension table matching `Bl16Cpu` slots `0..=4` (`0xB..=0xF`).
pub fn default_custom_isa_table() -> CustomIsaTable {
    CustomIsaTable {
        entries: vec![
            CustomIsaEntry {
                mnemonic: "mul".into(),
                opcode_slot: 0,
                format: "rd, rs1, rs2".into(),
                description: "16-bit unsigned/low multiply: rd = rs1 * rs2".into(),
            },
            CustomIsaEntry {
                mnemonic: "popcnt".into(),
                opcode_slot: 1,
                format: "rd, rs1, rs2".into(),
                description: "Population count: rd = popcount(rs1)".into(),
            },
            CustomIsaEntry {
                mnemonic: "bitrev".into(),
                opcode_slot: 2,
                format: "rd, rs1, rs2".into(),
                description: "16-bit bit-reversal: rd = bitrev16(rs1)".into(),
            },
            CustomIsaEntry {
                mnemonic: "ror".into(),
                opcode_slot: 3,
                format: "rd, rs1, rs2".into(),
                description: "Rotate right: rd = rs1.rotate_right(rs2 & 15)".into(),
            },
            CustomIsaEntry {
                mnemonic: "mac".into(),
                opcode_slot: 4,
                format: "rd, rs1, rs2".into(),
                description: "Multiply-accumulate: rd = rd + rs1 * rs2".into(),
            },
        ],
    }
}

// ---------------------------------------------------------------------------
// Internal assembler representation & helpers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Pass1Item {
    pc: u16,
    word_count: usize,
    line: usize,
    col: usize,
    source_text: String,
    kind: ItemKind,
}

#[derive(Debug, Clone)]
enum ItemKind {
    ZeroPad(usize),
    DataWords(Vec<String>),
    DataBytes(Vec<String>),
    AsciiBytes(Vec<u8>),
    Instruction { mnemonic: String, operands: String },
}

fn emit_packed_bytes(
    bytes: &[u8],
    item: &Pass1Item,
    words: &mut Vec<u16>,
    source_map: &mut Vec<SourceMapEntry>,
) {
    for (idx, chunk) in bytes.chunks(2).enumerate() {
        let lo = chunk[0] as u16;
        let hi = chunk.get(1).copied().unwrap_or(0) as u16;
        words.push(lo | (hi << 8));
        source_map.push(SourceMapEntry {
            pc: item.pc.wrapping_add(idx as u16),
            line: item.line,
            col: item.col,
            source_text: item.source_text.clone(),
        });
    }
}

fn estimate_instruction_words(
    mnemonic: &str,
    operands: &str,
    constants: &BTreeMap<String, i64>,
) -> usize {
    match mnemonic {
        "push" | "pop" => 2,
        "li" => {
            // If the immediate is already evaluable as a constant, size it tightly.
            let parts = split_csv_respecting_quotes(operands);
            if parts.len() == 2
                && let Ok(val) = eval_expr(&parts[1], constants, &BTreeMap::new())
            {
                return expand_li_instructions(0, val as u16).len();
            }
            // Forward label or unresolved expression: reserve 4 words (worst-case 16-bit load).
            4
        }
        _ => 1,
    }
}

/// Decompose any 16-bit value into `lui` (`imm9 << 7`) + signed `addi` (`-32..=31`) instructions.
pub(crate) fn expand_li_instructions(rd: u8, val: u16) -> Vec<Bl16Instruction> {
    let signed = val as i16;
    if (-32..=31).contains(&signed) {
        return vec![Bl16Instruction::Addi {
            rd,
            rs1: 0,
            imm6: signed as i8,
        }];
    }

    let mut hi = (val >> 7) & 0x1FF;
    let mut rem = (val & 0x7F) as i16;
    if rem > 63 {
        hi = (hi + 1) & 0x1FF;
        rem -= 128; // -64..=-1
    }

    let mut out = vec![Bl16Instruction::Lui { rd, imm9: hi }];
    while rem != 0 {
        let step = rem.clamp(-32, 31) as i8;
        out.push(Bl16Instruction::Addi {
            rd,
            rs1: rd,
            imm6: step,
        });
        rem -= step as i16;
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn assemble_instruction(
    mnemonic: &str,
    operands: &str,
    pc: u16,
    reserved_words: usize,
    constants: &BTreeMap<String, i64>,
    labels: &BTreeMap<String, u16>,
    custom_by_mnemonic: &BTreeMap<String, &CustomIsaEntry>,
    span: Span,
) -> Result<Vec<Bl16Instruction>, Diagnostic> {
    // Check CustomIsaTable first so Tier 4 Custom ISA Lab players can define custom instructions
    // or override mnemonics into slots 0xB..=0xF immediately!
    if let Some(entry) = custom_by_mnemonic.get(mnemonic) {
        let instr = assemble_custom_entry(entry, operands, constants, labels, span)?;
        return Ok(vec![instr]);
    }

    let ops = split_csv_respecting_quotes(operands);

    match mnemonic {
        // R-Type ALU
        "add" | "sub" | "and" | "or" | "xor" | "shl" | "sll" | "shr" | "srl" | "slt" => {
            if ops.len() != 3 {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E020",
                    format!("`{mnemonic}` expects 3 register operands: `{mnemonic} rd, rs1, rs2`"),
                )
                .with_span(span));
            }
            let rd = parse_reg(&ops[0], span)?;
            let rs1 = parse_reg(&ops[1], span)?;
            let rs2 = parse_reg(&ops[2], span)?;
            let func = match mnemonic {
                "add" => Bl16AluFunc::Add,
                "sub" => Bl16AluFunc::Sub,
                "and" => Bl16AluFunc::And,
                "or" => Bl16AluFunc::Or,
                "xor" => Bl16AluFunc::Xor,
                "shl" | "sll" => Bl16AluFunc::Shl,
                "shr" | "srl" => Bl16AluFunc::Shr,
                _ => Bl16AluFunc::Slt,
            };
            Ok(vec![Bl16Instruction::Alu { rd, rs1, rs2, func }])
        }

        // I-Type ADDI
        "addi" => {
            if ops.len() != 3 {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E021",
                    "`addi` expects 3 operands: `addi rd, rs1, imm6`",
                )
                .with_span(span));
            }
            let rd = parse_reg(&ops[0], span)?;
            let rs1 = parse_reg(&ops[1], span)?;
            let imm6 = parse_imm6(&ops[2], constants, labels, span)?;
            Ok(vec![Bl16Instruction::Addi { rd, rs1, imm6 }])
        }

        // LUI
        "lui" => {
            if ops.len() != 2 {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E022",
                    "`lui` expects 2 operands: `lui rd, imm9`",
                )
                .with_span(span));
            }
            let rd = parse_reg(&ops[0], span)?;
            let val = eval_expr(&ops[1], constants, labels).map_err(|msg| {
                Diagnostic::error(SourceKind::Assembly, "ASM-E023", msg).with_span(span)
            })?;
            if !(0..=511).contains(&val) {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E023",
                    format!("`lui` immediate {val} out of 9-bit range 0..=511"),
                )
                .with_span(span)
                .with_hint(
                    "`lui` takes a 9-bit unsigned immediate (0..=0x1FF). Use `li rd, value` to load any 16-bit value.",
                ));
            }
            Ok(vec![Bl16Instruction::Lui {
                rd,
                imm9: val as u16,
            }])
        }

        // LOAD / STORE
        "load" | "lw" | "ld" => {
            let (rd, rs1, imm6) = parse_mem_operands(&ops, mnemonic, constants, labels, span)?;
            Ok(vec![Bl16Instruction::Load { rd, rs1, imm6 }])
        }
        "store" | "sw" | "st" => {
            let (rs2, rs1, imm6) = parse_mem_operands(&ops, mnemonic, constants, labels, span)?;
            Ok(vec![Bl16Instruction::Store { rs2, rs1, imm6 }])
        }

        // IN / OUT
        "in" => {
            let (rd, rs1, imm6) = parse_io_operands(&ops, "in", constants, labels, span)?;
            Ok(vec![Bl16Instruction::In { rd, rs1, imm6 }])
        }
        "out" => {
            let (rs2, rs1, imm6) = parse_io_operands(&ops, "out", constants, labels, span)?;
            Ok(vec![Bl16Instruction::Out { rs2, rs1, imm6 }])
        }

        // Branches
        "beq" | "bz" | "bne" | "bnz" | "blt" | "bge" | "bltu" | "bgeu" => {
            if ops.len() != 1 {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E024",
                    format!("`{mnemonic}` expects 1 target operand: `{mnemonic} <label|offset9>`"),
                )
                .with_span(span)
                .with_hint("Use `cmp rs1, rs2` (or `sub r0, rs1, rs2`) before branching on flags."));
            }
            let cond = match mnemonic {
                "beq" | "bz" => Bl16BranchCond::Eq,
                "bne" | "bnz" => Bl16BranchCond::Ne,
                "blt" => Bl16BranchCond::Lt,
                "bge" => Bl16BranchCond::Ge,
                "bltu" => Bl16BranchCond::Ltu,
                _ => Bl16BranchCond::Geu,
            };
            let offset9 = parse_branch_offset(&ops[0], pc, constants, labels, span)?;
            Ok(vec![Bl16Instruction::Branch { cond, offset9 }])
        }

        // JAL
        "jal" => {
            let (rd, target_expr) = match ops.len() {
                1 => (7u8, ops[0].as_str()),
                2 => (parse_reg(&ops[0], span)?, ops[1].as_str()),
                _ => {
                    return Err(Diagnostic::error(
                        SourceKind::Assembly,
                        "ASM-E025",
                        "`jal` expects `jal <target>` or `jal rd, <target>`",
                    )
                    .with_span(span));
                }
            };
            let offset9 = parse_branch_offset(target_expr, pc, constants, labels, span)?;
            Ok(vec![Bl16Instruction::Jal { rd, offset9 }])
        }

        // JALR
        "jalr" => {
            let (rd, rs1, imm6) = match ops.len() {
                1 => (7u8, parse_reg(&ops[0], span)?, 0i8),
                2 => {
                    let rd = parse_reg(&ops[0], span)?;
                    if ops[1].contains('(') {
                        let (rs1, imm6) = parse_base_disp(&ops[1], constants, labels, span)?;
                        (rd, rs1, imm6)
                    } else {
                        (rd, parse_reg(&ops[1], span)?, 0i8)
                    }
                }
                3 => (
                    parse_reg(&ops[0], span)?,
                    parse_reg(&ops[1], span)?,
                    parse_imm6(&ops[2], constants, labels, span)?,
                ),
                _ => {
                    return Err(Diagnostic::error(
                        SourceKind::Assembly,
                        "ASM-E026",
                        "`jalr` expects `jalr rd, rs1, imm6` or `jalr rd, imm6(rs1)`",
                    )
                    .with_span(span));
                }
            };
            Ok(vec![Bl16Instruction::Jalr { rd, rs1, imm6 }])
        }

        // HALT
        "halt" | "hlt" => {
            if !ops.is_empty() {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E027",
                    "`halt` takes no operands",
                )
                .with_span(span));
            }
            Ok(vec![Bl16Instruction::Halt])
        }

        // Raw custom instruction: `custom <slot>, <payload12>`
        "custom" => {
            if ops.len() != 2 {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E028",
                    "`custom` expects `custom <slot 0..=4>, <payload12>`",
                )
                .with_span(span));
            }
            let raw_slot = eval_expr(&ops[0], constants, labels).map_err(|msg| {
                Diagnostic::error(SourceKind::Assembly, "ASM-E028", msg).with_span(span)
            })?;
            let slot = normalize_custom_slot(raw_slot, span)?;
            let payload = eval_expr(&ops[1], constants, labels).map_err(|msg| {
                Diagnostic::error(SourceKind::Assembly, "ASM-E028", msg).with_span(span)
            })?;
            if !(0..=0x0FFF).contains(&payload) {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E028",
                    format!("`custom` payload 0x{payload:X} out of 12-bit range 0x000..=0xFFF"),
                )
                .with_span(span));
            }
            Ok(vec![Bl16Instruction::Custom {
                slot,
                payload: payload as u16,
            }])
        }

        // Standard Pseudo-Instructions
        "nop" => Ok(vec![Bl16Instruction::Addi {
            rd: 0,
            rs1: 0,
            imm6: 0,
        }]),
        "mov" | "mv" => {
            if ops.len() != 2 {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E029",
                    "`mov` expects 2 register operands: `mov rd, rs`",
                )
                .with_span(span));
            }
            let rd = parse_reg(&ops[0], span)?;
            let rs1 = parse_reg(&ops[1], span)?;
            Ok(vec![Bl16Instruction::Addi { rd, rs1, imm6: 0 }])
        }
        "neg" => {
            if ops.len() != 2 {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E029",
                    "`neg` expects 2 register operands: `neg rd, rs`",
                )
                .with_span(span));
            }
            let rd = parse_reg(&ops[0], span)?;
            let rs2 = parse_reg(&ops[1], span)?;
            Ok(vec![Bl16Instruction::Alu {
                rd,
                rs1: 0,
                rs2,
                func: Bl16AluFunc::Sub,
            }])
        }
        "cmp" => {
            if ops.len() != 2 {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E029",
                    "`cmp` expects 2 register operands: `cmp rs1, rs2`",
                )
                .with_span(span));
            }
            let rs1 = parse_reg(&ops[0], span)?;
            let rs2 = parse_reg(&ops[1], span)?;
            Ok(vec![Bl16Instruction::Alu {
                rd: 0,
                rs1,
                rs2,
                func: Bl16AluFunc::Sub,
            }])
        }
        "jmp" | "j" => {
            if ops.len() != 1 {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E029",
                    "`jmp` expects 1 target operand: `jmp <label|offset9>`",
                )
                .with_span(span));
            }
            let offset9 = parse_branch_offset(&ops[0], pc, constants, labels, span)?;
            Ok(vec![Bl16Instruction::Jal { rd: 0, offset9 }])
        }
        "call" => {
            if ops.len() != 1 {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E029",
                    "`call` expects 1 target operand: `call <label>`",
                )
                .with_span(span));
            }
            let offset9 = parse_branch_offset(&ops[0], pc, constants, labels, span)?;
            Ok(vec![Bl16Instruction::Jal { rd: 7, offset9 }])
        }
        "ret" => {
            if !ops.is_empty() {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E029",
                    "`ret` takes no operands",
                )
                .with_span(span));
            }
            Ok(vec![Bl16Instruction::Jalr {
                rd: 0,
                rs1: 7,
                imm6: 0,
            }])
        }
        "push" => {
            if ops.len() != 1 {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E029",
                    "`push` expects 1 register operand: `push rs`",
                )
                .with_span(span));
            }
            let rs2 = parse_reg(&ops[0], span)?;
            Ok(vec![
                Bl16Instruction::Addi {
                    rd: 6,
                    rs1: 6,
                    imm6: -2,
                },
                Bl16Instruction::Store {
                    rs2,
                    rs1: 6,
                    imm6: 0,
                },
            ])
        }
        "pop" => {
            if ops.len() != 1 {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E029",
                    "`pop` expects 1 register operand: `pop rd`",
                )
                .with_span(span));
            }
            let rd = parse_reg(&ops[0], span)?;
            Ok(vec![
                Bl16Instruction::Load {
                    rd,
                    rs1: 6,
                    imm6: 0,
                },
                Bl16Instruction::Addi {
                    rd: 6,
                    rs1: 6,
                    imm6: 2,
                },
            ])
        }
        "li" => {
            if ops.len() != 2 {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E029",
                    "`li` expects 2 operands: `li rd, <imm16|label>`",
                )
                .with_span(span));
            }
            let rd = parse_reg(&ops[0], span)?;
            let val = eval_expr(&ops[1], constants, labels).map_err(|msg| {
                Diagnostic::error(SourceKind::Assembly, "ASM-E030", msg).with_span(span)
            })?;
            let mut instrs = expand_li_instructions(rd, (val & 0xFFFF) as u16);
            while instrs.len() < reserved_words {
                instrs.push(Bl16Instruction::Addi {
                    rd: 0,
                    rs1: 0,
                    imm6: 0,
                });
            }
            Ok(instrs)
        }

        other => Err(Diagnostic::error(
            SourceKind::Assembly,
            "ASM-E031",
            format!("Unknown BL-16 instruction `{other}`"),
        )
        .with_span(span)
        .with_hint(
            "Valid instructions: `add`, `sub`, `and`, `or`, `xor`, `shl`, `shr`, `slt`, `addi`, `lui`, `load`, `store`, `beq`/`bne`/`blt`/`bge`/`bltu`/`bgeu`, `jal`, `jalr`, `in`, `out`, `halt`, or custom ISA mnemonics.",
        )),
    }
}

fn index_custom_isa(table: &CustomIsaTable) -> BTreeMap<String, &CustomIsaEntry> {
    let mut map = BTreeMap::new();
    for entry in &table.entries {
        map.insert(entry.mnemonic.to_ascii_lowercase(), entry);
    }
    map
}

fn index_custom_isa_by_slot(table: &CustomIsaTable) -> BTreeMap<u8, &CustomIsaEntry> {
    let mut map = BTreeMap::new();
    for entry in &table.entries {
        let slot = if entry.opcode_slot >= 0xB && entry.opcode_slot <= 0xF {
            entry.opcode_slot - 0xB
        } else {
            entry.opcode_slot % 5
        };
        map.entry(slot).or_insert(entry);
    }
    map
}

fn normalize_custom_slot(raw: i64, span: Span) -> Result<u8, Diagnostic> {
    if (0..=4).contains(&raw) {
        Ok(raw as u8)
    } else if (0xB..=0xF).contains(&raw) {
        Ok((raw - 0xB) as u8)
    } else {
        Err(Diagnostic::error(
            SourceKind::Assembly,
            "ASM-E032",
            format!("Custom opcode slot {raw} out of range (expected 0..=4 or 0xB..=0xF)"),
        )
        .with_span(span)
        .with_hint("BL-16 reserves 5 custom opcode slots: 0..=4 (machine nibbles 0xB..=0xF)."))
    }
}

fn assemble_custom_entry(
    entry: &CustomIsaEntry,
    operands: &str,
    constants: &BTreeMap<String, i64>,
    labels: &BTreeMap<String, u16>,
    span: Span,
) -> Result<Bl16Instruction, Diagnostic> {
    let slot = normalize_custom_slot(entry.opcode_slot as i64, span)?;
    let ops = split_csv_respecting_quotes(operands);
    let fmt_norm = entry.format.trim().to_ascii_lowercase().replace(' ', "");

    let payload: u16 = match fmt_norm.as_str() {
        "" | "none" => {
            if !ops.is_empty() {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E033",
                    format!("Custom instruction `{}` takes no operands", entry.mnemonic),
                )
                .with_span(span));
            }
            0
        }
        "r" | "r-type" | "rd,rs1,rs2" => {
            if ops.len() < 3 || ops.len() > 4 {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E033",
                    format!(
                        "Custom instruction `{}` expects `{} rd, rs1, rs2`",
                        entry.mnemonic, entry.mnemonic
                    ),
                )
                .with_span(span));
            }
            let rd = parse_reg(&ops[0], span)? as u16;
            let rs1 = parse_reg(&ops[1], span)? as u16;
            let rs2 = parse_reg(&ops[2], span)? as u16;
            let func3 = if let Some(f) = ops.get(3) {
                (eval_expr(f, constants, labels).map_err(|m| {
                    Diagnostic::error(SourceKind::Assembly, "ASM-E033", m).with_span(span)
                })? & 0x7) as u16
            } else {
                0
            };
            (rd << 9) | (rs1 << 6) | (rs2 << 3) | func3
        }
        "r2" | "rd,rs1" => {
            if ops.len() != 2 {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E033",
                    format!(
                        "Custom instruction `{}` expects `{} rd, rs1`",
                        entry.mnemonic, entry.mnemonic
                    ),
                )
                .with_span(span));
            }
            let rd = parse_reg(&ops[0], span)? as u16;
            let rs1 = parse_reg(&ops[1], span)? as u16;
            (rd << 9) | (rs1 << 6)
        }
        "i" | "i-type" | "rd,rs1,imm6" => {
            if ops.len() != 3 {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E033",
                    format!(
                        "Custom instruction `{}` expects `{} rd, rs1, imm6`",
                        entry.mnemonic, entry.mnemonic
                    ),
                )
                .with_span(span));
            }
            let rd = parse_reg(&ops[0], span)? as u16;
            let rs1 = parse_reg(&ops[1], span)? as u16;
            let imm6 = parse_imm6(&ops[2], constants, labels, span)?;
            (rd << 9) | (rs1 << 6) | ((imm6 as u16) & 0x3F)
        }
        "j" | "u" | "rd,imm9" => {
            if ops.len() != 2 {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E033",
                    format!(
                        "Custom instruction `{}` expects `{} rd, imm9`",
                        entry.mnemonic, entry.mnemonic
                    ),
                )
                .with_span(span));
            }
            let rd = parse_reg(&ops[0], span)? as u16;
            let imm = eval_expr(&ops[1], constants, labels).map_err(|m| {
                Diagnostic::error(SourceKind::Assembly, "ASM-E033", m).with_span(span)
            })?;
            if !(-256..=511).contains(&imm) {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E033",
                    format!("9-bit immediate {imm} out of range"),
                )
                .with_span(span));
            }
            (rd << 9) | ((imm as u16) & 0x1FF)
        }
        _ => {
            // Raw 12-bit payload (`RAW` / `imm12`)
            if ops.len() != 1 {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E033",
                    format!(
                        "Custom instruction `{}` expects a 12-bit payload operand",
                        entry.mnemonic
                    ),
                )
                .with_span(span));
            }
            let val = eval_expr(&ops[0], constants, labels).map_err(|m| {
                Diagnostic::error(SourceKind::Assembly, "ASM-E033", m).with_span(span)
            })?;
            if !(0..=0x0FFF).contains(&val) {
                return Err(Diagnostic::error(
                    SourceKind::Assembly,
                    "ASM-E033",
                    format!("Custom payload 0x{val:X} out of 12-bit range 0x000..=0xFFF"),
                )
                .with_span(span));
            }
            val as u16
        }
    };

    Ok(Bl16Instruction::Custom { slot, payload })
}

fn format_custom_instruction(entry: &CustomIsaEntry, payload: u16) -> String {
    let mnem = entry.mnemonic.to_ascii_lowercase();
    let fmt_norm = entry.format.trim().to_ascii_lowercase().replace(' ', "");
    let rd = (payload >> 9) & 0x7;
    let rs1 = (payload >> 6) & 0x7;
    let rs2 = (payload >> 3) & 0x7;
    let imm6 = (((payload & 0x3F) as u8) << 2) as i8 >> 2;
    let imm9 = payload & 0x1FF;

    match fmt_norm.as_str() {
        "" | "none" => mnem,
        "r" | "r-type" | "rd,rs1,rs2" => format!("{mnem} r{rd}, r{rs1}, r{rs2}"),
        "r2" | "rd,rs1" => format!("{mnem} r{rd}, r{rs1}"),
        "i" | "i-type" | "rd,rs1,imm6" => format!("{mnem} r{rd}, r{rs1}, {imm6}"),
        "j" | "u" | "rd,imm9" => format!("{mnem} r{rd}, 0x{imm9:X}"),
        _ => format!("{mnem} 0x{payload:03X}"),
    }
}

fn parse_reg(tok: &str, span: Span) -> Result<u8, Diagnostic> {
    let lower = tok.trim().to_ascii_lowercase();
    match lower.as_str() {
        "r0" | "zero" => Ok(0),
        "r1" | "a0" | "v0" => Ok(1),
        "r2" | "a1" => Ok(2),
        "r3" | "a2" => Ok(3),
        "r4" | "t0" => Ok(4),
        "r5" | "t1" | "fp" => Ok(5),
        "r6" | "sp" => Ok(6),
        "r7" | "ra" | "lr" => Ok(7),
        _ => Err(Diagnostic::error(
            SourceKind::Assembly,
            "ASM-E040",
            format!("Invalid BL-16 register `{tok}`"),
        )
        .with_span(span)
        .with_hint(
            "BL-16 has 8 registers: `r0`..`r7` (aliases: `zero`, `a0`..`a2`, `t0`, `t1`/`fp`, `sp`, `ra`).",
        )),
    }
}

fn parse_imm6(
    expr: &str,
    constants: &BTreeMap<String, i64>,
    labels: &BTreeMap<String, u16>,
    span: Span,
) -> Result<i8, Diagnostic> {
    let val = eval_expr(expr, constants, labels)
        .map_err(|msg| Diagnostic::error(SourceKind::Assembly, "ASM-E041", msg).with_span(span))?;
    if !(-32..=31).contains(&val) {
        return Err(Diagnostic::error(
            SourceKind::Assembly,
            "ASM-E042",
            format!("Immediate `{val}` out of 6-bit signed range (-32..=31)"),
        )
        .with_span(span)
        .with_hint(
            "I-Type `imm6` fits -32..=31. For larger constants, load into a register with `li` or `lui` + `addi`.",
        ));
    }
    Ok(val as i8)
}

fn parse_branch_offset(
    expr: &str,
    pc: u16,
    constants: &BTreeMap<String, i64>,
    labels: &BTreeMap<String, u16>,
    span: Span,
) -> Result<i16, Diagnostic> {
    let trimmed = expr.trim();
    let offset = if let Some(&target_pc) = labels.get(trimmed) {
        target_pc as i64 - pc as i64
    } else {
        eval_expr(trimmed, constants, labels).map_err(|msg| {
            Diagnostic::error(
                SourceKind::Assembly,
                "ASM-E043",
                format!("Unresolved branch/jump target `{trimmed}`: {msg}"),
            )
            .with_span(span)
            .with_hint("Define the target label (`name:`) or provide a signed 9-bit PC-relative offset (-256..=255).")
        })?
    };
    if !(-256..=255).contains(&offset) {
        return Err(Diagnostic::error(
            SourceKind::Assembly,
            "ASM-E044",
            format!("Branch/jump offset {offset} out of 9-bit signed range (-256..=255)"),
        )
        .with_span(span)
        .with_hint("For targets farther than 255 words away, load the address with `li` and jump with `jalr`."));
    }
    Ok(offset as i16)
}

fn parse_mem_operands(
    ops: &[String],
    mnem: &str,
    constants: &BTreeMap<String, i64>,
    labels: &BTreeMap<String, u16>,
    span: Span,
) -> Result<(u8, u8, i8), Diagnostic> {
    match ops.len() {
        2 => {
            let reg = parse_reg(&ops[0], span)?;
            let (rs1, imm6) = parse_base_disp(&ops[1], constants, labels, span)?;
            Ok((reg, rs1, imm6))
        }
        3 => {
            let reg = parse_reg(&ops[0], span)?;
            let rs1 = parse_reg(&ops[1], span)?;
            let imm6 = parse_imm6(&ops[2], constants, labels, span)?;
            Ok((reg, rs1, imm6))
        }
        _ => Err(Diagnostic::error(
            SourceKind::Assembly,
            "ASM-E045",
            format!("`{mnem}` expects `{mnem} r, imm6(base)` or `{mnem} r, base, imm6`"),
        )
        .with_span(span)),
    }
}

fn parse_io_operands(
    ops: &[String],
    mnem: &str,
    constants: &BTreeMap<String, i64>,
    labels: &BTreeMap<String, u16>,
    span: Span,
) -> Result<(u8, u8, i8), Diagnostic> {
    match ops.len() {
        2 => {
            let reg = parse_reg(&ops[0], span)?;
            if ops[1].contains('(') {
                let (rs1, imm6) = parse_base_disp(&ops[1], constants, labels, span)?;
                Ok((reg, rs1, imm6))
            } else {
                let imm6 = parse_imm6(&ops[1], constants, labels, span)?;
                Ok((reg, 0, imm6))
            }
        }
        3 => {
            let reg = parse_reg(&ops[0], span)?;
            let rs1 = parse_reg(&ops[1], span)?;
            let imm6 = parse_imm6(&ops[2], constants, labels, span)?;
            Ok((reg, rs1, imm6))
        }
        _ => Err(Diagnostic::error(
            SourceKind::Assembly,
            "ASM-E046",
            format!("`{mnem}` expects `{mnem} r, port` or `{mnem} r, imm6(base)`"),
        )
        .with_span(span)),
    }
}

fn parse_base_disp(
    operand: &str,
    constants: &BTreeMap<String, i64>,
    labels: &BTreeMap<String, u16>,
    span: Span,
) -> Result<(u8, i8), Diagnostic> {
    let trimmed = operand.trim();
    let Some(open) = trimmed.find('(') else {
        return Err(Diagnostic::error(
            SourceKind::Assembly,
            "ASM-E047",
            format!("Expected memory operand `imm6(rs1)`, found `{trimmed}`"),
        )
        .with_span(span)
        .with_hint("Example: `load r1, 0(r6)` or `store r2, -2(r5)`"));
    };
    if !trimmed.ends_with(')') {
        return Err(Diagnostic::error(
            SourceKind::Assembly,
            "ASM-E047",
            format!("Missing closing `)` in memory operand `{trimmed}`"),
        )
        .with_span(span));
    }
    let disp_str = trimmed[..open].trim();
    let base_str = trimmed[open + 1..trimmed.len() - 1].trim();
    let rs1 = parse_reg(base_str, span)?;
    let imm6 = if disp_str.is_empty() {
        0
    } else {
        parse_imm6(disp_str, constants, labels, span)?
    };
    Ok((rs1, imm6))
}

fn parse_equ_directive(
    args: &str,
    constants: &BTreeMap<String, i64>,
) -> Result<(String, i64), String> {
    let (name, expr) = if let Some((a, b)) = args.split_once(',') {
        (a.trim(), b.trim())
    } else {
        let mut split = args.splitn(2, char::is_whitespace);
        (
            split.next().unwrap_or("").trim(),
            split.next().unwrap_or("").trim(),
        )
    };
    if !is_valid_ident(name) || expr.is_empty() {
        return Err("Invalid `.equ` directive; expected `.equ NAME, <value>`".into());
    }
    let val = eval_expr(expr, constants, &BTreeMap::new())?;
    Ok((name.to_string(), val))
}

fn strip_comment_respecting_quotes(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_double = false;
    let mut in_single = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if (in_double || in_single) && b == b'\\' {
            i += 2;
            continue;
        }
        if b == b'"' && !in_single {
            in_double = !in_double;
        } else if b == b'\'' && !in_double {
            in_single = !in_single;
        } else if !in_double
            && !in_single
            && (b == b';' || (b == b'/' && bytes.get(i + 1) == Some(&b'/')))
        {
            return &line[..i];
        }
        i += 1;
    }
    line
}

fn split_leading_label(s: &str) -> Option<(&str, &str)> {
    let bytes = s.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b':' {
            let candidate = s[..i].trim();
            if is_valid_ident(candidate) {
                return Some((candidate, &s[i + 1..]));
            }
            return None;
        }
        if b.is_ascii_whitespace() || b == b',' || b == b'"' || b == b'\'' {
            return None;
        }
    }
    None
}

fn is_valid_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn split_csv_respecting_quotes(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_double = false;
    let mut in_single = false;
    let mut depth = 0usize;
    let mut chars = s.chars().peekable();

    while let Some(c) = chars.next() {
        if (in_double || in_single) && c == '\\' {
            cur.push(c);
            if let Some(esc) = chars.next() {
                cur.push(esc);
            }
            continue;
        }
        if c == '"' && !in_single {
            in_double = !in_double;
            cur.push(c);
        } else if c == '\'' && !in_double {
            in_single = !in_single;
            cur.push(c);
        } else if !in_double && !in_single {
            match c {
                '(' => {
                    depth += 1;
                    cur.push(c);
                }
                ')' => {
                    depth = depth.saturating_sub(1);
                    cur.push(c);
                }
                ',' if depth == 0 => {
                    let trimmed = cur.trim();
                    if !trimmed.is_empty() {
                        out.push(trimmed.to_string());
                    }
                    cur.clear();
                }
                _ => cur.push(c),
            }
        } else {
            cur.push(c);
        }
    }
    let trimmed = cur.trim();
    if !trimmed.is_empty() {
        out.push(trimmed.to_string());
    }
    out
}

fn parse_string_literal(raw: &str) -> Result<Vec<u8>, String> {
    let s = raw.trim();
    if !(s.starts_with('"') && s.ends_with('"') && s.len() >= 2) {
        return Err(format!("Expected double-quoted string literal, found `{s}`"));
    }
    let inner = &s[1..s.len() - 1];
    let mut bytes = Vec::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => bytes.push(b'\n'),
                Some('r') => bytes.push(b'\r'),
                Some('t') => bytes.push(b'\t'),
                Some('0') => bytes.push(0),
                Some('\\') => bytes.push(b'\\'),
                Some('"') => bytes.push(b'"'),
                Some(other) => return Err(format!("Unsupported escape sequence `\\{other}`")),
                None => return Err("Unterminated escape sequence in string literal".into()),
            }
        } else {
            bytes.extend_from_slice(c.to_string().as_bytes());
        }
    }
    Ok(bytes)
}

/// Evaluate constant expressions supporting `+`, `-`, `*`, `&`, `|`, `^`, `<<`, `>>`,
/// parentheses, char literals, hex (`0x`), bin (`0b`), decimal, `.equ` constants, and labels.
fn eval_expr(
    expr: &str,
    constants: &BTreeMap<String, i64>,
    labels: &BTreeMap<String, u16>,
) -> Result<i64, String> {
    let tokens = lex_expr(expr)?;
    let mut parser = ExprParser {
        tokens: &tokens,
        pos: 0,
        constants,
        labels,
    };
    let val = parser.parse_bitor()?;
    if parser.pos != parser.tokens.len() {
        return Err(format!("unexpected trailing token in `{expr}`"));
    }
    Ok(val)
}

#[derive(Debug, Clone)]
enum ExprTok {
    Num(i64),
    Ident(String),
    Plus,
    Minus,
    Star,
    Amp,
    Pipe,
    Caret,
    Tilde,
    Shl,
    Shr,
    LParen,
    RParen,
}

fn lex_expr(expr: &str) -> Result<Vec<ExprTok>, String> {
    let mut out = Vec::new();
    let bytes = expr.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        match b {
            b'+' => {
                out.push(ExprTok::Plus);
                i += 1;
            }
            b'-' => {
                out.push(ExprTok::Minus);
                i += 1;
            }
            b'*' => {
                out.push(ExprTok::Star);
                i += 1;
            }
            b'&' => {
                out.push(ExprTok::Amp);
                i += 1;
            }
            b'|' => {
                out.push(ExprTok::Pipe);
                i += 1;
            }
            b'^' => {
                out.push(ExprTok::Caret);
                i += 1;
            }
            b'~' => {
                out.push(ExprTok::Tilde);
                i += 1;
            }
            b'(' => {
                out.push(ExprTok::LParen);
                i += 1;
            }
            b')' => {
                out.push(ExprTok::RParen);
                i += 1;
            }
            b'<' if bytes.get(i + 1) == Some(&b'<') => {
                out.push(ExprTok::Shl);
                i += 2;
            }
            b'>' if bytes.get(i + 1) == Some(&b'>') => {
                out.push(ExprTok::Shr);
                i += 2;
            }
            b'\'' => {
                i += 1;
                if i >= bytes.len() {
                    return Err("unterminated character literal".into());
                }
                let ch_val = if bytes[i] == b'\\' {
                    i += 1;
                    let esc = *bytes
                        .get(i)
                        .ok_or_else(|| "unterminated escape in char literal".to_string())?;
                    i += 1;
                    match esc {
                        b'n' => b'\n',
                        b'r' => b'\r',
                        b't' => b'\t',
                        b'0' => 0,
                        b'\\' => b'\\',
                        b'\'' => b'\'',
                        other => return Err(format!("invalid char escape `\\{}`", other as char)),
                    }
                } else {
                    let c = bytes[i];
                    i += 1;
                    c
                };
                if bytes.get(i) != Some(&b'\'') {
                    return Err("expected closing `'` for character literal".into());
                }
                i += 1;
                out.push(ExprTok::Num(ch_val as i64));
            }
            b'0'..=b'9' => {
                let start = i;
                while i < bytes.len()
                    && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_')
                {
                    i += 1;
                }
                let raw = &expr[start..i];
                let clean: String = raw.chars().filter(|&c| c != '_').collect();
                let num = if let Some(hex) = clean
                    .strip_prefix("0x")
                    .or_else(|| clean.strip_prefix("0X"))
                {
                    i64::from_str_radix(hex, 16)
                        .map_err(|_| format!("invalid hex literal `{raw}`"))?
                } else if let Some(bin) = clean
                    .strip_prefix("0b")
                    .or_else(|| clean.strip_prefix("0B"))
                {
                    i64::from_str_radix(bin, 2)
                        .map_err(|_| format!("invalid binary literal `{raw}`"))?
                } else {
                    clean
                        .parse::<i64>()
                        .map_err(|_| format!("invalid decimal literal `{raw}`"))?
                };
                out.push(ExprTok::Num(num));
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let start = i;
                while i < bytes.len()
                    && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_')
                {
                    i += 1;
                }
                out.push(ExprTok::Ident(expr[start..i].to_string()));
            }
            other => {
                return Err(format!(
                    "unexpected character `{}` in expression `{expr}`",
                    other as char
                ));
            }
        }
    }
    Ok(out)
}

struct ExprParser<'a> {
    tokens: &'a [ExprTok],
    pos: usize,
    constants: &'a BTreeMap<String, i64>,
    labels: &'a BTreeMap<String, u16>,
}

impl<'a> ExprParser<'a> {
    fn peek(&self) -> Option<&ExprTok> {
        self.tokens.get(self.pos)
    }

    fn parse_bitor(&mut self) -> Result<i64, String> {
        let mut lhs = self.parse_bitxor()?;
        while matches!(self.peek(), Some(ExprTok::Pipe)) {
            self.pos += 1;
            lhs |= self.parse_bitxor()?;
        }
        Ok(lhs)
    }

    fn parse_bitxor(&mut self) -> Result<i64, String> {
        let mut lhs = self.parse_bitand()?;
        while matches!(self.peek(), Some(ExprTok::Caret)) {
            self.pos += 1;
            lhs ^= self.parse_bitand()?;
        }
        Ok(lhs)
    }

    fn parse_bitand(&mut self) -> Result<i64, String> {
        let mut lhs = self.parse_shift()?;
        while matches!(self.peek(), Some(ExprTok::Amp)) {
            self.pos += 1;
            lhs &= self.parse_shift()?;
        }
        Ok(lhs)
    }

    fn parse_shift(&mut self) -> Result<i64, String> {
        let mut lhs = self.parse_add()?;
        loop {
            match self.peek() {
                Some(ExprTok::Shl) => {
                    self.pos += 1;
                    let rhs = self.parse_add()?;
                    lhs = lhs.wrapping_shl(rhs as u32);
                }
                Some(ExprTok::Shr) => {
                    self.pos += 1;
                    let rhs = self.parse_add()?;
                    lhs = lhs.wrapping_shr(rhs as u32);
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    fn parse_add(&mut self) -> Result<i64, String> {
        let mut lhs = self.parse_mul()?;
        loop {
            match self.peek() {
                Some(ExprTok::Plus) => {
                    self.pos += 1;
                    lhs = lhs.wrapping_add(self.parse_mul()?);
                }
                Some(ExprTok::Minus) => {
                    self.pos += 1;
                    lhs = lhs.wrapping_sub(self.parse_mul()?);
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    fn parse_mul(&mut self) -> Result<i64, String> {
        let mut lhs = self.parse_unary()?;
        while matches!(self.peek(), Some(ExprTok::Star)) {
            self.pos += 1;
            lhs = lhs.wrapping_mul(self.parse_unary()?);
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<i64, String> {
        match self.peek() {
            Some(ExprTok::Plus) => {
                self.pos += 1;
                self.parse_unary()
            }
            Some(ExprTok::Minus) => {
                self.pos += 1;
                Ok(self.parse_unary()?.wrapping_neg())
            }
            Some(ExprTok::Tilde) => {
                self.pos += 1;
                Ok(!self.parse_unary()?)
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Result<i64, String> {
        match self.peek().cloned() {
            Some(ExprTok::Num(n)) => {
                self.pos += 1;
                Ok(n)
            }
            Some(ExprTok::Ident(name)) => {
                self.pos += 1;
                if let Some(&v) = self.constants.get(&name) {
                    Ok(v)
                } else if let Some(&addr) = self.labels.get(&name) {
                    Ok(addr as i64)
                } else {
                    Err(format!("undefined symbol `{name}`"))
                }
            }
            Some(ExprTok::LParen) => {
                self.pos += 1;
                let v = self.parse_bitor()?;
                if !matches!(self.peek(), Some(ExprTok::RParen)) {
                    return Err("missing closing `)` in expression".into());
                }
                self.pos += 1;
                Ok(v)
            }
            _ => Err("expected number, symbol, or `(` in expression".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bl16_two_pass_assembly_labels_directives_and_roundtrip() {
        let src = r#"
; Sum integers from 1..=N
.equ LIMIT, 10
.equ PORT_OUT, 0x04

main:
    addi r1, r0, 0      ; sum = 0
    addi r2, r0, 1      ; i = 1
    addi r3, r0, LIMIT  ; limit = 10
loop:
    add  r1, r1, r2
    addi r2, r2, 1
    cmp  r3, r2         ; flags = limit - i
    bge  loop           ; continue while limit >= i
    out  r1, PORT_OUT(r0)
    halt

data_tbl:
    .word 0x1234, main
    .byte 0x41, 0x42, 0x43
    .ascii "HI"
"#;

        let prog = assemble_bl16(src);
        assert!(!prog.has_errors(), "Diagnostics: {:?}", prog.diagnostics);
        assert_eq!(prog.target, ProgramTarget::Bl16);
        assert_eq!(prog.symbols.get("main"), Some(&0));
        assert_eq!(prog.symbols.get("loop"), Some(&3));
        assert_eq!(prog.symbols.get("LIMIT"), Some(&10));

        // Verify branch at PC 6 targets `loop` at PC 3 => offset9 = 3 - 6 = -3
        let branch_word = prog.words[6];
        assert_eq!(
            Bl16Instruction::decode(branch_word),
            Some(Bl16Instruction::Branch {
                cond: Bl16BranchCond::Ge,
                offset9: -3,
            })
        );

        // Verify data words & packed bytes/ascii
        let data_pc = *prog.symbols.get("data_tbl").unwrap() as usize;
        assert_eq!(prog.words[data_pc], 0x1234);
        assert_eq!(prog.words[data_pc + 1], 0x0000); // `main` = 0
        assert_eq!(prog.words[data_pc + 2], 0x4241); // 'A', 'B'
        assert_eq!(prog.words[data_pc + 3], 0x0043); // 'C', 0
        assert_eq!(prog.words[data_pc + 4], 0x4948); // "HI"

        // Disassemble the code portion and re-assemble: exact word-for-word roundtrip!
        let code_words = &prog.words[..data_pc];
        let mut disasm_src = String::new();
        for &w in code_words {
            disasm_src.push_str(&disassemble_bl16_word(w));
            disasm_src.push('\n');
        }
        let roundtrip = assemble_bl16(&disasm_src);
        assert!(
            !roundtrip.has_errors(),
            "Roundtrip diagnostics: {:?}",
            roundtrip.diagnostics
        );
        assert_eq!(roundtrip.words, code_words);
    }

    #[test]
    fn bl16_custom_isa_table_and_opcode_remap() {
        let custom_isa = CustomIsaTable {
            entries: vec![
                CustomIsaEntry {
                    mnemonic: "mul".into(),
                    opcode_slot: 0, // 0xB
                    format: "rd, rs1, rs2".into(),
                    description: "16-bit integer multiply".into(),
                },
                CustomIsaEntry {
                    mnemonic: "popcnt".into(),
                    opcode_slot: 1, // 0xC
                    format: "rd, rs1".into(),
                    description: "Population count".into(),
                },
            ],
        };

        let src = r#"
    mul r3, r1, r2
    popcnt r4, r3
    halt
"#;
        let prog = assemble_bl16_with_isa(src, &custom_isa);
        assert!(!prog.has_errors(), "{:?}", prog.diagnostics);
        assert_eq!(prog.words.len(), 3);
        assert_eq!((prog.words[0] >> 12) & 0xF, 0xB);
        assert_eq!((prog.words[1] >> 12) & 0xF, 0xC);

        let listing = disassemble_bl16_with_isa(&prog.words, &custom_isa);
        assert!(listing.contains("mul r3, r1, r2"));
        assert!(listing.contains("popcnt r4, r3"));

        // Verify primary opcode remapping (swap Addi <-> Load)
        let remap = OpcodeRemap::from_pairs(&[(Bl16Opcode::Addi, 0x3)]).unwrap();
        let remapped = assemble_bl16_full("addi r1, r0, 5\nload r2, 0(r1)\nhalt\n", &custom_isa, &remap);
        assert!(!remapped.has_errors());
        assert_eq!((remapped.words[0] >> 12) & 0xF, 0x3); // Addi remapped to 0x3
        assert_eq!((remapped.words[1] >> 12) & 0xF, 0x1); // Load swapped to 0x1
        let remapped_listing =
            disassemble_bl16_detailed(&remapped.words, &BTreeMap::new(), &custom_isa, &remap);
        assert!(remapped_listing.contains("addi r1, r0, 5"));
        assert!(remapped_listing.contains("load r2, 0(r1)"));
    }

    #[test]
    fn bl16_li_pseudo_covers_all_16bit_edge_cases() {
        // Test representative values across all boundary classes including 63, 64, 0xFFFF, 0x8000.
        for val in [0u16, 1, 31, 32, 62, 63, 64, 65, 127, 128, 0x1234, 0x7FFF, 0x8000, 0xFFFF] {
            let instrs = expand_li_instructions(1, val);
            let mut acc: u16 = 0;
            for instr in instrs {
                match instr {
                    Bl16Instruction::Lui { imm9, .. } => acc = imm9 << 7,
                    Bl16Instruction::Addi { rs1, imm6, .. } => {
                        let base = if rs1 == 0 { 0 } else { acc };
                        acc = base.wrapping_add(imm6 as i16 as u16);
                    }
                    other => panic!("unexpected instruction {other:?}"),
                }
            }
            assert_eq!(acc, val, "li expansion mismatch for 0x{val:04X}");
        }
    }

    #[test]
    fn bl16_all_opcodes_aliases_source_map_and_default_custom_isa() {
        let src = r#"
// Full instruction & register-alias coverage
.equ IO_PORT, 0x08
entry:
    add  a0, zero, a1
    sub  a2, a0, a1
    and  t0, a0, a1
    or   t1, a0, a1
    xor  r1, r2, r3
    shl  r1, r2, r3
    shr  r1, r2, r3
    slt  r1, r2, r3
    addi sp, sp, -4
    lui  r4, 0x1AB
    load r1, 2(sp)
    store r1, 0(sp)
    in   r2, IO_PORT(zero)
    out  r2, IO_PORT
    beq  target
    bne  target
    blt  target
    bge  target
    bltu target
    bgeu target
    jal  ra, target
    jalr zero, ra, 0
target:
    mul    r1, r2, r3
    popcnt r1, r2, r0
    bitrev r1, r2, r0
    ror    r1, r2, r3
    mac    r1, r2, r3
    halt
msg:
    .ascii "a;b//c"
"#;
        let isa = default_custom_isa_table();
        let prog = assemble_bl16_with_isa(src, &isa);
        assert!(!prog.has_errors(), "Diagnostics: {:?}", prog.diagnostics);

        let l2p = line_to_pc(&prog);
        let p2l = pc_to_line(&prog);
        assert!(!l2p.is_empty());
        assert_eq!(p2l.len(), prog.words.len());

        // Verify `.ascii "a;b//c"` did not truncate at `;` or `//`
        let msg_pc = *prog.symbols.get("msg").unwrap() as usize;
        assert_eq!(prog.words[msg_pc], u16::from_le_bytes(*b"a;"));
        assert_eq!(prog.words[msg_pc + 1], u16::from_le_bytes(*b"b/"));
        assert_eq!(prog.words[msg_pc + 2], u16::from_le_bytes(*b"/c"));

        // Verify custom ISA listing uses mnemonics
        let listing = prog.asm_listing.as_deref().unwrap();
        assert!(listing.contains("mul r1, r2, r3"));
        assert!(listing.contains("bitrev r1, r2, r0"));
        assert!(listing.contains("mac r1, r2, r3"));
    }

    #[test]
    fn bl16_error_diagnostics_have_spans_and_hints() {
        let bad = r#"
start:
    addi r1, r0, 100
    bogus r1, r2
    beq nonexistent_label
start:
    halt
"#;
        let prog = assemble_bl16(bad);
        assert!(prog.has_errors());
        assert!(prog.diagnostics.len() >= 4);
        assert!(prog.diagnostics.iter().all(|d| d.span.is_some()));
        assert!(prog.diagnostics.iter().any(|d| d.code == "ASM-E042" && d.hint.is_some()));
        assert!(prog.diagnostics.iter().any(|d| d.code == "ASM-E031" && d.hint.is_some()));
        assert!(prog.diagnostics.iter().any(|d| d.code == "ASM-E043" && d.hint.is_some()));
        assert!(prog.diagnostics.iter().any(|d| d.code == "ASM-E001"));
    }
}
