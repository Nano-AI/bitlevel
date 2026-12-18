//! Campaign progression, 7-tier level metadata, 4-tier hints, medals, test vectors,
//! verification reports, and player save progress.

use crate::diagnostics::Diagnostic;
use crate::logic::LogicVec;
use crate::metrics::CellMetrics;
use crate::netlist::NetlistHash;
use crate::protocol::WaveformTrace;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// The seven pedagogical campaign tiers of BitLevel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TierId {
    Tier1Logic = 1,
    Tier2Sequential = 2,
    Tier3HdlBridge = 3,
    Tier4CpuArch = 4,
    Tier5AssemblyC = 5,
    Tier6ProtocolAsic = 6,
    Tier7Machine32 = 7,
}

impl TierId {
    pub const ALL: [TierId; 7] = [
        Self::Tier1Logic,
        Self::Tier2Sequential,
        Self::Tier3HdlBridge,
        Self::Tier4CpuArch,
        Self::Tier5AssemblyC,
        Self::Tier6ProtocolAsic,
        Self::Tier7Machine32,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            Self::Tier1Logic => "Tier 1: Logic & Combinational Circuits",
            Self::Tier2Sequential => "Tier 2: Sequential Logic & Timing",
            Self::Tier3HdlBridge => "Tier 3: HDL Bridge (Schematic <-> Verilog)",
            Self::Tier4CpuArch => "Tier 4: CPU Architecture & Custom ISA",
            Self::Tier5AssemblyC => "Tier 5: Assembly & Tiny-C Abstraction",
            Self::Tier6ProtocolAsic => "Tier 6: Protocol Emulator ASIC Track",
            Self::Tier7Machine32 => "Tier 7: The 32-bit Machine",
        }
    }
}

/// Unique level identifier (e.g., `"1.01"`, `"3.04"`, `"T1-SKIP"`, `"6.S3"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LevelId(pub String);

impl LevelId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }
}

impl fmt::Display for LevelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Primary workspace editing mode for a level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LevelMode {
    Schematic,
    Verilog,
    DualMirror,
    Assembly,
    TinyC,
    AsicProtocol,
    FastTrackTrial,
    Sandbox,
}

/// Campaign track classification for a level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LevelTrack {
    CoreSpine,
    SideQuest,
    PlacementTrial,
    StretchBoss,
}

/// Global play mode selectable by the user at launch or in settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum PlayMode {
    #[default]
    Guided,
    FastTrack,
    Sandbox,
    AsicFocus,
}

/// Four-tier progressive hint ladder (`0` = Concept Primer .. `3` = Worked Walkthrough).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum HintTier {
    /// Level 0 — Free interactive concept primer (always visible).
    ConceptPrimer = 0,
    /// Level 1 — Socratic guiding prompt.
    SocraticPrompt = 1,
    /// Level 2 — Architectural blueprint / ghost overlay.
    GhostBlueprint = 2,
    /// Level 3 — Step-by-step worked walkthrough or annotated skeleton.
    WorkedWalkthrough = 3,
}

/// A single opt-in hint entry for a level.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HintEntry {
    pub tier: HintTier,
    pub title: String,
    pub markdown: String,
    pub skeleton_code: Option<String>,
}

/// Achievement medals earnable on each level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Medal {
    /// Passes 100% of functional and corner-case verification tests.
    Cleared,
    /// Meets or beats par area / gate / standard-cell / ROM-size budget.
    EfficiencyStar,
    /// Meets or beats par critical-path delay or clock-cycle budget.
    SpeedStar,
    /// Both Efficiency and Speed stars earned without Level 2/3 hints.
    ArchitectCrown,
}

/// Single stimulus/expected-output vector for combinational or multi-cycle testbenches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestVector {
    pub label: String,
    pub cycle: u64,
    pub inputs: BTreeMap<String, LogicVec>,
    pub expected_outputs: BTreeMap<String, LogicVec>,
}

/// Outcome of one test case or assertion within a verification suite.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestResult {
    pub name: String,
    pub passed: bool,
    pub failing_cycle: Option<u64>,
    pub expected: Option<String>,
    pub actual: Option<String>,
    pub detail: String,
}

/// Full verification report returned by the background simulation/testbench runner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerificationReport {
    pub level_id: LevelId,
    pub passed: bool,
    pub total_tests: usize,
    pub passed_tests: usize,
    pub total_cycles: u64,
    pub first_failure_cycle: Option<u64>,
    pub metrics: CellMetrics,
    pub netlist_hash: Option<NetlistHash>,
    pub earned_medals: Vec<Medal>,
    pub results: Vec<TestResult>,
    pub diagnostics: Vec<Diagnostic>,
    pub waveform: Option<WaveformTrace>,
}

