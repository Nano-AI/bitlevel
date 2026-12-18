//! Core curriculum domain types: rich level specifications, executable verification contracts,
//! starter templates, medal thresholds, and tech-tree graph layout coordinates.

use bitlevel_core::{
    HintEntry, HintTier, LevelId, LevelMode, LevelTrack, LogicVec, PortDef, ProtocolKind,
    SchematicGraph, TierId, TINY_TAPEOUT_CELL_BUDGET,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;

/// Errors returned by curriculum catalog validation, fast-track evaluation, or persistence.
#[derive(Debug, Error)]
pub enum CurriculumError {
    #[error("level `{0}` not found in campaign catalog")]
    LevelNotFound(String),
    #[error("I/O error accessing progress store: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("campaign DAG validation failed: {0}")]
    InvalidDag(String),
    #[error("single-netlist ASIC lock mismatch for group `{group}`: expected {expected}, got {actual}")]
    NetlistGroupMismatch {
        group: String,
        expected: String,
        actual: String,
    },
}

/// 2D node position on the interactive GPUI Tech-Tree campaign map.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TechTreePos {
    pub x: f32,
    pub y: f32,
}

impl TechTreePos {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// Engineering par thresholds used to award Bronze/Silver/Gold/Silicon-class medals.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MedalThresholds {
    /// Hard upper bound on standard cells (e.g., 32,000 for Tiny Tapeout ASIC levels).
    pub max_cells: Option<u32>,
    /// Par NAND2-equivalent gate count for Efficiency Star (Tiers 1–2).
    pub par_gates: Option<u32>,
    /// Par standard-cell count for Efficiency Star (Tiers 3–6).
    pub par_cells: Option<u32>,
    /// Par critical-path delay (gate levels) for Speed Star.
    pub par_delay: Option<u32>,
    /// Par dynamic clock cycles for Speed Star (Tiers 4–6).
    pub par_cycles: Option<u64>,
    /// Par ROM / firmware size in 16-bit instruction words (Tiers 5–6).
    pub par_code_words: Option<u32>,
    /// Named anti-hardcoding group requiring identical structural netlist hash across levels.
    pub require_same_netlist_group: Option<String>,
}

/// Starter code and schematic skeletons pre-populated when a player opens a level.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct StarterTemplates {
    pub starter_schematic: Option<SchematicGraph>,
    pub starter_verilog: Option<String>,
    pub starter_asm: Option<String>,
    pub starter_tiny_c: Option<String>,
    pub starter_pio: Option<String>,
}

/// Expected register, memory, or MMIO state after executing a `BL-16` program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CpuProgramExpectation {
    pub name: String,
    /// Optional initial RAM contents `(word_addr, value)` loaded before execution.
    pub initial_ram: BTreeMap<u16, u16>,
    /// Optional initial MMIO input values `(mmio_addr, value)`.
    pub initial_mmio: BTreeMap<u16, u16>,
    /// Expected register values `(reg_index 1..=7, expected_u16)` upon `HALT`.
    pub expected_regs: BTreeMap<u8, u16>,
    /// Expected RAM word values `(word_addr, expected_u16)` upon `HALT`.
    pub expected_ram: BTreeMap<u16, u16>,
    /// Expected MMIO output stream values written to an output register.
    pub expected_mmio_writes: Vec<(u16, u16)>,
    /// Maximum allowed execution cycles before timeout.
    pub max_cycles: u64,
}

/// Wire-protocol verification parameters for Tier 6 ASIC Protocol Emulator levels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtocolTestSpec {
    pub protocol: ProtocolKind,
    /// Simulated system clock frequency in Hz (e.g., 48_000_000).
    pub clock_hz: u32,
    /// Target baud / bit rate in bps or Hz.
    pub bit_rate_hz: u32,
    /// Payload bytes that must be transmitted and/or received cleanly.
    pub payload_bytes: Vec<u8>,
    /// Tolerance in parts-per-million for clock drift stress testing (e.g., 20_000 = +/-2%).
    pub clock_drift_ppm: u32,
    /// Whether the peripheral fixture injects open-drain clock stretching / backpressure.
    pub inject_backpressure: bool,
    /// Maximum simulation cycles for the protocol testbench.
    pub max_cycles: u64,
    /// Hard standard-cell budget ceiling (defaults to `TINY_TAPEOUT_CELL_BUDGET`).
    pub cell_budget: u32,
}

