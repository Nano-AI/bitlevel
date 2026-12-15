//! Cycle-accurate `BitPIO` 9-instruction deterministic pin-timing state-machine engine
//! (RP2040 PIO / TI PRU inspired) for Tier 6 Protocol Emulator ASIC execution.
//!
//! Features:
//! - 1-cycle determinism per instruction with inline `[delay]` (0..=31) stall cycles
//! - Simultaneous `.side()` side-set pin updates (optional or mandatory, pin value or pindir mode)
//! - 32-bit `OSR` & `ISR` shift registers with configurable shift direction & autopull/autopush
//! - Configurable `TX` & `RX` FIFOs, scratch registers `X`/`Y`, `wrap`/`wrap_target` zero-cycle looping
//! - Tiny Tapeout pinout (`ui_in`, `uo_out`, `uio_in`, `uio_out`, `uio_oe`) with open-drain / tri-state
//!   wired resolution and external pull-ups (for I2C SDA/SCL, PS/2, etc.)
//! - Multi-SM lockstep execution (`BitPioBlock`) with shared 8 IRQ flags and live `WaveformTrace` capture.

use bitlevel_core::{
    BitPioInSrc, BitPioInstruction, BitPioJmpCond, BitPioMovDst, BitPioMovOp, BitPioMovSrc,
    BitPioOp, BitPioOutDst, BitPioProgram, BitPioSetDst, BitPioWaitSrc, LogicBit, LogicVec,
    WaveformTrace,
};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// Shift direction for `OSR` (OUT) and `ISR` (IN) shift registers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ShiftDir {
    #[default]
    Right,
    Left,
}

/// Pin window mappings for one `BitPIO` state machine (0..=7 map onto Tiny Tapeout 8-bit pins).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinMapping {
    /// Base pin index for `OUT pins` (0..=7).
    pub out_base: u8,
    /// Pin count for `OUT pins` (1..=8).
    pub out_count: u8,
    /// Base pin index for `SET pins` / `SET pindirs` (0..=7).
    pub set_base: u8,
    /// Pin count for `SET pins` (1..=5).
    pub set_count: u8,
    /// Base pin index for `IN pins` / `WAIT pin` (0..=7).
    pub in_base: u8,
    /// Base pin index for `.side()` updates (0..=7).
    pub sideset_base: u8,
    /// Number of side-set pins (matches program's `side_set_bits`).
    pub sideset_count: u8,
    /// If true, `.side()` drives `pindirs` (output enable, ideal for I2C open-drain!) instead of pin levels.
    pub sideset_pindirs: bool,
    /// Pin index tested by `JMP pin` (0..=7).
    pub jmp_pin: u8,
}

impl Default for PinMapping {
    fn default() -> Self {
        Self {
            out_base: 0,
            out_count: 8,
            set_base: 0,
            set_count: 5,
            in_base: 0,
            sideset_base: 0,
            sideset_count: 0,
            sideset_pindirs: false,
            jmp_pin: 0,
        }
    }
}

/// Configuration for a single `BitPIO` state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PioSmConfig {
    pub pins: PinMapping,
    pub out_shift_dir: ShiftDir,
    pub in_shift_dir: ShiftDir,
    pub autopull: bool,
    pub pull_threshold: u8,
    pub autopush: bool,
    pub push_threshold: u8,
    pub fifo_depth: usize,
    /// Integer clock divider (`1` = full system clock rate, `N` = execute 1 SM step every N cycles).
    pub clkdiv: u16,
    /// If true, `OUT`/`SET` drive the bidirectional `uio` bus (`uio_out`/`uio_oe`) instead of `uo_out`.
    pub use_uio_bus: bool,
    /// If true, `IN`/`WAIT pin`/`JMP pin` read from the resolved `uio` bus instead of `ui_in`.
    pub read_from_uio: bool,
}

impl Default for PioSmConfig {
    fn default() -> Self {
        Self {
            pins: PinMapping::default(),
            out_shift_dir: ShiftDir::Right,
            in_shift_dir: ShiftDir::Right,
            autopull: false,
            pull_threshold: 32,
            autopush: false,
            push_threshold: 32,
            fifo_depth: 8,
            clkdiv: 1,
            use_uio_bus: false,
            read_from_uio: false,
        }
    }
}

/// Tiny Tapeout-compatible 8-bit pin bundle (`ui_in`, `uo_out`, `uio_in`, `uio_out`, `uio_oe`)
/// with 4-state wired resolution on `uio` (for open-drain buses like I2C).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PioPinBus {
    /// Dedicated 8-bit external input pins (`ui_in`).
    pub ui_in: u8,
    /// Dedicated 8-bit ASIC output pins (`uo_out`).
    pub uo_out: u8,
    /// External device drive onto bidirectional `uio` pins (active where `ext_uio_oe` bit is 1).
    pub ext_uio_out: u8,
    /// External device output-enable mask onto `uio` pins.
    pub ext_uio_oe: u8,
    /// ASIC-driven values for `uio` pins.
    pub uio_out: u8,
    /// ASIC output-enable (`pindirs`) mask for `uio` pins (`1` = driving, `0` = high-Z).
    pub uio_oe: u8,
    /// External pull-up resistor bitmask on `uio` pins (resolves `Z` -> `1`, e.g., I2C SDA/SCL).
    pub uio_pullup: u8,
    /// Resolved 4-state levels on `uio[7:0]`.
    pub uio_resolved: [LogicBit; 8],
    /// Digital `uio_in` sampled by the ASIC from `uio_resolved` (`One` -> 1, else 0).
    pub uio_in: u8,
}