impl VerificationReport {
    pub fn empty_pass(level_id: LevelId) -> Self {
        Self {
            level_id,
            passed: true,
            total_tests: 0,
            passed_tests: 0,
            total_cycles: 0,
            first_failure_cycle: None,
            metrics: CellMetrics::default(),
            netlist_hash: None,
            earned_medals: vec![Medal::Cleared],
            results: Vec::new(),
            diagnostics: Vec::new(),
            waveform: None,
        }
    }
}

/// Best recorded completion record for a single level.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LevelCompletion {
    pub cleared: bool,
    pub medals: BTreeSet<Medal>,
    pub best_gates: Option<u32>,
    pub best_delay: Option<u32>,
    pub best_cycles: Option<u64>,
    pub best_cells: Option<u32>,
    pub used_guided_hints: bool,
}

/// Persistent player profile & progression state saved atomically to local app data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerProgress {
    pub schema_version: u32,
    pub play_mode: PlayMode,
    pub completions: BTreeMap<LevelId, LevelCompletion>,
    pub unlocked_levels: BTreeSet<LevelId>,
    pub unlocked_components: BTreeSet<String>,
    pub unlocked_tools: BTreeSet<String>,
    /// Tracks locked structural netlist hashes per anti-hardcoding group (e.g., `"asic_capstone_v1"`).
    pub netlist_group_hashes: BTreeMap<String, NetlistHash>,
}

impl Default for PlayerProgress {
    fn default() -> Self {
        let mut unlocked_levels = BTreeSet::new();
        unlocked_levels.insert(LevelId::new("1.01"));
        unlocked_levels.insert(LevelId::new("T1-SKIP"));
        Self {
            schema_version: 1,
            play_mode: PlayMode::Guided,
            completions: BTreeMap::new(),
            unlocked_levels,
            unlocked_components: BTreeSet::new(),
            unlocked_tools: BTreeSet::new(),
            netlist_group_hashes: BTreeMap::new(),
        }
    }
}

impl PlayerProgress {
    /// Returns `true` if a level is playable under the current [`PlayMode`].
    pub fn is_level_unlocked(&self, id: &LevelId) -> bool {
        match self.play_mode {
            PlayMode::Sandbox => true,
            PlayMode::AsicFocus => id.0.starts_with("6.") || self.unlocked_levels.contains(id),
            PlayMode::Guided | PlayMode::FastTrack => self.unlocked_levels.contains(id),
        }
    }

    /// Record a passing verification report, updating personal-best metrics and medals.
    pub fn record_report(&mut self, report: &VerificationReport, used_guided_hints: bool) {
        if !report.passed {
            return;
        }
        let entry = self
            .completions
            .entry(report.level_id.clone())
            .or_insert_with(|| LevelCompletion {
                cleared: false,
                medals: BTreeSet::new(),
                best_gates: None,
                best_delay: None,
                best_cycles: None,
                best_cells: None,
                used_guided_hints,
            });

        entry.cleared = true;
        entry.used_guided_hints &= used_guided_hints;
        for &m in &report.earned_medals {
            entry.medals.insert(m);
        }
        entry.best_gates = Some(
            entry
                .best_gates
                .map_or(report.metrics.gate_count, |b| b.min(report.metrics.gate_count)),
        );
        entry.best_delay = Some(
            entry.best_delay.map_or(report.metrics.propagation_delay, |b| {
                b.min(report.metrics.propagation_delay)
            }),
        );
        entry.best_cells = Some(
            entry.best_cells.map_or(report.metrics.standard_cells, |b| {
                b.min(report.metrics.standard_cells)
            }),
        );
        entry.best_cycles = Some(
            entry
                .best_cycles
                .map_or(report.total_cycles, |b| b.min(report.total_cycles)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_progress_tracks_unlocks_and_personal_bests() {
        let mut progress = PlayerProgress::default();
        assert!(progress.is_level_unlocked(&LevelId::new("1.01")));
        assert!(!progress.is_level_unlocked(&LevelId::new("6.01")));

        let mut report = VerificationReport::empty_pass(LevelId::new("1.01"));
        report.metrics.gate_count = 4;
        report.earned_medals = vec![Medal::Cleared, Medal::EfficiencyStar];
        progress.record_report(&report, false);

        report.metrics.gate_count = 1;
        progress.record_report(&report, false);

        let comp = &progress.completions[&LevelId::new("1.01")];
        assert!(comp.cleared);
        assert_eq!(comp.best_gates, Some(1));
        assert!(comp.medals.contains(&Medal::EfficiencyStar));

        progress.play_mode = PlayMode::AsicFocus;
        assert!(progress.is_level_unlocked(&LevelId::new("6.01")));
    }
}
