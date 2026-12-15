//! Tier 2: Sequential Logic & Timing (10 Core Spine + 3 Side-Quests + 1 Fast-Track Trial = 14 levels).

use crate::catalog::starter_schematic_from_ports;
use crate::model::{
    four_hints, tv, LevelSpec, MedalThresholds, StarterTemplates, TechTreePos, VerificationSpec,
};
use bitlevel_core::{LevelId, LevelMode, LevelTrack, PortDef, TierId};

const TIER_X: f32 = 460.0;

pub fn levels() -> Vec<LevelSpec> {
    vec![
        level_2_01_sr_latch(),
        level_2_02_dff(),
        level_2_03_reg8(),
        level_2_04_counter_clkdiv(),
        level_2_05_shift_reg(),
        level_2_06_regfile(),
        level_2_07_timing_lab(),
        level_2_08_fsm_seq_det(),
        level_2_09_cdc_sync(),
        level_2_10_fifo_boss(),
        side_2_s1_lfsr(),
        side_2_s2_debounce_pwm(),
        side_2_s3_ring_arbiter(),
        trial_t2_skip(),
    ]
}

fn level_2_01_sr_latch() -> LevelSpec {
    let ports = vec![
        PortDef::input("s", 1),
        PortDef::input("r", 1),
        PortDef::output("q", 1),
        PortDef::output("q_n", 1),
    ];
    LevelSpec {
        id: LevelId::new("2.01"),
        tier: TierId::Tier2Sequential,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Feedback & Memory (SR Latch)".into(),
        subtitle: "Bistable Circuits That Remember a Bit".into(),
        summary: "Cross-couple two NOR gates so a circuit holds its state even after inputs return to 0.".into(),
        lesson_markdown: "\
# Feedback & Bistability: The SR Latch

Combinational circuits forget the moment their inputs change. Adding a **feedback loop** creates **bistability**—a circuit with two stable states (`q = 0` and `q = 1`).

## Cross-Coupled NOR SR Latch
- `s = 1, r = 0`: **Set** (`q = 1, q_n = 0`)
- `s = 0, r = 1`: **Reset** (`q = 0, q_n = 1`)
- `s = 0, r = 0`: **Hold** (retains previous `q`!)
- `s = 1, r = 1`: **Forbidden** (both outputs forced `0`; releasing simultaneously races to `X`!)

## Your Task
Wire two cross-coupled `NOR` gates and verify Set, Hold, Reset, and Hold across clock ticks."
            .into(),
        concepts: vec!["Bistability".into(), "Feedback Loops".into(), "SR Latch".into()],
        prerequisites: vec![LevelId::new("1.12")],
        unlocks_components: vec!["SR_LATCH".into()],
        unlocks_tools: vec!["WaveformViewer".into()],
        ports: ports.clone(),
        hints: four_hints(
            ("Cross-Coupling", "`q = NOR(r, q_n)` and `q_n = NOR(s, q)`. Notice `r` connects to the `q` NOR gate!"),
            ("Why Forbidden?", "When both `s=1` and `r=1`, both NOR outputs collapse to `0`, breaking the `q_n = ~q` invariant."),
            ("Ghost Blueprint", "Top NOR: inputs `(r, q_n)` -> `q`. Bottom NOR: inputs `(s, q)` -> `q_n`."),
            ("Exact Wiring", "Wire `R` to `NOR1.a`, `NOR2.y` to `NOR1.b`; wire `S` to `NOR2.a`, `NOR1.y` to `NOR2.b`.", Some("// Cross-coupled NOR SR latch")),
        ),
        verification_spec: VerificationSpec::Sequential {
            vectors: vec![
                tv("reset", 0, &[("s", 0, 1), ("r", 1, 1)], &[("q", 0, 1), ("q_n", 1, 1)]),
                tv("hold_0", 1, &[("s", 0, 1), ("r", 0, 1)], &[("q", 0, 1), ("q_n", 1, 1)]),
                tv("set", 2, &[("s", 1, 1), ("r", 0, 1)], &[("q", 1, 1), ("q_n", 0, 1)]),
                tv("hold_1", 3, &[("s", 0, 1), ("r", 0, 1)], &[("q", 1, 1), ("q_n", 0, 1)]),
                tv("reset_again", 4, &[("s", 0, 1), ("r", 1, 1)], &[("q", 0, 1), ("q_n", 1, 1)]),
            ],
            clock_port: "clk".into(),
            reset_port: None,
            check_setup_hold: false,
            check_cdc_sync: false,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("sr_latch", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(2),
            par_delay: Some(2),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 80.0),
        xp_reward: 110,
    }
}

fn level_2_02_dff() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("d", 1),
        PortDef::output("q", 1),
    ];
    LevelSpec {
        id: LevelId::new("2.02"),
        tier: TierId::Tier2Sequential,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Taming Time (Edge-Triggered DFF)".into(),
        subtitle: "Master-Slave Sampling on Rising Clock Edges".into(),
        summary: "Prevent transparent race-through by cascading two D latches with opposite clock phases into a D Flip-Flop.".into(),
        lesson_markdown: "\
# From Level-Sensitive Latch to Edge-Triggered Flip-Flop

A gated **D Latch** is *transparent* while `clk = 1`: any glitch on `d` passes straight through to `q`. In a feedback system (like a counter), transparency causes signals to race around loops unpredictably!

## The Master-Slave Solution
Cascade two D latches in series:
1. **Master latch** opens when `clk = 0` (`~clk`), capturing `d`.
2. **Slave latch** opens when `clk = 1` (`clk`), publishing the master's value to `q` at the exact **rising edge (`posedge clk`)** while the master slams shut.

## Your Task
Build a rising-edge **D Flip-Flop (`DFF`)** whose output `q` updates strictly on `posedge clk`."
            .into(),
        concepts: vec!["D Flip-Flop".into(), "Edge Triggering".into(), "Master-Slave Latches".into()],
        prerequisites: vec![LevelId::new("2.01")],
        unlocks_components: vec!["DFF".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Airlock Analogy", "Like a spacecraft airlock, both doors (`~clk` and `clk`) are never open simultaneously."),
            ("Clock Phase", "Which latch should receive `~clk` so the overall flip-flop triggers on the *rising* edge (`0 -> 1`)?"),
            ("Ghost Blueprint", "`D -> Master DLatch(en = ~clk) -> mid -> Slave DLatch(en = clk) -> Q`."),
            ("Worked Structure", "Place two `DLatch` (or gated SR latches) and one `NOT` on `clk` feeding the Master's enable.", Some("always @(posedge clk) q <= d;")),
        ),
        verification_spec: VerificationSpec::Sequential {
            vectors: vec![
                tv("load_1", 0, &[("d", 1, 1)], &[("q", 1, 1)]),
                tv("load_0", 1, &[("d", 0, 1)], &[("q", 0, 1)]),
                tv("load_1_again", 2, &[("d", 1, 1)], &[("q", 1, 1)]),
                tv("hold_1", 3, &[("d", 1, 1)], &[("q", 1, 1)]),
            ],
            clock_port: "clk".into(),
            reset_port: None,
            check_setup_hold: false,
            check_cdc_sync: false,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("dff", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(9),
            par_delay: Some(3),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 200.0),
        xp_reward: 130,
    }
}

