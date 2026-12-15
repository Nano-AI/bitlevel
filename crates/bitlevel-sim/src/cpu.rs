//! Cycle-accurate `BL-16` 16-bit Load/Store RISC CPU simulator.
//!
//! Supports both single-cycle execution and 3-stage pipelined execution (`IF` / `EX` / `WB`)
//! with EX/WB forwarding, load-use hazard stall insertion, taken-branch flush counters,
//! 8×16-bit registers (`r0` hardwired to 0), `Z`/`C`/`N`/`V` flags, 64KB RAM + MMIO hooks,
//! `CustomIsaTable` dispatch, breakpoints, and O(1) snapshot/restore.

use bitlevel_core::{
    AssembledProgram, Bl16AluFunc, Bl16BranchCond, Bl16Instruction, CustomIsaTable,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Default base address for memory-mapped I/O (`0xFF00..=0xFFFF`).
pub const DEFAULT_MMIO_BASE: u16 = 0xFF00;
/// Total RAM capacity in bytes (64 KB).
pub const RAM_SIZE_BYTES: usize = 65_536;

/// Execution pipeline mode for [`Bl16Cpu`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CpuMode {
    #[default]
    SingleCycle,
    /// 3-stage pipeline (`IF` -> `EX` -> `WB`) with data forwarding, load-use stall, and branch flush.
    Pipelined3Stage,
}

/// Architectural ALU status flags (`Z`, `C`, `N`, `V`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CpuFlags {
    /// Zero flag: result == 0.
    pub z: bool,
    /// Carry flag: unsigned carry-out of adder (`a + b > 0xFFFF`, or `a >= b` for `sub`).
    pub c: bool,
    /// Negative flag: MSB (bit 15) == 1.
    pub n: bool,
    /// Signed two's-complement overflow flag.
    pub v: bool,
}

impl CpuFlags {
    pub fn matches_branch(self, cond: Bl16BranchCond) -> bool {
        match cond {
            Bl16BranchCond::Eq => self.z,
            Bl16BranchCond::Ne => !self.z,
            Bl16BranchCond::Lt => self.n != self.v,
            Bl16BranchCond::Ge => self.n == self.v,
            Bl16BranchCond::Ltu => !self.c,
            Bl16BranchCond::Geu => self.c,
        }
    }
}

/// Performance and hazard counters recorded during execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CpuStats {
    pub cycles: u64,
    pub instructions_retired: u64,
    pub stall_cycles: u64,
    pub flush_cycles: u64,
    pub forwarding_events: u64,
    pub branches_taken: u64,
    pub custom_ops_executed: u64,
}

impl CpuStats {
    pub fn cpi(&self) -> f64 {
        if self.instructions_retired == 0 {
            0.0
        } else {
            self.cycles as f64 / self.instructions_retired as f64
        }
    }
}

/// Outcome of a single `step()` or `run()` call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CpuStopReason {
    Running,
    Halted,
    Breakpoint(u16),
    CycleLimit,
}

/// Simple deterministic MMIO register & port I/O bus attached to a [`Bl16Cpu`].
///
/// Records every write log for testbench verification and supports pre-seeded reads
/// for GPIO, UART TX/RX registers, timers, and custom peripherals.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MmioBus {
    /// Current register values keyed by 16-bit address or I/O port.
    pub registers: BTreeMap<u16, u16>,
    /// Optional FIFO input queues per port (consumed on read before falling back to `registers`).
    pub read_queues: BTreeMap<u16, Vec<u16>>,
    /// Chronological write log: `(cycle, addr_or_port, value)`.
    pub write_log: Vec<(u64, u16, u16)>,
}

impl MmioBus {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_reg(&mut self, addr: u16, value: u16) {
        self.registers.insert(addr, value);
    }

    pub fn get_reg(&self, addr: u16) -> u16 {
        self.registers.get(&addr).copied().unwrap_or(0)
    }

    pub fn push_input(&mut self, port: u16, value: u16) {
        self.read_queues.entry(port).or_default().push(value);
    }

    pub fn read(&mut self, addr: u16) -> u16 {
        if let Some(q) = self.read_queues.get_mut(&addr) {
            if !q.is_empty() {
                return q.remove(0);
            }
        }
        self.registers.get(&addr).copied().unwrap_or(0)
    }

    pub fn write(&mut self, cycle: u64, addr: u16, value: u16) {
        self.registers.insert(addr, value);
        self.write_log.push((cycle, addr, value));
    }
}

