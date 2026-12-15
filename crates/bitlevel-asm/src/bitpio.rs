//! `BitPIO` 9-instruction deterministic cycle-exact pin-timing assembler, disassembler,
//! and verified reference protocol firmware library (RP2040 PIO / TI PRU inspired).
#![allow(clippy::result_large_err)]

use bitlevel_core::{
    AssembledProgram, BitPioInSrc, BitPioInstruction, BitPioJmpCond, BitPioMovDst, BitPioMovOp,
    BitPioMovSrc, BitPioOp, BitPioOutDst, BitPioProgram, BitPioSetDst, BitPioWaitSrc, Diagnostic,
    ProgramTarget, SourceKind, SourceMapEntry, Span,
};
use std::collections::BTreeMap;

/// Maximum number of 16-bit instructions in BitPIO instruction RAM (5-bit PC: `0..=31`).
pub const MAX_BITPIO_INSTRUCTIONS: usize = 32;

/// Combined result of assembling `BitPIO` source, providing both the structured [`BitPioProgram`]
/// (ready for the protocol ASIC engine) and the generic [`AssembledProgram`] (with source map,
/// symbol table, disassembly listing, and diagnostics).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BitPioAssembly {
    pub program: BitPioProgram,
    pub assembled: AssembledProgram,
}

impl BitPioAssembly {
    pub fn has_errors(&self) -> bool {
        self.assembled.has_errors()
    }
}

/// Assemble `BitPIO` source into an [`AssembledProgram`].
pub fn assemble_bitpio(source: &str) -> AssembledProgram {
    assemble_bitpio_detailed(source).assembled
}

/// Assemble `BitPIO` source into a [`BitPioProgram`], returning all diagnostics on error.
pub fn assemble_bitpio_program(source: &str) -> Result<BitPioProgram, Vec<Diagnostic>> {
    let result = assemble_bitpio_detailed(source);
    if result.has_errors() {
        Err(result.assembled.diagnostics)
    } else {
        Ok(result.program)
    }
}

/// Pending parsed instruction before pass-2 label/constant resolution.
#[derive(Debug, Clone)]
struct PendingInstr {
    pc: u8,
    line: usize,
    col: usize,
    source_text: String,
    mnemonic: String,
    operands_raw: String,
    side_expr: Option<String>,
    delay_expr: Option<String>,
}

/// Assemble `BitPIO` source with full structured program metadata, source map, symbols,
/// disassembly listing, and friendly diagnostics.
pub fn assemble_bitpio_detailed(source: &str) -> BitPioAssembly {
    let mut name = String::from("bitpio");
    let mut side_set_bits: u8 = 0;
    let mut side_set_opt = false;
    let mut side_set_declared = false;
    let mut wrap_target: Option<u8> = None;
    let mut wrap: Option<u8> = None;

    let mut defines: BTreeMap<String, i64> = BTreeMap::new();
    let mut labels: BTreeMap<String, u8> = BTreeMap::new();
    let mut pending: Vec<PendingInstr> = Vec::new();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();

    // -----------------------------------------------------------------------
    // Pass 1: Directives, `.define` constants, labels, and instruction layout
    // -----------------------------------------------------------------------
    for (idx, raw_line) in source.lines().enumerate() {
        let line_no = idx + 1;
        let stripped = strip_comment(raw_line);
        let trimmed = stripped.trim();
        if trimmed.is_empty() {
            continue;
        }

        let leading_col = raw_line.len().saturating_sub(raw_line.trim_start().len()) + 1;
        let mut rest = trimmed;

        // Handle optional `public` prefix on labels (RP2040 PIO convention)
        if let Some(after_pub) = strip_keyword_prefix(rest, "public")
            && let Some((label, tail)) = split_leading_label(after_pub)
        {
            register_label(
                label,
                pending.len(),
                line_no,
                leading_col,
                &mut labels,
                &mut diagnostics,
            );
            rest = tail.trim();
            if rest.is_empty() {
                continue;
            }
        }

        // Handle one or more labels on the line (`label: instr` or `label:`)
        while let Some((label, tail)) = split_leading_label(rest) {
            register_label(
                label,
                pending.len(),
                line_no,
                leading_col,
                &mut labels,
                &mut diagnostics,
            );
            rest = tail.trim();
            if rest.is_empty() {
                break;
            }
        }
        if rest.is_empty() {
            continue;
        }

        // Directives start with `.`
        if rest.starts_with('.') {
            parse_directive(
                rest,
                line_no,
                leading_col,
                pending.len(),
                &mut name,
                &mut side_set_bits,
                &mut side_set_opt,
                &mut side_set_declared,
                &mut wrap_target,
                &mut wrap,
                &mut defines,
                &mut diagnostics,
            );
            continue;
        }

        // Otherwise this line is an instruction.
        if pending.len() >= MAX_BITPIO_INSTRUCTIONS {
            diagnostics.push(
                Diagnostic::error(
                    SourceKind::BitPio,
                    "PIO-E001",
                    format!(
                        "Program exceeds maximum of {MAX_BITPIO_INSTRUCTIONS} BitPIO instructions"
                    ),
                )
                .with_span(Span::point(line_no, leading_col))
                .with_hint(
                    "BitPIO instruction RAM holds at most 32 instructions (5-bit PC). Use `.wrap`/`.wrap_target` and loops to stay within budget.",
                ),
            );
            continue;
        }

        match split_instruction_and_modifiers(rest) {
            Ok((mnemonic, operands_raw, side_expr, delay_expr)) => {
                pending.push(PendingInstr {
                    pc: pending.len() as u8,
                    line: line_no,
                    col: leading_col,
                    source_text: raw_line.trim().to_string(),
                    mnemonic: mnemonic.to_ascii_lowercase(),
                    operands_raw,
                    side_expr,
                    delay_expr,
                });
            }
            Err((code, msg, hint)) => {
                let mut diag = Diagnostic::error(SourceKind::BitPio, code, msg)
                    .with_span(Span::point(line_no, leading_col));
                if let Some(h) = hint {
                    diag = diag.with_hint(h);
                }
                diagnostics.push(diag);
            }
        }
    }

    // Finalize and validate wrap bounds
    let instr_count = pending.len();
    let final_wrap_target = wrap_target.unwrap_or(0);
    let final_wrap = match wrap {
        Some(w) => w,
        None => instr_count.saturating_sub(1) as u8,
    };

    if instr_count > 0 {
        if (final_wrap_target as usize) >= instr_count {
            diagnostics.push(
                Diagnostic::error(
                    SourceKind::BitPio,
                    "PIO-E002",
                    format!(
                        "`.wrap_target` ({final_wrap_target}) points past the last instruction ({})",
                        instr_count - 1
                    ),
                )
                .with_hint("Place `.wrap_target` before at least one instruction."),
            );
        }
        if (final_wrap as usize) >= instr_count {
            diagnostics.push(
                Diagnostic::error(
                    SourceKind::BitPio,
                    "PIO-E003",
                    format!(
                        "`.wrap` ({final_wrap}) points past the last instruction ({})",
                        instr_count - 1
                    ),
                )
                .with_hint("Place `.wrap` immediately after the final instruction of the loop."),
            );
        } else if final_wrap < final_wrap_target {
            diagnostics.push(
                Diagnostic::error(
                    SourceKind::BitPio,
                    "PIO-E004",
                    format!(
                        "`.wrap` ({final_wrap}) precedes `.wrap_target` ({final_wrap_target})"
                    ),
                )
                .with_hint("Place `.wrap_target` before `.wrap` in the program."),
            );
        }
    }

    // -----------------------------------------------------------------------
    // Pass 2: Resolve operands, labels, side-set & delay modifiers, encode
    // -----------------------------------------------------------------------
    let mut instructions: Vec<BitPioInstruction> = Vec::with_capacity(pending.len());
    let mut words: Vec<u16> = Vec::with_capacity(pending.len());
    let mut source_map: Vec<SourceMapEntry> = Vec::with_capacity(pending.len());

    let reserved = side_set_bits + u8::from(side_set_opt);
    let max_delay = if reserved <= 5 {
        (1u8 << (5 - reserved)) - 1
    } else {
        0
    };

    for item in &pending {
        let span = Span::point(item.line, item.col);

        let op = match parse_bitpio_op(
            &item.mnemonic,
            &item.operands_raw,
            &labels,
            &defines,
            span,
        ) {
            Ok(op) => op,
            Err(diag) => {
                diagnostics.push(diag);
                continue;
            }
        };

        // Resolve optional delay expression `[expr]`
        let delay = match &item.delay_expr {
            Some(expr) => match eval_const_expr(expr, &defines) {
                Ok(v) if (0..=31).contains(&v) => {
                    let d = v as u8;
                    if d > max_delay {
                        diagnostics.push(
                            Diagnostic::error(
                                SourceKind::BitPio,
                                "PIO-E020",
                                format!(
                                    "Delay [{d}] exceeds maximum [{max_delay}] available with `.side_set {side_set_bits}`{}",
                                    if side_set_opt { " opt" } else { "" }
                                ),
                            )
                            .with_span(span)
                            .with_hint(format!(
                                "The 5-bit delay/side-set field leaves {} delay bits (max [{max_delay}]). Split longer delays across an extra `nop`.",
                                5u8.saturating_sub(reserved)
                            )),
                        );
                        continue;
                    }
                    d
                }
                Ok(v) => {
                    diagnostics.push(
                        Diagnostic::error(
                            SourceKind::BitPio,
                            "PIO-E021",
                            format!("Delay [{v}] out of valid range 0..={max_delay}"),
                        )
                        .with_span(span)
                        .with_hint("Cycle delays must be non-negative and fit in the remaining delay bits."),
                    );
                    continue;
                }
                Err(msg) => {
                    diagnostics.push(
                        Diagnostic::error(
                            SourceKind::BitPio,
                            "PIO-E022",
                            format!("Invalid delay expression `[{expr}]`: {msg}"),
                        )
                        .with_span(span)
                        .with_hint("Use an integer literal or `.define` constant, e.g. `[7]` or `[T1 - 1]`."),
                    );
                    continue;
                }
            },
            None => 0,
        };

        // Resolve optional `side <expr>`
        let side_set = match &item.side_expr {
            Some(expr) => {
                if side_set_bits == 0 {
                    diagnostics.push(
                        Diagnostic::error(
                            SourceKind::BitPio,
                            "PIO-E023",
                            "`side` modifier used without declaring `.side_set <bits>`",
                        )
                        .with_span(span)
                        .with_hint("Add `.side_set 1` (or `.side_set 1 opt`) near the top of your program."),
                    );
                    continue;
                }
                match eval_const_expr(expr, &defines) {
                    Ok(v) => {
                        let max_side = (1i64 << side_set_bits) - 1;
                        if v < 0 || v > max_side {
                            diagnostics.push(
                                Diagnostic::error(
                                    SourceKind::BitPio,
                                    "PIO-E024",
                                    format!(
                                        "Side-set value `{v}` exceeds {side_set_bits}-bit range 0..={max_side}"
                                    ),
                                )
                                .with_span(span)
                                .with_hint(format!(
                                    "Use a value between 0 and {max_side}, or widen `.side_set`."
                                )),
                            );
                            continue;
                        }
                        Some(v as u8)
                    }
                    Err(msg) => {
                        diagnostics.push(
                            Diagnostic::error(
                                SourceKind::BitPio,
                                "PIO-E025",
                                format!("Invalid side-set value `{expr}`: {msg}"),
                            )
                            .with_span(span),
                        );
                        continue;
                    }
                }
            }
            None => {
                if side_set_bits > 0 && !side_set_opt {
                    diagnostics.push(
                        Diagnostic::error(
                            SourceKind::BitPio,
                            "PIO-E026",
                            format!(
                                "Missing required `side <val>` modifier (`.side_set {side_set_bits}` is non-optional)"
                            ),
                        )
                        .with_span(span)
                        .with_hint(format!(
                            "Append `side 0` / `side 1` to every instruction, or change the directive to `.side_set {side_set_bits} opt`."
                        )),
                    );
                    continue;
                }
                None
            }
        };

        let instr = BitPioInstruction {
            op,
            delay,
            side_set,
        };

        match instr.encode(side_set_bits, side_set_opt) {
            Ok(word) => {
                instructions.push(instr);
                words.push(word);
                source_map.push(SourceMapEntry {
                    pc: item.pc as u16,
                    line: item.line,
                    col: item.col,
                    source_text: item.source_text.clone(),
                });
            }
            Err(err) => {
                diagnostics.push(
                    Diagnostic::error(SourceKind::BitPio, "PIO-E027", err).with_span(span),
                );
            }
        }
    }

    let program = BitPioProgram {
        name,
        side_set_bits,
        side_set_opt,
        wrap_target: final_wrap_target,
        wrap: final_wrap,
        instructions,
        words: words.clone(),
    };

    let mut symbols: BTreeMap<String, u16> = BTreeMap::new();
    for (lbl, &pc) in &labels {
        symbols.insert(lbl.clone(), pc as u16);
    }
    for (k, &v) in &defines {
        if (0..=u16::MAX as i64).contains(&v) {
            symbols.entry(k.clone()).or_insert(v as u16);
        }
    }

    let listing = if diagnostics.iter().any(|d| d.is_error()) {
        None
    } else {
        Some(disassemble_bitpio_with_labels(&program, &labels))
    };

    let assembled = AssembledProgram {
        target: ProgramTarget::BitPio,
        words,
        source_map,
        symbols,
        ir_listing: None,
        asm_listing: listing,
        diagnostics,
    };

    BitPioAssembly { program, assembled }
}