impl PioPinBus {
    pub fn new() -> Self {
        let mut bus = Self {
            uio_resolved: [LogicBit::Z; 8],
            ..Default::default()
        };
        bus.resolve_uio();
        bus
    }

    /// Resolve 4-state `uio_resolved` and digital `uio_in` from ASIC drivers, external drivers,
    /// and pull-up resistors via [`LogicBit::resolve_wired`].
    pub fn resolve_uio(&mut self) {
        let mut sampled = 0u8;
        for bit in 0..8 {
            let mask = 1u8 << bit;
            let asic_drv = if (self.uio_oe & mask) != 0 {
                LogicBit::from_bool((self.uio_out & mask) != 0)
            } else {
                LogicBit::Z
            };
            let ext_drv = if (self.ext_uio_oe & mask) != 0 {
                LogicBit::from_bool((self.ext_uio_out & mask) != 0)
            } else {
                LogicBit::Z
            };
            let strong = asic_drv.resolve_wired(ext_drv);
            let final_bit = if strong == LogicBit::Z {
                if (self.uio_pullup & mask) != 0 {
                    LogicBit::One
                } else {
                    LogicBit::Z
                }
            } else {
                strong
            };
            self.uio_resolved[bit] = final_bit;
            if final_bit == LogicBit::One {
                sampled |= mask;
            }
        }
        self.uio_in = sampled;
    }

    /// Return `uio_resolved` as an 8-bit 4-state [`LogicVec`].
    pub fn uio_logic_vec(&self) -> LogicVec {
        LogicVec::from_bits_lsb(self.uio_resolved.to_vec())
    }
}

/// Snapshot of a single `BitPIO` state machine for O(1) time-travel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PioSmSnapshot {
    pub pc: u8,
    pub x: u32,
    pub y: u32,
    pub osr: u32,
    pub isr: u32,
    pub osr_shift_count: u8,
    pub isr_shift_count: u8,
    pub delay_remaining: u8,
    pub tx_fifo: VecDeque<u32>,
    pub rx_fifo: VecDeque<u32>,
    pub out_pins: u8,
    pub pindirs: u8,
    pub enabled: bool,
    pub stalled: bool,
    pub pending_exec: Option<BitPioInstruction>,
    pub clkdiv_counter: u16,
    pub cycle: u64,
}

/// A single cycle-accurate `BitPIO` state machine.
#[derive(Debug, Clone)]
pub struct BitPioMachine {
    pub sm_index: u8,
    pub config: PioSmConfig,
    pub program: BitPioProgram,
    pub pc: u8,
    pub x: u32,
    pub y: u32,
    pub osr: u32,
    pub isr: u32,
    /// Bits shifted out of OSR since last pull (32 = empty).
    pub osr_shift_count: u8,
    /// Bits shifted into ISR since last push (0 = empty).
    pub isr_shift_count: u8,
    /// Remaining inline `[delay]` stall cycles from previous instruction.
    pub delay_remaining: u8,
    pub tx_fifo: VecDeque<u32>,
    pub rx_fifo: VecDeque<u32>,
    /// Driven pin output values for this SM (8-bit).
    pub out_pins: u8,
    /// Driven pin directions (`1` = output enabled, `0` = high-Z input) for this SM.
    pub pindirs: u8,
    pub enabled: bool,
    pub stalled: bool,
    pub pending_exec: Option<BitPioInstruction>,
    pub clkdiv_counter: u16,
    pub cycle: u64,
    pub trace: WaveformTrace,
}

impl BitPioMachine {
    /// Construct a new `BitPIO` state machine with a loaded [`BitPioProgram`].
    pub fn new(sm_index: u8, program: BitPioProgram, mut config: PioSmConfig) -> Self {
        if config.pins.sideset_count == 0 && program.side_set_bits > 0 {
            config.pins.sideset_count = program.side_set_bits;
        }
        Self {
            sm_index,
            config,
            program,
            pc: 0,
            x: 0,
            y: 0,
            osr: 0,
            isr: 0,
            osr_shift_count: 32, // starts empty
            isr_shift_count: 0,
            delay_remaining: 0,
            tx_fifo: VecDeque::new(),
            rx_fifo: VecDeque::new(),
            out_pins: 0,
            pindirs: 0xFF, // default output-enabled unless configured open-drain
            enabled: true,
            stalled: false,
            pending_exec: None,
            clkdiv_counter: 0,
            cycle: 0,
            trace: WaveformTrace::new(20),
        }
    }

