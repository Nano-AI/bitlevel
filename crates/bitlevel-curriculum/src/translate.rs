//! Sentence to logic: how a mission's goal, written in plain words, turns into gates.
//! Shown on the concept card for Tier 1 so players who are new to logic can see each rewrite step.

use crate::ConceptTable;
use bitlevel_core::LevelId;

/// A worked rewrite of one mission goal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Translation {
    /// 2 to 4 lines: the goal in plain words first, the gate(s) that build it last.
    pub steps: &'static [&'static str],
    /// Logic words in the first line (matched as whole words) and what each becomes.
    pub words: &'static [(&'static str, &'static str)],
    /// Output label and its formula over input labels (`NOT`, `AND`, `XOR`, `OR`, parentheses),
    /// for levels small enough to predict row by row.
    pub formulas: &'static [(&'static str, &'static str)],
}

/// Reusable phrase, the logic it means, and a short example.
pub const PHRASEBOOK: &[(&str, &str, &str)] = &[
    ("not, is off", "NOT", "AJAR = NOT HATCH SHUT"),
    ("unless", "NOT ( … )", "lit unless both: NOT (A AND B)"),
    ("both, and", "AND", "door opens when both are on"),
    ("only when, only if", "AND", "every condition must hold"),
    ("either, or", "OR", "pump runs if either is on"),
    ("neither … nor", "NOR", "clear when neither is shut"),
    (
        "whenever, when",
        "OUT = …",
        "the output follows that condition",
    ),
    (
        "exactly one, differ",
        "XOR",
        "misaligned when exactly one is shut",
    ),
    ("match, the same", "XNOR", "level when the two match"),
    ("except", "NOT (… OR …)", "lit except for 1 or 4"),
];

