//! Tier 7: The 32-bit Machine (RV32IM CPU from ALU to DOOM)
//! (10 Core Spine + 1 Fast-Track Trial = 11 levels).

use crate::catalog::starter_schematic_from_ports;
use crate::model::{
    four_hints, tv, LevelSpec, MedalThresholds, Rv32CheckKind, StarterTemplates, TechTreePos,
    VerificationSpec,
};
use bitlevel_core::{LevelId, LevelMode, LevelTrack, PortDef, TierId};

const TIER_X: f32 = 2820.0;

/// Full verified RV32IM single-cycle reference CPU (`assets/doom/reference_cpu.v`).
const REFERENCE_RV32IM_CORE: &str = include_str!("../../../assets/doom/reference_cpu.v");

/// Returns all 11 Tier 7 campaign levels (`7.01`–`7.10` + `T7-SKIP`).
pub fn levels() -> Vec<LevelSpec> {
    vec![
        level_7_01_alu32(),
        level_7_02_regfile32(),
        level_7_03_decode32(),
        level_7_04_first_light(),
        level_7_05_branches_jumps(),
        level_7_06_load_store_lanes(),
        level_7_07_muldiv32(),
        level_7_08_rv32im_kit(),
        level_7_09_hello_from_c(),
        level_7_10_doom(),
        trial_t7_skip(),
    ]
}

/// Standard 9-port Harvard bus exposed by every `rv32_core` implementation.
pub fn rv32_bus_ports() -> Vec<PortDef> {
    vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("imem_data", 32),
        PortDef::input("dmem_rdata", 32),
        PortDef::output("imem_addr", 32),
        PortDef::output("dmem_addr", 32),
        PortDef::output("dmem_wdata", 32),
        PortDef::output("dmem_wmask", 4),
        PortDef::output("dmem_we", 1),
    ]
}

fn core_starter_verilog(summary_comment: &str) -> String {
    format!(
        "\
// {summary_comment}
module rv32_core(
  input         clk,
  input         rst,
  input  [31:0] imem_data,
  input  [31:0] dmem_rdata,
  output [31:0] imem_addr,
  output [31:0] dmem_addr,
  output [31:0] dmem_wdata,
  output [3:0]  dmem_wmask,
  output        dmem_we
);
  // TODO: implement RV32 logic on the 9-port memory bus
  assign imem_addr  = 32'd0;
  assign dmem_addr  = 32'd0;
  assign dmem_wdata = 32'd0;
  assign dmem_wmask = 4'd0;
  assign dmem_we    = 1'b0;
endmodule
"
    )
}

// ---------------------------------------------------------------------------
// Compact RV32IM machine-code encoders for 7.04 ("First Light") & 7.09 ("Hello from C")
// ---------------------------------------------------------------------------

const fn enc_r(funct7: u32, rs2: u32, rs1: u32, funct3: u32, rd: u32, opcode: u32) -> u32 {
    ((funct7 & 0x7F) << 25)
        | ((rs2 & 0x1F) << 20)
        | ((rs1 & 0x1F) << 15)
        | ((funct3 & 0x7) << 12)
        | ((rd & 0x1F) << 7)
        | (opcode & 0x7F)
}

const fn enc_i(imm: i32, rs1: u32, funct3: u32, rd: u32, opcode: u32) -> u32 {
    (((imm as u32) & 0xFFF) << 20)
        | ((rs1 & 0x1F) << 15)
        | ((funct3 & 0x7) << 12)
        | ((rd & 0x1F) << 7)
        | (opcode & 0x7F)
}

const fn enc_s(imm: i32, rs2: u32, rs1: u32, funct3: u32, opcode: u32) -> u32 {
    let u = (imm as u32) & 0xFFF;
    ((u >> 5) << 25)
        | ((rs2 & 0x1F) << 20)
        | ((rs1 & 0x1F) << 15)
        | ((funct3 & 0x7) << 12)
        | ((u & 0x1F) << 7)
        | (opcode & 0x7F)
}

const fn enc_b(offset: i32, rs2: u32, rs1: u32, funct3: u32) -> u32 {
    let u = offset as u32;
    (((u >> 12) & 1) << 31)
        | (((u >> 5) & 0x3F) << 25)
        | ((rs2 & 0x1F) << 20)
        | ((rs1 & 0x1F) << 15)
        | ((funct3 & 0x7) << 12)
        | (((u >> 1) & 0xF) << 8)
        | (((u >> 11) & 1) << 7)
        | 0x63
}

const fn enc_u(imm20: u32, rd: u32, opcode: u32) -> u32 {
    ((imm20 & 0xFFFFF) << 12) | ((rd & 0x1F) << 7) | (opcode & 0x7F)
}

const fn enc_j(offset: i32, rd: u32) -> u32 {
    let u = offset as u32;
    (((u >> 20) & 1) << 31)
        | (((u >> 1) & 0x3FF) << 21)
        | (((u >> 11) & 1) << 20)
        | (((u >> 12) & 0xFF) << 12)
        | ((rd & 0x1F) << 7)
        | 0x6F
}

fn words_to_le_bytes(words: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(words.len() * 4);
    for w in words {
        out.extend_from_slice(&w.to_le_bytes());
    }
    out
}

/// Targeted smoke program for 7.04 ("First Light"): uses only LUI, ADDI, ADD, SW, and x0=0.
/// Computes 15 + 27 = 42, checks x0 stays 0, stores 42 to RAM[0x100], prints "OK\n", and halts with 0.
pub fn first_light_program() -> Vec<u8> {
    // Registers: x1=15, x2=27, x3=42, x4=42, x5=0x3000_0000, x6=0x100, x7=char
    let words = [
        enc_i(15, 0, 0b000, 1, 0x13),        // addi x1, x0, 15
        enc_i(27, 0, 0b000, 2, 0x13),        // addi x2, x0, 27
        enc_r(0, 2, 1, 0b000, 3, 0x33),      // add  x3, x1, x2  -> 42
        enc_i(99, 0, 0b000, 0, 0x13),        // addi x0, x0, 99  -> ignored
        enc_r(0, 0, 3, 0b000, 4, 0x33),      // add  x4, x3, x0  -> 42
        enc_u(0x30000, 5, 0x37),             // lui  x5, 0x30000 -> MMIO base
        enc_i(0x100, 0, 0b000, 6, 0x13),     // addi x6, x0, 0x100
        enc_s(0, 4, 6, 0b010, 0x23),         // sw   x4, 0(x6)   -> RAM[0x100] = 42
        enc_i(b'O' as i32, 0, 0b000, 7, 0x13),
        enc_s(0, 7, 5, 0b010, 0x23),         // sw   x7, 0(x5)   -> 'O'
        enc_i(b'K' as i32, 0, 0b000, 7, 0x13),
        enc_s(0, 7, 5, 0b010, 0x23),         // sw   x7, 0(x5)   -> 'K'
        enc_i(b'\n' as i32, 0, 0b000, 7, 0x13),
        enc_s(0, 7, 5, 0b010, 0x23),         // sw   x7, 0(x5)   -> '\n'
        enc_s(0x14, 0, 5, 0b010, 0x23),      // sw   x0, 0x14(x5) -> halt(0)
    ];
    words_to_le_bytes(&words)
}