    pub fn reset(&mut self) {
        self.pc = 0;
        self.x = 0;
        self.y = 0;
        self.osr = 0;
        self.isr = 0;
        self.osr_shift_count = 32;
        self.isr_shift_count = 0;
        self.delay_remaining = 0;
        self.tx_fifo.clear();
        self.rx_fifo.clear();
        self.out_pins = 0;
        self.pindirs = if self.config.use_uio_bus { 0x00 } else { 0xFF };
        self.stalled = false;
        self.pending_exec = None;
        self.clkdiv_counter = 0;
        self.cycle = 0;
        self.trace = WaveformTrace::new(20);
    }

    /// Push a 32-bit word into the TX FIFO (returns `false` if full).
    pub fn push_tx(&mut self, word: u32) -> bool {
        if self.tx_fifo.len() >= self.config.fifo_depth.max(1) {
            return false;
        }
        self.tx_fifo.push_back(word);
        true
    }

    /// Pop a 32-bit word from the RX FIFO.
    pub fn pop_rx(&mut self) -> Option<u32> {
        self.rx_fifo.pop_front()
    }

    pub fn snapshot(&self) -> PioSmSnapshot {
        PioSmSnapshot {
            pc: self.pc,
            x: self.x,
            y: self.y,
            osr: self.osr,
            isr: self.isr,
            osr_shift_count: self.osr_shift_count,
            isr_shift_count: self.isr_shift_count,
            delay_remaining: self.delay_remaining,
            tx_fifo: self.tx_fifo.clone(),
            rx_fifo: self.rx_fifo.clone(),
            out_pins: self.out_pins,
            pindirs: self.pindirs,
            enabled: self.enabled,
            stalled: self.stalled,
            pending_exec: self.pending_exec,
            clkdiv_counter: self.clkdiv_counter,
            cycle: self.cycle,
        }
    }

    pub fn restore(&mut self, snap: &PioSmSnapshot) {
        self.pc = snap.pc;
        self.x = snap.x;
        self.y = snap.y;
        self.osr = snap.osr;
        self.isr = snap.isr;
        self.osr_shift_count = snap.osr_shift_count;
        self.isr_shift_count = snap.isr_shift_count;
        self.delay_remaining = snap.delay_remaining;
        self.tx_fifo = snap.tx_fifo.clone();
        self.rx_fifo = snap.rx_fifo.clone();
        self.out_pins = snap.out_pins;
        self.pindirs = snap.pindirs;
        self.enabled = snap.enabled;
        self.stalled = snap.stalled;
        self.pending_exec = snap.pending_exec;
        self.clkdiv_counter = snap.clkdiv_counter;
        self.cycle = snap.cycle;
    }

    /// Step this standalone SM by 1 system clock cycle against a [`PioPinBus`] and shared 8-bit `irq_flags`.
    pub fn tick_with_bus(&mut self, bus: &mut PioPinBus, irq_flags: &mut u8) {
        if !self.enabled || self.program.instructions.is_empty() {
            self.cycle += 1;
            return;
        }

        let div = self.config.clkdiv.max(1);
        let should_step = self.clkdiv_counter == 0;
        self.clkdiv_counter = (self.clkdiv_counter + 1) % div;

        if should_step {
            let input_pins = if self.config.read_from_uio {
                bus.uio_in
            } else {
                bus.ui_in
            };
            self.execute_one_sm_cycle(input_pins, irq_flags);

            // Apply SM pin outputs to the Tiny Tapeout pin bus
            if self.config.use_uio_bus {
                bus.uio_out = self.out_pins;
                bus.uio_oe = self.pindirs;
                bus.resolve_uio();
            } else {
                bus.uo_out = self.out_pins;
            }
        }

        // Capture waveform signals
        let c = self.cycle;
        self.trace.record("clk", c, LogicVec::from_bit(LogicBit::One));
        self.trace
            .record("ui_in", c, LogicVec::from_u64(bus.ui_in as u64, 8));
        self.trace
            .record("uo_out", c, LogicVec::from_u64(bus.uo_out as u64, 8));
        self.trace
            .record("uio_out", c, LogicVec::from_u64(bus.uio_out as u64, 8));
        self.trace
            .record("uio_oe", c, LogicVec::from_u64(bus.uio_oe as u64, 8));
        self.trace.record("uio_bus", c, bus.uio_logic_vec());
        self.trace
            .record("pc", c, LogicVec::from_u64(self.pc as u64, 5));

        self.cycle += 1;
    }