impl ProtocolTestSpec {
    pub fn standard(
        protocol: ProtocolKind,
        bit_rate_hz: u32,
        payload_bytes: Vec<u8>,
        max_cycles: u64,
    ) -> Self {
        Self {
            protocol,
            clock_hz: 48_000_000,
            bit_rate_hz,
            payload_bytes,
            clock_drift_ppm: 0,
            inject_backpressure: false,
            max_cycles,
            cell_budget: TINY_TAPEOUT_CELL_BUDGET,
        }
    }
}

/// Targeted RV32IM program or suite verification for Tier 7 ("The 32-bit Machine").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rv32CheckKind {
    /// Run a small inline flat RV32 binary in lockstep (`check_cpu`) and optionally assert console text.
    InlineProgram {
        name: String,
        /// Little-endian RV32IM machine-code image loaded at address `0`.
        program: Vec<u8>,
        /// If `Some(expected)`, the machine console output must equal `expected`.
        expected_console: Option<String>,
        max_cycles: u64,
    },
    /// Run named groups from `bitlevel_sim::rv32_kit::test_kit()` in lockstep (`check_cpu`).
    KitGroups {
        groups: Vec<String>,
        max_cycles: u64,
    },
    /// Boot `doom_cartridge()` on the player's CPU via `TurboSim::run_cpu(&mut DoomMachine)`.
    /// Succeeds when Doom presents >= 1 frame (if WAD is loaded) or completes startup to
    /// `"IWAD file 'doom1.wad' not found!"` with zero unmapped writes (without WAD).
    DoomBoot { max_cycles: u64 },
}

/// Concrete executable verification contract evaluated by `bitlevel-sim` / `bitlevel-hdl`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum VerificationSpec {
    /// Exhaustive or directed combinational truth-table check (`cycle == 0` per vector).
    TruthTable {
        vectors: Vec<bitlevel_core::TestVector>,
        require_no_x: bool,
    },
    /// Multi-cycle clocked sequential test sequence with waveform capture.
    Sequential {
        vectors: Vec<bitlevel_core::TestVector>,
        clock_port: String,
        reset_port: Option<String>,
        check_setup_hold: bool,
        check_cdc_sync: bool,
    },
    /// Verilog RTL verification with lint rules (e.g., zero inferred latches) and optional mutation testing.
    VerilogRtl {
        vectors: Vec<bitlevel_core::TestVector>,
        forbid_latches: bool,
        forbid_blocking_in_ff: bool,
        required_mutant_kills: Option<u8>,
    },
    /// `BL-16` CPU hardware or assembly/Tiny-C program verification.
    Bl16Program {
        expectations: Vec<CpuProgramExpectation>,
        require_pipelined: bool,
        min_cache_hit_rate_pct: Option<u8>,
    },
    /// Tier 6 programmable Protocol Emulator ASIC verification.
    ProtocolAsic {
        suites: Vec<ProtocolTestSpec>,
        require_single_netlist: bool,
    },
    /// Tier 7 RV32IM CPU verification (lockstep test kit, inline binary, or Doom cartridge boot).
    Rv32Core { checks: Vec<Rv32CheckKind> },
}

impl VerificationSpec {
    /// Returns true if the specification has at least one concrete test vector, expectation, or protocol suite.
    pub fn has_executable_checks(&self) -> bool {
        match self {
            Self::TruthTable { vectors, .. } => !vectors.is_empty(),
            Self::Sequential { vectors, .. } => !vectors.is_empty(),
            Self::VerilogRtl { vectors, .. } => !vectors.is_empty(),
            Self::Bl16Program { expectations, .. } => !expectations.is_empty(),
            Self::ProtocolAsic { suites, .. } => !suites.is_empty(),
            Self::Rv32Core { checks } => !checks.is_empty(),
        }
    }
}

