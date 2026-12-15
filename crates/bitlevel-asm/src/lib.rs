//! `BL-16` RISC assembler, `BitPIO` protocol-engine assembler, and transparent Tiny-C -> IR -> ASM compiler.

use bitlevel_core::{AssembledProgram, ProgramTarget};
use std::collections::BTreeMap;

/// Scaffold entry point for assembling `BL-16` assembly (implemented in Phase 2B).
pub fn assemble_bl16(_source: &str) -> AssembledProgram {
    AssembledProgram {
        target: ProgramTarget::Bl16,
        words: Vec::new(),
        source_map: Vec::new(),
        symbols: BTreeMap::new(),
        ir_listing: None,
        asm_listing: None,
        diagnostics: Vec::new(),
    }
}

/// Scaffold entry point for assembling `BitPIO` protocol firmware (implemented in Phase 2B).
pub fn assemble_bitpio(_source: &str) -> AssembledProgram {
    AssembledProgram {
        target: ProgramTarget::BitPio,
        words: Vec::new(),
        source_map: Vec::new(),
        symbols: BTreeMap::new(),
        ir_listing: None,
        asm_listing: None,
        diagnostics: Vec::new(),
    }
}
