//! The reference RV32IM CPU (`assets/doom/reference_cpu.v`) runs the Doom cartridge under
//! turbo: every instruction executes in the synthesized netlist, the machine only does I/O.

use std::time::{Duration, Instant};

use bitlevel_core::Netlist;
use bitlevel_hdl::{SynthOptions, synthesize_verilog_with_options};
use bitlevel_sim::rv32_kit::doom_cartridge;
use bitlevel_sim::{DoomMachine, MemoryBus, TurboSim};

const REFERENCE_CPU: &str = include_str!("../../../assets/doom/reference_cpu.v");

fn reference_cpu() -> TurboSim {
    let opts = SynthOptions {
        lower_arithmetic_to_gates: false,
        run_linter: true,
    };
    let res = synthesize_verilog_with_options("rv32_core", REFERENCE_CPU, opts);
    let nl: Netlist = res
        .netlist
        .unwrap_or_else(|| panic!("{:#?}", res.diagnostics));
    let mut sim = TurboSim::compile_cpu(&nl).unwrap_or_else(|d| panic!("{d:#?}"));
    sim.reset_cpu();
    sim
}

#[test]
fn reference_cpu_boots_doom_without_wad() {
    let mut sim = reference_cpu();
    let mut m = DoomMachine::new(doom_cartridge());
    sim.run_cpu(&mut m, 200_000_000);
    let console = m.console();
    assert!(console.contains("Z_Init"), "{console}");
    // d_iwad.c: I_Error("IWAD file '%s' not found!", iwadfile);
    assert!(
        console.contains("IWAD file 'doom1.wad' not found!"),
        "{console}"
    );
    match m.halted() {
        Some(code) => assert_ne!(code, 0),
        None => panic!("no halt after {} cycles\n{console}", m.cycles()),
    }
    assert_eq!(m.unmapped_writes(), 0);
}

#[test]
#[ignore = "benchmark: run with --release --ignored --nocapture"]
fn turbo_speed() {
    const CYCLES: u64 = 5_000_000;
    const MIN_INTERP_MHZ: f64 = 3.0;
    const MIN_JIT_MHZ: f64 = 5.0;
    // Boot-to-error halts after ~618k cycles, so reboot until 5M cycles have run.
    let mut sim = reference_cpu();
    let (mut ran, mut spent) = (0, Duration::ZERO);
    while ran < CYCLES {
        let mut m = DoomMachine::new(doom_cartridge());
        sim.reset_cpu();
        let t = Instant::now();
        let n = sim.run_cpu(&mut m, CYCLES - ran);
        spent += t.elapsed();
        assert!(n > 0, "{}", m.console());
        ran += n;
    }
    let mhz = ran as f64 / spent.as_secs_f64() / 1e6;
    println!(
        "turbo ({}) on the reference CPU: {ran} cycles in {spent:.2?} = {mhz:.2} MHz",
        sim.backend_name()
    );
    let min_mhz = if sim.is_jit() { MIN_JIT_MHZ } else { MIN_INTERP_MHZ };
    if cfg!(not(debug_assertions)) && mhz < min_mhz {
        eprintln!("WARNING: turbo speed {mhz:.2} MHz is below threshold {min_mhz:.2} MHz");
    }
}

#[test]
#[ignore = "needs BITLEVEL_DOOM_WAD pointing at a Doom IWAD"]
fn reference_cpu_draws_doom_with_wad() {
    let path = std::env::var("BITLEVEL_DOOM_WAD").expect("set BITLEVEL_DOOM_WAD");
    let mut sim = reference_cpu();
    let mut m = DoomMachine::new(doom_cartridge());
    m.load_wad(std::fs::read(path).expect("read WAD")).unwrap();
    // Cycle and wall time at each frame flip; one cycle per call so the counts are exact.
    let mut at_frame = vec![(0u64, Instant::now())];
    while m.frames() < 3 {
        if sim.run_cpu(&mut m, 1) == 0 {
            panic!("halted after {} frames\n{}", m.frames(), m.console());
        }
        if m.frames() as usize == at_frame.len() {
            at_frame.push((m.cycles(), Instant::now()));
        }
        assert!(m.cycles() < 200_000_000, "no third frame\n{}", m.console());
    }
    let lit = m
        .framebuffer()
        .iter()
        .filter(|p| *p & 0x00FF_FFFF != 0)
        .count();
    assert!(lit > 1000, "only {lit} non-black pixels");
    for i in 1..at_frame.len() {
        let (cycles, wall) = (
            at_frame[i].0 - at_frame[i - 1].0,
            at_frame[i].1 - at_frame[i - 1].1,
        );
        println!(
            "frame {} -> {i}: {cycles} cycles in {wall:.2?} ({:.2} MHz, {:.3} frames/s)",
            i - 1,
            cycles as f64 / wall.as_secs_f64() / 1e6,
            1.0 / wall.as_secs_f64()
        );
    }
}