    /// Execute one SM clock tick (handling delay countdown, side-set, instruction semantics, and wrap).
    pub(crate) fn execute_one_sm_cycle(&mut self, input_pins: u8, irq_flags: &mut u8) {
        // 1. If previous instruction had inline `[delay]`, burn one delay cycle without fetching.
        if self.delay_remaining > 0 {
            self.delay_remaining -= 1;
            self.stalled = false;
            return;
        }

        // 2. Fetch instruction (either from pending `OUT/MOV EXEC` or `program.instructions[pc]`).
        let (instr, from_exec) = if let Some(exec_i) = self.pending_exec.take() {
            (exec_i, true)
        } else {
            let Some(&i) = self.program.instructions.get(self.pc as usize) else {
                self.pc = self.program.wrap_target;
                return;
            };
            (i, false)
        };

        // 3. Apply `.side()` simultaneously on the instruction's execution cycle (RP2040 PIO semantics:
        //    side-set applies even if the instruction stalls, e.g., on WAIT/PULL!).
        if let Some(side_val) = instr.side_set {
            self.apply_side_set(side_val);
        }

        // 4. Execute instruction operation.
        let mut pc_modified = false;
        let mut stalled_now = false;

        match instr.op {
            BitPioOp::Jmp { cond, target } => {
                let take = match cond {
                    BitPioJmpCond::Always => true,
                    BitPioJmpCond::XZero => self.x == 0,
                    BitPioJmpCond::XDecNonZero => {
                        let was_nz = self.x != 0;
                        self.x = self.x.wrapping_sub(1);
                        was_nz
                    }
                    BitPioJmpCond::YZero => self.y == 0,
                    BitPioJmpCond::YDecNonZero => {
                        let was_nz = self.y != 0;
                        self.y = self.y.wrapping_sub(1);
                        was_nz
                    }
                    BitPioJmpCond::XNotEqY => self.x != self.y,
                    BitPioJmpCond::PinHigh => {
                        ((input_pins >> (self.config.pins.jmp_pin & 7)) & 1) != 0
                    }
                    BitPioJmpCond::OsrNotEmpty => {
                        self.osr_shift_count < self.effective_pull_threshold()
                    }
                };
                if take {
                    self.pc = target;
                    pc_modified = true;
                }
            }

            BitPioOp::Wait {
                polarity,
                src,
                index,
            } => {
                let cond_met = match src {
                    BitPioWaitSrc::Gpio => {
                        let bit = ((input_pins >> (index & 7)) & 1) != 0;
                        bit == polarity
                    }
                    BitPioWaitSrc::Pin => {
                        let pin = (self.config.pins.in_base.wrapping_add(index)) & 7;
                        let bit = ((input_pins >> pin) & 1) != 0;
                        bit == polarity
                    }
                    BitPioWaitSrc::Irq => {
                        let irq_idx = resolve_irq_index(index, self.sm_index);
                        let is_set = (*irq_flags & (1u8 << irq_idx)) != 0;
                        if is_set == polarity {
                            // Waiting for IRQ == 1 clears the flag upon waking (RP2040 PIO semantics)
                            if polarity {
                                *irq_flags &= !(1u8 << irq_idx);
                            }
                            true
                        } else {
                            false
                        }
                    }
                };
                if !cond_met {
                    stalled_now = true;
                }
            }

            BitPioOp::In { src, bit_count } => {
                let count = normalize_bit_count(bit_count);
                let src_val: u32 = match src {
                    BitPioInSrc::Pins => {
                        rotate_right_u8(input_pins, self.config.pins.in_base & 7) as u32
                    }
                    BitPioInSrc::X => self.x,
                    BitPioInSrc::Y => self.y,
                    BitPioInSrc::Null => 0,
                    BitPioInSrc::Isr => self.isr,
                    BitPioInSrc::Osr => self.osr,
                };
                let mask = bit_mask_u32(count);
                let bits = src_val & mask;
                self.isr = match self.config.in_shift_dir {
                    ShiftDir::Right => {
                        if count >= 32 {
                            bits
                        } else {
                            (self.isr >> count) | (bits << (32 - count))
                        }
                    }
                    ShiftDir::Left => {
                        if count >= 32 {
                            bits
                        } else {
                            (self.isr << count) | bits
                        }
                    }
                };
                self.isr_shift_count = self.isr_shift_count.saturating_add(count).min(32);

                if self.config.autopush
                    && self.isr_shift_count >= self.effective_push_threshold()
                {
                    if self.rx_fifo.len() < self.config.fifo_depth.max(1) {
                        self.rx_fifo.push_back(self.isr);
                        self.isr = 0;
                        self.isr_shift_count = 0;
                    } else {
                        stalled_now = true;
                    }
                }
            }

            BitPioOp::Out { dst, bit_count } => {
                let count = normalize_bit_count(bit_count);
                if self.config.autopull
                    && self.osr_shift_count >= self.effective_pull_threshold()
                {
                    if let Some(word) = self.tx_fifo.pop_front() {
                        self.osr = word;
                        self.osr_shift_count = 0;
                    } else {
                        stalled_now = true;
                    }
                }

                if !stalled_now {
                    let mask = bit_mask_u32(count);
                    let shifted = match self.config.out_shift_dir {
                        ShiftDir::Right => {
                            let v = self.osr & mask;
                            self.osr = if count >= 32 { 0 } else { self.osr >> count };
                            v
                        }
                        ShiftDir::Left => {
                            let v = if count >= 32 {
                                self.osr
                            } else {
                                self.osr >> (32 - count)
                            };
                            self.osr = if count >= 32 { 0 } else { self.osr << count };
                            v
                        }
                    };
                    self.osr_shift_count = self.osr_shift_count.saturating_add(count).min(32);

                    match dst {
                        BitPioOutDst::Pins => {
                            self.write_pin_window(
                                self.config.pins.out_base,
                                self.config.pins.out_count,
                                shifted as u8,
                                false,
                            );
                        }
                        BitPioOutDst::PinDirs => {
                            self.write_pin_window(
                                self.config.pins.out_base,
                                self.config.pins.out_count,
                                shifted as u8,
                                true,
                            );
                        }
                        BitPioOutDst::X => self.x = shifted,
                        BitPioOutDst::Y => self.y = shifted,
                        BitPioOutDst::Null => {}
                        BitPioOutDst::Pc => {
                            self.pc = (shifted & 0x1F) as u8;
                            pc_modified = true;
                        }
                        BitPioOutDst::Isr => {
                            self.isr = shifted;
                            self.isr_shift_count = count;
                        }
                        BitPioOutDst::Exec => {
                            if let Some(decoded) = decode_bitpio_word(
                                shifted as u16,
                                self.program.side_set_bits,
                                self.program.side_set_opt,
                            ) {
                                self.pending_exec = Some(decoded);
                            }
                        }
                    }
                }
            }

            BitPioOp::Push { if_full, block } => {
                let threshold_met =
                    !if_full || self.isr_shift_count >= self.effective_push_threshold();
                if threshold_met {
                    if self.rx_fifo.len() < self.config.fifo_depth.max(1) {
                        self.rx_fifo.push_back(self.isr);
                        self.isr = 0;
                        self.isr_shift_count = 0;
                    } else if block {
                        stalled_now = true;
                    }
                }
            }

            BitPioOp::Pull { if_empty, block } => {
                let threshold_met =
                    !if_empty || self.osr_shift_count >= self.effective_pull_threshold();
                if threshold_met {
                    if let Some(word) = self.tx_fifo.pop_front() {
                        self.osr = word;
                        self.osr_shift_count = 0;
                    } else if block {
                        stalled_now = true;
                    } else {
                        // Non-blocking pull from empty TX FIFO copies X into OSR (RP2040 spec)
                        self.osr = self.x;
                        self.osr_shift_count = 0;
                    }
                }
            }

            BitPioOp::Mov { dst, op, src } => {
                let raw: u32 = match src {
                    BitPioMovSrc::Pins => {
                        rotate_right_u8(input_pins, self.config.pins.in_base & 7) as u32
                    }
                    BitPioMovSrc::X => self.x,
                    BitPioMovSrc::Y => self.y,
                    BitPioMovSrc::Null => 0,
                    BitPioMovSrc::Status => {
                        if self.tx_fifo.is_empty() {
                            0xFFFF_FFFF
                        } else {
                            0
                        }
                    }
                    BitPioMovSrc::Isr => self.isr,
                    BitPioMovSrc::Osr => self.osr,
                };
                let val = match op {
                    BitPioMovOp::None => raw,
                    BitPioMovOp::Invert => !raw,
                    BitPioMovOp::BitReverse => raw.reverse_bits(),
                };
                match dst {
                    BitPioMovDst::Pins => {
                        self.write_pin_window(
                            self.config.pins.out_base,
                            self.config.pins.out_count,
                            val as u8,
                            false,
                        );
                    }
                    BitPioMovDst::X => self.x = val,
                    BitPioMovDst::Y => self.y = val,
                    BitPioMovDst::Pc => {
                        self.pc = (val & 0x1F) as u8;
                        pc_modified = true;
                    }
                    BitPioMovDst::Isr => {
                        self.isr = val;
                        self.isr_shift_count = 0;
                    }
                    BitPioMovDst::Osr => {
                        self.osr = val;
                        self.osr_shift_count = 0;
                    }
                    BitPioMovDst::Exec => {
                        if let Some(decoded) = decode_bitpio_word(
                            val as u16,
                            self.program.side_set_bits,
                            self.program.side_set_opt,
                        ) {
                            self.pending_exec = Some(decoded);
                        }
                    }
                }
            }

            BitPioOp::Irq { clear, wait, index } => {
                let irq_idx = resolve_irq_index(index, self.sm_index);
                let mask = 1u8 << irq_idx;
                if clear {
                    *irq_flags &= !mask;
                } else if wait {
                    if (*irq_flags & mask) == 0 {
                        // First time: set flag and stall until another SM clears it
                        *irq_flags |= mask;
                        stalled_now = true;
                    } else if self.stalled {
                        // Still waiting for flag to clear
                        stalled_now = true;
                    } else {
                        *irq_flags |= mask;
                        stalled_now = true;
                    }
                } else {
                    *irq_flags |= mask;
                }
            }

            BitPioOp::Set { dst, value } => {
                let v = (value & 0x1F) as u32;
                match dst {
                    BitPioSetDst::Pins => {
                        self.write_pin_window(
                            self.config.pins.set_base,
                            self.config.pins.set_count,
                            v as u8,
                            false,
                        );
                    }
                    BitPioSetDst::PinDirs => {
                        self.write_pin_window(
                            self.config.pins.set_base,
                            self.config.pins.set_count,
                            v as u8,
                            true,
                        );
                    }
                    BitPioSetDst::X => self.x = v,
                    BitPioSetDst::Y => self.y = v,
                }
            }
        }

        self.stalled = stalled_now;

        if stalled_now {
            return;
        }

        // 5. Schedule inline `[delay]` cycles (0 means next instruction runs on the very next cycle).
        self.delay_remaining = instr.delay;

        // 6. Advance PC with zero-overhead `wrap` -> `wrap_target` hardware loop.
        if !from_exec && !pc_modified {
            let wrap = self
                .program
                .wrap
                .min((self.program.instructions.len().saturating_sub(1)) as u8);
            if self.pc == wrap {
                self.pc = self.program.wrap_target;
            } else {
                self.pc = (self.pc + 1) % (self.program.instructions.len().max(1) as u8);
            }
        }
    }