/// The authored rewrite for `id`, if there is one (Tier 1 only).
pub fn translation_for(id: &LevelId) -> Option<Translation> {
    let t = |steps, words, formulas| Translation {
        steps,
        words,
        formulas,
    };
    Some(match id.0.as_str() {
        "1.01" => t(
            &[
                "SAFE is lit unless both keys are turned",
                "SAFE = not (KEY 1 turned and KEY 2 turned)",
                "SAFE = NOT (KEY 1 AND KEY 2)",
                "NOT of AND is one NAND gate",
            ],
            &[("unless", "NOT"), ("both", "AND")],
            &[("SAFE", "NOT (KEY 1 AND KEY 2)")],
        ),
        "1.02" => t(
            &[
                "AJAR is lit whenever HATCH SHUT is not on",
                "AJAR = NOT HATCH SHUT",
                "NOT is one NAND with HATCH SHUT wired to both inputs",
            ],
            &[("whenever", "AJAR ="), ("not", "NOT")],
            &[("AJAR", "NOT HATCH SHUT")],
        ),
        "1.02a" => t(
            &[
                "PUMP runs if either SUIT SEALED or CYCLE is on",
                "PUMP = SUIT SEALED OR CYCLE",
                "OR is 0 only when both are 0, so flip both inputs, then NAND",
                "One NOT on each input, then one NAND gate",
            ],
            &[("either", "OR"), ("or", "OR")],
            &[("PUMP", "SUIT SEALED OR CYCLE")],
        ),
        "1.05a" => t(
            &[
                "MONITOR shows CAM 1 when CHANNEL is on, otherwise CAM 0",
                "MONITOR = (CHANNEL AND CAM 1) OR ((NOT CHANNEL) AND CAM 0)",
                "Each AND lets one camera through; NOT CHANNEL picks CAM 0",
                "Two AND gates, one NOT and one OR: a 2-way MUX",
            ],
            &[("when", "AND"), ("otherwise", "NOT, OR")],
            &[("MONITOR", "(CHANNEL AND CAM 1) OR ((NOT CHANNEL) AND CAM 0)")],
        ),
        "1.03" => t(
            &[
                "OUTER DOOR opens when SUIT SEALED and CYCLE are both on; PUMP runs if either is on",
                "OUTER DOOR = SUIT SEALED AND CYCLE",
                "PUMP = SUIT SEALED OR CYCLE",
                "One AND gate and one OR gate, each made from NANDs",
            ],
            &[("both", "AND"), ("either", "OR")],
            &[
                ("OUTER DOOR", "SUIT SEALED AND CYCLE"),
                ("PUMP", "SUIT SEALED OR CYCLE"),
            ],
        ),
        "1.04" => t(
            &[
                "CLEAR when neither latch is shut; MISALIGNED when exactly one is shut; LEVEL when they match",
                "CLEAR = NOT (LATCH L OR LATCH R)",
                "MISALIGNED = LATCH L XOR LATCH R, LEVEL = NOT MISALIGNED",
                "That is a NOR, an XOR and an XNOR gate",
            ],
            &[("neither", "NOR"), ("exactly one", "XOR"), ("match", "XNOR")],
            &[
                ("CLEAR", "NOT (LATCH L OR LATCH R)"),
                ("MISALIGNED", "LATCH L XOR LATCH R"),
                ("LEVEL", "NOT (LATCH L XOR LATCH R)"),
            ],
        ),
        "1.05" => t(
            &[
                "KLAXON sounds when CORE HOT and COOLANT LOW, or when RADIATION reads and SHIELD UP is not on",
                "KLAXON = (CORE HOT AND COOLANT LOW) OR (RADIATION AND NOT SHIELD UP)",
                "Two AND gates, one NOT and one OR",
            ],
            &[("and", "AND"), ("or", "OR"), ("not", "NOT")],
            &[(
                "KLAXON",
                "(CORE HOT AND COOLANT LOW) OR (RADIATION AND NOT SHIELD UP)",
            )],
        ),
        "1.06" => t(
            &[
                "MONITOR shows CAM 0 when CHANNEL is 0, CAM 1 when it is 1, and so on",
                "MONITOR = the CAM whose number is on CHANNEL",
                "The low CHANNEL bit picks within a pair, the high bit picks the pair",
                "Choosing by a number is a MUX: three 2-way MUX gates",
            ],
            &[("when", "MUX")],
            &[],
        ),
        "1.07" => t(
            &[
                "Lamp n is lit only when DECK NUM is n and BREAKER is on",
                "Lamp 5 = (DECK NUM is 101) AND BREAKER",
                "DECK NUM is 101 = bit 2 AND NOT bit 1 AND bit 0",
                "One AND per lamp, with a NOT on each 0 bit",
            ],
            &[("only when", "AND"), ("and", "AND")],
            &[],
        ),
        "1.08" => t(
            &[
                "SUM is lit when an odd number of inputs are on; CARRY trips at two or more",
                "SUM = BEAD A XOR BEAD B XOR CARRY IN",
                "CARRY = (BEAD A AND BEAD B) OR (CARRY IN AND (BEAD A XOR BEAD B))",
                "Two XOR gates, two AND gates and one OR",
            ],
            &[("odd number", "XOR"), ("two or more", "AND, OR")],
            &[
                ("SUM", "BEAD A XOR BEAD B XOR CARRY IN"),
                ("CARRY", "(BEAD A AND BEAD B) OR (CARRY IN AND (BEAD A XOR BEAD B))"),
            ],
        ),
        "1.09" => t(
            &[
                "TOTAL is SCORE A plus SCORE B plus BONUS BIT; OVERFLOW lights above 255",
                "Add one column at a time, like 1.08, passing each carry to the next column",
                "BONUS BIT is the first carry in; the last carry out is OVERFLOW",
                "Eight full adders in a chain: XOR for each sum, AND and OR for each carry",
            ],
            &[("plus", "adder"), ("above 255", "carry out")],
            &[],
        ),
        "1.10" => t(
            &[
                "DEPTH is TARGET plus OFFSET, or minus OFFSET when SUBTRACT is on",
                "Minus OFFSET = every bit of OFFSET flipped, plus 1",
                "OFFSET bit XOR SUBTRACT flips it, and SUBTRACT as carry in adds the 1",
                "XOR gates into your adder; LEVEL is a NOR of all DEPTH bits, LIMIT an XOR of the top two carries",
            ],
            &[("plus", "adder"), ("minus", "XOR, carry in"), ("when", "XOR")],
            &[],
        ),
        "1.11" => t(
            &[
                "SIGN OUT is PATTERN moved left by SHIFT places, or right when RIGHT is on",
                "Any shift from 0 to 7 is a mix of moves by 1, 2 and 4, one per SHIFT bit",
                "Each stage either moves every bit or keeps it: a choice of two",
                "A choice of two is a MUX: three rows of 2-way MUX gates",
            ],
            &[("or", "MUX"), ("when", "MUX select")],
            &[],
        ),
        "1.12" => t(
            &[
                "RESULT is the answer of whichever operation OPCODE names; ZERO lights when RESULT is 0",
                "Build every operation side by side: adder, AND, OR, XOR, shifter",
                "ZERO = NOR of all RESULT bits",
                "OPCODE picks one answer per bit: an 8-way MUX, or a tree of 2-way MUX gates",
            ],
            &[("whichever", "MUX"), ("is 0", "NOR")],
            &[],
        ),
        "1.S1" => t(
            &[
                "A column makes a carry when both bits are 1 and passes one on when exactly one is 1",
                "Makes = A AND B, passes = A XOR B, for each column",
                "Carry into column 1 = makes 0 OR (passes 0 AND CARRY IN), and so on, all at once",
                "AND and XOR per column, then AND and OR gates for every carry",
            ],
            &[("both", "AND"), ("exactly one", "XOR")],
            &[],
        ),
        "1.S2" => t(
            &[
                "PRODUCT is FACTOR A times FACTOR B",
                "Times = add a copy of FACTOR A, shifted to each place where FACTOR B has a 1",
                "A copy kept only when its B bit is 1 = each A bit AND that B bit",
                "16 AND gates make the copies, then adders sum the rows",
            ],
            &[("times", "AND, adders")],
            &[],
        ),
        "1.S3" => t(
            &[
                "Segment a is lit for every digit except 1, 4, B or D",
                "a = NOT (NIBBLE is 1 OR 4 OR B OR D)",
                "Each \"NIBBLE is n\" is an AND of the 4 bits, with a NOT on each 0 bit",
                "Four ANDs into a NOR give segment a; repeat for b to g",
            ],
            &[("except", "NOT"), ("or", "OR")],
            &[],
        ),
        _ => return None,
    })
}

