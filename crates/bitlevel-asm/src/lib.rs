//! `BL-16` 16-bit RISC assembler & disassembler, `BitPIO` 9-instruction cycle-exact
//! pin-timing protocol assembler, and transparent **Tiny-C -> Three-Address IR -> BL-16**
//! educational compiler.

pub mod bitpio;
pub mod bl16;
pub mod tiny_c;

pub use bitpio::{
    assemble_bitpio, assemble_bitpio_detailed, assemble_bitpio_program, decode_bitpio_word,
    disassemble_bitpio, firmware as bitpio_firmware, format_bitpio_instruction, BitPioAssembly,
    MAX_BITPIO_INSTRUCTIONS,
};
pub use bl16::{
    assemble_bl16, assemble_bl16_full, assemble_bl16_with_isa, default_custom_isa_table,
    disassemble_bl16, disassemble_bl16_detailed, disassemble_bl16_with_isa, disassemble_bl16_word,
    format_bl16_instruction, line_to_pc, pc_to_line, OpcodeRemap,
};
pub use tiny_c::{
    compile_tiny_c, compile_tiny_c_with_isa, examples as tiny_c_examples, CompiledTinyC,
};