fn level_2_03_reg8() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("we", 1),
        PortDef::input("d", 8),
        PortDef::output("q", 8),
    ];
    LevelSpec {
        id: LevelId::new("2.03"),
        tier: TierId::Tier2Sequential,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Synchronous Reset & 8-Bit Register".into(),
        subtitle: "Write-Enable Gating & Clean Initialization".into(),
        summary: "Store an 8-bit word with write-enable hold behavior and synchronous reset to zero.".into(),
        lesson_markdown: "\
# 8-Bit Register with Write-Enable & Synchronous Reset

Real hardware registers don't blindly overwrite their contents every cycle. Instead, a **2:1 MUX** feeds each flip-flop's `D` input:
- If `rst = 1`: load `8'h00` on `posedge clk`
- Else if `we = 1`: load `d` on `posedge clk`
- Else: feed `q` back into `D` to **hold** the current value!

> **Design Rule:** Never gate the `clk` wire with `we`! Gated clocks cause clock skew and timing glitches. Always use a data-path MUX instead."
            .into(),
        concepts: vec!["Synchronous Reset".into(), "Write Enable".into(), "Clock Gating Avoidance".into()],
        prerequisites: vec![LevelId::new("2.02")],
        unlocks_components: vec!["REG8".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Priority Order", "Reset has higher priority than write-enable (`rst ? 0 : (we ? d : q)`)."),
            ("Never Gate `clk`", "Keep `clk` wired straight to every `DFF` clock pin; put `we` and `rst` on the `D` input mux."),
            ("Ghost Blueprint", "`MUX2(q, d, we) -> MUX2(prev, 0, rst) -> 8x DFF -> q`."),
            ("Verilog Reference", "Clean synchronous register behavior.", Some("always @(posedge clk) begin\n  if (rst) q <= 8'd0;\n  else if (we) q <= d;\nend")),
        ),
        verification_spec: VerificationSpec::Sequential {
            vectors: vec![
                tv("rst", 0, &[("rst", 1, 1), ("we", 1, 1), ("d", 0xAA, 8)], &[("q", 0x00, 8)]),
                tv("write_5A", 1, &[("rst", 0, 1), ("we", 1, 1), ("d", 0x5A, 8)], &[("q", 0x5A, 8)]),
                tv("hold_5A", 2, &[("rst", 0, 1), ("we", 0, 1), ("d", 0xFF, 8)], &[("q", 0x5A, 8)]),
                tv("write_C3", 3, &[("rst", 0, 1), ("we", 1, 1), ("d", 0xC3, 8)], &[("q", 0xC3, 8)]),
                tv("rst_clear", 4, &[("rst", 1, 1), ("we", 0, 1), ("d", 0x11, 8)], &[("q", 0x00, 8)]),
            ],
            clock_port: "clk".into(),
            reset_port: Some("rst".into()),
            check_setup_hold: false,
            check_cdc_sync: false,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("reg8", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(80),
            par_delay: Some(5),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 320.0),
        xp_reward: 140,
    }
}

fn level_2_04_counter_clkdiv() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("load", 1),
        PortDef::input("d", 8),
        PortDef::output("count", 8),
        PortDef::output("tick", 1),
    ];
    LevelSpec {
        id: LevelId::new("2.04"),
        tier: TierId::Tier2Sequential,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Counters & Clock Dividers".into(),
        subtitle: "Program Counter Precursor & Baud Tick Generation".into(),
        summary: "Build a loadable 8-bit counter that increments every cycle and pulses `tick` on wrap-around.".into(),
        lesson_markdown: "\
# Loadable Counter & Clock Divider

Combine an 8-bit **Register** with an **Adder (`+1`)** and a `load` MUX and you have just built the skeleton of a CPU **Program Counter (PC)** *and* a serial **Baud-Rate Generator**!

- `rst = 1`: `count <= 0`
- `load = 1`: `count <= d` (jump / reload!)
- otherwise: `count <= count + 1`
- `tick = (count == 8'hFF)` (single-cycle terminal-count pulse)

## Your Task
Wire `CNT8` with `rst`, `load`, `d`, `count`, and `tick`."
            .into(),
        concepts: vec!["Loadable Counters".into(), "Clock Division".into(), "Terminal Count".into()],
        prerequisites: vec![LevelId::new("2.03")],
        unlocks_components: vec!["CNT8".into(), "CLK_DIV".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Next-State Feedback", "`next = load ? d : (count + 1)` fed into `REG8` with `we = 1`."),
            ("Terminal Count Pulse", "`tick` is combinational: `1` only when all 8 bits of `count` are `1` (`&count`)."),
            ("Ghost Blueprint", "`REG8.q -> ADD8(+, 1) -> MUX2(inc, d, load) -> REG8.d`; `AND_reduce(REG8.q) -> tick`."),
            ("Worked Verilog", "Clean synchronous counter with wrap pulse.", Some("always @(posedge clk) begin\n  if (rst) count <= 8'd0;\n  else if (load) count <= d;\n  else count <= count + 8'd1;\nend\nassign tick = (count == 8'hFF);")),
        ),
        verification_spec: VerificationSpec::Sequential {
            vectors: vec![
                tv("rst", 0, &[("rst", 1, 1), ("load", 0, 1), ("d", 0, 8)], &[("count", 0, 8), ("tick", 0, 1)]),
                tv("inc1", 1, &[("rst", 0, 1), ("load", 0, 1), ("d", 0, 8)], &[("count", 1, 8), ("tick", 0, 1)]),
                tv("load_FE", 2, &[("rst", 0, 1), ("load", 1, 1), ("d", 0xFE, 8)], &[("count", 0xFE, 8), ("tick", 0, 1)]),
                tv("hit_FF", 3, &[("rst", 0, 1), ("load", 0, 1), ("d", 0, 8)], &[("count", 0xFF, 8), ("tick", 1, 1)]),
                tv("wrap_00", 4, &[("rst", 0, 1), ("load", 0, 1), ("d", 0, 8)], &[("count", 0x00, 8), ("tick", 0, 1)]),
            ],
            clock_port: "clk".into(),
            reset_port: Some("rst".into()),
            check_setup_hold: false,
            check_cdc_sync: false,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("cnt8", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(135),
            par_delay: Some(18),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 440.0),
        xp_reward: 150,
    }
}

