//! Synthesizable Verilog-2005 / SystemVerilog-subset frontend, hardware static linter,
//! gate-level synthesizer, Schematic <-> Verilog RTL emitter, Tiny Tapeout IHP 130nm exporter,
//! and Tier 3 mutation-testing fault injector.
//!
//! 100% self-contained in Rust — zero external EDA binaries required.

pub mod ast;
pub mod emit;
pub mod lexer;
pub mod lint;
pub mod mutation;
pub mod parser;
pub mod synth;
pub mod tapeout;

pub use emit::{emit_verilog_from_netlist, emit_verilog_from_schematic, schematic_to_netlist};
pub use lexer::{lex, LexOutput, Token, TokenKind};
pub use lint::lint_module;
pub use mutation::{
    evaluate_mutants, generate_mutants, FaultKind, Mutant, MutantOutcome, MutationConfig,
    MutationReport,
};
pub use parser::{parse_verilog, ParseOutput};
pub use synth::{
    synthesize_verilog, synthesize_verilog_with_options, SynthOptions, SynthesisResult,
};
pub use tapeout::{
    export_tiny_tapeout_bundle, TinyTapeoutBundle, TinyTapeoutConfig, TinyTapeoutPinMap,
};

#[cfg(test)]
mod tests {
    use super::*;
    use bitlevel_core::{
        CellKind, LogicBit, LogicVec, NetId, Netlist, PinId, PinLayout, PortDir, SchematicGraph,
        SchematicNodeKind, Vec2,
    };
    use std::collections::BTreeMap;

    /// Lightweight self-contained 4-state netlist evaluator used exclusively in unit tests
    /// to functionally verify synthesized combinational and sequential netlists bit-for-bit.
    struct TestEval {
        netlist: Netlist,
        net_vals: Vec<LogicVec>,
        dff_state: BTreeMap<u32, LogicVec>,
    }

    impl TestEval {
        fn new(netlist: Netlist) -> Self {
            let net_vals = netlist
                .nets
                .iter()
                .map(|n| LogicVec::unknown(n.width))
                .collect();
            let mut dff_state = BTreeMap::new();
            for cell in &netlist.cells {
                if let CellKind::Dff { reset_value, .. } = &cell.kind {
                    dff_state.insert(cell.id.0, reset_value.clone());
                }
            }
            Self {
                netlist,
                net_vals,
                dff_state,
            }
        }

        fn set_input(&mut self, name: &str, val: LogicVec) {
            if let Some(&id) = self.netlist.port_nets.get(name) {
                let w = self.netlist.nets[id.0 as usize].width;
                self.net_vals[id.0 as usize] = val.resize_zero(w);
            }
        }

        fn get_net(&self, id: NetId) -> &LogicVec {
            &self.net_vals[id.0 as usize]
        }

        fn get_port(&self, name: &str) -> LogicVec {
            let id = self.netlist.port_nets[name];
            self.net_vals[id.0 as usize].clone()
        }

        /// Propagate combinational logic to fixed point (handles multi-driver tri-state nets).
        fn eval_comb(&mut self) {
            for _iter in 0..64 {
                let mut changed = false;
                let mut drivers: BTreeMap<NetId, Vec<LogicVec>> = BTreeMap::new();

                for cell in &self.netlist.cells {
                    match &cell.kind {
                        CellKind::Const(v) => {
                            if let Some(&y) = cell.outputs.get("y") {
                                drivers.entry(y).or_default().push(v.clone());
                            }
                        }
                        CellKind::Buf => {
                            let a = self.get_net(cell.inputs["a"]).clone();
                            let y = cell.outputs["y"];
                            let w = self.netlist.nets[y.0 as usize].width;
                            drivers.entry(y).or_default().push(a.resize_zero(w));
                        }
                        CellKind::Not => {
                            let a = self.get_net(cell.inputs["a"]).bit_not();
                            let y = cell.outputs["y"];
                            let w = self.netlist.nets[y.0 as usize].width;
                            drivers.entry(y).or_default().push(a.resize_zero(w));
                        }
                        CellKind::And => {
                            let r = self
                                .get_net(cell.inputs["a"])
                                .bit_and(self.get_net(cell.inputs["b"]));
                            drivers.entry(cell.outputs["y"]).or_default().push(r);
                        }
                        CellKind::Nand => {
                            let r = self
                                .get_net(cell.inputs["a"])
                                .bit_and(self.get_net(cell.inputs["b"]))
                                .bit_not();
                            drivers.entry(cell.outputs["y"]).or_default().push(r);
                        }
                        CellKind::Or => {
                            let r = self
                                .get_net(cell.inputs["a"])
                                .bit_or(self.get_net(cell.inputs["b"]));
                            drivers.entry(cell.outputs["y"]).or_default().push(r);
                        }
                        CellKind::Nor => {
                            let r = self
                                .get_net(cell.inputs["a"])
                                .bit_or(self.get_net(cell.inputs["b"]))
                                .bit_not();
                            drivers.entry(cell.outputs["y"]).or_default().push(r);
                        }
                        CellKind::Xor => {
                            let r = self
                                .get_net(cell.inputs["a"])
                                .bit_xor(self.get_net(cell.inputs["b"]));
                            drivers.entry(cell.outputs["y"]).or_default().push(r);
                        }
                        CellKind::Xnor => {
                            let r = self
                                .get_net(cell.inputs["a"])
                                .bit_xor(self.get_net(cell.inputs["b"]))
                                .bit_not();
                            drivers.entry(cell.outputs["y"]).or_default().push(r);
                        }
                        CellKind::Mux { select_bits: 1 } => {
                            let sel = self.get_net(cell.inputs["sel"]).get(0);
                            let d0 = self.get_net(cell.inputs["d0"]).clone();
                            let d1 = self.get_net(cell.inputs["d1"]).clone();
                            let y = cell.outputs["y"];
                            let w = self.netlist.nets[y.0 as usize].width;
                            let r = match sel {
                                LogicBit::Zero => d0.resize_zero(w),
                                LogicBit::One => d1.resize_zero(w),
                                _ => LogicVec::unknown(w),
                            };
                            drivers.entry(y).or_default().push(r);
                        }
                        CellKind::TriBuf => {
                            let en = self.get_net(cell.inputs["en"]).get(0);
                            let a = self.get_net(cell.inputs["a"]).clone();
                            let y = cell.outputs["y"];
                            let w = self.netlist.nets[y.0 as usize].width;
                            let r = match en {
                                LogicBit::One => a.resize_zero(w),
                                LogicBit::Zero => LogicVec::high_z(w),
                                _ => LogicVec::unknown(w),
                            };
                            drivers.entry(y).or_default().push(r);
                        }
                        CellKind::Split { ranges } => {
                            let a = self.get_net(cell.inputs["a"]).clone();
                            for (i, &(msb, lsb)) in ranges.iter().enumerate() {
                                if let Some(&y) = cell.outputs.get(&format!("y{i}")) {
                                    drivers.entry(y).or_default().push(a.slice(msb, lsb));
                                }
                            }
                        }
                        CellKind::Concat => {
                            let refs: Vec<&LogicVec> = cell
                                .inputs
                                .values()
                                .map(|id| self.get_net(*id))
                                .collect();
                            let r = LogicVec::concat(&refs);
                            drivers.entry(cell.outputs["y"]).or_default().push(r);
                        }
                        CellKind::Add => {
                            let r = self
                                .get_net(cell.inputs["a"])
                                .wrapping_add(self.get_net(cell.inputs["b"]));
                            drivers.entry(cell.outputs["y"]).or_default().push(r);
                        }
                        CellKind::Sub => {
                            let r = self
                                .get_net(cell.inputs["a"])
                                .wrapping_sub(self.get_net(cell.inputs["b"]));
                            drivers.entry(cell.outputs["y"]).or_default().push(r);
                        }
                        CellKind::Eq => {
                            let eq = self.get_net(cell.inputs["a"]) == self.get_net(cell.inputs["b"]);
                            drivers
                                .entry(cell.outputs["y"])
                                .or_default()
                                .push(LogicVec::from_bit(LogicBit::from_bool(eq)));
                        }
                        CellKind::Ltu => {
                            let lt = self.get_net(cell.inputs["a"]).to_u64()
                                < self.get_net(cell.inputs["b"]).to_u64();
                            drivers
                                .entry(cell.outputs["y"])
                                .or_default()
                                .push(LogicVec::from_bit(LogicBit::from_bool(lt)));
                        }
                        CellKind::Dff {
                            async_reset,
                            reset_value,
                        } => {
                            let mut q = self
                                .dff_state
                                .get(&cell.id.0)
                                .cloned()
                                .unwrap_or_else(|| reset_value.clone());
                            if *async_reset
                                && let Some(&rst_id) = cell.inputs.get("rst")
                                && self.get_net(rst_id).get(0) == LogicBit::One
                            {
                                q = reset_value.clone();
                            }
                            if let Some(&q_net) = cell.outputs.get("q") {
                                drivers.entry(q_net).or_default().push(q);
                            }
                        }
                        _ => {}
                    }
                }

                for (net_id, vals) in drivers {
                    let resolved = vals
                        .into_iter()
                        .reduce(|acc, v| acc.resolve_wired(&v))
                        .unwrap();
                    if self.net_vals[net_id.0 as usize] != resolved {
                        self.net_vals[net_id.0 as usize] = resolved;
                        changed = true;
                    }
                }
                if !changed {
                    break;
                }
            }
        }

