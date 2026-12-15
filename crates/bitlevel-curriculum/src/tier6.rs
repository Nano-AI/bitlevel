//! Tier 6: Protocol Emulator ASIC Track (Capstone — Tiny Tapeout / IHP 130nm 32K-Cell Inspired)
//! (10 Core Spine + 5 Stretch Bosses + 1 Fast-Track Trial = 16 levels).

use crate::catalog::tiny_tapeout_ports;
use crate::model::{
    four_hints, tv, LevelSpec, MedalThresholds, ProtocolTestSpec, StarterTemplates, TechTreePos,
    VerificationSpec,
};
use bitlevel_core::{
    LevelId, LevelMode, LevelTrack, PortDef, ProtocolKind, TierId, TINY_TAPEOUT_CELL_BUDGET,
};

const TIER_X: f32 = 2300.0;
const CAPSTONE_NETLIST_GROUP: &str = "asic_capstone_v1";

pub fn levels() -> Vec<LevelSpec> {
    vec![
        level_6_01_pin_determinism(),
        level_6_02_osr_isr_fifo(),
        level_6_03_bitpio_decoder(),
        level_6_04_bitpio_timing_core(),
        level_6_05_bootloader_multicore(),
        level_6_06_fw_pwm_ws2812(),
        level_6_07_fw_uart_duplex(),
        level_6_08_fw_spi_modes(),
        level_6_09_fw_i2c_opendrain(),
        level_6_10_tapeout_signoff_capstone(),
        boss_6_s1_ps2(),
        boss_6_s2_jtag_swd(),
        boss_6_s3_can_bus(),
        boss_6_s4_usb_ls(),
        boss_6_s5_ethernet_10m(),
        trial_t6_skip(),
    ]
}

fn level_6_01_pin_determinism() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst_n", 1),
        PortDef::input("pin_out_val", 1),
        PortDef::input("pin_dir_oe", 1),
        PortDef::input("ext_pin_in", 1),
        PortDef::output("uio_out", 1),
        PortDef::output("uio_oe", 1),
        PortDef::output("sync_pin_in", 1),
    ];
    LevelSpec {
        id: LevelId::new("6.01"),
        tier: TierId::Tier6ProtocolAsic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::AsicProtocol],
        title: "Anatomy of Determinism (Pin Driver & Sync)".into(),
        subtitle: "Zero-Jitter GPIO, Tri-State uio_oe & 2-FF Input Sync".into(),
        summary: "Build the cycle-accurate Tiny Tapeout bidirectional GPIO pad interface with registered output, `uio_oe`, and 2-FF input sync.".into(),
        lesson_markdown: "\
# Tier 6: Programmable Protocol Emulator ASIC

General-purpose CPUs suffer interrupt latency and cache jitter. A **Protocol Emulator ASIC** (inspired by **RP2040 PIO**, **TI PRU**, and **Tiny Tapeout IHP 130nm 8x4 tile** challenges) runs compact, **1-cycle deterministic** state machines directly against chip pins—keeping the protocol in **loadable firmware**, not fixed silicon!

## Tiny Tapeout Bidirectional Pad Contract
Each bidirectional pin `uio[k]` exposes three signals:
- `uio_oe[k] = 1`: drive `uio_out[k]` onto the external wire.
- `uio_oe[k] = 0`: release the pin (`Z`, high-impedance) so external pull-ups or peripherals can drive it (essential for **I2C open-drain** and **PS/2**!).
- `uio_in[k]`: always pass external wire reads through a **2-FF synchronizer** before the core samples them.

