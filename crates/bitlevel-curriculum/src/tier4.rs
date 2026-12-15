//! Tier 4: CPU Architecture & Custom ISA (`BL-16` 16-Bit Load/Store RISC)
//! (10 Core Spine + 2 Side-Quests + 1 Fast-Track Trial = 13 levels).

use crate::catalog::starter_schematic_from_ports;
use crate::model::{
    four_hints, tv, CpuProgramExpectation, LevelSpec, MedalThresholds, StarterTemplates,
    TechTreePos, VerificationSpec,
};
use bitlevel_core::{LevelId, LevelMode, LevelTrack, PortDef, TierId};
use std::collections::BTreeMap;

const TIER_X: f32 = 1380.0;

pub fn levels() -> Vec<LevelSpec> {
    vec![
        level_4_01_if_pc(),
        level_4_02_decoder(),
        level_4_03_ex_core(),
        level_4_04_mem_mmio(),
        level_4_05_branch_jump(),
        level_4_06_boot_bl16(),
        level_4_07_custom_isa(),
        level_4_08_pipeline_data_hazards(),
        level_4_09_pipeline_control_hazards(),
        level_4_10_cache_boss(),
        side_4_s1_irq_controller(),
        side_4_s2_two_way_cache(),
        trial_t4_skip(),
    ]
}

fn level_4_01_if_pc() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("stall", 1),
        PortDef::input("take_branch", 1),
        PortDef::input("target_pc", 16),
        PortDef::output("pc", 16),
        PortDef::output("pc_plus1", 16),
    ];
    LevelSpec {
        id: LevelId::new("4.01"),
        tier: TierId::Tier4CpuArch,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::Schematic],
        title: "The Heartbeat (Instruction Fetch & PC)".into(),
        subtitle: "Program Counter, Stall Hold & Target Override".into(),
        summary: "Build the BL-16 Instruction Fetch unit advancing `PC` by 1 each cycle, honoring stalls and branch targets.".into(),
        lesson_markdown: "\
# BL-16 Stage 1: Instruction Fetch & Program Counter

Instead of dropping you into a giant blank CPU canvas, Tier 4 builds the **BL-16 16-bit RISC Processor** in clean, independently verified milestones!

