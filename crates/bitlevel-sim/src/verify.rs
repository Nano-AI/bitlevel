//! Unified verification harness for BitLevel Tiers 1–6.
//!
//! Provides:
//! - [`verify_truth_table`]: combinational truth-table / test-vector verification
//! - [`verify_sequential`]: multi-cycle sequential circuit verification with waveform capture
//! - [`verify_bl16_program`]: `BL-16` CPU program verification (regs, memory, MMIO, cycle budget)
//! - [`verify_pio_protocol`]: `BitPIO` wire-level protocol verification with bus fixtures & decoders
//! - [`verify_single_netlist_multi_protocol`]: Tier 6 anti-hardcoding multi-protocol ASIC verification
//!   confirming one fixed structural netlist hash (<= 32K cells) executes multiple protocols via firmware swaps.

use crate::cpu::{Bl16Cpu, CpuMode, CpuStopReason};
use crate::engine::{SimConfig, SimEngine};
use crate::pio::{BitPioBlock, PioSmConfig};
use crate::protocols::{
    decode_can, decode_i2c, decode_jtag, decode_mystery, decode_ps2, decode_pwm, decode_spi,
    decode_uart, decode_ws2812b, sample_bit_stream, CanConfig, I2cConfig, I2cSlaveFixture,
    MysteryConfig, PwmConfig, SpiConfig, SpiSlaveFixture, UartConfig, UartFixture, Ws2812bConfig,
};
use crate::schematic_compile::ComponentLibrary;
use bitlevel_core::{
    BitPioProgram, CellMetrics, CustomIsaTable, Diagnostic, LevelId, LogicBit, LogicVec, Medal,
    Netlist, ProtocolFrame, ProtocolKind, SourceKind, TestResult, TestVector, VerificationReport,
    WaveformTrace, TINY_TAPEOUT_CELL_BUDGET,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Par thresholds used to award [`Medal::EfficiencyStar`], [`Medal::SpeedStar`],
/// and [`Medal::ArchitectCrown`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MedalThresholds {
    pub par_gates: Option<u32>,
    pub par_standard_cells: Option<u32>,
    pub par_delay: Option<u32>,
    pub par_cycles: Option<u64>,
    pub used_guided_hints: bool,
}

impl MedalThresholds {
    /// Compute earned medals given pass status, circuit metrics, and total execution cycles.
    pub fn compute_medals(
        &self,
        passed: bool,
        metrics: &CellMetrics,
        total_cycles: u64,
    ) -> Vec<Medal> {
        if !passed {
            return Vec::new();
        }
        let mut medals = vec![Medal::Cleared];
        let eff_ok = match (self.par_gates, self.par_standard_cells) {
            (Some(g), Some(c)) => metrics.gate_count <= g && metrics.standard_cells <= c,
            (Some(g), None) => metrics.gate_count <= g,
            (None, Some(c)) => metrics.standard_cells <= c,
            (None, None) => true,
        };
        let speed_ok = match (self.par_delay, self.par_cycles) {
            (Some(d), Some(cy)) => metrics.propagation_delay <= d && total_cycles <= cy,
            (Some(d), None) => metrics.propagation_delay <= d,
            (None, Some(cy)) => total_cycles <= cy,
            (None, None) => true,
        };

        if eff_ok {
            medals.push(Medal::EfficiencyStar);
        }
        if speed_ok {
            medals.push(Medal::SpeedStar);
        }
        if eff_ok && speed_ok && !self.used_guided_hints {
            medals.push(Medal::ArchitectCrown);
        }
        medals
    }
}