Register `uio_out` and `uio_oe` directly on `posedge clk` (active-low `rst_n`) for zero combinational glitches on external pins!"
            .into(),
        concepts: vec![
            "Bidirectional GPIO (uio_oe)".into(),
            "Open-Drain Signaling".into(),
            "Zero-Jitter Pin Timing".into(),
        ],
        prerequisites: vec![LevelId::new("5.10")],
        unlocks_components: vec!["PIO_PAD".into()],
        unlocks_tools: vec!["ProtocolLogicAnalyzer".into(), "SiliconFloorplanView".into()],
        ports,
        hints: four_hints(
            ("Active-Low Reset (`rst_n`)", "Tiny Tapeout uses active-low reset: `if (!rst_n)` clears `uio_oe <= 0` (safe input mode on reset!)."),
            ("2-FF Input Chain", "Cascade `sync1 <= ext_pin_in; sync_pin_in <= sync1;` on `posedge clk`."),
            ("Ghost Blueprint", "Register `uio_out <= pin_out_val` and `uio_oe <= pin_dir_oe` + 2-stage synchronizer for `sync_pin_in`."),
            ("Complete RTL", "Glitch-free ASIC pad wrapper.", Some("module pio_pad(\n  input clk, rst_n, pin_out_val, pin_dir_oe, ext_pin_in,\n  output reg uio_out, uio_oe, sync_pin_in\n);\n  reg sync1;\n  always @(posedge clk) begin\n    if (!rst_n) begin\n      uio_out <= 1'b0; uio_oe <= 1'b0; sync1 <= 1'b0; sync_pin_in <= 1'b0;\n    end else begin\n      uio_out <= pin_out_val;\n      uio_oe  <= pin_dir_oe;\n      sync1   <= ext_pin_in;\n      sync_pin_in <= sync1;\n    end\n  end\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("rst_safe_hiz", 0, &[("rst_n", 0, 1), ("pin_out_val", 1, 1), ("pin_dir_oe", 1, 1), ("ext_pin_in", 1, 1)], &[("uio_out", 0, 1), ("uio_oe", 0, 1), ("sync_pin_in", 0, 1)]),
                tv("drive_low_sync1", 1, &[("rst_n", 1, 1), ("pin_out_val", 0, 1), ("pin_dir_oe", 1, 1), ("ext_pin_in", 1, 1)], &[("uio_out", 0, 1), ("uio_oe", 1, 1), ("sync_pin_in", 0, 1)]),
                tv("release_sync2", 2, &[("rst_n", 1, 1), ("pin_out_val", 0, 1), ("pin_dir_oe", 0, 1), ("ext_pin_in", 1, 1)], &[("uio_out", 0, 1), ("uio_oe", 0, 1), ("sync_pin_in", 1, 1)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module pio_pad(\n  input clk, rst_n, pin_out_val, pin_dir_oe, ext_pin_in,\n  output reg uio_out, uio_oe, sync_pin_in\n);\n  // TODO: active-low rst_n -> safe Hi-Z (uio_oe=0), registered outputs, 2-FF input sync\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            max_cells: Some(TINY_TAPEOUT_CELL_BUDGET),
            par_cells: Some(32),
            par_delay: Some(3),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 80.0),
        xp_reward: 200,
    }
}

fn level_6_02_osr_isr_fifo() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst_n", 1),
        PortDef::input("pull_en", 1),
        PortDef::input("shift_out", 1),
        PortDef::input("shift_right", 1),
        PortDef::input("tx_word", 8),
        PortDef::output("out_bit", 1),
        PortDef::output("osr_empty", 1),
    ];
    LevelSpec {
        id: LevelId::new("6.02"),
        tier: TierId::Tier6ProtocolAsic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::AsicProtocol],
        title: "Shift & Stream (OSR/ISR + Shift Counter)".into(),
        subtitle: "Configurable MSB/LSB Shift Register for All Serial Protocols".into(),
        summary: "Build the BitPIO Output Shift Register (`OSR`) supporting both LSB-first (UART) and MSB-first (SPI/I2C) shifting with an empty tracker.".into(),
        lesson_markdown: "\
# BitPIO Shift Registers (OSR & ISR)

UART transmits **LSB-first** (`shift_right = 1`), whereas SPI and I2C transmit **MSB-first** (`shift_right = 0`).
By tracking a 4-bit `bit_cnt` alongside an 8-bit `osr`:
- On `pull_en`: `osr <= tx_word; bit_cnt <= 4'd8;`
- On `shift_out` (when `bit_cnt > 0`): shift `osr` right or left and decrement `bit_cnt`.
- `out_bit = shift_right ? osr[0] : osr[7]`; `osr_empty = (bit_cnt == 4'd0)`."
            .into(),
        concepts: vec!["Output Shift Register (OSR)".into(), "MSB vs LSB Shifting".into(), "Autopull Empty Tracking".into()],
        prerequisites: vec![LevelId::new("6.01")],
        unlocks_components: vec!["PIO_SHIFT_FIFO".into()],
        unlocks_tools: vec![],
        ports,
        hints: four_hints(
            ("Dual Direction Out Bit", "`assign out_bit = shift_right ? osr[0] : osr[7];`"),
            ("Track Remaining Bits", "Start `bit_cnt <= 4'd0` on `!rst_n`, load `4'd8` on `pull_en`, decrement on `shift_out`."),
            ("Ghost Blueprint", "8-bit `osr` + 4-bit `bit_cnt` updated cleanly in one `always @(posedge clk)`."),
            ("Complete RTL", "Bidirectional OSR with empty flag.", Some("module pio_osr8(\n  input clk, rst_n, pull_en, shift_out, shift_right,\n  input [7:0] tx_word,\n  output out_bit, osr_empty\n);\n  reg [7:0] osr;\n  reg [3:0] bit_cnt;\n  assign out_bit   = shift_right ? osr[0] : osr[7];\n  assign osr_empty = (bit_cnt == 4'd0);\n  always @(posedge clk) begin\n    if (!rst_n) begin osr <= 8'd0; bit_cnt <= 4'd0; end\n    else if (pull_en) begin osr <= tx_word; bit_cnt <= 4'd8; end\n    else if (shift_out && bit_cnt != 4'd0) begin\n      osr <= shift_right ? {1'b0, osr[7:1]} : {osr[6:0], 1'b0};\n      bit_cnt <= bit_cnt - 4'd1;\n    end\n  end\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("rst", 0, &[("rst_n", 0, 1), ("pull_en", 0, 1), ("shift_out", 0, 1), ("shift_right", 1, 1), ("tx_word", 0, 8)], &[("out_bit", 0, 1), ("osr_empty", 1, 1)]),
                tv("pull_A5_lsb", 1, &[("rst_n", 1, 1), ("pull_en", 1, 1), ("shift_out", 0, 1), ("shift_right", 1, 1), ("tx_word", 0xA5, 8)], &[("out_bit", 1, 1), ("osr_empty", 0, 1)]),
                tv("shift1_lsb", 2, &[("rst_n", 1, 1), ("pull_en", 0, 1), ("shift_out", 1, 1), ("shift_right", 1, 1), ("tx_word", 0, 8)], &[("out_bit", 0, 1), ("osr_empty", 0, 1)]),
                tv("pull_80_msb", 3, &[("rst_n", 1, 1), ("pull_en", 1, 1), ("shift_out", 0, 1), ("shift_right", 0, 1), ("tx_word", 0x80, 8)], &[("out_bit", 1, 1), ("osr_empty", 0, 1)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module pio_osr8(\n  input clk, rst_n, pull_en, shift_out, shift_right,\n  input [7:0] tx_word,\n  output out_bit, osr_empty\n);\n  // TODO: implement dual-direction OSR + bit_cnt empty flag\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            max_cells: Some(TINY_TAPEOUT_CELL_BUDGET),
            par_cells: Some(140),
            par_delay: Some(8),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 200.0),
        xp_reward: 220,
    }
}

fn level_6_03_bitpio_decoder() -> LevelSpec {
    let ports = vec![
        PortDef::input("instr", 16),
        PortDef::output("opcode", 3),
        PortDef::output("delay", 5),
        PortDef::output("arg_a", 3),
        PortDef::output("arg_b", 5),
    ];
    LevelSpec {
        id: LevelId::new("6.03"),
        tier: TierId::Tier6ProtocolAsic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::AsicProtocol],
        title: "Protocol Core I: BitPIO 16-Bit Decoder".into(),
        subtitle: "Unpacking Opcode, Inline Delay/Side-Set & Operands".into(),
        summary: "Decode the compact 16-bit RP2040-PIO-inspired instruction format (`op[15:13] | delay_side[12:8] | arg_a[7:5] | arg_b[4:0]`).".into(),
        lesson_markdown: "\
# BitPIO 16-Bit Deterministic Instruction Format

Every `BitPIO` instruction packs **three actions into one 16-bit word**:
```text
[15:13] opcode (3 bits -> JMP, WAIT, IN, OUT, PUSH/PULL, MOV, IRQ, SET)
[12:8]  delay / side-set field (5 bits: 0..31 stall cycles + optional side-set pins)
[7:5]   arg_a (condition / source / destination)
[4:0]   arg_b (target addr / bit count / imm5)
```
Because every instruction is fixed-width 16 bits with zero variable-length prefixes, decoding takes **0 extra pipeline stages** and keeps our core tiny (<2,500 standard cells per SM)!"
            .into(),
        concepts: vec!["PIO Instruction Encoding".into(), "Inline Delay & Side-Set".into(), "Compact ISA Design".into()],
        prerequisites: vec![LevelId::new("6.02")],
        unlocks_components: vec!["BITPIO_DEC".into()],
        unlocks_tools: vec![],
        ports,
        hints: four_hints(
            ("Pure Bit Slicing", "All four fields are fixed bit slices of `instr[15:0]`."),
            ("Exact Ranges", "`opcode = instr[15:13]`, `delay = instr[12:8]`, `arg_a = instr[7:5]`, `arg_b = instr[4:0]`."),
            ("Ghost Blueprint", "4 continuous `assign` statements costing 0 standard cells!"),
            ("Complete RTL", "Zero-gate decoder slice.", Some("module bitpio_dec(\n  input [15:0] instr,\n  output [2:0] opcode,\n  output [4:0] delay,\n  output [2:0] arg_a,\n  output [4:0] arg_b\n);\n  assign opcode = instr[15:13];\n  assign delay  = instr[12:8];\n  assign arg_a  = instr[7:5];\n  assign arg_b  = instr[4:0];\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("set_x_7_d3", 0, &[("instr", (7 << 13) | (3 << 8) | (1 << 5) | 7, 16)], &[("opcode", 7, 3), ("delay", 3, 5), ("arg_a", 1, 3), ("arg_b", 7, 5)]),
                tv("out_pins_1_d7", 0, &[("instr", (3 << 13) | (7 << 8) | 1, 16)], &[("opcode", 3, 3), ("delay", 7, 5), ("arg_a", 0, 3), ("arg_b", 1, 5)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module bitpio_dec(\n  input [15:0] instr,\n  output [2:0] opcode,\n  output [4:0] delay,\n  output [2:0] arg_a,\n  output [4:0] arg_b\n);\n  // TODO: unpack 16-bit BitPIO fields\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            max_cells: Some(TINY_TAPEOUT_CELL_BUDGET),
            par_cells: Some(4),
            par_delay: Some(1),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 320.0),
        xp_reward: 210,
    }
}

fn level_6_04_bitpio_timing_core() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst_n", 1),
        PortDef::input("exec_en", 1),
        PortDef::input("instr_delay", 5),
        PortDef::input("wrap_top", 5),
        PortDef::input("wrap_target", 5),
        PortDef::output("pc", 5),
        PortDef::output("stalled_delay", 1),
    ];
    LevelSpec {
        id: LevelId::new("6.04"),
        tier: TierId::Tier6ProtocolAsic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::AsicProtocol],
        title: "Protocol Core II: Inline [delay] & Zero-Cycle Wrap".into(),
        subtitle: "Deterministic Cycle Counting & Free Hardware Looping".into(),
        summary: "Implement the BitPIO delay stall counter and zero-overhead `.wrap` / `.wrap_target` PC controller.".into(),
        lesson_markdown: "\
# Zero-Overhead Looping & Inline `[delay]`

Two hardware features make `BitPIO` unmatched for high-speed wire protocols:
1. **Inline `[delay]` (`0..31`):** After executing an instruction, the core decrements `delay_cnt` for `N` exact cycles—eliminating dummy `NOP` loops!
2. **Hardware `.wrap` -> `.wrap_target`:** When `pc == wrap_top`, the next PC automatically jumps to `wrap_target` in **zero extra cycles**, saving both instruction memory and cycle time!"
            .into(),
        concepts: vec!["Inline Cycle Delay".into(), "Zero-Overhead Hardware Loop".into(), "Deterministic State Machines".into()],
        prerequisites: vec![LevelId::new("6.03")],
        unlocks_components: vec!["BITPIO_CORE".into()],
        unlocks_tools: vec![],
        ports,
        hints: four_hints(
            ("Delay Counter Priority", "If `delay_cnt > 0`, decrement `delay_cnt` and hold `pc` (`stalled_delay = 1`)."),
            ("Free Wrap Check", "When advancing `pc`: `pc <= (pc == wrap_top) ? wrap_target : (pc + 5'd1);`"),
            ("Ghost Blueprint", "5-bit `pc` + 5-bit `delay_cnt`; `stalled_delay = (delay_cnt != 5'd0)`."),
            ("Complete RTL", "Compact BitPIO timing/wrap sequencer.", Some("module bitpio_seq(\n  input clk, rst_n, exec_en,\n  input [4:0] instr_delay, wrap_top, wrap_target,\n  output reg [4:0] pc,\n  output stalled_delay\n);\n  reg [4:0] delay_cnt;\n  assign stalled_delay = (delay_cnt != 5'd0);\n  always @(posedge clk) begin\n    if (!rst_n) begin pc <= 5'd0; delay_cnt <= 5'd0; end\n    else if (exec_en) begin\n      if (delay_cnt != 5'd0) delay_cnt <= delay_cnt - 5'd1;\n      else begin\n        delay_cnt <= instr_delay;\n        pc <= (pc == wrap_top) ? wrap_target : (pc + 5'd1);\n      end\n    end\n  end\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("rst", 0, &[("rst_n", 0, 1), ("exec_en", 1, 1), ("instr_delay", 0, 5), ("wrap_top", 2, 5), ("wrap_target", 1, 5)], &[("pc", 0, 5), ("stalled_delay", 0, 1)]),
                tv("pc0_d1", 1, &[("rst_n", 1, 1), ("exec_en", 1, 1), ("instr_delay", 1, 5), ("wrap_top", 2, 5), ("wrap_target", 1, 5)], &[("pc", 1, 5), ("stalled_delay", 1, 1)]),
                tv("stall_1", 2, &[("rst_n", 1, 1), ("exec_en", 1, 1), ("instr_delay", 0, 5), ("wrap_top", 2, 5), ("wrap_target", 1, 5)], &[("pc", 1, 5), ("stalled_delay", 0, 1)]),
                tv("pc1_to_2", 3, &[("rst_n", 1, 1), ("exec_en", 1, 1), ("instr_delay", 0, 5), ("wrap_top", 2, 5), ("wrap_target", 1, 5)], &[("pc", 2, 5), ("stalled_delay", 0, 1)]),
                tv("wrap_to_1", 4, &[("rst_n", 1, 1), ("exec_en", 1, 1), ("instr_delay", 0, 5), ("wrap_top", 2, 5), ("wrap_target", 1, 5)], &[("pc", 1, 5), ("stalled_delay", 0, 1)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module bitpio_seq(\n  input clk, rst_n, exec_en,\n  input [4:0] instr_delay, wrap_top, wrap_target,\n  output reg [4:0] pc,\n  output stalled_delay\n);\n  // TODO: implement delay_cnt stall and zero-cycle wrap_top -> wrap_target\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            max_cells: Some(TINY_TAPEOUT_CELL_BUDGET),
            par_cells: Some(110),
            par_delay: Some(8),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 440.0),
        xp_reward: 240,
    }
}

fn level_6_05_bootloader_multicore() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst_n", 1),
        PortDef::input("irq_set", 4),
        PortDef::input("irq_clr", 4),
        PortDef::output("irq_flags", 4),
    ];
    LevelSpec {
        id: LevelId::new("6.05"),
        tier: TierId::Tier6ProtocolAsic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::AsicProtocol],
        title: "Host Loader & Multi-Core IRQ Sync".into(),
        subtitle: "Lockstep Multi-SM Coordination & Post-Reset Firmware Load".into(),
        summary: "Build the 4-flag shared IRQ synchronization matrix connecting parallel TX/RX BitPIO state machines inside `PROTOCOL_ASIC_TOP`.".into(),
        lesson_markdown: "\
# Multi-Core Protocol ASIC & Host Bootloader

Full-duplex protocols (like simultaneous **UART TX + RX** or **SPI Master + Slave**) run **two or more independent `BitPIO` state machines** in lockstep on the same ASIC die:
- A tiny **Host Loader** clocks 16-bit firmware words into instruction SRAM after `rst_n` rises.
- A shared **4-bit `irq_flags` register** lets SM0 trigger or synchronize with SM1 in **1 exact clock cycle** (`irq_flags <= (irq_flags | irq_set) & ~irq_clr`).

Verify that `PROTOCOL_ASIC_TOP` stays comfortably under the **32,000 standard-cell** (8x4 Tiny Tapeout tiles) area budget!"
            .into(),
        concepts: vec!["Multi-SM Lockstep Sync".into(), "Host Firmware Loading".into(), "32K Cell ASIC Budgeting".into()],
        prerequisites: vec![LevelId::new("6.04")],
        unlocks_components: vec!["PROTOCOL_ASIC_TOP".into()],
        unlocks_tools: vec!["TinyTapeoutExporter".into()],
        ports,
        hints: four_hints(
            ("Atomic Set/Clear", "`irq_flags <= (irq_flags & ~irq_clr) | irq_set;` (or clear priority: `(irq_flags | irq_set) & ~irq_clr`)."),
            ("Active-Low Reset", "Clear all 4 `irq_flags <= 4'b0000` when `!rst_n`."),
            ("Ghost Blueprint", "4-bit synchronous status register with bitwise `irq_set` and `irq_clr`."),
            ("Complete RTL", "Compact 4-channel inter-core IRQ matrix.", Some("module pio_irq_matrix(\n  input clk, rst_n,\n  input [3:0] irq_set, irq_clr,\n  output reg [3:0] irq_flags\n);\n  always @(posedge clk) begin\n    if (!rst_n) irq_flags <= 4'b0000;\n    else irq_flags <= (irq_flags | irq_set) & ~irq_clr;\n  end\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("rst", 0, &[("rst_n", 0, 1), ("irq_set", 0, 4), ("irq_clr", 0, 4)], &[("irq_flags", 0, 4)]),
                tv("set_0_2", 1, &[("rst_n", 1, 1), ("irq_set", 0b0101, 4), ("irq_clr", 0, 4)], &[("irq_flags", 0b0101, 4)]),
                tv("clr_0_set_1", 2, &[("rst_n", 1, 1), ("irq_set", 0b0010, 4), ("irq_clr", 0b0001, 4)], &[("irq_flags", 0b0110, 4)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module pio_irq_matrix(\n  input clk, rst_n,\n  input [3:0] irq_set, irq_clr,\n  output reg [3:0] irq_flags\n);\n  // TODO: implement 4-bit inter-core IRQ flag matrix\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            max_cells: Some(TINY_TAPEOUT_CELL_BUDGET),
            par_cells: Some(36),
            par_delay: Some(3),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 560.0),
        xp_reward: 250,
    }
}

fn level_6_06_fw_pwm_ws2812() -> LevelSpec {
    LevelSpec {
        id: LevelId::new("6.06"),
        tier: TierId::Tier6ProtocolAsic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::AsicProtocol,
        allowed_modes: vec![LevelMode::AsicProtocol],
        title: "Firmware Trial I: Cycle-Exact PWM & WS2812B".into(),
        subtitle: "Sub-Microsecond Pulse Timing with Zero Jitter".into(),
        summary: "Load BitPIO firmware onto your ASIC to generate exact WS2812B one-wire RGB pulses (`T0H`/`T1H`) with ±0 cycle jitter.".into(),
        lesson_markdown: "\
# Firmware Trial I: WS2812B & Cycle-Exact Pulses

WS2812B addressable LEDs encode `0` and `1` purely as **pulse widths** on a single wire:
- Bit `0`: short high pulse (`3` cycles high, `7` cycles low)
- Bit `1`: long high pulse (`7` cycles high, `3` cycles low)

Using `.side_set 1`, `out x, 1`, `jmp !x`, and inline `[delay]` tags, your entire WS2812B driver fits in **4 instructions** with **zero jitter**!"
            .into(),
        concepts: vec!["Pulse-Width Encoding".into(), "Side-Set Timing".into(), "Zero-Jitter Loops".into()],
        prerequisites: vec![LevelId::new("6.05")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: tiny_tapeout_ports(),
        hints: four_hints(
            ("4-Instruction Classic", "Shift 1 bit into `X` while driving low, drive high, branch on `!X` to pick short vs long high pulse!"),
            ("Exact 10-Cycle Bit Period", "Check that both the `0` branch and `1` branch sum to the exact same 10 cycles per bit."),
            ("Ghost Blueprint", "`out x, 1 side 0 [2]` -> `jmp !x do_zero side 1 [2]` -> `jmp bitloop side 1 [3]` -> `do_zero: nop side 0 [3]`."),
            ("Reference BitPIO Firmware", "Complete 4-instruction WS2812B driver.", Some(".program ws2812\n.side_set 1\n.wrap_target\nbitloop:\n  out x, 1       side 0 [2]\n  jmp !x do_zero side 1 [2]\n  jmp bitloop    side 1 [3]\ndo_zero:\n  nop            side 0 [3]\n.wrap\n")),
        ),
        verification_spec: VerificationSpec::ProtocolAsic {
            suites: vec![ProtocolTestSpec::standard(
                ProtocolKind::Ws2812b,
                800_000,
                vec![0xFF, 0x00, 0xA5],
                2000,
            )],
            require_single_netlist: false,
        },
        starters: StarterTemplates {
            starter_pio: Some(
                ".program ws2812\n.side_set 1\n.wrap_target\nbitloop:\n  out x, 1       side 0 [2]\n  ; TODO: branch on !x for short vs long high pulse\n.wrap\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            max_cells: Some(TINY_TAPEOUT_CELL_BUDGET),
            par_cells: Some(12000),
            par_code_words: Some(6),
            par_cycles: Some(300),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 680.0),
        xp_reward: 260,
    }
}

fn level_6_07_fw_uart_duplex() -> LevelSpec {
    let mut suite = ProtocolTestSpec::standard(
        ProtocolKind::Uart,
        115_200,
        b"BITLEVEL".to_vec(),
        40_000,
    );
    suite.clock_drift_ppm = 20_000; // +/- 2% drift tolerance check!
    LevelSpec {
        id: LevelId::new("6.07"),
        tier: TierId::Tier6ProtocolAsic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::AsicProtocol,
        allowed_modes: vec![LevelMode::AsicProtocol],
        title: "Firmware Trial II: Full-Duplex UART TX & RX".into(),
        subtitle: "8N1 Framing, Baud Timing & Mid-Bit Sampling".into(),
        summary: "Emulate full-duplex 8N1 UART purely in BitPIO firmware with falling-edge detection and mid-bit RX sampling.".into(),
        lesson_markdown: "\
# Firmware Trial II: Full-Duplex UART (8N1)

UART has **no shared clock wire**—transmitter and receiver rely purely on agreed bit periods (`8` cycles/bit here):
- **TX Core:** Idle high (`1`) -> `pull` byte -> drive Start bit `0` (`[7]`) -> loop 8x `out pins, 1 [7]` -> drive Stop bit `1` (`[7]`).
- **RX Core:** `wait 0 pin 0` (start falling edge!) -> delay **1.5 bit periods** (`[10]`) to sample right in the **middle** of bit 0 -> loop 8x `in pins, 1 [7]` -> `push`!

Mid-bit sampling guarantees resilience against up to **±2% crystal clock drift**!"
            .into(),
        concepts: vec!["Asynchronous Serial (UART 8N1)".into(), "Mid-Bit Sampling".into(), "Clock Drift Tolerance".into()],
        prerequisites: vec![LevelId::new("6.06")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: tiny_tapeout_ports(),
        hints: four_hints(
            ("Why 1.5 Bit Delay on RX?", "Waiting half a bit puts you at the center of the start bit; waiting 1.5 bits lands dead-center on Data Bit 0!"),
            ("8 Cycles Per Bit", "`out pins, 1 [6]` + `jmp x-- bitloop` = `7 + 1 = 8` cycles per bit!"),
            ("Ghost Blueprint", "TX: `pull; set x, 7 side 0 [7]; bitloop: out pins, 1; jmp x-- bitloop [6]`. RX: `wait 0 pin 0; set x, 7 [10]; loop: in pins, 1; jmp x-- loop [6]; push`."),
            ("Reference UART TX Firmware", "4-instruction 8N1 UART TX.", Some(".program uart_tx\n.side_set 1 opt\n.wrap_target\n  pull           side 1 [7]\n  set x, 7       side 0 [7]\nbitloop:\n  out pins, 1\n  jmp x-- bitloop       [6]\n.wrap\n")),
        ),
        verification_spec: VerificationSpec::ProtocolAsic {
            suites: vec![suite],
            require_single_netlist: true,
        },
        starters: StarterTemplates {
            starter_pio: Some(
                ".program uart_tx\n.side_set 1 opt\n.wrap_target\n  pull           side 1 [7]\n  set x, 7       side 0 [7]\nbitloop:\n  out pins, 1\n  jmp x-- bitloop       [6]\n.wrap\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            max_cells: Some(TINY_TAPEOUT_CELL_BUDGET),
            par_cells: Some(14000),
            par_code_words: Some(12),
            require_same_netlist_group: Some(CAPSTONE_NETLIST_GROUP.into()),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 800.0),
        xp_reward: 280,
    }
}

fn level_6_08_fw_spi_modes() -> LevelSpec {
    LevelSpec {
        id: LevelId::new("6.08"),
        tier: TierId::Tier6ProtocolAsic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::AsicProtocol,
        allowed_modes: vec![LevelMode::AsicProtocol],
        title: "Firmware Trial III: Full-Duplex SPI (Modes 0–3)".into(),
        subtitle: "Synchronous MOSI/MISO Shifting with Side-Set SCLK".into(),
        summary: "Run full-duplex SPI on the exact same ASIC hardware netlist using side-set clock generation (`CPOL`/`CPHA`).".into(),
        lesson_markdown: "\
# Firmware Trial III: Full-Duplex SPI

SPI transfers 1 bit out (`MOSI`) and 1 bit in (`MISO`) on **every SCLK edge** simultaneously!
In `BitPIO`, **2 instructions** implement full-duplex SPI Mode 0 (`CPOL=0, CPHA=0`):
```pio
.program spi_mode0
.side_set 1
.wrap_target
  out pins, 1 side 0 [1]   ; drive MOSI while SCLK=0
  in  pins, 1 side 1 [1]   ; sample MISO on rising SCLK=1
.wrap
```
Notice how switching `CPOL`/`CPHA` for Modes 0–3 takes only changing the `side` bits in firmware—**zero hardware redesign**!"
            .into(),
        concepts: vec!["SPI Modes 0-3 (CPOL/CPHA)".into(), "Full-Duplex Synchronous Shifting".into(), "Side-Set Clock Generation".into()],
        prerequisites: vec![LevelId::new("6.07")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: tiny_tapeout_ports(),
        hints: four_hints(
            ("Simultaneous Clock & Data", "`out pins, 1 side 0` updates MOSI on the exact same cycle SCLK falls low!"),
            ("Sample on Rising Edge", "`in pins, 1 side 1` raises SCLK and captures MISO cleanly in Mode 0."),
            ("Ghost Blueprint", "Assert `CS_N` low, loop 8x (`out` on `SCLK=0`, `in` on `SCLK=1`), push RX byte, release `CS_N`."),
            ("Reference SPI Mode 0", "Clean 2-instruction inner loop.", Some(".program spi_mode0\n.side_set 1\n.wrap_target\n  out pins, 1 side 0 [1]\n  in  pins, 1 side 1 [1]\n.wrap\n")),
        ),
        verification_spec: VerificationSpec::ProtocolAsic {
            suites: vec![ProtocolTestSpec::standard(
                ProtocolKind::Spi,
                4_000_000,
                vec![0x9F, 0xEF, 0x40, 0x18],
                8_000,
            )],
            require_single_netlist: true,
        },
        starters: StarterTemplates {
            starter_pio: Some(
                ".program spi_mode0\n.side_set 1\n.wrap_target\n  out pins, 1 side 0 [1]\n  in  pins, 1 side 1 [1]\n.wrap\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            max_cells: Some(TINY_TAPEOUT_CELL_BUDGET),
            par_cells: Some(14000),
            par_code_words: Some(10),
            require_same_netlist_group: Some(CAPSTONE_NETLIST_GROUP.into()),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 920.0),
        xp_reward: 290,
    }
}

fn level_6_09_fw_i2c_opendrain() -> LevelSpec {
    let mut suite = ProtocolTestSpec::standard(
        ProtocolKind::I2c,
        400_000,
        vec![0x50, 0x00, 0xDE, 0xAD],
        20_000,
    );
    suite.inject_backpressure = true; // Slave injects clock stretching!
    LevelSpec {
        id: LevelId::new("6.09"),
        tier: TierId::Tier6ProtocolAsic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::AsicProtocol,
        allowed_modes: vec![LevelMode::AsicProtocol],
        title: "Firmware Trial IV: I2C (Open-Drain & Clock Stretch)".into(),
        subtitle: "pindirs Tri-State Control, START/STOP & ACK/NACK".into(),
        summary: "Master half-duplex open-drain I2C using `pindirs` (never driving high!) and `wait 1 pin` for slave clock stretching.".into(),
        lesson_markdown: "\
# Firmware Trial IV: I2C Open-Drain Controller

I2C uses just two pull-up wires (`SDA`, `SCL`) shared by many devices:
1. **Open-Drain Rule:** Keep `uio_out = 0` permanently and toggle **`pindirs` (`uio_oe`)**:
   - Drive logic `0`: `pindirs = 1` (pulls line low)
   - Release logic `1`: `pindirs = 0` (Hi-Z, external resistor pulls line high!)
2. **START / STOP:** Pull `SDA` low while `SCL` is high (`START`); release `SDA` high while `SCL` is high (`STOP`).
3. **Clock Stretching:** After releasing `SCL`, execute `wait 1 pin 1` so if a slow slave holds `SCL` low, your controller pauses automatically!"
            .into(),
        concepts: vec!["I2C Protocol".into(), "Open-Drain pindirs".into(), "Clock Stretching".into(), "ACK/NACK Sampling".into()],
        prerequisites: vec![LevelId::new("6.08")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: tiny_tapeout_ports(),
        hints: four_hints(
            ("Never Push-Pull High", "Driving `1` actively on I2C causes bus contention (`X`) when a slave pulls ACK or stretches SCL!"),
            ("Clock Stretch Wait", "Insert `wait 1 pin 1` immediately after releasing `SCL` high."),
            ("Ghost Blueprint", "Shift inverted data bit into `out pindirs, 1` -> release `SCL` -> `wait 1 pin 1` -> hold -> pull `SCL` low -> sample 9th ACK bit."),
            ("Reference I2C Bit Routine", "Open-drain bit transfer with clock-stretch wait.", Some(".program i2c_master\n.side_set 1 opt pindirs\n.wrap_target\nbitloop:\n  out pindirs, 1 [7]\n  nop            side 0 [2]\n  wait 1 pin 1   [4]\n  in pins, 1     side 1 [7]\n.wrap\n")),
        ),
        verification_spec: VerificationSpec::ProtocolAsic {
            suites: vec![suite],
            require_single_netlist: true,
        },
        starters: StarterTemplates {
            starter_pio: Some(
                ".program i2c_master\n.side_set 1 opt pindirs\n.wrap_target\n  ; TODO: open-drain bit transfer + wait 1 pin 1 for clock stretching\n  out pindirs, 1 [7]\n  wait 1 pin 1   [4]\n  in pins, 1     [7]\n.wrap\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            max_cells: Some(TINY_TAPEOUT_CELL_BUDGET),
            par_cells: Some(14000),
            par_code_words: Some(18),
            require_same_netlist_group: Some(CAPSTONE_NETLIST_GROUP.into()),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 1040.0),
        xp_reward: 320,
    }
}

fn level_6_10_tapeout_signoff_capstone() -> LevelSpec {
    let mut uart = ProtocolTestSpec::standard(ProtocolKind::Uart, 115_200, b"OK".to_vec(), 20_000);
    uart.clock_drift_ppm = 20_000;
    let spi = ProtocolTestSpec::standard(ProtocolKind::Spi, 4_000_000, vec![0xAA, 0x55], 6_000);
    let mut i2c = ProtocolTestSpec::standard(ProtocolKind::I2c, 400_000, vec![0x50, 0x42], 12_000);
    i2c.inject_backpressure = true;
    let mystery = ProtocolTestSpec::standard(ProtocolKind::Mystery, 1_000_000, vec![0xB1, 0x7E], 12_000);

    LevelSpec {
        id: LevelId::new("6.10"),
        tier: TierId::Tier6ProtocolAsic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::AsicProtocol,
        allowed_modes: vec![LevelMode::AsicProtocol],
        title: "Tier 6 Capstone: Tapeout Sign-Off & Mystery Protocol".into(),
        subtitle: "One Fixed <=32K-Cell Netlist, Four Protocols Purely in Firmware".into(),
        summary: "Pass UART, SPI, I2C, and an unseen Manchester Mystery Protocol on the EXACT SAME synthesized ASIC netlist under 32,000 standard cells.".into(),
        lesson_markdown: "\
# Tier 6 Capstone: Silicon Tapeout Sign-Off

This is the true test of a **General-Purpose Programmable Protocol Emulator ASIC**:

1. **Single Fixed Silicon Netlist:** Your hardware's `NetlistHash` MUST be 100% identical across **UART**, **SPI**, **I2C**, and the **Mystery Protocol** (Differential Manchester self-clocking stream)—proving zero hardcoded protocol cheat blocks!
2. **Tiny Tapeout Area Closure:** Total standard-cell footprint **<= 32,000 cells** (fitting cleanly inside 8×4 IHP 130nm tiles).
3. **Export Real Silicon Files:** Passing unlocks the **Tapeout Sign-Off Bundle** (`tt_um_bitlevel_asic.v`, `test.py` cocotb testbench, `info.yaml`, and firmware `.hex` images) ready for open-source ASIC synthesis and verification!"
            .into(),
        concepts: vec![
            "Single-Netlist Programmability".into(),
            "ASIC Tapeout Sign-Off".into(),
            "Manchester Encoding".into(),
            "32K-Cell Area Closure".into(),
        ],
        prerequisites: vec![LevelId::new("6.09")],
        unlocks_components: vec!["TT_UM_BITLEVEL_ASIC".into()],
        unlocks_tools: vec!["SiliconMasteryTrophy".into()],
        ports: tiny_tapeout_ports(),
        hints: four_hints(
            ("Manchester Encoding Rule", "Each bit splits into two halves: `0` = High->Low transition (`10`); `1` = Low->High transition (`01`)."),
            ("Zero Hardware Changes", "Do NOT modify your Verilog netlist—only swap the loadable `BitPIO` firmware program!"),
            ("Ghost Blueprint", "Shift 1 bit into `X`; if `!X`, emit `1` then `0`; else emit `0` then `1` with identical half-bit delays."),
            ("Reference Manchester Firmware", "Compact self-clocking Manchester TX.", Some(".program mystery_manchester\n.wrap_target\nbit:\n  out x, 1\n  jmp !x send0\n  set pins, 0 [3]\n  set pins, 1 [2]\n  jmp bit\nsend0:\n  set pins, 1 [3]\n  set pins, 0 [2]\n.wrap\n")),
        ),
        verification_spec: VerificationSpec::ProtocolAsic {
            suites: vec![uart, spi, i2c, mystery],
            require_single_netlist: true,
        },
        starters: StarterTemplates {
            starter_pio: Some(
                ".program mystery_manchester\n.wrap_target\nbit:\n  out x, 1\n  jmp !x send0\n  set pins, 0 [3]\n  set pins, 1 [2]\n  jmp bit\nsend0:\n  set pins, 1 [3]\n  set pins, 0 [2]\n.wrap\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            max_cells: Some(TINY_TAPEOUT_CELL_BUDGET),
            par_cells: Some(16000),
            par_code_words: Some(16),
            require_same_netlist_group: Some(CAPSTONE_NETLIST_GROUP.into()),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 1160.0),
        xp_reward: 600,
    }
}

fn boss_6_s1_ps2() -> LevelSpec {
    LevelSpec {
        id: LevelId::new("6.S1"),
        tier: TierId::Tier6ProtocolAsic,
        track: LevelTrack::StretchBoss,
        mode: LevelMode::AsicProtocol,
        allowed_modes: vec![LevelMode::AsicProtocol],
        title: "Stretch Boss: PS/2 Keyboard Serial".into(),
        subtitle: "Open-Drain Bidirectional 11-Bit Odd-Parity Frames".into(),
        summary: "Decode 11-bit PS/2 scancode frames (Start + 8 data LSB-first + Odd Parity + Stop) clocked by an external device.".into(),
        lesson_markdown: "\
# Stretch Boss: PS/2 Serial Protocol

PS/2 keyboards drive both `CLK` and `DATA` on open-drain lines, framing each scancode into **11 bits** sampled on the **falling edge** of `CLK`: `Start(0) + D0..D7 + OddParity + Stop(1)`."
            .into(),
        concepts: vec!["PS/2 Protocol".into(), "Falling-Edge Sampling".into(), "Odd Parity".into()],
        prerequisites: vec![LevelId::new("6.10")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: tiny_tapeout_ports(),
        hints: four_hints(
            ("11-Bit Frame", "Wait for falling edge of `CLK` (`wait 1 pin 1; wait 0 pin 1`), sample `DATA` (`in pins, 1`), repeat 11 times."),
            ("Odd Parity Check", "XOR of the 8 data bits plus parity bit must equal `1`."),
            ("Ghost Blueprint", "Set `X = 10`; loop `wait 1 pin 1; wait 0 pin 1; in pins, 1; jmp x-- loop; push`."),
            ("Reference PS/2 RX", "6-instruction PS/2 receiver.", Some(".program ps2_rx\n.wrap_target\n  set x, 10\nloop:\n  wait 1 pin 1\n  wait 0 pin 1\n  in pins, 1\n  jmp x-- loop\n  push\n.wrap\n")),
        ),
        verification_spec: VerificationSpec::ProtocolAsic {
            suites: vec![ProtocolTestSpec::standard(ProtocolKind::Ps2, 15_000, vec![0x1C, 0xF0, 0x1C], 25_000)],
            require_single_netlist: true,
        },
        starters: StarterTemplates {
            starter_pio: Some(".program ps2_rx\n.wrap_target\n  set x, 10\nloop:\n  wait 1 pin 1\n  wait 0 pin 1\n  in pins, 1\n  jmp x-- loop\n  push\n.wrap\n".into()),
            ..Default::default()
        },
        medals: MedalThresholds {
            max_cells: Some(TINY_TAPEOUT_CELL_BUDGET),
            par_cells: Some(16000),
            par_code_words: Some(10),
            require_same_netlist_group: Some(CAPSTONE_NETLIST_GROUP.into()),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 220.0),
        xp_reward: 350,
    }
}

fn boss_6_s2_jtag_swd() -> LevelSpec {
    LevelSpec {
        id: LevelId::new("6.S2"),
        tier: TierId::Tier6ProtocolAsic,
        track: LevelTrack::StretchBoss,
        mode: LevelMode::AsicProtocol,
        allowed_modes: vec![LevelMode::AsicProtocol],
        title: "Stretch Boss: JTAG / SWD Debug Probe".into(),
        subtitle: "TAP State Traversal (TCK, TMS, TDI, TDO)".into(),
        summary: "Drive IEEE 1149.1 JTAG TAP shifts (`TMS` + `TDI` out, `TDO` in) to read a simulated target chip's 32-bit `IDCODE`.".into(),
        lesson_markdown: "\
# Stretch Boss: JTAG TAP Debug Probe

JTAG is the universal hardware debugging interface for CPUs, FPGAs, and ASICs. Driving 2 bits out per `TCK` cycle (`{TMS, TDI}`) while shifting `TDO` in lets your programmable ASIC act as a real silicon debug probe!"
            .into(),
        concepts: vec!["JTAG TAP FSM".into(), "Boundary Scan".into(), "Multi-Pin Shifting".into()],
        prerequisites: vec![LevelId::new("6.10")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: tiny_tapeout_ports(),
        hints: four_hints(
            ("2-Bit Out Per TCK", "Pack `{TMS, TDI}` pairs in the TX FIFO and execute `out pins, 2 side 0` then `in pins, 1 side 1`!"),
            ("TAP Reset Sequence", "Holding `TMS=1` for 5 `TCK` pulses guarantees entry into `Test-Logic-Reset` from any state."),
            ("Ghost Blueprint", "2-instruction inner loop shifting 2 output bits + 1 input bit per `TCK` cycle."),
            ("Reference JTAG Shift", "Compact JTAG streamer.", Some(".program jtag_tap\n.side_set 1\n.wrap_target\n  out pins, 2 side 0 [1]\n  in  pins, 1 side 1 [1]\n.wrap\n")),
        ),
        verification_spec: VerificationSpec::ProtocolAsic {
            suites: vec![ProtocolTestSpec::standard(ProtocolKind::Jtag, 2_000_000, vec![0xBA, 0x00, 0x14, 0x77], 15_000)],
            require_single_netlist: true,
        },
        starters: StarterTemplates {
            starter_pio: Some(".program jtag_tap\n.side_set 1\n.wrap_target\n  out pins, 2 side 0 [1]\n  in  pins, 1 side 1 [1]\n.wrap\n".into()),
            ..Default::default()
        },
        medals: MedalThresholds {
            max_cells: Some(TINY_TAPEOUT_CELL_BUDGET),
            par_cells: Some(16000),
            par_code_words: Some(10),
            require_same_netlist_group: Some(CAPSTONE_NETLIST_GROUP.into()),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 400.0),
        xp_reward: 380,
    }
}

fn boss_6_s3_can_bus() -> LevelSpec {
    LevelSpec {
        id: LevelId::new("6.S3"),
        tier: TierId::Tier6ProtocolAsic,
        track: LevelTrack::StretchBoss,
        mode: LevelMode::AsicProtocol,
        allowed_modes: vec![LevelMode::AsicProtocol],
        title: "Stretch Boss: CAN Bus Arbitration".into(),
        subtitle: "Dominant/Recessive Wired-AND, Bit-Stuffing & CRC-15".into(),
        summary: "Transmit and arbitrate a CAN 2.0A frame using dominant (`0`) / recessive (`1`) bus sensing and 5-bit stuff insertion.".into(),
        lesson_markdown: "\
# Stretch Boss: Automotive CAN Bus

CAN uses **non-destructive bitwise arbitration**: `0` is *dominant* (driven low) and `1` is *recessive* (released). While transmitting its 11-bit ID, a node reads back the bus every bit—if it sent `1` but reads `0`, it immediately yields to the higher-priority frame!"
            .into(),
        concepts: vec!["CAN Arbitration".into(), "Bit-Stuffing (5+1)".into(), "Wired-AND Bus".into()],
        prerequisites: vec![LevelId::new("6.10")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: tiny_tapeout_ports(),
        hints: four_hints(
            ("Bit-Stuffing Rule", "After 5 consecutive identical bits on the bus, automatically insert 1 opposite-polarity stuff bit."),
            ("Arbitration Sense", "Compare transmitted recessive bit against `in pins, 1` during the ID field."),
            ("Ghost Blueprint", "Drive `pindirs` for dominant `0`, release for recessive `1`, sample at 75% of bit time."),
            ("Reference CAN Skeleton", "Bit-timed CAN transmitter.", Some(".program can_tx\n.wrap_target\n  out pindirs, 1 [5]\n  in  pins, 1    [1]\n.wrap\n")),
        ),
        verification_spec: VerificationSpec::ProtocolAsic {
            suites: vec![ProtocolTestSpec::standard(ProtocolKind::Can, 500_000, vec![0x12, 0x34, 0x56, 0x78], 30_000)],
            require_single_netlist: true,
        },
        starters: StarterTemplates {
            starter_pio: Some(".program can_tx\n.wrap_target\n  out pindirs, 1 [5]\n  in  pins, 1    [1]\n.wrap\n".into()),
            ..Default::default()
        },
        medals: MedalThresholds {
            max_cells: Some(TINY_TAPEOUT_CELL_BUDGET),
            par_cells: Some(18000),
            par_code_words: Some(24),
            require_same_netlist_group: Some(CAPSTONE_NETLIST_GROUP.into()),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 580.0),
        xp_reward: 420,
    }
}

fn boss_6_s4_usb_ls() -> LevelSpec {
    LevelSpec {
        id: LevelId::new("6.S4"),
        tier: TierId::Tier6ProtocolAsic,
        track: LevelTrack::StretchBoss,
        mode: LevelMode::AsicProtocol,
        allowed_modes: vec![LevelMode::AsicProtocol],
        title: "Stretch Boss: USB 1.1 Low-Speed (1.5 Mbps)".into(),
        subtitle: "Differential D+/D-, NRZI Encoding, Bit-Stuffing & SE0 EOP".into(),
        summary: "Generate a valid USB 1.1 Low-Speed token packet (`SYNC + PID + ADDR/ENDP + CRC5 + SE0 EOP`) at 1.5 Mbps on `D+`/`D-`.".into(),
        lesson_markdown: "\
# Stretch Boss: USB 1.1 Low-Speed (1.5 Mbps)

At 48 MHz system clock, 1.5 Mbps USB Low-Speed is **exact 32 cycles per bit**!
- **Differential J/K States:** Low-Speed idle (`J`) is `D-=1, D+=0`; `K` is `D-=0, D+=1`.
- **NRZI:** Bit `0` toggles `J <-> K`; bit `1` holds the current state (with a stuffed `0` after six `1`s).
- **EOP (End of Packet):** Two bit-times of **SE0** (`D+=0, D-=0`) followed by one `J`!"
            .into(),
        concepts: vec!["USB 1.1 Low-Speed".into(), "Differential NRZI".into(), "SE0 End-of-Packet".into()],
        prerequisites: vec![LevelId::new("6.10")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: tiny_tapeout_ports(),
        hints: four_hints(
            ("Exact 32 Cycles/Bit at 48 MHz", "`48,000,000 / 1,500,000 = 32` cycles per USB LS bit—exact integer division!"),
            ("2-Pin Differential Output", "Map `D+` and `D-` to two adjacent pins (`set pins, 0b10` = J, `0b01` = K, `0b00` = SE0)."),
            ("Ghost Blueprint", "Shift 1 bit into `X`; if `X==0` flip between J-state and K-state loops; emit 2x SE0 at packet end."),
            ("Reference USB LS NRZI Loop", "Exact 32-cycle J/K state machine.", Some(".program usb_ls_tx\n.wrap_target\nstate_j:\n  set pins, 2 [29]\n  out x, 1\n  jmp !x state_k\n  jmp state_j\nstate_k:\n  set pins, 1 [29]\n  out x, 1\n  jmp !x state_j\n  jmp state_k\n.wrap\n")),
        ),
        verification_spec: VerificationSpec::ProtocolAsic {
            suites: vec![ProtocolTestSpec::standard(ProtocolKind::UsbLs, 1_500_000, vec![0x80, 0x2D, 0x00, 0x10], 35_000)],
            require_single_netlist: true,
        },
        starters: StarterTemplates {
            starter_pio: Some(".program usb_ls_tx\n.wrap_target\nstate_j:\n  set pins, 2 [29]\n  out x, 1\n  jmp !x state_k\n  jmp state_j\nstate_k:\n  set pins, 1 [29]\n  out x, 1\n  jmp !x state_j\n  jmp state_k\n.wrap\n".into()),
            ..Default::default()
        },
        medals: MedalThresholds {
            max_cells: Some(TINY_TAPEOUT_CELL_BUDGET),
            par_cells: Some(20000),
            par_code_words: Some(24),
            require_same_netlist_group: Some(CAPSTONE_NETLIST_GROUP.into()),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 760.0),
        xp_reward: 480,
    }
}

fn boss_6_s5_ethernet_10m() -> LevelSpec {
    LevelSpec {
        id: LevelId::new("6.S5"),
        tier: TierId::Tier6ProtocolAsic,
        track: LevelTrack::StretchBoss,
        mode: LevelMode::AsicProtocol,
        allowed_modes: vec![LevelMode::AsicProtocol],
        title: "Stretch Boss: 10BASE-T Ethernet (10 Mbps)".into(),
        subtitle: "20 MHz Manchester Half-Bits, Preamble + SFD & Link Pulses".into(),
        summary: "Transmit a valid 10BASE-T Ethernet Manchester frame (56-bit Preamble + `0xD5` SFD + payload) at 10 Mbps!".into(),
        lesson_markdown: "\
# Stretch Boss: 10BASE-T Ethernet (10 Mbps)

10BASE-T Ethernet is the ultimate timing stress test: **10 Mbps** requires a **20 MHz** half-bit symbol rate!
- Preamble: 7 bytes of `0x55` (`10101010...`) + Start Frame Delimiter `0xD5` (`10101011`).
- IEEE 802.3 Manchester: bit `0` = `1 -> 0` transition; bit `1` = `0 -> 1` transition.
- Fit inside a tight 2-to-4 cycle-per-half-bit budget!"
            .into(),
        concepts: vec!["10BASE-T Ethernet".into(), "High-Speed Manchester Coding".into(), "Preamble & SFD Framing".into()],
        prerequisites: vec![LevelId::new("6.10")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: tiny_tapeout_ports(),
        hints: four_hints(
            ("20 MHz Half-Bit Budget", "At 40–60 MHz core clock, you have only 2–3 clock cycles per Manchester half-bit—every single instruction counts!"),
            ("Pre-Encode or Side-Set", "Use `out x, 1` with `.side_set 1` to emit the first half-bit simultaneously while branching!"),
            ("Ghost Blueprint", "Emit `0x55` preamble bytes, `0xD5` SFD, then stream Manchester payload bits back-to-back."),
            ("Reference 10BASE-T Inner Loop", "Tight 4-instruction Manchester TX.", Some(".program eth_10m_tx\n.side_set 1\n.wrap_target\nbit:\n  out x, 1    side 0\n  jmp !x bit0 side 0\n  jmp bit     side 1 [1]\nbit0:\n  set pins, 1 side 1\n  nop         side 0\n.wrap\n")),
        ),
        verification_spec: VerificationSpec::ProtocolAsic {
            suites: vec![ProtocolTestSpec::standard(ProtocolKind::Ethernet10M, 10_000_000, vec![0x55, 0xD5, 0xFF, 0xFF], 20_000)],
            require_single_netlist: true,
        },
        starters: StarterTemplates {
            starter_pio: Some(".program eth_10m_tx\n.side_set 1\n.wrap_target\nbit:\n  out x, 1    side 0\n  jmp !x bit0 side 0\n  jmp bit     side 1 [1]\nbit0:\n  set pins, 1 side 1\n  nop         side 0\n.wrap\n".into()),
            ..Default::default()
        },
        medals: MedalThresholds {
            max_cells: Some(TINY_TAPEOUT_CELL_BUDGET),
            par_cells: Some(22000),
            par_code_words: Some(16),
            require_same_netlist_group: Some(CAPSTONE_NETLIST_GROUP.into()),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 940.0),
        xp_reward: 520,
    }
}

fn trial_t6_skip() -> LevelSpec {
    LevelSpec {
        id: LevelId::new("T6-SKIP"),
        tier: TierId::Tier6ProtocolAsic,
        track: LevelTrack::PlacementTrial,
        mode: LevelMode::FastTrackTrial,
        allowed_modes: vec![LevelMode::AsicProtocol, LevelMode::Verilog],
        title: "Fast-Track Trial: ASIC Silicon Readiness".into(),
        subtitle: "Unlock All Stretch Protocol Bosses & Reference BitPIO ASIC".into(),
        summary: "Already building programmable protocol ASICs? Pass this UART TX determinism check to unlock all Tier 6 Reference ICs & Stretch Bosses.".into(),
        lesson_markdown: "\
# Tier 6 Fast-Track Placement Trial

Verify a deterministic 8N1 UART TX `BitPIO` firmware image on the reference `PROTOCOL_ASIC_TOP` to unlock all 5 Stretch Protocol Bosses (**PS/2, JTAG/SWD, CAN, USB 1.1 LS, 10BASE-T Ethernet**) and the full Tiny Tapeout export toolkit immediately!"
            .into(),
        concepts: vec!["BitPIO Firmware".into(), "Deterministic UART Timing".into(), "Tiny Tapeout Readiness".into()],
        prerequisites: vec![LevelId::new("T5-SKIP")],
        unlocks_components: vec![
            "PIO_PAD".into(),
            "PIO_SHIFT_FIFO".into(),
            "BITPIO_DEC".into(),
            "BITPIO_CORE".into(),
            "PROTOCOL_ASIC_TOP".into(),
            "TT_UM_BITLEVEL_ASIC".into(),
        ],
        unlocks_tools: vec![
            "ProtocolLogicAnalyzer".into(),
            "SiliconFloorplanView".into(),
            "TinyTapeoutExporter".into(),
        ],
        ports: tiny_tapeout_ports(),
        hints: four_hints(
            ("4-Instruction UART TX", "`pull side 1 [7]; set x, 7 side 0 [7]; bitloop: out pins, 1; jmp x-- bitloop [6]`."),
            ("Check Side-Set Polarity", "Idle & stop bit = `side 1`; start bit = `side 0`."),
            ("Ghost Blueprint", "1 start bit (`0`), 8 data bits LSB-first, 1 stop bit (`1`), 8 cycles/bit."),
            ("Complete Firmware", "Ready-to-verify UART TX.", Some(".program uart_tx\n.side_set 1 opt\n.wrap_target\n  pull           side 1 [7]\n  set x, 7       side 0 [7]\nbitloop:\n  out pins, 1\n  jmp x-- bitloop       [6]\n.wrap\n")),
        ),
        verification_spec: VerificationSpec::ProtocolAsic {
            suites: vec![ProtocolTestSpec::standard(ProtocolKind::Uart, 115_200, b"ASIC".to_vec(), 20_000)],
            require_single_netlist: false,
        },
        starters: StarterTemplates {
            starter_pio: Some(
                ".program uart_tx\n.side_set 1 opt\n.wrap_target\n  pull           side 1 [7]\n  set x, 7       side 0 [7]\nbitloop:\n  out pins, 1\n  jmp x-- bitloop       [6]\n.wrap\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            max_cells: Some(TINY_TAPEOUT_CELL_BUDGET),
            par_cells: Some(14000),
            par_code_words: Some(8),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 20.0),
        xp_reward: 400,
    }
}
