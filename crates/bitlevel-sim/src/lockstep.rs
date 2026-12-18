//! Lockstep checker: runs a program on the RV32 reference model and on the player's CPU (turbo),
//! and compares the two store traces. The first wrong or missing store names the model's PC and
//! instruction that made the expected one.

use crate::doom_machine::{DeviceMap, DoomMachine, MemoryBus};
use crate::rv32::{Rv32, Rv32Stop, disassemble};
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
    /// True when the CPU exhausted `max_cycles` without halting or diverging on a store.
    pub timed_out: bool,
    /// Set when the CPU executed a store past the end of the reference model's trace.
    pub extra_store: Option<(usize, StoreEvent)>,
    /// Clear diagnostic message describing why the check failed, if `!passed`.
    pub failure_message: Option<String>,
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

fn format_store(e: &StoreEvent) -> String {
    let lanes = if e.mask == 0xF {
        String::new()
    } else {
        format!(" (bytes {:04b})", e.mask)
    };
    format!("0x{:08x} to 0x{:08x}{lanes}", e.data, e.addr)
}

/// Run `program` on the reference model to halt (at most `max_cycles` instructions), then on
/// the CPU in `netlist` (reset, then at most `max_cycles` cycles), and compare the stores.
///
/// For multi-cycle CPUs whose cycle count exceeds the model's instruction count, prefer
/// [`check_cpu_with_budgets`].
pub fn check_cpu(
    netlist: &Netlist,
    program: &[u8],
    max_cycles: u64,
) -> Result<CpuCheck, Vec<Diagnostic>> {
    check_cpu_with_budgets(netlist, program, max_cycles, max_cycles)
}