    fn apply_side_set(&mut self, val: u8) {
        let count = self.config.pins.sideset_count;
        if count == 0 {
            return;
        }
        self.write_pin_window(
            self.config.pins.sideset_base,
            count,
            val,
            self.config.pins.sideset_pindirs,
        );
    }

    fn write_pin_window(&mut self, base: u8, count: u8, val: u8, is_pindirs: bool) {
        let target = if is_pindirs {
            &mut self.pindirs
        } else {
            &mut self.out_pins
        };
        let n = count.min(8);
        for i in 0..n {
            let pin = (base.wrapping_add(i)) & 7;
            let bit = (val >> i) & 1;
            if bit != 0 {
                *target |= 1u8 << pin;
            } else {
                *target &= !(1u8 << pin);
            }
        }
    }

    fn effective_pull_threshold(&self) -> u8 {
        if self.config.pull_threshold == 0 || self.config.pull_threshold > 32 {
            32
        } else {
            self.config.pull_threshold
        }
    }

    fn effective_push_threshold(&self) -> u8 {
        if self.config.push_threshold == 0 || self.config.push_threshold > 32 {
            32
        } else {
            self.config.push_threshold
        }
    }
}

/// Snapshot of an entire multi-SM [`BitPioBlock`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BitPioBlockSnapshot {
    pub sms: Vec<PioSmSnapshot>,
    pub irq_flags: u8,
    pub bus: PioPinBus,
    pub cycle: u64,
}

