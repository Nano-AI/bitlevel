//! Differential test: the 2-state `TurboSim` against the 4-state teaching `SimEngine`.

use bitlevel_core::{LogicVec, Netlist, PortDir};
use bitlevel_curriculum::reference_library_entries;
use bitlevel_hdl::{SynthOptions, synthesize_verilog_with_options};
use bitlevel_sim::{SimEngine, TurboSim};

const WORD_LEVEL: SynthOptions = SynthOptions {
    lower_arithmetic_to_gates: false,
    run_linter: false,
};

fn xorshift(s: &mut u64) -> u64 {
    *s ^= *s << 13;
    *s ^= *s >> 7;
    *s ^= *s << 17;
    *s
}

/// Drive both simulators with the same seeded 2-state inputs (never `clk`: the engine then
/// ticks every cycle, like turbo) and compare every output port whose engine value is fully
/// known, after settling and after each tick. Returns how many values were compared.
fn compare(nl: &Netlist, turbo: &mut TurboSim, cycles: usize, seed: &mut u64) -> usize {
    let mut engine = SimEngine::new(nl.clone());
    let mut compared = 0;
    for cyc in 0..cycles {
        for p in nl
            .ports
            .iter()
            .filter(|p| p.dir == PortDir::Input && p.name != "clk")
        {
            let v = xorshift(seed) & (u64::MAX >> (64 - p.width));
            engine.set_input(&p.name, LogicVec::from_u64(v, p.width));
            assert!(turbo.set_input(&p.name, v));
        }
        for phase in ["settle", "tick"] {
            if phase == "settle" {
                engine.eval_comb();
                turbo.eval();
            } else {
                engine.tick();
                turbo.tick();
                turbo.eval();
            }
            for (name, ev) in engine.outputs_map() {
                if let Some(ev) = ev.to_u64() {
                    assert_eq!(
                        turbo.get(&name),
                        Some(ev),
                        "{}: `{name}` at cycle {cyc} ({phase})",
                        nl.module_name
                    );
                    compared += 1;
                }
            }
        }
    }
    compared
}

#[test]
fn matches_teaching_sim_on_reference_ics() {
    let mut seed = 0x9E37_79B9_7F4A_7C15;
    let mut designs = Vec::new();
    for entry in reference_library_entries() {
        let synth = synthesize_verilog_with_options("", entry.verilog_source, WORD_LEVEL);
        let Some(nl) = synth.netlist else { continue };
        let Ok(mut turbo) = TurboSim::compile(&nl) else {
            continue;
        };
        if compare(&nl, &mut turbo, 200, &mut seed) > 0 {
            designs.push(nl.module_name.clone());
        }
    }
    assert!(
        designs.len() >= 10,
        "only {} designs compared: {designs:?}",
        designs.len()
    );
}

/// Word-level cells the reference ICs don't use (divide, signed ops, arrays, async reset),
/// plus reading an array word by its net name.
#[test]
fn matches_teaching_sim_on_word_level_extras() {
    let src = "module extras(input clk, input rst_n, input we, input [2:0] i,
  input [7:0] a, input [7:0] b,
  output [7:0] q, output [7:0] r, output [7:0] sq, output [7:0] sr,
  output [7:0] sh, output lt, output [7:0] m, output [15:0] cat, output [7:0] rd,
  output reg [7:0] cnt);
  assign q = a / b;
  assign r = a % b;
  assign sq = $signed(a) / $signed(b);
  assign sr = $signed(a) % $signed(b);
  assign sh = $signed(a) >>> b[2:0];
  assign lt = $signed(a) < $signed(b);
  assign m = a * b;
  assign cat = {a[3:0], b, a[7:4]};
  reg [7:0] x [0:7];
  always @(posedge clk) if (we) x[i] <= a;
  assign rd = x[i];
  always @(posedge clk or negedge rst_n) if (!rst_n) cnt <= 8'd5; else cnt <= cnt + 8'd1;
endmodule
";
    let synth = synthesize_verilog_with_options("extras", src, WORD_LEVEL);
    let nl = synth
        .netlist
        .unwrap_or_else(|| panic!("{:?}", synth.diagnostics));
    let mut turbo = TurboSim::compile(&nl).unwrap_or_else(|d| panic!("{d:?}"));
    let mut seed = 0x1234_5678;
    assert!(compare(&nl, &mut turbo, 300, &mut seed) > 3000);

    for (port, v) in [("we", 1), ("i", 5), ("a", 0x42)] {
        turbo.set_input(port, v);
    }
    turbo.tick();
    assert_eq!(turbo.get("x[5]"), Some(0x42));
    assert_eq!(turbo.get("no_such_net"), None);
}