fn level_2_05_shift_reg() -> LevelSpec {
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
        id: LevelId::new("2.05"),
        tier: TierId::Tier2Sequential,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Shift Registers (SIPO & PISO)".into(),
        subtitle: "Serial-to-Parallel & Parallel-to-Serial Conversion".into(),
        summary: "Build a combined 8-bit shift register—the direct hardware ancestor of UART, SPI, and BitPIO OSR/ISR.".into(),
        lesson_markdown: "\
# Shift Registers: Bridging Parallel Buses and Serial Wires

Inside a chip, data travels on parallel buses (`8/16/32` bits wide). Outside a chip, pins are expensive—so protocols like **UART, SPI, and I2C** send one bit at a time!

- **PISO (Parallel-In, Serial-Out):** `load = 1` captures `pin[7:0]`; each `shift = 1` cycle shifts right (`{sin, pout[7:1]}`), streaming `sout = pout[0]` LSB-first.
- **SIPO (Serial-In, Parallel-Out):** shifting `sin` in 8 times assembles a full parallel byte in `pout[7:0]`.

## Your Task
Implement an 8-bit right-shift register (`load` overrides `shift`) outputting `pout[7:0]` and `sout = pout[0]`."
            .into(),
        concepts: vec!["SIPO / PISO".into(), "Serial Framing".into(), "LSB-First Shifting".into()],
        prerequisites: vec![LevelId::new("2.04")],
        unlocks_components: vec!["SIPO8".into(), "PISO8".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Right-Shift Concatenation", "On `shift = 1`: `next_pout = {sin, pout[7:1]}`."),
            ("Serial Output Pin", "`sout` is simply bit 0 (`pout[0]`), ready immediately after `load`."),
            ("Ghost Blueprint", "Feed `MUX(pout, {sin, pout[7:1]}, shift)` then `MUX(..., pin, load)` into `REG8`."),
            ("Worked Verilog", "Right-shifting SIPO/PISO register.", Some("always @(posedge clk) begin\n  if (rst) pout <= 8'd0;\n  else if (load) pout <= pin;\n  else if (shift) pout <= {sin, pout[7:1]};\nend\nassign sout = pout[0];")),
        ),
        verification_spec: VerificationSpec::Sequential {
            vectors: vec![
                tv("rst", 0, &[("rst", 1, 1), ("load", 0, 1), ("shift", 0, 1), ("sin", 0, 1), ("pin", 0, 8)], &[("pout", 0x00, 8), ("sout", 0, 1)]),
                tv("load_A5", 1, &[("rst", 0, 1), ("load", 1, 1), ("shift", 0, 1), ("sin", 0, 1), ("pin", 0xA5, 8)], &[("pout", 0xA5, 8), ("sout", 1, 1)]),
                tv("shift1_in1", 2, &[("rst", 0, 1), ("load", 0, 1), ("shift", 1, 1), ("sin", 1, 1), ("pin", 0, 8)], &[("pout", 0xD2, 8), ("sout", 0, 1)]),
                tv("shift2_in0", 3, &[("rst", 0, 1), ("load", 0, 1), ("shift", 1, 1), ("sin", 0, 1), ("pin", 0, 8)], &[("pout", 0x69, 8), ("sout", 1, 1)]),
            ],
            clock_port: "clk".into(),
            reset_port: Some("rst".into()),
            check_setup_hold: false,
            check_cdc_sync: false,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("shift_reg8", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(110),
            par_delay: Some(6),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 560.0),
        xp_reward: 160,
    }
}