/// Decode a single 16-bit `BitPIO` machine word back into a [`BitPioInstruction`].
pub fn decode_bitpio_word(
    word: u16,
    side_set_bits: u8,
    side_set_opt: bool,
) -> Option<BitPioInstruction> {
    let reserved = side_set_bits + u8::from(side_set_opt);
    if reserved > 5 {
        return None;
    }
    let delay_bits = 5 - reserved;
    let delay_mask = (1u8 << delay_bits) - 1;
    let ds_field = ((word >> 8) & 0x1F) as u8;
    let delay = ds_field & delay_mask;

    let side_set = if side_set_bits == 0 {
        None
    } else if side_set_opt {
        if (ds_field & (1 << 4)) != 0 {
            let side_mask = (1u8 << side_set_bits) - 1;
            Some((ds_field >> delay_bits) & side_mask)
        } else {
            None
        }
    } else {
        let side_mask = (1u8 << side_set_bits) - 1;
        Some((ds_field >> delay_bits) & side_mask)
    };

    let opcode = (word >> 13) & 0x7;
    let low8 = (word & 0xFF) as u8;
    let op = match opcode {
        0 => {
            let cond = match (low8 >> 5) & 0x7 {
                0 => BitPioJmpCond::Always,
                1 => BitPioJmpCond::XZero,
                2 => BitPioJmpCond::XDecNonZero,
                3 => BitPioJmpCond::YZero,
                4 => BitPioJmpCond::YDecNonZero,
                5 => BitPioJmpCond::XNotEqY,
                6 => BitPioJmpCond::PinHigh,
                _ => BitPioJmpCond::OsrNotEmpty,
            };
            BitPioOp::Jmp {
                cond,
                target: low8 & 0x1F,
            }
        }
        1 => {
            let polarity = ((low8 >> 7) & 0x1) != 0;
            let src = match (low8 >> 5) & 0x3 {
                0 => BitPioWaitSrc::Gpio,
                1 => BitPioWaitSrc::Pin,
                2 => BitPioWaitSrc::Irq,
                _ => return None,
            };
            BitPioOp::Wait {
                polarity,
                src,
                index: low8 & 0x1F,
            }
        }
        2 => {
            let src = match (low8 >> 5) & 0x7 {
                0 => BitPioInSrc::Pins,
                1 => BitPioInSrc::X,
                2 => BitPioInSrc::Y,
                3 => BitPioInSrc::Null,
                6 => BitPioInSrc::Isr,
                7 => BitPioInSrc::Osr,
                _ => return None,
            };
            BitPioOp::In {
                src,
                bit_count: low8 & 0x1F,
            }
        }
        3 => {
            let dst = match (low8 >> 5) & 0x7 {
                0 => BitPioOutDst::Pins,
                1 => BitPioOutDst::X,
                2 => BitPioOutDst::Y,
                3 => BitPioOutDst::Null,
                4 => BitPioOutDst::PinDirs,
                5 => BitPioOutDst::Pc,
                6 => BitPioOutDst::Isr,
                _ => BitPioOutDst::Exec,
            };
            BitPioOp::Out {
                dst,
                bit_count: low8 & 0x1F,
            }
        }
        4 => {
            let is_pull = ((low8 >> 7) & 0x1) != 0;
            let cond_flag = ((low8 >> 6) & 0x1) != 0;
            let block = ((low8 >> 5) & 0x1) != 0;
            if is_pull {
                BitPioOp::Pull {
                    if_empty: cond_flag,
                    block,
                }
            } else {
                BitPioOp::Push {
                    if_full: cond_flag,
                    block,
                }
            }
        }
        5 => {
            let dst = match (low8 >> 5) & 0x7 {
                0 => BitPioMovDst::Pins,
                1 => BitPioMovDst::X,
                2 => BitPioMovDst::Y,
                4 => BitPioMovDst::Exec,
                5 => BitPioMovDst::Pc,
                6 => BitPioMovDst::Isr,
                7 => BitPioMovDst::Osr,
                _ => return None,
            };
            let op = match (low8 >> 3) & 0x3 {
                0 => BitPioMovOp::None,
                1 => BitPioMovOp::Invert,
                2 => BitPioMovOp::BitReverse,
                _ => return None,
            };
            let src = match low8 & 0x7 {
                0 => BitPioMovSrc::Pins,
                1 => BitPioMovSrc::X,
                2 => BitPioMovSrc::Y,
                3 => BitPioMovSrc::Null,
                5 => BitPioMovSrc::Status,
                6 => BitPioMovSrc::Isr,
                7 => BitPioMovSrc::Osr,
                _ => return None,
            };
            BitPioOp::Mov { dst, op, src }
        }
        6 => BitPioOp::Irq {
            clear: ((low8 >> 6) & 0x1) != 0,
            wait: ((low8 >> 5) & 0x1) != 0,
            index: low8 & 0x1F,
        },
        7 => {
            let dst = match (low8 >> 5) & 0x7 {
                0 => BitPioSetDst::Pins,
                1 => BitPioSetDst::X,
                2 => BitPioSetDst::Y,
                4 => BitPioSetDst::PinDirs,
                _ => return None,
            };
            BitPioOp::Set {
                dst,
                value: low8 & 0x1F,
            }
        }
        _ => return None,
    };

    Some(BitPioInstruction {
        op,
        delay,
        side_set,
    })
}