## Program Counter (`PC`) Rules
- `pc_plus1 = pc + 16'd1` (also saved to Link Register `R7` on `JAL`/`JALR`!)
- On `posedge clk`:
  1. `rst = 1`: `pc <= 16'h0000`
  2. `stall = 1`: hold `pc` unchanged
  3. `take_branch = 1`: `pc <= target_pc`
  4. else: `pc <= pc_plus1`"
            .into(),
        concepts: vec!["Program Counter".into(), "Instruction Fetch".into(), "Branch Override".into()],
        prerequisites: vec![LevelId::new("3.10")],
        unlocks_components: vec!["IF_UNIT".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Priority Order", "`rst` > `stall` > `take_branch` > `pc + 1`."),
            ("Combinational `pc_plus1`", "Compute `pc_plus1 = pc + 16'd1` combinationally so both the PC mux and `JAL` can use it in the same cycle."),
            ("Ghost Blueprint", "16-bit register `pc` + `+1` incrementer + 2:1 branch mux + stall enable."),
            ("Clean RTL", "Compact fetch unit.", Some("module bl16_if(\n  input clk, rst, stall, take_branch,\n  input [15:0] target_pc,\n  output reg [15:0] pc,\n  output [15:0] pc_plus1\n);\n  assign pc_plus1 = pc + 16'd1;\n  always @(posedge clk) begin\n    if (rst) pc <= 16'd0;\n    else if (!stall) pc <= take_branch ? target_pc : pc_plus1;\n  end\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("rst", 0, &[("rst", 1, 1), ("stall", 0, 1), ("take_branch", 0, 1), ("target_pc", 0, 16)], &[("pc", 0, 16), ("pc_plus1", 1, 16)]),
                tv("inc1", 1, &[("rst", 0, 1), ("stall", 0, 1), ("take_branch", 0, 1), ("target_pc", 0, 16)], &[("pc", 1, 16), ("pc_plus1", 2, 16)]),
                tv("stall", 2, &[("rst", 0, 1), ("stall", 1, 1), ("take_branch", 1, 1), ("target_pc", 0x40, 16)], &[("pc", 1, 16), ("pc_plus1", 2, 16)]),
                tv("jump40", 3, &[("rst", 0, 1), ("stall", 0, 1), ("take_branch", 1, 1), ("target_pc", 0x40, 16)], &[("pc", 0x40, 16), ("pc_plus1", 0x41, 16)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("bl16_if", &ports)),
            starter_verilog: Some(
                "module bl16_if(\n  input clk, rst, stall, take_branch,\n  input [15:0] target_pc,\n  output reg [15:0] pc,\n  output [15:0] pc_plus1\n);\n  // TODO: implement PC register with rst, stall, take_branch\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(180),
            par_delay: Some(18),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 80.0),
        xp_reward: 170,
    }
}

fn level_4_02_decoder() -> LevelSpec {
    let ports = vec![
        PortDef::input("instr", 16),
        PortDef::output("reg_wr", 1),
        PortDef::output("alu_src_imm", 1),
        PortDef::output("mem_rd", 1),
        PortDef::output("mem_wr", 1),
        PortDef::output("is_branch", 1),
        PortDef::output("is_halt", 1),
        PortDef::output("imm_ext", 16),
    ];
    LevelSpec {
        id: LevelId::new("4.02"),
        tier: TierId::Tier4CpuArch,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::Schematic],
        title: "Decoding Meaning (BL-16 Control Unit)".into(),
        subtitle: "Opcode Truth Table & Sign Extension".into(),
        summary: "Decode 16-bit BL-16 machine words into control signals and sign-extended immediates.".into(),
        lesson_markdown: "\
# BL-16 Stage 2: Instruction Decoder & Control Unit

Every 16-bit `BL-16` word stores its primary 4-bit opcode in `instr[15:12]`:

| Opcode | Mnemonic | `reg_wr` | `alu_src_imm` | `mem_rd` | `mem_wr` | `is_branch` | `is_halt` |
|---|---|---|---|---|---|---|---|
| `0x0` | `ALU` (R-Type) | `1` | `0` | `0` | `0` | `0` | `0` |
| `0x1` | `ADDI` | `1` | `1` | `0` | `0` | `0` | `0` |
| `0x3` | `LOAD` | `1` | `1` | `1` | `0` | `0` | `0` |
| `0x4` | `STORE` | `0` | `1` | `0` | `1` | `0` | `0` |
| `0x5` | `BRANCH` | `0` | `0` | `0` | `0` | `1` | `0` |
| `0xA` | `HALT` | `0` | `0` | `0` | `0` | `0` | `1` |

Sign-extend `imm6 = instr[5:0]` to 16 bits via `{{10{instr[5]}}, instr[5:0]}`."
            .into(),
        concepts: vec!["Instruction Decoding".into(), "Control Unit".into(), "Sign Extension".into()],
        prerequisites: vec![LevelId::new("4.01")],
        unlocks_components: vec!["CTRL_UNIT".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Bitfield Extraction", "`wire [3:0] op = instr[15:12];` selects the row of the control truth table."),
            ("Sign Extension Trick", "Replicate the sign bit `instr[5]` ten times: `{{10{instr[5]}}, instr[5:0]}`."),
            ("Ghost Blueprint", "Default all control outputs to `0` at the top of `always @(*)`, then switch on `instr[15:12]`."),
            ("Worked RTL", "Zero-latch control unit.", Some("module bl16_ctrl(\n  input [15:0] instr,\n  output reg reg_wr, alu_src_imm, mem_rd, mem_wr, is_branch, is_halt,\n  output [15:0] imm_ext\n);\n  assign imm_ext = {{10{instr[5]}}, instr[5:0]};\n  always @(*) begin\n    {reg_wr, alu_src_imm, mem_rd, mem_wr, is_branch, is_halt} = 6'b0;\n    case (instr[15:12])\n      4'h0: reg_wr = 1'b1;\n      4'h1: begin reg_wr = 1'b1; alu_src_imm = 1'b1; end\n      4'h3: begin reg_wr = 1'b1; alu_src_imm = 1'b1; mem_rd = 1'b1; end\n      4'h4: begin alu_src_imm = 1'b1; mem_wr = 1'b1; end\n      4'h5: is_branch = 1'b1;\n      4'hA: is_halt = 1'b1;\n      default: ;\n    endcase\n  end\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("alu_add", 0, &[("instr", 0x0248, 16)], &[("reg_wr", 1, 1), ("alu_src_imm", 0, 1), ("mem_rd", 0, 1), ("mem_wr", 0, 1), ("is_branch", 0, 1), ("is_halt", 0, 1), ("imm_ext", 0x0008, 16)]),
                tv("addi_neg1", 0, &[("instr", 0x123F, 16)], &[("reg_wr", 1, 1), ("alu_src_imm", 1, 1), ("mem_rd", 0, 1), ("mem_wr", 0, 1), ("is_branch", 0, 1), ("is_halt", 0, 1), ("imm_ext", 0xFFFF, 16)]),
                tv("load", 0, &[("instr", 0x3244, 16)], &[("reg_wr", 1, 1), ("alu_src_imm", 1, 1), ("mem_rd", 1, 1), ("mem_wr", 0, 1), ("is_branch", 0, 1), ("is_halt", 0, 1), ("imm_ext", 0x0004, 16)]),
                tv("store", 0, &[("instr", 0x4242, 16)], &[("reg_wr", 0, 1), ("alu_src_imm", 1, 1), ("mem_rd", 0, 1), ("mem_wr", 1, 1), ("is_branch", 0, 1), ("is_halt", 0, 1), ("imm_ext", 0x0002, 16)]),
                tv("halt", 0, &[("instr", 0xA000, 16)], &[("reg_wr", 0, 1), ("alu_src_imm", 0, 1), ("mem_rd", 0, 1), ("mem_wr", 0, 1), ("is_branch", 0, 1), ("is_halt", 1, 1), ("imm_ext", 0x0000, 16)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("bl16_ctrl", &ports)),
            starter_verilog: Some(
                "module bl16_ctrl(\n  input  [15:0] instr,\n  output reg reg_wr, alu_src_imm, mem_rd, mem_wr, is_branch, is_halt,\n  output [15:0] imm_ext\n);\n  // TODO: decode BL-16 opcode [15:12] and sign-extend imm6 [5:0]\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(45),
            par_delay: Some(6),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 200.0),
        xp_reward: 180,
    }
}

fn level_4_03_ex_core() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("instr", 16),
        PortDef::output("wb_data", 16),
        PortDef::output("halted", 1),
    ];
    LevelSpec {
        id: LevelId::new("4.03"),
        tier: TierId::Tier4CpuArch,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::Schematic],
        title: "The Execution Core (RegFile + ALU Loop)".into(),
        subtitle: "Wiring Decode -> Register Read -> ALU -> Writeback".into(),
        summary: "Connect `CTRL_UNIT` and `RTL_DATAPATH16` so register-to-register and immediate arithmetic instructions execute end-to-end.".into(),
        lesson_markdown: "\
# BL-16 Stage 3: The Execution Loop

Wire your Instruction Decoder directly to your 16-bit Datapath:
- `rd  = instr[11:9]`
- `rs1 = instr[8:6]`
- `rs2 = instr[5:3]`
- `alu_func = (op == 4'h0) ? instr[2:0] : 3'd0` (`ADD` for `ADDI`/`LOAD`/`STORE` address calculation!)

Execute a live stream of `ADDI` and `ALU` instructions and verify each writeback value."
            .into(),
        concepts: vec!["Datapath-Control Integration".into(), "Register Writeback".into(), "Immediate Execution".into()],
        prerequisites: vec![LevelId::new("4.02")],
        unlocks_components: vec!["EX_CORE".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Effective Address / ADDI", "Both `ADDI` and `LOAD`/`STORE` compute `rs1 + imm_ext`, so force `alu_op = 0 (ADD)` whenever `alu_src_imm = 1`."),
            ("Field Slicing", "`rd = instr[11:9]`, `rs1 = instr[8:6]`, `rs2 = instr[5:3]`."),
            ("Ghost Blueprint", "`instr -> bl16_ctrl -> datapath16 -> wb_data`."),
            ("Test Vector Trace", "Cycle 1: `ADDI R1, R0, 7` (`0x1207`); Cycle 2: `ADDI R2, R1, 5` (`0x1445`) -> `12`.", Some("// Instantiate bl16_ctrl and datapath16")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("rst", 0, &[("rst", 1, 1), ("instr", 0, 16)], &[("wb_data", 0, 16), ("halted", 0, 1)]),
                tv("addi_r1_7", 1, &[("rst", 0, 1), ("instr", 0x1207, 16)], &[("wb_data", 7, 16), ("halted", 0, 1)]),
                tv("addi_r2_r1_5", 2, &[("rst", 0, 1), ("instr", 0x1445, 16)], &[("wb_data", 12, 16), ("halted", 0, 1)]),
                tv("add_r3_r1_r2", 3, &[("rst", 0, 1), ("instr", 0x0650, 16)], &[("wb_data", 19, 16), ("halted", 0, 1)]),
                tv("halt", 4, &[("rst", 0, 1), ("instr", 0xA000, 16)], &[("wb_data", 0, 16), ("halted", 1, 1)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("bl16_ex_core", &ports)),
            starter_verilog: Some(
                "module bl16_ex_core(\n  input clk, rst,\n  input [15:0] instr,\n  output [15:0] wb_data,\n  output halted\n);\n  // TODO: connect bl16_ctrl + datapath16\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(1500),
            par_delay: Some(28),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 320.0),
        xp_reward: 190,
    }
}

fn level_4_04_mem_mmio() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("addr", 16),
        PortDef::input("mem_wr", 1),
        PortDef::input("wdata", 16),
        PortDef::input("gpio_in", 16),
        PortDef::output("rdata", 16),
        PortDef::output("gpio_out", 16),
    ];
    LevelSpec {
        id: LevelId::new("4.04"),
        tier: TierId::Tier4CpuArch,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::Schematic],
        title: "Memory & MMIO (SRAM + Peripheral Bus)".into(),
        subtitle: "Address Map Decoding & Memory-Mapped Peripherals".into(),
        summary: "Decode a unified 16-bit address space routing normal addresses to SRAM and `0xFF00` to GPIO peripherals.".into(),
        lesson_markdown: "\
# SRAM & Memory-Mapped I/O (MMIO)

CPUs talk to the outside world—LEDs, timers, UARTs, GPUs—by mapping hardware registers onto **memory addresses**:
- `0x0000..0xFEFF`: Main data SRAM
- `0xFF00`: GPIO Output Register (write sets `gpio_out`, read returns `gpio_in`)

A single address decoder (`is_mmio = (addr == 16'hFF00)`) steers `STORE` and `LOAD` cleanly between SRAM and external hardware."
            .into(),
        concepts: vec!["Memory-Mapped I/O".into(), "Address Space Decoding".into(), "SRAM Interface".into()],
        prerequisites: vec![LevelId::new("4.03")],
        unlocks_components: vec!["MEM_SUBSYS".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Address Comparison", "`wire is_gpio = (addr == 16'hFF00);` gates whether a write goes to `gpio_out` or SRAM."),
            ("Read Mux", "`rdata = is_gpio ? gpio_in : sram[addr[5:0]]`."),
            ("Ghost Blueprint", "Small 64-word SRAM + 16-bit `gpio_out` register + address-decoded read mux."),
            ("Complete RTL", "MMIO + SRAM memory subsystem.", Some("module bl16_mem(\n  input clk, rst, mem_wr,\n  input [15:0] addr, wdata, gpio_in,\n  output [15:0] rdata,\n  output reg [15:0] gpio_out\n);\n  reg [15:0] ram [0:63];\n  wire is_gpio = (addr == 16'hFF00);\n  always @(posedge clk) begin\n    if (rst) gpio_out <= 16'd0;\n    else if (mem_wr) begin\n      if (is_gpio) gpio_out <= wdata;\n      else ram[addr[5:0]] <= wdata;\n    end\n  end\n  assign rdata = is_gpio ? gpio_in : ram[addr[5:0]];\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("rst", 0, &[("rst", 1, 1), ("mem_wr", 0, 1), ("addr", 0, 16), ("wdata", 0, 16), ("gpio_in", 0xBEEF, 16)], &[("rdata", 0, 16), ("gpio_out", 0, 16)]),
                tv("wr_ram", 1, &[("rst", 0, 1), ("mem_wr", 1, 1), ("addr", 4, 16), ("wdata", 0x1234, 16), ("gpio_in", 0xBEEF, 16)], &[("rdata", 0x1234, 16), ("gpio_out", 0, 16)]),
                tv("wr_gpio", 2, &[("rst", 0, 1), ("mem_wr", 1, 1), ("addr", 0xFF00, 16), ("wdata", 0x00A5, 16), ("gpio_in", 0xBEEF, 16)], &[("rdata", 0xBEEF, 16), ("gpio_out", 0x00A5, 16)]),
                tv("rd_ram", 3, &[("rst", 0, 1), ("mem_wr", 0, 1), ("addr", 4, 16), ("wdata", 0, 16), ("gpio_in", 0xBEEF, 16)], &[("rdata", 0x1234, 16), ("gpio_out", 0x00A5, 16)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("bl16_mem", &ports)),
            starter_verilog: Some(
                "module bl16_mem(\n  input clk, rst, mem_wr,\n  input [15:0] addr, wdata, gpio_in,\n  output [15:0] rdata,\n  output reg [15:0] gpio_out\n);\n  // TODO: route 0xFF00 to GPIO and lower addresses to SRAM\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(2600),
            par_delay: Some(12),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 440.0),
        xp_reward: 190,
    }
}

fn level_4_05_branch_jump() -> LevelSpec {
    let ports = vec![
        PortDef::input("cond", 3),
        PortDef::input("flag_z", 1),
        PortDef::input("flag_n", 1),
        PortDef::input("flag_v", 1),
        PortDef::input("flag_c", 1),
        PortDef::output("taken", 1),
    ];
    LevelSpec {
        id: LevelId::new("4.05"),
        tier: TierId::Tier4CpuArch,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::Schematic],
        title: "Making Decisions (Branch Evaluator)".into(),
        subtitle: "Condition Codes (Z, N, V, C) for Loops & Subroutines".into(),
        summary: "Evaluate signed and unsigned branch conditions (`EQ, NE, LT, GE, LTU, GEU`) from ALU status flags.".into(),
        lesson_markdown: "\
# Conditional Branch Evaluation

After comparing `a - b`, four 1-bit ALU flags encode every signed and unsigned relation:
- `0 (EQ)`: `flag_z`
- `1 (NE)`: `~flag_z`
- `2 (LT, signed)`: `flag_n ^ flag_v`
- `3 (GE, signed)`: `~(flag_n ^ flag_v)`
- `4 (LTU, unsigned)`: `~flag_c` (borrow occurred!)
- `5 (GEU, unsigned)`: `flag_c`"
            .into(),
        concepts: vec!["Condition Codes".into(), "Signed vs Unsigned Comparisons".into(), "Control Flow Hardware".into()],
        prerequisites: vec![LevelId::new("4.04")],
        unlocks_components: vec!["BRANCH_EVAL".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Signed LT Identity", "If no overflow (`V=0`), `a < b` iff sign bit `N=1`. If overflow (`V=1`), the sign flipped, so `a < b` iff `N=0`—hence `N ^ V`!"),
            ("Unsigned Borrow", "In two's complement subtraction `a + ~b + 1`, `carry_out == 1` means `a >= b` (no borrow)."),
            ("Ghost Blueprint", "6-way `case (cond)` defaulting `taken = 1'b0`."),
            ("Complete RTL", "Zero-latch branch condition evaluator.", Some("module branch_eval(\n  input [2:0] cond,\n  input flag_z, flag_n, flag_v, flag_c,\n  output reg taken\n);\n  always @(*) begin\n    case (cond)\n      3'd0: taken = flag_z;\n      3'd1: taken = ~flag_z;\n      3'd2: taken = flag_n ^ flag_v;\n      3'd3: taken = ~(flag_n ^ flag_v);\n      3'd4: taken = ~flag_c;\n      3'd5: taken = flag_c;\n      default: taken = 1'b0;\n    endcase\n  end\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("eq_true", 0, &[("cond", 0, 3), ("flag_z", 1, 1), ("flag_n", 0, 1), ("flag_v", 0, 1), ("flag_c", 1, 1)], &[("taken", 1, 1)]),
                tv("ne_true", 0, &[("cond", 1, 3), ("flag_z", 0, 1), ("flag_n", 0, 1), ("flag_v", 0, 1), ("flag_c", 1, 1)], &[("taken", 1, 1)]),
                tv("lt_overflow", 0, &[("cond", 2, 3), ("flag_z", 0, 1), ("flag_n", 0, 1), ("flag_v", 1, 1), ("flag_c", 0, 1)], &[("taken", 1, 1)]),
                tv("ge_signed", 0, &[("cond", 3, 3), ("flag_z", 0, 1), ("flag_n", 0, 1), ("flag_v", 0, 1), ("flag_c", 1, 1)], &[("taken", 1, 1)]),
                tv("ltu_borrow", 0, &[("cond", 4, 3), ("flag_z", 0, 1), ("flag_n", 1, 1), ("flag_v", 0, 1), ("flag_c", 0, 1)], &[("taken", 1, 1)]),
                tv("geu_noborrow", 0, &[("cond", 5, 3), ("flag_z", 0, 1), ("flag_n", 0, 1), ("flag_v", 0, 1), ("flag_c", 1, 1)], &[("taken", 1, 1)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("branch_eval", &ports)),
            starter_verilog: Some(
                "module branch_eval(\n  input [2:0] cond,\n  input flag_z, flag_n, flag_v, flag_c,\n  output reg taken\n);\n  // TODO: implement EQ, NE, LT, GE, LTU, GEU\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(16),
            par_delay: Some(4),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 560.0),
        xp_reward: 190,
    }
}

fn level_4_06_boot_bl16() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::output("pc", 16),
        PortDef::output("halted", 1),
    ];
    let mut expected_regs = BTreeMap::new();
    expected_regs.insert(1, 55); // Sum 1..10 = 55
    LevelSpec {
        id: LevelId::new("4.06"),
        tier: TierId::Tier4CpuArch,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::Schematic],
        title: "Single-Cycle Integration: Booting BL-16".into(),
        subtitle: "Your First Complete Programmable Computer!".into(),
        summary: "Connect IF, Control, Datapath, Memory, and Branch Evaluator into `BL16_CPU` and boot a live summation program.".into(),
        lesson_markdown: "\
# Milestone: Booting Your Single-Cycle BL-16 CPU

Every block you engineered in `4.01`–`4.05` snaps together cleanly:
`IF_UNIT` -> Instruction ROM -> `CTRL_UNIT` -> `EX_CORE` <-> `MEM_SUBSYS` -> `BRANCH_EVAL` -> next `PC`.

When you press **Verify**, your CPU boots a real `BL-16` binary that sums integers `1..10` in a loop and halts with `R1 == 55`!"
            .into(),
        concepts: vec!["Single-Cycle CPU".into(), "Full Datapath Integration".into(), "Stored-Program Computer".into()],
        prerequisites: vec![LevelId::new("4.05")],
        unlocks_components: vec!["BL16_CPU".into()],
        unlocks_tools: vec!["CpuStateInspector".into()],
        ports: ports.clone(),
        hints: four_hints(
            ("Writeback Mux", "Choose `wb_data = is_jal ? pc_plus1 : (mem_rd ? mem_rdata : alu_y)`."),
            ("PC Target", "Branch target is `pc_plus1 + sign_ext(offset9)`; `JALR` target is `rs1 + imm6`."),
            ("Ghost Blueprint", "Wire `bl16_if`, `bl16_ctrl`, `datapath16`, `bl16_mem`, and `branch_eval` cleanly."),
            ("Smoke Test", "Verify `ADDI`, `ADD`, `BRANCH NE`, and `HALT` execute with `R1 == 55`.", Some("// Top-level single-cycle BL-16 integration")),
        ),
        verification_spec: VerificationSpec::Bl16Program {
            expectations: vec![CpuProgramExpectation {
                name: "sum_1_to_10".into(),
                initial_ram: BTreeMap::new(),
                initial_mmio: BTreeMap::new(),
                expected_regs,
                expected_ram: BTreeMap::new(),
                expected_mmio_writes: vec![],
                max_cycles: 80,
            }],
            require_pipelined: false,
            min_cache_hit_rate_pct: None,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("bl16_cpu", &ports)),
            starter_verilog: Some(
                "module bl16_cpu(\n  input clk, rst,\n  output [15:0] pc,\n  output halted\n);\n  // TODO: integrate bl16_if, bl16_ctrl, datapath16, bl16_mem, branch_eval\nendmodule\n"
                    .into(),
            ),
            starter_asm: Some(
                "; Boot test: sum 1..10 into R1\n  addi r1, r0, 0\n  addi r2, r0, 10\nloop:\n  add  r1, r1, r2\n  addi r2, r2, -1\n  sub  r3, r2, r0\n  bne  loop\n  halt\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(2600),
            par_delay: Some(28),
            par_cycles: Some(45),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 680.0),
        xp_reward: 260,
    }
}

fn level_4_07_custom_isa() -> LevelSpec {
    let ports = vec![
        PortDef::input("rs1_val", 16),
        PortDef::output("popcnt_out", 16),
    ];
    let mut expected_regs = BTreeMap::new();
    expected_regs.insert(1, 8); // popcount(0xA55A) = 8
    LevelSpec {
        id: LevelId::new("4.07"),
        tier: TierId::Tier4CpuArch,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::Assembly],
        title: "Custom ISA Lab: Adding POPCNT".into(),
        subtitle: "Hardware/Software Co-Design & Custom Opcodes (0xB..0xF)".into(),
        summary: "Extend BL-16 with a single-cycle `POPCNT` instruction in opcode slot `0xB` and measure the speedup vs. software loops.".into(),
        lesson_markdown: "\
# Custom ISA Co-Design

Software bit-counting loops take ~40 cycles per 16-bit word. By assigning `POPCNT` to BL-16 custom opcode slot `0xB` and wiring a small combinational adder tree in hardware, you accelerate bit-counting to **1 single cycle**—a 40x speedup for <90 standard cells!"
            .into(),
        concepts: vec!["ISA Extension".into(), "Hardware/Software Co-Design".into(), "Adder Trees".into()],
        prerequisites: vec![LevelId::new("4.06")],
        unlocks_components: vec!["POPCNT16".into()],
        unlocks_tools: vec!["CustomIsaDesigner".into()],
        ports,
        hints: four_hints(
            ("Balanced Adder Tree", "Sum 16 1-bit signals in 4 balanced stages (`8 pairs -> 4 nibbles -> 2 bytes -> 5-bit count`)."),
            ("Zero-Extend to 16 Bits", "Pad upper 11 bits with `0` so `popcnt_out` writes cleanly to `rd`."),
            ("Ghost Blueprint", "Wire `rs1_val[0] + rs1_val[1] + ... + rs1_val[15]` into opcode slot `0xB`."),
            ("Complete RTL", "Combinational 16-bit population count unit.", Some("module popcnt16(\n  input  [15:0] rs1_val,\n  output [15:0] popcnt_out\n);\n  assign popcnt_out = rs1_val[0] + rs1_val[1] + rs1_val[2] + rs1_val[3] +\n                      rs1_val[4] + rs1_val[5] + rs1_val[6] + rs1_val[7] +\n                      rs1_val[8] + rs1_val[9] + rs1_val[10] + rs1_val[11] +\n                      rs1_val[12] + rs1_val[13] + rs1_val[14] + rs1_val[15];\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::Bl16Program {
            expectations: vec![CpuProgramExpectation {
                name: "popcnt_0xA55A".into(),
                initial_ram: BTreeMap::new(),
                initial_mmio: BTreeMap::new(),
                expected_regs,
                expected_ram: BTreeMap::new(),
                expected_mmio_writes: vec![],
                max_cycles: 12,
            }],
            require_pipelined: false,
            min_cache_hit_rate_pct: None,
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module popcnt16(\n  input  [15:0] rs1_val,\n  output [15:0] popcnt_out\n);\n  // TODO: count 1-bits in rs1_val in 1 cycle\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(95),
            par_delay: Some(10),
            par_cycles: Some(6),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 800.0),
        xp_reward: 210,
    }
}

fn level_4_08_pipeline_data_hazards() -> LevelSpec {
    let ports = vec![
        PortDef::input("ex_rs1", 3),
        PortDef::input("ex_rs2", 3),
        PortDef::input("wb_rd", 3),
        PortDef::input("wb_reg_wr", 1),
        PortDef::output("fwd_a", 1),
        PortDef::output("fwd_b", 1),
    ];
    LevelSpec {
        id: LevelId::new("4.08"),
        tier: TierId::Tier4CpuArch,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog],
        title: "Pipelining I: Data Hazards & Forwarding".into(),
        subtitle: "3-Stage Pipeline (IF/EX/WB) & RAW Bypass Logic".into(),
        summary: "Detect Read-After-Write (RAW) hazards and forward the WB result directly into the EX ALU inputs with zero NOPs.".into(),
        lesson_markdown: "\
# Pipelining & Data Hazard Forwarding

Splitting `BL-16` into 3 pipeline stages (**IF -> EX -> WB**) doubles clock frequency, but introduces a **RAW (Read-After-Write) Data Hazard**:
```asm
add r1, r2, r3   ; writes R1 in WB
add r4, r1, r5   ; reads R1 in EX one cycle earlier!
```

## Forwarding Condition
Forward `wb_data` straight to ALU operand A (`fwd_a = 1`) when:
`wb_reg_wr && (wb_rd != 3'd0) && (wb_rd == ex_rs1)`
(And analogously for `fwd_b` with `ex_rs2`.) Always guard `wb_rd != 0` so `R0` never gets bypassed!"
            .into(),
        concepts: vec!["3-Stage Pipelining".into(), "RAW Data Hazards".into(), "Operand Forwarding".into()],
        prerequisites: vec![LevelId::new("4.07")],
        unlocks_components: vec!["FWD_UNIT".into()],
        unlocks_tools: vec!["PipelineVisualizer".into()],
        ports,
        hints: four_hints(
            ("Never Forward R0", "If an earlier instruction targeted `R0`, `wb_rd == 0` must NEVER trigger forwarding."),
            ("Independent Operands", "`fwd_a` checks `ex_rs1`, `fwd_b` checks `ex_rs2`—both can be `1` simultaneously (e.g., `add r2, r1, r1`)!"),
            ("Ghost Blueprint", "Two parallel 3-bit equality checks gated by `wb_reg_wr & (wb_rd != 0)`."),
            ("Complete RTL", "Exact 2-line forwarding unit.", Some("module fwd_unit(\n  input [2:0] ex_rs1, ex_rs2, wb_rd,\n  input wb_reg_wr,\n  output fwd_a, fwd_b\n);\n  wire wb_valid = wb_reg_wr & (wb_rd != 3'd0);\n  assign fwd_a = wb_valid & (wb_rd == ex_rs1);\n  assign fwd_b = wb_valid & (wb_rd == ex_rs2);\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("fwd_a_hit", 0, &[("ex_rs1", 3, 3), ("ex_rs2", 2, 3), ("wb_rd", 3, 3), ("wb_reg_wr", 1, 1)], &[("fwd_a", 1, 1), ("fwd_b", 0, 1)]),
                tv("fwd_both", 0, &[("ex_rs1", 4, 3), ("ex_rs2", 4, 3), ("wb_rd", 4, 3), ("wb_reg_wr", 1, 1)], &[("fwd_a", 1, 1), ("fwd_b", 1, 1)]),
                tv("no_fwd_r0", 0, &[("ex_rs1", 0, 3), ("ex_rs2", 0, 3), ("wb_rd", 0, 3), ("wb_reg_wr", 1, 1)], &[("fwd_a", 0, 1), ("fwd_b", 0, 1)]),
                tv("no_fwd_we0", 0, &[("ex_rs1", 3, 3), ("ex_rs2", 3, 3), ("wb_rd", 3, 3), ("wb_reg_wr", 0, 1)], &[("fwd_a", 0, 1), ("fwd_b", 0, 1)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module fwd_unit(\n  input [2:0] ex_rs1, ex_rs2, wb_rd,\n  input wb_reg_wr,\n  output fwd_a, fwd_b\n);\n  // TODO: implement RAW forwarding detection (never forward R0)\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(20),
            par_delay: Some(4),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 920.0),
        xp_reward: 220,
    }
}

fn level_4_09_pipeline_control_hazards() -> LevelSpec {
    let ports = vec![
        PortDef::input("branch_taken", 1),
        PortDef::input("load_use_hazard", 1),
        PortDef::output("pc_stall", 1),
        PortDef::output("if_id_flush", 1),
        PortDef::output("id_ex_bubble", 1),
    ];
    LevelSpec {
        id: LevelId::new("4.09"),
        tier: TierId::Tier4CpuArch,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog],
        title: "Pipelining II: Control Hazards & Flush".into(),
        subtitle: "Squashing Wrong-Path Instructions & Load-Use Stalls".into(),
        summary: "Coordinate pipeline flush vs. stall control so taken branches never corrupt architectural state.".into(),
        lesson_markdown: "\
# Control Hazards & Pipeline Squashing

Two hazards cannot be solved by forwarding alone:
1. **Taken Branch (Control Hazard):** The instruction fetched right after a taken branch is on the *wrong path*! Assert `if_id_flush = 1` (turning it into a NOP) and let `PC` jump to the branch target (`pc_stall = 0`).
2. **Load-Use Hazard:** When a `LOAD` is still reading SRAM and the very next instruction needs that register, stall `PC` (`pc_stall = 1`) and insert a bubble into EX (`id_ex_bubble = 1`).
*(Branch taken in EX has priority over a younger load-use stall!)*"
            .into(),
        concepts: vec!["Control Hazards".into(), "Branch Flush".into(), "Load-Use Stalls".into()],
        prerequisites: vec![LevelId::new("4.08")],
        unlocks_components: vec!["BL16_PIPE".into()],
        unlocks_tools: vec![],
        ports,
        hints: four_hints(
            ("Branch Priority", "If `branch_taken = 1`, we MUST NOT stall PC—PC needs to jump to the branch target immediately!"),
            ("Bubbles vs Flushes", "`if_id_flush = branch_taken`; `pc_stall = load_use_hazard & ~branch_taken`; `id_ex_bubble = load_use_hazard | branch_taken`."),
            ("Ghost Blueprint", "3 pure combinational control signals with `branch_taken` overriding `load_use_hazard`."),
            ("Complete RTL", "Exact 3-line hazard controller.", Some("module hazard_ctrl(\n  input branch_taken, load_use_hazard,\n  output pc_stall, if_id_flush, id_ex_bubble\n);\n  assign if_id_flush  = branch_taken;\n  assign pc_stall     = load_use_hazard & ~branch_taken;\n  assign id_ex_bubble = load_use_hazard | branch_taken;\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("normal", 0, &[("branch_taken", 0, 1), ("load_use_hazard", 0, 1)], &[("pc_stall", 0, 1), ("if_id_flush", 0, 1), ("id_ex_bubble", 0, 1)]),
                tv("load_use", 0, &[("branch_taken", 0, 1), ("load_use_hazard", 1, 1)], &[("pc_stall", 1, 1), ("if_id_flush", 0, 1), ("id_ex_bubble", 1, 1)]),
                tv("branch_taken", 0, &[("branch_taken", 1, 1), ("load_use_hazard", 0, 1)], &[("pc_stall", 0, 1), ("if_id_flush", 1, 1), ("id_ex_bubble", 1, 1)]),
                tv("both_branch_wins", 0, &[("branch_taken", 1, 1), ("load_use_hazard", 1, 1)], &[("pc_stall", 0, 1), ("if_id_flush", 1, 1), ("id_ex_bubble", 1, 1)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module hazard_ctrl(\n  input branch_taken, load_use_hazard,\n  output pc_stall, if_id_flush, id_ex_bubble\n);\n  // TODO: implement stall/flush priority logic\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(8),
            par_delay: Some(3),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 1040.0),
        xp_reward: 230,
    }
}

fn level_4_10_cache_boss() -> LevelSpec {
    let ports = vec![
        PortDef::input("addr", 16),
        PortDef::input("stored_valid", 1),
        PortDef::input("stored_tag", 10),
        PortDef::output("tag", 10),
        PortDef::output("index", 4),
        PortDef::output("offset", 2),
        PortDef::output("hit", 1),
    ];
    LevelSpec {
        id: LevelId::new("4.10"),
        tier: TierId::Tier4CpuArch,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog],
        title: "Tier 4 Boss: Memory Hierarchy & Direct-Mapped Cache".into(),
        subtitle: "Tag/Index/Offset Slicing & Locality Profiling".into(),
        summary: "Architect a 16-line direct-mapped cache tag matcher achieving >=80% hit rate on strided workloads to unlock Tier 5.".into(),
        lesson_markdown: "\
# Tier 4 Boss: Direct-Mapped Cache

Main memory is hundreds of cycles slower than a pipelined CPU. A **Direct-Mapped Cache** exploits **temporal** and **spatial locality** by slicing every 16-bit byte address into three fields:
- `offset = addr[1:0]` (4 bytes per cache line)
- `index  = addr[5:2]` (16 cache lines)
- `tag    = addr[15:6]` (10-bit upper tag)
- `hit    = stored_valid & (stored_tag == tag)`

Clearing this boss unlocks `CACHE_16`, the Cache Hit/Miss Profiler, and **Tier 5: Assembly & Tiny-C Abstraction**!"
            .into(),
        concepts: vec!["Memory Hierarchy".into(), "Direct-Mapped Cache".into(), "Spatial & Temporal Locality".into()],
        prerequisites: vec![LevelId::new("4.09")],
        unlocks_components: vec!["CACHE_16".into()],
        unlocks_tools: vec!["CacheProfiler".into(), "Tier5Gate".into()],
        ports,
        hints: four_hints(
            ("Address Slicing", "`offset = addr[1:0]`, `index = addr[5:2]`, `tag = addr[15:6]` (`2 + 4 + 10 = 16` bits)."),
            ("Valid Bit Guard", "A matching tag with `stored_valid == 0` is a **cold miss**, never a hit!"),
            ("Ghost Blueprint", "Pure bit-slicing + 10-bit equality comparator ANDed with `stored_valid`."),
            ("Complete RTL", "Clean direct-mapped cache lookup.", Some("module dm_cache_tag(\n  input [15:0] addr,\n  input stored_valid,\n  input [9:0] stored_tag,\n  output [9:0] tag,\n  output [3:0] index,\n  output [1:0] offset,\n  output hit\n);\n  assign offset = addr[1:0];\n  assign index  = addr[5:2];\n  assign tag    = addr[15:6];\n  assign hit    = stored_valid & (stored_tag == tag);\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("hit", 0, &[("addr", 0xABCD, 16), ("stored_valid", 1, 1), ("stored_tag", 0xABCD >> 6, 10)], &[("tag", 0xABCD >> 6, 10), ("index", (0xABCD >> 2) & 0xF, 4), ("offset", 0xABCD & 3, 2), ("hit", 1, 1)]),
                tv("cold_miss", 0, &[("addr", 0xABCD, 16), ("stored_valid", 0, 1), ("stored_tag", 0xABCD >> 6, 10)], &[("tag", 0xABCD >> 6, 10), ("index", (0xABCD >> 2) & 0xF, 4), ("offset", 0xABCD & 3, 2), ("hit", 0, 1)]),
                tv("conflict_miss", 0, &[("addr", 0x1234, 16), ("stored_valid", 1, 1), ("stored_tag", 0x0001, 10)], &[("tag", 0x1234 >> 6, 10), ("index", (0x1234 >> 2) & 0xF, 4), ("offset", 0, 2), ("hit", 0, 1)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module dm_cache_tag(\n  input [15:0] addr,\n  input stored_valid,\n  input [9:0] stored_tag,\n  output [9:0] tag,\n  output [3:0] index,\n  output [1:0] offset,\n  output hit\n);\n  // TODO: slice addr into tag/index/offset and compute hit\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(42),
            par_delay: Some(8),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 1160.0),
        xp_reward: 360,
    }
}

fn side_4_s1_irq_controller() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("irq_in", 1),
        PortDef::input("ie", 1),
        PortDef::input("pc_curr", 16),
        PortDef::output("take_irq", 1),
        PortDef::output("epc", 16),
    ];
    LevelSpec {
        id: LevelId::new("4.S1"),
        tier: TierId::Tier4CpuArch,
        track: LevelTrack::SideQuest,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog],
        title: "Hardware Interrupt Controller (IRQ/EPC)".into(),
        subtitle: "Asynchronous Exception Entry & Return PC Capture".into(),
        summary: "Capture the Exception Program Counter (`EPC`) and vector cleanly when an enabled hardware interrupt arrives.".into(),
        lesson_markdown: "\
# Hardware Interrupts & EPC

Instead of wasting CPU cycles polling an I/O device, a **Hardware Interrupt Controller** monitors `irq_in & ie`, saves `epc <= pc_curr`, and asserts `take_irq` so the CPU jumps to its interrupt handler vector!"
            .into(),
        concepts: vec!["Hardware Interrupts".into(), "Exception PC (EPC)".into(), "Interrupt Masking".into()],
        prerequisites: vec![LevelId::new("4.06")],
        unlocks_components: vec!["IRQ_CTRL".into()],
        unlocks_tools: vec![],
        ports,
        hints: four_hints(
            ("Interrupt Enable Mask", "`take_irq = irq_in & ie`."),
            ("Save EPC on Entry", "On `posedge clk`, if `take_irq`, latch `epc <= pc_curr`."),
            ("Ghost Blueprint", "1-bit AND gate for `take_irq` + 16-bit enabled register for `epc`."),
            ("Complete RTL", "Clean IRQ/EPC block.", Some("module irq_ctrl(\n  input clk, rst, irq_in, ie,\n  input [15:0] pc_curr,\n  output take_irq,\n  output reg [15:0] epc\n);\n  assign take_irq = irq_in & ie;\n  always @(posedge clk) begin\n    if (rst) epc <= 16'd0;\n    else if (take_irq) epc <= pc_curr;\n  end\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("rst", 0, &[("rst", 1, 1), ("irq_in", 0, 1), ("ie", 0, 1), ("pc_curr", 0, 16)], &[("take_irq", 0, 1), ("epc", 0, 16)]),
                tv("masked", 1, &[("rst", 0, 1), ("irq_in", 1, 1), ("ie", 0, 1), ("pc_curr", 0x0042, 16)], &[("take_irq", 0, 1), ("epc", 0, 16)]),
                tv("fired", 2, &[("rst", 0, 1), ("irq_in", 1, 1), ("ie", 1, 1), ("pc_curr", 0x0042, 16)], &[("take_irq", 1, 1), ("epc", 0x0042, 16)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module irq_ctrl(\n  input clk, rst, irq_in, ie,\n  input [15:0] pc_curr,\n  output take_irq,\n  output reg [15:0] epc\n);\n  // TODO: implement masked IRQ trigger and EPC capture\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(90),
            par_delay: Some(4),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 680.0),
        xp_reward: 210,
    }
}

fn side_4_s2_two_way_cache() -> LevelSpec {
    let ports = vec![
        PortDef::input("req_tag", 10),
        PortDef::input("v0", 1),
        PortDef::input("t0", 10),
        PortDef::input("v1", 1),
        PortDef::input("t1", 10),
        PortDef::output("hit", 1),
        PortDef::output("hit_way", 1),
    ];
    LevelSpec {
        id: LevelId::new("4.S2"),
        tier: TierId::Tier4CpuArch,
        track: LevelTrack::SideQuest,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog],
        title: "2-Way Set-Associative Cache Lookup".into(),
        subtitle: "Eliminating Conflict Misses with Parallel Tag Ways".into(),
        summary: "Compare two parallel tag ways simultaneously and report `hit` plus winning `hit_way`.".into(),
        lesson_markdown: "\
# 2-Way Set-Associative Cache

Direct-mapped caches thrash when two hot addresses share the same `index`. A **2-Way Set-Associative Cache** checks two tags (`t0`, `t1`) in parallel per set, slashing conflict misses dramatically!"
            .into(),
        concepts: vec!["Set-Associative Caches".into(), "Conflict Miss Reduction".into(), "Parallel Tag Matching".into()],
        prerequisites: vec![LevelId::new("4.10")],
        unlocks_components: vec!["CACHE_2WAY".into()],
        unlocks_tools: vec![],
        ports,
        hints: four_hints(
            ("Parallel Way Checks", "`h0 = v0 & (t0 == req_tag)` and `h1 = v1 & (t1 == req_tag)`."),
            ("Combined Output", "`hit = h0 | h1` and `hit_way = h1`."),
            ("Ghost Blueprint", "Two 10-bit tag comparators feeding an OR gate."),
            ("Complete RTL", "Compact 2-way lookup.", Some("module cache_2way_tag(\n  input [9:0] req_tag, t0, t1,\n  input v0, v1,\n  output hit, hit_way\n);\n  wire h0 = v0 & (t0 == req_tag);\n  wire h1 = v1 & (t1 == req_tag);\n  assign hit = h0 | h1;\n  assign hit_way = h1;\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("way0_hit", 0, &[("req_tag", 0x155, 10), ("v0", 1, 1), ("t0", 0x155, 10), ("v1", 1, 1), ("t1", 0x2AA, 10)], &[("hit", 1, 1), ("hit_way", 0, 1)]),
                tv("way1_hit", 0, &[("req_tag", 0x2AA, 10), ("v0", 1, 1), ("t0", 0x155, 10), ("v1", 1, 1), ("t1", 0x2AA, 10)], &[("hit", 1, 1), ("hit_way", 1, 1)]),
                tv("miss", 0, &[("req_tag", 0x333, 10), ("v0", 1, 1), ("t0", 0x155, 10), ("v1", 1, 1), ("t1", 0x2AA, 10)], &[("hit", 0, 1), ("hit_way", 0, 1)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module cache_2way_tag(\n  input [9:0] req_tag, t0, t1,\n  input v0, v1,\n  output hit, hit_way\n);\n  // TODO: parallel 2-way tag compare\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(72),
            par_delay: Some(8),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 1080.0),
        xp_reward: 230,
    }
}

fn trial_t4_skip() -> LevelSpec {
    let ports = vec![
        PortDef::input("ex_rs1", 3),
        PortDef::input("wb_rd", 3),
        PortDef::input("wb_we", 1),
        PortDef::input("reg_val", 16),
        PortDef::input("wb_val", 16),
        PortDef::output("alu_a", 16),
    ];
    LevelSpec {
        id: LevelId::new("T4-SKIP"),
        tier: TierId::Tier4CpuArch,
        track: LevelTrack::PlacementTrial,
        mode: LevelMode::FastTrackTrial,
        allowed_modes: vec![LevelMode::Verilog],
        title: "Fast-Track Trial: RISC Hazard Bypass Mux".into(),
        subtitle: "Skip Ahead to Tier 5 (Assembly & Tiny-C)".into(),
        summary: "Already understand RISC datapaths and pipeline forwarding? Implement the EX-stage bypass mux to unlock `BL16_CPU` and Tier 5.".into(),
        lesson_markdown: "\
# Tier 4 Fast-Track Placement Trial

Implement a 16-bit RISC operand bypass mux that forwards `wb_val` whenever `wb_we && wb_rd != 0 && wb_rd == ex_rs1`, and forces `16'd0` whenever `ex_rs1 == 0`.

Passing unlocks **Tier 5: Assembly & Tiny-C** and adds verified `BL16_CPU` & `BL16_PIPE` Reference Library ICs!"
            .into(),
        concepts: vec!["Pipeline Bypass".into(), "R0 Hardwired Zero".into(), "RISC Datapaths".into()],
        prerequisites: vec![LevelId::new("T3-SKIP")],
        unlocks_components: vec![
            "IF_UNIT".into(),
            "CTRL_UNIT".into(),
            "EX_CORE".into(),
            "MEM_SUBSYS".into(),
            "BRANCH_EVAL".into(),
            "BL16_CPU".into(),
            "BL16_PIPE".into(),
            "CACHE_16".into(),
        ],
        unlocks_tools: vec!["CpuStateInspector".into(), "PipelineVisualizer".into(), "CacheProfiler".into()],
        ports,
        hints: four_hints(
            ("Three Cases", "1. `ex_rs1 == 0` -> `0`; 2. `wb_we && wb_rd == ex_rs1` -> `wb_val`; 3. else -> `reg_val`."),
            ("Clean Ternary", "Checking `ex_rs1 == 0` first automatically prevents `R0` bypass!"),
            ("Ghost Blueprint", "1-bit `bypass` gate + 16-bit 2:1 MUX + `R0` zero mask."),
            ("Complete RTL", "Clean 2-line bypass mux.", Some("module risc_bypass(\n  input [2:0] ex_rs1, wb_rd,\n  input wb_we,\n  input [15:0] reg_val, wb_val,\n  output [15:0] alu_a\n);\n  wire bypass = wb_we & (wb_rd != 3'd0) & (wb_rd == ex_rs1);\n  assign alu_a = (ex_rs1 == 3'd0) ? 16'd0 : (bypass ? wb_val : reg_val);\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("r0_zero", 0, &[("ex_rs1", 0, 3), ("wb_rd", 0, 3), ("wb_we", 1, 1), ("reg_val", 0x9999, 16), ("wb_val", 0xAAAA, 16)], &[("alu_a", 0, 16)]),
                tv("bypass_hit", 0, &[("ex_rs1", 2, 3), ("wb_rd", 2, 3), ("wb_we", 1, 1), ("reg_val", 0x1111, 16), ("wb_val", 0x2222, 16)], &[("alu_a", 0x2222, 16)]),
                tv("no_bypass", 0, &[("ex_rs1", 2, 3), ("wb_rd", 3, 3), ("wb_we", 1, 1), ("reg_val", 0x1111, 16), ("wb_val", 0x2222, 16)], &[("alu_a", 0x1111, 16)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module risc_bypass(\n  input [2:0] ex_rs1, wb_rd,\n  input wb_we,\n  input [15:0] reg_val, wb_val,\n  output [15:0] alu_a\n);\n  // TODO: bypass wb_val when wb_we && wb_rd==ex_rs1!=0; always 0 for R0\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(64),
            par_delay: Some(6),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 20.0),
        xp_reward: 320,
    }
}