/// Complete declarative level specification shared across the Tech Tree, Tutorial Drawer,
/// Editor/Schematic Workspace, and Verification Runner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LevelSpec {
    pub id: LevelId,
    pub tier: TierId,
    pub track: LevelTrack,
    pub mode: LevelMode,
    /// Additional modes permitted on this level (e.g., Tier 4 allows Schematic or Verilog).
    pub allowed_modes: Vec<LevelMode>,
    pub title: String,
    pub subtitle: String,
    pub summary: String,
    /// Substantive educational lesson in Markdown teaching the real CS/CE/ECE/Math concept.
    pub lesson_markdown: String,
    /// Universal discipline topic tags (strictly sanitized).
    pub concepts: Vec<String>,
    pub prerequisites: Vec<LevelId>,
    pub unlocks_components: Vec<String>,
    pub unlocks_tools: Vec<String>,
    pub ports: Vec<PortDef>,
    /// All 4 progressive hint tiers (ConceptPrimer, SocraticPrompt, GhostBlueprint, WorkedWalkthrough).
    pub hints: Vec<HintEntry>,
    pub verification_spec: VerificationSpec,
    pub starters: StarterTemplates,
    pub medals: MedalThresholds,
    pub tech_tree_pos: TechTreePos,
    /// XP awarded on first clear.
    pub xp_reward: u32,
}

impl LevelSpec {
    /// Returns true if this level provides all four progressive hint tiers (`0..=3`).
    pub fn has_complete_hint_ladder(&self) -> bool {
        [
            HintTier::ConceptPrimer,
            HintTier::SocraticPrompt,
            HintTier::GhostBlueprint,
            HintTier::WorkedWalkthrough,
        ]
        .iter()
        .all(|t| self.hints.iter().any(|h| h.tier == *t && !h.markdown.trim().is_empty()))
    }
}

/// Helper to build a single `TestVector` concisely from slice tuples.
pub fn tv(
    label: impl Into<String>,
    cycle: u64,
    inputs: &[(&str, u64, usize)],
    expected: &[(&str, u64, usize)],
) -> bitlevel_core::TestVector {
    let mut in_map = BTreeMap::new();
    for &(name, val, width) in inputs {
        in_map.insert(name.to_string(), LogicVec::from_u64(val, width));
    }
    let mut out_map = BTreeMap::new();
    for &(name, val, width) in expected {
        out_map.insert(name.to_string(), LogicVec::from_u64(val, width));
    }
    bitlevel_core::TestVector {
        label: label.into(),
        cycle,
        inputs: in_map,
        expected_outputs: out_map,
    }
}

/// Helper to build a 4-tier progressive hint ladder concisely.
pub fn four_hints(
    primer: (&str, &str),
    socratic: (&str, &str),
    blueprint: (&str, &str),
    walkthrough: (&str, &str, Option<&str>),
) -> Vec<HintEntry> {
    vec![
        HintEntry {
            tier: HintTier::ConceptPrimer,
            title: primer.0.into(),
            markdown: primer.1.into(),
            skeleton_code: None,
        },
        HintEntry {
            tier: HintTier::SocraticPrompt,
            title: socratic.0.into(),
            markdown: socratic.1.into(),
            skeleton_code: None,
        },
        HintEntry {
            tier: HintTier::GhostBlueprint,
            title: blueprint.0.into(),
            markdown: blueprint.1.into(),
            skeleton_code: None,
        },
        HintEntry {
            tier: HintTier::WorkedWalkthrough,
            title: walkthrough.0.into(),
            markdown: walkthrough.1.into(),
            skeleton_code: walkthrough.2.map(str::to_string),
        },
    ]
}