/// Format a decoded [`BitPioInstruction`] as canonical BitPIO assembly text.
pub fn format_bitpio_instruction(
    instr: &BitPioInstruction,
    pc_labels: &BTreeMap<u8, String>,
) -> String {
    let base = match instr.op {
        BitPioOp::Jmp { cond, target } => {
            let target_str = pc_labels
                .get(&target)
                .cloned()
                .unwrap_or_else(|| target.to_string());
            match cond {
                BitPioJmpCond::Always => format!("jmp {target_str}"),
                BitPioJmpCond::XZero => format!("jmp !x, {target_str}"),
                BitPioJmpCond::XDecNonZero => format!("jmp x--, {target_str}"),
                BitPioJmpCond::YZero => format!("jmp !y, {target_str}"),
                BitPioJmpCond::YDecNonZero => format!("jmp y--, {target_str}"),
                BitPioJmpCond::XNotEqY => format!("jmp x!=y, {target_str}"),
                BitPioJmpCond::PinHigh => format!("jmp pin, {target_str}"),
                BitPioJmpCond::OsrNotEmpty => format!("jmp !osre, {target_str}"),
            }
        }
        BitPioOp::Wait {
            polarity,
            src,
            index,
        } => {
            let pol = u8::from(polarity);
            let src_str = match src {
                BitPioWaitSrc::Gpio => "gpio",
                BitPioWaitSrc::Pin => "pin",
                BitPioWaitSrc::Irq => "irq",
            };
            if matches!(src, BitPioWaitSrc::Irq) && (index & 0x10) != 0 {
                format!("wait {pol} {src_str} {} rel", index & 0x7)
            } else {
                format!("wait {pol} {src_str} {index}")
            }
        }
        BitPioOp::In { src, bit_count } => {
            let src_str = match src {
                BitPioInSrc::Pins => "pins",
                BitPioInSrc::X => "x",
                BitPioInSrc::Y => "y",
                BitPioInSrc::Null => "null",
                BitPioInSrc::Isr => "isr",
                BitPioInSrc::Osr => "osr",
            };
            let bits = if bit_count == 0 { 32 } else { bit_count };
            format!("in {src_str}, {bits}")
        }
        BitPioOp::Out { dst, bit_count } => {
            let dst_str = match dst {
                BitPioOutDst::Pins => "pins",
                BitPioOutDst::X => "x",
                BitPioOutDst::Y => "y",
                BitPioOutDst::Null => "null",
                BitPioOutDst::PinDirs => "pindirs",
                BitPioOutDst::Pc => "pc",
                BitPioOutDst::Isr => "isr",
                BitPioOutDst::Exec => "exec",
            };
            let bits = if bit_count == 0 { 32 } else { bit_count };
            format!("out {dst_str}, {bits}")
        }
        BitPioOp::Push { if_full, block } => {
            let mut parts = vec!["push"];
            if if_full {
                parts.push("iffull");
            }
            parts.push(if block { "block" } else { "noblock" });
            parts.join(" ")
        }
        BitPioOp::Pull { if_empty, block } => {
            let mut parts = vec!["pull"];
            if if_empty {
                parts.push("ifempty");
            }
            parts.push(if block { "block" } else { "noblock" });
            parts.join(" ")
        }
        BitPioOp::Mov {
            dst: BitPioMovDst::Y,
            op: BitPioMovOp::None,
            src: BitPioMovSrc::Y,
        } => String::from("nop"),
        BitPioOp::Mov { dst, op, src } => {
            let dst_str = match dst {
                BitPioMovDst::Pins => "pins",
                BitPioMovDst::X => "x",
                BitPioMovDst::Y => "y",
                BitPioMovDst::Exec => "exec",
                BitPioMovDst::Pc => "pc",
                BitPioMovDst::Isr => "isr",
                BitPioMovDst::Osr => "osr",
            };
            let op_str = match op {
                BitPioMovOp::None => "",
                BitPioMovOp::Invert => "~",
                BitPioMovOp::BitReverse => "::",
            };
            let src_str = match src {
                BitPioMovSrc::Pins => "pins",
                BitPioMovSrc::X => "x",
                BitPioMovSrc::Y => "y",
                BitPioMovSrc::Null => "null",
                BitPioMovSrc::Status => "status",
                BitPioMovSrc::Isr => "isr",
                BitPioMovSrc::Osr => "osr",
            };
            format!("mov {dst_str}, {op_str}{src_str}")
        }
        BitPioOp::Irq { clear, wait, index } => {
            let mode = if clear {
                "clear"
            } else if wait {
                "wait"
            } else {
                "set"
            };
            if (index & 0x10) != 0 {
                format!("irq {mode} {} rel", index & 0x7)
            } else {
                format!("irq {mode} {index}")
            }
        }
        BitPioOp::Set { dst, value } => {
            let dst_str = match dst {
                BitPioSetDst::Pins => "pins",
                BitPioSetDst::X => "x",
                BitPioSetDst::Y => "y",
                BitPioSetDst::PinDirs => "pindirs",
            };
            format!("set {dst_str}, {value}")
        }
    };

    let mut out = base;
    if let Some(side) = instr.side_set {
        out.push_str(&format!(" side {side}"));
    }
    if instr.delay > 0 {
        out.push_str(&format!(" [{}]", instr.delay));
    }
    out
}

/// Produce a readable disassembly listing for a [`BitPioProgram`].
pub fn disassemble_bitpio(program: &BitPioProgram) -> String {
    disassemble_bitpio_with_labels(program, &BTreeMap::new())
}

