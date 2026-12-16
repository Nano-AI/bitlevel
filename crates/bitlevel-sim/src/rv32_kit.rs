//! RV32IM test kit: hand-written assembly programs (tools/rv32-tests) whose expected values come
//! from the RISC-V spec. Each halts with 0 on success, or prints `FAIL <group> <case>` and halts
//! with the case number. Run them against any CPU, including the reference model.

macro_rules! kit {
    ($($n:literal),*) => {
        &[$(($n, include_bytes!(concat!("../../../assets/rv32-tests/", $n, ".bin")))),*]
    };
}

/// (group name, flat image loaded at address 0), sorted by name.
pub fn test_kit() -> &'static [(&'static str, &'static [u8])] {
    kit!["alu", "branch", "div", "imm", "jump", "load", "mul", "shift", "store", "x0"]
}

/// Doom (doomgeneric, GPL-2.0, built by `tools/doom/build.sh`) as a flat image loaded at
/// address 0. A separate program the emulated CPU runs; it is not linked into BitLevel.
pub fn doom_cartridge() -> &'static [u8] {
    include_bytes!("../../../assets/doom/doom.bin")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doom_machine::DoomMachine;
    use crate::rv32::{Bug, Rv32, Rv32Stop};

    #[test]
    fn every_kit_program_passes_on_the_model() {
        for (name, bin) in test_kit() {
            let mut m = DoomMachine::new(bin);
            let stop = Rv32::new().run(&mut m, 1_000_000);
            assert_eq!(stop, Some(Rv32Stop::Halted(0)), "{name}: {}", m.console());
        }
    }

    #[test]
    fn kit_catches_a_broken_model() {
        let (_, bin) = test_kit().iter().find(|(n, _)| *n == "div").unwrap();
        let mut m = DoomMachine::new(bin);
        let mut cpu = Rv32::new();
        cpu.bug = Some(Bug::DivuByZero);
        match cpu.run(&mut m, 1_000_000) {
            Some(Rv32Stop::Halted(code)) => assert_ne!(code, 0),
            other => panic!("{other:?}"),
        }
        assert!(m.console().starts_with("FAIL div"), "{}", m.console());
    }
}