/// Multi-State-Machine lockstep `BitPIO` ASIC block with shared 8 IRQ flags, Tiny Tapeout pinout,
/// open-drain bus resolution, and live [`WaveformTrace`] capture.
#[derive(Debug, Clone)]
pub struct BitPioBlock {
    pub sms: Vec<BitPioMachine>,
    pub irq_flags: u8,
    pub bus: PioPinBus,
    pub cycle: u64,
    pub trace: WaveformTrace,
}

impl BitPioBlock {
    pub fn new() -> Self {
        Self {
            sms: Vec::new(),
            irq_flags: 0,
            bus: PioPinBus::new(),
            cycle: 0,
            trace: WaveformTrace::new(20),
        }
    }

    /// Add a state machine to the block and return its SM index.
    pub fn add_sm(&mut self, program: BitPioProgram, config: PioSmConfig) -> usize {
        let idx = self.sms.len();
        let mut sm = BitPioMachine::new(idx as u8, program, config);
        if config.use_uio_bus {
            sm.pindirs = 0x00; // Start released (high-Z) for open-drain buses
        }
        self.sms.push(sm);
        idx
    }

    /// Configure external pull-up mask on `uio[7:0]` (e.g., `0b11` for I2C SDA=bit0, SCL=bit1).
    pub fn set_uio_pullup(&mut self, mask: u8) {
        self.bus.uio_pullup = mask;
        self.bus.resolve_uio();
    }

    /// Drive external input pins (`ui_in`).
    pub fn set_ui_in(&mut self, val: u8) {
        self.bus.ui_in = val;
    }

    /// Drive external bidirectional pins (`ext_uio_out` where `ext_uio_oe` bit = 1).
    pub fn set_external_uio(&mut self, out: u8, oe: u8) {
        self.bus.ext_uio_out = out;
        self.bus.ext_uio_oe = oe;
        self.bus.resolve_uio();
    }

    pub fn snapshot(&self) -> BitPioBlockSnapshot {
        BitPioBlockSnapshot {
            sms: self.sms.iter().map(|s| s.snapshot()).collect(),
            irq_flags: self.irq_flags,
            bus: self.bus,
            cycle: self.cycle,
        }
    }