/// Pipeline latch between `IF` and `EX` stages (for 3-stage pipelined mode).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct IfExLatch {
    pub pc: u16,
    pub word: u16,
    pub instr: Bl16Instruction,
}

/// Pipeline latch between `EX` and `WB` stages (for 3-stage pipelined mode).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExWbLatch {
    pub pc: u16,
    pub rd: Option<u8>,
    pub value: u16,
    pub is_load: bool,
    pub is_halt: bool,
}

/// Serializable point-in-time state snapshot for O(1) time-travel debugging.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bl16Snapshot {
    pub regs: [u16; 8],
    pub pc: u16,
    pub flags: CpuFlags,
    pub halted: bool,
    pub ram: Vec<u8>,
    pub mmio: MmioBus,
    pub stats: CpuStats,
    pub if_ex: Option<IfExLatch>,
    pub ex_wb: Option<ExWbLatch>,
}

/// Built-in default custom opcode behaviors for Tier 4.06 Custom ISA Lab.
///
/// Decodes R-type payload `[11:9] rd | [8:6] rs1 | [5:3] rs2 | [2:0] sub`:
/// - `slot 0` (`0xB`): `MUL` (`rd = rs1.wrapping_mul(rs2)`)
/// - `slot 1` (`0xC`): `POPCNT` (`rd = rs1.count_ones() as u16`)
/// - `slot 2` (`0xD`): `BITREV` (`rd = rs1.reverse_bits()`)
/// - `slot 3` (`0xE`): `ROR` (`rd = rs1.rotate_right((rs2 & 0xF) as u32)`)
/// - `slot 4` (`0xF`): `MAC` (`rd = rd.wrapping_add(rs1.wrapping_mul(rs2))`)
pub fn default_custom_op(
    slot: u8,
    payload: u16,
    regs: &mut [u16; 8],
    flags: &mut CpuFlags,
) -> Option<u8> {
    let rd = ((payload >> 9) & 0x7) as u8;
    let rs1 = ((payload >> 6) & 0x7) as usize;
    let rs2 = ((payload >> 3) & 0x7) as usize;
    let a = regs[rs1];
    let b = regs[rs2];

    let result = match slot % 5 {
        0 => a.wrapping_mul(b),
        1 => a.count_ones() as u16,
        2 => a.reverse_bits(),
        3 => a.rotate_right((b & 0xF) as u32),
        _ => regs[rd as usize].wrapping_add(a.wrapping_mul(b)),
    };
    if rd != 0 {
        regs[rd as usize] = result;
    }
    flags.z = result == 0;
    flags.n = (result & 0x8000) != 0;
    flags.c = false;
    flags.v = false;
    Some(rd)
}

/// Cycle-accurate `BL-16` 16-bit RISC processor simulator.
#[derive(Debug, Clone)]
pub struct Bl16Cpu {
    pub mode: CpuMode,
    /// 8×16-bit general-purpose registers (`r0` hardwired to 0 when `r0_hardwired_zero` is true).
    pub regs: [u16; 8],
    /// Program Counter (16-bit instruction word index into `imem`).
    pub pc: u16,
    /// ALU status flags (`Z`/`C`/`N`/`V`).
    pub flags: CpuFlags,
    /// True once `HALT` retires.
    pub halted: bool,
    /// Instruction memory (16-bit words).
    pub imem: Vec<u16>,
    /// 64KB data RAM (little-endian 16-bit word accesses).
    pub ram: Vec<u8>,
    /// Base address above which `LOAD`/`STORE` routes to [`MmioBus`] instead of RAM.
    pub mmio_base: u16,
    /// Memory-mapped & port I/O bus.
    pub mmio: MmioBus,
    /// Optional Custom ISA metadata table (Tier 4.06).
    pub custom_isa: CustomIsaTable,
    /// Whether `r0` is hardwired to zero (default `true`, standard RISC).
    pub r0_hardwired_zero: bool,
    /// Active PC breakpoints.
    pub breakpoints: BTreeSet<u16>,
    /// Cycle, retirement, stall, and flush counters.
    pub stats: CpuStats,
    /// Pipeline latches (used when `mode == CpuMode::Pipelined3Stage`).
    pub if_ex: Option<IfExLatch>,
    pub ex_wb: Option<ExWbLatch>,
}

impl Default for Bl16Cpu {
    fn default() -> Self {
        Self::new(CpuMode::SingleCycle)
    }
}

