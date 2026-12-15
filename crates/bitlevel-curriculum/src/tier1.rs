//! Tier 1: Logic & Combinational Circuits (14 Core Spine + 3 Side-Quests + 1 Fast-Track Trial = 18 levels).
//!
//! `1.02a` and `1.05a` are warm-ups: one small move each, slotted in front of the missions that
//! used to ask for that move cold (OR before 1.03, the 2-way chooser before 1.06).

use crate::catalog::starter_schematic_from_ports;
use crate::model::{
    four_hints, tv, LevelSpec, MedalThresholds, StarterTemplates, TechTreePos, VerificationSpec,
};
use bitlevel_core::{LevelId, LevelMode, LevelTrack, PortDef, TierId};

const TIER_X: f32 = 0.0;

pub fn levels() -> Vec<LevelSpec> {
    vec![
        level_1_01_nand(),
        level_1_02_not(),
        warmup_1_02a_or_from_nand(),
        level_1_03_and_or(),
        level_1_04_nor_xor_xnor(),
        level_1_05_kmap_alarm(),
        warmup_1_05a_two_way_chooser(),
        level_1_06_mux_demux(),
        level_1_07_decoder_encoder(),
        level_1_08_half_full_adder(),
        level_1_09_adder8(),
        level_1_10_twos_complement(),
        level_1_11_barrel_shifter(),
        level_1_12_alu8_boss(),
        side_1_s1_cla(),
        side_1_s2_array_mul(),
        side_1_s3_seven_seg(),
        trial_t1_skip(),
    ]
}