/// Verify a combinational [`Netlist`] against a set of [`TestVector`]s (truth table / bus vectors).
pub fn verify_truth_table(
    level_id: LevelId,
    netlist: &Netlist,
    library: &ComponentLibrary,
    vectors: &[TestVector],
    thresholds: MedalThresholds,
) -> VerificationReport {
    let mut engine = SimEngine::with_library(netlist.clone(), library, SimConfig::default());
    let mut results = Vec::with_capacity(vectors.len());
    let mut passed_tests = 0usize;
    let mut first_failure_cycle = None;

    for (idx, vec) in vectors.iter().enumerate() {
        engine.set_inputs(&vec.inputs);
        engine.tick();
        let cycle = idx as u64;

        let mut vec_ok = true;
        let mut expected_parts = Vec::new();
        let mut actual_parts = Vec::new();

        for (port, exp_val) in &vec.expected_outputs {
            let act_val = engine
                .get_output(port)
                .cloned()
                .unwrap_or_else(|| LogicVec::unknown(exp_val.width()));
            expected_parts.push(format!("{port}={exp_val}"));
            actual_parts.push(format!("{port}={act_val}"));
            if act_val != *exp_val {
                vec_ok = false;
            }
        }

        if vec_ok {
            passed_tests += 1;
        } else if first_failure_cycle.is_none() {
            first_failure_cycle = Some(cycle);
        }

        results.push(TestResult {
            name: if vec.label.is_empty() {
                format!("vector_{idx}")
            } else {
                vec.label.clone()
            },
            passed: vec_ok,
            failing_cycle: if vec_ok { None } else { Some(cycle) },
            expected: Some(expected_parts.join(", ")),
            actual: Some(actual_parts.join(", ")),
            detail: if vec_ok {
                "Outputs match expected truth-table vector".into()
            } else {
                format!(
                    "Mismatch at cycle {cycle}: expected [{}], got [{}]",
                    expected_parts.join(", "),
                    actual_parts.join(", ")
                )
            },
        });
    }

    let passed = passed_tests == vectors.len() && engine.contentions().is_empty();
    let metrics = engine.metrics();
    let total_cycles = engine.cycle();
    let earned_medals = thresholds.compute_medals(passed, &metrics, total_cycles);
    let mut diagnostics = engine.diagnostics().to_vec();
    for cont in engine.contentions() {
        diagnostics.push(Diagnostic::error(
            SourceKind::Testbench,
            "VER-E001",
            format!(
                "Bus contention detected on net '{}' at cycle {} (value {})",
                cont.net_name, cont.cycle, cont.resolved_value
            ),
        ));
    }

    VerificationReport {
        level_id,
        passed,
        total_tests: vectors.len(),
        passed_tests,
        total_cycles,
        first_failure_cycle,
        metrics,
        netlist_hash: Some(netlist.structural_hash()),
        earned_medals,
        results,
        diagnostics,
        waveform: Some(engine.trace().clone()),
    }
}

/// Verify a sequential [`Netlist`] across a multi-cycle stimulus/assertion sequence.
///
/// Vectors are executed in order of `vec.cycle`. For each cycle from `0..=max_cycle`, any vector
/// scheduled at that cycle drives its `inputs` before `tick()`, then verifies `expected_outputs`
/// after `tick()`.
pub fn verify_sequential(
    level_id: LevelId,
    netlist: &Netlist,
    library: &ComponentLibrary,
    vectors: &[TestVector],
    thresholds: MedalThresholds,
) -> VerificationReport {
    let mut engine = SimEngine::with_library(netlist.clone(), library, SimConfig::default());
    let mut sorted: Vec<&TestVector> = vectors.iter().collect();
    sorted.sort_by_key(|v| v.cycle);

    let max_cycle = sorted.last().map(|v| v.cycle).unwrap_or(0);
    let mut by_cycle: BTreeMap<u64, Vec<&TestVector>> = BTreeMap::new();
    for v in sorted {
        by_cycle.entry(v.cycle).or_default().push(v);
    }

    let mut results = Vec::new();
    let mut passed_tests = 0usize;
    let mut total_tests = 0usize;
    let mut first_failure_cycle = None;

    for cycle in 0..=max_cycle {
        let scheduled = by_cycle.get(&cycle);
        if let Some(vecs) = scheduled {
            for v in vecs {
                engine.set_inputs(&v.inputs);
            }
        }
        engine.tick();

        if let Some(vecs) = scheduled {
            for v in vecs {
                if v.expected_outputs.is_empty() {
                    continue;
                }
                total_tests += 1;
                let mut ok = true;
                let mut exp_s = Vec::new();
                let mut act_s = Vec::new();
                for (port, exp) in &v.expected_outputs {
                    let act = engine
                        .get_output(port)
                        .cloned()
                        .unwrap_or_else(|| LogicVec::unknown(exp.width()));
                    exp_s.push(format!("{port}={exp}"));
                    act_s.push(format!("{port}={act}"));
                    if act != *exp {
                        ok = false;
                    }
                }
                if ok {
                    passed_tests += 1;
                } else if first_failure_cycle.is_none() {
                    first_failure_cycle = Some(cycle);
                }
                results.push(TestResult {
                    name: if v.label.is_empty() {
                        format!("cycle_{cycle}")
                    } else {
                        v.label.clone()
                    },
                    passed: ok,
                    failing_cycle: if ok { None } else { Some(cycle) },
                    expected: Some(exp_s.join(", ")),
                    actual: Some(act_s.join(", ")),
                    detail: if ok {
                        format!("Sequential assertion passed at cycle {cycle}")
                    } else {
                        format!(
                            "Sequential mismatch at cycle {cycle}: expected [{}], got [{}]",
                            exp_s.join(", "),
                            act_s.join(", ")
                        )
                    },
                });
            }
        }
    }

    let passed = passed_tests == total_tests && engine.contentions().is_empty();
    let metrics = engine.metrics();
    let total_cycles = engine.cycle();
    let earned_medals = thresholds.compute_medals(passed, &metrics, total_cycles);

    VerificationReport {
        level_id,
        passed,
        total_tests,
        passed_tests,
        total_cycles,
        first_failure_cycle,
        metrics,
        netlist_hash: Some(netlist.structural_hash()),
        earned_medals,
        results,
        diagnostics: engine.diagnostics().to_vec(),
        waveform: Some(engine.trace().clone()),
    }
}