impl Bl16Cpu {
    /// Construct a fresh `BL-16` CPU with 64KB zeroed RAM.
    pub fn new(mode: CpuMode) -> Self {
        Self {
            mode,
            regs: [0; 8],
            pc: 0,
            flags: CpuFlags::default(),
            halted: false,
            imem: Vec::new(),
            ram: vec![0u8; RAM_SIZE_BYTES],
            mmio_base: DEFAULT_MMIO_BASE,
            mmio: MmioBus::new(),
            custom_isa: CustomIsaTable::default(),
            r0_hardwired_zero: true,
            breakpoints: BTreeSet::new(),
            stats: CpuStats::default(),
            if_ex: None,
            ex_wb: None,
        }
    }

    /// Load raw 16-bit instruction words and reset execution state (preserving RAM if desired via `reset_cpu_only`).
    pub fn load_program(&mut self, words: &[u16]) {
        self.imem = words.to_vec();
        // Mirror program words into low RAM (little-endian) for unified memory inspection
        for (i, &w) in words.iter().enumerate() {
            let addr = i.saturating_mul(2);
            if addr + 1 < self.ram.len() {
                let bytes = w.to_le_bytes();
                self.ram[addr] = bytes[0];
                self.ram[addr + 1] = bytes[1];
            }
        }
        self.reset();
    }

    /// Load an [`AssembledProgram`] produced by `bitlevel-asm`.
    pub fn load_assembled(&mut self, program: &AssembledProgram) {
        self.load_program(&program.words);
    }

    /// Attach a [`CustomIsaTable`] for Tier 4.06 custom opcode execution.
    pub fn set_custom_isa(&mut self, table: CustomIsaTable) {
        self.custom_isa = table;
    }

    /// Reset registers, PC, flags, pipeline latches, and counters (preserves loaded `imem` and `breakpoints`).
    pub fn reset(&mut self) {
        self.regs = [0; 8];
        self.pc = 0;
        self.flags = CpuFlags::default();
        self.halted = false;
        self.stats = CpuStats::default();
        self.if_ex = None;
        self.ex_wb = None;
    }

    /// Full reset including clearing RAM and MMIO bus.
    pub fn hard_reset(&mut self) {
        self.reset();
        self.ram.fill(0);
        self.mmio = MmioBus::new();
    }

    /// Read register `r` (`0..=7`).
    #[inline]
    pub fn reg(&self, r: u8) -> u16 {
        let idx = (r & 0x7) as usize;
        if self.r0_hardwired_zero && idx == 0 {
            0
        } else {
            self.regs[idx]
        }
    }

    /// Write register `r` (`0..=7`), honoring `r0_hardwired_zero`.
    #[inline]
    pub fn set_reg(&mut self, r: u8, value: u16) {
        let idx = (r & 0x7) as usize;
        if !(self.r0_hardwired_zero && idx == 0) {
            self.regs[idx] = value;
        }
    }

    /// Read a 16-bit little-endian word from RAM or MMIO.
    pub fn read_mem_u16(&mut self, addr: u16) -> u16 {
        if addr >= self.mmio_base {
            return self.mmio.read(addr);
        }
        let a = addr as usize;
        let lo = self.ram[a];
        let hi = self.ram[(a + 1) & 0xFFFF];
        u16::from_le_bytes([lo, hi])
    }

    /// Peek a 16-bit little-endian word from RAM/MMIO without mutating read queues.
    pub fn peek_mem_u16(&self, addr: u16) -> u16 {
        if addr >= self.mmio_base {
            return self.mmio.get_reg(addr);
        }
        let a = addr as usize;
        let lo = self.ram[a];
        let hi = self.ram[(a + 1) & 0xFFFF];
        u16::from_le_bytes([lo, hi])
    }

    /// Write a 16-bit little-endian word to RAM or MMIO.
    pub fn write_mem_u16(&mut self, addr: u16, value: u16) {
        if addr >= self.mmio_base {
            self.mmio.write(self.stats.cycles, addr, value);
            return;
        }
        let a = addr as usize;
        let bytes = value.to_le_bytes();
        self.ram[a] = bytes[0];
        self.ram[(a + 1) & 0xFFFF] = bytes[1];
    }

    pub fn add_breakpoint(&mut self, pc: u16) {
        self.breakpoints.insert(pc);
    }

    pub fn remove_breakpoint(&mut self, pc: u16) {
        self.breakpoints.remove(&pc);
    }

