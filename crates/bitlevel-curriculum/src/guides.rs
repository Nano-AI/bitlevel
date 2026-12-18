//! Guided teaching data: the one-idea concept card shown on mission start and the short list of
//! board steps that auto-advance as the player builds. Kept beside `LevelSpec` (not inside it) so the
//! level literals stay untouched.
//!
//! Step copy uses the machine labels from `missions.rs` (KEY 1, HATCH SHUT, ...) because that is
//! what the player reads on the board.

use crate::catalog::level_by_id;
use crate::missions::mission_for;
use crate::model::{LevelSpec, VerificationSpec};
use bitlevel_core::{CellKind, LevelId, LevelMode, PortDir, SchematicNodeKind};

/// What the live board must show for a step to count as done. The UI evaluates these every frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepCheck {
    /// At least `n` primitive gates of `kind` are on the board.
    Place { kind: CellKind, n: usize },
    /// At least `n` gates or chips of any kind are on the board.
    PlaceAny { n: usize },
    /// Input `port` is wired to at least `n` gate input pins.
    Feeds { port: String, n: usize },
    /// Output `port` has a driver wired to it.
    Drives { port: String },
    /// Every output port has a driver.
    DriveAll,
    /// The player changed input `port` while this step was current (latched once seen).
    Toggle { port: String },
    /// Every listed input reads non-zero while this step was current (latched once seen).
    AllOn { ports: Vec<String> },
    /// The level's test passed.
    TestPassed,
}

/// One instruction on the step card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuideStep {
    pub text: String,
    /// All must hold for the step to be done.
    pub checks: Vec<StepCheck>,
}

/// A small truth table for the concept card picture.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ConceptTable {
    pub header: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// Columns from this index on are outputs.
    pub first_output: usize,
}

/// The single idea a mission teaches, shown before the player builds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Concept {
    pub headline: String,
    pub idea: String,
    pub gate: Option<SchematicNodeKind>,
    pub table: Option<ConceptTable>,
}

fn s(text: &str, checks: Vec<StepCheck>) -> GuideStep {
    GuideStep {
        text: text.into(),
        checks,
    }
}
fn place(kind: CellKind, n: usize) -> StepCheck {
    StepCheck::Place { kind, n }
}
fn any(n: usize) -> StepCheck {
    StepCheck::PlaceAny { n }
}
fn feeds(port: &str, n: usize) -> StepCheck {
    StepCheck::Feeds {
        port: port.into(),
        n,
    }
}
fn drives(port: &str) -> StepCheck {
    StepCheck::Drives { port: port.into() }
}
fn toggle(port: &str) -> StepCheck {
    StepCheck::Toggle { port: port.into() }
}
fn test(text: &str) -> GuideStep {
    s(text, vec![StepCheck::TestPassed])
}