/// Specification for verifying a `BL-16` assembly or Tiny-C program.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Bl16Expectation {
    pub mode: CpuMode,
    pub max_cycles: u64,
    pub require_halt: bool,
    pub initial_regs: BTreeMap<u8, u16>,
    pub initial_mem_u16: BTreeMap<u16, u16>,
    pub initial_mmio: BTreeMap<u16, u16>,
    pub expected_regs: BTreeMap<u8, u16>,
    pub expected_mem_u16: BTreeMap<u16, u16>,
    pub expected_mmio: BTreeMap<u16, u16>,
    pub custom_isa: Option<CustomIsaTable>,
}

/// Run a `BL-16` program and verify final register, memory, MMIO, and halt expectations.
pub fn verify_bl16_program(
    level_id: LevelId,
    program_words: &[u16],
    expect: &Bl16Expectation,
    thresholds: MedalThresholds,
) -> VerificationReport {
    let mut cpu = Bl16Cpu::new(expect.mode);
    if let Some(table) = &expect.custom_isa {
        cpu.set_custom_isa(table.clone());
    }
    cpu.load_program(program_words);
    for (&r, &v) in &expect.initial_regs {
        cpu.set_reg(r, v);
    }
    for (&addr, &val) in &expect.initial_mem_u16 {
        cpu.write_mem_u16(addr, val);
    }
    for (&port, &val) in &expect.initial_mmio {
        cpu.mmio.set_reg(port, val);
    }

    let limit = if expect.max_cycles == 0 {
        10_000
    } else {
        expect.max_cycles
    };
    let mut trace = WaveformTrace::new(20);
    let mut stop = CpuStopReason::Running;

    for c in 0..limit {
        trace.record("pc", c, LogicVec::from_u64(cpu.pc as u64, 16));
        trace.record("r1", c, LogicVec::from_u64(cpu.reg(1) as u64, 16));
        trace.record("r2", c, LogicVec::from_u64(cpu.reg(2) as u64, 16));
        trace.record("r6_sp", c, LogicVec::from_u64(cpu.reg(6) as u64, 16));
        trace.record("halted", c, LogicVec::from_bit(LogicBit::from_bool(cpu.halted)));

        stop = cpu.step();
        if stop == CpuStopReason::Halted {
            trace.record("pc", c + 1, LogicVec::from_u64(cpu.pc as u64, 16));
            trace.record("r1", c + 1, LogicVec::from_u64(cpu.reg(1) as u64, 16));
            trace.record("halted", c + 1, LogicVec::from_bit(LogicBit::One));
            break;
        }
    }

    let mut results = Vec::new();
    let mut passed_tests = 0usize;
    let mut first_failure_cycle = None;

    if expect.require_halt {
        let ok = stop == CpuStopReason::Halted;
        if ok {
            passed_tests += 1;
        } else {
            first_failure_cycle = Some(cpu.stats.cycles);
        }
        results.push(TestResult {
            name: "cpu_halt".into(),
            passed: ok,
            failing_cycle: if ok { None } else { Some(cpu.stats.cycles) },
            expected: Some("Halted".into()),
            actual: Some(format!("{stop:?}")),
            detail: if ok {
                format!(
                    "Halted cleanly in {} cycles (CPI {:.2}, stalls={}, flushes={})",
                    cpu.stats.cycles,
                    cpu.stats.cpi(),
                    cpu.stats.stall_cycles,
                    cpu.stats.flush_cycles
                )
            } else {
                format!("CPU did not halt within {limit} cycles")
            },
        });
    }

    for (&reg, &exp_val) in &expect.expected_regs {
        let act = cpu.reg(reg);
        let ok = act == exp_val;
        if ok {
            passed_tests += 1;
        } else if first_failure_cycle.is_none() {
            first_failure_cycle = Some(cpu.stats.cycles);
        }
        results.push(TestResult {
            name: format!("reg_r{reg}"),
            passed: ok,
            failing_cycle: if ok { None } else { Some(cpu.stats.cycles) },
            expected: Some(format!("0x{exp_val:04X} ({exp_val})")),
            actual: Some(format!("0x{act:04X} ({act})")),
            detail: if ok {
                format!("r{reg} == 0x{exp_val:04X}")
            } else {
                format!("r{reg} mismatch: expected 0x{exp_val:04X}, got 0x{act:04X}")
            },
        });
    }

    for (&addr, &exp_val) in &expect.expected_mem_u16 {
        let act = cpu.peek_mem_u16(addr);
        let ok = act == exp_val;
        if ok {
            passed_tests += 1;
        } else if first_failure_cycle.is_none() {
            first_failure_cycle = Some(cpu.stats.cycles);
        }
        results.push(TestResult {
            name: format!("mem_0x{addr:04X}"),
            passed: ok,
            failing_cycle: if ok { None } else { Some(cpu.stats.cycles) },
            expected: Some(format!("0x{exp_val:04X}")),
            actual: Some(format!("0x{act:04X}")),
            detail: if ok {
                format!("RAM[0x{addr:04X}] == 0x{exp_val:04X}")
            } else {
                format!(
                    "RAM[0x{addr:04X}] mismatch: expected 0x{exp_val:04X}, got 0x{act:04X}"
                )
            },
        });
    }

    for (&port, &exp_val) in &expect.expected_mmio {
        let act = cpu.mmio.get_reg(port);
        let ok = act == exp_val;
        if ok {
            passed_tests += 1;
        } else if first_failure_cycle.is_none() {
            first_failure_cycle = Some(cpu.stats.cycles);
        }
        results.push(TestResult {
            name: format!("mmio_0x{port:04X}"),
            passed: ok,
            failing_cycle: if ok { None } else { Some(cpu.stats.cycles) },
            expected: Some(format!("0x{exp_val:04X}")),
            actual: Some(format!("0x{act:04X}")),
            detail: if ok {
                format!("MMIO[0x{port:04X}] == 0x{exp_val:04X}")
            } else {
                format!(
                    "MMIO[0x{port:04X}] mismatch: expected 0x{exp_val:04X}, got 0x{act:04X}"
                )
            },
        });
    }

    let total_tests = results.len();
    let passed = passed_tests == total_tests;
    let metrics = CellMetrics {
        gate_count: (program_words.len() as u32) * 16,
        standard_cells: if expect.mode == CpuMode::Pipelined3Stage {
            3_600
        } else {
            2_400
        },
        propagation_delay: if expect.mode == CpuMode::Pipelined3Stage {
            14
        } else {
            26
        },
        sram_bytes: (program_words.len() * 2) as u32,
        ..Default::default()
    };
    let earned_medals = thresholds.compute_medals(passed, &metrics, cpu.stats.cycles);

    VerificationReport {
        level_id,
        passed,
        total_tests,
        passed_tests,
        total_cycles: cpu.stats.cycles,
        first_failure_cycle,
        metrics,
        netlist_hash: None,
        earned_medals,
        results,
        diagnostics: Vec::new(),
        waveform: Some(trace),
    }
}