    pub fn snapshot(&self) -> Bl16Snapshot {
        Bl16Snapshot {
            regs: self.regs,
            pc: self.pc,
            flags: self.flags,
            halted: self.halted,
            ram: self.ram.clone(),
            mmio: self.mmio.clone(),
            stats: self.stats,
            if_ex: self.if_ex,
            ex_wb: self.ex_wb,
        }
    }

    pub fn restore(&mut self, snap: &Bl16Snapshot) {
        self.regs = snap.regs;
        self.pc = snap.pc;
        self.flags = snap.flags;
        self.halted = snap.halted;
        self.ram = snap.ram.clone();
        self.mmio = snap.mmio.clone();
        self.stats = snap.stats;
        self.if_ex = snap.if_ex;
        self.ex_wb = snap.ex_wb;
    }

    /// Execute exactly one clock cycle.
    pub fn step(&mut self) -> CpuStopReason {
        if self.halted {
            return CpuStopReason::Halted;
        }
        match self.mode {
            CpuMode::SingleCycle => self.step_single_cycle(),
            CpuMode::Pipelined3Stage => self.step_pipelined(),
        }
    }

    /// Run until `HALT`, a breakpoint is hit, or `max_cycles` elapse.
    pub fn run(&mut self, max_cycles: u64) -> CpuStopReason {
        for _ in 0..max_cycles {
            if self.halted {
                return CpuStopReason::Halted;
            }
            let reason = self.step();
            match reason {
                CpuStopReason::Running => {}
                other => return other,
            }
            if !self.halted && self.breakpoints.contains(&self.pc) {
                return CpuStopReason::Breakpoint(self.pc);
            }
        }
        if self.halted {
            CpuStopReason::Halted
        } else {
            CpuStopReason::CycleLimit
        }
    }

    fn fetch_word(&self, pc: u16) -> u16 {
        self.imem
            .get(pc as usize)
            .copied()
            .unwrap_or_else(|| Bl16Instruction::Halt.encode())
    }

    fn step_single_cycle(&mut self) -> CpuStopReason {
        let cur_pc = self.pc;
        let word = self.fetch_word(cur_pc);
        let instr = Bl16Instruction::decode(word).unwrap_or(Bl16Instruction::Halt);

        self.stats.cycles += 1;
        self.stats.instructions_retired += 1;

        let next_pc = self.execute_instruction(cur_pc, instr, None);
        self.pc = next_pc;

        if self.halted {
            CpuStopReason::Halted
        } else {
            CpuStopReason::Running
        }
    }

    /// 3-Stage Pipeline (`IF` -> `EX` -> `WB`):
    /// - `WB`: commits `ex_wb` register writeback & retirement.
    /// - `EX`: executes `if_ex` using forwarding from `ex_wb` (with load-use 1-cycle stall).
    /// - `IF`: fetches next instruction at `pc`, unless stalled or flushed by a taken branch/jump.
    fn step_pipelined(&mut self) -> CpuStopReason {
        self.stats.cycles += 1;

        // 1. Capture previous EX/WB latch for forwarding & commit WB stage.
        let prev_ex_wb = self.ex_wb.take();
        if let Some(wb) = prev_ex_wb {
            if let Some(rd) = wb.rd {
                self.set_reg(rd, wb.value);
            }
            self.stats.instructions_retired += 1;
            if wb.is_halt {
                self.halted = true;
                self.if_ex = None;
                return CpuStopReason::Halted;
            }
        }

        // 2. Check load-use data hazard between the just-committed load (in previous cycle's EX)
        //    Actually, classic load-use hazard occurs when a Load in EX/WB has NOT yet produced data
        //    by the start of EX — we detect it when `prev_ex_wb` was a load targeting a source reg
        //    of `if_ex` and insert a 1-cycle bubble in EX while holding IF/EX!
        if let (Some(wb), Some(ex)) = (prev_ex_wb, self.if_ex) {
            if wb.is_load {
                if let Some(load_rd) = wb.rd {
                    if load_rd != 0 && instr_reads_reg(ex.instr, load_rd) {
                        // Insert bubble into EX/WB, freeze IF/EX and PC for 1 cycle.
                        self.stats.stall_cycles += 1;
                        self.ex_wb = None;
                        return CpuStopReason::Running;
                    }
                }
            }
        }

        // 3. Execute stage (EX) on `if_ex` with forwarding from `prev_ex_wb` (already written to regs
        //    above, so count forwarding event whenever `prev_ex_wb.rd` matches a source reg).
        let mut branch_redirect: Option<u16> = None;
        let mut new_ex_wb: Option<ExWbLatch> = None;

        if let Some(ex) = self.if_ex.take() {
            if let Some(wb) = prev_ex_wb {
                if let Some(wb_rd) = wb.rd {
                    if wb_rd != 0 && instr_reads_reg(ex.instr, wb_rd) {
                        self.stats.forwarding_events += 1;
                    }
                }
            }

            let mut wb_capture: Option<ExWbLatch> = None;
            let computed_next_pc = self.execute_instruction(ex.pc, ex.instr, Some(&mut wb_capture));

            // If control flow changed away from `ex.pc + 1`, flush the speculative IF fetch!
            if computed_next_pc != ex.pc.wrapping_add(1) && !matches!(ex.instr, Bl16Instruction::Halt) {
                branch_redirect = Some(computed_next_pc);
                self.stats.flush_cycles += 1;
            }

            new_ex_wb = wb_capture;
        }

        self.ex_wb = new_ex_wb;

        // 4. Fetch stage (IF)
        if let Some(target_pc) = branch_redirect {
            self.pc = target_pc;
            self.if_ex = None; // squashed wrong-path fetch
        } else if self.ex_wb.map(|w| w.is_halt).unwrap_or(false) {
            // Stop fetching once HALT enters WB
            self.if_ex = None;
        } else {
            let fetch_pc = self.pc;
            let word = self.fetch_word(fetch_pc);
            let instr = Bl16Instruction::decode(word).unwrap_or(Bl16Instruction::Halt);
            self.if_ex = Some(IfExLatch {
                pc: fetch_pc,
                word,
                instr,
            });
            self.pc = fetch_pc.wrapping_add(1);
        }

        CpuStopReason::Running
    }

