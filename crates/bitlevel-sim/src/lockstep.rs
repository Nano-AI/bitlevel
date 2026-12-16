//! Lockstep checker: runs a program on the RV32 reference model and on the player's CPU (turbo),
//! and compares the two store traces. The first wrong or missing store names the model's PC and
//! instruction that made the expected one.

use crate::doom_machine::{DoomMachine, MemoryBus};
use crate::rv32::{Rv32, disassemble};
use crate::turbo::TurboSim;
use bitlevel_core::{Diagnostic, Netlist};

/// One bus store. `data` keeps only the enabled byte lanes, so `sb` with the byte replicated
/// and `sb` with the byte zero-extended compare equal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoreEvent {
    pub addr: u32,
    pub data: u32,
    pub mask: u8,
}

impl StoreEvent {
    fn new(addr: u32, data: u32, mask: u8) -> Self {
        let lanes = (0..4)
            .filter(|i| mask >> i & 1 != 0)
            .fold(0u32, |m, i| m | 0xFF << (8 * i));
        Self {
            addr: addr & !3,
            data: data & lanes,
            mask: mask & 0xF,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Divergence {
    pub store_index: usize,
    pub model_pc: u32,
    /// Disassembly of the model instruction that made `expected`.
    pub instruction: String,
    pub expected: StoreEvent,
    /// `None`: the CPU stopped (or ran out of cycles) before making this store.
    pub got: Option<StoreEvent>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuCheck {
    /// The CPU halted with 0 and made exactly the model's stores.
    pub passed: bool,
    pub cycles: u64,
    pub console: String,
    pub divergence: Option<Divergence>,
}

/// A model store and the (pc, instruction word) that made it.
type Expected = (StoreEvent, u32, u32);

/// Records the model's stores, tagged with the instruction being stepped.
struct ModelTap {
    machine: DoomMachine,
    at: (u32, u32),
    trace: Vec<Expected>,
}

impl MemoryBus for ModelTap {
    fn read32(&mut self, addr: u32) -> u32 {
        self.machine.read32(addr)
    }
    fn write32(&mut self, addr: u32, data: u32, mask: u8) {
        let (pc, word) = self.at;
        self.trace
            .push((StoreEvent::new(addr, data, mask), pc, word));
        self.machine.write32(addr, data, mask);
    }
    fn tick(&mut self) {
        self.machine.tick();
    }
    fn halted(&self) -> Option<u32> {
        self.machine.halted()
    }
}

/// Compares the CPU's stores against the model trace as they happen and reports itself halted
/// at the first mismatch, so a wandering CPU stops early and nothing is buffered.
struct CpuTap<'a> {
    machine: DoomMachine,
    expected: &'a [Expected],
    stores: usize,
    /// Index and value of the first store that differs from (or goes past) the model trace.
    wrong: Option<(usize, StoreEvent)>,
}

impl MemoryBus for CpuTap<'_> {
    fn read32(&mut self, addr: u32) -> u32 {
        self.machine.read32(addr)
    }
    fn write32(&mut self, addr: u32, data: u32, mask: u8) {
        let ev = StoreEvent::new(addr, data, mask);
        if self.expected.get(self.stores).map(|e| e.0) != Some(ev) {
            self.wrong = Some((self.stores, ev));
        }
        self.stores += 1;
        self.machine.write32(addr, data, mask);
    }
    fn tick(&mut self) {
        self.machine.tick();
    }
    fn halted(&self) -> Option<u32> {
        // u32::MAX is never read back: `check_cpu` asks the machine for the real halt code.
        self.machine.halted().or(self.wrong.map(|_| u32::MAX))
    }
}

/// Run `program` on the reference model to halt (at most `max_cycles` instructions), then on
/// the CPU in `netlist` (reset, then at most `max_cycles` cycles), and compare the stores.
pub fn check_cpu(
    netlist: &Netlist,
    program: &[u8],
    max_cycles: u64,
) -> Result<CpuCheck, Vec<Diagnostic>> {
    let mut sim = TurboSim::compile_cpu(netlist)?;

    let mut model = Rv32::new();
    let mut tap = ModelTap {
        machine: DoomMachine::new(program),
        at: (0, 0),
        trace: Vec::new(),
    };
    // ponytail: the whole model trace is buffered (12 bytes/store); stream it alongside the CPU
    // if programs with tens of millions of stores need checking.
    for _ in 0..max_cycles {
        tap.at = (model.pc, tap.machine.read32(model.pc & !3));
        if model.step(&mut tap).is_err() {
            break;
        }
    }
    let expected = tap.trace;

    sim.reset_cpu();
    let mut cpu = CpuTap {
        machine: DoomMachine::new(program),
        expected: &expected,
        stores: 0,
        wrong: None,
    };
    let cycles = sim.run_cpu(&mut cpu, max_cycles);

    let (index, got) = match cpu.wrong {
        Some((i, ev)) => (i, Some(ev)),
        None => (cpu.stores, None),
    };
    // A store past the end of the model trace has nothing to compare with: no divergence, and
    // the check fails on the trace length.
    let divergence = expected
        .get(index)
        .map(|&(expected, model_pc, word)| Divergence {
            store_index: index,
            model_pc,
            instruction: disassemble(word),
            expected,
            got,
        });
    Ok(CpuCheck {
        passed: cpu.wrong.is_none()
            && cpu.stores == expected.len()
            && cpu.machine.halted() == Some(0),
        cycles,
        console: cpu.machine.console().to_string(),
        divergence,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rv32_kit::test_kit;
    use crate::turbo::tests::tiny_cpu;

    #[test]
    fn lockstep_reports_first_wrong_store() {
        let (_, bin) = test_kit()[0];
        let check = check_cpu(&tiny_cpu(), bin, 10_000).unwrap_or_else(|d| panic!("{d:?}"));
        assert!(!check.passed);
        let d = check
            .divergence
            .expect("the tiny CPU can't run a kit program");
        assert_eq!(d.store_index, 0);
        assert!(!d.instruction.is_empty());
        assert_ne!(d.got, Some(d.expected));
    }
}