fn disassemble_bitpio_with_labels(
    program: &BitPioProgram,
    labels: &BTreeMap<String, u8>,
) -> String {
    let mut pc_labels: BTreeMap<u8, String> = BTreeMap::new();
    for (name, &pc) in labels {
        pc_labels.entry(pc).or_insert_with(|| name.clone());
    }

    let mut out = String::new();
    out.push_str(&format!(".program {}\n", program.name));
    if program.side_set_bits > 0 {
        out.push_str(&format!(
            ".side_set {}{}\n",
            program.side_set_bits,
            if program.side_set_opt { " opt" } else { "" }
        ));
    }
    for (idx, (instr, &word)) in program
        .instructions
        .iter()
        .zip(program.words.iter())
        .enumerate()
    {
        let pc = idx as u8;
        if pc == program.wrap_target {
            out.push_str(".wrap_target\n");
        }
        if let Some(lbl) = pc_labels.get(&pc) {
            out.push_str(&format!("{lbl}:\n"));
        }
        out.push_str(&format!(
            "  {pc:02}: 0x{word:04X}  {}\n",
            format_bitpio_instruction(instr, &pc_labels)
        ));
        if pc == program.wrap {
            out.push_str(".wrap\n");
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Internal parsing helpers
// ---------------------------------------------------------------------------

fn strip_comment(line: &str) -> &str {
    let mut end = line.len();
    if let Some(pos) = line.find(';') {
        end = end.min(pos);
    }
    if let Some(pos) = line.find("//") {
        end = end.min(pos);
    }
    &line[..end]
}

fn strip_keyword_prefix<'a>(s: &'a str, kw: &str) -> Option<&'a str> {
    let bytes = s.as_bytes();
    if bytes.len() > kw.len()
        && s[..kw.len()].eq_ignore_ascii_case(kw)
        && bytes[kw.len()].is_ascii_whitespace()
    {
        Some(s[kw.len()..].trim_start())
    } else {
        None
    }
}

fn split_leading_label(s: &str) -> Option<(&str, &str)> {
    // Only split on a single `:` (not `::` used by bit-reverse `mov`!).
    let bytes = s.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b':' {
            if bytes.get(i + 1) == Some(&b':') {
                return None;
            }
            let candidate = s[..i].trim();
            if is_valid_ident(candidate) {
                return Some((candidate, &s[i + 1..]));
            }
            return None;
        }
        if b.is_ascii_whitespace() || b == b',' || b == b'[' {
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

fn register_label(
    label: &str,
    pc: usize,
    line: usize,
    col: usize,
    labels: &mut BTreeMap<String, u8>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let key = label.to_string();
    if let std::collections::btree_map::Entry::Vacant(e) = labels.entry(key) {
        e.insert(pc.min(255) as u8);
    } else {
        diagnostics.push(
            Diagnostic::error(
                SourceKind::BitPio,
                "PIO-E005",
                format!("Duplicate label `{label}`"),
            )
            .with_span(Span::point(line, col))
            .with_hint("Choose a unique name for each branch target label."),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn parse_directive(
    rest: &str,
    line: usize,
    col: usize,
    current_pc: usize,
    name: &mut String,
    side_set_bits: &mut u8,
    side_set_opt: &mut bool,
    side_set_declared: &mut bool,
    wrap_target: &mut Option<u8>,
    wrap: &mut Option<u8>,
    defines: &mut BTreeMap<String, i64>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let span = Span::point(line, col);
    let mut parts = rest.split_whitespace();
    let dir = parts.next().unwrap_or("").to_ascii_lowercase();
    let args: Vec<&str> = parts.collect();

    match dir.as_str() {
        ".program" => {
            if let Some(prog_name) = args.first() {
                if is_valid_ident(prog_name) {
                    *name = (*prog_name).to_string();
                } else {
                    diagnostics.push(
                        Diagnostic::error(
                            SourceKind::BitPio,
                            "PIO-E006",
                            format!("Invalid program name `{prog_name}`"),
                        )
                        .with_span(span)
                        .with_hint("Use an alphanumeric/underscore identifier, e.g. `.program uart_tx`."),
                    );
                }
            } else {
                diagnostics.push(
                    Diagnostic::error(
                        SourceKind::BitPio,
                        "PIO-E006",
                        "`.program` requires a program name",
                    )
                    .with_span(span)
                    .with_hint("Example: `.program uart_tx`"),
                );
            }
        }
        ".side_set" => {
            if *side_set_declared {
                diagnostics.push(
                    Diagnostic::warning(
                        SourceKind::BitPio,
                        "PIO-W001",
                        "Duplicate `.side_set` directive; overriding previous configuration",
                    )
                    .with_span(span),
                );
            }
            let Some(bits_tok) = args.first() else {
                diagnostics.push(
                    Diagnostic::error(
                        SourceKind::BitPio,
                        "PIO-E007",
                        "`.side_set` requires a bit count (0..=5)",
                    )
                    .with_span(span)
                    .with_hint("Example: `.side_set 1` or `.side_set 1 opt`"),
                );
                return;
            };
            let bits = match eval_const_expr(bits_tok, defines) {
                Ok(v) if (0..=5).contains(&v) => v as u8,
                _ => {
                    diagnostics.push(
                        Diagnostic::error(
                            SourceKind::BitPio,
                            "PIO-E007",
                            format!("Invalid `.side_set` bit count `{bits_tok}` (expected 0..=5)"),
                        )
                        .with_span(span),
                    );
                    return;
                }
            };
            let mut opt = false;
            for &extra in &args[1..] {
                if extra.eq_ignore_ascii_case("opt") {
                    opt = true;
                } else if extra.eq_ignore_ascii_case("pindirs") {
                    // Accepted RP2040 PIO modifier
                } else {
                    diagnostics.push(
                        Diagnostic::error(
                            SourceKind::BitPio,
                            "PIO-E008",
                            format!("Unknown `.side_set` modifier `{extra}`"),
                        )
                        .with_span(span)
                        .with_hint("Supported modifiers are `opt` and `pindirs`."),
                    );
                }
            }
            if bits + u8::from(opt) > 5 {
                diagnostics.push(
                    Diagnostic::error(
                        SourceKind::BitPio,
                        "PIO-E009",
                        format!(
                            "`.side_set {bits}{}` requires {} bits, exceeding the 5-bit delay/side-set field",
                            if opt { " opt" } else { "" },
                            bits + u8::from(opt)
                        ),
                    )
                    .with_span(span)
                    .with_hint("With `opt`, at most 4 side-set bits fit; without `opt`, at most 5."),
                );
                return;
            }
            *side_set_bits = bits;
            *side_set_opt = opt;
            *side_set_declared = true;
        }
        ".wrap_target" => {
            *wrap_target = Some(current_pc.min(255) as u8);
        }
        ".wrap" => {
            if current_pc == 0 {
                diagnostics.push(
                    Diagnostic::error(
                        SourceKind::BitPio,
                        "PIO-E010",
                        "`.wrap` cannot appear before the first instruction",
                    )
                    .with_span(span)
                    .with_hint("Place `.wrap` after the final instruction of your loop."),
                );
            } else {
                *wrap = Some((current_pc - 1).min(255) as u8);
            }
        }
        ".define" => {
            // `.define [public] NAME <expr>`
            let after_dir = rest[".define".len()..].trim();
            let after_pub = strip_keyword_prefix(after_dir, "public").unwrap_or(after_dir);
            let mut split = after_pub.splitn(2, char::is_whitespace);
            let sym = split.next().unwrap_or("").trim();
            let expr = split.next().unwrap_or("").trim();
            if !is_valid_ident(sym) || expr.is_empty() {
                diagnostics.push(
                    Diagnostic::error(
                        SourceKind::BitPio,
                        "PIO-E011",
                        "Invalid `.define` syntax",
                    )
                    .with_span(span)
                    .with_hint("Use `.define NAME <value>`, e.g. `.define BIT_CYCLES 8`."),
                );
                return;
            }
            match eval_const_expr(expr, defines) {
                Ok(val) => {
                    defines.insert(sym.to_string(), val);
                }
                Err(msg) => {
                    diagnostics.push(
                        Diagnostic::error(
                            SourceKind::BitPio,
                            "PIO-E012",
                            format!("Could not evaluate `.define {sym} {expr}`: {msg}"),
                        )
                        .with_span(span),
                    );
                }
            }
        }
        other => {
            diagnostics.push(
                Diagnostic::error(
                    SourceKind::BitPio,
                    "PIO-E013",
                    format!("Unknown BitPIO directive `{other}`"),
                )
                .with_span(span)
                .with_hint(
                    "Supported directives: `.program`, `.side_set`, `.wrap_target`, `.wrap`, `.define`.",
                ),
            );
        }
    }
}

type SplitInstrResult = Result<
    (String, String, Option<String>, Option<String>),
    (&'static str, String, Option<&'static str>),
>;

/// Separate `<mnemonic> <operands>` from trailing `side <val>` / `.side(<val>)` and `[<delay>]`
/// modifiers (which may appear in either order).
fn split_instruction_and_modifiers(line: &str) -> SplitInstrResult {
    let mut work = line.trim().to_string();
    let mut delay_expr: Option<String> = None;
    let mut side_expr: Option<String> = None;

    // Extract trailing modifiers iteratively (supports both `side 1 [3]` and `[3] side 1`).
    loop {
        let trimmed = work.trim_end();
        // Check for trailing `[...]` delay modifier
        if trimmed.ends_with(']') {
            let Some(open) = trimmed.rfind('[') else {
                return Err((
                    "PIO-E014",
                    "Unmatched `]` in delay modifier".into(),
                    Some("Wrap cycle delays in square brackets, e.g. `[7]`."),
                ));
            };
            if delay_expr.is_some() {
                return Err((
                    "PIO-E015",
                    "Duplicate `[delay]` modifier on the same instruction".into(),
                    None,
                ));
            }
            let inner = trimmed[open + 1..trimmed.len() - 1].trim().to_string();
            delay_expr = Some(inner);
            work = trimmed[..open].trim_end().to_string();
            continue;
        }

        // Check for trailing `.side(...)` modifier
        if let Some(pos) = find_trailing_dot_side(trimmed) {
            if side_expr.is_some() {
                return Err((
                    "PIO-E016",
                    "Duplicate `side` modifier on the same instruction".into(),
                    None,
                ));
            }
            let paren_open = trimmed[pos..].find('(').map(|p| pos + p).unwrap();
            let inner = trimmed[paren_open + 1..trimmed.len() - 1].trim().to_string();
            side_expr = Some(inner);
            work = trimmed[..pos].trim_end().to_string();
            continue;
        }

        // Check for trailing `side <expr>` or `sideset <expr>` modifier
        if let Some((prefix, expr)) = strip_trailing_side_keyword(trimmed) {
            if side_expr.is_some() {
                return Err((
                    "PIO-E016",
                    "Duplicate `side` modifier on the same instruction".into(),
                    None,
                ));
            }
            side_expr = Some(expr);
            work = prefix;
            continue;
        }

        break;
    }

    let trimmed = work.trim();
    if trimmed.is_empty() {
        return Err((
            "PIO-E017",
            "Missing instruction mnemonic before modifiers".into(),
            Some("Provide a BitPIO instruction (e.g., `nop side 1 [3]`)."),
        ));
    }

    let mut split = trimmed.splitn(2, char::is_whitespace);
    let mnemonic = split.next().unwrap_or("").to_string();
    let operands = split.next().unwrap_or("").trim().to_string();
    Ok((mnemonic, operands, side_expr, delay_expr))
}

fn find_trailing_dot_side(s: &str) -> Option<usize> {
    if !s.ends_with(')') {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    let pos = lower.rfind(".side(")?;
    if pos == 0 || s.as_bytes()[pos - 1].is_ascii_whitespace() {
        Some(pos)
    } else {
        None
    }
}

fn strip_trailing_side_keyword(s: &str) -> Option<(String, String)> {
    // Look for the last occurrence of whitespace + ("side" | "sideset") + whitespace + <expr>
    let lower = s.to_ascii_lowercase();
    for kw in ["sideset", "side"] {
        let mut search_end = lower.len();
        while let Some(pos) = lower[..search_end].rfind(kw) {
            let before_ok = pos > 0 && s.as_bytes()[pos - 1].is_ascii_whitespace();
            let after_pos = pos + kw.len();
            let after_ok =
                after_pos < s.len() && s.as_bytes()[after_pos].is_ascii_whitespace();
            if before_ok && after_ok {
                let expr = s[after_pos..].trim();
                // Make sure we didn't match something before a comma (which would mean it's not trailing)
                if !expr.is_empty() && !expr.contains(',') {
                    return Some((s[..pos].trim_end().to_string(), expr.to_string()));
                }
            }
            search_end = pos;
        }
    }
    None
}

fn parse_bitpio_op(
    mnemonic: &str,
    operands_raw: &str,
    labels: &BTreeMap<String, u8>,
    defines: &BTreeMap<String, i64>,
    span: Span,
) -> Result<BitPioOp, Diagnostic> {
    match mnemonic {
        "nop" => {
            if !operands_raw.is_empty() {
                return Err(Diagnostic::error(
                    SourceKind::BitPio,
                    "PIO-E030",
                    format!("`nop` takes no operands, found `{operands_raw}`"),
                )
                .with_span(span)
                .with_hint("Use `nop`, optionally followed by `side <val>` and/or `[delay]`."));
            }
            Ok(BitPioOp::Mov {
                dst: BitPioMovDst::Y,
                op: BitPioMovOp::None,
                src: BitPioMovSrc::Y,
            })
        }
        "jmp" => parse_jmp(operands_raw, labels, defines, span),
        "wait" => parse_wait(operands_raw, defines, span),
        "in" => parse_in(operands_raw, defines, span),
        "out" => parse_out(operands_raw, defines, span),
        "push" => parse_push(operands_raw, span),
        "pull" => parse_pull(operands_raw, span),
        "mov" => parse_mov(operands_raw, span),
        "irq" => parse_irq(operands_raw, defines, span),
        "set" => parse_set(operands_raw, defines, span),
        other => Err(Diagnostic::error(
            SourceKind::BitPio,
            "PIO-E031",
            format!("Unknown BitPIO instruction `{other}`"),
        )
        .with_span(span)
        .with_hint(
            "Valid BitPIO instructions are: `jmp`, `wait`, `in`, `out`, `push`, `pull`, `mov`, `irq`, `set`, and `nop`.",
        )),
    }
}

fn parse_jmp(
    operands_raw: &str,
    labels: &BTreeMap<String, u8>,
    defines: &BTreeMap<String, i64>,
    span: Span,
) -> Result<BitPioOp, Diagnostic> {
    let (cond_opt, target_tok): (Option<String>, &str) = if let Some((c, t)) = operands_raw.split_once(',') {
        (Some(c.trim().to_string()), t.trim())
    } else {
        let toks: Vec<&str> = operands_raw.split_whitespace().collect();
        match toks.as_slice() {
            [target] => (None, *target),
            [cond_str, target] => (Some((*cond_str).to_string()), *target),
            // Support spaced `jmp x != y target`
            [a, b, c, target] if format!("{a}{b}{c}").eq_ignore_ascii_case("x!=y") => {
                (Some("x!=y".to_string()), *target)
            }
            _ => {
                return Err(Diagnostic::error(
                    SourceKind::BitPio,
                    "PIO-E033",
                    "Expected `jmp <target>` or `jmp <cond>, <target>`",
                )
                .with_span(span));
            }
        }
    };

    let cond = match cond_opt {
        None => BitPioJmpCond::Always,
        Some(cond_str) => match cond_str.to_ascii_lowercase().replace(' ', "").as_str() {
            "!x" => BitPioJmpCond::XZero,
            "x--" => BitPioJmpCond::XDecNonZero,
            "!y" => BitPioJmpCond::YZero,
            "y--" => BitPioJmpCond::YDecNonZero,
            "x!=y" => BitPioJmpCond::XNotEqY,
            "pin" => BitPioJmpCond::PinHigh,
            "!osre" => BitPioJmpCond::OsrNotEmpty,
            other => {
                return Err(Diagnostic::error(
                    SourceKind::BitPio,
                    "PIO-E032",
                    format!("Unknown `jmp` condition `{other}`"),
                )
                .with_span(span)
                .with_hint(
                    "Valid `jmp` conditions: `!x`, `x--`, `!y`, `y--`, `x!=y`, `pin`, `!osre`.",
                ));
            }
        },
    };

    let target = if let Some(&pc) = labels.get(target_tok) {
        pc
    } else if let Ok(v) = eval_const_expr(target_tok, defines) {
        if !(0..=31).contains(&v) {
            return Err(Diagnostic::error(
                SourceKind::BitPio,
                "PIO-E034",
                format!("`jmp` target `{v}` out of 5-bit instruction RAM range 0..=31"),
            )
            .with_span(span));
        }
        v as u8
    } else {
        return Err(Diagnostic::error(
            SourceKind::BitPio,
            "PIO-E035",
            format!("Undefined `jmp` target label `{target_tok}`"),
        )
        .with_span(span)
        .with_hint("Define the label with `<name>:` or check for a typo."));
    };

    Ok(BitPioOp::Jmp { cond, target })
}

fn parse_wait(
    operands_raw: &str,
    defines: &BTreeMap<String, i64>,
    span: Span,
) -> Result<BitPioOp, Diagnostic> {
    let cleaned = operands_raw.replace(',', " ");
    let toks: Vec<&str> = cleaned.split_whitespace().collect();
    if toks.len() < 3 || toks.len() > 4 {
        return Err(Diagnostic::error(
            SourceKind::BitPio,
            "PIO-E036",
            "Expected `wait <0|1> <gpio|pin|irq> <index> [rel]`",
        )
        .with_span(span)
        .with_hint("Example: `wait 0 pin 0` or `wait 1 irq 4 rel`"));
    }
    let polarity = match eval_const_expr(toks[0], defines) {
        Ok(0) => false,
        Ok(1) => true,
        _ => {
            return Err(Diagnostic::error(
                SourceKind::BitPio,
                "PIO-E037",
                format!("Invalid `wait` polarity `{}` (expected 0 or 1)", toks[0]),
            )
            .with_span(span));
        }
    };
    let src = match toks[1].to_ascii_lowercase().as_str() {
        "gpio" => BitPioWaitSrc::Gpio,
        "pin" => BitPioWaitSrc::Pin,
        "irq" => BitPioWaitSrc::Irq,
        other => {
            return Err(Diagnostic::error(
                SourceKind::BitPio,
                "PIO-E038",
                format!("Invalid `wait` source `{other}`"),
            )
            .with_span(span)
            .with_hint("Supported `wait` sources: `gpio`, `pin`, `irq`."));
        }
    };
    let is_rel = match toks.get(3) {
        Some(t) if t.eq_ignore_ascii_case("rel") => true,
        Some(other) => {
            return Err(Diagnostic::error(
                SourceKind::BitPio,
                "PIO-E039",
                format!("Unexpected modifier `{other}` in `wait`"),
            )
            .with_span(span)
            .with_hint("Only `rel` is accepted after the `wait irq <index>` index."));
        }
        None => false,
    };
    if is_rel && !matches!(src, BitPioWaitSrc::Irq) {
        return Err(Diagnostic::error(
            SourceKind::BitPio,
            "PIO-E039",
            "`rel` modifier is only valid with `wait <pol> irq <index> rel`",
        )
        .with_span(span));
    }

    let raw_idx = eval_const_expr(toks[2], defines).map_err(|msg| {
        Diagnostic::error(
            SourceKind::BitPio,
            "PIO-E040",
            format!("Invalid `wait` index `{}`: {msg}", toks[2]),
        )
        .with_span(span)
    })?;
    let max_idx = if matches!(src, BitPioWaitSrc::Irq) {
        7
    } else {
        31
    };
    if raw_idx < 0 || raw_idx > max_idx {
        return Err(Diagnostic::error(
            SourceKind::BitPio,
            "PIO-E040",
            format!("`wait` index {raw_idx} out of range 0..={max_idx}"),
        )
        .with_span(span));
    }
    let index = (raw_idx as u8) | if is_rel { 0x10 } else { 0 };
    Ok(BitPioOp::Wait {
        polarity,
        src,
        index,
    })
}

fn parse_in(
    operands_raw: &str,
    defines: &BTreeMap<String, i64>,
    span: Span,
) -> Result<BitPioOp, Diagnostic> {
    let (src_tok, count_tok) = split_two_operands(operands_raw, "in <src>, <bit_count>", span)?;
    let src = match src_tok.to_ascii_lowercase().as_str() {
        "pins" => BitPioInSrc::Pins,
        "x" => BitPioInSrc::X,
        "y" => BitPioInSrc::Y,
        "null" => BitPioInSrc::Null,
        "isr" => BitPioInSrc::Isr,
        "osr" => BitPioInSrc::Osr,
        other => {
            return Err(Diagnostic::error(
                SourceKind::BitPio,
                "PIO-E041",
                format!("Invalid `in` source `{other}`"),
            )
            .with_span(span)
            .with_hint("Valid `in` sources: `pins`, `x`, `y`, `null`, `isr`, `osr`."));
        }
    };
    let count = parse_bit_count(count_tok, "in", defines, span)?;
    Ok(BitPioOp::In {
        src,
        bit_count: count,
    })
}

fn parse_out(
    operands_raw: &str,
    defines: &BTreeMap<String, i64>,
    span: Span,
) -> Result<BitPioOp, Diagnostic> {
    let (dst_tok, count_tok) = split_two_operands(operands_raw, "out <dst>, <bit_count>", span)?;
    let dst = match dst_tok.to_ascii_lowercase().as_str() {
        "pins" => BitPioOutDst::Pins,
        "x" => BitPioOutDst::X,
        "y" => BitPioOutDst::Y,
        "null" => BitPioOutDst::Null,
        "pindirs" => BitPioOutDst::PinDirs,
        "pc" => BitPioOutDst::Pc,
        "isr" => BitPioOutDst::Isr,
        "exec" => BitPioOutDst::Exec,
        other => {
            return Err(Diagnostic::error(
                SourceKind::BitPio,
                "PIO-E042",
                format!("Invalid `out` destination `{other}`"),
            )
            .with_span(span)
            .with_hint(
                "Valid `out` destinations: `pins`, `x`, `y`, `null`, `pindirs`, `pc`, `isr`, `exec`.",
            ));
        }
    };
    let count = parse_bit_count(count_tok, "out", defines, span)?;
    Ok(BitPioOp::Out {
        dst,
        bit_count: count,
    })
}

fn parse_bit_count(
    tok: &str,
    op_name: &str,
    defines: &BTreeMap<String, i64>,
    span: Span,
) -> Result<u8, Diagnostic> {
    let val = eval_const_expr(tok, defines).map_err(|msg| {
        Diagnostic::error(
            SourceKind::BitPio,
            "PIO-E043",
            format!("Invalid `{op_name}` bit count `{tok}`: {msg}"),
        )
        .with_span(span)
    })?;
    if !(1..=32).contains(&val) {
        return Err(Diagnostic::error(
            SourceKind::BitPio,
            "PIO-E043",
            format!("`{op_name}` bit count {val} out of range 1..=32"),
        )
        .with_span(span)
        .with_hint("BitPIO shifts between 1 and 32 bits (32 encodes as 0 in the 5-bit field)."));
    }
    Ok((val & 0x1F) as u8)
}

fn parse_push(operands_raw: &str, span: Span) -> Result<BitPioOp, Diagnostic> {
    let mut if_full = false;
    let mut block = true;
    for tok in operands_raw.replace(',', " ").split_whitespace() {
        match tok.to_ascii_lowercase().as_str() {
            "iffull" => if_full = true,
            "block" => block = true,
            "noblock" => block = false,
            other => {
                return Err(Diagnostic::error(
                    SourceKind::BitPio,
                    "PIO-E044",
                    format!("Unknown `push` modifier `{other}`"),
                )
                .with_span(span)
                .with_hint("Valid `push` modifiers: `iffull`, `block`, `noblock`."));
            }
        }
    }
    Ok(BitPioOp::Push { if_full, block })
}

fn parse_pull(operands_raw: &str, span: Span) -> Result<BitPioOp, Diagnostic> {
    let mut if_empty = false;
    let mut block = true;
    for tok in operands_raw.replace(',', " ").split_whitespace() {
        match tok.to_ascii_lowercase().as_str() {
            "ifempty" => if_empty = true,
            "block" => block = true,
            "noblock" => block = false,
            other => {
                return Err(Diagnostic::error(
                    SourceKind::BitPio,
                    "PIO-E045",
                    format!("Unknown `pull` modifier `{other}`"),
                )
                .with_span(span)
                .with_hint("Valid `pull` modifiers: `ifempty`, `block`, `noblock`."));
            }
        }
    }
    Ok(BitPioOp::Pull { if_empty, block })
}

fn parse_mov(operands_raw: &str, span: Span) -> Result<BitPioOp, Diagnostic> {
    let (dst_tok, src_expr) = split_two_operands(operands_raw, "mov <dst>, [~|::]<src>", span)?;
    let dst = match dst_tok.to_ascii_lowercase().as_str() {
        "pins" => BitPioMovDst::Pins,
        "x" => BitPioMovDst::X,
        "y" => BitPioMovDst::Y,
        "exec" => BitPioMovDst::Exec,
        "pc" => BitPioMovDst::Pc,
        "isr" => BitPioMovDst::Isr,
        "osr" => BitPioMovDst::Osr,
        other => {
            return Err(Diagnostic::error(
                SourceKind::BitPio,
                "PIO-E046",
                format!("Invalid `mov` destination `{other}`"),
            )
            .with_span(span)
            .with_hint("Valid `mov` destinations: `pins`, `x`, `y`, `exec`, `pc`, `isr`, `osr`."));
        }
    };

    let s = src_expr.trim();
    let (op, src_tok) = if let Some(rest) = s.strip_prefix("::") {
        (BitPioMovOp::BitReverse, rest.trim())
    } else if let Some(rest) = s.strip_prefix('~').or_else(|| s.strip_prefix('!')) {
        (BitPioMovOp::Invert, rest.trim())
    } else {
        (BitPioMovOp::None, s)
    };

    let src = match src_tok.to_ascii_lowercase().as_str() {
        "pins" => BitPioMovSrc::Pins,
        "x" => BitPioMovSrc::X,
        "y" => BitPioMovSrc::Y,
        "null" => BitPioMovSrc::Null,
        "status" => BitPioMovSrc::Status,
        "isr" => BitPioMovSrc::Isr,
        "osr" => BitPioMovSrc::Osr,
        other => {
            return Err(Diagnostic::error(
                SourceKind::BitPio,
                "PIO-E047",
                format!("Invalid `mov` source `{other}`"),
            )
            .with_span(span)
            .with_hint("Valid `mov` sources: `pins`, `x`, `y`, `null`, `status`, `isr`, `osr`."));
        }
    };

    Ok(BitPioOp::Mov { dst, op, src })
}

fn parse_irq(
    operands_raw: &str,
    defines: &BTreeMap<String, i64>,
    span: Span,
) -> Result<BitPioOp, Diagnostic> {
    let cleaned = operands_raw.replace(',', " ");
    let toks: Vec<&str> = cleaned.split_whitespace().collect();
    if toks.is_empty() {
        return Err(Diagnostic::error(
            SourceKind::BitPio,
            "PIO-E048",
            "Expected `irq [set|nowait|wait|clear] <index> [rel]`",
        )
        .with_span(span));
    }

    let mut clear = false;
    let mut wait = false;
    let mut idx = 0;
    match toks[0].to_ascii_lowercase().as_str() {
        "set" | "nowait" => {
            idx = 1;
        }
        "wait" => {
            wait = true;
            idx = 1;
        }
        "clear" => {
            clear = true;
            idx = 1;
        }
        _ => {}
    }

    let Some(num_tok) = toks.get(idx) else {
        return Err(Diagnostic::error(
            SourceKind::BitPio,
            "PIO-E048",
            "Missing IRQ flag index (0..=7)",
        )
        .with_span(span));
    };
    let raw_idx = eval_const_expr(num_tok, defines).map_err(|msg| {
        Diagnostic::error(
            SourceKind::BitPio,
            "PIO-E049",
            format!("Invalid `irq` index `{num_tok}`: {msg}"),
        )
        .with_span(span)
    })?;
    if !(0..=7).contains(&raw_idx) {
        return Err(Diagnostic::error(
            SourceKind::BitPio,
            "PIO-E049",
            format!("`irq` index {raw_idx} out of range 0..=7"),
        )
        .with_span(span));
    }

    let mut is_rel = false;
    if let Some(extra) = toks.get(idx + 1) {
        if extra.eq_ignore_ascii_case("rel") {
            is_rel = true;
        } else {
            return Err(Diagnostic::error(
                SourceKind::BitPio,
                "PIO-E050",
                format!("Unexpected token `{extra}` in `irq` instruction"),
            )
            .with_span(span));
        }
    }
    if toks.len() > idx + 2 {
        return Err(Diagnostic::error(
            SourceKind::BitPio,
            "PIO-E050",
            "Too many operands for `irq` instruction",
        )
        .with_span(span));
    }

    let index = (raw_idx as u8) | if is_rel { 0x10 } else { 0 };
    Ok(BitPioOp::Irq { clear, wait, index })
}

fn parse_set(
    operands_raw: &str,
    defines: &BTreeMap<String, i64>,
    span: Span,
) -> Result<BitPioOp, Diagnostic> {
    let (dst_tok, val_tok) = split_two_operands(operands_raw, "set <dst>, <value>", span)?;
    let dst = match dst_tok.to_ascii_lowercase().as_str() {
        "pins" => BitPioSetDst::Pins,
        "x" => BitPioSetDst::X,
        "y" => BitPioSetDst::Y,
        "pindirs" => BitPioSetDst::PinDirs,
        other => {
            return Err(Diagnostic::error(
                SourceKind::BitPio,
                "PIO-E051",
                format!("Invalid `set` destination `{other}`"),
            )
            .with_span(span)
            .with_hint("Valid `set` destinations: `pins`, `x`, `y`, `pindirs`."));
        }
    };
    let val = eval_const_expr(val_tok, defines).map_err(|msg| {
        Diagnostic::error(
            SourceKind::BitPio,
            "PIO-E052",
            format!("Invalid `set` immediate `{val_tok}`: {msg}"),
        )
        .with_span(span)
    })?;
    if !(0..=31).contains(&val) {
        return Err(Diagnostic::error(
            SourceKind::BitPio,
            "PIO-E052",
            format!("`set` immediate {val} out of 5-bit range 0..=31"),
        )
        .with_span(span)
        .with_hint("`set` loads a 5-bit unsigned literal (0..=31). For larger values, pull from TX FIFO."));
    }
    Ok(BitPioOp::Set {
        dst,
        value: val as u8,
    })
}

fn split_two_operands<'a>(
    raw: &'a str,
    usage: &str,
    span: Span,
) -> Result<(&'a str, &'a str), Diagnostic> {
    let Some((a, b)) = raw.split_once(',') else {
        return Err(Diagnostic::error(
            SourceKind::BitPio,
            "PIO-E053",
            format!("Expected two comma-separated operands: `{usage}`"),
        )
        .with_span(span));
    };
    let a = a.trim();
    let b = b.trim();
    if a.is_empty() || b.is_empty() {
        return Err(Diagnostic::error(
            SourceKind::BitPio,
            "PIO-E053",
            format!("Expected two comma-separated operands: `{usage}`"),
        )
        .with_span(span));
    }
    Ok((a, b))
}

/// Evaluate a simple integer/constant expression supporting `+`, `-`, hex `0x`, bin `0b`, dec, and
/// `.define` symbols (e.g. `T1 - 1`, `BIT_CLKS - 2`, `0b10`).
fn eval_const_expr(expr: &str, defines: &BTreeMap<String, i64>) -> Result<i64, String> {
    let s = expr.trim();
    if s.is_empty() {
        return Err("empty expression".into());
    }
    // Split on top-level `+` and `-` (ignoring leading sign).
    let bytes = s.as_bytes();
    let mut terms: Vec<(i64, &str)> = Vec::new();
    let mut sign = 1i64;
    let mut start = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if (b == b'+' || b == b'-') && i > start {
            let chunk = s[start..i].trim();
            if !chunk.is_empty() {
                terms.push((sign, chunk));
                sign = if b == b'+' { 1 } else { -1 };
                start = i + 1;
            }
        } else if (b == b'+' || b == b'-') && i == start {
            if b == b'-' {
                sign = -sign;
            }
            start = i + 1;
        }
        i += 1;
    }
    let last = s[start..].trim();
    if last.is_empty() {
        return Err(format!("trailing operator in `{expr}`"));
    }
    terms.push((sign, last));

    let mut total = 0i64;
    for (sgn, atom) in terms {
        let val = parse_atom(atom, defines)?;
        total = total.wrapping_add(sgn.wrapping_mul(val));
    }
    Ok(total)
}

fn parse_atom(atom: &str, defines: &BTreeMap<String, i64>) -> Result<i64, String> {
    let a = atom.trim();
    if let Some(&v) = defines.get(a) {
        return Ok(v);
    }
    let clean: String = a.chars().filter(|&c| c != '_').collect();
    if let Some(hex) = clean
        .strip_prefix("0x")
        .or_else(|| clean.strip_prefix("0X"))
    {
        i64::from_str_radix(hex, 16).map_err(|_| format!("invalid hex literal `{a}`"))
    } else if let Some(bin) = clean
        .strip_prefix("0b")
        .or_else(|| clean.strip_prefix("0B"))
    {
        i64::from_str_radix(bin, 2).map_err(|_| format!("invalid binary literal `{a}`"))
    } else if let Ok(v) = clean.parse::<i64>() {
        Ok(v)
    } else {
        Err(format!("unknown symbol or invalid literal `{a}`"))
    }
}

// ---------------------------------------------------------------------------
// Verified Reference Firmware Templates (Tier 6 Protocol ASIC Track)
// ---------------------------------------------------------------------------

/// Verified reference `BitPIO` protocol firmware templates for Tier 6 levels & sandboxes.
/// Every template is guaranteed to assemble with zero diagnostics.
pub mod firmware {
    /// 8N1 UART Transmitter (8 cycles per bit, `.side_set 1 opt` drives TX idle-high & start bit).
    pub const UART_TX: &str = r#"; BitPIO Reference Firmware: 8N1 UART Transmitter (8 cycles/bit)
.program uart_tx
.side_set 1 opt

.wrap_target
    pull block          side 1 [7]  ; Assert stop/idle high, wait for TX byte
    set x, 7            side 0 [7]  ; Drive START bit low for 8 cycles, load bit counter
bitloop:
    out pins, 1                     ; Shift 1 data bit (LSB-first) onto TX pin
    jmp x-- bitloop            [6]  ; Hold bit for 8 cycles total, loop for 8 bits
.wrap
"#;

    /// 8N1 UART Receiver (8 cycles per bit, samples mid-bit at +1.5 bit times from falling edge).
    pub const UART_RX: &str = r#"; BitPIO Reference Firmware: 8N1 UART Receiver (8 cycles/bit)
.program uart_rx

.wrap_target
start:
    wait 0 pin 0                    ; Stall until falling edge of START bit
    set x, 7                   [10] ; Delay to midpoint of bit 0 (1.5 bit periods)
bitloop:
    in pins, 1                      ; Sample RX pin into ISR
    jmp x-- bitloop            [6]  ; Advance 8 cycles to midpoint of next bit
    jmp pin good_stop               ; Verify STOP bit is high
    irq set 4 rel                   ; Framing error flag
    wait 1 pin 0                    ; Wait for line to return idle-high
    jmp start
good_stop:
    push noblock                    ; Deliver received byte to RX FIFO
.wrap
"#;

    /// Full-duplex SPI Mode 0 Master (CPOL=0, CPHA=0) with `.side_set 1` driving SCLK.
    pub const SPI_MODE0: &str = r#"; BitPIO Reference Firmware: SPI Mode 0 Master (CPOL=0, CPHA=0)
; Side-set pin 0 = SCLK, OUT pin 0 = MOSI, IN pin 0 = MISO
.program spi_mode0
.side_set 1

.wrap_target
    pull block          side 0      ; Idle SCLK low, fetch TX byte
    set x, 7            side 0      ; 8 bits per transfer
bitloop:
    out pins, 1         side 0 [1]  ; Setup MOSI while SCLK is low
    in pins, 1          side 1 [1]  ; Sample MISO on rising edge of SCLK
    jmp x-- bitloop     side 0      ; Return SCLK low and repeat for 8 bits
    push noblock        side 0      ; Deliver received MISO byte to RX FIFO
.wrap
"#;

    /// Open-drain I2C Master byte transmitter + ACK sampler using `.side_set 1 opt` for SCL
    /// and `pindirs` for open-drain SDA control (0 = release/high via pull-up, 1 = pull low).
    pub const I2C_MASTER: &str = r#"; BitPIO Reference Firmware: Open-Drain I2C Master (START, 8-bit TX, ACK, STOP)
; Side-set pin 0 = SCL (open-drain), OUT/SET pindirs bit 0 = SDA drive enable
.program i2c_master
.side_set 1 opt

.wrap_target
    pull block          side 1      ; Wait for address/data byte while bus idle
    set pindirs, 1      side 1 [3]  ; START: pull SDA low while SCL is high
    set x, 7            side 0 [3]  ; Pull SCL low, prepare 8-bit loop
bitloop:
    out pindirs, 1      side 0 [2]  ; Drive SDA (open-drain) while SCL is low
    nop                 side 1 [3]  ; Raise SCL high for data valid window
    jmp x-- bitloop     side 0 [1]  ; Lower SCL and advance to next bit
    set pindirs, 0      side 0 [2]  ; Release SDA for slave ACK/NACK
    in pins, 1          side 1 [3]  ; Sample ACK bit while SCL is high
    push noblock        side 0 [2]  ; Push ACK status to RX FIFO
    set pindirs, 1      side 0 [2]  ; Pull SDA low before STOP
    set pindirs, 0      side 1 [3]  ; STOP: release SDA high while SCL is high
.wrap
"#;

    /// Deterministic cycle-exact PWM generator (period in ISR, duty threshold loaded via TX FIFO).
    pub const PWM: &str = r#"; BitPIO Reference Firmware: Deterministic PWM Generator
; Period stored in ISR; duty-cycle compare value pulled non-blocking from TX FIFO into X
.program pwm
.side_set 1 opt

.wrap_target
    pull noblock        side 0      ; Refresh duty value from TX FIFO (or keep X on empty)
    mov x, osr                      ; Latch duty threshold in X
    mov y, isr                      ; Reload period counter from ISR
countloop:
    jmp x!=y noset                  ; Compare counter Y against duty X
    jmp skip            side 1      ; Counter hit duty threshold: drive PWM high
noset:
    nop                             ; Balance branch timing (1 cycle)
skip:
    jmp y-- countloop               ; Decrement period counter until 0
.wrap
"#;

    /// Self-clocked Manchester Encoder (IEEE 802.3: bit 0 -> High-to-Low, bit 1 -> Low-to-High).
    pub const MYSTERY_MANCHESTER: &str = r#"; BitPIO Reference Firmware: Mystery Protocol (IEEE 802.3 Manchester Encoder)
; Half-bit period = 4 cycles (8 cycles per symbol), side-set pin 0 = line output
.program mystery_manchester
.side_set 1 opt
.define HALF_BIT 3

.wrap_target
    pull block          side 0      ; Fetch next byte to encode
    set x, 7                        ; 8 bits per frame
bitloop:
    out y, 1                        ; Extract next bit into Y
    jmp !y send_zero                ; Branch on bit value
    nop                 side 0 [HALF_BIT] ; Bit 1 first half: LOW
    jmp next_bit        side 1 [HALF_BIT] ; Bit 1 second half: HIGH (rising mid-bit edge)
send_zero:
    nop                 side 1 [HALF_BIT] ; Bit 0 first half: HIGH
    nop                 side 0 [HALF_BIT] ; Bit 0 second half: LOW (falling mid-bit edge)
next_bit:
    jmp x-- bitloop                 ; Loop over all 8 bits
.wrap
"#;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_reference_firmware_templates_assemble_cleanly() {
        let templates = [
            ("uart_tx", firmware::UART_TX),
            ("uart_rx", firmware::UART_RX),
            ("spi_mode0", firmware::SPI_MODE0),
            ("i2c_master", firmware::I2C_MASTER),
            ("pwm", firmware::PWM),
            ("mystery_manchester", firmware::MYSTERY_MANCHESTER),
        ];

        for (expected_name, src) in templates {
            let res = assemble_bitpio_detailed(src);
            assert!(
                res.assembled.diagnostics.is_empty(),
                "Template `{expected_name}` had diagnostics: {:?}",
                res.assembled.diagnostics
            );
            assert_eq!(res.program.name, expected_name);
            assert!(!res.program.words.is_empty());
            assert_eq!(res.program.words.len(), res.program.instructions.len());
            assert_eq!(res.assembled.words, res.program.words);
            assert!(res.program.wrap_target <= res.program.wrap);
            assert!((res.program.wrap as usize) < res.program.instructions.len());
            assert!(res.assembled.asm_listing.is_some());

            // Verify every encoded word decodes back to the exact BitPioInstruction!
            for (&word, expected_instr) in res
                .program
                .words
                .iter()
                .zip(res.program.instructions.iter())
            {
                let decoded = decode_bitpio_word(
                    word,
                    res.program.side_set_bits,
                    res.program.side_set_opt,
                )
                .expect("valid BitPIO word");
                assert_eq!(decoded, *expected_instr, "roundtrip failed in {expected_name}");
            }
        }
    }

    #[test]
    fn bitpio_all_instructions_conditions_and_ram_limit() {
        let src = r#"
.program coverage
.side_set 2 opt
.define HALF 2

.wrap_target
top:
    jmp !x, top         .side(0b01) [HALF - 1]
    jmp x--, top        [1] side 2
    jmp !y top
    jmp y-- top
    jmp x!=y top
    jmp pin top
    jmp !osre top
    wait 0 gpio 3
    wait 1 pin 1
    wait 1 irq 2 rel
    in x, 8
    out pindirs, 1
    push iffull noblock
    pull ifempty block
    mov isr, ~pins
    mov osr, ::y
    irq set 0
    irq wait 3 rel
    irq clear 5
    set y, 31
    nop                 side 3 [3]
.wrap
"#;
        let res = assemble_bitpio_detailed(src);
        assert!(!res.has_errors(), "{:?}", res.assembled.diagnostics);
        assert_eq!(res.program.instructions.len(), 21);
        assert_eq!(res.program.wrap_target, 0);
        assert_eq!(res.program.wrap, 20);
        for (&word, instr) in res
            .program
            .words
            .iter()
            .zip(res.program.instructions.iter())
        {
            assert_eq!(decode_bitpio_word(word, 2, true), Some(*instr));
        }

        // Exceeding 32 instructions must emit PIO-E001
        let mut too_long = String::from(".program big\n");
        for _ in 0..33 {
            too_long.push_str("    nop\n");
        }
        let err = assemble_bitpio_detailed(&too_long);
        assert!(err.has_errors());
        assert!(err
            .assembled
            .diagnostics
            .iter()
            .any(|d| d.code == "PIO-E001"));
    }

    #[test]
    fn bitpio_side_set_and_delay_packing_and_errors() {
        let src = r#"
.program test_pack
.side_set 1
.define D 3
.wrap_target
    out pins, 1 side 1 [D]
    in pins, 32 [2] side 0
    mov x, ::osr side 1
    wait 1 irq 4 rel side 0
    irq clear 4 rel side 1
.wrap
"#;
        let res = assemble_bitpio_detailed(src);
        assert!(!res.has_errors(), "{:?}", res.assembled.diagnostics);
        assert_eq!(res.program.words.len(), 5);
        // Word 0: out pins, 1 side 1 [3]
        let w0 = res.program.words[0];
        assert_eq!((w0 >> 13) & 0x7, 3); // OUT
        assert_eq!((w0 >> 12) & 0x1, 1); // side 1
        assert_eq!((w0 >> 8) & 0xF, 3); // delay 3
        assert_eq!(w0 & 0x1F, 1); // 1 bit

        // Delay overflow error (side_set 1 => max delay 15)
        let bad_delay = ".program bad\n.side_set 1\n nop side 0 [16]\n";
        let bad = assemble_bitpio_detailed(bad_delay);
        assert!(bad.has_errors());
        assert_eq!(bad.assembled.diagnostics[0].code, "PIO-E020");

        // Missing mandatory side-set error
        let missing_side = ".program bad\n.side_set 1\n nop\n";
        let bad2 = assemble_bitpio_detailed(missing_side);
        assert!(bad2.has_errors());
        assert_eq!(bad2.assembled.diagnostics[0].code, "PIO-E026");

        // Wrap before wrap_target error
        let bad_wrap = ".program bad\n nop\n.wrap\n.wrap_target\n nop\n";
        let bad3 = assemble_bitpio_detailed(bad_wrap);
        assert!(bad3.has_errors());
        assert!(bad3
            .assembled
            .diagnostics
            .iter()
            .any(|d| d.code == "PIO-E004"));
    }
}