    /// Execute one decoded instruction.
    ///
    /// When `wb_out` is `None` (single-cycle mode), register writes and `halted` apply immediately.
    /// When `wb_out` is `Some(&mut slot)` (pipelined mode), register writes and `halted` are
    /// deferred into the `EX/WB` latch.
    fn execute_instruction(
        &mut self,
        cur_pc: u16,
        instr: Bl16Instruction,
        wb_out: Option<&mut Option<ExWbLatch>>,
    ) -> u16 {
        let mut next_pc = cur_pc.wrapping_add(1);
        let mut wb_rd: Option<u8> = None;
        let mut wb_val: u16 = 0;
        let mut is_load = false;
        let mut is_halt = false;

        match instr {
            Bl16Instruction::Alu { rd, rs1, rs2, func } => {
                let a = self.reg(rs1);
                let b = self.reg(rs2);
                let (res, flags) = eval_alu(a, b, func);
                self.flags = flags;
                wb_rd = Some(rd);
                wb_val = res;
            }
            Bl16Instruction::Addi { rd, rs1, imm6 } => {
                let a = self.reg(rs1);
                let b = (imm6 as i16) as u16;
                let (res, flags) = eval_alu(a, b, Bl16AluFunc::Add);
                self.flags = flags;
                wb_rd = Some(rd);
                wb_val = res;
            }
            Bl16Instruction::Lui { rd, imm9 } => {
                wb_rd = Some(rd);
                wb_val = (imm9 & 0x1FF) << 7;
            }
            Bl16Instruction::Load { rd, rs1, imm6 } => {
                let addr = self.reg(rs1).wrapping_add((imm6 as i16) as u16);
                let val = self.read_mem_u16(addr);
                wb_rd = Some(rd);
                wb_val = val;
                is_load = true;
            }
            Bl16Instruction::Store { rs2, rs1, imm6 } => {
                let addr = self.reg(rs1).wrapping_add((imm6 as i16) as u16);
                let val = self.reg(rs2);
                self.write_mem_u16(addr, val);
            }
            Bl16Instruction::Branch { cond, offset9 } => {
                if self.flags.matches_branch(cond) {
                    next_pc = cur_pc.wrapping_add(offset9 as u16);
                    self.stats.branches_taken += 1;
                }
            }
            Bl16Instruction::Jal { rd, offset9 } => {
                wb_rd = Some(rd);
                wb_val = cur_pc.wrapping_add(1);
                next_pc = cur_pc.wrapping_add(offset9 as u16);
                self.stats.branches_taken += 1;
            }
            Bl16Instruction::Jalr { rd, rs1, imm6 } => {
                let target = self.reg(rs1).wrapping_add((imm6 as i16) as u16);
                wb_rd = Some(rd);
                wb_val = cur_pc.wrapping_add(1);
                next_pc = target;
                self.stats.branches_taken += 1;
            }
            Bl16Instruction::In { rd, rs1, imm6 } => {
                let port = self.reg(rs1).wrapping_add((imm6 as i16) as u16);
                let val = self.mmio.read(port);
                wb_rd = Some(rd);
                wb_val = val;
                is_load = true;
            }
            Bl16Instruction::Out { rs2, rs1, imm6 } => {
                let port = self.reg(rs1).wrapping_add((imm6 as i16) as u16);
                let val = self.reg(rs2);
                self.mmio.write(self.stats.cycles, port, val);
            }
            Bl16Instruction::Halt => {
                is_halt = true;
                next_pc = cur_pc;
            }
            Bl16Instruction::Custom { slot, payload } => {
                self.stats.custom_ops_executed += 1;
                let mut temp_regs = self.regs;
                if self.r0_hardwired_zero {
                    temp_regs[0] = 0;
                }
                let mut temp_flags = self.flags;
                if let Some(rd) = default_custom_op(slot, payload, &mut temp_regs, &mut temp_flags)
                {
                    self.flags = temp_flags;
                    wb_rd = Some(rd);
                    wb_val = temp_regs[rd as usize];
                }
            }
        }

        match wb_out {
            None => {
                if let Some(rd) = wb_rd {
                    self.set_reg(rd, wb_val);
                }
                if is_halt {
                    self.halted = true;
                }
            }
            Some(slot) => {
                *slot = Some(ExWbLatch {
                    pc: cur_pc,
                    rd: wb_rd,
                    value: wb_val,
                    is_load,
                    is_halt,
                });
            }
        }

        next_pc
    }
}