/// C-ABI RV32IM program for 7.09 ("Hello from C"):
/// Sets `sp = 0x0010_0000`, calls `main()`, saves `ra` on stack, calls `put_str(msg)`
/// over `lbu`/`sb` to `0x3000_0000`, checks `7 * 6 == 42` via `mul`, and halts with `0`.
pub fn hello_from_c_program() -> Vec<u8> {
    let mut code: Vec<u32> = vec![
        // 0x00 _start:
        enc_u(0x00100, 2, 0x37),         // 0x00: lui sp, 0x00100
        enc_j(0x14 - 0x04, 1),           // 0x04: jal ra, main (0x14)
        enc_u(0x30000, 5, 0x37),         // 0x08: lui t0, 0x30000
        enc_s(0x14, 10, 5, 0b010, 0x23), // 0x0C: sw a0, 0x14(t0)
        enc_j(0, 0),                     // 0x10: j .
    ];
    // 0x14 main:
    debug_assert_eq!(code.len() * 4, 0x14);
    code.push(enc_i(-16, 2, 0b000, 2, 0x13));     // 0x14: addi sp, sp, -16
    code.push(enc_s(12, 1, 2, 0b010, 0x23));      // 0x18: sw ra, 12(sp)
    let auipc_idx = code.len();                   // 0x1C
    code.push(enc_u(0, 10, 0x17));                // 0x1C: auipc a0, 0
    let addi_msg_idx = code.len();                // 0x20: placeholder for addi a0, a0, offset
    code.push(0);
    let jal_putstr_idx = code.len();              // 0x24: placeholder for jal ra, put_str
    code.push(0);
    code.push(enc_i(7, 0, 0b000, 6, 0x13));       // 0x28: addi t1, x0, 7
    code.push(enc_i(6, 0, 0b000, 7, 0x13));       // 0x2C: addi t2, x0, 6
    code.push(enc_r(0x01, 7, 6, 0b000, 10, 0x33)); // 0x30: mul a0, t1, t2 (42)
    code.push(enc_i(-42, 10, 0b000, 10, 0x13));   // 0x34: addi a0, a0, -42 (0 on pass)
    code.push(enc_i(12, 2, 0b010, 1, 0x03));      // 0x38: lw ra, 12(sp)
    code.push(enc_i(16, 2, 0b000, 2, 0x13));      // 0x3C: addi sp, sp, 16
    code.push(enc_i(0, 1, 0b000, 0, 0x67));       // 0x40: jalr x0, 0(ra) (ret)
    // put_str:
    let put_str_pc = (code.len() * 4) as i32;     // 0x44
    code[jal_putstr_idx] = enc_j(put_str_pc - (jal_putstr_idx * 4) as i32, 1);
    code.push(enc_u(0x30000, 5, 0x37));           // lui t0, 0x30000
    let loop_pc = (code.len() * 4) as i32;
    code.push(enc_i(0, 10, 0b100, 6, 0x03));      // lbu t1, 0(a0)
    let beq_idx = code.len();
    code.push(0);                                 // beq t1, x0, done
    code.push(enc_s(0, 6, 5, 0b000, 0x23));       // sb t1, 0(t0)
    code.push(enc_i(1, 10, 0b000, 10, 0x13));     // addi a0, a0, 1
    let back_pc = (code.len() * 4) as i32;
    code.push(enc_j(loop_pc - back_pc, 0));       // j loop
    let done_pc = (code.len() * 4) as i32;
    code[beq_idx] = enc_b(done_pc - (beq_idx * 4) as i32, 0, 6, 0b000);
    code.push(enc_i(0, 1, 0b000, 0, 0x67));       // ret

    let rodata_pc = (code.len() * 4) as i32;
    code[addi_msg_idx] = enc_i(rodata_pc - (auipc_idx * 4) as i32, 10, 0b000, 10, 0x13);

    let mut bytes = words_to_le_bytes(&code);
    bytes.extend_from_slice(b"Hello from C!\n\0");
    while !bytes.len().is_multiple_of(4) {
        bytes.push(0);
    }
    bytes
}

// ---------------------------------------------------------------------------
// Levels 7.01 .. 7.10 + T7-SKIP
// ---------------------------------------------------------------------------

fn level_7_01_alu32() -> LevelSpec {
    let ports = vec![
        PortDef::input("a", 32),
        PortDef::input("b", 32),
        PortDef::input("funct3", 3),
        PortDef::input("sub_sra", 1),
        PortDef::output("y", 32),
    ];
    let vectors = vec![
        tv("add", 0, &[("a", 15, 32), ("b", 27, 32), ("funct3", 0b000, 3), ("sub_sra", 0, 1)], &[("y", 42, 32)]),
        tv("add_wrap", 0, &[("a", 0xFFFF_FFFF, 32), ("b", 1, 32), ("funct3", 0b000, 3), ("sub_sra", 0, 1)], &[("y", 0, 32)]),
        tv("sub", 0, &[("a", 10, 32), ("b", 25, 32), ("funct3", 0b000, 3), ("sub_sra", 1, 1)], &[("y", 0xFFFF_FFF1, 32)]),
        tv("sll_31", 0, &[("a", 1, 32), ("b", 31, 32), ("funct3", 0b001, 3), ("sub_sra", 0, 1)], &[("y", 0x8000_0000, 32)]),
        tv("slt_neg", 0, &[("a", 0xFFFF_FFFF, 32), ("b", 1, 32), ("funct3", 0b010, 3), ("sub_sra", 0, 1)], &[("y", 1, 32)]),
        tv("sltu_neg", 0, &[("a", 0xFFFF_FFFF, 32), ("b", 1, 32), ("funct3", 0b011, 3), ("sub_sra", 0, 1)], &[("y", 0, 32)]),
        tv("xor", 0, &[("a", 0xA5A5_5A5A, 32), ("b", 0xFFFF_0000, 32), ("funct3", 0b100, 3), ("sub_sra", 0, 1)], &[("y", 0x5A5A_5A5A, 32)]),
        tv("srl", 0, &[("a", 0x8000_0000, 32), ("b", 4, 32), ("funct3", 0b101, 3), ("sub_sra", 0, 1)], &[("y", 0x0800_0000, 32)]),
        tv("sra_neg", 0, &[("a", 0x8000_0000, 32), ("b", 4, 32), ("funct3", 0b101, 3), ("sub_sra", 1, 1)], &[("y", 0xF800_0000, 32)]),
        tv("or", 0, &[("a", 0x1200_0034, 32), ("b", 0x00AB_CD00, 32), ("funct3", 0b110, 3), ("sub_sra", 0, 1)], &[("y", 0x12AB_CD34, 32)]),
        tv("and", 0, &[("a", 0x1234_5678, 32), ("b", 0x00FF_00FF, 32), ("funct3", 0b111, 3), ("sub_sra", 0, 1)], &[("y", 0x0034_0078, 32)]),
    ];
    LevelSpec {
        id: LevelId::new("7.01"),
        tier: TierId::Tier7Machine32,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::Schematic],
        title: "The 32-Bit ALU".into(),
        subtitle: "RV32I Arithmetic, Shifts & Signed/Unsigned Compares".into(),
        summary: "Build the 32-bit RV32I ALU implementing ADD, SUB, SLL, SLT, SLTU, XOR, SRL, SRA, OR, and AND selected by `funct3` and `sub_sra`.".into(),
        lesson_markdown: "\
# Tier 7: The 32-bit Machine — RV32I ALU

Welcome to the final climb: building a real 32-bit **RV32IM** RISC-V processor that passes the official ISA test suite and boots **1993 DOOM**.

## RV32I ALU Table
| `funct3` | `sub_sra = 0` | `sub_sra = 1` |
|---|---|---|
| `3'b000` | `a + b` (ADD) | `a - b` (SUB) |
| `3'b001` | `a << b[4:0]` (SLL) | `a << b[4:0]` |
| `3'b010` | `$signed(a) < $signed(b)` (SLT) | SLT |
| `3'b011` | `a < b` (SLTU) | SLTU |
| `3'b100` | `a ^ b` (XOR) | XOR |
| `3'b101` | `a >> b[4:0]` (SRL) | `$signed(a) >>> b[4:0]` (SRA) |
| `3'b110` | `a | b` (OR) | OR |
| `3'b111` | `a & b` (AND) | AND |

Notice two RISC-V rules: shift amounts use **only `b[4:0]`** (5 bits), and `SLT` vs `SLTU` differ solely by `$signed(...)`!"
            .into(),
        concepts: vec!["32-bit ALU".into(), "Signed vs Unsigned Compare".into(), "Arithmetic Shift Right".into()],
        prerequisites: vec![LevelId::new("6.10")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("5-Bit Shift Amount", "Declare `wire [4:0] shamt = b[4:0];` so large immediate/register values never overshift."),
            ("Signed Operators", "In Verilog, use `$signed(a) < $signed(b)` for `SLT` and `$signed(a) >>> shamt` for `SRA`."),
            ("Ghost Blueprint", "One `always @(*)` block with `case (funct3)` and `sub_sra` selecting `a - b` and arithmetic right shift."),
            ("Worked RTL", "Complete RV32I ALU.", Some("\
module rv32_alu(
  input  [31:0] a, b,
  input  [2:0]  funct3,
  input         sub_sra,
  output reg [31:0] y
);
  wire [4:0] shamt = b[4:0];
  always @(*) begin
    case (funct3)
      3'b000:  y = sub_sra ? (a - b) : (a + b);
      3'b001:  y = a << shamt;
      3'b010:  y = {31'b0, $signed(a) < $signed(b)};
      3'b011:  y = {31'b0, a < b};
      3'b100:  y = a ^ b;
      3'b101:  y = sub_sra ? $signed(a) >>> shamt : (a >> shamt);
      3'b110:  y = a | b;
      default: y = a & b;
    endcase
  end
endmodule
")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors,
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("rv32_alu", &ports)),
            starter_verilog: Some(
                "module rv32_alu(\n  input  [31:0] a, b,\n  input  [2:0]  funct3,\n  input         sub_sra,\n  output reg [31:0] y\n);\n  // TODO: implement RV32I ALU operations\nendmodule\n".into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(64),
            par_delay: Some(8),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 80.0),
        xp_reward: 240,
    }
}