/// Board steps for level `id`, in order. The last step is always the test step.
pub fn guided_steps(id: &LevelId) -> Vec<GuideStep> {
    use CellKind::*;
    match id.0.as_str() {
        "1.01" => vec![
            s("Drag a NAND from the tray onto the board", vec![place(Nand, 1)]),
            s("Wire KEY 1 into one NAND input", vec![feeds("a", 1)]),
            s("Wire KEY 2 into the other NAND input", vec![feeds("b", 1)]),
            s("Wire the NAND output to the SAFE lamp", vec![drives("y")]),
            s(
                "Turn both keys on and watch SAFE go dark",
                vec![StepCheck::AllOn {
                    ports: vec!["a".into(), "b".into()],
                }],
            ),
            test("Press Test (⌘⏎) to check all four key combinations"),
        ],
        "1.02" => vec![
            s("Drag a NAND gate onto the board", vec![place(Nand, 1)]),
            s("Wire HATCH SHUT into both NAND inputs", vec![feeds("a", 2)]),
            s("Wire the NAND output to the AJAR lamp", vec![drives("y")]),
            s("Flip the hatch switch and watch the lamp", vec![toggle("a")]),
            test("Press Test (⌘⏎)"),
        ],
        "1.02a" => vec![
            s("Drag two NOT gates onto the board", vec![place(Not, 2)]),
            s("Wire SUIT SEALED into one NOT, CYCLE into the other", vec![feeds("a", 1), feeds("b", 1)]),
            s("Feed both NOT outputs into one NAND", vec![place(Nand, 1)]),
            s("Wire the NAND output to the PUMP lamp", vec![drives("or_out")]),
            s("Press CYCLE alone and watch the pump spin", vec![toggle("b")]),
            test("Press Test (⌘⏎) to check all four cases"),
        ],
        "1.03" => vec![
            s("Drag a NAND gate onto the board", vec![place(Nand, 1)]),
            s("Wire SUIT SEALED and CYCLE into the NAND", vec![feeds("a", 1), feeds("b", 1)]),
            s("Add a NOT after the NAND. Together they make AND", vec![place(Not, 1)]),
            s("Wire the NOT output to OUTER DOOR", vec![drives("and_out")]),
            s(
                "For OR, flip each input with its own NOT",
                vec![place(Not, 3), feeds("a", 2), feeds("b", 2)],
            ),
            s("Feed both flipped signals into a second NAND", vec![place(Nand, 2)]),
            s("Wire that NAND output to the PUMP lamp", vec![drives("or_out")]),
            test("Press Test (⌘⏎)"),
        ],
        "1.04" => vec![
            s(
                "Drag an OR gate and wire LATCH L and LATCH R into it",
                vec![place(Or, 1), feeds("a", 1), feeds("b", 1)],
            ),
            s("Flip the OR with a NOT and wire it to CLEAR", vec![place(Not, 1), drives("nor_out")]),
            s("Add a NAND fed by both latches", vec![place(Nand, 1), feeds("a", 2), feeds("b", 2)]),
            s(
                "AND the OR and NAND outputs, then wire it to MISALIGNED",
                vec![place(And, 1), drives("xor_out")],
            ),
            s("Flip MISALIGNED with a NOT and wire it to LEVEL", vec![place(Not, 2), drives("xnor_out")]),
            s("Flip the latches and compare the three lamps", vec![toggle("a")]),
            test("Press Test (⌘⏎)"),
        ],
        "1.05" => vec![
            s(
                "Drag an AND and wire CORE HOT and COOLANT LOW into it",
                vec![place(And, 1), feeds("a", 1), feeds("b", 1)],
            ),
            s("Flip SHIELD UP with a NOT", vec![place(Not, 1), feeds("c", 1)]),
            s("AND the flipped shield with RADIATION", vec![place(And, 2), feeds("d", 1)]),
            s("OR the two AND outputs into KLAXON", vec![place(Or, 1), drives("alarm")]),
            s("Drop the shield, raise RADIATION, and listen", vec![toggle("d")]),
            test("Press Test (⌘⏎) to check all sixteen cases"),
        ],
        "1.05a" => vec![
            s("Flip CHANNEL with a NOT", vec![place(Not, 1), feeds("sel", 1)]),
            s("AND the flipped CHANNEL with CAM 0", vec![place(And, 1), feeds("d0", 1)]),
            s("AND CHANNEL itself with CAM 1", vec![place(And, 2), feeds("sel", 2), feeds("d1", 1)]),
            s("OR both AND outputs into MONITOR", vec![place(Or, 1), drives("y")]),
            s("Flip CHANNEL and watch the monitor change feeds", vec![toggle("sel")]),
            test("Press Test (⌘⏎) to check all eight cases"),
        ],
        "1.06" => vec![
            s("Drag a splitter and wire CHANNEL into it", vec![feeds("sel", 1)]),
            s(
                "Build a chooser for CAM 0 or CAM 1, switched by bit 0",
                vec![any(3), feeds("d0", 1), feeds("d1", 1)],
            ),
            s(
                "Build the same chooser for CAM 2 and CAM 3",
                vec![feeds("d2", 1), feeds("d3", 1)],
            ),
            s("Let bit 1 pick between both choosers, then wire MONITOR", vec![drives("y")]),
            test("Press Test (⌘⏎)"),
        ],
        "1.07" => vec![
            s("Drag a splitter and wire DECK NUM into it", vec![feeds("addr", 1)]),
            s("Build one AND per lamp that matches its deck number", vec![any(3)]),
            s("Gate every match with BREAKER", vec![feeds("en", 1)]),
            s(
                "Join the eight results with a joiner, then wire DECK LAMPS",
                vec![place(Concat, 1), drives("onehot")],
            ),
            s("Turn BREAKER on and change DECK NUM", vec![toggle("addr")]),
            test("Press Test (⌘⏎)"),
        ],
        "1.08" => vec![
            s(
                "Drag an XOR and wire BEAD A and BEAD B into it",
                vec![place(Xor, 1), feeds("a", 1), feeds("b", 1)],
            ),
            s(
                "XOR that result with CARRY IN and wire it to SUM",
                vec![place(Xor, 2), feeds("cin", 1), drives("sum")],
            ),
            s("Add an AND fed by BEAD A and BEAD B", vec![place(And, 1), feeds("a", 2), feeds("b", 2)]),
            s("AND the first XOR with CARRY IN", vec![place(And, 2), feeds("cin", 2)]),
            s("OR both AND outputs into CARRY", vec![place(Or, 1), drives("cout")]),
            s("Flip beads: odd counts light SUM, two or more trip CARRY", vec![toggle("a")]),
            test("Press Test (⌘⏎)"),
        ],
        "1.09" => vec![
            s(
                "Split SCORE A and SCORE B into bits with two splitters",
                vec![feeds("a", 1), feeds("b", 1)],
            ),
            s("Build eight full adders; chain each carry into the next", vec![any(10)]),
            s("Wire BONUS BIT into bit 0's carry in", vec![feeds("cin", 1)]),
            s("Join the eight sums with a joiner and wire TOTAL", vec![place(Concat, 1), drives("sum")]),
            s("Wire the top carry to OVERFLOW", vec![drives("cout")]),
            test("Press Test (⌘⏎)"),
        ],
        "1.10" => vec![
            s(
                "Split OFFSET into bits and XOR each bit with SUBTRACT",
                vec![place(Xor, 1), feeds("b", 1), feeds("sub", 1)],
            ),
            s("Drag an 8-bit adder and wire TARGET into it", vec![feeds("a", 1)]),
            s("Join the XOR outputs and wire them into the adder's b", vec![place(Concat, 1)]),
            s("Feed SUBTRACT into the adder's carry in too", vec![feeds("sub", 9)]),
            s("Wire the adder's sum to DEPTH", vec![drives("res")]),
            s("Split the sum and light LEVEL when every bit is zero", vec![drives("zero")]),
            s("Light LIMIT when two same-sign numbers give the other sign", vec![drives("overflow")]),
            test("Press Test (⌘⏎)"),
        ],
        "1.11" => vec![
            s(
                "Split PATTERN and SHIFT into single bits",
                vec![feeds("data", 1), feeds("shamt", 1)],
            ),
            s("Build three mux stages: shift by 1, by 2, by 4", vec![any(8)]),
            s(
                "Use RIGHT and SIGN FILL to pick direction and fill bit",
                vec![feeds("dir_right", 1), feeds("arith", 1)],
            ),
            s(
                "Join the last stage's bits and wire them to SIGN OUT",
                vec![place(Concat, 1), drives("y")],
            ),
            test("Press Test (⌘⏎)"),
        ],
        "1.12" => vec![
            s(
                "Wire REG A and REG B into your adder, logic and shifter",
                vec![any(3), feeds("a", 1), feeds("b", 1)],
            ),
            s("Split OPCODE so its bits pick one answer per bit", vec![feeds("op", 1)]),
            s(
                "Join the chosen bits with a joiner and wire RESULT",
                vec![place(Concat, 1), drives("y")],
            ),
            s("Light ZERO when RESULT is all zeros", vec![drives("zero")]),
            s("Wire the adder's carry out to CARRY", vec![drives("carry")]),
            test("Press Test (⌘⏎) to check all eight opcodes"),
        ],
        "1.S1" => vec![
            s(
                "Generate: AND each bit pair of NIBBLE A and NIBBLE B",
                vec![any(1), feeds("a", 1), feeds("b", 1)],
            ),
            s("Propagate: XOR the same bit pairs", vec![feeds("a", 2), feeds("b", 2)]),
            s("Build each carry from generate, propagate and CARRY IN", vec![feeds("cin", 1)]),
            s("XOR propagate with each carry and wire it to SUM", vec![drives("sum")]),
            s("Wire the top carry to CARRY OUT", vec![drives("cout")]),
            test("Press Test (⌘⏎)"),
        ],
        "1.S2" => vec![
            s(
                "AND FACTOR A with each bit of FACTOR B",
                vec![any(1), feeds("a", 1), feeds("b", 1)],
            ),
            s("Add the shifted rows together with adders", vec![any(4)]),
            s("Wire the final sum to PRODUCT", vec![drives("prod")]),
            test("Press Test (⌘⏎)"),
        ],
        "1.S3" => vec![
            s("Wire NIBBLE into your segment logic", vec![any(1), feeds("hex", 1)]),
            s("Build one small circuit per segment, a through g", vec![any(7)]),
            s("Wire all seven results to SEGMENTS", vec![drives("seg")]),
            test("Press Test (⌘⏎) to check all sixteen digits"),
        ],
        "7.01" => vec![
            s("Implement ADD/SUB, shifts, XOR/OR/AND, and SLT/SLTU in rv32_alu", vec![any(1)]),
            test("Press Test (⌘⏎) to verify all 32-bit ALU operations"),
        ],
        "7.02" => vec![
            s("Declare reg [31:0] x [0:31] with x0 hardwired to zero", vec![any(1)]),
            test("Press Test (⌘⏎) to check dual reads and x0 protection"),
        ],
        "7.03" => vec![
            s("Slice opcode/rd/funct3/rs1/rs2/funct7 and build all 5 immediates", vec![any(1)]),
            test("Press Test (⌘⏎) to verify every immediate format"),
        ],
        "7.04" => vec![
            s("Wire pc, decoder, regfile, and SW onto the 9-port bus", vec![any(1)]),
            test("Press Test (⌘⏎) to boot First Light in lockstep"),
        ],
        "7.05" => vec![
            s("Add full RV32I ALU ops, branches, AUIPC, JAL, and JALR", vec![any(1)]),
            test("Press Test (⌘⏎) to pass branch and jump suites"),
        ],
        "7.06" => vec![
            s("Shift byte/half lanes for LB/LH/LW/LBU/LHU and SB/SH/SW", vec![any(1)]),
            test("Press Test (⌘⏎) to pass load, store, and x0 suites"),
        ],
        "7.07" => vec![
            s("Implement 64-bit MUL* products and RISC-V DIV/REM edge rules", vec![any(1)]),
            test("Press Test (⌘⏎) to verify all 8 RV32M instructions"),
        ],
        "7.08" => vec![
            s("Connect rv32_muldiv when funct7 == 7'b0000001", vec![any(1)]),
            test("Press Test (⌘⏎) to certify all 10 RV32IM compliance tests"),
        ],
        "7.09" => vec![
            s("Ensure AUIPC, stack loads/stores, and byte stores are ready", vec![any(1)]),
            test("Press Test (⌘⏎) to run the compiled C console test"),
        ],
        "7.10" => vec![
            s("Confirm your 9-port rv32_core compiles cleanly for Turbo JIT", vec![any(1)]),
            test("Press Test (⌘⏎) to pass the kit and boot DOOM"),
        ],
        "T7-SKIP" => vec![
            test("Paste or build your RV32IM core, then press Test (⌘⏎)"),
        ],
        _ => generic_steps(level_by_id(id).map(|l| l.mode)),
    }
}