fn level_2_06_regfile() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("we", 1),
        PortDef::input("waddr", 3),
        PortDef::input("wdata", 8),
        PortDef::input("raddr1", 3),
        PortDef::input("raddr2", 3),
        PortDef::output("rdata1", 8),
        PortDef::output("rdata2", 8),
    ];
    LevelSpec {
        id: LevelId::new("2.06"),
        tier: TierId::Tier2Sequential,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Register File (8x8 Dual-Read)".into(),
        subtitle: "Hardwired R0 = 0 & Multi-Port Access".into(),
        summary: "Assemble eight 8-bit registers behind a 3-to-8 write decoder and two independent read muxes.".into(),
        lesson_markdown: "\
# Dual-Read, Single-Write Register File

An ALU needs **two operands at once** (`rs1`, `rs2`) and writes **one result** (`rd`) on `posedge clk`.

## Architecture
1. **Write Path:** `DEC3x8(waddr, en=we)` drives individual write-enable lines for `R1..R7`.
2. **Hardwired Zero (`R0`):** Following RISC conventions (RISC-V, MIPS, BL-16), `R0` always reads `0x00` and ignores writes!
3. **Read Paths:** Two independent 8:1 MUXes select `rdata1 = regs[raddr1]` and `rdata2 = regs[raddr2]` combinationally.

## Your Task
Build `REGFILE_8x8` with hardwired `R0 = 0`."
            .into(),
        concepts: vec!["Register Files".into(), "Multi-Port Memory".into(), "Hardwired Zero Register".into()],
        prerequisites: vec![LevelId::new("2.05")],
        unlocks_components: vec!["REGFILE_8x8".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Ignoring Writes to R0", "Simply don't instantiate a register for slot 0—wire constant `8'h00` to input 0 of both read muxes!"),
            ("Write Timing vs Read Timing", "Writes take effect on `posedge clk`; reads are combinational so the ALU sees values immediately."),
            ("Ghost Blueprint", "1x `DEC3x8` -> 7x `REG8` (`R1..R7`) -> 2x 8-to-1 8-bit MUXes for `rdata1` and `rdata2`."),
            ("Verification Check", "Writing `0xFF` to `waddr=0` must leave `rdata1=0x00` when reading `raddr1=0`.", Some("// 7 REG8 + DEC3x8 + two 8:1 read muxes, slot 0 tied to 8'h00")),
        ),
        verification_spec: VerificationSpec::Sequential {
            vectors: vec![
                tv("rst", 0, &[("rst", 1, 1), ("we", 0, 1), ("waddr", 0, 3), ("wdata", 0, 8), ("raddr1", 0, 3), ("raddr2", 1, 3)], &[("rdata1", 0, 8), ("rdata2", 0, 8)]),
                tv("try_write_r0", 1, &[("rst", 0, 1), ("we", 1, 1), ("waddr", 0, 3), ("wdata", 0xFF, 8), ("raddr1", 0, 3), ("raddr2", 0, 3)], &[("rdata1", 0, 8), ("rdata2", 0, 8)]),
                tv("write_r3", 2, &[("rst", 0, 1), ("we", 1, 1), ("waddr", 3, 3), ("wdata", 0x42, 8), ("raddr1", 3, 3), ("raddr2", 0, 3)], &[("rdata1", 0x42, 8), ("rdata2", 0, 8)]),
                tv("write_r5_read_both", 3, &[("rst", 0, 1), ("we", 1, 1), ("waddr", 5, 3), ("wdata", 0x99, 8), ("raddr1", 3, 3), ("raddr2", 5, 3)], &[("rdata1", 0x42, 8), ("rdata2", 0x99, 8)]),
            ],
            clock_port: "clk".into(),
            reset_port: Some("rst".into()),
            check_setup_hold: false,
            check_cdc_sync: false,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("regfile_8x8", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(680),
            par_delay: Some(12),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 680.0),
        xp_reward: 180,
    }
}

fn level_2_07_timing_lab() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("a", 8),
        PortDef::input("b", 8),
        PortDef::input("c", 8),
        PortDef::output("y", 8),
    ];
    LevelSpec {
        id: LevelId::new("2.07"),
        tier: TierId::Tier2Sequential,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Timing Lab: Critical Path, Setup & Hold".into(),
        subtitle: "Pipelining a Slow Path to Double Fmax".into(),
        summary: "Inspect static timing margins and insert a pipeline register to cut critical-path delay in half.".into(),
        lesson_markdown: "\
# Static Timing Analysis: Setup, Hold & Pipelining

Every flip-flop imposes two physical timing constraints around `posedge clk`:
- **Setup Time ($t_{su}$):** Data must be stable *before* the clock edge: `t_clk_to_q + t_comb_max + t_su <= T_clk`.
- **Hold Time ($t_h$):** Data must stay stable *after* the clock edge: `t_clk_to_q + t_comb_min >= t_h`.

## Breaking the Critical Path
Computing `(a + b) + c` in one cycle chains two 8-bit adders in series, violating our target clock period! Inserting a **pipeline register** between `s1 = a + b` (plus delaying `c` by 1 cycle!) doubles throughput (`1` result/cycle) while halving combinational delay per stage.

## Your Task
Pipeline `y <= (a + b) + c` (2-cycle latency) so each stage meets the timing slack budget."
            .into(),
        concepts: vec![
            "Setup & Hold Time".into(),
            "Critical Path".into(),
            "Pipelining & Latency vs Throughput".into(),
        ],
        prerequisites: vec![LevelId::new("2.06")],
        unlocks_components: vec![],
        unlocks_tools: vec!["TimingSlackInspector".into()],
        ports: ports.clone(),
        hints: four_hints(
            ("Delay Alignment", "If `a + b` is registered into `s1_q`, you MUST also register `c` into `c_q` so `s1_q + c_q` adds values from the *same* cycle!"),
            ("Clock Period Ceiling", "A single `ADD8` fits within par delay `<= 20`; two cascaded `ADD8`s exceed it."),
            ("Ghost Blueprint", "Stage 1: `s1_q <= a + b; c_q <= c`. Stage 2: `y <= s1_q + c_q`."),
            ("Worked Pipeline", "Two `ADD8` blocks separated by two `REG8` pipeline registers (`s1_q`, `c_q`) and an output `REG8` (`y`).", Some("always @(posedge clk) begin\n  if (rst) begin s1_q <= 0; c_q <= 0; y <= 0; end\n  else begin s1_q <= a + b; c_q <= c; y <= s1_q + c_q; end\nend")),
        ),
        verification_spec: VerificationSpec::Sequential {
            vectors: vec![
                tv("rst", 0, &[("rst", 1, 1), ("a", 0, 8), ("b", 0, 8), ("c", 0, 8)], &[("y", 0, 8)]),
                tv("feed_10_20_30", 1, &[("rst", 0, 1), ("a", 10, 8), ("b", 20, 8), ("c", 30, 8)], &[("y", 0, 8)]),
                tv("feed_1_2_3_out_60", 2, &[("rst", 0, 1), ("a", 1, 8), ("b", 2, 8), ("c", 3, 8)], &[("y", 60, 8)]),
                tv("out_6", 3, &[("rst", 0, 1), ("a", 0, 8), ("b", 0, 8), ("c", 0, 8)], &[("y", 6, 8)]),
            ],
            clock_port: "clk".into(),
            reset_port: Some("rst".into()),
            check_setup_hold: true,
            check_cdc_sync: false,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("timing_pipeline", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(290),
            par_delay: Some(20),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 800.0),
        xp_reward: 190,
    }
}

fn level_2_08_fsm_seq_det() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("din", 1),
        PortDef::output("match_out", 1),
    ];
    // Overlapping "1011" Moore/Mealy stream: 1,0,1,1,0,1,1 -> matches on cycles 4 and 7
    let stream = [
        (0u64, 1u64, 0u64, 0u64), // rst
        (1, 0, 1, 0),             // 1
        (2, 0, 0, 0),             // 10
        (3, 0, 1, 0),             // 101
        (4, 0, 1, 1),             // 1011 -> match!
        (5, 0, 0, 0),             // overlap: 10
        (6, 0, 1, 0),             // 101
        (7, 0, 1, 1),             // 1011 -> overlap match!
        (8, 0, 1, 0),             // 1
    ];
    let vectors = stream
        .iter()
        .map(|&(cyc, rst, din, m)| {
            tv(
                format!("c{cyc}_din={din}"),
                cyc,
                &[("rst", rst, 1), ("din", din, 1)],
                &[("match_out", m, 1)],
            )
        })
        .collect();
    LevelSpec {
        id: LevelId::new("2.08"),
        tier: TierId::Tier2Sequential,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Finite State Machines (Sequence Detector)".into(),
        subtitle: "Moore vs. Mealy State Encoding & Overlap".into(),
        summary: "Design a synchronous FSM that detects overlapping occurrences of the bit pattern `1011`.".into(),
        lesson_markdown: "\
# Finite State Machines (FSMs)

An FSM consists of three parts:
1. **State Register:** Flip-flops holding the current state (`S0..S4`).
2. **Next-State Logic:** Combinational logic computing `next_state = f(state, inputs)`.
3. **Output Logic:**
   - **Moore:** output depends *only* on `state` (glitch-free, 1 cycle later).
   - **Mealy:** output depends on `state` *and* `inputs` (reacts in the same cycle).

## Overlapping Pattern `1011`
After seeing `1011`, the trailing `1` is already the first bit of the next `1011`! So on `din=0` from `S_1011`, transition to `S_10` instead of `S_IDLE`.

## Your Task
Build an overlapping `1011` sequence detector."
            .into(),
        concepts: vec!["Finite State Machines".into(), "Moore vs Mealy".into(), "State Encoding".into()],
        prerequisites: vec![LevelId::new("2.07")],
        unlocks_components: vec![],
        unlocks_tools: vec!["FsmVisualizer".into()],
        ports: ports.clone(),
        hints: four_hints(
            ("5 Moore States", "`S0` (idle), `S1` (`1`), `S2` (`10`), `S3` (`101`), `S4` (`1011`, `match_out=1`)."),
            ("Don't Forget Overlap", "From `S4`: if `din=0` go to `S2` (`10`); if `din=1` go to `S1` (`1`)."),
            ("Ghost Blueprint", "A 3-bit state register (`3x DFF`) fed by next-state combinational logic; `match_out = (state == S4)`."),
            ("Shift-Register Shortcut", "Or keep a 4-bit shift register of the last 4 bits and check `sr == 4'b1011` (requires valid-count guard after reset)!", Some("// States S0..S4 with overlapping transition S4 --0--> S2")),
        ),
        verification_spec: VerificationSpec::Sequential {
            vectors,
            clock_port: "clk".into(),
            reset_port: Some("rst".into()),
            check_setup_hold: false,
            check_cdc_sync: false,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("fsm_1011", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(48),
            par_delay: Some(6),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 920.0),
        xp_reward: 190,
    }
}