    pub fn restore(&mut self, snap: &BitPioBlockSnapshot) {
        for (sm, s) in self.sms.iter_mut().zip(&snap.sms) {
            sm.restore(s);
        }
        self.irq_flags = snap.irq_flags;
        self.bus = snap.bus;
        self.cycle = snap.cycle;
    }

    /// Execute all enabled state machines in lockstep for one system clock cycle.
    pub fn tick(&mut self) {
        // Resolve current bus inputs before sampling
        self.bus.resolve_uio();
        let sampled_ui_in = self.bus.ui_in;
        let sampled_uio_in = self.bus.uio_in;

        // Step every enabled SM in lockstep
        for sm in &mut self.sms {
            if !sm.enabled || sm.program.instructions.is_empty() {
                continue;
            }
            let div = sm.config.clkdiv.max(1);
            let should_step = sm.clkdiv_counter == 0;
            sm.clkdiv_counter = (sm.clkdiv_counter + 1) % div;
            if should_step {
                let in_pins = if sm.config.read_from_uio {
                    sampled_uio_in
                } else {
                    sampled_ui_in
                };
                sm.execute_one_sm_cycle(in_pins, &mut self.irq_flags);
            }
            sm.cycle = self.cycle + 1;
        }

        // Combine pin outputs from all SMs onto Tiny Tapeout pinout:
        // Higher-numbered SM has priority on overlapping `uo_out` pins; `uio` resolves wired-OR/open-drain.
        let mut uo_out = 0u8;
        let mut uio_resolved_asic = [LogicBit::Z; 8];
        let mut uio_oe_any = 0u8;
        let mut uio_out_combined = 0u8;

        for sm in &self.sms {
            if !sm.enabled {
                continue;
            }
            if sm.config.use_uio_bus {
                for (bit, resolved) in uio_resolved_asic.iter_mut().enumerate() {
                    let mask = 1u8 << bit;
                    if (sm.pindirs & mask) != 0 {
                        let drv = LogicBit::from_bool((sm.out_pins & mask) != 0);
                        *resolved = resolved.resolve_wired(drv);
                        uio_oe_any |= mask;
                        if drv == LogicBit::One {
                            uio_out_combined |= mask;
                        } else {
                            uio_out_combined &= !mask;
                        }
                    }
                }
            } else {
                // Only merge pins that this SM actively enables (`pindirs`)
                uo_out = (uo_out & !sm.pindirs) | (sm.out_pins & sm.pindirs);
            }
        }

        self.bus.uo_out = uo_out;
        self.bus.uio_oe = uio_oe_any;
        self.bus.uio_out = uio_out_combined;
        self.bus.resolve_uio();

        // Preserve any multi-SM contention (`X`) on `uio_resolved`
        for (bit, &resolved) in uio_resolved_asic.iter().enumerate() {
            if resolved == LogicBit::X {
                self.bus.uio_resolved[bit] = LogicBit::X;
            }
        }

        // Record waveform trace
        let c = self.cycle;
        self.trace.record("clk", c, LogicVec::from_bit(LogicBit::One));
        self.trace
            .record("ui_in", c, LogicVec::from_u64(self.bus.ui_in as u64, 8));
        self.trace
            .record("uo_out", c, LogicVec::from_u64(self.bus.uo_out as u64, 8));
        self.trace
            .record("uio_out", c, LogicVec::from_u64(self.bus.uio_out as u64, 8));
        self.trace
            .record("uio_oe", c, LogicVec::from_u64(self.bus.uio_oe as u64, 8));
        self.trace.record("uio_bus", c, self.bus.uio_logic_vec());
        self.trace
            .record("irq", c, LogicVec::from_u64(self.irq_flags as u64, 8));
        for (i, sm) in self.sms.iter().enumerate() {
            self.trace.record(
                &format!("sm{i}_pc"),
                c,
                LogicVec::from_u64(sm.pc as u64, 5),
            );
        }

        self.cycle += 1;
    }

    /// Run for `n` clock cycles.
    pub fn run_cycles(&mut self, n: u64) {
        for _ in 0..n {
            self.tick();
        }
    }
}

impl Default for BitPioBlock {
    fn default() -> Self {
        Self::new()
    }
}

