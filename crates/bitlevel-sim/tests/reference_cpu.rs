//! The reference RV32IM CPU (`assets/doom/reference_cpu.v`) must run every kit program in
//! lockstep with the RV32 model.

use bitlevel_core::Netlist;
use bitlevel_hdl::{synthesize_verilog_with_options, SynthOptions};
use bitlevel_sim::check_cpu;
use bitlevel_sim::rv32_kit::test_kit;

const REFERENCE_CPU: &str = include_str!("../../../assets/doom/reference_cpu.v");

fn reference_cpu() -> Netlist {
    let opts = SynthOptions {
        lower_arithmetic_to_gates: false,
        run_linter: true,
    };
    let res = synthesize_verilog_with_options("rv32_core", REFERENCE_CPU, opts);
    // It's the reference solution players compare against: no errors, and no lint warnings.
    assert!(res.diagnostics.is_empty(), "{:#?}", res.diagnostics);
    res.netlist.expect("reference CPU synthesizes")
}

#[test]
fn reference_cpu_passes_the_kit() {
    let nl = reference_cpu();
    let mut failed = Vec::new();
    for (name, bin) in test_kit() {
        let check = check_cpu(&nl, bin, 2_000_000).unwrap_or_else(|d| panic!("{name}: {d:#?}"));
        if !check.passed {
            failed.push(format!(
                "{name}: console {:?}, divergence {:#?}",
                check.console, check.divergence
            ));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

#[test]
fn reference_cpu_cell_count() {
    let cells = reference_cpu().cells.len();
    println!("reference CPU: {cells} cells");
    assert!(cells < 20_000, "{cells} cells");
}