fn generic_steps(mode: Option<LevelMode>) -> Vec<GuideStep> {
    match mode {
        Some(LevelMode::Verilog | LevelMode::Assembly | LevelMode::TinyC | LevelMode::AsicProtocol) => {
            vec![test("Write the code, then press Test (⌘⏎)")]
        }
        _ => vec![
            s("Drag a part from the tray onto the board", vec![any(1)]),
            s("Wire every output on the board", vec![StepCheck::DriveAll]),
            test("Press Test (⌘⏎) to check every case"),
        ],
    }
}

/// The concept card for `spec`: authored for Tier 1, derived from `summary` and the truth table
/// (or the first markdown table) everywhere else.
pub fn concept_for(spec: &LevelSpec) -> Concept {
    use CellKind::*;
    let (headline, idea, gate): (&str, &str, Option<CellKind>) = match spec.id.0.as_str() {
        "1.01" => (
            "NAND: off only when both are on",
            "A NAND gate outputs 0 only when both inputs are 1. That is the SAFE rule: it goes dark only when both keys turn.",
            Some(Nand),
        ),
        "1.02" => (
            "Flip a signal with one NAND",
            "Send the same signal into both NAND inputs and it comes out flipped: 1 becomes 0, 0 becomes 1. That flip is called NOT.",
            Some(Nand),
        ),
        "1.02a" => (
            "OR: flip both inputs, then NAND",
            "OR is 0 only when both inputs are 0. Flip both inputs first and a NAND gives exactly that.",
            Some(Or),
        ),
        "1.03" => (
            "AND and OR, built from NAND",
            "AND is a NAND with its output flipped. OR is a NAND with both inputs flipped first.",
            Some(And),
        ),
        "1.04" => (
            "XOR means the inputs differ",
            "XOR is 1 when exactly one input is 1. XNOR is XOR flipped, so it means the inputs match.",
            Some(Xor),
        ),
        "1.05" => (
            "Simplify before you build",
            "The klaxon rule reduces to two terms: CORE HOT and COOLANT LOW, or RADIATION with SHIELD UP off. Fewer terms, fewer gates.",
            Some(Or),
        ),
        "1.05a" => (
            "A chooser lets one bit pick the input",
            "When CHANNEL is 0, CAM 0 reaches MONITOR; when it is 1, CAM 1 does. Each AND opens for one channel and OR joins them.",
            Some(Mux { select_bits: 1 }),
        ),
        "1.06" => (
            "A multiplexer is a switch for signals",
            "CHANNEL picks which camera reaches MONITOR. A 2-way chooser passes one input when the select bit is 0 and the other when it is 1.",
            Some(Mux { select_bits: 1 }),
        ),
        "1.07" => (
            "A decoder lights exactly one line",
            "A 3-bit number names one of eight lamps. Each lamp gets an AND that matches its number, gated by BREAKER.",
            Some(And),
        ),
        "1.08" => (
            "Adding one column of bits",
            "SUM is 1 when an odd number of inputs are 1. CARRY is 1 when two or more are.",
            Some(Xor),
        ),
        "1.09" => (
            "Carries ripple from bit to bit",
            "Eight full adders side by side add two bytes. Each adder's carry out feeds the next adder's carry in.",
            None,
        ),
        "1.10" => (
            "Subtract by adding the negative",
            "In two's complement, minus B is every bit of B flipped, plus 1. XOR gates do the flip and carry in adds the 1.",
            Some(Xor),
        ),
        "1.11" => (
            "Shift in three hops",
            "Any shift from 0 to 7 is some mix of shifts by 1, 2 and 4. Each SHIFT bit turns one stage on.",
            Some(Mux { select_bits: 1 }),
        ),
        "1.12" => (
            "An ALU computes every answer at once",
            "Add, subtract, logic and shifts all run side by side. OPCODE picks which answer reaches RESULT.",
            Some(Mux { select_bits: 1 }),
        ),
        "1.S1" => (
            "Carries without the wait",
            "A bit pair makes a carry when both are 1 and passes one along when exactly one is 1. From that, every carry can be worked out at once.",
            None,
        ),
        "1.S2" => (
            "Multiply like long multiplication",
            "Each bit of FACTOR B selects a shifted copy of FACTOR A. Add the copies and you have the product.",
            Some(And),
        ),
        "1.S3" => (
            "Each segment is its own small circuit",
            "Each of the seven segments is on for some digits and off for others. Work out when each one is off, then flip.",
            None,
        ),
        _ => {
            return Concept {
                headline: strip_md(&spec.title),
                idea: first_sentences(&strip_md(&spec.summary), 2),
                gate: None,
                table: concept_table(spec).or_else(|| markdown_table(&spec.lesson_markdown)),
            };
        }
    };
    Concept {
        headline: headline.into(),
        idea: idea.into(),
        gate: gate.map(SchematicNodeKind::Primitive),
        table: concept_table(spec),
    }
}