fn level_7_02_regfile32() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("we", 1),
        PortDef::input("rs1", 5),
        PortDef::input("rs2", 5),
        PortDef::input("rd", 5),
        PortDef::input("wdata", 32),
        PortDef::output("rs1_val", 32),
        PortDef::output("rs2_val", 32),
    ];
    let vectors = vec![
        tv("write_x0_ignored", 0, &[("we", 1, 1), ("rd", 0, 5), ("wdata", 0xDEAD_BEEF, 32), ("rs1", 0, 5), ("rs2", 0, 5)], &[("rs1_val", 0, 32), ("rs2_val", 0, 32)]),
        tv("write_x1", 1, &[("we", 1, 1), ("rd", 1, 5), ("wdata", 0x1234_5678, 32), ("rs1", 0, 5), ("rs2", 0, 5)], &[("rs1_val", 0, 32), ("rs2_val", 0, 32)]),
        tv("read_x1_write_x31", 2, &[("we", 1, 1), ("rd", 31, 5), ("wdata", 0xCAFE_BABE, 32), ("rs1", 1, 5), ("rs2", 0, 5)], &[("rs1_val", 0x1234_5678, 32), ("rs2_val", 0, 32)]),
        tv("read_both_we_low", 3, &[("we", 0, 1), ("rd", 1, 5), ("wdata", 0xFFFF_FFFF, 32), ("rs1", 1, 5), ("rs2", 31, 5)], &[("rs1_val", 0x1234_5678, 32), ("rs2_val", 0xCAFE_BABE, 32)]),
        tv("x1_unchanged", 4, &[("we", 0, 1), ("rd", 0, 5), ("wdata", 0, 32), ("rs1", 1, 5), ("rs2", 0, 5)], &[("rs1_val", 0x1234_5678, 32), ("rs2_val", 0, 32)]),
    ];
    LevelSpec {
        id: LevelId::new("7.02"),
        tier: TierId::Tier7Machine32,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::Schematic],
        title: "Thirty-Two Registers".into(),
        subtitle: "32x32 Unpacked Register Bank with Hardwired x0".into(),
        summary: "Build the 32x32-bit RV32 register file with two combinational read ports, synchronous write on `posedge clk`, and `x0` always zero.".into(),
        lesson_markdown: "\
# The 32x32 RISC-V Register File

RISC-V instructions read **two** registers (`rs1`, `rs2`) combinationally in the same cycle and commit **one** destination (`rd`) on `posedge clk`:

```verilog
reg [31:0] x [0:31];
assign rs1_val = (rs1 == 5'd0) ? 32'd0 : x[rs1];
assign rs2_val = (rs2 == 5'd0) ? 32'd0 : x[rs2];
```