fn level_2_09_cdc_sync() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("async_in", 1),
        PortDef::output("sync_out", 1),
        PortDef::output("rise_pulse", 1),
    ];
    LevelSpec {
        id: LevelId::new("2.09"),
        tier: TierId::Tier2Sequential,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "CDC & Metastability Lab (2-FF Sync)".into(),
        subtitle: "Safely Sampling Asynchronous External Pins".into(),
        summary: "Protect your chip from external metastability using a 2-FF synchronizer plus a rising-edge pulse detector.".into(),
        lesson_markdown: "\
# Clock Domain Crossing (CDC) & Metastability

External signals—buttons, **UART RX lines**, SPI chips—don't obey your chip's clock! If `async_in` transitions inside a flip-flop's setup/hold window, the flip-flop can enter **metastability** (hovering between `0` and `1`).

## The 2-FF Synchronizer + Edge Detector
1. `ff1 <= async_in` (may briefly go metastable, resolves within 1 clock cycle)
2. `ff2 <= ff1` (`sync_out`: exponentially safe synchronized signal)
3. `ff3 <= ff2` (previous-cycle copy)
4. `rise_pulse = ff2 & ~ff3` (clean 1-cycle rising-edge pulse!)

Every Tier 6 Protocol Emulator ASIC uses this exact 2-FF synchronizer on its external GPIO pins."
            .into(),
        concepts: vec!["Metastability".into(), "2-FF Synchronizer".into(), "Rising-Edge Detection".into()],
        prerequisites: vec![LevelId::new("2.08")],
        unlocks_components: vec!["SYNC2FF".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Three Cascaded Flip-Flops", "`ff1` and `ff2` synchronize; `ff3` remembers the previous synchronized cycle for edge detection."),
            ("Rising Edge Formula", "A rising edge happens when the signal is `1` now (`ff2`) and was `0` one cycle ago (`~ff3`)."),
            ("Ghost Blueprint", "`async_in -> DFF1 -> DFF2 (sync_out) -> DFF3`; `rise_pulse = AND(DFF2.q, NOT(DFF3.q))`."),
            ("Worked Verilog", "Standard 3-FF synchronizer + edge pulse.", Some("always @(posedge clk) begin\n  if (rst) {ff3, ff2, ff1} <= 3'b0;\n  else {ff3, ff2, ff1} <= {ff2, ff1, async_in};\nend\nassign sync_out = ff2;\nassign rise_pulse = ff2 & ~ff3;")),
        ),
        verification_spec: VerificationSpec::Sequential {
            vectors: vec![
                tv("rst", 0, &[("rst", 1, 1), ("async_in", 0, 1)], &[("sync_out", 0, 1), ("rise_pulse", 0, 1)]),
                tv("in_rises_ff1", 1, &[("rst", 0, 1), ("async_in", 1, 1)], &[("sync_out", 0, 1), ("rise_pulse", 0, 1)]),
                tv("sync_pulse", 2, &[("rst", 0, 1), ("async_in", 1, 1)], &[("sync_out", 1, 1), ("rise_pulse", 1, 1)]),
                tv("stay_high", 3, &[("rst", 0, 1), ("async_in", 1, 1)], &[("sync_out", 1, 1), ("rise_pulse", 0, 1)]),
                tv("fall_ff1", 4, &[("rst", 0, 1), ("async_in", 0, 1)], &[("sync_out", 1, 1), ("rise_pulse", 0, 1)]),
                tv("sync_low", 5, &[("rst", 0, 1), ("async_in", 0, 1)], &[("sync_out", 0, 1), ("rise_pulse", 0, 1)]),
            ],
            clock_port: "clk".into(),
            reset_port: Some("rst".into()),
            check_setup_hold: false,
            check_cdc_sync: true,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("sync2ff", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(24),
            par_delay: Some(3),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 1040.0),
        xp_reward: 190,
    }
}