/// Decode a 16-bit encoded `BitPIO` instruction word back into a [`BitPioInstruction`].
pub fn decode_bitpio_word(
    word: u16,
    side_set_bits: u8,
    side_set_opt: bool,
) -> Option<BitPioInstruction> {
    let opcode = (word >> 13) & 0x7;
    let ds_field = ((word >> 8) & 0x1F) as u8;
    let low8 = (word & 0xFF) as u8;

    let reserved = side_set_bits + u8::from(side_set_opt);
    if reserved > 5 {
        return None;
    }
    let delay_bits = 5 - reserved;
    let delay_mask = (1u8 << delay_bits) - 1;
    let delay = ds_field & delay_mask;

    let side_set = if side_set_bits == 0 {
        None
    } else if side_set_opt {
        if (ds_field & (1 << 4)) != 0 {
            let mask = (1u8 << side_set_bits) - 1;
            Some((ds_field >> delay_bits) & mask)
        } else {
            None
        }
    } else {
        let mask = (1u8 << side_set_bits) - 1;
        Some((ds_field >> delay_bits) & mask)
    };

    let op = match opcode {
        0 => {
            let cond = match (low8 >> 5) & 0x7 {
                0 => BitPioJmpCond::Always,
                1 => BitPioJmpCond::XZero,
                2 => BitPioJmpCond::XDecNonZero,
                3 => BitPioJmpCond::YZero,
                4 => BitPioJmpCond::YDecNonZero,
                5 => BitPioJmpCond::XNotEqY,
                6 => BitPioJmpCond::PinHigh,
                _ => BitPioJmpCond::OsrNotEmpty,
            };
            BitPioOp::Jmp {
                cond,
                target: low8 & 0x1F,
            }
        }
        1 => {
            let polarity = ((low8 >> 7) & 1) != 0;
            let src = match (low8 >> 5) & 0x3 {
                0 => BitPioWaitSrc::Gpio,
                1 => BitPioWaitSrc::Pin,
                _ => BitPioWaitSrc::Irq,
            };
            BitPioOp::Wait {
                polarity,
                src,
                index: low8 & 0x1F,
            }
        }
        2 => {
            let src = match (low8 >> 5) & 0x7 {
                0 => BitPioInSrc::Pins,
                1 => BitPioInSrc::X,
                2 => BitPioInSrc::Y,
                3 => BitPioInSrc::Null,
                6 => BitPioInSrc::Isr,
                _ => BitPioInSrc::Osr,
            };
            BitPioOp::In {
                src,
                bit_count: low8 & 0x1F,
            }
        }
        3 => {
            let dst = match (low8 >> 5) & 0x7 {
                0 => BitPioOutDst::Pins,
                1 => BitPioOutDst::X,
                2 => BitPioOutDst::Y,
                3 => BitPioOutDst::Null,
                4 => BitPioOutDst::PinDirs,
                5 => BitPioOutDst::Pc,
                6 => BitPioOutDst::Isr,
                _ => BitPioOutDst::Exec,
            };
            BitPioOp::Out {
                dst,
                bit_count: low8 & 0x1F,
            }
        }
        4 => {
            let is_pull = ((low8 >> 7) & 1) != 0;
            let cond = ((low8 >> 6) & 1) != 0;
            let block = ((low8 >> 5) & 1) != 0;
            if is_pull {
                BitPioOp::Pull {
                    if_empty: cond,
                    block,
                }
            } else {
                BitPioOp::Push {
                    if_full: cond,
                    block,
                }
            }
        }
        5 => {
            let dst = match (low8 >> 5) & 0x7 {
                0 => BitPioMovDst::Pins,
                1 => BitPioMovDst::X,
                2 => BitPioMovDst::Y,
                4 => BitPioMovDst::Exec,
                5 => BitPioMovDst::Pc,
                6 => BitPioMovDst::Isr,
                _ => BitPioMovDst::Osr,
            };
            let op_m = match (low8 >> 3) & 0x3 {
                1 => BitPioMovOp::Invert,
                2 => BitPioMovOp::BitReverse,
                _ => BitPioMovOp::None,
            };
            let src = match low8 & 0x7 {
                0 => BitPioMovSrc::Pins,
                1 => BitPioMovSrc::X,
                2 => BitPioMovSrc::Y,
                3 => BitPioMovSrc::Null,
                5 => BitPioMovSrc::Status,
                6 => BitPioMovSrc::Isr,
                _ => BitPioMovSrc::Osr,
            };
            BitPioOp::Mov {
                dst,
                op: op_m,
                src,
            }
        }
        6 => BitPioOp::Irq {
            clear: ((low8 >> 6) & 1) != 0,
            wait: ((low8 >> 5) & 1) != 0,
            index: low8 & 0x1F,
        },
        _ => {
            let dst = match (low8 >> 5) & 0x7 {
                0 => BitPioSetDst::Pins,
                1 => BitPioSetDst::X,
                2 => BitPioSetDst::Y,
                _ => BitPioSetDst::PinDirs,
            };
            BitPioOp::Set {
                dst,
                value: low8 & 0x1F,
            }
        }
    };

    Some(BitPioInstruction {
        op,
        delay,
        side_set,
    })
}

fn normalize_bit_count(raw: u8) -> u8 {
    let c = raw & 0x1F;
    if c == 0 { 32 } else { c }
}

fn bit_mask_u32(count: u8) -> u32 {
    if count >= 32 {
        u32::MAX
    } else {
        (1u32 << count) - 1
    }
}

fn rotate_right_u8(val: u8, shift: u8) -> u8 {
    val.rotate_right((shift & 7) as u32)
}

fn resolve_irq_index(index: u8, sm_index: u8) -> u8 {
    if (index & 0x10) != 0 {
        // Relative IRQ mode: `(index[2:0] + sm_index) mod 4` (RP2040 spec)
        ((index & 0x3).wrapping_add(sm_index)) & 0x3
    } else {
        index & 0x7
    }
}