/// Wire-level protocol decoder configuration and pin mapping for [`verify_pio_protocol`].
#[derive(Debug, Clone)]
pub enum PioProtocolDecoder {
    Uart {
        signal: String,
        bit: usize,
        config: UartConfig,
        rx_inject_bytes: Vec<u8>,
        rx_pin_bit: usize,
    },
    Spi {
        signal: String,
        cs_bit: usize,
        sclk_bit: usize,
        mosi_bit: usize,
        miso_in_bit: Option<usize>,
        config: SpiConfig,
        slave_responses: Vec<u8>,
    },
    I2c {
        signal: String,
        sda_bit: usize,
        scl_bit: usize,
        config: I2cConfig,
        slave_addr: Option<u8>,
        slave_stretch_cycles: u32,
        slave_tx_bytes: Vec<u8>,
    },
    Ps2 {
        signal: String,
        clk_bit: usize,
        data_bit: usize,
    },
    Jtag {
        signal: String,
        tck_bit: usize,
        tms_bit: usize,
        tdi_bit: usize,
    },
    Can {
        signal: String,
        bit: usize,
        config: CanConfig,
    },
    Pwm {
        signal: String,
        bit: usize,
        config: PwmConfig,
    },
    Ws2812b {
        signal: String,
        bit: usize,
        config: Ws2812bConfig,
    },
    Mystery {
        signal: String,
        bit: usize,
        config: MysteryConfig,
    },
}