fn level_2_10_fifo_boss() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("push", 1),
        PortDef::input("pop", 1),
        PortDef::input("din", 8),
        PortDef::output("dout", 8),
        PortDef::output("full", 1),
        PortDef::output("empty", 1),
    ];
    LevelSpec {
        id: LevelId::new("2.10"),
        tier: TierId::Tier2Sequential,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Tier 2 Boss: Synchronous FIFO Buffer (8x8)".into(),
        subtitle: "Circular Pointers, Backpressure & First-In First-Out".into(),
        summary: "Combine a register array with read/write circular pointers and count tracking to build an 8-deep byte FIFO.".into(),
        lesson_markdown: "\
# Tier 2 Boss: 8x8 Synchronous FIFO

A **FIFO (First-In, First-Out)** queue decouples producers from consumers—it is the backbone of CPU instruction queues, network switches, and Tier 6 `BitPIO` TX/RX buffers!

## Circular Buffer Mechanics
- `wr_ptr[2:0]`: next write slot (increments on `push & !full`)
- `rd_ptr[2:0]`: current front slot (`dout = mem[rd_ptr]`, increments on `pop & !empty`)
- `count[3:0]` (`0..8`): `empty = (count == 0)`, `full = (count == 8)`.
- Simultaneous `push & pop` when neither full nor empty leaves `count` unchanged!

Clearing this boss unlocks `FIFO_8x8` and opens **Tier 3: HDL Bridge (Schematic <-> Verilog)**!"
            .into(),
        concepts: vec!["FIFO Queues".into(), "Circular Buffers".into(), "Flow Control / Backpressure".into()],
        prerequisites: vec![LevelId::new("2.09")],
        unlocks_components: vec!["FIFO_8x8".into()],
        unlocks_tools: vec!["Tier3Gate".into()],
        ports: ports.clone(),
        hints: four_hints(
            ("Guard Against Overflow/Underflow", "Gate effective push `do_push = push & ~full` and `do_pop = pop & ~empty`."),
            ("Count Update Rule", "If `do_push && !do_pop`: `count + 1`. If `!do_push && do_pop`: `count - 1`. Otherwise unchanged."),
            ("Ghost Blueprint", "8x8 `SRAM`/`REGFILE` + 3-bit `wr_ptr` counter + 3-bit `rd_ptr` counter + 4-bit up/down `count`."),
            ("Empty/Full Flags", "`empty = (count == 4'd0)`, `full = (count == 4'd8)`.", Some("// 8x8 circular FIFO with count[3:0], wr_ptr[2:0], rd_ptr[2:0]")),
        ),
        verification_spec: VerificationSpec::Sequential {
            vectors: vec![
                tv("rst", 0, &[("rst", 1, 1), ("push", 0, 1), ("pop", 0, 1), ("din", 0, 8)], &[("dout", 0, 8), ("full", 0, 1), ("empty", 1, 1)]),
                tv("push_11", 1, &[("rst", 0, 1), ("push", 1, 1), ("pop", 0, 1), ("din", 0x11, 8)], &[("dout", 0x11, 8), ("full", 0, 1), ("empty", 0, 1)]),
                tv("push_22", 2, &[("rst", 0, 1), ("push", 1, 1), ("pop", 0, 1), ("din", 0x22, 8)], &[("dout", 0x11, 8), ("full", 0, 1), ("empty", 0, 1)]),
                tv("pop_11", 3, &[("rst", 0, 1), ("push", 0, 1), ("pop", 1, 1), ("din", 0, 8)], &[("dout", 0x22, 8), ("full", 0, 1), ("empty", 0, 1)]),
                tv("pop_22_empty", 4, &[("rst", 0, 1), ("push", 0, 1), ("pop", 1, 1), ("din", 0, 8)], &[("dout", 0x22, 8), ("full", 0, 1), ("empty", 1, 1)]),
            ],
            clock_port: "clk".into(),
            reset_port: Some("rst".into()),
            check_setup_hold: false,
            check_cdc_sync: false,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("fifo_8x8", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(920),
            par_delay: Some(16),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 1160.0),
        xp_reward: 320,
    }
}