/// Truth table from the level's own test vectors, using the board labels, when it is small enough
/// to read at a glance (1-bit ports, at most 8 rows and 5 columns).
fn concept_table(spec: &LevelSpec) -> Option<ConceptTable> {
    let VerificationSpec::TruthTable { vectors, .. } = &spec.verification_spec else {
        return None;
    };
    let ins: Vec<_> = spec.ports.iter().filter(|p| p.dir == PortDir::Input).collect();
    let outs: Vec<_> = spec.ports.iter().filter(|p| p.dir == PortDir::Output).collect();
    let small = vectors.len() <= 8
        && ins.len() + outs.len() <= 5
        && ins.iter().chain(&outs).all(|p| p.width == 1);
    if !small || vectors.is_empty() {
        return None;
    }
    let mission = mission_for(&spec.id);
    let label = |port: &str| {
        mission
            .as_ref()
            .and_then(|m| m.label_for(port))
            .map(|p| p.label.clone())
            .unwrap_or_else(|| port.to_string())
    };
    let bit = |v: Option<&bitlevel_core::LogicVec>| {
        v.and_then(|v| v.to_u64()).map_or("–".into(), |b| b.to_string())
    };
    Some(ConceptTable {
        header: ins.iter().chain(&outs).map(|p| label(&p.name)).collect(),
        rows: vectors
            .iter()
            .map(|v| {
                ins.iter()
                    .map(|p| bit(v.inputs.get(&p.name)))
                    .chain(outs.iter().map(|p| bit(v.expected_outputs.get(&p.name))))
                    .collect()
            })
            .collect(),
        first_output: ins.len(),
    })
}

