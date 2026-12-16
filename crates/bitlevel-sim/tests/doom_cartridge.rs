//! The Doom cartridge (`assets/doom/doom.bin`, doomgeneric built for RV32IM) boots on the
//! reference model and talks to the machine through the memory map.

use bitlevel_sim::rv32_kit::doom_cartridge;
use bitlevel_sim::{DoomMachine, Rv32, Rv32Stop};

#[test]
fn boots_without_wad_and_reports_missing_iwad() {
    let mut m = DoomMachine::new(doom_cartridge());
    let stop = Rv32::new().run(&mut m, 200_000_000);
    let console = m.console();
    assert!(console.contains("Z_Init"), "{console}");
    // d_iwad.c: I_Error("IWAD file '%s' not found!", iwadfile);
    assert!(console.contains("IWAD file 'doom1.wad' not found!"), "{console}");
    match stop {
        Some(Rv32Stop::Halted(code)) => assert_ne!(code, 0),
        other => panic!("{other:?}\n{console}"),
    }
}

#[test]
#[ignore = "needs BITLEVEL_DOOM_WAD pointing at a Doom IWAD"]
fn reaches_first_frame_with_wad() {
    let path = std::env::var("BITLEVEL_DOOM_WAD").expect("set BITLEVEL_DOOM_WAD");
    let mut m = DoomMachine::new(doom_cartridge());
    m.load_wad(std::fs::read(path).expect("read WAD")).unwrap();
    let mut cpu = Rv32::new();
    let mut at_frame = [0u64; 4];
    while m.frames() < 3 {
        if let Err(stop) = cpu.step(&mut m) {
            panic!("{stop:?} after {} frames\n{}", m.frames(), m.console());
        }
        at_frame[m.frames() as usize] = at_frame[m.frames() as usize].max(cpu.retired);
        assert!(cpu.retired < 20_000_000_000, "no third frame\n{}", m.console());
    }
    // at_frame[n] ends as the instruction count when frame n+1 was flipped.
    let lit = m.framebuffer().iter().filter(|p| *p & 0x00FF_FFFF != 0).count();
    assert!(lit > 1000, "only {lit} non-black pixels");
    println!(
        "boot to frame 1: {} instructions; frame 2 -> 3: {} instructions",
        at_frame[0],
        at_frame[2] - at_frame[1]
    );
}