## Golden Rule of `x0`
Any write with `rd == 5'd0` must be ignored (`if (we && rd != 5'd0)`), and reading `x0` always returns `32'd0`."
            .into(),
        concepts: vec!["Register File".into(), "Unpacked Verilog Arrays".into(), "Hardwired Zero (x0)".into()],
        prerequisites: vec![LevelId::new("7.01")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Array Declaration", "Declare `reg [31:0] x [0:31];` — BitLevel synthesizes unpacked arrays into a fast multi-port register bank."),
            ("Async Read, Sync Write", "Drive `rs1_val` and `rs2_val` with continuous `assign`, and update `x[rd] <= wdata;` inside `always @(posedge clk)`."),
            ("Ghost Blueprint", "Guard writes with `if (we && rd != 5'd0)` and mux `32'd0` when `rs1 == 0` or `rs2 == 0`."),
            ("Worked RTL", "Complete RV32 register file.", Some("\
module rv32_regfile(
  input         clk, we,
  input  [4:0]  rs1, rs2, rd,
  input  [31:0] wdata,
  output [31:0] rs1_val, rs2_val
);
  reg [31:0] x [0:31];
  assign rs1_val = (rs1 == 5'd0) ? 32'd0 : x[rs1];
  assign rs2_val = (rs2 == 5'd0) ? 32'd0 : x[rs2];
  always @(posedge clk) begin
    if (we && rd != 5'd0)
      x[rd] <= wdata;
  end
endmodule
")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors,
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("rv32_regfile", &ports)),
            starter_verilog: Some(
                "module rv32_regfile(\n  input         clk, we,\n  input  [4:0]  rs1, rs2, rd,\n  input  [31:0] wdata,\n  output [31:0] rs1_val, rs2_val\n);\n  reg [31:0] x [0:31];\n  // TODO: combinational reads with x0=0, synchronous write when we && rd != 0\nendmodule\n".into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(96),
            par_delay: Some(6),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 200.0),
        xp_reward: 240,
    }
}

fn level_7_03_decode32() -> LevelSpec {
    let ports = vec![
        PortDef::input("instr", 32),
        PortDef::output("opcode", 7),
        PortDef::output("rd", 5),
        PortDef::output("funct3", 3),
        PortDef::output("rs1", 5),
        PortDef::output("rs2", 5),
        PortDef::output("funct7", 7),
        PortDef::output("imm_i", 32),
        PortDef::output("imm_s", 32),
        PortDef::output("imm_b", 32),
        PortDef::output("imm_u", 32),
        PortDef::output("imm_j", 32),
    ];
    // Test instructions:
    // 1. addi x5, x6, -1        -> 0xFFF3_0293
    // 2. sw   x7, -4(x5)        -> 0xFE72_AE23
    // 3. beq  x1, x2, -8        -> 0xFE20_8CE3
    // 4. lui  x5, 0x30000       -> 0x3000_02B7
    // 5. jal  x1, -16           -> 0xFF1F_F0EF
    // 6. sub  x3, x1, x2        -> 0x4020_81B3
    let vectors = vec![
        tv(
            "addi_neg1",
            0,
            &[("instr", 0xFFF3_0293, 32)],
            &[
                ("opcode", 0x13, 7),
                ("rd", 5, 5),
                ("funct3", 0, 3),
                ("rs1", 6, 5),
                ("funct7", 0x7F, 7),
                ("imm_i", 0xFFFF_FFFF, 32),
            ],
        ),
        tv(
            "sw_neg4",
            0,
            &[("instr", 0xFE72_AE23, 32)],
            &[
                ("opcode", 0x23, 7),
                ("funct3", 2, 3),
                ("rs1", 5, 5),
                ("rs2", 7, 5),
                ("funct7", 0x7F, 7),
                ("imm_s", 0xFFFF_FFFC, 32),
            ],
        ),
        tv(
            "beq_neg8",
            0,
            &[("instr", 0xFE20_8CE3, 32)],
            &[
                ("opcode", 0x63, 7),
                ("funct3", 0, 3),
                ("rs1", 1, 5),
                ("rs2", 2, 5),
                ("imm_b", 0xFFFF_FFF8, 32),
            ],
        ),
        tv(
            "lui_mmio",
            0,
            &[("instr", 0x3000_02B7, 32)],
            &[
                ("opcode", 0x37, 7),
                ("rd", 5, 5),
                ("imm_u", 0x3000_0000, 32),
            ],
        ),
        tv(
            "jal_neg16",
            0,
            &[("instr", 0xFF1F_F0EF, 32)],
            &[
                ("opcode", 0x6F, 7),
                ("rd", 1, 5),
                ("imm_j", 0xFFFF_FFF0, 32),
            ],
        ),
        tv(
            "sub_rtype",
            0,
            &[("instr", 0x4020_81B3, 32)],
            &[
                ("opcode", 0x33, 7),
                ("rd", 3, 5),
                ("funct3", 0, 3),
                ("rs1", 1, 5),
                ("rs2", 2, 5),
                ("funct7", 0x20, 7),
            ],
        ),
    ];
    LevelSpec {
        id: LevelId::new("7.03"),
        tier: TierId::Tier7Machine32,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::Schematic],
        title: "Reading Instructions (Decoder & Immediates)".into(),
        subtitle: "RV32 Bitfields & Sign-Extended I/S/B/U/J Immediates".into(),
        summary: "Slice every RV32 instruction field (`opcode`, `rd`, `funct3`, `rs1`, `rs2`, `funct7`) and reconstruct all five 32-bit sign-extended immediates.".into(),
        lesson_markdown: "\
# RISC-V Instruction Formats & Immediates

Every RV32 instruction keeps `opcode`, `rd`, `funct3`, `rs1`, `rs2`, and `funct7` in fixed bit positions so register reads happen **before** decoding finishes!

| Immediate | Bit Construction | Sign Bit |
|---|---|---|
| `imm_i` | `{{20{instr[31]}}, instr[31:20]}` | `instr[31]` |
| `imm_s` | `{{20{instr[31]}}, instr[31:25], instr[11:7]}` | `instr[31]` |
| `imm_b` | `{{19{instr[31]}}, instr[31], instr[7], instr[30:25], instr[11:8], 1'b0}` | `instr[31]` |
| `imm_u` | `{instr[31:12], 12'b0}` | upper 20 |
| `imm_j` | `{{11{instr[31]}}, instr[31], instr[19:12], instr[20], instr[30:21], 1'b0}` | `instr[31]` |

Notice `B` and `J` immediates always end in `1'b0` because RISC-V branch/jump offsets encode multiples of 2 bytes!"
            .into(),
        concepts: vec!["RV32 Instruction Encoding".into(), "Immediate Sign Extension".into(), "Zero-Cost Wire Slicing".into()],
        prerequisites: vec![LevelId::new("7.02")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Fixed Bitfields", "`opcode = instr[6:0]`, `rd = instr[11:7]`, `funct3 = instr[14:12]`, `rs1 = instr[19:15]`, `rs2 = instr[24:20]`, `funct7 = instr[31:25]`."),
            ("Always Sign-Bit 31", "Every sign-extended RV32 immediate takes its sign bit from `instr[31]` so the sign hardware shares one path."),
            ("Ghost Blueprint", "Purely continuous `assign` wires — zero clock or gates required beyond bit routing."),
            ("Worked RTL", "Complete RV32 decoder & immediate unit.", Some("\
module rv32_decode(
  input  [31:0] instr,
  output [6:0]  opcode,
  output [4:0]  rd,
  output [2:0]  funct3,
  output [4:0]  rs1,
  output [4:0]  rs2,
  output [6:0]  funct7,
  output [31:0] imm_i, imm_s, imm_b, imm_u, imm_j
);
  assign opcode = instr[6:0];
  assign rd     = instr[11:7];
  assign funct3 = instr[14:12];
  assign rs1    = instr[19:15];
  assign rs2    = instr[24:20];
  assign funct7 = instr[31:25];
  assign imm_i  = {{20{instr[31]}}, instr[31:20]};
  assign imm_s  = {{20{instr[31]}}, instr[31:25], instr[11:7]};
  assign imm_b  = {{19{instr[31]}}, instr[31], instr[7], instr[30:25], instr[11:8], 1'b0};
  assign imm_u  = {instr[31:12], 12'b0};
  assign imm_j  = {{11{instr[31]}}, instr[31], instr[19:12], instr[20], instr[30:21], 1'b0};
endmodule
")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors,
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("rv32_decode", &ports)),
            starter_verilog: Some(
                "module rv32_decode(\n  input  [31:0] instr,\n  output [6:0]  opcode,\n  output [4:0]  rd,\n  output [2:0]  funct3,\n  output [4:0]  rs1,\n  output [4:0]  rs2,\n  output [6:0]  funct7,\n  output [31:0] imm_i, imm_s, imm_b, imm_u, imm_j\n);\n  // TODO: slice fields and sign-extend all 5 RV32 immediates\nendmodule\n".into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(24),
            par_delay: Some(2),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 320.0),
        xp_reward: 240,
    }
}

fn level_7_04_first_light() -> LevelSpec {
    let ports = rv32_bus_ports();
    let ref_rtl = "\
module rv32_core(
  input         clk,
  input         rst,
  input  [31:0] imem_data,
  input  [31:0] dmem_rdata,
  output [31:0] imem_addr,
  output [31:0] dmem_addr,
  output [31:0] dmem_wdata,
  output [3:0]  dmem_wmask,
  output        dmem_we
);
  reg [31:0] pc;
  assign imem_addr = pc;

  wire [6:0] opcode = imem_data[6:0];
  wire [4:0] rd     = imem_data[11:7];
  wire [4:0] rs1    = imem_data[19:15];
  wire [4:0] rs2    = imem_data[24:20];
  wire [31:0] imm_i = {{20{imem_data[31]}}, imem_data[31:20]};
  wire [31:0] imm_s = {{20{imem_data[31]}}, imem_data[31:25], imem_data[11:7]};
  wire [31:0] imm_u = {imem_data[31:12], 12'b0};

  reg [31:0] x [0:31];
  wire [31:0] rs1_val = (rs1 == 5'd0) ? 32'd0 : x[rs1];
  wire [31:0] rs2_val = (rs2 == 5'd0) ? 32'd0 : x[rs2];

  wire is_lui   = opcode == 7'b0110111;
  wire is_imm   = opcode == 7'b0010011;
  wire is_reg   = opcode == 7'b0110011;
  wire is_store = opcode == 7'b0100011;

  assign dmem_addr  = rs1_val + imm_s;
  assign dmem_wdata = rs2_val;
  assign dmem_wmask = 4'b1111;
  assign dmem_we    = is_store;

  wire [31:0] wb_val = is_lui ? imm_u
                     : is_imm ? (rs1_val + imm_i)
                     :          (rs1_val + rs2_val);
  wire        wb_we  = (is_lui | is_imm | is_reg) && (rd != 5'd0);

  always @(posedge clk) begin
    if (wb_we)
      x[rd] <= wb_val;
  end

  always @(posedge clk) begin
    if (rst)
      pc <= 32'd0;
    else
      pc <= pc + 32'd4;
  end
endmodule
";
    LevelSpec {
        id: LevelId::new("7.04"),
        tier: TierId::Tier7Machine32,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::Schematic],
        title: "First Light (ADDI / ADD / LUI Core)".into(),
        subtitle: "Your First Running 32-Bit Single-Cycle RISC-V Core".into(),
        summary: "Combine PC fetch, decoder, and register file onto the 9-port memory bus so your core executes `LUI`, `ADDI`, `ADD`, and `SW` in lockstep.".into(),
        lesson_markdown: "\
# First Light: Your 32-bit Core Boots

Time to connect the 32-bit ALU, Register File, and Decoder to the **Harvard Memory Bus**:

| Port | Direction | Role |
|---|---|---|
| `imem_addr` | Output | Current `pc` (combinational fetch returns `imem_data` same cycle) |
| `dmem_addr`, `dmem_wdata`, `dmem_wmask`, `dmem_we` | Output | Word-aligned data memory & MMIO store signals |
| `clk`, `rst` | Input | Rising clock commits `x[rd]`, `pc`, and any store with `dmem_we=1` |

For First Light, support `LUI` (`7'b0110111`), `ADDI` (`7'b0010011`), `ADD` (`7'b0110011`), and `SW` (`7'b0100011`) while advancing `pc <= pc + 32'd4` and keeping `x0 == 0`!"
            .into(),
        concepts: vec!["Single-Cycle RV32 Core".into(), "Harvard Bus Interface".into(), "Lockstep Verification".into()],
        prerequisites: vec![LevelId::new("7.03")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("PC Reset", "On `rst`, set `pc <= 32'd0`; otherwise `pc <= pc + 32'd4`."),
            ("Bus Store", "For `SW`, drive `dmem_addr = rs1_val + imm_s`, `dmem_wdata = rs2_val`, `dmem_wmask = 4'b1111`, and `dmem_we = 1'b1`."),
            ("Ghost Blueprint", "Mux `wb_val` among `imm_u`, `rs1_val + imm_i`, and `rs1_val + rs2_val`; write `x[rd]` only when `rd != 5'd0`."),
            ("Worked RTL", "Minimal First-Light RV32 core.", Some(ref_rtl)),
        ),
        verification_spec: VerificationSpec::Rv32Core {
            checks: vec![Rv32CheckKind::InlineProgram {
                name: "first_light_addi_add_lui".into(),
                program: first_light_program(),
                expected_console: Some("OK\n".into()),
                max_cycles: 500,
            }],
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("rv32_core", &ports)),
            starter_verilog: Some(core_starter_verilog("7.04 First Light: implement LUI, ADDI, ADD, SW and pc + 4.")),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(220),
            par_cycles: Some(64),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 440.0),
        xp_reward: 280,
    }
}

fn level_7_05_branches_jumps() -> LevelSpec {
    let ports = rv32_bus_ports();
    let ref_rtl = "\
module rv32_core(
  input         clk,
  input         rst,
  input  [31:0] imem_data,
  input  [31:0] dmem_rdata,
  output [31:0] imem_addr,
  output [31:0] dmem_addr,
  output [31:0] dmem_wdata,
  output [3:0]  dmem_wmask,
  output        dmem_we
);
  localparam OP_LUI    = 7'b0110111;
  localparam OP_AUIPC  = 7'b0010111;
  localparam OP_JAL    = 7'b1101111;
  localparam OP_JALR   = 7'b1100111;
  localparam OP_BRANCH = 7'b1100011;
  localparam OP_STORE  = 7'b0100011;
  localparam OP_IMM    = 7'b0010011;
  localparam OP_REG    = 7'b0110011;

  reg [31:0] pc;
  assign imem_addr = pc;
  wire [31:0] pc_plus4 = pc + 32'd4;
  wire [31:0] instr = imem_data;

  wire [6:0] opcode = instr[6:0];
  wire [4:0] rd     = instr[11:7];
  wire [2:0] funct3 = instr[14:12];
  wire [4:0] rs1    = instr[19:15];
  wire [4:0] rs2    = instr[24:20];

  wire [31:0] imm_i = {{20{instr[31]}}, instr[31:20]};
  wire [31:0] imm_s = {{20{instr[31]}}, instr[31:25], instr[11:7]};
  wire [31:0] imm_b = {{19{instr[31]}}, instr[31], instr[7], instr[30:25], instr[11:8], 1'b0};
  wire [31:0] imm_u = {instr[31:12], 12'b0};
  wire [31:0] imm_j = {{11{instr[31]}}, instr[31], instr[19:12], instr[20], instr[30:21], 1'b0};

  reg [31:0] x [0:31];
  wire [31:0] rs1_val = (rs1 == 5'd0) ? 32'd0 : x[rs1];
  wire [31:0] rs2_val = (rs2 == 5'd0) ? 32'd0 : x[rs2];

  wire is_reg = opcode == OP_REG;
  wire [31:0] alu_b = is_reg ? rs2_val : imm_i;
  wire [4:0]  shamt = alu_b[4:0];
  reg [31:0] alu_out;
  always @(*) begin
    case (funct3)
      3'b000:  alu_out = (is_reg & instr[30]) ? rs1_val - alu_b : rs1_val + alu_b;
      3'b001:  alu_out = rs1_val << shamt;
      3'b010:  alu_out = {31'b0, $signed(rs1_val) < $signed(alu_b)};
      3'b011:  alu_out = {31'b0, rs1_val < alu_b};
      3'b100:  alu_out = rs1_val ^ alu_b;
      3'b101:  alu_out = instr[30] ? $signed(rs1_val) >>> shamt : rs1_val >> shamt;
      3'b110:  alu_out = rs1_val | alu_b;
      default: alu_out = rs1_val & alu_b;
    endcase
  end

  reg take_br;
  always @(*) begin
    case (funct3)
      3'b000:  take_br = rs1_val == rs2_val;
      3'b001:  take_br = rs1_val != rs2_val;
      3'b100:  take_br = $signed(rs1_val) < $signed(rs2_val);
      3'b101:  take_br = $signed(rs1_val) >= $signed(rs2_val);
      3'b110:  take_br = rs1_val < rs2_val;
      3'b111:  take_br = rs1_val >= rs2_val;
      default: take_br = 1'b0;
    endcase
  end

  reg [31:0] next_pc;
  always @(*) begin
    case (opcode)
      OP_JAL:  next_pc = pc + imm_j;
      OP_JALR: next_pc = (rs1_val + imm_i) & ~32'd1;
      default: next_pc = ((opcode == OP_BRANCH) & take_br) ? (pc + imm_b) : pc_plus4;
    endcase
  end

  assign dmem_addr  = rs1_val + imm_s;
  assign dmem_wdata = rs2_val;
  assign dmem_wmask = 4'b1111;
  assign dmem_we    = opcode == OP_STORE;

  reg [31:0] rd_val;
  reg        rd_we;
  always @(*) begin
    rd_we = 1'b1;
    case (opcode)
      OP_LUI:          rd_val = imm_u;
      OP_AUIPC:        rd_val = pc + imm_u;
      OP_JAL, OP_JALR: rd_val = pc_plus4;
      OP_IMM, OP_REG:  rd_val = alu_out;
      default: begin rd_val = 32'd0; rd_we = 1'b0; end
    endcase
  end

  always @(posedge clk) begin
    if (rd_we && rd != 5'd0) x[rd] <= rd_val;
  end
  always @(posedge clk) begin
    if (rst) pc <= 32'd0;
    else     pc <= next_pc;
  end
endmodule
";
    LevelSpec {
        id: LevelId::new("7.05"),
        tier: TierId::Tier7Machine32,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::Schematic],
        title: "Making Decisions (Branches & Jumps)".into(),
        subtitle: "RV32I ALU/Shifts + BEQ/BNE/BLT/BGE/BLTU/BGEU + JAL/JALR/AUIPC".into(),
        summary: "Complete all RV32I ALU/shift ops plus conditional branches, `AUIPC`, `JAL`, and `JALR` to pass the `imm`, `alu`, `shift`, `branch`, and `jump` test suites.".into(),
        lesson_markdown: "\
# Making Decisions: Control Flow in RV32I

To run loops and function calls, expand your core with:
1. Full RV32I `OP_IMM` and `OP_REG` ALU/shift instructions (`instr[30]` differentiates `SUB`/`SRA` from `ADD`/`SRL`, except `OP_IMM` has no `SUBI`).
2. `AUIPC` (`rd = pc + imm_u`), `JAL` (`rd = pc + 4; next_pc = pc + imm_j`), and `JALR` (`rd = pc + 4; next_pc = (rs1 + imm_i) & ~32'd1`).
3. All six `OP_BRANCH` conditions: `BEQ`, `BNE`, `BLT`, `BGE`, `BLTU`, `BGEU`."
            .into(),
        concepts: vec!["Conditional Branches".into(), "JAL & JALR Link Return".into(), "PC-Relative Addressing".into()],
        prerequisites: vec![LevelId::new("7.04")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("JALR Bit-0 Mask", "`JALR` clears bit 0 of the computed target: `(rs1_val + imm_i) & ~32'd1`, even when `rd == rs1`!"),
            ("No SUBI in RV32I", "Gate `SUB` with `(opcode == OP_REG) & instr[30]` so `ADDI` with negative bit-30 immediates still adds!"),
            ("Ghost Blueprint", "Compute `pc_plus4 = pc + 32'd4` once, link it for `JAL`/`JALR`, and select `next_pc` before the clock edge."),
            ("Worked RTL", "RV32I core without loads/muldiv.", Some(ref_rtl)),
        ),
        verification_spec: VerificationSpec::Rv32Core {
            checks: vec![Rv32CheckKind::KitGroups {
                groups: vec![
                    "imm".into(),
                    "alu".into(),
                    "shift".into(),
                    "branch".into(),
                    "jump".into(),
                ],
                max_cycles: 200_000,
            }],
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("rv32_core", &ports)),
            starter_verilog: Some(core_starter_verilog("7.05 Branches & Jumps: add full RV32I ALU, AUIPC, JAL/JALR, and branches.")),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(420),
            par_cycles: Some(5_000),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 560.0),
        xp_reward: 300,
    }
}

fn level_7_06_load_store_lanes() -> LevelSpec {
    let ports = rv32_bus_ports();
    let ref_rtl = "\
module rv32_core(
  input         clk,
  input         rst,
  input  [31:0] imem_data,
  input  [31:0] dmem_rdata,
  output [31:0] imem_addr,
  output [31:0] dmem_addr,
  output [31:0] dmem_wdata,
  output [3:0]  dmem_wmask,
  output        dmem_we
);
  localparam OP_LUI    = 7'b0110111;
  localparam OP_AUIPC  = 7'b0010111;
  localparam OP_JAL    = 7'b1101111;
  localparam OP_JALR   = 7'b1100111;
  localparam OP_BRANCH = 7'b1100011;
  localparam OP_LOAD   = 7'b0000011;
  localparam OP_STORE  = 7'b0100011;
  localparam OP_IMM    = 7'b0010011;
  localparam OP_REG    = 7'b0110011;

  reg [31:0] pc;
  assign imem_addr = pc;
  wire [31:0] pc_plus4 = pc + 32'd4;
  wire [31:0] instr = imem_data;

  wire [6:0] opcode = instr[6:0];
  wire [4:0] rd     = instr[11:7];
  wire [2:0] funct3 = instr[14:12];
  wire [4:0] rs1    = instr[19:15];
  wire [4:0] rs2    = instr[24:20];

  wire [31:0] imm_i = {{20{instr[31]}}, instr[31:20]};
  wire [31:0] imm_s = {{20{instr[31]}}, instr[31:25], instr[11:7]};
  wire [31:0] imm_b = {{19{instr[31]}}, instr[31], instr[7], instr[30:25], instr[11:8], 1'b0};
  wire [31:0] imm_u = {instr[31:12], 12'b0};
  wire [31:0] imm_j = {{11{instr[31]}}, instr[31], instr[19:12], instr[20], instr[30:21], 1'b0};

  reg [31:0] x [0:31];
  wire [31:0] rs1_val = (rs1 == 5'd0) ? 32'd0 : x[rs1];
  wire [31:0] rs2_val = (rs2 == 5'd0) ? 32'd0 : x[rs2];

  wire is_reg   = opcode == OP_REG;
  wire is_store = opcode == OP_STORE;
  wire [31:0] alu_b = is_reg ? rs2_val : imm_i;
  wire [4:0]  shamt = alu_b[4:0];
  reg [31:0] alu_out;
  always @(*) begin
    case (funct3)
      3'b000:  alu_out = (is_reg & instr[30]) ? rs1_val - alu_b : rs1_val + alu_b;
      3'b001:  alu_out = rs1_val << shamt;
      3'b010:  alu_out = {31'b0, $signed(rs1_val) < $signed(alu_b)};
      3'b011:  alu_out = {31'b0, rs1_val < alu_b};
      3'b100:  alu_out = rs1_val ^ alu_b;
      3'b101:  alu_out = instr[30] ? $signed(rs1_val) >>> shamt : rs1_val >> shamt;
      3'b110:  alu_out = rs1_val | alu_b;
      default: alu_out = rs1_val & alu_b;
    endcase
  end

  reg take_br;
  always @(*) begin
    case (funct3)
      3'b000:  take_br = rs1_val == rs2_val;
      3'b001:  take_br = rs1_val != rs2_val;
      3'b100:  take_br = $signed(rs1_val) < $signed(rs2_val);
      3'b101:  take_br = $signed(rs1_val) >= $signed(rs2_val);
      3'b110:  take_br = rs1_val < rs2_val;
      3'b111:  take_br = rs1_val >= rs2_val;
      default: take_br = 1'b0;
    endcase
  end

  reg [31:0] next_pc;
  always @(*) begin
    case (opcode)
      OP_JAL:  next_pc = pc + imm_j;
      OP_JALR: next_pc = (rs1_val + imm_i) & ~32'd1;
      default: next_pc = ((opcode == OP_BRANCH) & take_br) ? (pc + imm_b) : pc_plus4;
    endcase
  end

  wire [31:0] mem_addr = rs1_val + (is_store ? imm_s : imm_i);
  wire [1:0]  byte_off = mem_addr[1:0];
  assign dmem_addr  = mem_addr;
  assign dmem_we    = is_store;
  assign dmem_wdata = funct3[1] ? rs2_val : funct3[0] ? {2{rs2_val[15:0]}} : {4{rs2_val[7:0]}};
  assign dmem_wmask = funct3[1] ? 4'b1111 : funct3[0] ? (4'b0011 << byte_off) : (4'b0001 << byte_off);

  wire [31:0] load_word = dmem_rdata >> {byte_off, 3'b000};
  reg [31:0] load_val;
  always @(*) begin
    case (funct3)
      3'b000:  load_val = {{24{load_word[7]}}, load_word[7:0]};
      3'b001:  load_val = {{16{load_word[15]}}, load_word[15:0]};
      3'b100:  load_val = {24'b0, load_word[7:0]};
      3'b101:  load_val = {16'b0, load_word[15:0]};
      default: load_val = dmem_rdata;
    endcase
  end

  reg [31:0] rd_val;
  reg        rd_we;
  always @(*) begin
    rd_we = 1'b1;
    case (opcode)
      OP_LUI:          rd_val = imm_u;
      OP_AUIPC:        rd_val = pc + imm_u;
      OP_JAL, OP_JALR: rd_val = pc_plus4;
      OP_LOAD:         rd_val = load_val;
      OP_IMM, OP_REG:  rd_val = alu_out;
      default: begin rd_val = 32'd0; rd_we = 1'b0; end
    endcase
  end

  always @(posedge clk) begin
    if (rd_we && rd != 5'd0) x[rd] <= rd_val;
  end
  always @(posedge clk) begin
    if (rst) pc <= 32'd0;
    else     pc <= next_pc;
  end
endmodule
";
    LevelSpec {
        id: LevelId::new("7.06"),
        tier: TierId::Tier7Machine32,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::Schematic],
        title: "Talking to Memory (Loads & Stores)".into(),
        subtitle: "Byte Lanes, Sign-Extended Loads (LB/LH/LW/LBU/LHU) & SB/SH/SW".into(),
        summary: "Implement sub-word byte/halfword memory lanes (`dmem_wmask` and read byte shifting) to pass the `load`, `store`, and `x0` test suites.".into(),
        lesson_markdown: "\
# Word-Aligned Bus, Byte-Granular Memory

The bus returns the entire aligned 32-bit word containing `dmem_addr`, and writes individual bytes selected by `dmem_wmask[3:0]`:

- **Stores (`SB`, `SH`, `SW`):** replicate the byte (`{4{rs2[7:0]}}`) or halfword (`{2{rs2[15:0]}}`) across lanes and shift `4'b0001` / `4'b0011` left by `byte_off = dmem_addr[1:0]`.
- **Loads (`LB`, `LH`, `LW`, `LBU`, `LHU`):** shift `dmem_rdata >> {byte_off, 3'b000}`, then sign- or zero-extend bits `[7:0]` / `[15:0]`."
            .into(),
        concepts: vec!["Byte Lane Strobes".into(), "Sign vs Zero Extension".into(), "Little-Endian Word Bus".into()],
        prerequisites: vec![LevelId::new("7.05")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Address Source", "`mem_addr = rs1_val + (is_store ? imm_s : imm_i)` — stores use S-immediates, loads use I-immediates!"),
            ("Byte Shift", "`dmem_rdata >> {byte_off, 3'b000}` shifts by `0, 8, 16, 24` bits in one wire concatenation."),
            ("Ghost Blueprint", "Handle `LB`, `LH`, `LW`, `LBU`, `LHU` in `load_val`, and `SB`, `SH`, `SW` via `dmem_wmask` + replicated `dmem_wdata`."),
            ("Worked RTL", "Complete RV32I core.", Some(ref_rtl)),
        ),
        verification_spec: VerificationSpec::Rv32Core {
            checks: vec![Rv32CheckKind::KitGroups {
                groups: vec!["x0".into(), "load".into(), "store".into()],
                max_cycles: 200_000,
            }],
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("rv32_core", &ports)),
            starter_verilog: Some(core_starter_verilog("7.06 Loads & Stores: implement LB/LH/LW/LBU/LHU and SB/SH/SW byte lanes.")),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(500),
            par_cycles: Some(5_000),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 680.0),
        xp_reward: 320,
    }
}

fn level_7_07_muldiv32() -> LevelSpec {
    let ports = vec![
        PortDef::input("rs1_val", 32),
        PortDef::input("rs2_val", 32),
        PortDef::input("funct3", 3),
        PortDef::output("muldiv_out", 32),
    ];
    // Test all 8 RV32M funct3 operations + RISC-V corner cases:
    // 0: MUL, 1: MULH, 2: MULHSU, 3: MULHU, 4: DIV, 5: DIVU, 6: REM, 7: REMU
    let vectors = vec![
        tv("mul_basic", 0, &[("rs1_val", 0xFFFF_FFFB, 32), ("rs2_val", 7, 32), ("funct3", 0, 3)], &[("muldiv_out", 0xFFFF_FFDD, 32)]),
        tv("mulh_neg_neg", 0, &[("rs1_val", 0x8000_0000, 32), ("rs2_val", 0x8000_0000, 32), ("funct3", 1, 3)], &[("muldiv_out", 0x4000_0000, 32)]),
        tv("mulhsu_neg_pos", 0, &[("rs1_val", 0xFFFF_FFFF, 32), ("rs2_val", 0x8000_0000, 32), ("funct3", 2, 3)], &[("muldiv_out", 0xFFFF_FFFF, 32)]),
        tv("mulhu_max", 0, &[("rs1_val", 0xFFFF_FFFF, 32), ("rs2_val", 0xFFFF_FFFF, 32), ("funct3", 3, 3)], &[("muldiv_out", 0xFFFF_FFFE, 32)]),
        tv("div_signed", 0, &[("rs1_val", (-7i32) as u32 as u64, 32), ("rs2_val", 2, 32), ("funct3", 4, 3)], &[("muldiv_out", (-3i32) as u32 as u64, 32)]),
        tv("div_by_zero", 0, &[("rs1_val", (-7i32) as u32 as u64, 32), ("rs2_val", 0, 32), ("funct3", 4, 3)], &[("muldiv_out", 0xFFFF_FFFF, 32)]),
        tv("div_overflow", 0, &[("rs1_val", 0x8000_0000, 32), ("rs2_val", 0xFFFF_FFFF, 32), ("funct3", 4, 3)], &[("muldiv_out", 0x8000_0000, 32)]),
        tv("divu_by_zero", 0, &[("rs1_val", 123, 32), ("rs2_val", 0, 32), ("funct3", 5, 3)], &[("muldiv_out", 0xFFFF_FFFF, 32)]),
        tv("rem_signed", 0, &[("rs1_val", (-7i32) as u32 as u64, 32), ("rs2_val", 2, 32), ("funct3", 6, 3)], &[("muldiv_out", (-1i32) as u32 as u64, 32)]),
        tv("rem_by_zero", 0, &[("rs1_val", (-7i32) as u32 as u64, 32), ("rs2_val", 0, 32), ("funct3", 6, 3)], &[("muldiv_out", (-7i32) as u32 as u64, 32)]),
        tv("rem_overflow", 0, &[("rs1_val", 0x8000_0000, 32), ("rs2_val", 0xFFFF_FFFF, 32), ("funct3", 6, 3)], &[("muldiv_out", 0, 32)]),
        tv("remu_basic", 0, &[("rs1_val", 100, 32), ("rs2_val", 7, 32), ("funct3", 7, 3)], &[("muldiv_out", 2, 32)]),
        tv("remu_by_zero", 0, &[("rs1_val", 100, 32), ("rs2_val", 0, 32), ("funct3", 7, 3)], &[("muldiv_out", 100, 32)]),
    ];
    LevelSpec {
        id: LevelId::new("7.07"),
        tier: TierId::Tier7Machine32,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::Schematic],
        title: "Multiply & Divide (RV32M Extension)".into(),
        subtitle: "64-Bit Sign/Zero-Extended Products & Exact RISC-V Division Semantics".into(),
        summary: "Build the RV32M multiplier/divider supporting `MUL`, `MULH`, `MULHSU`, `MULHU`, `DIV`, `DIVU`, `REM`, and `REMU` with RISC-V zero/overflow rules.".into(),
        lesson_markdown: "\
# The M Extension (RV32M)

Doom's fixed-point math (`FixedMul`, `FixedDiv`) relies heavily on 32x32->64 multiplication and hardware division (`*`, `/`, `%`):

| `funct3` | Instruction | Specification |
|---|---|---|
| `3'b000` | `MUL` | Low 32 bits of `rs1 * rs2` |
| `3'b001` | `MULH` | High 32 bits of signed x signed |
| `3'b010` | `MULHSU` | High 32 bits of signed x unsigned |
| `3'b011` | `MULHU` | High 32 bits of unsigned x unsigned |
| `3'b100`/`101` | `DIV` / `DIVU` | `x / 0 -> -1` (signed) or `2^32 - 1` (unsigned); `INT_MIN / -1 -> INT_MIN` |
| `3'b110`/`111` | `REM` / `REMU` | `x % 0 -> x`; `INT_MIN % -1 -> 0` |

**Tip:** Widening both operands to 64 bits lets one 64x64 multiplier serve all four `MUL*` variants!"
            .into(),
        concepts: vec!["64-bit Multiplier Widening".into(), "Signed vs Unsigned Division".into(), "RISC-V Overflow Semantics".into()],
        prerequisites: vec![LevelId::new("7.06")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Single 64-Bit Product", "Sign-extend `a_wide` when `funct3 == 1 || funct3 == 2`, and `b_wide` when `funct3 == 1`."),
            ("Hardware Div Cells", "BitLevel's word-level Verilog `/` and `%` cells already obey RISC-V divide-by-zero and `INT_MIN / -1` rules."),
            ("Ghost Blueprint", "Compute `product = a_wide * b_wide` once, then `case (funct3)` among `product[31:0]`, `product[63:32]`, and `$signed`/unsigned `/` and `%`."),
            ("Worked RTL", "Complete RV32M mul/div unit.", Some("\
module rv32_muldiv(
  input  [31:0] rs1_val,
  input  [31:0] rs2_val,
  input  [2:0]  funct3,
  output reg [31:0] muldiv_out
);
  wire a_signed = (funct3 == 3'b001) | (funct3 == 3'b010);
  wire b_signed = (funct3 == 3'b001);
  wire [63:0] a_wide  = {{32{a_signed & rs1_val[31]}}, rs1_val};
  wire [63:0] b_wide  = {{32{b_signed & rs2_val[31]}}, rs2_val};
  wire [63:0] product = a_wide * b_wide;

  always @(*) begin
    case (funct3)
      3'b000:  muldiv_out = product[31:0];
      3'b100:  muldiv_out = $signed(rs1_val) / $signed(rs2_val);
      3'b101:  muldiv_out = rs1_val / rs2_val;
      3'b110:  muldiv_out = $signed(rs1_val) % $signed(rs2_val);
      3'b111:  muldiv_out = rs1_val % rs2_val;
      default: muldiv_out = product[63:32];
    endcase
  end
endmodule
")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors,
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("rv32_muldiv", &ports)),
            starter_verilog: Some(
                "module rv32_muldiv(\n  input  [31:0] rs1_val, rs2_val,\n  input  [2:0]  funct3,\n  output reg [31:0] muldiv_out\n);\n  // TODO: implement MUL, MULH, MULHSU, MULHU, DIV, DIVU, REM, REMU\nendmodule\n".into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(48),
            par_delay: Some(8),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 800.0),
        xp_reward: 320,
    }
}

fn all_kit_groups() -> Vec<String> {
    [
        "alu", "branch", "div", "imm", "jump", "load", "mul", "shift", "store", "x0",
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}

fn level_7_08_rv32im_kit() -> LevelSpec {
    let ports = rv32_bus_ports();
    LevelSpec {
        id: LevelId::new("7.08"),
        tier: TierId::Tier7Machine32,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::Schematic],
        title: "The Test Kit (Full RV32IM Suite)".into(),
        subtitle: "Pass All 10 Official RV32IM Compliance Programs in Lockstep".into(),
        summary: "Integrate the M-extension unit into `rv32_core` (`funct7 == 7'b0000001`) and pass all 10 RV32IM lockstep verification programs.".into(),
        lesson_markdown: "\
# Full RV32IM Lockstep Certification

Wire your M-extension multiplier/divider into `rv32_core` whenever `opcode == 7'b0110011 && funct7 == 7'b0000001`.

Pressing **Verify** runs **all 10 RV32IM compliance binaries** (`alu`, `branch`, `div`, `imm`, `jump`, `load`, `mul`, `shift`, `store`, `x0`) in lockstep against BitLevel's golden RV32IM model and pinpoints the exact PC and instruction on any mismatch!"
            .into(),
        concepts: vec!["RV32IM ISA Integration".into(), "Lockstep Reference Checking".into(), "Compliance Verification".into()],
        prerequisites: vec![LevelId::new("7.07")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Selecting MulDiv", "`wire is_muldiv = (opcode == 7'b0110011) & (funct7 == 7'b0000001);`"),
            ("Writeback Mux", "For `OP_REG`, write `is_muldiv ? muldiv_out : alu_out` to `x[rd]`."),
            ("Ghost Blueprint", "Keep `7.06` intact and add the `is_muldiv` branch in the `OP_REG` writeback path."),
            ("Worked RTL", "Complete RV32IM single-cycle core.", Some(REFERENCE_RV32IM_CORE)),
        ),
        verification_spec: VerificationSpec::Rv32Core {
            checks: vec![Rv32CheckKind::KitGroups {
                groups: all_kit_groups(),
                max_cycles: 500_000,
            }],
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("rv32_core", &ports)),
            starter_verilog: Some(core_starter_verilog("7.08 Full RV32IM Core: combine RV32I + RV32M (funct7 == 7'b0000001).")),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(600),
            par_cycles: Some(15_000),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 920.0),
        xp_reward: 400,
    }
}

fn level_7_09_hello_from_c() -> LevelSpec {
    let ports = rv32_bus_ports();
    LevelSpec {
        id: LevelId::new("7.09"),
        tier: TierId::Tier7Machine32,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::Schematic],
        title: "Hello from C".into(),
        subtitle: "Executing Compiled C ABI Calls, Stack Frames & Console MMIO".into(),
        summary: "Run a compiled C-ABI program (`sp` stack frame, `auipc` string literal, `mul`, `lbu`/`sb` console loop) and print `Hello from C!` cleanly.".into(),
        lesson_markdown: "\
# Running Real Compiled C Code

Before booting the 400 KB Doom binary, your CPU runs a compiled C-ABI program:
1. Initializes stack pointer `sp` (`lui sp, 0x00100`).
2. Saves `ra` on the stack (`addi sp, sp, -16; sw ra, 12(sp)`).
3. Resolves `.rodata` with `auipc + addi`, calls `put_str` via `jal`, streams bytes to MMIO console `0x3000_0000` with `lbu` + `sb`, verifies `mul`, and returns via `jalr` to halt with `0`."
            .into(),
        concepts: vec!["RISC-V C Calling Convention".into(), "PC-Relative .rodata".into(), "MMIO Character Console".into()],
        prerequisites: vec![LevelId::new("7.08")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Check AUIPC", "`OP_AUIPC` (`7'b0010111`) writes `pc + imm_u` — C compilers emit `auipc` + `addi` for every string pointer."),
            ("Check Stack Loads", "Stack variables use negative offsets on `sp` (`lw ra, 12(sp)` / `sw ra, 12(sp)`)."),
            ("Ghost Blueprint", "Your `7.08` RV32IM core already implements every instruction needed for real C code!"),
            ("Worked RTL", "Complete RV32IM single-cycle core.", Some(REFERENCE_RV32IM_CORE)),
        ),
        verification_spec: VerificationSpec::Rv32Core {
            checks: vec![Rv32CheckKind::InlineProgram {
                name: "hello_from_c".into(),
                program: hello_from_c_program(),
                expected_console: Some("Hello from C!\n".into()),
                max_cycles: 5_000,
            }],
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("rv32_core", &ports)),
            starter_verilog: Some(core_starter_verilog("7.09 Hello from C: verify your RV32IM core executes C stack frames & MMIO console output.")),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(600),
            par_cycles: Some(500),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 1040.0),
        xp_reward: 450,
    }
}

fn level_7_10_doom() -> LevelSpec {
    let ports = rv32_bus_ports();
    LevelSpec {
        id: LevelId::new("7.10"),
        tier: TierId::Tier7Machine32,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::Schematic],
        title: "DOOM".into(),
        subtitle: "Boot 1993 Doom on Your Own 32-Bit RISC-V CPU".into(),
        summary: "Verify all 10 RV32IM compliance tests and boot the real `doomgeneric` cartridge on your CPU inside the Cranelift JIT Doom machine.".into(),
        lesson_markdown: "\
# Campaign Finale: DOOM on Your CPU

Every gate, adder, mux, flip-flop, array, and decoder across Tiers 1–7 leads here: your own RV32IM CPU running the **1993 Doom** engine compiled for RISC-V.

## How Verification Works
1. First, your CPU passes all 10 RV32IM compliance suites in lockstep.
2. Next, your CPU boots the real `doomgeneric` binary via BitLevel's **Cranelift JIT Turbo Simulator** (~23 MHz!):
   - **With `DOOM1.WAD` loaded:** succeeds once Doom renders its first in-game frame to the `320x200` framebuffer!
   - **Without a WAD file:** succeeds once your CPU executes Doom's entire C runtime, allocator (`Z_Init`), and WAD loader cleanly until Doom reports `IWAD file 'doom1.wad' not found!`."
            .into(),
        concepts: vec!["System-on-Chip Boot".into(), "JIT Hardware Simulation".into(), "Doom on Custom Silicon".into()],
        prerequisites: vec![LevelId::new("7.09")],
        unlocks_components: vec![],
        unlocks_tools: vec!["DoomMachineBench".into()],
        ports: ports.clone(),
        hints: four_hints(
            ("Lockstep First", "Always inspect any failing kit suite first — Doom executes ~618,000 instructions just to initialize `Z_Init`."),
            ("No Latch Warnings", "Ensure `dmem_we`, `rd_we`, and `next_pc` assign defaults on every path so Turbo/JIT simulates deterministically."),
            ("Ghost Blueprint", "Full single-cycle `rv32_core` driving `imem_addr`, `dmem_addr`, `dmem_wdata`, `dmem_wmask`, and `dmem_we`."),
            ("Reference RV32IM Core", "Complete verified `rv32_core` capable of running playable Doom.", Some(REFERENCE_RV32IM_CORE)),
        ),
        verification_spec: VerificationSpec::Rv32Core {
            checks: vec![
                Rv32CheckKind::KitGroups {
                    groups: all_kit_groups(),
                    max_cycles: 500_000,
                },
                // ponytail: verify runs this synchronously on the UI thread and never loads a WAD,
                // so only the ~618k-instruction no-WAD boot applies; 20M leaves ~30x headroom for
                // multi-cycle CPUs. Move verify off the UI thread before raising it.
                Rv32CheckKind::DoomBoot {
                    max_cycles: 20_000_000,
                },
            ],
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("rv32_core", &ports)),
            starter_verilog: Some(core_starter_verilog("7.10 DOOM Capstone: boot doomgeneric on your own RV32IM CPU.")),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(600),
            par_cycles: Some(1_000_000),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 1160.0),
        xp_reward: 1000,
    }
}

fn trial_t7_skip() -> LevelSpec {
    let ports = rv32_bus_ports();
    LevelSpec {
        id: LevelId::new("T7-SKIP"),
        tier: TierId::Tier7Machine32,
        track: LevelTrack::PlacementTrial,
        mode: LevelMode::FastTrackTrial,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::Schematic],
        title: "Fast-Track Trial: RV32IM Core Readiness".into(),
        subtitle: "Unlock All Tier 7 Missions & Doom Capstone Immediately".into(),
        summary: "Already built an RV32IM core? Pass all 10 RV32IM compliance tests in lockstep to unlock every Tier 7 level including DOOM.".into(),
        lesson_markdown: "\
# Tier 7 Fast-Track Placement Trial

Submit a complete 9-port `rv32_core` passing all 10 RV32IM lockstep compliance programs (`alu`, `branch`, `div`, `imm`, `jump`, `load`, `mul`, `shift`, `store`, `x0`) to unlock the entire **Tier 7: The 32-bit Machine** track immediately!"
            .into(),
        concepts: vec!["RV32IM Compliance".into(), "Fast-Track Verification".into(), "Full Core Readiness".into()],
        prerequisites: vec![LevelId::new("T6-SKIP")],
        unlocks_components: vec![],
        unlocks_tools: vec!["DoomMachineBench".into()],
        ports: ports.clone(),
        hints: four_hints(
            ("Bus Contract", "Use the 9-port Harvard interface: combinational `imem_data`/`dmem_rdata`, clocked `x[rd]`/`pc`/stores."),
            ("Division Semantics", "Keep `lower_arithmetic_to_gates` off (automatic in Tier 7) and rely on `/`, `%` with 64-bit widened `MULH*`."),
            ("Ghost Blueprint", "Combine RV32I base + byte-lane load/store + RV32M mul/div inside `rv32_core`."),
            ("Reference RV32IM Core", "Complete verified `rv32_core`.", Some(REFERENCE_RV32IM_CORE)),
        ),
        verification_spec: VerificationSpec::Rv32Core {
            checks: vec![Rv32CheckKind::KitGroups {
                groups: all_kit_groups(),
                max_cycles: 500_000,
            }],
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("rv32_core", &ports)),
            starter_verilog: Some(core_starter_verilog("T7-SKIP: submit a complete RV32IM rv32_core to unlock all Tier 7 levels.")),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(600),
            par_cycles: Some(15_000),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 20.0),
        xp_reward: 600,
    }
}