impl Translation {
    /// Byte ranges of each logic word in the first line, in order (whole words only).
    pub fn highlights(&self) -> Vec<std::ops::Range<usize>> {
        let line = self.steps[0];
        let mut out: Vec<_> = self
            .words
            .iter()
            .flat_map(|(w, _)| whole_word_matches(line, w))
            .collect();
        out.sort_by_key(|r| r.start);
        out
    }

    /// One sentence on why output column `col` of `row` has its value, with the row's input values
    /// put into the formula, e.g. "KEY 1 is 1 and KEY 2 is 0, so SAFE = NOT (1 AND 0) = 1."
    pub fn explain(&self, table: &ConceptTable, row: usize, col: usize) -> String {
        let cells = &table.rows[row];
        let inputs: Vec<(&str, &str)> = table.header[..table.first_output]
            .iter()
            .map(String::as_str)
            .zip(cells.iter().map(String::as_str))
            .collect();
        let given = inputs
            .iter()
            .map(|(l, v)| format!("{l} is {v}"))
            .collect::<Vec<_>>();
        let given = match given.split_last() {
            Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
            _ => given.concat(),
        };
        let out = &table.header[col];
        let value = &cells[col];
        match self.formulas.iter().find(|(l, _)| l == out) {
            Some((_, f)) => format!("{given}, so {out} = {} = {value}.", substitute(f, &inputs)),
            None => format!("{given}, so {out} is {value}."),
        }
    }
}

/// `formula` with every input label replaced by its value (longest labels first).
pub fn substitute(formula: &str, values: &[(&str, &str)]) -> String {
    let mut sorted = values.to_vec();
    sorted.sort_by_key(|(l, _)| std::cmp::Reverse(l.len()));
    sorted
        .into_iter()
        .fold(formula.to_string(), |s, (l, v)| s.replace(l, v))
}