/// First markdown table in `markdown` (header + up to 6 rows), inline markers stripped.
fn markdown_table(markdown: &str) -> Option<ConceptTable> {
    let rows: Vec<Vec<String>> = markdown
        .lines()
        .map(str::trim)
        .skip_while(|l| !l.starts_with('|'))
        .take_while(|l| l.starts_with('|'))
        .map(|l| l.trim_matches('|').split('|').map(strip_md).collect::<Vec<_>>())
        .filter(|cells| !cells.iter().all(|c| c.chars().all(|ch| matches!(ch, '-' | ':' | ' '))))
        .collect();
    let (header, body) = rows.split_first()?;
    if body.is_empty() || header.len() > 6 {
        return None;
    }
    Some(ConceptTable {
        header: header.clone(),
        rows: body.iter().take(6).cloned().collect(),
        first_output: header.len().saturating_sub(1),
    })
}

fn strip_md(raw: &str) -> String {
    raw.replace("**", "").replace('`', "").trim().to_string()
}

fn first_sentences(text: &str, n: usize) -> String {
    let mut out = String::new();
    for (count, part) in text.split_inclusive(". ").enumerate() {
        if count == n {
            break;
        }
        out.push_str(part);
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tier1;

    #[test]
    fn every_tier1_level_has_three_steps_ending_in_test() {
        for level in tier1::levels() {
            let steps = guided_steps(&level.id);
            assert!(steps.len() >= 3, "{} has {} steps", level.id.0, steps.len());
            assert_eq!(
                steps.last().unwrap().checks,
                vec![StepCheck::TestPassed],
                "{} must end with the test step",
                level.id.0
            );
            for step in &steps {
                assert!(!step.checks.is_empty(), "{}: '{}' has no check", level.id.0, step.text);
                let words = step.text.split_whitespace().count();
                assert!(words <= 14, "{}: '{}' is {} words", level.id.0, step.text, words);
                for check in &step.checks {
                    let port = match check {
                        StepCheck::Feeds { port, .. }
                        | StepCheck::Drives { port }
                        | StepCheck::Toggle { port } => port,
                        _ => continue,
                    };
                    assert!(
                        level.ports.iter().any(|p| &p.name == port),
                        "{}: step '{}' names unknown port {port}",
                        level.id.0,
                        step.text
                    );
                }
            }
        }
    }

    #[test]
    fn tier1_concepts_are_short_and_have_a_picture() {
        for level in tier1::levels().into_iter().filter(|l| l.id.0 != "T1-SKIP") {
            let c = concept_for(&level);
            let sentences = c.idea.matches(". ").count() + 1;
            assert!(sentences <= 2, "{} idea is {} sentences", level.id.0, sentences);
            assert!(
                c.gate.is_some() || c.table.is_some() || matches!(level.id.0.as_str(), "1.09" | "1.S1" | "1.S3"),
                "{} has no picture",
                level.id.0
            );
        }
        let nand = concept_for(&level_by_id(&LevelId::new("1.01")).unwrap());
        let table = nand.table.expect("1.01 table");
        assert_eq!(table.header, vec!["KEY 1", "KEY 2", "SAFE"]);
        assert_eq!(table.rows.last().unwrap(), &vec!["1", "1", "0"]);
    }

    #[test]
    fn other_tiers_fall_back_to_summary() {
        let lvl = crate::catalog::default_campaign_levels()
            .into_iter()
            .find(|l| l.id.0.starts_with("3."))
            .unwrap();
        let c = concept_for(&lvl);
        assert!(!c.headline.is_empty() && !c.idea.is_empty());
        assert!(!guided_steps(&lvl.id).is_empty());
    }
}