/// Run `program` on the reference model for up to `max_instructions` instructions, then on the
/// CPU in `netlist` for up to `max_cycles` cycles, comparing every bus store in lockstep.
///
/// Timer reads (`TIMER_MS_ADDR`) are disabled (`0`) on both sides so multi-cycle CPUs do not
/// drift against the 1-instruction-per-tick reference model.
pub fn check_cpu_with_budgets(
    netlist: &Netlist,
    program: &[u8],
    max_instructions: u64,
    max_cycles: u64,
) -> Result<CpuCheck, Vec<Diagnostic>> {
    // Kit programs halt within a few thousand cycles: a Cranelift compile per check (~8x the
    // whole run on the reference CPU) costs more than the JIT saves.
    let mut sim = TurboSim::compile_cpu_interpreted(netlist)?;
    // Disable the cycle-counting timer during lockstep so multi-cycle CPUs match the 1-IPC model.
    let lockstep_map = DeviceMap {
        timer: None,
        ..DeviceMap::reference()
    };

    let mut model = Rv32::new();
    let mut tap = ModelTap {
        machine: DoomMachine::with_map(program, lockstep_map.clone()),
        at: (0, 0),
        trace: Vec::new(),
    };
    let mut model_stop = None;
    // ponytail: the whole model trace is buffered (12 bytes/store); stream it alongside the CPU
    // if programs with tens of millions of stores need checking.
    for _ in 0..max_instructions {
        tap.at = (model.pc, tap.machine.read32(model.pc & !3));
        if let Err(stop) = model.step(&mut tap) {
            model_stop = Some(stop);
            break;
        }
    }
    let expected = tap.trace;

    sim.reset_cpu();
    let mut cpu = CpuTap {
        machine: DoomMachine::with_map(program, lockstep_map),
        expected: &expected,
        stores: 0,
        wrong: None,
    };
    let cycles = sim.run_cpu(&mut cpu, max_cycles);

    let timed_out = cpu.wrong.is_none() && cpu.machine.halted().is_none() && cycles >= max_cycles;
    let (index, got) = match cpu.wrong {
        Some((i, ev)) => (i, Some(ev)),
        None => (cpu.stores, None),
    };
    let divergence = expected
        .get(index)
        .map(|&(expected, model_pc, word)| Divergence {
            store_index: index,
            model_pc,
            instruction: disassemble(word),
            expected,
            got,
        });
    let extra_store = match cpu.wrong {
        Some((i, ev)) if i >= expected.len() => Some((i, ev)),
        _ => None,
    };
    let passed = cpu.wrong.is_none()
        && cpu.stores == expected.len()
        && cpu.machine.halted() == Some(0);

    let failure_message = if passed {
        None
    } else if let Some((idx, ev)) = extra_store {
        let model_state = match &model_stop {
            Some(Rv32Stop::Halted(code)) => format!("halted with code {code}"),
            Some(Rv32Stop::Ecall { pc }) => format!("stopped at ecall (0x{pc:08x})"),
            Some(Rv32Stop::IllegalInstruction { pc, word }) => {
                format!("hit illegal instruction 0x{word:08x} at 0x{pc:08x}")
            }
            Some(Rv32Stop::MisalignedPc { pc, target }) => {
                format!("trapped on misaligned PC 0x{target:08x} at 0x{pc:08x}")
            }
            None => format!("reached {max_instructions}-instruction budget"),
        };
        Some(format!(
            "At store #{}, CPU wrote {} after the reference model {model_state} (expected {} stores).",
            idx + 1,
            format_store(&ev),
            expected.len()
        ))
    } else if let Some(d) = &divergence {
        let did = match &d.got {
            Some(ev) => format!("wrote {}", format_store(ev)),
            None if timed_out => format!("ran out of {max_cycles} cycles before storing"),
            None => match cpu.machine.halted() {
                Some(code) => format!("halted (code {code}) before storing"),
                None => "stopped before storing".into(),
            },
        };
        Some(format!(
            "At store #{}, CPU {did}, but {} at 0x{:08x} should write {}.",
            d.store_index + 1,
            d.instruction,
            d.model_pc,
            format_store(&d.expected)
        ))
    } else if timed_out {
        Some(format!(
            "CPU ran out of {max_cycles} cycles after matching all {} stores without halting.",
            expected.len()
        ))
    } else {
        Some(match cpu.machine.halted() {
            Some(code) => format!(
                "CPU matched all {} stores but halted with code {code} instead of 0.",
                expected.len()
            ),
            None => format!(
                "CPU matched all {} stores without halting.",
                expected.len()
            ),
        })
    };

    Ok(CpuCheck {
        passed,
        cycles,
        console: cpu.machine.console().to_string(),
        divergence,
        timed_out,
        extra_store,
        failure_message,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rv32_kit::test_kit;
    use crate::turbo::tests::tiny_cpu;

    fn synth(src: &str) -> Netlist {
        bitlevel_hdl::synthesize_verilog_with_options(
            "rv32_core",
            src,
            bitlevel_hdl::SynthOptions {
                lower_arithmetic_to_gates: false,
                run_linter: false,
            },
        )
        .netlist
        .unwrap()
    }

    /// A tiny 2-cycle-per-instruction CPU that runs a fixed sequence of instructions, used to test
    /// separate `max_instructions` vs `max_cycles` budgets and timer drift.
    fn two_cycle_timer_and_halt_cpu() -> Netlist {
        // Every instruction takes 2 cycles: phase 0 fetches/computes, phase 1 commits/stores.
        // Supports: LUI, ADDI, LW, SW, BNE.
        synth(
            r#"
            module rv32_core(
                input clk, input rst,
                input [31:0] imem_data, input [31:0] dmem_rdata,
                output [31:0] imem_addr, output [31:0] dmem_addr,
                output [31:0] dmem_wdata, output [3:0] dmem_wmask, output dmem_we
            );
                reg [31:0] pc;
                reg phase;
                reg [31:0] x [0:31];
                wire [6:0] op = imem_data[6:0];
                wire [2:0] f3 = imem_data[14:12];
                wire [4:0] rd = imem_data[11:7];
                wire [4:0] rs1 = imem_data[19:15];
                wire [4:0] rs2 = imem_data[24:20];
                wire [31:0] imm_i = {{20{imem_data[31]}}, imem_data[31:20]};
                wire [31:0] imm_s = {{20{imem_data[31]}}, imem_data[31:25], imem_data[11:7]};
                wire [31:0] imm_u = {imem_data[31:12], 12'b0};
                wire [31:0] imm_b = {{19{imem_data[31]}}, imem_data[31], imem_data[7], imem_data[30:25], imem_data[11:8], 1'b0};
                wire is_lui = (op == 7'b0110111);
                wire is_addi = (op == 7'b0010011) && (f3 == 3'b000);
                wire is_lw = (op == 7'b0000011) && (f3 == 3'b010);
                wire is_sw = (op == 7'b0100011) && (f3 == 3'b010);
                wire is_bne = (op == 7'b1100011) && (f3 == 3'b001);
                wire [31:0] a = x[rs1];
                wire [31:0] b = x[rs2];
                wire [31:0] load_addr = a + imm_i;
                wire [31:0] store_addr = a + imm_s;
                wire take_bne = is_bne && (a != b);
                wire [31:0] next_pc = take_bne ? (pc + imm_b) : (pc + 32'd4);
                wire [31:0] wb_val = is_lui ? imm_u : is_lw ? dmem_rdata : (a + imm_i);
                wire wb_en = phase && (is_lui || is_addi || is_lw) && (rd != 5'd0);

                assign imem_addr = pc;
                assign dmem_addr = is_sw ? store_addr : load_addr;
                assign dmem_wdata = b;
                assign dmem_wmask = 4'hF;
                assign dmem_we = phase && is_sw;

                always @(posedge clk) begin
                    if (rst) begin
                        pc <= 32'd0;
                        phase <= 1'b0;
                    end else begin
                        phase <= ~phase;
                        if (phase) begin
                            pc <= next_pc;
                            if (wb_en) x[rd] <= wb_val;
                        end
                    end
                end
            endmodule
            "#,
        )
    }

    #[test]
    fn lockstep_reports_first_wrong_store() {
        let (_, bin) = test_kit()[0];
        let check = check_cpu(&tiny_cpu(), bin, 10_000).unwrap_or_else(|d| panic!("{d:?}"));
        assert!(!check.passed);
        assert!(!check.timed_out);
        let d = check
            .divergence
            .expect("the tiny CPU can't run a kit program");
        assert_eq!(d.store_index, 0);
        assert!(!d.instruction.is_empty());
        assert_ne!(d.got, Some(d.expected));
        assert!(check.failure_message.is_some());
    }

    #[test]
    fn lockstep_separates_instruction_and_cycle_budgets_and_prevents_timer_drift() {
        // Program: loop 600 times (1200+ instructions so a 2-CPI CPU crosses 1ms if timer drifted),
        // read TIMER_MS_ADDR (0x3000_0008), write it to CONSOLE_ADDR (0x3000_0000), then halt(0).
        let lui = |rd: u32, up: u32| (up << 12) | (rd << 7) | 0x37;
        let addi = |rd: u32, rs1: u32, imm: i32| ((imm as u32 & 0xfff) << 20) | (rs1 << 15) | (rd << 7) | 0x13;
        let lw = |rd: u32, rs1: u32, imm: i32| ((imm as u32 & 0xfff) << 20) | (rs1 << 15) | (2 << 12) | (rd << 7) | 0x03;
        let sw = |rs2: u32, rs1: u32, imm: i32| {
            let im = imm as u32 & 0xfff;
            ((im >> 5) << 25) | (rs2 << 20) | (rs1 << 15) | (2 << 12) | ((im & 31) << 7) | 0x23
        };
        let bne = |rs1: u32, rs2: u32, imm: i32| {
            let im = imm as u32;
            ((im >> 12 & 1) << 31)
                | ((im >> 5 & 0x3f) << 25)
                | (rs2 << 20)
                | (rs1 << 15)
                | (1 << 12)
                | ((im >> 1 & 0xf) << 8)
                | ((im >> 11 & 1) << 7)
                | 0x63
        };
        let prog = [
            addi(1, 0, 600),        // 0x00: x1 = 600
            addi(1, 1, -1),         // 0x04: x1 -= 1
            bne(1, 0, -4),          // 0x08: loop 600 times (1200 instrs)
            lui(2, 0x30000),        // 0x0c: x2 = 0x3000_0000
            lw(3, 2, 8),            // 0x10: x3 = TIMER_MS (would be 1 on model, 2 on 2-CPI CPU if drifted)
            addi(3, 3, 0x30),       // 0x14: ASCII digit
            sw(3, 2, 0),            // 0x18: console store
            sw(0, 2, 0x14),         // 0x1c: halt(0)
        ];
        let bytes: Vec<u8> = prog.iter().flat_map(|w| w.to_le_bytes()).collect();
        let cpu = two_cycle_timer_and_halt_cpu();

        // Model needs ~1205 instructions; 2-CPI CPU needs ~2410 cycles.
        let check = check_cpu_with_budgets(&cpu, &bytes, 1_500, 3_000).unwrap();
        assert!(check.passed, "failure: {:?}", check.failure_message);
        assert_eq!(check.console, "0");

        // Tight CPU cycle budget times out with `timed_out == true` and an accurate message.
        let short = check_cpu_with_budgets(&cpu, &bytes, 1_500, 1_500).unwrap();
        assert!(!short.passed);
        assert!(short.timed_out);
        let msg = short.failure_message.expect("timeout failure message");
        assert!(msg.contains("ran out of 1500 cycles"), "{msg}");
        assert!(!msg.contains("stopped before storing"), "{msg}");
    }

    #[test]
    fn lockstep_reports_extra_stores_after_model_halts() {
        // Model halts immediately on store #1; buggy CPU stores to console first or stores past halt.
        // Here: program stores once to console and halts? Wait: if model stops at illegal/ecall before
        // storing, or halts on store #1 while CPU emits an extra store at store #2.
        // Build a CPU that ignores halt on its first store? Better: program executes `ecall` after
        // 0 stores while a buggy CPU writes to console instead of halting on ecall!
        let bytes: Vec<u8> = [0x0000_0073u32] // ecall: model stops with 0 stores
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .collect();
        let buggy_cpu = synth(
            r#"
            module rv32_core(
                input clk, input rst,
                input [31:0] imem_data, input [31:0] dmem_rdata,
                output [31:0] imem_addr, output [31:0] dmem_addr,
                output [31:0] dmem_wdata, output [3:0] dmem_wmask, output dmem_we
            );
                assign imem_addr = 32'd0;
                assign dmem_addr = 32'h30000000;
                assign dmem_wdata = 32'h41;
                assign dmem_wmask = 4'hF;
                assign dmem_we = !rst;
            endmodule
            "#,
        );
        let check = check_cpu_with_budgets(&buggy_cpu, &bytes, 100, 100).unwrap();
        assert!(!check.passed);
        assert!(check.divergence.is_none());
        let (idx, ev) = check.extra_store.expect("expected extra store");
        assert_eq!(idx, 0);
        assert_eq!(ev.addr, 0x3000_0000);
        assert_eq!(ev.data, 0x41);
        let msg = check.failure_message.expect("extra store message");
        assert!(msg.contains("store #1"), "{msg}");
        assert!(msg.contains("expected 0 stores"), "{msg}");
    }
}