        /// Execute one rising clock edge on all `Dff` cells and re-evaluate combinational logic.
        fn tick(&mut self) {
            self.eval_comb();
            let mut next_states = Vec::new();
            for cell in &self.netlist.cells {
                if let CellKind::Dff {
                    async_reset,
                    reset_value,
                } = &cell.kind
                {
                    let reset_active = *async_reset
                        && cell
                            .inputs
                            .get("rst")
                            .map(|id| self.get_net(*id).get(0) == LogicBit::One)
                            .unwrap_or(false);
                    let next_q = if reset_active {
                        reset_value.clone()
                    } else {
                        let d = self.get_net(cell.inputs["d"]).clone();
                        d.resize_zero(cell.width)
                    };
                    next_states.push((cell.id.0, next_q));
                }
            }
            for (cid, q) in next_states {
                self.dff_state.insert(cid, q);
            }
            self.eval_comb();
        }
    }

    // -------------------------------------------------------------------------
    // 1. Lexer & Parser tests (ANSI, non-ANSI, literals, operators, friendly errors)
    // -------------------------------------------------------------------------

    #[test]
    fn lex_and_parse_sized_literals_and_ansi_non_ansi_modules() {
        let src = r#"
            `timescale 1ns/1ps
            // Non-ANSI module with sized hex/bin/z/x literals and params
            module demo_non_ansi #(parameter W = 8) (a, b, sel, y);
                input  [W-1:0] a, b;
                input  sel;
                output [W-1:0] y;
                localparam [7:0] MASK = 8'hF0;
                wire [3:0] nib = 4'b1010;
                wire hi_z = 1'bz;
                wire unk  = 1'bx;
                assign y = sel ? ((a & MASK) | {4'b0000, nib}) : b;
            endmodule
        "#;
        let parsed = parse_verilog(src);
        assert!(
            parsed.diagnostics.iter().all(|d| !d.is_error()),
            "Unexpected errors: {:?}",
            parsed.diagnostics
        );
        assert_eq!(parsed.file.modules.len(), 1);
        let m = &parsed.file.modules[0];
        assert_eq!(m.name, "demo_non_ansi");
        assert!(!m.is_ansi);
        assert_eq!(m.ports.len(), 4);
        assert_eq!(m.params.len(), 1);
    }

    #[test]
    fn syntax_errors_produce_friendly_educational_diagnostics_with_spans() {
        let broken = r#"
            module bad_mod (input a, output y)
                assign y = a & ;
            endmodule
        "#;
        let parsed = parse_verilog(broken);
        let errors: Vec<_> = parsed.diagnostics.iter().filter(|d| d.is_error()).collect();
        assert!(!errors.is_empty());
        assert!(errors.iter().all(|e| e.span.is_some()));
        assert!(errors.iter().all(|e| e.hint.is_some()));
    }

    // -------------------------------------------------------------------------
    // 2. Gate primitives, ripple-carry adder/subtractor, comparators, ALU synthesis
    // -------------------------------------------------------------------------

    #[test]
    fn synthesize_structural_gates_and_submodules() {
        let src = r#"
            module half_adder (
                input  wire a,
                input  wire b,
                output wire sum,
                output wire carry
            );
                xor u_xor (sum, a, b);
                and u_and (carry, a, b);
            endmodule

            module full_adder (
                input  wire a,
                input  wire b,
                input  wire cin,
                output wire sum,
                output wire cout
            );
                wire s1, c1, c2;
                half_adder ha1 (.a(a), .b(b), .sum(s1), .carry(c1));
                half_adder ha2 (.a(s1), .b(cin), .sum(sum), .carry(c2));
                or u_or (cout, c1, c2);
            endmodule
        "#;
        let res = synthesize_verilog("full_adder", src);
        assert!(
            res.diagnostics.iter().all(|d| !d.is_error()),
            "Errors: {:?}",
            res.diagnostics
        );
        let nl = res.netlist.expect("netlist");
        let mut ev = TestEval::new(nl);
        for a in 0..=1u64 {
            for b in 0..=1u64 {
                for cin in 0..=1u64 {
                    ev.set_input("a", LogicVec::from_u64(a, 1));
                    ev.set_input("b", LogicVec::from_u64(b, 1));
                    ev.set_input("cin", LogicVec::from_u64(cin, 1));
                    ev.eval_comb();
                    let expected = a + b + cin;
                    assert_eq!(ev.get_port("sum").to_u64(), Some(expected & 1));
                    assert_eq!(ev.get_port("cout").to_u64(), Some((expected >> 1) & 1));
                }
            }
        }
    }

    #[test]
    fn synthesize_ripple_carry_adder_subtractor_and_comparators() {
        let src = r#"
            module arith4 (
                input  wire [3:0] a,
                input  wire [3:0] b,
                output wire [3:0] sum,
                output wire       cout,
                output wire [3:0] diff,
                output wire       eq,
                output wire       lt
            );
                assign {cout, sum} = a + b;
                assign diff = a - b;
                assign eq   = (a == b);
                assign lt   = (a < b);
            endmodule
        "#;
        let res = synthesize_verilog("arith4", src);
        assert!(
            res.diagnostics.iter().all(|d| !d.is_error()),
            "Errors: {:?}",
            res.diagnostics
        );
        let nl = res.netlist.expect("netlist");
        // Confirm gate-level ripple-carry lowering produced actual XOR/AND/OR gates
        assert!(nl.cells.iter().any(|c| c.kind == CellKind::Xor));
        assert!(nl.cells.iter().any(|c| c.kind == CellKind::And));
        assert!(res.metrics.unwrap().gate_count > 20);

        let mut ev = TestEval::new(nl);
        for a in 0..16u64 {
            for b in 0..16u64 {
                ev.set_input("a", LogicVec::from_u64(a, 4));
                ev.set_input("b", LogicVec::from_u64(b, 4));
                ev.eval_comb();
                assert_eq!(ev.get_port("sum").to_u64(), Some((a + b) & 0xF));
                assert_eq!(ev.get_port("cout").to_u64(), Some((a + b) >> 4));
                assert_eq!(ev.get_port("diff").to_u64(), Some(a.wrapping_sub(b) & 0xF));
                assert_eq!(ev.get_port("eq").to_u64(), Some(u64::from(a == b)));
                assert_eq!(ev.get_port("lt").to_u64(), Some(u64::from(a < b)));
            }
        }
    }

    #[test]
    fn synthesize_8bit_alu_with_case_and_shifts() {
        let src = r#"
            module alu8 (
                input  logic [7:0] a,
                input  logic [7:0] b,
                input  logic [2:0] op,
                output logic [7:0] y,
                output logic       zero
            );
                always_comb begin
                    case (op)
                        3'd0: y = a + b;
                        3'd1: y = a - b;
                        3'd2: y = a & b;
                        3'd3: y = a | b;
                        3'd4: y = a ^ b;
                        3'd5: y = a << 2;
                        3'd6: y = a >> 1;
                        default: y = ~a;
                    endcase
                end
                assign zero = (y == 8'h00);
            endmodule
        "#;
        let res = synthesize_verilog("alu8", src);
        assert!(
            res.diagnostics.is_empty(),
            "Expected 0 diagnostics (no latches or lint warnings): {:?}",
            res.diagnostics
        );
        let nl = res.netlist.expect("netlist");
        let mut ev = TestEval::new(nl);
        let cases: [(u64, u64, u64, u64); 8] = [
            (0x12, 0x34, 0, 0x46),
            (0x50, 0x50, 1, 0x00),
            (0xF0, 0x3C, 2, 0x30),
            (0xA0, 0x05, 3, 0xA5),
            (0xFF, 0x0F, 4, 0xF0),
            (0x03, 0x00, 5, 0x0C),
            (0x84, 0x00, 6, 0x42),
            (0x55, 0x00, 7, 0xAA),
        ];
        for (a, b, op, expected) in cases {
            ev.set_input("a", LogicVec::from_u64(a, 8));
            ev.set_input("b", LogicVec::from_u64(b, 8));
            ev.set_input("op", LogicVec::from_u64(op, 3));
            ev.eval_comb();
            assert_eq!(ev.get_port("y").to_u64(), Some(expected), "op={op}");
            assert_eq!(
                ev.get_port("zero").to_u64(),
                Some(u64::from(expected == 0)),
                "zero flag op={op}"
            );
        }
    }

    #[test]
    fn synthesize_tristate_bus_from_high_z_ternary() {
        let src = r#"
            module tri_bus (
                input  wire [3:0] a,
                input  wire [3:0] b,
                input  wire       en_a,
                input  wire       en_b,
                output wire [3:0] bus
            );
                assign bus = en_a ? a : 4'bz;
                assign bus = en_b ? b : 4'bz;
            endmodule
        "#;
        let res = synthesize_verilog("tri_bus", src);
        assert!(
            res.diagnostics.iter().all(|d| !d.is_error()),
            "Errors: {:?}",
            res.diagnostics
        );
        // Tri-state multi-driver should NOT trigger HDL-W007!
        assert!(
            !res.diagnostics.iter().any(|d| d.code == "HDL-W007"),
            "Unexpected multi-driver warning on tri-state bus: {:?}",
            res.diagnostics
        );
        let nl = res.netlist.expect("netlist");
        assert_eq!(
            nl.cells.iter().filter(|c| c.kind == CellKind::TriBuf).count(),
            2
        );

        let mut ev = TestEval::new(nl);
        ev.set_input("a", LogicVec::from_u64(0xA, 4));
        ev.set_input("b", LogicVec::from_u64(0x5, 4));

        // Both disabled -> high-Z
        ev.set_input("en_a", LogicVec::from_u64(0, 1));
        ev.set_input("en_b", LogicVec::from_u64(0, 1));
        ev.eval_comb();
        assert_eq!(ev.get_port("bus"), LogicVec::high_z(4));

        // Drive A
        ev.set_input("en_a", LogicVec::from_u64(1, 1));
        ev.eval_comb();
        assert_eq!(ev.get_port("bus").to_u64(), Some(0xA));

        // Drive B
        ev.set_input("en_a", LogicVec::from_u64(0, 1));
        ev.set_input("en_b", LogicVec::from_u64(1, 1));
        ev.eval_comb();
        assert_eq!(ev.get_port("bus").to_u64(), Some(0x5));

        // Contention (both enabled with conflicting values) -> X!
        ev.set_input("en_a", LogicVec::from_u64(1, 1));
        ev.eval_comb();
        assert!(ev.get_port("bus").has_unknown());
    }

    // -------------------------------------------------------------------------
    // 3. Sequential synthesis: DFF, 4-bit counter with async reset, and 3-state FSM
    // -------------------------------------------------------------------------

    #[test]
    fn synthesize_dff_counter_with_async_negedge_reset() {
        let src = r#"
            module counter4 (
                input  wire       clk,
                input  wire       rst_n,
                input  wire       en,
                output reg  [3:0] count
            );
                always @(posedge clk or negedge rst_n) begin
                    if (!rst_n)
                        count <= 4'd0;
                    else if (en)
                        count <= count + 4'd1;
                end
            endmodule
        "#;
        let res = synthesize_verilog("counter4", src);
        assert!(
            res.diagnostics.is_empty(),
            "Diagnostics: {:?}",
            res.diagnostics
        );
        let nl = res.netlist.expect("netlist");
        let metrics = res.metrics.expect("metrics");
        assert_eq!(metrics.flip_flops, 4);
        assert!(nl.cells.iter().any(|c| matches!(
            c.kind,
            CellKind::Dff {
                async_reset: true,
                ..
            }
        )));

        let mut ev = TestEval::new(nl);
        // Assert reset (rst_n = 0)
        ev.set_input("rst_n", LogicVec::from_u64(0, 1));
        ev.set_input("en", LogicVec::from_u64(1, 1));
        ev.tick();
        assert_eq!(ev.get_port("count").to_u64(), Some(0));

        // Release reset and count up 1, 2, 3
        ev.set_input("rst_n", LogicVec::from_u64(1, 1));
        ev.tick();
        assert_eq!(ev.get_port("count").to_u64(), Some(1));
        ev.tick();
        assert_eq!(ev.get_port("count").to_u64(), Some(2));
        ev.tick();
        assert_eq!(ev.get_port("count").to_u64(), Some(3));

        // Disable enable -> hold at 3
        ev.set_input("en", LogicVec::from_u64(0, 1));
        ev.tick();
        assert_eq!(ev.get_port("count").to_u64(), Some(3));

        // Async reset clears back to 0 immediately
        ev.set_input("rst_n", LogicVec::from_u64(0, 1));
        ev.eval_comb();
        assert_eq!(ev.get_port("count").to_u64(), Some(0));
    }

    #[test]
    fn synthesize_two_always_fsm_moore_machine() {
        let src = r#"
            module traffic_fsm (
                input  logic       clk,
                input  logic       rst,
                input  logic       go,
                output logic [1:0] light
            );
                localparam [1:0] RED    = 2'd0;
                localparam [1:0] GREEN  = 2'd1;
                localparam [1:0] YELLOW = 2'd2;

                logic [1:0] state, next_state;

                always_ff @(posedge clk or posedge rst) begin
                    if (rst)
                        state <= RED;
                    else
                        state <= next_state;
                end

                always_comb begin
                    case (state)
                        RED:    next_state = go ? GREEN : RED;
                        GREEN:  next_state = YELLOW;
                        YELLOW: next_state = RED;
                        default: next_state = RED;
                    endcase
                end

                assign light = state;
            endmodule
        "#;
        let res = synthesize_verilog("traffic_fsm", src);
        assert!(
            res.diagnostics.is_empty(),
            "Diagnostics: {:?}",
            res.diagnostics
        );
        let nl = res.netlist.expect("netlist");
        let mut ev = TestEval::new(nl);

        ev.set_input("rst", LogicVec::from_u64(1, 1));
        ev.set_input("go", LogicVec::from_u64(0, 1));
        ev.tick();
        assert_eq!(ev.get_port("light").to_u64(), Some(0)); // RED

        ev.set_input("rst", LogicVec::from_u64(0, 1));
        ev.tick();
        assert_eq!(ev.get_port("light").to_u64(), Some(0)); // still RED (go=0)

        ev.set_input("go", LogicVec::from_u64(1, 1));
        ev.tick();
        assert_eq!(ev.get_port("light").to_u64(), Some(1)); // GREEN
        ev.tick();
        assert_eq!(ev.get_port("light").to_u64(), Some(2)); // YELLOW
        ev.tick();
        assert_eq!(ev.get_port("light").to_u64(), Some(0)); // RED
    }

    // -------------------------------------------------------------------------
    // 4. Static hardware linter diagnostics (latch, blocking/non-blocking, width, multi-driver)
    // -------------------------------------------------------------------------

    #[test]
    fn linter_detects_inferred_latch_and_assignment_hazards() {
        let src = r#"
            module lint_hazards (
                input  logic       clk,
                input  logic       sel,
                input  logic [7:0] wide_in,
                input  logic       unused_in,
                output logic [3:0] out_latch,
                output logic [3:0] out_seq,
                output logic       undriven_out
            );
                logic conflict;
                assign conflict = sel;
                assign conflict = ~sel;

                always_comb begin
                    if (sel)
                        out_latch <= wide_in;
                end

                always_ff @(posedge clk) begin
                    out_seq = 4'b0001;
                end
            endmodule
        "#;
        let res = synthesize_verilog("lint_hazards", src);
        let codes: Vec<&str> = res.diagnostics.iter().map(|d| d.code.as_str()).collect();
        assert!(codes.contains(&"HDL-W001"), "Missing latch warning: {codes:?}");
        assert!(codes.contains(&"HDL-W002"), "Missing blocking-in-seq warning: {codes:?}");
        assert!(codes.contains(&"HDL-W003"), "Missing non-blocking-in-comb warning: {codes:?}");
        assert!(codes.contains(&"HDL-W004"), "Missing width mismatch warning: {codes:?}");
        assert!(codes.contains(&"HDL-W005"), "Missing undriven signal warning: {codes:?}");
        assert!(codes.contains(&"HDL-W006"), "Missing unused input warning: {codes:?}");
        assert!(codes.contains(&"HDL-W007"), "Missing multi-driver warning: {codes:?}");
    }

    #[test]
    fn deterministic_structural_hash_ignores_comments_and_whitespace() {
        let v1 = r#"
            module xor2(input a, input b, output y);
                assign y = a ^ b;
            endmodule
        "#;
        let v2 = r#"
            // Different comments and formatting
            module xor2 (
                input  wire a,
                input  wire b,
                output wire y
            );
                /* compute XOR */
                assign y = a ^ b;
            endmodule
        "#;
        let h1 = synthesize_verilog("xor2", v1).hash.unwrap();
        let h2 = synthesize_verilog("xor2", v2).hash.unwrap();
        assert_eq!(h1, h2);
    }

    // -------------------------------------------------------------------------
    // 5. Schematic -> Verilog -> Netlist round-trip
    // -------------------------------------------------------------------------

    #[test]
    fn schematic_to_verilog_to_netlist_round_trip() {
        // Build a SchematicGraph implementing NOT-from-NAND: y = ~(a & a)
        let mut graph = SchematicGraph::new("not_from_nand");
        let in_a = graph.add_node(
            "A",
            SchematicNodeKind::InputPort {
                name: "a".into(),
                width: 1,
                key: None,
            },
            Vec2::new(0.0, 0.0),
            Vec2::new(48.0, 32.0),
            vec![PinLayout {
                name: "out".into(),
                dir: PortDir::Output,
                width: 1,
                offset: Vec2::new(48.0, 16.0),
            }],
        );
        let nand = graph.add_node(
            "U1",
            SchematicNodeKind::Primitive(CellKind::Nand),
            Vec2::new(100.0, 0.0),
            Vec2::new(80.0, 48.0),
            vec![
                PinLayout {
                    name: "a".into(),
                    dir: PortDir::Input,
                    width: 1,
                    offset: Vec2::new(0.0, 12.0),
                },
                PinLayout {
                    name: "b".into(),
                    dir: PortDir::Input,
                    width: 1,
                    offset: Vec2::new(0.0, 36.0),
                },
                PinLayout {
                    name: "y".into(),
                    dir: PortDir::Output,
                    width: 1,
                    offset: Vec2::new(80.0, 24.0),
                },
            ],
        );
        let out_y = graph.add_node(
            "Y",
            SchematicNodeKind::OutputPort {
                name: "y".into(),
                width: 1,
            },
            Vec2::new(220.0, 0.0),
            Vec2::new(48.0, 32.0),
            vec![PinLayout {
                name: "in".into(),
                dir: PortDir::Input,
                width: 1,
                offset: Vec2::new(0.0, 16.0),
            }],
        );
        graph.add_wire(PinId { node: in_a, index: 0 }, PinId { node: nand, index: 0 }, 1, vec![]);
        graph.add_wire(PinId { node: in_a, index: 0 }, PinId { node: nand, index: 1 }, 1, vec![]);
        graph.add_wire(PinId { node: nand, index: 2 }, PinId { node: out_y, index: 0 }, 1, vec![]);

        let emitted = emit_verilog_from_schematic(&graph);
        assert!(emitted.contains("module not_from_nand"));
        assert!(emitted.contains("assign y = ~(a & a);"));

        let res = synthesize_verilog("not_from_nand", &emitted);
        assert!(
            res.diagnostics.iter().all(|d| !d.is_error()),
            "Round-trip errors: {:?}\nVerilog:\n{emitted}",
            res.diagnostics
        );
        let nl = res.netlist.expect("round-trip netlist");
        let mut ev = TestEval::new(nl);
        for a in 0..=1u64 {
            ev.set_input("a", LogicVec::from_u64(a, 1));
            ev.eval_comb();
            assert_eq!(ev.get_port("y").to_u64(), Some(1 - a));
        }
    }

    // -------------------------------------------------------------------------
    // 6. Tiny Tapeout IHP 130nm exporter tests
    // -------------------------------------------------------------------------

    #[test]
    fn tiny_tapeout_export_bundle_parses_cleanly_and_sanitizes_metadata() {
        let src = r#"
            module blinker (
                input  wire       clk,
                input  wire       rst_n,
                input  wire [3:0] sw,
                output reg  [3:0] led
            );
                always @(posedge clk or negedge rst_n) begin
                    if (!rst_n)
                        led <= 4'b0000;
                    else
                        led <= sw ^ 4'b1010;
                end
            endmodule
        "#;
        let nl = synthesize_verilog("blinker", src).netlist.unwrap();
        let cfg = TinyTapeoutConfig {
            author: "builder user@example.com /Users/secret".into(),
            title: "BitLevel Blinker".into(),
            ..Default::default()
        };
        let bundle = export_tiny_tapeout_bundle(&nl, &cfg);

        assert_eq!(bundle.verilog_filename, "tt_um_bitlevel_asic.v");
        assert_eq!(bundle.testbench_filename, "test.py");
        assert_eq!(bundle.info_yaml_filename, "info.yaml");
        assert!(bundle.metrics.fits_budget());
        assert!(bundle.verilog_source.contains("module tt_um_bitlevel_asic"));
        assert!(bundle.verilog_source.contains("input  wire [7:0] ui_in"));
        assert!(bundle.verilog_source.contains("output wire [7:0] uo_out"));
        assert!(bundle.verilog_source.contains("output wire [7:0] uio_oe"));
        assert!(bundle.testbench_source.contains("@cocotb.test()"));
        assert!(bundle.info_yaml_source.contains("yaml_version: 6"));
        // Verify strict PII sanitization in info.yaml
        assert!(!bundle.info_yaml_source.contains('@'));
        assert!(!bundle.info_yaml_source.contains("/Users/"));

        // Verify the exported Verilog parses back cleanly with our own parser!
        let reparsed = parse_verilog(&bundle.verilog_source);
        assert!(
            reparsed.diagnostics.iter().all(|d| !d.is_error()),
            "Exported TT Verilog had parse errors: {:?}\n{}",
            reparsed.diagnostics,
            bundle.verilog_source
        );
        assert_eq!(reparsed.file.modules.len(), 2);
    }

    // -------------------------------------------------------------------------
    // 7. Mutation-testing fault injector tests
    // -------------------------------------------------------------------------

    #[test]
    fn mutation_injector_scores_exhaustive_vs_weak_testbenches() {
        let src = r#"
            module mux_and (
                input  wire a,
                input  wire b,
                input  wire sel,
                output wire y
            );
                wire ab = a & b;
                assign y = sel ? ab : (a | b);
            endmodule
        "#;
        let nl = synthesize_verilog("mux_and", src).netlist.unwrap();
        let cfg = MutationConfig::default();
        let mutants = generate_mutants(&nl, &cfg);

        // Verify all 4 fault families were generated
        assert!(mutants.iter().any(|m| matches!(m.fault, FaultKind::StuckAt0 { .. })));
        assert!(mutants.iter().any(|m| matches!(m.fault, FaultKind::StuckAt1 { .. })));
        assert!(mutants.iter().any(|m| matches!(m.fault, FaultKind::InvertedGate { .. })));
        assert!(mutants.iter().any(|m| matches!(m.fault, FaultKind::SwappedBranch { .. })));

        // Exhaustive 8-vector truth-table testbench kills 100% of mutants
        let full_report = evaluate_mutants(&nl, &cfg, |candidate| {
            let mut ev = TestEval::new(candidate.clone());
            for a in 0..=1u64 {
                for b in 0..=1u64 {
                    for sel in 0..=1u64 {
                        ev.set_input("a", LogicVec::from_u64(a, 1));
                        ev.set_input("b", LogicVec::from_u64(b, 1));
                        ev.set_input("sel", LogicVec::from_u64(sel, 1));
                        ev.eval_comb();
                        let exp = if sel == 1 { a & b } else { a | b };
                        if ev.get_port("y").to_u64() != Some(exp) {
                            return false;
                        }
                    }
                }
            }
            true
        });
        assert!(full_report.golden_passed);
        assert_eq!(full_report.survived, 0);
        assert_eq!(full_report.score_percent, 100.0);

        // Weak 1-vector testbench (only tests a=0, b=0, sel=0 -> y=0) lets faults survive!
        let weak_report = evaluate_mutants(&nl, &cfg, |candidate| {
            let mut ev = TestEval::new(candidate.clone());
            ev.set_input("a", LogicVec::from_u64(0, 1));
            ev.set_input("b", LogicVec::from_u64(0, 1));
            ev.set_input("sel", LogicVec::from_u64(0, 1));
            ev.eval_comb();
            ev.get_port("y").to_u64() == Some(0)
        });
        assert!(weak_report.golden_passed);
        assert!(weak_report.survived > 0);
        assert!(weak_report.score_percent < 100.0);
    }

    #[test]
    fn synthesize_unary_reductions_replication_part_select_and_barrel_shifter() {
        let src = r#"
            module bitops (
                input  wire [7:0] a,
                input  wire [2:0] sh,
                output wire [7:0] shl_out,
                output wire [7:0] shr_out,
                output wire [3:0] hi_nib,
                output wire [3:0] rep_lo,
                output wire       red_and,
                output wire       red_or,
                output wire       red_xor,
                output wire       dyn_bit
            );
                assign shl_out = a << sh;
                assign shr_out = a >> sh;
                assign hi_nib  = a[7:4];
                assign rep_lo  = {4{a[0]}};
                assign red_and = &a;
                assign red_or  = |a;
                assign red_xor = ^a;
                assign dyn_bit = a[sh];
            endmodule
        "#;
        let res = synthesize_verilog("bitops", src);
        assert!(
            res.diagnostics.is_empty(),
            "Diagnostics: {:?}",
            res.diagnostics
        );
        let mut ev = TestEval::new(res.netlist.unwrap());
        for &(a, sh) in &[(0xA5u64, 0u64), (0xA5, 2), (0xA5, 5), (0xFF, 3), (0x00, 1)] {
            ev.set_input("a", LogicVec::from_u64(a, 8));
            ev.set_input("sh", LogicVec::from_u64(sh, 3));
            ev.eval_comb();
            assert_eq!(ev.get_port("shl_out").to_u64(), Some((a << sh) & 0xFF));
            assert_eq!(ev.get_port("shr_out").to_u64(), Some((a >> sh) & 0xFF));
            assert_eq!(ev.get_port("hi_nib").to_u64(), Some((a >> 4) & 0xF));
            assert_eq!(
                ev.get_port("rep_lo").to_u64(),
                Some(if (a & 1) == 1 { 0xF } else { 0x0 })
            );
            assert_eq!(ev.get_port("red_and").to_u64(), Some(u64::from(a == 0xFF)));
            assert_eq!(ev.get_port("red_or").to_u64(), Some(u64::from(a != 0)));
            assert_eq!(
                ev.get_port("red_xor").to_u64(),
                Some((a.count_ones() & 1) as u64)
            );
            assert_eq!(ev.get_port("dyn_bit").to_u64(), Some((a >> sh) & 1));
        }
    }

    #[test]
    fn synthesize_for_loop_bit_reversal_and_n_input_gates() {
        let src = r#"
            module rev_and_gates (
                input  wire [3:0] a,
                output reg  [3:0] rev,
                output wire       all_ones,
                output wire       any_zero
            );
                integer i;
                always @(*) begin
                    rev = 4'b0000;
                    for (i = 0; i < 4; i = i + 1) begin
                        rev[i] = a[3 - i];
                    end
                end
                and  u_and4  (all_ones, a[0], a[1], a[2], a[3]);
                nand u_nand4 (any_zero, a[0], a[1], a[2], a[3]);
            endmodule
        "#;
        let res = synthesize_verilog("rev_and_gates", src);
        assert!(
            res.diagnostics.iter().all(|d| !d.is_error()),
            "Errors: {:?}",
            res.diagnostics
        );
        let mut ev = TestEval::new(res.netlist.unwrap());
        for a in 0..16u64 {
            ev.set_input("a", LogicVec::from_u64(a, 4));
            ev.eval_comb();
            let exp_rev = ((a & 1) << 3) | ((a & 2) << 1) | ((a & 4) >> 1) | ((a & 8) >> 3);
            assert_eq!(ev.get_port("rev").to_u64(), Some(exp_rev));
            assert_eq!(ev.get_port("all_ones").to_u64(), Some(u64::from(a == 0xF)));
            assert_eq!(ev.get_port("any_zero").to_u64(), Some(u64::from(a != 0xF)));
        }
    }

    #[test]
    fn synthesize_parameterized_submodule_and_positional_ports() {
        let src = r#"
            module adder #(parameter W = 4) (
                input  wire [W-1:0] a,
                input  wire [W-1:0] b,
                output wire [W-1:0] y
            );
                assign y = a + b;
            endmodule

            module top_add8 (
                input  wire [7:0] x,
                input  wire [7:0] z,
                output wire [7:0] sum
            );
                adder #(.W(8)) u_add (x, z, sum);
            endmodule
        "#;
        let res = synthesize_verilog("top_add8", src);
        assert!(
            res.diagnostics.iter().all(|d| !d.is_error()),
            "Errors: {:?}",
            res.diagnostics
        );
        let mut ev = TestEval::new(res.netlist.unwrap());
        ev.set_input("x", LogicVec::from_u64(0x7F, 8));
        ev.set_input("z", LogicVec::from_u64(0x22, 8));
        ev.eval_comb();
        assert_eq!(ev.get_port("sum").to_u64(), Some(0xA1));
    }

    #[test]
    fn linter_avoids_false_positive_latches_with_default_preassignment_or_full_case() {
        let src = r#"
            module no_latch (
                input  logic       en,
                input  logic [1:0] sel,
                input  logic [3:0] d,
                output logic [3:0] y1,
                output logic [3:0] y2
            );
                always_comb begin
                    y1 = 4'd0;
                    if (en)
                        y1 = d;
                end

                always_comb begin
                    case (sel)
                        2'd0: y2 = 4'd1;
                        2'd1: y2 = 4'd2;
                        2'd2: y2 = 4'd4;
                        2'd3: y2 = 4'd8;
                    endcase
                end
            endmodule
        "#;
        let res = synthesize_verilog("no_latch", src);
        assert!(
            !res.diagnostics.iter().any(|d| d.code == "HDL-W001"),
            "Unexpected false-positive latch warning: {:?}",
            res.diagnostics
        );
    }

    #[test]
    fn sequential_netlist_emit_and_resynthesize_round_trip() {
        let src = r#"
            module counter4 (
                input  wire       clk,
                input  wire       rst,
                output reg  [3:0] q
            );
                always @(posedge clk or posedge rst) begin
                    if (rst)
                        q <= 4'd0;
                    else
                        q <= q + 4'd1;
                end
            endmodule
        "#;
        let nl1 = synthesize_verilog("counter4", src).netlist.unwrap();
        let emitted = emit_verilog_from_netlist(&nl1);
        let res2 = synthesize_verilog("counter4", &emitted);
        assert!(
            res2.diagnostics.iter().all(|d| !d.is_error()),
            "Re-synth errors: {:?}\nEmitted:\n{emitted}",
            res2.diagnostics
        );
        let nl2 = res2.netlist.unwrap();
        let mut ev = TestEval::new(nl2);
        ev.set_input("rst", LogicVec::from_u64(1, 1));
        ev.tick();
        assert_eq!(ev.get_port("q").to_u64(), Some(0));
        ev.set_input("rst", LogicVec::from_u64(0, 1));
        ev.tick();
        assert_eq!(ev.get_port("q").to_u64(), Some(1));
        ev.tick();
        assert_eq!(ev.get_port("q").to_u64(), Some(2));
    }

    #[test]
    fn schematic_tunnels_and_word_level_synth_options() {
        // Test SchematicGraph with named NetTunnels connecting input to output through NOT gate
        let mut g = SchematicGraph::new("tunnel_inv");
        let in_n = g.add_node(
            "IN",
            SchematicNodeKind::InputPort {
                name: "x".into(),
                width: 1,
                key: None,
            },
            Vec2::new(0.0, 0.0),
            Vec2::new(40.0, 24.0),
            vec![PinLayout {
                name: "out".into(),
                dir: PortDir::Output,
                width: 1,
                offset: Vec2::new(40.0, 12.0),
            }],
        );
        let inv_n = g.add_node(
            "U_INV",
            SchematicNodeKind::Primitive(CellKind::Not),
            Vec2::new(100.0, 0.0),
            Vec2::new(48.0, 32.0),
            vec![
                PinLayout {
                    name: "a".into(),
                    dir: PortDir::Input,
                    width: 1,
                    offset: Vec2::new(0.0, 16.0),
                },
                PinLayout {
                    name: "y".into(),
                    dir: PortDir::Output,
                    width: 1,
                    offset: Vec2::new(48.0, 16.0),
                },
            ],
        );
        let out_n = g.add_node(
            "OUT",
            SchematicNodeKind::OutputPort {
                name: "y".into(),
                width: 1,
            },
            Vec2::new(200.0, 0.0),
            Vec2::new(40.0, 24.0),
            vec![PinLayout {
                name: "in".into(),
                dir: PortDir::Input,
                width: 1,
                offset: Vec2::new(0.0, 12.0),
            }],
        );
        g.add_tunnel("sig_a", 1, Vec2::new(50.0, 12.0), Some(PinId { node: in_n, index: 0 }));
        g.add_tunnel("sig_a", 1, Vec2::new(90.0, 16.0), Some(PinId { node: inv_n, index: 0 }));
        g.add_wire(
            PinId { node: inv_n, index: 1 },
            PinId { node: out_n, index: 0 },
            1,
            vec![],
        );

        let emitted = emit_verilog_from_schematic(&g);
        let nl = synthesize_verilog("tunnel_inv", &emitted).netlist.unwrap();
        let mut ev = TestEval::new(nl);
        ev.set_input("x", LogicVec::from_u64(1, 1));
        ev.eval_comb();
        assert_eq!(ev.get_port("y").to_u64(), Some(0));

        // Test word-level arithmetic mode (`lower_arithmetic_to_gates: false`)
        let opts = SynthOptions {
            lower_arithmetic_to_gates: false,
            run_linter: true,
        };
        let add_res = synthesize_verilog_with_options(
            "wadd",
            "module wadd(input [7:0] a, input [7:0] b, output [7:0] s); assign s = a + b; endmodule",
            opts,
        );
        let wnl = add_res.netlist.unwrap();
        assert!(wnl.cells.iter().any(|c| c.kind == CellKind::Add));
    }

    #[test]
    fn word_level_div_synthesizes() {
        let src = "module d(input [31:0] a, input [31:0] b, output [31:0] q, output [31:0] r); assign q = a / b; assign r = a % b; endmodule";
        let opts = SynthOptions { lower_arithmetic_to_gates: false, run_linter: true };
        let nl = synthesize_verilog_with_options("d", src, opts).netlist.unwrap();
        assert_eq!(nl.cells.iter().filter(|c| c.kind == CellKind::DivU).count(), 1);
        assert_eq!(nl.cells.iter().filter(|c| c.kind == CellKind::RemU).count(), 1);
        let res = synthesize_verilog("d", src);
        assert!(res.diagnostics.iter().any(|d| d.code == "HDL-E208"));
        let ssrc = "module d(input signed [31:0] a, input signed [31:0] b, output [31:0] q, output [31:0] r); assign q = a / b; assign r = $signed(a) % $signed(b); endmodule";
        let nl = synthesize_verilog_with_options("d", ssrc, opts).netlist.unwrap();
        assert!(nl.cells.iter().any(|c| c.kind == CellKind::Div));
        assert!(nl.cells.iter().any(|c| c.kind == CellKind::Rem));
    }

    #[test]
    fn signed_comparisons_compare_signed() {
        let src = "module c(input [7:0] a, input [7:0] b, output lt, output ge, output gt, output le, output ult);
            assign lt = $signed(a) < $signed(b);
            assign ge = $signed(a) >= $signed(b);
            assign gt = $signed(a) > $signed(b);
            assign le = $signed(a) <= $signed(b);
            assign ult = a < b;
        endmodule";
        for lower in [false, true] {
            let opts = SynthOptions { lower_arithmetic_to_gates: lower, run_linter: true };
            let nl = synthesize_verilog_with_options("c", src, opts).netlist.unwrap();
            let mut sim = bitlevel_sim::SimEngine::new(nl);
            // -1 vs 1: signed says less, unsigned says greater.
            sim.step(&BTreeMap::from([
                ("a".to_string(), LogicVec::from_u64(0xFF, 8)),
                ("b".to_string(), LogicVec::from_u64(1, 8)),
            ]));
            let got: Vec<_> = ["lt", "ge", "gt", "le", "ult"]
                .map(|p| sim.get_output(p).unwrap().to_u64().unwrap())
                .to_vec();
            assert_eq!(got, [1, 0, 0, 1, 0], "lower_arithmetic_to_gates: {lower}");
        }
    }

    #[test]
    fn lexer_handles_define_macros_and_reports_malformed_tokens_with_spans() {
        let src = r#"
            `define MASK 4'hA
            module m(input [3:0] a, output [3:0] y);
                assign y = a ^ `MASK;
            endmodule
        "#;
        let nl = synthesize_verilog("m", src).netlist.unwrap();
        let mut ev = TestEval::new(nl);
        ev.set_input("a", LogicVec::from_u64(0xF, 4));
        ev.eval_comb();
        assert_eq!(ev.get_port("y").to_u64(), Some(0x5));

        let bad_lex = lex("module a(); /* unterminated comment");
        assert!(bad_lex.diagnostics.iter().any(|d| d.code == "HDL-E001"));
        let bad_lit = lex("8'h");
        assert!(bad_lit.diagnostics.iter().any(|d| d.code == "HDL-E004"));
    }

    #[test]
    fn synthesis_records_accurate_cell_spans_for_gates_mux_adder_dff_and_submodules() {
        let src = "\
module half_add(input a, input b, output s, output c);
    assign s = a ^ b;
    assign c = a & b;
endmodule

module demo(
    input clk,
    input rst,
    input sel,
    input [3:0] a,
    input [3:0] b,
    output [3:0] y,
    output reg [3:0] q,
    output hs,
    output hc
);
    wire [3:0] sum_val;
    assign sum_val = a + b;
    assign y = sel ? sum_val : a;
    half_add u0(.a(a[0]), .b(b[0]), .s(hs), .c(hc));
    always @(posedge clk or posedge rst) begin
        if (rst)
            q <= 4'd0;
        else
            q <= y;
    end
endmodule
";
        let res = synthesize_verilog_with_options(
            "demo",
            src,
            SynthOptions {
                lower_arithmetic_to_gates: false,
                run_linter: false,
            },
        );
        let nl = res.netlist.expect("demo should synthesize");
        assert!(!nl.cells.is_empty());
        // Every cell has a valid 1-based source span
        for cell in &nl.cells {
            let span = res
                .cell_spans
                .get(&cell.id)
                .unwrap_or_else(|| panic!("missing span for cell {} ({:?})", cell.name, cell.kind));
            assert!(span.line >= 1, "cell {} had invalid line 0", cell.name);
        }

        // Line 18: `assign sum_val = a + b;` -> Add cell
        let add_cell = nl
            .cells
            .iter()
            .find(|c| c.kind == CellKind::Add)
            .expect("Add cell");
        assert_eq!(res.cell_spans[&add_cell.id].line, 18);

        // Line 19: `assign y = sel ? sum_val : a;` -> Mux cell
        let mux_cell = nl
            .cells
            .iter()
            .find(|c| matches!(c.kind, CellKind::Mux { .. }))
            .expect("Mux cell");
        assert_eq!(res.cell_spans[&mux_cell.id].line, 19);

        // Line 20: flattened `half_add u0(...)` cells map to instantiation line 20
        let sub_xor = nl
            .cells
            .iter()
            .find(|c| c.name.starts_with("u0_") && c.kind == CellKind::Xor)
            .expect("flattened submodule XOR cell");
        assert_eq!(res.cell_spans[&sub_xor.id].line, 20);

        // Lines 21..26: `always @(posedge clk ...)` -> Dff cell
        let dff_cell = nl
            .cells
            .iter()
            .find(|c| matches!(c.kind, CellKind::Dff { .. }))
            .expect("Dff cell");
        let dff_span = res.cell_spans[&dff_cell.id];
        assert!((21..=26).contains(&dff_span.line), "dff_span={dff_span:?}");
    }

    fn regfile_sim() -> bitlevel_sim::SimEngine {
        let src = "module rf(input clk, input we, input [4:0] rd, input [31:0] wd, input [4:0] rs1, input [4:0] rs2, output [31:0] r1, output [31:0] r2);
            reg [31:0] x [0:31];
            always @(posedge clk) begin if (we && rd != 0) x[rd] <= wd; end
            assign r1 = x[rs1];
            assign r2 = x[rs2];
        endmodule";
        let opts = SynthOptions { lower_arithmetic_to_gates: false, run_linter: true };
        let res = synthesize_verilog_with_options("rf", src, opts);
        assert!(res.diagnostics.iter().all(|d| !d.is_error()), "{:?}", res.diagnostics);
        bitlevel_sim::SimEngine::new(res.netlist.unwrap())
    }

    #[test]
    fn register_file_reads_and_writes() {
        let mut sim = regfile_sim();
        let step = |sim: &mut bitlevel_sim::SimEngine, we, rd, wd, rs1, rs2| {
            let mut m = BTreeMap::new();
            for (k, w, v) in [("we", 1, we), ("rd", 5, rd), ("wd", 32, wd), ("rs1", 5, rs1), ("rs2", 5, rs2)] {
                m.insert(k.to_string(), LogicVec::from_u64(v, w));
            }
            sim.step(&m);
        };
        step(&mut sim, 1, 3, 5, 3, 0);
        step(&mut sim, 1, 0, 7, 3, 0);
        step(&mut sim, 1, 9, 11, 3, 9);
        step(&mut sim, 0, 0, 0, 3, 0);
        assert_eq!(sim.get_output("r1").unwrap().to_u64(), Some(5));
        assert_eq!(sim.get_output("r2").unwrap().to_u64(), Some(0));
        step(&mut sim, 0, 0, 0, 9, 3);
        assert_eq!(sim.get_output("r1").unwrap().to_u64(), Some(11));
        assert_eq!(sim.get_output("r2").unwrap().to_u64(), Some(5));
    }

    #[test]
    fn array_words_are_full_width_to_the_linter() {
        let src = "module a(input clk, input [1:0] i, input [7:0] d, output [7:0] q);
            reg [7:0] m [0:3];
            always @(posedge clk) m[i] <= d;
            assign q = m[i];
        endmodule";
        let res = synthesize_verilog("a", src);
        let w004: Vec<_> = res.diagnostics.iter().filter(|d| d.code == "HDL-W004").collect();
        assert!(w004.is_empty(), "{w004:?}");
    }

    #[test]
    fn array_comb_write_is_rejected() {
        let src = "module a(input [1:0] i, input [7:0] d, output [7:0] q); reg [7:0] m [0:3]; always @(*) m[i] = d; assign q = m[i]; endmodule";
        let res = synthesize_verilog("a", src);
        assert!(res.diagnostics.iter().any(|d| d.code == "HDL-E230"));
    }

    #[test]
    fn array_port_conflict_emits_e231() {
        let src = "module a(input [7:0] m, output [7:0] q); reg [7:0] m [0:3]; assign q = m[0]; endmodule";
        let res = synthesize_verilog("a", src);
        assert!(res.diagnostics.iter().any(|d| d.code == "HDL-E231"), "{:?}", res.diagnostics);
    }

    #[test]
    fn array_descending_range_and_net_names() {
        let src = "module a(input clk, input [1:0] wi, input [1:0] ri, input [7:0] d, output [7:0] q, output [7:0] q_const);
            reg [7:0] m [3:0];
            always @(posedge clk) m[wi] <= d;
            assign q = m[ri];
            assign q_const = m[2];
        endmodule";
        let res = synthesize_verilog("a", src);
        assert!(res.diagnostics.iter().all(|d| !d.is_error()), "{:?}", res.diagnostics);
        let nl = res.netlist.unwrap();
        for k in 0..4 {
            assert!(nl.nets.iter().any(|n| n.name == format!("m[{k}]")), "missing net m[{k}]");
        }
        let mut sim = bitlevel_sim::SimEngine::new(nl);
        let step = |sim: &mut bitlevel_sim::SimEngine, wi, ri, d| {
            let m = BTreeMap::from([
                ("wi".to_string(), LogicVec::from_u64(wi, 2)),
                ("ri".to_string(), LogicVec::from_u64(ri, 2)),
                ("d".to_string(), LogicVec::from_u64(d, 8)),
            ]);
            sim.step(&m);
        };
        step(&mut sim, 2, 2, 0xAB);
        step(&mut sim, 3, 2, 0xCD);
        assert_eq!(sim.get_output("q").unwrap().to_u64(), Some(0xAB));
        assert_eq!(sim.get_output("q_const").unwrap().to_u64(), Some(0xAB));
        step(&mut sim, 0, 3, 0x11);
        assert_eq!(sim.get_output("q").unwrap().to_u64(), Some(0xCD));
    }

    #[test]
    fn array_nonzero_base_and_const_write_and_read() {
        for range in ["[2:5]", "[5:2]"] {
            let src = format!(
                "module a(input clk, input we, input [2:0] wi, input [2:0] ri, input [7:0] d,
                          output [7:0] q, output [7:0] q3, output [7:0] q_oor);
                    reg [7:0] m {range};
                    always @(posedge clk) begin
                        if (we) m[wi] <= d;
                        else m[3] <= d;
                    end
                    assign q = m[ri];
                    assign q3 = m[3];
                    assign q_oor = m[1];
                endmodule"
            );
            let res = synthesize_verilog("a", &src);
            assert!(res.diagnostics.iter().all(|d| !d.is_error()), "{range}: {:?}", res.diagnostics);
            let nl = res.netlist.unwrap();
            for k in 2..=5 {
                assert!(nl.nets.iter().any(|n| n.name == format!("m[{k}]")), "{range}: missing m[{k}]");
            }
            assert!(!nl.nets.iter().any(|n| n.name == "m[0]"), "{range}: unexpected m[0]");
            let mut sim = bitlevel_sim::SimEngine::new(nl);
            let step = |sim: &mut bitlevel_sim::SimEngine, we, wi, ri, d| {
                let m = BTreeMap::from([
                    ("we".to_string(), LogicVec::from_u64(we, 1)),
                    ("wi".to_string(), LogicVec::from_u64(wi, 3)),
                    ("ri".to_string(), LogicVec::from_u64(ri, 3)),
                    ("d".to_string(), LogicVec::from_u64(d, 8)),
                ]);
                sim.step(&m);
            };
            // Const write to m[3] (we=0)
            step(&mut sim, 0, 0, 3, 0x42);
            // Dynamic write to m[5] (we=1)
            step(&mut sim, 1, 5, 3, 0x99);
            assert_eq!(sim.get_output("q").unwrap().to_u64(), Some(0x42), "{range}");
            assert_eq!(sim.get_output("q3").unwrap().to_u64(), Some(0x42), "{range}");
            assert_eq!(sim.get_output("q_oor").unwrap().to_u64(), Some(0), "{range}");
            // Dynamic read at index 5
            step(&mut sim, 1, 2, 5, 0x77);
            assert_eq!(sim.get_output("q").unwrap().to_u64(), Some(0x99), "{range}");
            // Out-of-range dynamic read (index 1 < base 2, and index 6 > 5) -> 0
            step(&mut sim, 1, 2, 1, 0x77);
            assert_eq!(sim.get_output("q").unwrap().to_u64(), Some(0), "{range}");
            step(&mut sim, 1, 2, 6, 0x77);
            assert_eq!(sim.get_output("q").unwrap().to_u64(), Some(0), "{range}");
        }
    }

    #[test]
    fn array_invalid_index_emits_diagnostic() {
        let src_w = "module a(input clk, input [7:0] d, output [7:0] q);
            reg [7:0] m [0:3];
            always @(posedge clk) m[missing_idx] <= d;
            assign q = m[0];
        endmodule";
        let res_w = synthesize_verilog("a", src_w);
        assert!(res_w.diagnostics.iter().any(|d| d.is_error()), "{:?}", res_w.diagnostics);

        let src_r = "module a(output [7:0] q);
            reg [7:0] m [0:3];
            assign q = m[missing_idx];
        endmodule";
        let res_r = synthesize_verilog("a", src_r);
        assert!(res_r.diagnostics.iter().any(|d| d.code == "HDL-E206"), "{:?}", res_r.diagnostics);

        let src_range = "module a(output [7:0] q);
            reg [7:0] m [BAD_PARAM:0];
            assign q = m[0];
        endmodule";
        let res_range = synthesize_verilog("a", src_range);
        assert!(res_range.diagnostics.iter().any(|d| d.code == "HDL-E232"), "{:?}", res_range.diagnostics);
    }

    #[test]
    fn signedness_covers_signed_literals_and_unary_neg() {
        let src = "module s(input signed [7:0] a, output lt_neg, output div_neg);
            assign lt_neg = (-a) < 8'sd0;
            assign div_neg = (-a) / 8'sd2;
        endmodule";
        let opts = SynthOptions { lower_arithmetic_to_gates: false, run_linter: true };
        let nl = synthesize_verilog_with_options("s", src, opts).netlist.unwrap();
        assert!(nl.cells.iter().any(|c| c.kind == CellKind::Lt));
        assert!(nl.cells.iter().any(|c| c.kind == CellKind::Div));
    }
}