fn whole_word_matches(line: &str, word: &str) -> Vec<std::ops::Range<usize>> {
    let is_word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric());
    line.match_indices(word)
        .map(|(i, _)| i..i + word.len())
        .filter(|r| {
            !is_word(line[..r.start].chars().next_back()) && !is_word(line[r.end..].chars().next())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{concept_for, level_by_id, levels_in_tier, mission_for, VerificationSpec};
    use bitlevel_core::{PortDir, TierId};

    const GATES: &[&str] = &["NAND", "NOT", "AND", "OR", "XOR", "NOR", "XNOR", "MUX"];

    fn tier1_ids() -> Vec<LevelId> {
        levels_in_tier(TierId::Tier1Logic)
            .into_iter()
            .map(|l| l.id)
            .filter(|id| id.0.starts_with("1."))
            .collect()
    }

    #[test]
    fn every_tier1_level_has_a_short_derivation_ending_in_gates() {
        let ids = tier1_ids();
        assert_eq!(ids.len(), 17, "1.01 to 1.12, warm-ups 1.02a/1.05a, 1.S1 to 1.S3: {ids:?}");
        for id in ids {
            let t = translation_for(&id).unwrap_or_else(|| panic!("{} has no derivation", id.0));
            assert!(
                (2..=4).contains(&t.steps.len()),
                "{}: {} lines",
                id.0,
                t.steps.len()
            );
            let last = t.steps.last().unwrap();
            assert!(
                last.split(|c: char| !c.is_alphanumeric())
                    .any(|w| GATES.contains(&w)),
                "{}: last line names no gate: {last}",
                id.0
            );
            assert!(!t.words.is_empty(), "{}: no logic words", id.0);
            for (w, _) in t.words {
                assert!(
                    !whole_word_matches(t.steps[0], w).is_empty(),
                    "{}: \"{w}\" is not in the first line",
                    id.0
                );
            }
        }
        assert!(translation_for(&LevelId::new("2.01")).is_none());
    }

    #[test]
    fn highlights_skip_partial_words() {
        let t = translation_for(&LevelId::new("1.05")).unwrap();
        let line = t.steps[0];
        let words: Vec<&str> = t.highlights().into_iter().map(|r| &line[r]).collect();
        // "or" never matches inside "CORE", and "not" stays a word on its own.
        assert_eq!(words, ["and", "or", "and", "not"]);
    }

    /// Tiny evaluator for formulas whose labels were already replaced by 0/1.
    /// Precedence: NOT, then AND, then XOR, then OR.
    fn eval(expr: &str) -> u64 {
        let spaced = expr.replace('(', " ( ").replace(')', " ) ");
        let toks: Vec<&str> = spaced.split_whitespace().collect();
        let mut i = 0;
        let v = or(&toks, &mut i);
        assert_eq!(i, toks.len(), "unparsed tail in {expr}");
        v
    }
    fn or(t: &[&str], i: &mut usize) -> u64 {
        let mut v = xor(t, i);
        while t.get(*i) == Some(&"OR") {
            *i += 1;
            v |= xor(t, i);
        }
        v
    }
    fn xor(t: &[&str], i: &mut usize) -> u64 {
        let mut v = and(t, i);
        while t.get(*i) == Some(&"XOR") {
            *i += 1;
            v ^= and(t, i);
        }
        v
    }
    fn and(t: &[&str], i: &mut usize) -> u64 {
        let mut v = not(t, i);
        while t.get(*i) == Some(&"AND") {
            *i += 1;
            v &= not(t, i);
        }
        v
    }
    fn not(t: &[&str], i: &mut usize) -> u64 {
        let tok = t[*i];
        *i += 1;
        match tok {
            "NOT" => 1 - not(t, i),
            "(" => {
                let v = or(t, i);
                assert_eq!(t[*i], ")");
                *i += 1;
                v
            }
            bit => bit
                .parse()
                .unwrap_or_else(|_| panic!("unknown token {bit}")),
        }
    }

    #[test]
    fn formulas_match_every_test_vector() {
        for id in tier1_ids() {
            let t = translation_for(&id).unwrap();
            if t.formulas.is_empty() {
                continue;
            }
            let spec = level_by_id(&id).unwrap();
            let mission = mission_for(&id).unwrap();
            let label = |port: &str| mission.label_for(port).unwrap().label.clone();
            let VerificationSpec::TruthTable { vectors, .. } = &spec.verification_spec else {
                panic!("{} has formulas but no truth table", id.0)
            };
            for (out_label, formula) in t.formulas {
                let port = spec
                    .ports
                    .iter()
                    .find(|p| p.dir == PortDir::Output && label(&p.name) == *out_label)
                    .unwrap_or_else(|| panic!("{}: no output labelled {out_label}", id.0));
                for v in vectors {
                    let values: Vec<(String, String)> = v
                        .inputs
                        .iter()
                        .map(|(p, x)| (label(p), x.to_u64().unwrap().to_string()))
                        .collect();
                    let pairs: Vec<(&str, &str)> = values
                        .iter()
                        .map(|(l, x)| (l.as_str(), x.as_str()))
                        .collect();
                    let want = v.expected_outputs[&port.name].to_u64().unwrap();
                    assert_eq!(
                        eval(&substitute(formula, &pairs)),
                        want,
                        "{} {out_label} {pairs:?}",
                        id.0
                    );
                }
            }
        }
    }

    #[test]
    fn every_predictable_output_has_a_formula_and_a_clear_explanation() {
        for id in tier1_ids() {
            let spec = level_by_id(&id).unwrap();
            let Some(table) = concept_for(&spec).table else {
                continue;
            };
            let t = translation_for(&id).unwrap();
            for out in &table.header[table.first_output..] {
                assert!(
                    t.formulas.iter().any(|(l, _)| l == out),
                    "{}: no formula for {out}",
                    id.0
                );
            }
        }
        let spec = level_by_id(&LevelId::new("1.01")).unwrap();
        let table = concept_for(&spec).table.unwrap();
        let row = table
            .rows
            .iter()
            .position(|r| r[..2] == ["1", "0"])
            .unwrap();
        assert_eq!(
            translation_for(&spec.id).unwrap().explain(&table, row, 2),
            "KEY 1 is 1 and KEY 2 is 0, so SAFE = NOT (1 AND 0) = 1."
        );
    }
}
