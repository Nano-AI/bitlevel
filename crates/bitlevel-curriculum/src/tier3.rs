//! Tier 3: HDL Bridge — Visual Schematic <-> Synthesizable Verilog RTL
//! (10 Core Spine + 2 Side-Quests + 1 Fast-Track Trial = 13 levels).

use crate::catalog::starter_schematic_from_ports;
use crate::model::{
    four_hints, tv, LevelSpec, MedalThresholds, StarterTemplates, TechTreePos, VerificationSpec,
};
use bitlevel_core::{LevelId, LevelMode, LevelTrack, PortDef, TierId};

const TIER_X: f32 = 920.0;

pub fn levels() -> Vec<LevelSpec> {
    vec![
        level_3_01_structural_mirror(),
        level_3_02_dataflow_assign(),
        level_3_03_latch_trap(),
        level_3_04_sequential_rtl(),
        level_3_05_parameterized_rtl(),
        level_3_06_fsm_rtl(),
        level_3_07_valid_ready_skid(),
        level_3_08_testbench_mutation(),
        level_3_09_area_delay_closure(),
        level_3_10_datapath16_boss(),
        side_3_s1_gray_cdc(),
        side_3_s2_crc8(),
        trial_t3_skip(),
    ]
}

fn level_3_01_structural_mirror() -> LevelSpec {
    let ports = vec![
        PortDef::input("a", 1),
        PortDef::input("b", 1),
        PortDef::input("cin", 1),
        PortDef::output("sum", 1),
        PortDef::output("cout", 1),
    ];
    let vectors = (0u64..8)
        .map(|m| {
            let (a, b, cin) = ((m >> 2) & 1, (m >> 1) & 1, m & 1);
            let t = a + b + cin;
            tv(
                format!("{a}+{b}+{cin}"),
                0,
                &[("a", a, 1), ("b", b, 1), ("cin", cin, 1)],
                &[("sum", t & 1, 1), ("cout", (t >> 1) & 1, 1)],
            )
        })
        .collect();
    LevelSpec {
        id: LevelId::new("3.01"),
        tier: TierId::Tier3HdlBridge,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::DualMirror,
        allowed_modes: vec![LevelMode::DualMirror, LevelMode::Verilog, LevelMode::Schematic],
        title: "Schematics as Text (Structural Verilog)".into(),
        subtitle: "Live Schematic <-> Verilog Mirror View".into(),
        summary: "Watch every gate and wire you place mirror live into structural Verilog—then edit the RTL directly.".into(),
        lesson_markdown: "\
# Schematics as Text: Structural Verilog

Hardware Description Languages (HDLs) like **Verilog** are *not* sequential software—they describe parallel wires and gates!

```verilog
module full_adder (
  input  wire a, b, cin,
  output wire sum, cout
);
  wire p, g1, g2;
  xor u1 (p, a, b);
  xor u2 (sum, p, cin);
  and u3 (g1, a, b);
  and u4 (g2, p, cin);
  or  u5 (cout, g1, g2);
endmodule
```

## Live Mirror Mode
Edit the schematic on the left or the Verilog code on the right—both compile into the exact same canonical hardware netlist."
            .into(),
        concepts: vec!["Structural Verilog".into(), "Modules & Ports".into(), "Netlist Equivalence".into()],
        prerequisites: vec![LevelId::new("2.10")],
        unlocks_components: vec![],
        unlocks_tools: vec!["VerilogLiveMirror".into()],
        ports: ports.clone(),
        hints: four_hints(
            ("Parallel Execution", "Gate instantiations in a Verilog module run simultaneously, just like wired ICs on a breadboard."),
            ("Port Order of Primitives", "Built-in primitives (`xor`, `and`, `or`) list the **output first**, followed by inputs: `xor u1 (out, in1, in2);`."),
            ("Ghost Blueprint", "Declare wires `p, g1, g2`, instantiate 2 `xor`, 2 `and`, and 1 `or` primitive."),
            ("Complete Structural Module", "Copy or refine the 5-gate structural Full Adder.", Some("module full_adder(\n  input  wire a, b, cin,\n  output wire sum, cout\n);\n  wire p, g1, g2;\n  xor u1(p, a, b);\n  xor u2(sum, p, cin);\n  and u3(g1, a, b);\n  and u4(g2, p, cin);\n  or  u5(cout, g1, g2);\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors,
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("full_adder", &ports)),
            starter_verilog: Some(
                "module full_adder(\n  input  wire a,\n  input  wire b,\n  input  wire cin,\n  output wire sum,\n  output wire cout\n);\n  // TODO: connect structural gates or assign equations\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(12),
            par_delay: Some(6),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 80.0),
        xp_reward: 150,
    }
}

fn level_3_02_dataflow_assign() -> LevelSpec {
    let ports = vec![
        PortDef::input("a", 8),
        PortDef::input("b", 8),
        PortDef::input("sel", 2),
        PortDef::output("y", 8),
    ];
    let vectors = vec![
        tv("sel0_add", 0, &[("a", 0x12, 8), ("b", 0x34, 8), ("sel", 0, 2)], &[("y", 0x46, 8)]),
        tv("sel1_swap_nibbles", 0, &[("a", 0xA5, 8), ("b", 0x00, 8), ("sel", 1, 2)], &[("y", 0x5A, 8)]),
        tv("sel2_xor", 0, &[("a", 0xF0, 8), ("b", 0xAA, 8), ("sel", 2, 2)], &[("y", 0x5A, 8)]),
        tv("sel3_max", 0, &[("a", 0x30, 8), ("b", 0x70, 8), ("sel", 3, 2)], &[("y", 0x70, 8)]),
        tv("sel3_max_a", 0, &[("a", 0x90, 8), ("b", 0x70, 8), ("sel", 3, 2)], &[("y", 0x90, 8)]),
    ];
    LevelSpec {
        id: LevelId::new("3.02"),
        tier: TierId::Tier3HdlBridge,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog, LevelMode::DualMirror],
        title: "Dataflow & Vectors (assign)".into(),
        subtitle: "Bus Slicing, Concatenation & Ternary Muxes".into(),
        summary: "Write concise combinational vector expressions with `[msb:lsb]` slices, `{a, b}` concatenation, and `?:`.".into(),
        lesson_markdown: "\
# Dataflow Verilog (`assign`)

Continuous `assign` statements describe combinational circuits at the bus level:
- **Slice:** `a[7:4]` (upper nibble), `a[3:0]` (lower nibble)
- **Concatenate:** `{a[3:0], a[7:4]}` (swap nibbles with zero gates—just wires!)
- **Ternary MUX:** `(a > b) ? a : b`

## Your Task
Implement a 4-mode 8-bit combinational transform using `assign`:
- `sel = 0`: `a + b`
- `sel = 1`: nibble-swapped `a` (`{a[3:0], a[7:4]}`)
- `sel = 2`: `a ^ b`
- `sel = 3`: unsigned `max(a, b)`"
            .into(),
        concepts: vec!["Continuous Assignment".into(), "Bit Slicing & Concatenation".into(), "Ternary Multiplexing".into()],
        prerequisites: vec![LevelId::new("3.01")],
        unlocks_components: vec![],
        unlocks_tools: vec!["ExternalEditorSync".into()],
        ports,
        hints: four_hints(
            ("Zero-Cost Wiring", "Bus slicing `{a[3:0], a[7:4]}` consumes **0 standard cells**—it simply renames wire indices!"),
            ("Nested Ternaries", "Chain `sel == 2'd0 ? ... : sel == 2'd1 ? ...` cleanly."),
            ("Ghost Blueprint", "Compute `sum`, `swapped`, `xored`, `maxv` as `wire [7:0]`, then mux with `sel`."),
            ("Complete Dataflow RTL", "Concise 5-line dataflow solution.", Some("module dataflow_mux(\n  input  [7:0] a, b,\n  input  [1:0] sel,\n  output [7:0] y\n);\n  wire [7:0] maxv = (a >= b) ? a : b;\n  assign y = (sel == 2'd0) ? (a + b) :\n             (sel == 2'd1) ? {a[3:0], a[7:4]} :\n             (sel == 2'd2) ? (a ^ b) : maxv;\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors,
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module dataflow_mux(\n  input  [7:0] a,\n  input  [7:0] b,\n  input  [1:0] sel,\n  output [7:0] y\n);\n  // sel: 0=a+b, 1=swap_nibbles(a), 2=a^b, 3=max(a,b)\n  assign y = 8'd0;\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(90),
            par_delay: Some(16),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 200.0),
        xp_reward: 160,
    }
}

fn level_3_03_latch_trap() -> LevelSpec {
    let ports = vec![
        PortDef::input("code", 2),
        PortDef::input("en", 1),
        PortDef::output("out_bus", 4),
    ];
    let vectors = vec![
        tv("dis", 0, &[("en", 0, 1), ("code", 2, 2)], &[("out_bus", 0b0000, 4)]),
        tv("c0", 0, &[("en", 1, 1), ("code", 0, 2)], &[("out_bus", 0b0001, 4)]),
        tv("c1", 0, &[("en", 1, 1), ("code", 1, 2)], &[("out_bus", 0b0010, 4)]),
        tv("c2", 0, &[("en", 1, 1), ("code", 2, 2)], &[("out_bus", 0b0100, 4)]),
        tv("c3", 0, &[("en", 1, 1), ("code", 3, 2)], &[("out_bus", 0b1000, 4)]),
    ];
    LevelSpec {
        id: LevelId::new("3.03"),
        tier: TierId::Tier3HdlBridge,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog],
        title: "Combinational Behavior & The Latch Trap".into(),
        subtitle: "always_comb, Complete Defaults & Zero-Latch Lint".into(),
        summary: "Fix an incomplete `always @(*)` block that accidentally synthesizes transparent latches.".into(),
        lesson_markdown: "\
# The Classic Verilog Latch Trap

Inside a combinational `always @(*)` / `always_comb` block, if **any** execution path fails to assign an output `reg`, the synthesizer *must* remember the old value—silently inferring an unwanted **level-sensitive latch**!

## Golden Synthesis Hygiene
1. Assign a **default value** at the top of `always_comb` (e.g. `out_bus = 4'b0000;`).
2. Always include a `default:` branch in every `case` statement.
3. Use blocking assignment (`=`) inside combinational blocks.

## Your Task
Repair the starter decoder so it passes all 5 functional checks AND triggers **zero latch lint warnings**."
            .into(),
        concepts: vec!["Inferred Latches".into(), "always_comb Hygiene".into(), "RTL Linting".into()],
        prerequisites: vec![LevelId::new("3.02")],
        unlocks_components: vec![],
        unlocks_tools: vec!["RtlSynthesisLinter".into()],
        ports,
        hints: four_hints(
            ("Why Latches Happen", "When `en == 0` has no `else`, hardware has to 'keep the previous value'—which is literally a latch!"),
            ("Top-of-Block Default", "Adding `out_bus = 4'b0000;` on line 1 of `always_comb` guarantees every path assigns `out_bus`."),
            ("Ghost Blueprint", "Set `out_bus = 4'b0000;` first, then `if (en) case (code) ... default: out_bus = 4'b0000; endcase`."),
            ("Latch-Free RTL", "Complete clean `always_comb` implementation.", Some("module safe_dec2x4(\n  input  [1:0] code,\n  input        en,\n  output reg [3:0] out_bus\n);\n  always @(*) begin\n    out_bus = 4'b0000;\n    if (en) begin\n      case (code)\n        2'd0: out_bus = 4'b0001;\n        2'd1: out_bus = 4'b0010;\n        2'd2: out_bus = 4'b0100;\n        default: out_bus = 4'b1000;\n      endcase\n    end\n  end\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors,
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module safe_dec2x4(\n  input  [1:0] code,\n  input        en,\n  output reg [3:0] out_bus\n);\n  // BUG: missing default / else infers a latch!\n  always @(*) begin\n    if (en) begin\n      case (code)\n        2'd0: out_bus = 4'b0001;\n        2'd1: out_bus = 4'b0010;\n        2'd2: out_bus = 4'b0100;\n      endcase\n    end\n  end\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(12),
            par_delay: Some(4),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 320.0),
        xp_reward: 160,
    }
}

fn level_3_04_sequential_rtl() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("load", 1),
        PortDef::input("shift", 1),
        PortDef::input("sin", 1),
        PortDef::input("pin", 8),
        PortDef::output("pout", 8),
        PortDef::output("sout", 1),
    ];
    LevelSpec {
        id: LevelId::new("3.04"),
        tier: TierId::Tier3HdlBridge,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog],
        title: "Sequential RTL (always_ff & <=)".into(),
        subtitle: "Blocking (=) vs. Non-Blocking (<=) Semantics".into(),
        summary: "Rewrite your Tier 2 shift register in 12 lines of idiomatic non-blocking Verilog RTL and verify equivalence.".into(),
        lesson_markdown: "\
# Sequential RTL: Non-Blocking (`<=`) Assignment

Inside `always @(posedge clk)` / `always_ff`, **always use non-blocking assignment (`<=`)**:
- All right-hand sides sample the *pre-edge* flip-flop values simultaneously.
- All left-hand sides update together on `posedge clk`—mirroring real hardware shift registers and pipelines without simulation race conditions!

## Your Task
Implement an 8-bit loadable right-shift register (`pout`, `sout = pout[0]`) using `always @(posedge clk)` and `<=`."
            .into(),
        concepts: vec!["Non-Blocking Assignment (<=)".into(), "Sequential RTL".into(), "Schematic-RTL Equivalence".into()],
        prerequisites: vec![LevelId::new("3.03")],
        unlocks_components: vec![],
        unlocks_tools: vec!["EquivalenceChecker".into()],
        ports,
        hints: four_hints(
            ("Why `<=` Matters", "If you write `b = a; c = b;` with blocking `=`, both flip-flops collapse into one! `b <= a; c <= b;` keeps them as a 2-stage pipeline."),
            ("Reset First", "Check `if (rst)` first, then `else if (load)`, then `else if (shift)`."),
            ("Ghost Blueprint", "One `always @(posedge clk)` updating `pout` + `assign sout = pout[0];`."),
            ("Complete RTL", "Idiomatic sequential shift register.", Some("module shift_reg8_rtl(\n  input clk, rst, load, shift, sin,\n  input [7:0] pin,\n  output reg [7:0] pout,\n  output sout\n);\n  always @(posedge clk) begin\n    if (rst) pout <= 8'd0;\n    else if (load) pout <= pin;\n    else if (shift) pout <= {sin, pout[7:1]};\n  end\n  assign sout = pout[0];\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("rst", 0, &[("rst", 1, 1), ("load", 0, 1), ("shift", 0, 1), ("sin", 0, 1), ("pin", 0, 8)], &[("pout", 0, 8), ("sout", 0, 1)]),
                tv("load_96", 1, &[("rst", 0, 1), ("load", 1, 1), ("shift", 0, 1), ("sin", 0, 1), ("pin", 0x96, 8)], &[("pout", 0x96, 8), ("sout", 0, 1)]),
                tv("shift1", 2, &[("rst", 0, 1), ("load", 0, 1), ("shift", 1, 1), ("sin", 1, 1), ("pin", 0, 8)], &[("pout", 0xCB, 8), ("sout", 1, 1)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module shift_reg8_rtl(\n  input clk, rst, load, shift, sin,\n  input [7:0] pin,\n  output reg [7:0] pout,\n  output sout\n);\n  // TODO: implement synchronous shift register with <=\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(90),
            par_delay: Some(5),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 440.0),
        xp_reward: 170,
    }
}

fn level_3_05_parameterized_rtl() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("en", 1),
        PortDef::input("max_val", 8),
        PortDef::output("count", 8),
        PortDef::output("wrap", 1),
    ];
    LevelSpec {
        id: LevelId::new("3.05"),
        tier: TierId::Tier3HdlBridge,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog],
        title: "Parameterized Reusable Hardware".into(),
        subtitle: "parameter WIDTH & Modulo-N Counter".into(),
        summary: "Author a width-parameterized programmable modulo-N counter ready to scale from 4-bit to 32-bit.".into(),
        lesson_markdown: "\
# Parameterized Modules (`parameter WIDTH = 8`)

Instead of hand-drawing separate 4-bit, 8-bit, and 16-bit counters, Verilog `parameter` declarations let you write **generic hardware templates** once and instantiate them at any width!

## Your Task
Build `mod_counter #(parameter WIDTH = 8)`:
- When `rst = 1`: `count <= 0`
- When `en = 1`: if `count == max_val`, wrap `count <= 0`; else `count <= count + 1`
- `wrap = en & (count == max_val)` (exact baud-rate tick pulse!)"
            .into(),
        concepts: vec!["Parameterized Verilog".into(), "Modulo-N Counters".into(), "Hardware Reuse".into()],
        prerequisites: vec![LevelId::new("3.04")],
        unlocks_components: vec!["MOD_CNT".into()],
        unlocks_tools: vec![],
        ports,
        hints: four_hints(
            ("Width-Clean Literals", "Use `{WIDTH{1'b0}}` or `0` to avoid truncation warnings when `WIDTH` changes."),
            ("Wrap Condition", "`wrap` fires on the cycle `count == max_val` while `en == 1`."),
            ("Ghost Blueprint", "`assign wrap = en & (count == max_val);` and update `count <= wrap ? 0 : (en ? count + 1 : count)`."),
            ("Complete Module", "Reusable modulo counter.", Some("module mod_counter #(\n  parameter WIDTH = 8\n)(\n  input clk, rst, en,\n  input [WIDTH-1:0] max_val,\n  output reg [WIDTH-1:0] count,\n  output wrap\n);\n  assign wrap = en & (count == max_val);\n  always @(posedge clk) begin\n    if (rst) count <= {WIDTH{1'b0}};\n    else if (en) count <= (count == max_val) ? {WIDTH{1'b0}} : (count + 1'b1);\n  end\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("rst", 0, &[("rst", 1, 1), ("en", 1, 1), ("max_val", 2, 8)], &[("count", 0, 8), ("wrap", 0, 1)]),
                tv("c1", 1, &[("rst", 0, 1), ("en", 1, 1), ("max_val", 2, 8)], &[("count", 1, 8), ("wrap", 0, 1)]),
                tv("c2_wrap", 2, &[("rst", 0, 1), ("en", 1, 1), ("max_val", 2, 8)], &[("count", 2, 8), ("wrap", 1, 1)]),
                tv("c0_after_wrap", 3, &[("rst", 0, 1), ("en", 1, 1), ("max_val", 2, 8)], &[("count", 0, 8), ("wrap", 0, 1)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module mod_counter #(\n  parameter WIDTH = 8\n)(\n  input clk, rst, en,\n  input [WIDTH-1:0] max_val,\n  output reg [WIDTH-1:0] count,\n  output wrap\n);\n  // TODO: implement parameterized modulo counter\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(115),
            par_delay: Some(14),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 560.0),
        xp_reward: 170,
    }
}

fn level_3_06_fsm_rtl() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("start", 1),
        PortDef::input("done_in", 1),
        PortDef::output("busy", 1),
        PortDef::output("complete", 1),
    ];
    LevelSpec {
        id: LevelId::new("3.06"),
        tier: TierId::Tier3HdlBridge,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog],
        title: "FSMs in Clean RTL (Two-Block Style)".into(),
        subtitle: "localparam State Encoding & Safe Recovery".into(),
        summary: "Separate state storage (`always_ff`) from next-state/output decoding (`always_comb`) in a controller FSM.".into(),
        lesson_markdown: "\
# Two-Block Synthesizable FSM Style

Industry RTL engineers separate every FSM cleanly into:
1. **State Register (`always @(posedge clk)`):** updates `state <= next_state` with `rst -> S_IDLE`.
2. **Combinational Next-State + Output (`always @(*)`):** defaults `next_state = state;` and handles every `localparam` state plus `default: next_state = S_IDLE;` for fault recovery.

## States
- `S_IDLE (0)`: `busy=0, complete=0`; on `start=1` -> `S_RUN`
- `S_RUN  (1)`: `busy=1, complete=0`; on `done_in=1` -> `S_DONE`
- `S_DONE (2)`: `busy=0, complete=1`; unconditionally returns to `S_IDLE` on next clock"
            .into(),
        concepts: vec!["Two-Block FSM".into(), "localparam Encoding".into(), "Safe State Recovery".into()],
        prerequisites: vec![LevelId::new("3.05")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports,
        hints: four_hints(
            ("Default Assignment Pattern", "Start `always @(*)` with `next_state = state; busy = 0; complete = 0;`."),
            ("Single-Cycle `complete` Pulse", "`S_DONE` sets `complete = 1` and transitions straight back to `S_IDLE`."),
            ("Ghost Blueprint", "2-bit `state, next_state` with `localparam S_IDLE=2'd0, S_RUN=2'd1, S_DONE=2'd2`."),
            ("Complete Two-Block FSM", "Clean, latch-free controller FSM.", Some("module ctrl_fsm(\n  input clk, rst, start, done_in,\n  output reg busy, complete\n);\n  localparam S_IDLE = 2'd0, S_RUN = 2'd1, S_DONE = 2'd2;\n  reg [1:0] state, next_state;\n  always @(posedge clk) state <= rst ? S_IDLE : next_state;\n  always @(*) begin\n    next_state = state; busy = 1'b0; complete = 1'b0;\n    case (state)\n      S_IDLE: if (start) next_state = S_RUN;\n      S_RUN:  begin busy = 1'b1; if (done_in) next_state = S_DONE; end\n      S_DONE: begin complete = 1'b1; next_state = S_IDLE; end\n      default: next_state = S_IDLE;\n    endcase\n  end\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("rst", 0, &[("rst", 1, 1), ("start", 0, 1), ("done_in", 0, 1)], &[("busy", 0, 1), ("complete", 0, 1)]),
                tv("start", 1, &[("rst", 0, 1), ("start", 1, 1), ("done_in", 0, 1)], &[("busy", 0, 1), ("complete", 0, 1)]),
                tv("running", 2, &[("rst", 0, 1), ("start", 0, 1), ("done_in", 1, 1)], &[("busy", 1, 1), ("complete", 0, 1)]),
                tv("done_pulse", 3, &[("rst", 0, 1), ("start", 0, 1), ("done_in", 0, 1)], &[("busy", 0, 1), ("complete", 1, 1)]),
                tv("back_idle", 4, &[("rst", 0, 1), ("start", 0, 1), ("done_in", 0, 1)], &[("busy", 0, 1), ("complete", 0, 1)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module ctrl_fsm(\n  input clk, rst, start, done_in,\n  output reg busy, complete\n);\n  localparam S_IDLE = 2'd0, S_RUN = 2'd1, S_DONE = 2'd2;\n  reg [1:0] state, next_state;\n  // TODO: implement two-block FSM\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(28),
            par_delay: Some(6),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 680.0),
        xp_reward: 180,
    }
}

fn level_3_07_valid_ready_skid() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("in_valid", 1),
        PortDef::input("in_data", 8),
        PortDef::output("in_ready", 1),
        PortDef::output("out_valid", 1),
        PortDef::output("out_data", 8),
        PortDef::input("out_ready", 1),
    ];
    LevelSpec {
        id: LevelId::new("3.07"),
        tier: TierId::Tier3HdlBridge,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog],
        title: "Ready/Valid Stream Pipeline Stage".into(),
        subtitle: "AXI-Stream Handshake & Backpressure Hygiene".into(),
        summary: "Implement a 1-entry registered `valid`/`ready` pipeline stage that never drops or duplicates bytes under stalls.".into(),
        lesson_markdown: "\
# Ready/Valid Handshaking (AXI-Stream Style)

Modern SoCs connect accelerators, FIFOs, and protocol engines using the **valid/ready** contract:
- A transfer occurs on `posedge clk` **if and only if** `valid && ready`.
- Once `out_valid` is asserted, `out_data` MUST remain stable until `out_ready` is high.

## Registered Pipeline Stage
- `in_ready = ~out_valid | out_ready` (accept new data if our register is empty *or* downstream is draining it this cycle!)
- On `posedge clk` when `in_ready`: `out_valid <= in_valid; if (in_valid) out_data <= in_data;`"
            .into(),
        concepts: vec!["Valid/Ready Handshake".into(), "Backpressure".into(), "Stream Pipelines".into()],
        prerequisites: vec![LevelId::new("3.06")],
        unlocks_components: vec!["STREAM_REG".into()],
        unlocks_tools: vec!["HandshakeAnalyzer".into()],
        ports,
        hints: four_hints(
            ("When Can We Accept?", "Our 1-deep stage can accept a new word if `!out_valid` (empty) OR `out_ready` (being consumed right now)."),
            ("No Data Loss on Stall", "When `out_valid && !out_ready`, `in_ready` goes `0` and both `out_valid` & `out_data` hold steady."),
            ("Ghost Blueprint", "`assign in_ready = ~out_valid | out_ready;` + `if (in_ready) { out_valid <= in_valid; out_data <= in_data; }`."),
            ("Complete RTL", "Compact valid/ready stage.", Some("module stream_reg(\n  input clk, rst,\n  input in_valid, input [7:0] in_data, output in_ready,\n  output reg out_valid, output reg [7:0] out_data, input out_ready\n);\n  assign in_ready = ~out_valid | out_ready;\n  always @(posedge clk) begin\n    if (rst) begin out_valid <= 1'b0; out_data <= 8'd0; end\n    else if (in_ready) begin\n      out_valid <= in_valid;\n      if (in_valid) out_data <= in_data;\n    end\n  end\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("rst", 0, &[("rst", 1, 1), ("in_valid", 0, 1), ("in_data", 0, 8), ("out_ready", 1, 1)], &[("in_ready", 1, 1), ("out_valid", 0, 1), ("out_data", 0, 8)]),
                tv("push_AB", 1, &[("rst", 0, 1), ("in_valid", 1, 1), ("in_data", 0xAB, 8), ("out_ready", 0, 1)], &[("in_ready", 0, 1), ("out_valid", 1, 1), ("out_data", 0xAB, 8)]),
                tv("stall_hold", 2, &[("rst", 0, 1), ("in_valid", 1, 1), ("in_data", 0xCD, 8), ("out_ready", 0, 1)], &[("in_ready", 0, 1), ("out_valid", 1, 1), ("out_data", 0xAB, 8)]),
                tv("drain_and_refill", 3, &[("rst", 0, 1), ("in_valid", 1, 1), ("in_data", 0xCD, 8), ("out_ready", 1, 1)], &[("in_ready", 1, 1), ("out_valid", 1, 1), ("out_data", 0xCD, 8)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module stream_reg(\n  input clk, rst,\n  input in_valid, input [7:0] in_data, output in_ready,\n  output reg out_valid, output reg [7:0] out_data, input out_ready\n);\n  // TODO: implement registered valid/ready handshake\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(64),
            par_delay: Some(4),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 800.0),
        xp_reward: 190,
    }
}

fn level_3_08_testbench_mutation() -> LevelSpec {
    let ports = vec![
        PortDef::input("a", 8),
        PortDef::input("b", 8),
        PortDef::output("diff", 8),
        PortDef::output("eq", 1),
        PortDef::output("lt", 1),
    ];
    LevelSpec {
        id: LevelId::new("3.08"),
        tier: TierId::Tier3HdlBridge,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog],
        title: "Verification Engineer: Mutation Testing".into(),
        subtitle: "Self-Checking Assertions & Bug-Hunting Coverage".into(),
        summary: "Build a rock-solid comparator/subtractor DUT and verify that corner-case vectors catch 5/5 injected hardware mutants.".into(),
        lesson_markdown: "\
# Hardware Verification & Mutation Testing

In real ASIC tapeouts, **verification takes >60% of engineering time**—you cannot patch silicon after fabrication!

**Mutation Testing** measures how strong a test suite really is: the engine injects subtle bugs (*mutants*—stuck-at-0, stuck-at-1, swapped `<` vs `<=`, inverted flags) into the netlist. A great testbench passes the golden design AND **kills 100% of mutants** by probing boundary values (`0x00`, `0xFF`, `a == b`, `a = b + 1`, `a = b - 1`)."
            .into(),
        concepts: vec!["Hardware Verification".into(), "Mutation Testing".into(), "Boundary Corner Cases".into()],
        prerequisites: vec![LevelId::new("3.07")],
        unlocks_components: vec![],
        unlocks_tools: vec!["MutationTester".into()],
        ports,
        hints: four_hints(
            ("Boundary Values Kill Mutants", "Always test `0x00`, `0xFF`, `a == b`, `a = b - 1`, and `a = b + 1`."),
            ("Three Clean Outputs", "`diff = a - b`, `eq = (a == b)`, `lt = (a < b)` (unsigned)."),
            ("Ghost Blueprint", "Dataflow module computing `diff`, `eq`, `lt` with zero latches and zero X-states."),
            ("Reference RTL", "Clean 3-assign module verified against 5 fault mutants.", Some("module cmp_sub8(\n  input  [7:0] a, b,\n  output [7:0] diff,\n  output       eq,\n  output       lt\n);\n  assign diff = a - b;\n  assign eq   = (a == b);\n  assign lt   = (a < b);\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("eq_zero", 0, &[("a", 0x00, 8), ("b", 0x00, 8)], &[("diff", 0x00, 8), ("eq", 1, 1), ("lt", 0, 1)]),
                tv("eq_max", 0, &[("a", 0xFF, 8), ("b", 0xFF, 8)], &[("diff", 0x00, 8), ("eq", 1, 1), ("lt", 0, 1)]),
                tv("lt_by_1", 0, &[("a", 0x7F, 8), ("b", 0x80, 8)], &[("diff", 0xFF, 8), ("eq", 0, 1), ("lt", 1, 1)]),
                tv("gt_by_1", 0, &[("a", 0x80, 8), ("b", 0x7F, 8)], &[("diff", 0x01, 8), ("eq", 0, 1), ("lt", 0, 1)]),
                tv("underflow", 0, &[("a", 0x00, 8), ("b", 0x01, 8)], &[("diff", 0xFF, 8), ("eq", 0, 1), ("lt", 1, 1)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: Some(5),
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module cmp_sub8(\n  input  [7:0] a,\n  input  [7:0] b,\n  output [7:0] diff,\n  output       eq,\n  output       lt\n);\n  // TODO: implement diff, eq, lt cleanly\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(75),
            par_delay: Some(16),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 920.0),
        xp_reward: 200,
    }
}

fn level_3_09_area_delay_closure() -> LevelSpec {
    let ports = vec![
        PortDef::input("a", 8),
        PortDef::input("b", 8),
        PortDef::input("c", 8),
        PortDef::input("sel", 1),
        PortDef::output("y", 8),
    ];
    LevelSpec {
        id: LevelId::new("3.09"),
        tier: TierId::Tier3HdlBridge,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog],
        title: "Synthesis & Resource Sharing Lab".into(),
        subtitle: "Cutting Standard-Cell Area by 40% via Mux Hoisting".into(),
        summary: "Refactor `sel ? (a + b) : (a + c)` into `a + (sel ? b : c)` to share one adder instead of synthesizing two.".into(),
        lesson_markdown: "\
# Resource Sharing & Area Closure

In Verilog, **how** you write an expression shapes the synthesized silicon!
- `assign y = sel ? (a + b) : (a + c);` synthesizes **TWO** adders plus a mux!
- `assign y = a + (sel ? b : c);` synthesizes **ONE** adder plus a mux—cutting cell area nearly in half!

When targeting a **32,000-cell ASIC budget** in Tier 6, resource sharing is the difference between fitting on die and failing tapeout."
            .into(),
        concepts: vec!["Resource Sharing".into(), "Area Optimization".into(), "Synthesis Awareness".into()],
        prerequisites: vec![LevelId::new("3.08")],
        unlocks_components: vec![],
        unlocks_tools: vec!["AreaCellProfiler".into()],
        ports,
        hints: four_hints(
            ("Factor Out Common Hardware", "Both branches add `a` to something. Hoist the MUX *before* the `+` operator!"),
            ("Compare Cell Metrics", "Check the live standard-cell meter before and after factoring out the adder."),
            ("Ghost Blueprint", "`wire [7:0] rhs = sel ? b : c; assign y = a + rhs;`"),
            ("Optimized RTL", "Single shared adder.", Some("module shared_adder(\n  input  [7:0] a, b, c,\n  input        sel,\n  output [7:0] y\n);\n  wire [7:0] rhs = sel ? b : c;\n  assign y = a + rhs;\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("sel1", 0, &[("a", 10, 8), ("b", 25, 8), ("c", 99, 8), ("sel", 1, 1)], &[("y", 35, 8)]),
                tv("sel0", 0, &[("a", 10, 8), ("b", 25, 8), ("c", 99, 8), ("sel", 0, 1)], &[("y", 109, 8)]),
                tv("wrap", 0, &[("a", 250, 8), ("b", 10, 8), ("c", 20, 8), ("sel", 1, 1)], &[("y", 4, 8)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module shared_adder(\n  input  [7:0] a, b, c,\n  input        sel,\n  output [7:0] y\n);\n  // Refactor to use ONE adder instead of two!\n  assign y = sel ? (a + b) : (a + c);\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(52),
            par_delay: Some(18),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 1040.0),
        xp_reward: 190,
    }
}

fn level_3_10_datapath16_boss() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("we", 1),
        PortDef::input("rd", 3),
        PortDef::input("rs1", 3),
        PortDef::input("rs2", 3),
        PortDef::input("alu_op", 3),
        PortDef::input("imm", 16),
        PortDef::input("use_imm", 1),
        PortDef::output("alu_y", 16),
        PortDef::output("zero", 1),
    ];
    LevelSpec {
        id: LevelId::new("3.10"),
        tier: TierId::Tier3HdlBridge,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog],
        title: "Tier 3 Boss: 16-Bit RTL Datapath".into(),
        subtitle: "8x16 Register File + 16-Bit ALU Subsystem".into(),
        summary: "Synthesize a 16-bit RISC execution datapath in clean Verilog under area and delay targets to unlock Tier 4.".into(),
        lesson_markdown: "\
# Tier 3 Boss: 16-Bit RISC Datapath Subsystem

Combine everything from Tier 3 into the exact execution core needed for the **BL-16 CPU**:
- **8x16 Register File** (`R0` hardwired to `16'h0000`, `R1..R7` writable on `posedge clk` when `we && rd != 0`)
- **Operand B Mux:** `op_b = use_imm ? imm : reg[rs2]`
- **16-Bit ALU (`alu_op[2:0]`):** `0=ADD, 1=SUB, 2=AND, 3=OR, 4=XOR, 5=SHL, 6=SHR, 7=SLT`
- Write `alu_y` back into `reg[rd]` on `posedge clk` when `we` is asserted!

Clearing this boss unlocks **Tier 4: CPU Architecture & Custom ISA**!"
            .into(),
        concepts: vec!["16-Bit Datapath".into(), "Register-ALU Integration".into(), "Synthesis Closure".into()],
        prerequisites: vec![LevelId::new("3.09")],
        unlocks_components: vec!["RTL_DATAPATH16".into()],
        unlocks_tools: vec!["Tier4Gate".into()],
        ports,
        hints: four_hints(
            ("Zero Register Invariant", "Force `r1 = (rs1 == 0) ? 16'd0 : regs[rs1]` and guard writes with `if (we && rd != 3'd0)`."),
            ("Immediate Loading Trick", "To load `imm` into `R1`, execute `ADD R1, R0, imm` (`rs1=0, use_imm=1, alu_op=0`)!"),
            ("Ghost Blueprint", "Register array `regs[1:7]` + combinational `op_a, op_b, alu_y` + synchronous writeback."),
            ("Complete Datapath Skeleton", "Combine RegFile + ALU cleanly.", Some("module datapath16(\n  input clk, rst, we, use_imm,\n  input [2:0] rd, rs1, rs2, alu_op,\n  input [15:0] imm,\n  output reg [15:0] alu_y,\n  output zero\n);\n  // 8x16 regfile + 16-bit ALU\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("rst", 0, &[("rst", 1, 1), ("we", 0, 1), ("rd", 0, 3), ("rs1", 0, 3), ("rs2", 0, 3), ("alu_op", 0, 3), ("imm", 0, 16), ("use_imm", 0, 1)], &[("alu_y", 0, 16), ("zero", 1, 1)]),
                tv("load_r1_10", 1, &[("rst", 0, 1), ("we", 1, 1), ("rd", 1, 3), ("rs1", 0, 3), ("rs2", 0, 3), ("alu_op", 0, 3), ("imm", 10, 16), ("use_imm", 1, 1)], &[("alu_y", 10, 16), ("zero", 0, 1)]),
                tv("load_r2_25", 2, &[("rst", 0, 1), ("we", 1, 1), ("rd", 2, 3), ("rs1", 0, 3), ("rs2", 0, 3), ("alu_op", 0, 3), ("imm", 25, 16), ("use_imm", 1, 1)], &[("alu_y", 25, 16), ("zero", 0, 1)]),
                tv("add_r3_r1_r2", 3, &[("rst", 0, 1), ("we", 1, 1), ("rd", 3, 3), ("rs1", 1, 3), ("rs2", 2, 3), ("alu_op", 0, 3), ("imm", 0, 16), ("use_imm", 0, 1)], &[("alu_y", 35, 16), ("zero", 0, 1)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module datapath16(\n  input clk, rst, we, use_imm,\n  input [2:0] rd, rs1, rs2, alu_op,\n  input [15:0] imm,\n  output reg [15:0] alu_y,\n  output zero\n);\n  // TODO: 8x16 regfile (R0=0) + 16-bit ALU\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(1400),
            par_delay: Some(26),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 1160.0),
        xp_reward: 350,
    }
}

fn side_3_s1_gray_cdc() -> LevelSpec {
    let ports = vec![
        PortDef::input("bin_in", 4),
        PortDef::output("gray_out", 4),
        PortDef::output("bin_back", 4),
    ];
    let vectors = (0u64..16)
        .map(|b| {
            let g = b ^ (b >> 1);
            tv(
                format!("b={b:04b}"),
                0,
                &[("bin_in", b, 4)],
                &[("gray_out", g, 4), ("bin_back", b, 4)],
            )
        })
        .collect();
    LevelSpec {
        id: LevelId::new("3.S1"),
        tier: TierId::Tier3HdlBridge,
        track: LevelTrack::SideQuest,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog],
        title: "Gray-Code CDC Pointer Codec".into(),
        subtitle: "Multi-Bit Clock-Domain Pointer Safety".into(),
        summary: "Encode and decode 4-bit binary pointers to Gray code so adjacent counts flip exactly 1 bit across async clocks.".into(),
        lesson_markdown: "\
# Gray Code for Asynchronous FIFOs

Synchronizing a multi-bit binary counter directly across clock domains fails because `0111 -> 1000` flips 4 bits at once (skew can sample `1111`!). **Gray Code** (`g = b ^ (b >> 1)`) guarantees consecutive integers differ by **at most 1 bit**."
            .into(),
        concepts: vec!["Gray Code".into(), "Async FIFO CDC".into(), "Prefix XOR Decoding".into()],
        prerequisites: vec![LevelId::new("3.05")],
        unlocks_components: vec!["GRAY4_CODEC".into()],
        unlocks_tools: vec![],
        ports,
        hints: four_hints(
            ("Encode Formula", "`gray_out = bin_in ^ (bin_in >> 1)`."),
            ("Decode Formula", "MSB stays identical (`bin[3] = gray[3]`), and each lower bit is `bin[i] = bin[i+1] ^ gray[i]`."),
            ("Ghost Blueprint", "One line for `gray_out`, prefix XOR chain for `bin_back`."),
            ("Complete RTL", "Compact Gray codec.", Some("module gray4_codec(\n  input  [3:0] bin_in,\n  output [3:0] gray_out,\n  output [3:0] bin_back\n);\n  assign gray_out = bin_in ^ (bin_in >> 1);\n  assign bin_back[3] = gray_out[3];\n  assign bin_back[2] = bin_back[3] ^ gray_out[2];\n  assign bin_back[1] = bin_back[2] ^ gray_out[1];\n  assign bin_back[0] = bin_back[1] ^ gray_out[0];\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors,
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module gray4_codec(\n  input  [3:0] bin_in,\n  output [3:0] gray_out,\n  output [3:0] bin_back\n);\n  // TODO: binary <-> gray conversion\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(14),
            par_delay: Some(4),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 560.0),
        xp_reward: 180,
    }
}

fn side_3_s2_crc8() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("en", 1),
        PortDef::input("bit_in", 1),
        PortDef::output("crc", 8),
    ];
    // Bit-serial CRC-8 poly 0x07 (x^8 + x^2 + x + 1)
    let mut c = 0u64;
    let mut vectors = vec![tv("rst", 0, &[("rst", 1, 1), ("en", 0, 1), ("bit_in", 0, 1)], &[("crc", 0, 8)])];
    for (i, &b) in [1u64, 0, 1, 1, 0, 0, 1, 0].iter().enumerate() {
        let fb = ((c >> 7) ^ b) & 1;
        c = ((c << 1) & 0xFF) ^ if fb == 1 { 0x07 } else { 0 };
        vectors.push(tv(
            format!("bit_{i}"),
            (i + 1) as u64,
            &[("rst", 0, 1), ("en", 1, 1), ("bit_in", b, 1)],
            &[("crc", c, 8)],
        ));
    }
    LevelSpec {
        id: LevelId::new("3.S2"),
        tier: TierId::Tier3HdlBridge,
        track: LevelTrack::SideQuest,
        mode: LevelMode::Verilog,
        allowed_modes: vec![LevelMode::Verilog],
        title: "CRC-8 Hardware Accelerator".into(),
        subtitle: "Polynomial Division Over GF(2) for Wire Protocols".into(),
        summary: "Compute bit-serial CRC-8 (polynomial `0x07`) on incoming wire streams—essential for CAN, USB, and Ethernet.".into(),
        lesson_markdown: "\
# Hardware CRC-8 Generator (`0x07`)

Cyclic Redundancy Checks detect burst bit errors on serial buses (USB CRC-5, CAN CRC-15, Ethernet CRC-32). In hardware, polynomial division over GF(2) is just an 8-bit shift register with XOR taps at bits where the generator polynomial has a `1` (`x^8 + x^2 + x + 1` -> mask `0x07`)!"
            .into(),
        concepts: vec!["CRC Polynomial Division".into(), "Error Detection".into(), "Bit-Serial Accelerators".into()],
        prerequisites: vec![LevelId::new("3.05")],
        unlocks_components: vec!["CRC8".into()],
        unlocks_tools: vec![],
        ports,
        hints: four_hints(
            ("Feedback Bit", "`fb = crc[7] ^ bit_in`."),
            ("Shift & Tap", "`next_crc = {crc[6:0], 1'b0} ^ (fb ? 8'h07 : 8'h00)`."),
            ("Ghost Blueprint", "Update `crc <= next_crc` when `en` is asserted; synchronous `rst` clears `crc <= 8'h00`."),
            ("Complete RTL", "Compact bit-serial CRC-8.", Some("module crc8_serial(\n  input clk, rst, en, bit_in,\n  output reg [7:0] crc\n);\n  wire fb = crc[7] ^ bit_in;\n  always @(posedge clk) begin\n    if (rst) crc <= 8'h00;\n    else if (en) crc <= {crc[6:0], 1'b0} ^ (fb ? 8'h07 : 8'h00);\n  end\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors,
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: None,
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module crc8_serial(\n  input clk, rst, en, bit_in,\n  output reg [7:0] crc\n);\n  // TODO: poly 0x07 bit-serial CRC-8\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(58),
            par_delay: Some(5),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 740.0),
        xp_reward: 200,
    }
}

fn trial_t3_skip() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("we", 1),
        PortDef::input("din", 8),
        PortDef::output("dout", 8),
        PortDef::output("parity", 1),
    ];
    LevelSpec {
        id: LevelId::new("T3-SKIP"),
        tier: TierId::Tier3HdlBridge,
        track: LevelTrack::PlacementTrial,
        mode: LevelMode::FastTrackTrial,
        allowed_modes: vec![LevelMode::Verilog],
        title: "Fast-Track Trial: Synthesizable Parity Register".into(),
        subtitle: "Skip Ahead to Tier 4 (CPU Architecture)".into(),
        summary: "Already fluent in synthesizable Verilog? Write a latch-free sequential parity-checked register passing mutation checks.".into(),
        lesson_markdown: "\
# Tier 3 Fast-Track Placement Trial

Write a clean, latch-free, non-blocking sequential Verilog module `parity_reg8` that stores `din` on `posedge clk` when `we=1` (synchronous reset to `0`) and outputs `parity = ^dout` (even parity reduction XOR), catching all injected faults.

Passing unlocks **Tier 4: CPU Architecture & Custom ISA** and all Tier 3 tools!"
            .into(),
        concepts: vec!["Synthesizable Verilog".into(), "Reduction XOR Parity".into(), "Lint Cleanliness".into()],
        prerequisites: vec![LevelId::new("T2-SKIP")],
        unlocks_components: vec!["MOD_CNT".into(), "STREAM_REG".into(), "RTL_DATAPATH16".into()],
        unlocks_tools: vec![
            "VerilogLiveMirror".into(),
            "ExternalEditorSync".into(),
            "RtlSynthesisLinter".into(),
            "MutationTester".into(),
        ],
        ports,
        hints: four_hints(
            ("Reduction XOR", "In Verilog, `^dout` XORs all 8 bits together into a 1-bit parity flag."),
            ("Lint Checklist", "Use `<=` inside `always @(posedge clk)` and `assign` for combinational parity."),
            ("Ghost Blueprint", "One `always @(posedge clk)` for `dout` + `assign parity = ^dout;`."),
            ("Complete RTL", "Clean 10-line solution.", Some("module parity_reg8(\n  input clk, rst, we,\n  input [7:0] din,\n  output reg [7:0] dout,\n  output parity\n);\n  always @(posedge clk) begin\n    if (rst) dout <= 8'd0;\n    else if (we) dout <= din;\n  end\n  assign parity = ^dout;\nendmodule\n")),
        ),
        verification_spec: VerificationSpec::VerilogRtl {
            vectors: vec![
                tv("rst", 0, &[("rst", 1, 1), ("we", 0, 1), ("din", 0, 8)], &[("dout", 0, 8), ("parity", 0, 1)]),
                tv("odd_bits", 1, &[("rst", 0, 1), ("we", 1, 1), ("din", 0x07, 8)], &[("dout", 0x07, 8), ("parity", 1, 1)]),
                tv("even_bits", 2, &[("rst", 0, 1), ("we", 1, 1), ("din", 0x0F, 8)], &[("dout", 0x0F, 8), ("parity", 0, 1)]),
                tv("hold", 3, &[("rst", 0, 1), ("we", 0, 1), ("din", 0x01, 8)], &[("dout", 0x0F, 8), ("parity", 0, 1)]),
            ],
            forbid_latches: true,
            forbid_blocking_in_ff: true,
            required_mutant_kills: Some(3),
        },
        starters: StarterTemplates {
            starter_verilog: Some(
                "module parity_reg8(\n  input clk, rst, we,\n  input [7:0] din,\n  output reg [7:0] dout,\n  output parity\n);\n  // TODO: implement latch-free synchronous register + reduction parity\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_cells: Some(68),
            par_delay: Some(6),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 20.0),
        xp_reward: 300,
    }
}