fn side_2_s1_lfsr() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::output("rnd", 8),
    ];
    // 8-bit Fibonacci LFSR taps x^8 + x^6 + x^5 + x^4 + 1 (bits 7,5,4,3), seed = 0x01
    let mut s = 0x01u64;
    let mut vectors = vec![tv("seed_01", 0, &[("rst", 1, 1)], &[("rnd", s, 8)])];
    for c in 1..=5 {
        let fb = ((s >> 7) ^ (s >> 5) ^ (s >> 4) ^ (s >> 3)) & 1;
        s = ((s << 1) | fb) & 0xFF;
        vectors.push(tv(format!("step_{c}"), c, &[("rst", 0, 1)], &[("rnd", s, 8)]));
    }
    LevelSpec {
        id: LevelId::new("2.S1"),
        tier: TierId::Tier2Sequential,
        track: LevelTrack::SideQuest,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "LFSR Pseudo-Random Generator".into(),
        subtitle: "Maximal-Length Feedback Polynomials Over GF(2)".into(),
        summary: "Cycle through all 255 non-zero 8-bit states using just a shift register and 3 XOR gates.".into(),
        lesson_markdown: "\
# Linear Feedback Shift Register (LFSR)

Using primitive polynomials over the finite field **GF(2)** (`x^8 + x^6 + x^5 + x^4 + 1`), an 8-bit shift register with XOR feedback taps at bits `[7, 5, 4, 3]` visits all **255** non-zero states before repeating!

Reset seeds the register to `0x01` (never `0x00`, which is a fixed point)."
            .into(),
        concepts: vec!["LFSR".into(), "Finite Fields GF(2)".into(), "PRNG Hardware".into()],
        prerequisites: vec![LevelId::new("2.05")],
        unlocks_components: vec!["LFSR8".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Feedback Tap Bit", "`fb = rnd[7] ^ rnd[5] ^ rnd[4] ^ rnd[3]` shifted into `rnd[0]`."),
            ("Avoid All-Zero Lockup", "On `rst=1`, load `8'h01` instead of `8'h00`."),
            ("Ghost Blueprint", "8-bit register shifted left by 1 with `fb` wired to bit 0."),
            ("Worked Verilog", "3-line maximal LFSR.", Some("always @(posedge clk) begin\n  if (rst) rnd <= 8'h01;\n  else rnd <= {rnd[6:0], rnd[7] ^ rnd[5] ^ rnd[4] ^ rnd[3]};\nend")),
        ),
        verification_spec: VerificationSpec::Sequential {
            vectors,
            clock_port: "clk".into(),
            reset_port: Some("rst".into()),
            check_setup_hold: false,
            check_cdc_sync: false,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("lfsr8", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(65),
            par_delay: Some(5),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 560.0),
        xp_reward: 170,
    }
}

fn side_2_s2_debounce_pwm() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("duty", 4),
        PortDef::output("pwm", 1),
    ];
    let mut vectors = vec![tv("rst", 0, &[("rst", 1, 1), ("duty", 3, 4)], &[("pwm", 1, 1)])];
    for c in 1..=5 {
        let pwm = u64::from((c % 16) < 3);
        vectors.push(tv(format!("c{c}"), c, &[("rst", 0, 1), ("duty", 3, 4)], &[("pwm", pwm, 1)]));
    }
    LevelSpec {
        id: LevelId::new("2.S2"),
        tier: TierId::Tier2Sequential,
        track: LevelTrack::SideQuest,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Hardware PWM Generator".into(),
        subtitle: "Duty-Cycle Modulation with Counter + Comparator".into(),
        summary: "Generate a glitch-free Pulse-Width Modulated output from a free-running 4-bit counter and comparator.".into(),
        lesson_markdown: "\
# Pulse-Width Modulation (PWM)

By comparing a free-running 4-bit counter (`cnt: 0..15`) against a `duty[3:0]` threshold (`pwm = cnt < duty`), digital hardware synthesizes analog-like motor speed, LED dimming, and audio waveforms."
            .into(),
        concepts: vec!["PWM".into(), "Counter-Comparator Timing".into()],
        prerequisites: vec![LevelId::new("2.04")],
        unlocks_components: vec!["PWM4".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Duty Ratio", "`duty = 3` keeps `pwm = 1` for `cnt = 0, 1, 2` and `0` for `cnt = 3..15` (3/16 duty cycle)."),
            ("Reuse Tier 1 & 2", "Pair a 4-bit counter with an unsigned `<` comparator!"),
            ("Ghost Blueprint", "`CNT4 -> LT(cnt, duty) -> pwm`."),
            ("Worked Verilog", "Counter + comparator.", Some("always @(posedge clk) cnt <= rst ? 4'd0 : cnt + 4'd1;\nassign pwm = (cnt < duty);")),
        ),
        verification_spec: VerificationSpec::Sequential {
            vectors,
            clock_port: "clk".into(),
            reset_port: Some("rst".into()),
            check_setup_hold: false,
            check_cdc_sync: false,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("pwm4", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(64),
            par_delay: Some(8),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 400.0),
        xp_reward: 150,
    }
}