fn eval_alu(a: u16, b: u16, func: Bl16AluFunc) -> (u16, CpuFlags) {
    let mut flags = CpuFlags::default();
    let res = match func {
        Bl16AluFunc::Add => {
            let sum = (a as u32) + (b as u32);
            let r = sum as u16;
            flags.c = sum > 0xFFFF;
            flags.v = ((!(a ^ b)) & (a ^ r) & 0x8000) != 0;
            r
        }
        Bl16AluFunc::Sub => {
            let r = a.wrapping_sub(b);
            flags.c = a >= b; // hardware adder carry-out of a + (~b) + 1
            flags.v = ((a ^ b) & (a ^ r) & 0x8000) != 0;
            r
        }
        Bl16AluFunc::And => a & b,
        Bl16AluFunc::Or => a | b,
        Bl16AluFunc::Xor => a ^ b,
        Bl16AluFunc::Shl => {
            let sh = (b & 0xF) as u32;
            if sh > 0 {
                flags.c = ((a >> (16 - sh)) & 1) != 0;
            }
            a.wrapping_shl(sh)
        }
        Bl16AluFunc::Shr => {
            let sh = (b & 0xF) as u32;
            if sh > 0 {
                flags.c = ((a >> (sh - 1)) & 1) != 0;
            }
            a.wrapping_shr(sh)
        }
        Bl16AluFunc::Slt => {
            if (a as i16) < (b as i16) {
                1
            } else {
                0
            }
        }
    };
    flags.z = res == 0;
    flags.n = (res & 0x8000) != 0;
    (res, flags)
}

fn instr_reads_reg(instr: Bl16Instruction, reg: u8) -> bool {
    match instr {
        Bl16Instruction::Alu { rs1, rs2, .. } => rs1 == reg || rs2 == reg,
        Bl16Instruction::Addi { rs1, .. }
        | Bl16Instruction::Load { rs1, .. }
        | Bl16Instruction::Jalr { rs1, .. }
        | Bl16Instruction::In { rs1, .. } => rs1 == reg,
        Bl16Instruction::Store { rs2, rs1, .. } | Bl16Instruction::Out { rs2, rs1, .. } => {
            rs1 == reg || rs2 == reg
        }
        Bl16Instruction::Custom { payload, .. } => {
            let rs1 = ((payload >> 6) & 0x7) as u8;
            let rs2 = ((payload >> 3) & 0x7) as u8;
            rs1 == reg || rs2 == reg
        }
        Bl16Instruction::Lui { .. }
        | Bl16Instruction::Jal { .. }
        | Bl16Instruction::Branch { .. }
        | Bl16Instruction::Halt => false,
    }
}