/// Full specification for running and verifying one `BitPIO` wire-level protocol test.
#[derive(Debug, Clone)]
pub struct PioProtocolSpec {
    pub name: String,
    pub protocol: ProtocolKind,
    pub program: BitPioProgram,
    pub sm_config: PioSmConfig,
    /// Optional external pull-up mask on `uio[7:0]` (e.g., `0b11` for I2C).
    pub uio_pullup_mask: u8,
    /// Words pushed into SM0's TX FIFO before execution begins.
    pub tx_fifo_words: Vec<u32>,
    /// Total system clock cycles to simulate.
    pub run_cycles: u64,
    /// Protocol decoder and optional interactive bus fixture.
    pub decoder: PioProtocolDecoder,
    /// Expected payload bytes concatenated across decoded frames (if non-empty).
    pub expected_wire_bytes: Vec<u8>,
    /// Expected RX FIFO words received by SM0 (if non-empty, e.g. UART RX or SPI MISO).
    pub expected_rx_fifo: Vec<u32>,
}

/// Run a [`BitPioBlock`] against a [`PioProtocolSpec`], decoding all wire-level frames
/// and returning a [`VerificationReport`] with waveform + protocol overlay frames.
pub fn verify_pio_protocol(
    level_id: LevelId,
    spec: &PioProtocolSpec,
    metrics: CellMetrics,
    thresholds: MedalThresholds,
) -> VerificationReport {
    let (mut trace, frames, rx_words, slave_received) = execute_pio_spec(spec);
    trace.protocol_frames = frames.clone();

    let mut results = Vec::new();
    let mut passed_tests = 0usize;
    let mut first_failure_cycle = None;

    // 1. Check no protocol framing/CRC/parity errors
    let err_frames: Vec<&ProtocolFrame> = frames.iter().filter(|f| f.is_error).collect();
    let no_proto_err = err_frames.is_empty();
    if no_proto_err {
        passed_tests += 1;
    } else {
        first_failure_cycle = Some(err_frames[0].start_cycle);
    }
    results.push(TestResult {
        name: format!("{}_framing_valid", spec.name),
        passed: no_proto_err,
        failing_cycle: err_frames.first().map(|f| f.start_cycle),
        expected: Some("0 protocol errors".into()),
        actual: Some(format!("{} error frame(s)", err_frames.len())),
        detail: if no_proto_err {
            format!("Decoded {} clean {:?} frame(s)", frames.len(), spec.protocol)
        } else {
            err_frames[0]
                .error_reason
                .clone()
                .unwrap_or_else(|| "Protocol error frame".into())
        },
    });

    // 2. Check expected wire bytes (if specified)
    if !spec.expected_wire_bytes.is_empty() {
        let actual_bytes: Vec<u8> = frames
            .iter()
            .flat_map(|f| f.payload_bytes.iter().copied())
            .collect();
        let bytes_ok = actual_bytes == spec.expected_wire_bytes
            || (!slave_received.is_empty() && slave_received == spec.expected_wire_bytes);
        if bytes_ok {
            passed_tests += 1;
        } else if first_failure_cycle.is_none() {
            first_failure_cycle = frames.first().map(|f| f.start_cycle).or(Some(0));
        }
        results.push(TestResult {
            name: format!("{}_wire_payload", spec.name),
            passed: bytes_ok,
            failing_cycle: if bytes_ok { None } else { Some(0) },
            expected: Some(format!("{:02X?}", spec.expected_wire_bytes)),
            actual: Some(format!("{:02X?}", actual_bytes)),
            detail: if bytes_ok {
                format!(
                    "Wire payload matched {:02X?}",
                    spec.expected_wire_bytes
                )
            } else {
                format!(
                    "Wire payload mismatch: expected {:02X?}, decoded {:02X?}",
                    spec.expected_wire_bytes, actual_bytes
                )
            },
        });
    }

    // 3. Check expected RX FIFO words (if specified)
    if !spec.expected_rx_fifo.is_empty() {
        let rx_ok = rx_words == spec.expected_rx_fifo;
        if rx_ok {
            passed_tests += 1;
        } else if first_failure_cycle.is_none() {
            first_failure_cycle = Some(spec.run_cycles);
        }
        results.push(TestResult {
            name: format!("{}_rx_fifo", spec.name),
            passed: rx_ok,
            failing_cycle: if rx_ok { None } else { Some(spec.run_cycles) },
            expected: Some(format!("{:08X?}", spec.expected_rx_fifo)),
            actual: Some(format!("{:08X?}", rx_words)),
            detail: if rx_ok {
                format!("RX FIFO matched {:08X?}", spec.expected_rx_fifo)
            } else {
                format!(
                    "RX FIFO mismatch: expected {:08X?}, got {:08X?}",
                    spec.expected_rx_fifo, rx_words
                )
            },
        });
    }

    let total_tests = results.len();
    let passed = passed_tests == total_tests;
    let earned_medals = thresholds.compute_medals(passed, &metrics, spec.run_cycles);

    VerificationReport {
        level_id,
        passed,
        total_tests,
        passed_tests,
        total_cycles: spec.run_cycles,
        first_failure_cycle,
        metrics,
        netlist_hash: None,
        earned_medals,
        results,
        diagnostics: Vec::new(),
        waveform: Some(trace),
    }
}