fn side_2_s3_ring_arbiter() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("req", 4),
        PortDef::output("gnt", 4),
    ];
    LevelSpec {
        id: LevelId::new("2.S3"),
        tier: TierId::Tier2Sequential,
        track: LevelTrack::SideQuest,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Round-Robin Bus Arbiter".into(),
        subtitle: "Fair Starvation-Free Hardware Scheduling".into(),
        summary: "Grant bus access fairly among 4 requesters by rotating priority after every grant.".into(),
        lesson_markdown: "\
# Round-Robin Bus Arbiter

When multiple cores (like parallel `BitPIO` state machines) share one bus or SRAM, a fixed-priority arbiter can starve lower-priority masters. A **Round-Robin Arbiter** rotates a 2-bit priority pointer after each grant so every requester gets fair bandwidth."
            .into(),
        concepts: vec!["Bus Arbitration".into(), "Round-Robin Fairness".into(), "Starvation Freedom".into()],
        prerequisites: vec![LevelId::new("2.08")],
        unlocks_components: vec!["RR_ARB4".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("One-Hot Grant", "At most ONE bit of `gnt[3:0]` may be `1` on any cycle, and only if its `req[i]` is `1`."),
            ("Rotate Pointer", "After granting requester `k`, set `prio <= (k + 1) mod 4`."),
            ("Ghost Blueprint", "Barrel-rotate `req` by `prio`, run fixed priority encoder, rotate `gnt` back, update `prio`."),
            ("Test Pattern", "With `req = 4'b1111`, `gnt` cycles `0001 -> 0010 -> 0100 -> 1000`.", Some("// Rotating priority pointer + masked priority encoder")),
        ),
        verification_spec: VerificationSpec::Sequential {
            vectors: vec![
                tv("rst", 0, &[("rst", 1, 1), ("req", 0xF, 4)], &[("gnt", 0b0001, 4)]),
                tv("gnt_1", 1, &[("rst", 0, 1), ("req", 0xF, 4)], &[("gnt", 0b0010, 4)]),
                tv("gnt_2", 2, &[("rst", 0, 1), ("req", 0xF, 4)], &[("gnt", 0b0100, 4)]),
                tv("gnt_3", 3, &[("rst", 0, 1), ("req", 0xF, 4)], &[("gnt", 0b1000, 4)]),
            ],
            clock_port: "clk".into(),
            reset_port: Some("rst".into()),
            check_setup_hold: false,
            check_cdc_sync: false,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("rr_arb4", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(95),
            par_delay: Some(9),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 920.0),
        xp_reward: 190,
    }
}

fn trial_t2_skip() -> LevelSpec {
    let ports = vec![
        PortDef::input("clk", 1),
        PortDef::input("rst", 1),
        PortDef::input("async_btn", 1),
        PortDef::output("press_count", 4),
    ];
    LevelSpec {
        id: LevelId::new("T2-SKIP"),
        tier: TierId::Tier2Sequential,
        track: LevelTrack::PlacementTrial,
        mode: LevelMode::FastTrackTrial,
        allowed_modes: vec![LevelMode::Schematic, LevelMode::Verilog],
        title: "Fast-Track Trial: Synchronized Edge Counter".into(),
        subtitle: "Skip Ahead to Tier 3 (Verilog HDL Bridge)".into(),
        summary: "Combine a 2-FF synchronizer, rising-edge detector, and 4-bit counter to unlock Tier 3 + all Tier 2 Reference ICs.".into(),
        lesson_markdown: "\
# Tier 2 Fast-Track Placement Trial

Prove mastery of sequential logic, clock-domain synchronization, and edge detection by counting rising edges on an asynchronous input pin `async_btn` safely into `press_count[3:0]`.

Passing unlocks **Tier 3: HDL Bridge** and adds `DFF`, `REG8`, `CNT8`, `SIPO8`, `PISO8`, `REGFILE_8x8`, `SYNC2FF`, and `FIFO_8x8` to your Reference Library."
            .into(),
        concepts: vec!["2-FF Synchronizer".into(), "Edge Detection".into(), "Synchronous Counters".into()],
        prerequisites: vec![LevelId::new("T1-SKIP")],
        unlocks_components: vec![
            "SR_LATCH".into(),
            "DFF".into(),
            "REG8".into(),
            "CNT8".into(),
            "CLK_DIV".into(),
            "SIPO8".into(),
            "PISO8".into(),
            "REGFILE_8x8".into(),
            "SYNC2FF".into(),
            "FIFO_8x8".into(),
        ],
        unlocks_tools: vec!["WaveformViewer".into(), "TimingSlackInspector".into(), "FsmVisualizer".into()],
        ports: ports.clone(),
        hints: four_hints(
            ("Two-Stage Sync + Edge", "Synchronize `async_btn` through `ff1 -> ff2 -> ff3`, then increment `press_count` when `ff2 & ~ff3`."),
            ("Timing Delay", "Expect `press_count` to increment 2 cycles after `async_btn` rises."),
            ("Ghost Blueprint", "`SYNC2FF(async_btn) -> rise_pulse -> CNT4.en -> press_count`."),
            ("Reference Verilog", "Compact synchronized edge counter.", Some("module sync_edge_cnt(\n  input clk, rst, async_btn,\n  output reg [3:0] press_count\n);\n  reg ff1, ff2, ff3;\n  always @(posedge clk) begin\n    if (rst) begin {ff3, ff2, ff1} <= 3'b0; press_count <= 4'd0; end\n    else begin\n      {ff3, ff2, ff1} <= {ff2, ff1, async_btn};\n      if (ff2 & ~ff3) press_count <= press_count + 4'd1;\n    end\n  end\nendmodule")),
        ),
        verification_spec: VerificationSpec::Sequential {
            vectors: vec![
                tv("rst", 0, &[("rst", 1, 1), ("async_btn", 0, 1)], &[("press_count", 0, 4)]),
                tv("press1_sync1", 1, &[("rst", 0, 1), ("async_btn", 1, 1)], &[("press_count", 0, 4)]),
                tv("press1_sync2", 2, &[("rst", 0, 1), ("async_btn", 1, 1)], &[("press_count", 0, 4)]),
                tv("press1_counted", 3, &[("rst", 0, 1), ("async_btn", 1, 1)], &[("press_count", 1, 4)]),
                tv("hold_no_double", 4, &[("rst", 0, 1), ("async_btn", 1, 1)], &[("press_count", 1, 4)]),
            ],
            clock_port: "clk".into(),
            reset_port: Some("rst".into()),
            check_setup_hold: false,
            check_cdc_sync: true,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("t2_sync_edge_cnt", &ports)),
            starter_verilog: Some(
                "module sync_edge_cnt(\n  input clk,\n  input rst,\n  input async_btn,\n  output reg [3:0] press_count\n);\n  // TODO: 2-FF sync + rising-edge detect + 4-bit counter\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(85),
            par_delay: Some(8),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 20.0),
        xp_reward: 280,
    }
}