fn level_1_01_nand() -> LevelSpec {
    let ports = vec![
        PortDef::input("a", 1),
        PortDef::input("b", 1),
        PortDef::output("y", 1),
    ];
    LevelSpec {
        id: LevelId::new("1.01"),
        tier: TierId::Tier1Logic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "First Spark (NAND)".into(),
        subtitle: "The Universal Logic Gate".into(),
        summary: "Wire your first CMOS-inspired NAND gate and verify all four rows of its truth table.".into(),
        lesson_markdown: "\
# First Spark: The Universal NAND Gate

Every modern processor—from a microcontroller to a datacenter GPU—can be constructed entirely out of **NAND** (NOT-AND) gates.

## Intuition
A NAND gate outputs `0` **only** when *both* inputs `a` and `b` are `1`. In every other case it outputs `1`.

| `a` | `b` | `y = ~(a & b)` |
|---|---|---|
| `0` | `0` | `1` |
| `0` | `1` | `1` |
| `1` | `0` | `1` |
| `1` | `1` | `0` |

## Why NAND Is Universal
Because CMOS transistors naturally invert signals (pull-up PMOS network + pull-down NMOS network), a 2-input NAND takes just **4 transistors**, making it faster and smaller than a non-inverting AND gate (6 transistors).

## Your Task
Place one `NAND` gate on the canvas, connect input ports `a` and `b` to its inputs, and route its output to `y`. Click **Verify** to run all 4 truth-table combinations."
            .into(),
        concepts: vec![
            "Boolean Logic".into(),
            "Truth Tables".into(),
            "Functional Completeness".into(),
        ],
        prerequisites: vec![],
        unlocks_components: vec!["NAND".into()],
        unlocks_tools: vec!["TruthTableViewer".into()],
        ports: ports.clone(),
        hints: four_hints(
            ("NAND Rule of Thumb", "NAND outputs `0` only when BOTH inputs are `1` (`1 & 1 -> 0`). Otherwise it outputs `1`."),
            ("Check Every Pin", "Which single primitive gate in the palette directly implements `~(a & b)`?"),
            ("Ghost Blueprint", "Canvas layout: `[Input A]` and `[Input B]` on the left -> `[NAND]` in the center -> `[Output Y]` on the right."),
            ("Step-by-Step Wiring", "1. Drag `NAND` from the palette.\n2. Wire `A.out -> NAND.a`.\n3. Wire `B.out -> NAND.b`.\n4. Wire `NAND.y -> Y.in`.", Some("assign y = ~(a & b);")),
        ),
        verification_spec: VerificationSpec::TruthTable {
            vectors: vec![
                tv("00->1", 0, &[("a", 0, 1), ("b", 0, 1)], &[("y", 1, 1)]),
                tv("01->1", 0, &[("a", 0, 1), ("b", 1, 1)], &[("y", 1, 1)]),
                tv("10->1", 0, &[("a", 1, 1), ("b", 0, 1)], &[("y", 1, 1)]),
                tv("11->0", 0, &[("a", 1, 1), ("b", 1, 1)], &[("y", 0, 1)]),
            ],
            require_no_x: true,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("first_spark_nand", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(1),
            par_delay: Some(1),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 80.0),
        xp_reward: 50,
    }
}

fn level_1_02_not() -> LevelSpec {
    let ports = vec![PortDef::input("a", 1), PortDef::output("y", 1)];
    LevelSpec {
        id: LevelId::new("1.02"),
        tier: TierId::Tier1Logic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Inverter (NOT)".into(),
        subtitle: "Synthesizing Negation from NAND".into(),
        summary: "Build a logical inverter using only a single NAND gate.".into(),
        lesson_markdown: "\
# Inverter (NOT) from NAND

By Boolean identity (idempotence), `a & a = a`. Therefore:

`NAND(a, a) = ~(a & a) = ~a`

| `a` | `y = ~a` |
|---|---|
| `0` | `1` |
| `1` | `0` |

## Your Task
Tie input `a` to **both** inputs of a single `NAND` gate (or tie one input to constant `1`) to create a reusable `NOT` component."
            .into(),
        concepts: vec!["Boolean Identities".into(), "Signal Inversion".into()],
        prerequisites: vec![LevelId::new("1.01")],
        unlocks_components: vec!["NOT".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Idempotence Identity", "For any bit `a`, `a & a` equals `a`. Inverting `a & a` yields `~a`."),
            ("Single-Gate Thinking", "Look at the NAND truth table rows where `a == b`. What does `y` equal in those two rows?"),
            ("Ghost Blueprint", "Fan out wire `A` into both `NAND.a` and `NAND.b`, then connect `NAND.y` to `Y`."),
            ("Step-by-Step Wiring", "1. Place one `NAND` gate.\n2. Connect `A` to `NAND.a` and also to `NAND.b`.\n3. Connect `NAND.y` to `Y`.", Some("assign y = ~(a & a);")),
        ),
        verification_spec: VerificationSpec::TruthTable {
            vectors: vec![
                tv("0->1", 0, &[("a", 0, 1)], &[("y", 1, 1)]),
                tv("1->0", 0, &[("a", 1, 1)], &[("y", 0, 1)]),
            ],
            require_no_x: true,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("not_gate", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(1),
            par_delay: Some(1),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 200.0),
        xp_reward: 60,
    }
}

/// Warm-up for 1.03: the De Morgan move on its own (OR = NAND of both inputs flipped).
fn warmup_1_02a_or_from_nand() -> LevelSpec {
    let ports = vec![
        PortDef::input("a", 1),
        PortDef::input("b", 1),
        PortDef::output("or_out", 1),
    ];
    LevelSpec {
        id: LevelId::new("1.02a"),
        tier: TierId::Tier1Logic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Either One (OR from NAND)".into(),
        subtitle: "Flip Both Inputs, Then NAND".into(),
        summary: "Build OR from two NOTs and one NAND: flip both inputs first, then NAND them.".into(),
        lesson_markdown: "\
# Either One: OR from NAND

OR is 1 when at least one input is 1. Turned around, OR is 0 only when **both** inputs are 0.

NAND is 0 only when both of *its* inputs are 1. So flip both inputs first: the NAND now goes to 0 exactly when both originals were 0.

`a | b = NAND(~a, ~b)`

| `a` | `b` | `~a` | `~b` | `or_out` |
|---|---|---|---|---|
| `0` | `0` | `1` | `1` | `0` |
| `0` | `1` | `1` | `0` | `1` |
| `1` | `0` | `0` | `1` | `1` |
| `1` | `1` | `0` | `0` | `1` |

## Your Task
Put a `NOT` on each input, feed both flipped signals into one `NAND`, and wire it to `or_out`."
            .into(),
        concepts: vec!["De Morgan's Laws".into(), "Gate Synthesis".into()],
        prerequisites: vec![LevelId::new("1.02")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("OR, Said Backwards", "OR is `0` only when both inputs are `0`. Every other row is `1`."),
            ("When Does NAND Say 0?", "NAND outputs `0` only when both its inputs are `1`. What could you feed it so that happens exactly when `a` and `b` are both `0`?"),
            ("Ghost Blueprint", "`a -> NOT` and `b -> NOT`, then both NOT outputs `-> NAND -> or_out`."),
            ("Step-by-Step Wiring", "1. Place two `NOT` gates and one `NAND`.\n2. Wire `a` into the first NOT and `b` into the second.\n3. Wire both NOT outputs into the NAND.\n4. Wire `NAND.y -> or_out`.", Some("assign or_out = ~(~a & ~b);")),
        ),
        verification_spec: VerificationSpec::TruthTable {
            vectors: vec![
                tv("00->0", 0, &[("a", 0, 1), ("b", 0, 1)], &[("or_out", 0, 1)]),
                tv("01->1", 0, &[("a", 0, 1), ("b", 1, 1)], &[("or_out", 1, 1)]),
                tv("10->1", 0, &[("a", 1, 1), ("b", 0, 1)], &[("or_out", 1, 1)]),
                tv("11->1", 0, &[("a", 1, 1), ("b", 1, 1)], &[("or_out", 1, 1)]),
            ],
            require_no_x: true,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("or_from_nand", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(3),
            par_delay: Some(2),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 40.0, 260.0),
        xp_reward: 70,
    }
}

fn level_1_03_and_or() -> LevelSpec {
    let ports = vec![
        PortDef::input("a", 1),
        PortDef::input("b", 1),
        PortDef::output("and_out", 1),
        PortDef::output("or_out", 1),
    ];
    LevelSpec {
        id: LevelId::new("1.03"),
        tier: TierId::Tier1Logic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Conjunction & Disjunction (AND, OR)".into(),
        subtitle: "De Morgan's Laws in Action".into(),
        summary: "Construct both AND and OR from NAND and NOT gates using De Morgan's duality.".into(),
        lesson_markdown: "\
# Conjunction (AND) & Disjunction (OR)

Now that you have `NAND` and `NOT`, two classical laws unlock the rest of Boolean algebra:

- **Double Negation (AND):** `a & b = ~(~(a & b)) = NOT(NAND(a, b))`
- **De Morgan's Law (OR):** `a | b = ~((~a) & (~b)) = NAND(NOT(a), NOT(b))`

Notice the beautiful symmetry: inverting the *output* of a NAND gives AND; inverting both *inputs* of a NAND gives OR!

## Your Task
Build both `and_out = a & b` and `or_out = a | b` on the same canvas to unlock the `AND` and `OR` primitives in your Component Factory."
            .into(),
        concepts: vec!["De Morgan's Laws".into(), "Double Negation".into(), "Gate Synthesis".into()],
        prerequisites: vec![LevelId::new("1.02a")],
        unlocks_components: vec!["AND".into(), "OR".into()],
        unlocks_tools: vec!["ComponentFactory".into()],
        ports: ports.clone(),
        hints: four_hints(
            ("De Morgan's Duality", "`~( (~a) & (~b) )` simplifies to `a | b`. Inverting inputs turns NAND into OR."),
            ("Two Sub-Circuits", "How many NAND-equivalents do you need for AND (2) and OR (3) respectively?"),
            ("Ghost Blueprint", "Top rail: `NAND(a, b) -> NOT -> and_out`.\nBottom rail: `NOT(a)` and `NOT(b)` -> `NAND -> or_out`."),
            ("Worked Wiring", "1. Wire `a,b` to `U1:NAND`, then `U1.y -> U2:NOT -> and_out`.\n2. Wire `a -> U3:NOT`, `b -> U4:NOT`, then both into `U5:NAND -> or_out`.", Some("assign and_out = a & b;\nassign or_out  = a | b;")),
        ),
        verification_spec: VerificationSpec::TruthTable {
            vectors: vec![
                tv("00", 0, &[("a", 0, 1), ("b", 0, 1)], &[("and_out", 0, 1), ("or_out", 0, 1)]),
                tv("01", 0, &[("a", 0, 1), ("b", 1, 1)], &[("and_out", 0, 1), ("or_out", 1, 1)]),
                tv("10", 0, &[("a", 1, 1), ("b", 0, 1)], &[("and_out", 0, 1), ("or_out", 1, 1)]),
                tv("11", 0, &[("a", 1, 1), ("b", 1, 1)], &[("and_out", 1, 1), ("or_out", 1, 1)]),
            ],
            require_no_x: true,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("and_or_gates", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(5),
            par_delay: Some(2),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 320.0),
        xp_reward: 80,
    }
}

fn level_1_04_nor_xor_xnor() -> LevelSpec {
    let ports = vec![
        PortDef::input("a", 1),
        PortDef::input("b", 1),
        PortDef::output("nor_out", 1),
        PortDef::output("xor_out", 1),
        PortDef::output("xnor_out", 1),
    ];
    LevelSpec {
        id: LevelId::new("1.04"),
        tier: TierId::Tier1Logic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Universal Symmetry (NOR, XOR, XNOR)".into(),
        subtitle: "Parity, Inequality & 4-NAND XOR Optimization".into(),
        summary: "Synthesize NOR, XOR (parity/addition mod 2), and XNOR (1-bit equality) with minimal gates.".into(),
        lesson_markdown: "\
# NOR, XOR, and XNOR

**XOR** (`a ^ b`) is the beating heart of binary arithmetic and error-checking codes (parity & CRC): it equals `1` when inputs differ—identical to addition modulo 2!

**XNOR** (`~(a ^ b)`) is a **1-bit equality comparator**: it equals `1` when `a == b`.

## The 4-NAND XOR Trick
Naively expanding `(a & ~b) | (~a & b)` takes 5 NANDs. Sharing one intermediate node `n = NAND(a, b)` shrinks XOR to **4 NANDs**:
1. `n  = NAND(a, b)`
2. `t1 = NAND(a, n)`
3. `t2 = NAND(b, n)`
4. `xor_out = NAND(t1, t2)`

## Your Task
Implement `nor_out`, `xor_out`, and `xnor_out` cleanly to complete your fundamental gate library."
            .into(),
        concepts: vec!["Parity / Mod-2 Addition".into(), "Gate Sharing".into(), "1-Bit Equality".into()],
        prerequisites: vec![LevelId::new("1.03")],
        unlocks_components: vec!["NOR".into(), "XOR".into(), "XNOR".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("XOR = (a | b) & ~(a & b)", "XOR is true when at least one input is `1`, AND not both are `1`."),
            ("Reuse Intermediate Signals", "Can you compute `xnor_out` simply by inverting `xor_out`?"),
            ("Ghost Blueprint", "Compute `nor_out = NOT(OR(a, b))`, `xor_out = AND(OR(a, b), NAND(a, b))`, `xnor_out = NOT(xor_out)`."),
            ("Optimal 4-NAND XOR", "Build `n = NAND(a,b)`, `t1 = NAND(a,n)`, `t2 = NAND(b,n)`, `xor_out = NAND(t1,t2)`, `xnor_out = NOT(xor_out)`, `nor_out = NOT(OR(a,b))`.", Some("assign nor_out  = ~(a | b);\nassign xor_out  = a ^ b;\nassign xnor_out = ~(a ^ b);")),
        ),
        verification_spec: VerificationSpec::TruthTable {
            vectors: vec![
                tv("00", 0, &[("a", 0, 1), ("b", 0, 1)], &[("nor_out", 1, 1), ("xor_out", 0, 1), ("xnor_out", 1, 1)]),
                tv("01", 0, &[("a", 0, 1), ("b", 1, 1)], &[("nor_out", 0, 1), ("xor_out", 1, 1), ("xnor_out", 0, 1)]),
                tv("10", 0, &[("a", 1, 1), ("b", 0, 1)], &[("nor_out", 0, 1), ("xor_out", 1, 1), ("xnor_out", 0, 1)]),
                tv("11", 0, &[("a", 1, 1), ("b", 1, 1)], &[("nor_out", 0, 1), ("xor_out", 0, 1), ("xnor_out", 1, 1)]),
            ],
            require_no_x: true,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("nor_xor_xnor", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(9),
            par_delay: Some(4),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 440.0),
        xp_reward: 100,
    }
}

fn level_1_05_kmap_alarm() -> LevelSpec {
    let ports = vec![
        PortDef::input("a", 1),
        PortDef::input("b", 1),
        PortDef::input("c", 1),
        PortDef::input("d", 1),
        PortDef::output("alarm", 1),
    ];
    // Minimized target: alarm = (a & b) | (~c & d)
    let mut vectors = Vec::with_capacity(16);
    for m in 0u64..16 {
        let a = (m >> 3) & 1;
        let b = (m >> 2) & 1;
        let c = (m >> 1) & 1;
        let d = m & 1;
        let alarm = (a & b) | ((1 - c) & d);
        vectors.push(tv(
            format!("abcd={a}{b}{c}{d}"),
            0,
            &[("a", a, 1), ("b", b, 1), ("c", c, 1), ("d", d, 1)],
            &[("alarm", alarm, 1)],
        ));
    }
    LevelSpec {
        id: LevelId::new("1.05"),
        tier: TierId::Tier1Logic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Karnaugh Lab: Minimal Alarm Logic".into(),
        subtitle: "SOP Minimization & Karnaugh Maps".into(),
        summary: "Reduce a 7-minterm 4-variable safety alarm specification down to minimal gate hardware.".into(),
        lesson_markdown: "\
# Karnaugh Maps & Boolean Minimization

Writing a Sum-of-Products (SOP) directly from every `1` row of a 16-row truth table wastes area and slows your circuit down.

A **Karnaugh Map (K-Map)** arranges inputs in **Gray Code** order (`00, 01, 11, 10`) so adjacent cells differ by exactly 1 bit. Grouping power-of-two blocks of `1`s (`2, 4, 8`) cancels variables automatically!

## Specification
An industrial sensor alarm triggers (`alarm = 1`) for minterms `m(1, 5, 9, 12, 13, 14, 15)` on inputs `{a, b, c, d}` (where `a` is MSB, `d` is LSB).

- Raw SOP needs **7 four-input ANDs + 7-input OR**!
- Grouping two 4-cell blocks on the K-map collapses the entire equation to just **two 2-input terms**:
  `alarm = (a & b) | (~c & d)`

## Your Task
Synthesize the minimized `alarm` circuit under the par gate budget."
            .into(),
        concepts: vec![
            "Sum-of-Products (SOP)".into(),
            "Karnaugh Maps".into(),
            "Gray Code Adjacency".into(),
            "Logic Minimization".into(),
        ],
        prerequisites: vec![LevelId::new("1.04")],
        unlocks_components: vec![],
        unlocks_tools: vec!["KMapMinimizer".into()],
        ports: ports.clone(),
        hints: four_hints(
            ("Gray Code Order", "In a 4-var K-Map, rows are `ab = 00, 01, 11, 10` and columns are `cd = 00, 01, 11, 10`."),
            ("Find Two 4-Cell Groups", "Notice row `ab = 11` is all `1`s (`12,13,14,15`) and column `cd = 01` is all `1`s (`1,5,9,13`)!"),
            ("Ghost Blueprint", "Term 1: `AND(a, b)`. Term 2: `AND(NOT(c), d)`. Combine with `OR` -> `alarm`."),
            ("Minimal Implementation", "Place 1 `NOT` (`~c`), 2 `AND` gates (`a & b`, `~c & d`), and 1 `OR` gate -> `alarm`.", Some("assign alarm = (a & b) | (~c & d);")),
        ),
        verification_spec: VerificationSpec::TruthTable {
            vectors,
            require_no_x: true,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("kmap_alarm", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(7),
            par_delay: Some(4),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 560.0),
        xp_reward: 120,
    }
}

/// Warm-up for 1.06: one 2:1 chooser, written as two AND rules joined by an OR.
fn warmup_1_05a_two_way_chooser() -> LevelSpec {
    let ports = vec![
        PortDef::input("d0", 1),
        PortDef::input("d1", 1),
        PortDef::input("sel", 1),
        PortDef::output("y", 1),
    ];
    let mut vectors = Vec::with_capacity(8);
    for m in 0u64..8 {
        let sel = (m >> 2) & 1;
        let d1 = (m >> 1) & 1;
        let d0 = m & 1;
        let y = if sel == 1 { d1 } else { d0 };
        vectors.push(tv(
            format!("sel={sel}_d1={d1}_d0={d0}"),
            0,
            &[("d0", d0, 1), ("d1", d1, 1), ("sel", sel, 1)],
            &[("y", y, 1)],
        ));
    }
    LevelSpec {
        id: LevelId::new("1.05a"),
        tier: TierId::Tier1Logic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Two-Way Chooser (2:1 MUX)".into(),
        subtitle: "Let One Bit Pick the Input".into(),
        summary: "Pass `d0` when `sel` is 0 and `d1` when `sel` is 1, built from NOT, AND and OR.".into(),
        lesson_markdown: "\
# Two-Way Chooser (2:1 Multiplexer)

A chooser has two data inputs and one select bit. The select bit decides which input reaches the output:

- `sel = 0`: `y = d0`
- `sel = 1`: `y = d1`

Write each case as its own rule, then join the rules with OR:
- `sel` is 0 **and** `d0` is 1: `~sel & d0`
- `sel` is 1 **and** `d1` is 1: `sel & d1`

`y = (~sel & d0) | (sel & d1)`

Each AND only opens for its own value of `sel`, so the other input can never sneak through.

## Your Task
Build the chooser for two cameras. Next mission you stack three of them to pick from four."
            .into(),
        concepts: vec!["Multiplexers".into(), "Control Signals".into(), "Sum-of-Products (SOP)".into()],
        prerequisites: vec![LevelId::new("1.05")],
        unlocks_components: vec![],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Two Rules, One OR", "`y` copies `d0` when `sel = 0` and copies `d1` when `sel = 1`. Write each case as an AND, then OR them."),
            ("Which AND Opens?", "An AND fed by `sel` passes its other input only when `sel = 1`. What should the other AND get so it opens only when `sel = 0`?"),
            ("Ghost Blueprint", "`sel -> NOT`. `AND(NOT sel, d0)` and `AND(sel, d1)`, then both `-> OR -> y`."),
            ("Step-by-Step Wiring", "1. Place one `NOT`, two `AND` gates and one `OR`.\n2. Wire `sel -> NOT`.\n3. Wire `NOT.y` and `d0` into the first AND.\n4. Wire `sel` and `d1` into the second AND.\n5. OR both AND outputs into `y`.", Some("assign y = (~sel & d0) | (sel & d1);")),
        ),
        verification_spec: VerificationSpec::TruthTable {
            vectors,
            require_no_x: true,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("mux2", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(7),
            par_delay: Some(4),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 40.0, 620.0),
        xp_reward: 110,
    }
}

fn level_1_06_mux_demux() -> LevelSpec {
    let ports = vec![
        PortDef::input("d0", 1),
        PortDef::input("d1", 1),
        PortDef::input("d2", 1),
        PortDef::input("d3", 1),
        PortDef::input("sel", 2),
        PortDef::output("y", 1),
    ];
    let mut vectors = Vec::new();
    for sel in 0u64..4 {
        for pattern in [0b0001u64, 0b0010, 0b0100, 0b1000, 0b1010, 0b0101] {
            let expected = (pattern >> sel) & 1;
            vectors.push(tv(
                format!("sel={sel}_pat={pattern:04b}"),
                0,
                &[
                    ("d0", pattern & 1, 1),
                    ("d1", (pattern >> 1) & 1, 1),
                    ("d2", (pattern >> 2) & 1, 1),
                    ("d3", (pattern >> 3) & 1, 1),
                    ("sel", sel, 2),
                ],
                &[("y", expected, 1)],
            ));
        }
    }
    LevelSpec {
        id: LevelId::new("1.06"),
        tier: TierId::Tier1Logic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Signal Router (2:1 & 4:1 MUX)".into(),
        subtitle: "Data Selection & Hierarchical Composition".into(),
        summary: "Build a 4:1 multiplexer from 2:1 selection stages to steer signals across datapaths.".into(),
        lesson_markdown: "\
# Multiplexers (MUX): Hardware `if / switch`

A **2:1 Multiplexer** selects between `d0` and `d1` using a 1-bit control signal `s`:
`y = (~s & d0) | (s & d1)`

## Scaling by Tree Composition
To build a **4:1 MUX** with a 2-bit selector `sel[1:0]`:
- Stage 1 (`sel[0]`): pick `low = MUX2(d0, d1, sel[0])` and `high = MUX2(d2, d3, sel[0])`.
- Stage 2 (`sel[1]`): pick `y = MUX2(low, high, sel[1])`.

Multiplexers are everywhere in CPUs: choosing register operands, ALU results, next PC, and cache ways.

## Your Task
Wire a 4:1 MUX selecting `d0..d3` based on `sel[1:0]`."
            .into(),
        concepts: vec!["Multiplexers".into(), "Control Signals".into(), "Tree Composition".into()],
        prerequisites: vec![LevelId::new("1.05a")],
        unlocks_components: vec!["MUX2".into(), "MUX4".into(), "DEMUX".into()],
        unlocks_tools: vec!["BusBundles".into()],
        ports: ports.clone(),
        hints: four_hints(
            ("2:1 MUX Equation", "`MUX2(a, b, s) = (~s & a) | (s & b)`. When `s=0`, `a` passes; when `s=1`, `b` passes."),
            ("Split `sel[1:0]`", "Which bit of `sel` chooses between pairs `(d0,d1)` vs `(d2,d3)`, and which bit chooses within each pair?"),
            ("Ghost Blueprint", "Split `sel` into `sel[0]` and `sel[1]`. Feed `sel[0]` to two 2:1 MUXes for `(d0,d1)` and `(d2,d3)`, then `sel[1]` to a final 2:1 MUX."),
            ("Worked Implementation", "Use a 2-stage binary tree of three `MUX2` blocks driven by `sel[0]` (left stage) and `sel[1]` (right stage).", Some("assign y = sel[1] ? (sel[0] ? d3 : d2) : (sel[0] ? d1 : d0);")),
        ),
        verification_spec: VerificationSpec::TruthTable {
            vectors,
            require_no_x: true,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("mux4", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(15),
            par_delay: Some(6),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 680.0),
        xp_reward: 120,
    }
}

fn level_1_07_decoder_encoder() -> LevelSpec {
    let ports = vec![
        PortDef::input("addr", 3),
        PortDef::input("en", 1),
        PortDef::output("onehot", 8),
    ];
    let mut vectors = Vec::new();
    for addr in 0u64..8 {
        vectors.push(tv(
            format!("en=1_addr={addr}"),
            0,
            &[("addr", addr, 3), ("en", 1, 1)],
            &[("onehot", 1u64 << addr, 8)],
        ));
    }
    vectors.push(tv(
        "en=0_disabled",
        0,
        &[("addr", 5, 3), ("en", 0, 1)],
        &[("onehot", 0, 8)],
    ));
    LevelSpec {
        id: LevelId::new("1.07"),
        tier: TierId::Tier1Logic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Binary Address Decoder (3-to-8)".into(),
        subtitle: "One-Hot Decoding & Enable Gating".into(),
        summary: "Decode a 3-bit binary index plus enable pin into an 8-bit one-hot selection bus.".into(),
        lesson_markdown: "\
# 3-to-8 Binary Decoder

A **decoder** converts a compact `N`-bit binary address into `2^N` **one-hot** enable lines—activating at most one wire at a time.

When `en = 1`, output bit `onehot[addr]` is `1` and all other bits are `0`. When `en = 0`, all 8 outputs are `0`.

## Where Decoders Live
- Selecting which register in an 8-register file gets written (`WE_0 .. WE_7`).
- Decoding CPU opcodes into control lines.
- Selecting memory banks and MMIO peripherals.

## Your Task
Build an enabled 3-to-8 decoder outputting `onehot[7:0]`."
            .into(),
        concepts: vec!["One-Hot Encoding".into(), "Address Decoding".into(), "Enable Gating".into()],
        prerequisites: vec![LevelId::new("1.06")],
        unlocks_components: vec!["DEC3x8".into(), "PRI_ENC".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Minterm Decoding", "Output bit `k` is simply `en & (addr == k)`—one unique minterm of `(a2, a1, a0)`."),
            ("Reuse Inverted Bits", "Invert `addr[0]`, `addr[1]`, `addr[2]` once, then share those 6 rails across all 8 output gates."),
            ("Ghost Blueprint", "Split `addr[2:0]`, generate `~a0, ~a1, ~a2`, and form 8 AND products gated by `en`, then merge into `onehot[7:0]`."),
            ("Worked Expression", "For each `k in 0..8`: `onehot[k] = en & bit(a2, k>>2) & bit(a1, k>>1) & bit(a0, k)`.", Some("assign onehot = en ? (8'b0000_0001 << addr) : 8'b0;")),
        ),
        verification_spec: VerificationSpec::TruthTable {
            vectors,
            require_no_x: true,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("dec3x8", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(24),
            par_delay: Some(4),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 800.0),
        xp_reward: 130,
    }
}

fn level_1_08_half_full_adder() -> LevelSpec {
    let ports = vec![
        PortDef::input("a", 1),
        PortDef::input("b", 1),
        PortDef::input("cin", 1),
        PortDef::output("sum", 1),
        PortDef::output("cout", 1),
    ];
    let mut vectors = Vec::new();
    for m in 0u64..8 {
        let a = (m >> 2) & 1;
        let b = (m >> 1) & 1;
        let cin = m & 1;
        let total = a + b + cin;
        vectors.push(tv(
            format!("{a}+{b}+{cin}"),
            0,
            &[("a", a, 1), ("b", b, 1), ("cin", cin, 1)],
            &[("sum", total & 1, 1), ("cout", (total >> 1) & 1, 1)],
        ));
    }
    LevelSpec {
        id: LevelId::new("1.08"),
        tier: TierId::Tier1Logic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Binary Counting (Half & Full Adder)".into(),
        subtitle: "1-Bit Addition with Carry Propagation".into(),
        summary: "Combine XOR and majority logic to build the foundational 1-bit Full Adder.".into(),
        lesson_markdown: "\
# Half Adder & Full Adder

Adding two single bits (`a + b`) produces a **sum** (`a ^ b`) and a **carry** (`a & b`)—that is a **Half Adder**.

To chain multi-bit addition, each bit slice must also accept a carry-in (`cin`), forming a **Full Adder**:
- `sum  = a ^ b ^ cin`
- `cout = (a & b) | (cin & (a ^ b))`

Notice how `p = a ^ b` is computed once and reused for both `sum` and `cout`—cutting gate count to two Half Adders plus one OR gate!

## Your Task
Wire a complete 1-bit Full Adder and verify all 8 input combinations."
            .into(),
        concepts: vec!["Binary Addition".into(), "Carry Propagation".into(), "Sub-Expression Reuse".into()],
        prerequisites: vec![LevelId::new("1.07")],
        unlocks_components: vec!["HALF_ADD".into(), "FULL_ADD".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Sum vs Carry", "Sum is `1` when an *odd* number of inputs are `1`. Carry-out is `1` when *two or more* inputs are `1` (majority function)."),
            ("Two Half Adders", "Feed `a, b` into Half Adder 1 (`p = a^b`, `g = a&b`), then feed `p, cin` into Half Adder 2."),
            ("Ghost Blueprint", "`p = XOR(a, b)`, `sum = XOR(p, cin)`, `cout = OR(AND(a, b), AND(p, cin))`."),
            ("Step-by-Step", "Place 2 `XOR`, 2 `AND`, and 1 `OR` gate matching the equations above.", Some("assign sum  = a ^ b ^ cin;\nassign cout = (a & b) | (cin & (a ^ b));")),
        ),
        verification_spec: VerificationSpec::TruthTable {
            vectors,
            require_no_x: true,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("full_adder", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(12),
            par_delay: Some(6),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 920.0),
        xp_reward: 140,
    }
}

fn level_1_09_adder8() -> LevelSpec {
    let ports = vec![
        PortDef::input("a", 8),
        PortDef::input("b", 8),
        PortDef::input("cin", 1),
        PortDef::output("sum", 8),
        PortDef::output("cout", 1),
    ];
    let cases = [
        (0x00u64, 0x00u64, 0u64),
        (0x01, 0x01, 0),
        (0x0F, 0x01, 0),
        (0x7F, 0x01, 0),
        (0xFF, 0x00, 1),
        (0xFF, 0x01, 0),
        (0xFF, 0xFF, 1),
        (0xA5, 0x5A, 0),
        (0xA5, 0x5A, 1),
        (0x3C, 0x47, 0),
    ];
    let vectors = cases
        .iter()
        .map(|&(a, b, cin)| {
            let tot = a + b + cin;
            tv(
                format!("0x{a:02X}+0x{b:02X}+{cin}"),
                0,
                &[("a", a, 8), ("b", b, 8), ("cin", cin, 1)],
                &[("sum", tot & 0xFF, 8), ("cout", (tot >> 8) & 1, 1)],
            )
        })
        .collect();
    LevelSpec {
        id: LevelId::new("1.09"),
        tier: TierId::Tier1Logic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Byte Bus & 8-Bit Ripple-Carry Adder".into(),
        subtitle: "Multi-Bit Buses & Carry Chain Latency".into(),
        summary: "Chain eight Full Adders across 8-bit buses and observe linear carry-chain propagation delay.".into(),
        lesson_markdown: "\
# 8-Bit Ripple-Carry Adder

Now you move from single wires to **multi-bit buses** (`a[7:0]`, `b[7:0]`).

By wiring bit `0`'s `cout` into bit `1`'s `cin`, and repeating through bit `7`, you form an **8-bit Ripple-Carry Adder**.

## Critical Path Insight
Notice what happens when computing `0xFF + 0x01`: the carry generated at bit 0 must *ripple* through every stage all the way to `cout` at bit 7 (`O(N)` delay). In optional side-quest `1.S1`, you will smash that latency barrier with Carry-Lookahead!

## Your Task
Build `ADD8` computing `{cout, sum} = a + b + cin`."
            .into(),
        concepts: vec!["Multi-Bit Buses".into(), "Ripple-Carry Addition".into(), "Critical Path Delay".into()],
        prerequisites: vec![LevelId::new("1.08")],
        unlocks_components: vec!["ADD8".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Carry Chaining", "Each bit `i` takes `a[i]`, `b[i]`, and `c[i]` (`c[0] = cin`) and produces `sum[i]` and `c[i+1]`."),
            ("Reuse Your Custom IC", "Place 8 instances of your `FULL_ADD` component from the Factory instead of raw gates!"),
            ("Ghost Blueprint", "Split `a[7:0]` and `b[7:0]`, cascade 8 `FULL_ADD` blocks vertically with `cout -> next cin`, merge `sum[7:0]`."),
            ("Worked Structure", "Connect `FA[0].cin = cin`, `FA[i].cin = FA[i-1].cout` for `i=1..7`, and `cout = FA[7].cout`.", Some("assign {cout, sum} = a + b + cin;")),
        ),
        verification_spec: VerificationSpec::TruthTable {
            vectors,
            require_no_x: true,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("adder8", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(45),
            par_delay: Some(18),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 1040.0),
        xp_reward: 150,
    }
}

fn level_1_10_twos_complement() -> LevelSpec {
    let ports = vec![
        PortDef::input("a", 8),
        PortDef::input("b", 8),
        PortDef::input("sub", 1),
        PortDef::output("res", 8),
        PortDef::output("overflow", 1),
        PortDef::output("zero", 1),
    ];
    let cases = [
        (10u64, 5u64, 0u64),    // 10 + 5 = 15, V=0
        (10, 10, 1),            // 10 - 10 = 0, Z=1, V=0
        (5, 10, 1),             // 5 - 10 = -5 (0xFB), V=0
        (127, 1, 0),            // +127 + 1 = -128 -> signed overflow V=1
        (0x80, 1, 1),           // -128 - 1 = +127 -> signed overflow V=1
        (0xFE, 0xFF, 0),        // -2 + -1 = -3 (0xFD), V=0
        (0x80, 0x80, 0),        // -128 + -128 = 0, Z=1, V=1
    ];
    let vectors = cases
        .iter()
        .map(|&(a, b, sub)| {
            let b_eff = if sub == 1 { (!b) & 0xFF } else { b };
            let res = (a + b_eff + sub) & 0xFF;
            let sa = (a >> 7) & 1;
            let sb = (b_eff >> 7) & 1;
            let sr = (res >> 7) & 1;
            let overflow = if sa == sb && sr != sa { 1 } else { 0 };
            let zero = if res == 0 { 1 } else { 0 };
            tv(
                format!("a={a:02X}_b={b:02X}_sub={sub}"),
                0,
                &[("a", a, 8), ("b", b, 8), ("sub", sub, 1)],
                &[("res", res, 8), ("overflow", overflow, 1), ("zero", zero, 1)],
            )
        })
        .collect();
    LevelSpec {
        id: LevelId::new("1.10"),
        tier: TierId::Tier1Logic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Signed Worlds (Two's Complement)".into(),
        subtitle: "Adder/Subtractor & Signed Overflow Detection".into(),
        summary: "Unify addition and subtraction via two's complement (~B + 1) and detect signed overflow (V) and Zero (Z).".into(),
        lesson_markdown: "\
# Two's Complement Arithmetic

Computers represent signed 8-bit integers in `[-128, +127]` using **Two's Complement**, where `-B = (~B) + 1`.

## Unified Add/Sub Trick
Pass `b_xor = b ^ {8{sub}}` and `cin = sub` into your **same** `ADD8` block:
- When `sub = 0`: `a + b + 0 = a + b`
- When `sub = 1`: `a + (~b) + 1 = a - b`

## Signed Overflow (`V`) vs. Unsigned Carry (`C`)
Signed overflow occurs *if and only if* two operands of the **same sign** produce a result of the **opposite sign**:
`overflow = (a[7] == b_eff[7]) & (res[7] != a[7])`

## Your Task
Build `SUB8` supporting `sub=0` (add) and `sub=1` (subtract) with `overflow` and `zero` flags."
            .into(),
        concepts: vec![
            "Two's Complement".into(),
            "Signed Overflow Detection".into(),
            "Zero Flag".into(),
        ],
        prerequisites: vec![LevelId::new("1.09")],
        unlocks_components: vec!["SUB8".into(), "CMP8".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Conditional Inversion", "XORing a bit with `sub` leaves it unchanged when `sub=0` and inverts it when `sub=1`."),
            ("Reuse Carry-In", "Where does the `+ 1` in `~b + 1` come from without needing a second adder?"),
            ("Ghost Blueprint", "`b_eff = b XOR sub` -> `ADD8(a, b_eff, cin=sub)` -> `res`. Compute `zero = NOR_all(res)` and `overflow` from sign bits `[7]`."),
            ("Exact Overflow Formula", "`overflow = ~(a[7] ^ b_eff[7]) & (a[7] ^ res[7])`; `zero = (res == 8'h00)`.", Some("wire [7:0] b_eff = b ^ {8{sub}};\nassign res = a + b_eff + sub;\nassign overflow = (~(a[7] ^ b_eff[7])) & (a[7] ^ res[7]);\nassign zero = (res == 8'd0);")),
        ),
        verification_spec: VerificationSpec::TruthTable {
            vectors,
            require_no_x: true,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("add_sub8", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(72),
            par_delay: Some(22),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 1160.0),
        xp_reward: 160,
    }
}

fn level_1_11_barrel_shifter() -> LevelSpec {
    let ports = vec![
        PortDef::input("data", 8),
        PortDef::input("shamt", 3),
        PortDef::input("dir_right", 1),
        PortDef::input("arith", 1),
        PortDef::output("y", 8),
    ];
    let cases = [
        (0x81u64, 0u64, 0u64, 0u64),
        (0x01, 3, 0, 0),
        (0x55, 2, 0, 0),
        (0x80, 1, 1, 0), // logical right -> 0x40
        (0x80, 1, 1, 1), // arith right -> 0xC0
        (0x80, 4, 1, 1), // arith right -> 0xF8
        (0x74, 2, 1, 1), // positive arith right -> 0x1D
        (0xF0, 7, 1, 0), // logical right 7 -> 0x01
    ];
    let vectors = cases
        .iter()
        .map(|&(d, sh, dr, ar)| {
            let y = if dr == 0 {
                (d << sh) & 0xFF
            } else if ar == 1 {
                (((d as u8 as i8) >> sh) as u8) as u64
            } else {
                (d >> sh) & 0xFF
            };
            tv(
                format!("d={d:02X}_sh={sh}_r={dr}_a={ar}"),
                0,
                &[
                    ("data", d, 8),
                    ("shamt", sh, 3),
                    ("dir_right", dr, 1),
                    ("arith", ar, 1),
                ],
                &[("y", y, 8)],
            )
        })
        .collect();
    LevelSpec {
        id: LevelId::new("1.11"),
        tier: TierId::Tier1Logic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Bitwise Shifter (8-Bit Barrel Shifter)".into(),
        subtitle: "Log-Depth Mux Stages for Single-Cycle Shifts".into(),
        summary: "Shift an 8-bit word by any amount 0..7 in O(log N) gate levels supporting SHL, SHR, and SAR.".into(),
        lesson_markdown: "\
# Logarithmic Barrel Shifter

Instead of shifting 1 bit per clock cycle, a **Barrel Shifter** shifts by any `shamt[2:0]` (`0..7`) in **one combinational pass** using 3 binary-weighted mux stages:
- Stage 0 (`shamt[0]`): shift by `0` or `1`
- Stage 1 (`shamt[1]`): shift by `0` or `2`
- Stage 2 (`shamt[2]`): shift by `0` or `4`

Because `0..7` is a sum of powers of two (`4*s2 + 2*s1 + 1*s0`), 3 stages handle every shift amount in `O(log N)` delay!

For **Arithmetic Shift Right (`arith=1, dir_right=1`)**, fill vacated MSBs with the sign bit `data[7]` instead of `0`.

## Your Task
Build `SHIFTER8` supporting logical left, logical right, and arithmetic right shifts."
            .into(),
        concepts: vec!["Barrel Shifter".into(), "Log-Depth Mux Trees".into(), "Arithmetic vs Logical Shift".into()],
        prerequisites: vec![LevelId::new("1.10")],
        unlocks_components: vec!["SHIFTER8".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Binary Decomposition", "Shifting by 5 = shift by 4 (stage 2) followed by shift by 1 (stage 0)."),
            ("Fill Bit Selection", "When shifting right, what single Boolean expression chooses between `0` (logical) and `data[7]` (arithmetic)?"),
            ("Ghost Blueprint", "Fill bit `f = arith & data[7]`. Build 3 cascaded 8-bit 2:1 MUX stages controlled by `shamt[0]`, `shamt[1]`, `shamt[2]`."),
            ("Left/Right Unification", "Either build a left barrel + right barrel behind a `dir_right` MUX, or bit-reverse the input/output around a single right shifter!", Some("wire fill = arith & data[7];\nassign y = dir_right ? (arith ? ($signed(data) >>> shamt) : (data >> shamt)) : (data << shamt);")),
        ),
        verification_spec: VerificationSpec::TruthTable {
            vectors,
            require_no_x: true,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("barrel_shifter8", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(96),
            par_delay: Some(10),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 1280.0),
        xp_reward: 170,
    }
}

fn level_1_12_alu8_boss() -> LevelSpec {
    let ports = vec![
        PortDef::input("a", 8),
        PortDef::input("b", 8),
        PortDef::input("op", 3),
        PortDef::output("y", 8),
        PortDef::output("zero", 1),
        PortDef::output("carry", 1),
    ];
    // op: 0=ADD, 1=SUB, 2=AND, 3=OR, 4=XOR, 5=SHL, 6=SHR, 7=SLT(signed)
    let eval = |a: u64, b: u64, op: u64| -> (u64, u64, u64) {
        let (y, c) = match op {
            0 => {
                let t = a + b;
                (t & 0xFF, (t >> 8) & 1)
            }
            1 => {
                let t = a + ((!b) & 0xFF) + 1;
                (t & 0xFF, (t >> 8) & 1)
            }
            2 => (a & b, 0),
            3 => (a | b, 0),
            4 => (a ^ b, 0),
            5 => ((a << (b & 7)) & 0xFF, 0),
            6 => ((a >> (b & 7)) & 0xFF, 0),
            _ => {
                let lt = (a as u8 as i8) < (b as u8 as i8);
                (u64::from(lt), 0)
            }
        };
        let z = u64::from(y == 0);
        (y, z, c)
    };
    let pairs = [
        (0x12u64, 0x34u64),
        (0xFF, 0x01),
        (0x80, 0x7F),
        (0x55, 0x55),
        (0xA5, 0x03),
    ];
    let mut vectors = Vec::new();
    for op in 0u64..8 {
        for &(a, b) in &pairs {
            let (y, z, c) = eval(a, b, op);
            vectors.push(tv(
                format!("op={op}_a={a:02X}_b={b:02X}"),
                0,
                &[("a", a, 8), ("b", b, 8), ("op", op, 3)],
                &[("y", y, 8), ("zero", z, 1), ("carry", c, 1)],
            ));
        }
    }
    LevelSpec {
        id: LevelId::new("1.12"),
        tier: TierId::Tier1Logic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Tier 1 Boss: 8-Bit ALU".into(),
        subtitle: "The Computational Heart of Every Processor".into(),
        summary: "Unite your Adder/Subtractor, Shifter, and bitwise units into an 8-opcode ALU with Z/C flags.".into(),
        lesson_markdown: "\
# Tier 1 Boss: 8-Bit Arithmetic Logic Unit (ALU)

Every Tier 1 component converges here into a real **8-opcode ALU**:

| `op[2:0]` | Operation | Result `y` |
|---|---|---|
| `000` | `ADD` | `a + b` (updates `carry`) |
| `001` | `SUB` | `a - b` (updates `carry`) |
| `010` | `AND` | `a & b` |
| `011` | `OR`  | `a | b` |
| `100` | `XOR` | `a ^ b` |
| `101` | `SHL` | `a << b[2:0]` |
| `110` | `SHR` | `a >> b[2:0]` |
| `111` | `SLT` | `signed(a) < signed(b) ? 1 : 0` |

Clearing this boss unlocks `ALU8` in your Component Factory and opens **Tier 2: Sequential Logic & Timing**!"
            .into(),
        concepts: vec!["ALU Architecture".into(), "Opcode Multiplexing".into(), "Status Flags".into()],
        prerequisites: vec![LevelId::new("1.11")],
        unlocks_components: vec!["ALU8".into()],
        unlocks_tools: vec!["Tier2Gate".into()],
        ports: ports.clone(),
        hints: four_hints(
            ("Parallel Functional Units", "Compute arithmetic, logic, and shift candidates in parallel, then select the winner with an 8:1 MUX controlled by `op[2:0]`."),
            ("Signed Less-Than (`SLT`)", "How does `SUB`'s result sign bit + signed overflow bit tell you whether `signed(a) < signed(b)`? (`slt = diff[7] ^ V`)!"),
            ("Ghost Blueprint", "Feed `a, b` into `SUB8` (for ADD/SUB/SLT), bitwise `AND`/`OR`/`XOR`, and `SHIFTER8` (for SHL/SHR). Route all 8 results into an 8-way 8-bit MUX."),
            ("Clean Sharing", "Share a single `SUB8` for `ADD (sub=0)`, `SUB (sub=1)`, and `SLT (sub=1, res = {7'b0, diff[7] ^ V})`.", Some("// op: 0=ADD,1=SUB,2=AND,3=OR,4=XOR,5=SHL,6=SHR,7=SLT")),
        ),
        verification_spec: VerificationSpec::TruthTable {
            vectors,
            require_no_x: true,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("alu8", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(220),
            par_delay: Some(24),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 140.0, 1400.0),
        xp_reward: 300,
    }
}

fn side_1_s1_cla() -> LevelSpec {
    let ports = vec![
        PortDef::input("a", 4),
        PortDef::input("b", 4),
        PortDef::input("cin", 1),
        PortDef::output("sum", 4),
        PortDef::output("cout", 1),
    ];
    let vectors = [
        (0u64, 0u64, 0u64),
        (0xF, 0x0, 1),
        (0xF, 0x1, 0),
        (0x7, 0x8, 1),
        (0xA, 0x5, 1),
        (0x9, 0x6, 0),
    ]
    .iter()
    .map(|&(a, b, cin)| {
        let tot = a + b + cin;
        tv(
            format!("{a:X}+{b:X}+{cin}"),
            0,
            &[("a", a, 4), ("b", b, 4), ("cin", cin, 1)],
            &[("sum", tot & 0xF, 4), ("cout", (tot >> 4) & 1, 1)],
        )
    })
    .collect();
    LevelSpec {
        id: LevelId::new("1.S1"),
        tier: TierId::Tier1Logic,
        track: LevelTrack::SideQuest,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Carry-Lookahead Adder (4-Bit)".into(),
        subtitle: "Smashing Linear Carry Latency with G/P Logic".into(),
        summary: "Compute all 4 carries in parallel using Generate (`a & b`) and Propagate (`a ^ b`) equations.".into(),
        lesson_markdown: "\
# Carry-Lookahead Adder (CLA)

Ripple-carry adders wait for each carry bit sequentially. A **Carry-Lookahead Adder** precomputes two local signals per bit:
- **Generate:** `g_i = a_i & b_i` (creates a carry regardless of `c_i`)
- **Propagate:** `p_i = a_i ^ b_i` (passes an incoming carry forward)

Unrolling `c_{i+1} = g_i | (p_i & c_i)` yields flat two-level logic for every carry bit simultaneously—cutting critical path delay dramatically!"
            .into(),
        concepts: vec!["Carry-Lookahead".into(), "Generate/Propagate".into(), "Area-Delay Tradeoff".into()],
        prerequisites: vec![LevelId::new("1.09")],
        unlocks_components: vec!["CLA4".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("G and P Definitions", "`g[i] = a[i] & b[i]`, `p[i] = a[i] ^ b[i]`, `sum[i] = p[i] ^ c[i]`."),
            ("Unroll `c2`", "Substitute `c1 = g0 | (p0 & cin)` into `c2 = g1 | (p1 & c1)` to remove the sequential dependency."),
            ("Ghost Blueprint", "Stage 1: compute `g[3:0]` & `p[3:0]`. Stage 2: parallel SOP lookahead block for `c1..c4`. Stage 3: `sum[i] = p[i] ^ c[i]`."),
            ("Lookahead Equations", "`c1 = g0 | p0&cin`; `c2 = g1 | p1&g0 | p1&p0&cin`; `c3 = g2 | p2&g1 | p2&p1&g0 | p2&p1&p0&cin`.", Some("assign {cout, sum} = a + b + cin;")),
        ),
        verification_spec: VerificationSpec::TruthTable {
            vectors,
            require_no_x: true,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("cla4", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(48),
            par_delay: Some(6),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 920.0),
        xp_reward: 180,
    }
}

fn side_1_s2_array_mul() -> LevelSpec {
    let ports = vec![
        PortDef::input("a", 4),
        PortDef::input("b", 4),
        PortDef::output("prod", 8),
    ];
    let vectors = [
        (0u64, 0u64),
        (3, 5),
        (7, 9),
        (15, 15),
        (12, 11),
        (8, 8),
        (1, 14),
    ]
    .iter()
    .map(|&(a, b)| {
        tv(
            format!("{a}x{b}"),
            0,
            &[("a", a, 4), ("b", b, 4)],
            &[("prod", a * b, 8)],
        )
    })
    .collect();
    LevelSpec {
        id: LevelId::new("1.S2"),
        tier: TierId::Tier1Logic,
        track: LevelTrack::SideQuest,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "Combinational Array Multiplier (4x4)".into(),
        subtitle: "Partial Products & Shift-Add Hardware".into(),
        summary: "Multiply two unsigned 4-bit numbers into an 8-bit product using AND partial products and adders.".into(),
        lesson_markdown: "\
# 4x4 Unsigned Array Multiplier

Binary multiplication is grade-school long multiplication simplified to base 2:
- Each **partial product** row `k` is simply `b[k] ? (a << k) : 0`, computed with four AND gates!
- Summing the four shifted partial products yields the exact 8-bit product `prod[7:0]`."
            .into(),
        concepts: vec!["Partial Products".into(), "Hardware Multiplication".into()],
        prerequisites: vec![LevelId::new("1.09")],
        unlocks_components: vec!["MUL4".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Base-2 Partial Products", "Bit `j` of row `k` is `a[j] & b[k]` weighted by `2^(j+k)`."),
            ("Cascaded Adders", "How many 4-bit or 8-bit adders are needed to sum 4 partial-product rows? (3 adders!)"),
            ("Ghost Blueprint", "Generate 4 gated rows `pp0..pp3` shifted by `0,1,2,3`, then reduce them with a balanced tree of 3 adders."),
            ("Tree Reduction", "`s0 = pp0 + (pp1 << 1)`; `s1 = (pp2 << 2) + (pp3 << 3)`; `prod = s0 + s1`.", Some("assign prod = a * b;")),
        ),
        verification_spec: VerificationSpec::TruthTable {
            vectors,
            require_no_x: true,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("mul4x4", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(110),
            par_delay: Some(16),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 1080.0),
        xp_reward: 190,
    }
}

fn side_1_s3_seven_seg() -> LevelSpec {
    let ports = vec![PortDef::input("hex", 4), PortDef::output("seg", 7)];
    // Standard active-high 7-segment bit order: seg[6:0] = {g,f,e,d,c,b,a}
    let table: [u64; 16] = [
        0x3F, 0x06, 0x5B, 0x4F, 0x66, 0x6D, 0x7D, 0x07,
        0x7F, 0x6F, 0x77, 0x7C, 0x39, 0x5E, 0x79, 0x71,
    ];
    let vectors = table
        .iter()
        .enumerate()
        .map(|(i, &seg)| {
            tv(
                format!("hex={i:X}"),
                0,
                &[("hex", i as u64, 4)],
                &[("seg", seg, 7)],
            )
        })
        .collect();
    LevelSpec {
        id: LevelId::new("1.S3"),
        tier: TierId::Tier1Logic,
        track: LevelTrack::SideQuest,
        mode: LevelMode::Schematic,
        allowed_modes: vec![LevelMode::Schematic],
        title: "7-Segment Hex Decoder".into(),
        subtitle: "Multi-Output K-Map Minimization".into(),
        summary: "Translate a 4-bit hexadecimal nibble (`0`–`F`) into active-high 7-segment display lines.".into(),
        lesson_markdown: "\
# 7-Segment Hexadecimal Display Decoder

Real FPGA and ASIC demo boards (including Tiny Tapeout!) feature a **7-segment LED display**. Each segment `a..g` is a separate 4-variable Boolean function of `hex[3:0]`, making this a classic multi-output K-map optimization problem."
            .into(),
        concepts: vec!["Multi-Output Logic Minimization".into(), "Hexadecimal Display Encoding".into()],
        prerequisites: vec![LevelId::new("1.05")],
        unlocks_components: vec!["HEX7SEG".into()],
        unlocks_tools: vec![],
        ports: ports.clone(),
        hints: four_hints(
            ("Segment Bit Order", "`seg[0]=a` (top), `seg[1]=b`, `seg[2]=c`, `seg[3]=d`, `seg[4]=e`, `seg[5]=f`, `seg[6]=g` (middle)."),
            ("Optimize OFF States", "Most segments are ON for 10+ digits and OFF for only 3–4 digits—compute the OFF minterms and invert!"),
            ("Ghost Blueprint", "Use a 4-to-16 decoder or shared minterm rails feeding 7 minimal OR/NOR gates."),
            ("Segment `a` Example", "Segment `a` is OFF only for `1, 4, B, D`, so `seg[0] = ~(m1 | m4 | m11 | m13)`.", Some("// Lookup table for 0..F -> 7'b{g,f,e,d,c,b,a}")),
        ),
        verification_spec: VerificationSpec::TruthTable {
            vectors,
            require_no_x: true,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("hex7seg", &ports)),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(68),
            par_delay: Some(6),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 560.0),
        xp_reward: 150,
    }
}

fn trial_t1_skip() -> LevelSpec {
    let ports = vec![
        PortDef::input("a", 8),
        PortDef::input("b", 8),
        PortDef::input("op", 2),
        PortDef::output("y", 8),
        PortDef::output("zero", 1),
        PortDef::output("carry", 1),
    ];
    // 0=ADD, 1=SUB, 2=AND, 3=XOR
    let vectors = [
        (0u64, 0x20u64, 0x15u64, 0x35u64, 0u64, 0u64),
        (0, 0xFF, 0x01, 0x00, 1, 1),
        (1, 0x10, 0x10, 0x00, 1, 1),
        (1, 0x05, 0x08, 0xFD, 0, 0),
        (2, 0xAA, 0x0F, 0x0A, 0, 0),
        (3, 0xAA, 0xAA, 0x00, 1, 0),
    ]
    .iter()
    .map(|&(op, a, b, y, z, c)| {
        tv(
            format!("op={op}_{a:02X}_{b:02X}"),
            0,
            &[("a", a, 8), ("b", b, 8), ("op", op, 2)],
            &[("y", y, 8), ("zero", z, 1), ("carry", c, 1)],
        )
    })
    .collect();
    LevelSpec {
        id: LevelId::new("T1-SKIP"),
        tier: TierId::Tier1Logic,
        track: LevelTrack::PlacementTrial,
        mode: LevelMode::FastTrackTrial,
        allowed_modes: vec![LevelMode::Schematic, LevelMode::Verilog],
        title: "Fast-Track Trial: 4-Function Mini-ALU".into(),
        subtitle: "Skip Ahead to Tier 2 + Unlock Reference Gates".into(),
        summary: "Already know combinational digital logic? Build an 8-bit 4-function ALU (ADD/SUB/AND/XOR) to unlock Tier 2 immediately.".into(),
        lesson_markdown: "\
# Tier 1 Fast-Track Placement Trial

Passing this concise synthesis check unlocks **Tier 2: Sequential Logic & Timing** immediately and populates your Component Factory with verified Tier 1 **Reference Library ICs** (`NOT`, `AND`, `OR`, `XOR`, `MUX4`, `ADD8`, `SUB8`, `SHIFTER8`, `ALU8`).

## Contract
- `op = 00`: `y = a + b` (`carry = carry-out`)
- `op = 01`: `y = a - b` (`carry = ~borrow`)
- `op = 10`: `y = a & b` (`carry = 0`)
- `op = 11`: `y = a ^ b` (`carry = 0`)
- `zero = (y == 8'h00)`"
            .into(),
        concepts: vec!["Combinational Synthesis".into(), "Two's Complement".into(), "ALU Design".into()],
        prerequisites: vec![],
        unlocks_components: vec![
            "NOT".into(),
            "AND".into(),
            "OR".into(),
            "NOR".into(),
            "XOR".into(),
            "XNOR".into(),
            "MUX2".into(),
            "MUX4".into(),
            "DEC3x8".into(),
            "FULL_ADD".into(),
            "ADD8".into(),
            "SUB8".into(),
            "SHIFTER8".into(),
            "ALU8".into(),
        ],
        unlocks_tools: vec!["KMapMinimizer".into(), "ComponentFactory".into(), "BusBundles".into()],
        ports: ports.clone(),
        hints: four_hints(
            ("4-Op Decode", "`op[0]` directly serves as `sub` when `op[1] == 0`!"),
            ("Carry Masking", "Remember to force `carry = 0` for bitwise `AND` and `XOR` (`op[1] == 1`)."),
            ("Ghost Blueprint", "Compute `arith = a + (b ^ sub) + sub`, `logic = op[0] ? (a^b) : (a&b)`, select via `op[1]`."),
            ("Reference Verilog", "Clean 6-line behavioral or structural solution.", Some("module mini_alu(\n  input [7:0] a, b, input [1:0] op,\n  output [7:0] y, output zero, carry\n);\n  wire [8:0] sum = op[0] ? ({1'b0,a} + {1'b0,~b} + 9'd1) : ({1'b0,a} + {1'b0,b});\n  assign y = op[1] ? (op[0] ? (a ^ b) : (a & b)) : sum[7:0];\n  assign carry = op[1] ? 1'b0 : sum[8];\n  assign zero = (y == 8'd0);\nendmodule")),
        ),
        verification_spec: VerificationSpec::TruthTable {
            vectors,
            require_no_x: true,
        },
        starters: StarterTemplates {
            starter_schematic: Some(starter_schematic_from_ports("t1_mini_alu", &ports)),
            starter_verilog: Some(
                "module mini_alu(\n  input [7:0] a,\n  input [7:0] b,\n  input [1:0] op,\n  output [7:0] y,\n  output zero,\n  output carry\n);\n  // TODO: implement 0=ADD, 1=SUB, 2=AND, 3=XOR\nendmodule\n"
                    .into(),
            ),
            ..Default::default()
        },
        medals: MedalThresholds {
            par_gates: Some(140),
            par_delay: Some(20),
            ..Default::default()
        },
        tech_tree_pos: TechTreePos::new(TIER_X + 340.0, 20.0),
        xp_reward: 250,
    }
}

#[cfg(test)]
mod tests {
    use super::levels;
    use crate::model::VerificationSpec;
    use bitlevel_core::{HintTier, PortDir};

    /// Every 1-bit Tier 1 level's worked `assign` skeleton, wrapped in a module, synthesizes and
    /// passes the level's own truth table. Covers the warm-ups and the gate missions around them.
    #[test]
    fn one_bit_reference_skeletons_pass_their_own_truth_tables() {
        let mut checked = Vec::new();
        for lvl in levels() {
            let skeleton = lvl
                .hints
                .iter()
                .find(|h| h.tier == HintTier::WorkedWalkthrough)
                .and_then(|h| h.skeleton_code.as_deref());
            let (Some(body), VerificationSpec::TruthTable { vectors, .. }) = (skeleton, &lvl.verification_spec) else {
                continue;
            };
            if body.contains("module") || lvl.ports.iter().any(|p| p.width != 1) {
                continue;
            }
            let ports: Vec<String> = lvl
                .ports
                .iter()
                .map(|p| {
                    let dir = if p.dir == PortDir::Input { "input" } else { "output" };
                    format!("{dir} {}", p.name)
                })
                .collect();
            let src = format!("module ref_top({});\n{body}\nendmodule\n", ports.join(", "));
            let synth = bitlevel_hdl::synthesize_verilog("ref_top", &src);
            let netlist = synth
                .netlist
                .unwrap_or_else(|| panic!("{}: skeleton does not synthesize: {:?}", lvl.id, synth.diagnostics));
            let report = bitlevel_sim::verify_truth_table(
                lvl.id.clone(),
                &netlist,
                &bitlevel_sim::ComponentLibrary::new(),
                vectors,
                bitlevel_sim::MedalThresholds::default(),
            );
            assert!(report.passed, "{}: skeleton fails its truth table: {:?}", lvl.id, report.results);
            checked.push(lvl.id.0);
        }
        for id in ["1.02a", "1.05a"] {
            assert!(checked.iter().any(|c| c == id), "{id} skeleton was not checked");
        }
    }

    /// Each warm-up sits between its neighbours in the chain: previous -> warm-up -> next.
    #[test]
    fn warmups_are_wired_into_the_core_chain() {
        let all = levels();
        let prereqs = |id: &str| {
            all.iter()
                .find(|l| l.id.0 == id)
                .map(|l| l.prerequisites.iter().map(|p| p.0.clone()).collect::<Vec<_>>())
                .unwrap_or_else(|| panic!("{id} missing"))
        };
        for (prev, warmup, next) in [("1.02", "1.02a", "1.03"), ("1.05", "1.05a", "1.06")] {
            assert_eq!(prereqs(warmup), vec![prev.to_string()]);
            assert_eq!(prereqs(next), vec![warmup.to_string()]);
            let pos = |id: &str| all.iter().position(|l| l.id.0 == id).unwrap();
            assert!(pos(prev) < pos(warmup) && pos(warmup) < pos(next), "{warmup} out of catalog order");
        }
    }
}