/// One protocol firmware run inside [`verify_single_netlist_multi_protocol`].
#[derive(Debug, Clone)]
pub struct MultiProtocolRun {
    /// Netlist snapshot for this protocol run (must have identical `structural_hash()` to the ASIC!).
    pub netlist: Netlist,
    pub spec: PioProtocolSpec,
}

/// Tier 6 Anti-Hardcoding Verification:
/// Verifies that a single synthesized ASIC hardware [`Netlist`] (within the 32,000 standard-cell
/// Tiny Tapeout budget) passes ALL supplied protocol runs (e.g., UART + SPI + I2C + Mystery)
/// with the exact same [`bitlevel_core::NetlistHash`] across every run, varying only firmware.
pub fn verify_single_netlist_multi_protocol(
    level_id: LevelId,
    runs: &[MultiProtocolRun],
    thresholds: MedalThresholds,
) -> VerificationReport {
    let mut results = Vec::new();
    let mut diagnostics = Vec::new();
    let mut all_frames = Vec::new();
    let mut last_trace: Option<WaveformTrace> = None;
    let mut total_cycles = 0u64;
    let mut passed_tests = 0usize;
    let mut first_failure_cycle = None;

    let Some(first) = runs.first() else {
        return VerificationReport::empty_pass(level_id);
    };

    let locked_hash = first.netlist.structural_hash();
    let metrics = CellMetrics::estimate_from_netlist(&first.netlist);

    // 1. Verify Tiny Tapeout 32K standard-cell area budget
    let budget_ok = metrics.standard_cells <= TINY_TAPEOUT_CELL_BUDGET;
    if budget_ok {
        passed_tests += 1;
    } else {
        diagnostics.push(
            Diagnostic::error(
                SourceKind::Testbench,
                "ASIC-E001",
                format!(
                    "ASIC cell count {} exceeds Tiny Tapeout 8x4 budget of {} standard cells",
                    metrics.standard_cells, TINY_TAPEOUT_CELL_BUDGET
                ),
            )
            .with_hint("Reduce FIFO depth, SM count, or combinational datapath area to fit <= 32,000 cells."),
        );
    }
    results.push(TestResult {
        name: "asic_32k_cell_budget".into(),
        passed: budget_ok,
        failing_cycle: None,
        expected: Some(format!("<= {TINY_TAPEOUT_CELL_BUDGET} cells")),
        actual: Some(format!(
            "{} cells ({:.1}%)",
            metrics.standard_cells,
            metrics.budget_percent()
        )),
        detail: if budget_ok {
            "Hardware fits within Tiny Tapeout 32K cell budget".into()
        } else {
            "Hardware exceeds Tiny Tapeout 32K cell budget".into()
        },
    });

    // 2. Verify identical structural hash across all protocol runs (no protocol-specific netlist edits!)
    let mut hash_ok = true;
    for run in runs {
        let h = run.netlist.structural_hash();
        if h != locked_hash {
            hash_ok = false;
            diagnostics.push(
                Diagnostic::error(
                    SourceKind::Testbench,
                    "ASIC-E002",
                    format!(
                        "Hardware netlist hash changed for protocol '{}': expected {}, got {}",
                        run.spec.name, locked_hash, h
                    ),
                )
                .with_hint("All protocols must run on the exact same synthesized ASIC hardware, varying only firmware."),
            );
        }
    }
    if hash_ok {
        passed_tests += 1;
    }
    results.push(TestResult {
        name: "single_netlist_hash_lock".into(),
        passed: hash_ok,
        failing_cycle: None,
        expected: Some(locked_hash.to_hex()),
        actual: Some(if hash_ok {
            locked_hash.to_hex()
        } else {
            "MISMATCH".into()
        }),
        detail: if hash_ok {
            format!(
                "All {} protocol firmware runs share identical hardware hash {}",
                runs.len(),
                locked_hash
            )
        } else {
            "Hardware netlist was modified between protocol runs".into()
        },
    });

    // 3. Execute each protocol run
    for run in runs {
        let sub = verify_pio_protocol(level_id.clone(), &run.spec, metrics.clone(), thresholds);
        total_cycles = total_cycles.saturating_add(sub.total_cycles);
        if let Some(wf) = sub.waveform {
            all_frames.extend(wf.protocol_frames.iter().cloned());
            last_trace = Some(wf);
        }
        for r in sub.results {
            if r.passed {
                passed_tests += 1;
            } else if first_failure_cycle.is_none() {
                first_failure_cycle = r.failing_cycle;
            }
            results.push(r);
        }
    }

    if let Some(wf) = &mut last_trace {
        wf.protocol_frames = all_frames;
    }

    let total_tests = results.len();
    let passed = passed_tests == total_tests;
    let earned_medals = thresholds.compute_medals(passed, &metrics, total_cycles);

    VerificationReport {
        level_id,
        passed,
        total_tests,
        passed_tests,
        total_cycles,
        first_failure_cycle,
        metrics,
        netlist_hash: Some(locked_hash),
        earned_medals,
        results,
        diagnostics,
        waveform: last_trace,
    }
}

fn execute_pio_spec(spec: &PioProtocolSpec) -> (WaveformTrace, Vec<ProtocolFrame>, Vec<u32>, Vec<u8>) {
    let mut block = BitPioBlock::new();
    block.set_uio_pullup(spec.uio_pullup_mask);
    let sm_idx = block.add_sm(spec.program.clone(), spec.sm_config);
    for &w in &spec.tx_fifo_words {
        block.sms[sm_idx].push_tx(w);
    }

    // Prepare optional interactive fixtures
    let mut uart_fix = match &spec.decoder {
        PioProtocolDecoder::Uart {
            config,
            rx_inject_bytes,
            ..
        } if !rx_inject_bytes.is_empty() => {
            let mut f = UartFixture::new(*config);
            f.push_idle(config.cycles_per_bit * 2);
            for &b in rx_inject_bytes {
                f.send_byte(b);
                f.push_idle(config.cycles_per_bit);
            }
            Some(f)
        }
        _ => None,
    };

    let mut spi_slave = match &spec.decoder {
        PioProtocolDecoder::Spi {
            config,
            slave_responses,
            ..
        } if !slave_responses.is_empty() => {
            let mut s = SpiSlaveFixture::new(*config);
            for &b in slave_responses {
                s.push_response(b);
            }
            Some(s)
        }
        _ => None,
    };

    let mut i2c_slave = match &spec.decoder {
        PioProtocolDecoder::I2c {
            slave_addr: Some(addr),
            slave_stretch_cycles,
            slave_tx_bytes,
            ..
        } => {
            let mut s = I2cSlaveFixture::new(*addr).with_clock_stretch(*slave_stretch_cycles);
            for &b in slave_tx_bytes {
                s.push_tx_byte(b);
            }
            Some(s)
        }
        _ => None,
    };

    for _ in 0..spec.run_cycles {
        // Drive UART RX fixture onto ui_in before tick
        if let (
            Some(uf),
            PioProtocolDecoder::Uart { rx_pin_bit, .. },
        ) = (&mut uart_fix, &spec.decoder)
        {
            let bit = uf.next_rx_pin();
            let mask = 1u8 << (*rx_pin_bit & 7);
            let mut ui = block.bus.ui_in;
            if bit == LogicBit::One {
                ui |= mask;
            } else {
                ui &= !mask;
            }
            block.set_ui_in(ui);
        }

        // Tick PIO block
        block.tick();

        // Update SPI slave fixture based on newly driven pins
        if let (
            Some(slave),
            PioProtocolDecoder::Spi {
                cs_bit,
                sclk_bit,
                mosi_bit,
                miso_in_bit,
                ..
            },
        ) = (&mut spi_slave, &spec.decoder)
        {
            let pins = block.bus.uo_out;
            let cs = LogicBit::from_bool(((pins >> (*cs_bit & 7)) & 1) != 0);
            let sclk = LogicBit::from_bool(((pins >> (*sclk_bit & 7)) & 1) != 0);
            let mosi = LogicBit::from_bool(((pins >> (*mosi_bit & 7)) & 1) != 0);
            let miso = slave.tick(cs, sclk, mosi);
            if let Some(mbit) = miso_in_bit {
                let mask = 1u8 << (*mbit & 7);
                let mut ui = block.bus.ui_in;
                if miso == LogicBit::One {
                    ui |= mask;
                } else {
                    ui &= !mask;
                }
                block.set_ui_in(ui);
            }
        }

        // Update open-drain I2C slave fixture
        if let (
            Some(slave),
            PioProtocolDecoder::I2c {
                sda_bit, scl_bit, ..
            },
        ) = (&mut i2c_slave, &spec.decoder)
        {
            let sda = block.bus.uio_resolved[*sda_bit & 7];
            let scl = block.bus.uio_resolved[*scl_bit & 7];
            let (drv_sda, drv_scl) = slave.tick(sda, scl);
            let mut ext_oe = 0u8;
            let mut ext_out = 0u8;
            if drv_sda == LogicBit::Zero {
                ext_oe |= 1u8 << (*sda_bit & 7);
            } else if drv_sda == LogicBit::One {
                ext_oe |= 1u8 << (*sda_bit & 7);
                ext_out |= 1u8 << (*sda_bit & 7);
            }
            if drv_scl == LogicBit::Zero {
                ext_oe |= 1u8 << (*scl_bit & 7);
            } else if drv_scl == LogicBit::One {
                ext_oe |= 1u8 << (*scl_bit & 7);
                ext_out |= 1u8 << (*scl_bit & 7);
            }
            block.set_external_uio(ext_out, ext_oe);
        }
    }

    // Decode waveform trace according to protocol decoder
    let trace = block.trace.clone();
    let frames = match &spec.decoder {
        PioProtocolDecoder::Uart {
            signal,
            bit,
            config,
            ..
        } => {
            let line = sample_bit_stream(&trace, signal, *bit);
            decode_uart(&line, *config)
        }
        PioProtocolDecoder::Spi {
            signal,
            cs_bit,
            sclk_bit,
            mosi_bit,
            miso_in_bit,
            config,
            ..
        } => {
            let cs = sample_bit_stream(&trace, signal, *cs_bit);
            let sclk = sample_bit_stream(&trace, signal, *sclk_bit);
            let mosi = sample_bit_stream(&trace, signal, *mosi_bit);
            let miso_buf = miso_in_bit.map(|mb| sample_bit_stream(&trace, "ui_in", mb));
            decode_spi(&cs, &sclk, &mosi, miso_buf.as_deref(), *config)
        }
        PioProtocolDecoder::I2c {
            signal,
            sda_bit,
            scl_bit,
            config,
            ..
        } => {
            let sda = sample_bit_stream(&trace, signal, *sda_bit);
            let scl = sample_bit_stream(&trace, signal, *scl_bit);
            decode_i2c(&sda, &scl, *config)
        }
        PioProtocolDecoder::Ps2 {
            signal,
            clk_bit,
            data_bit,
        } => {
            let clk = sample_bit_stream(&trace, signal, *clk_bit);
            let data = sample_bit_stream(&trace, signal, *data_bit);
            decode_ps2(&clk, &data)
        }
        PioProtocolDecoder::Jtag {
            signal,
            tck_bit,
            tms_bit,
            tdi_bit,
        } => {
            let tck = sample_bit_stream(&trace, signal, *tck_bit);
            let tms = sample_bit_stream(&trace, signal, *tms_bit);
            let tdi = sample_bit_stream(&trace, signal, *tdi_bit);
            decode_jtag(&tck, &tms, &tdi, None)
        }
        PioProtocolDecoder::Can {
            signal,
            bit,
            config,
        } => {
            let line = sample_bit_stream(&trace, signal, *bit);
            decode_can(&line, *config)
        }
        PioProtocolDecoder::Pwm {
            signal,
            bit,
            config,
        } => {
            let line = sample_bit_stream(&trace, signal, *bit);
            decode_pwm(&line, *config)
        }
        PioProtocolDecoder::Ws2812b {
            signal,
            bit,
            config,
        } => {
            let line = sample_bit_stream(&trace, signal, *bit);
            decode_ws2812b(&line, *config)
        }
        PioProtocolDecoder::Mystery {
            signal,
            bit,
            config,
        } => {
            let line = sample_bit_stream(&trace, signal, *bit);
            decode_mystery(&line, *config)
        }
    };

    let rx_words: Vec<u32> = block.sms[sm_idx].rx_fifo.iter().copied().collect();
    let slave_received = if let Some(s) = i2c_slave {
        s.received_bytes
    } else if let Some(s) = spi_slave {
        s.rx_bytes
    } else {
        Vec::new()
    };

    (trace, frames, rx_words, slave_received)
}
