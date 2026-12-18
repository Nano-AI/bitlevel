//! Atomic JSON save/load persistence (`ProgressStore`), immutable versioned user IC library
//! (`IC@v1`, `IC@v2`), XP / tier mastery telemetry, and prerequisite unlock management.

use crate::catalog::{default_campaign_levels, level_by_id};
use crate::fast_track::apply_fast_track_pass;
use crate::model::{CurriculumError, LevelSpec};
use crate::reference_lib::reference_library_components;
use bitlevel_core::{
    ComponentId, ComponentRef, CustomComponentDef, LevelId, LevelTrack, Medal, PlayMode,
    PlayerProgress, TierId, VerificationReport,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Full on-disk save bundle combining campaign progress and versioned user Component Factory ICs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SaveBundle {
    pub schema_version: u32,
    pub progress: PlayerProgress,
    pub user_components: UserComponentLibrary,
    pub total_xp: u32,
}

impl Default for SaveBundle {
    fn default() -> Self {
        Self {
            schema_version: 1,
            progress: PlayerProgress::default(),
            user_components: UserComponentLibrary::default(),
            total_xp: 0,
        }
    }
}

/// Immutable versioned storage for player-created custom components (`IC@v1`, `IC@v2`, ...).
///
/// Editing or optimizing a component creates a fresh higher version without silently mutating
/// older schematics that pin `IC@v1`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct UserComponentLibrary {
    /// Maps component ID -> ordered list of immutable version snapshots (`v1`, `v2`, ...).
    pub versions: BTreeMap<String, Vec<CustomComponentDef>>,
}

impl UserComponentLibrary {
    /// Save a new immutable version of a custom component, returning its assigned [`ComponentRef`].
    pub fn publish_version(&mut self, mut def: CustomComponentDef) -> ComponentRef {
        let id = def.component_ref.id.0.clone();
        let entry = self.versions.entry(id.clone()).or_default();
        let next_ver = entry
            .iter()
            .map(|c| c.component_ref.version)
            .max()
            .unwrap_or(0)
            + 1;
        let assigned = ComponentRef {
            id: ComponentId(id),
            version: next_ver,
        };
        def.component_ref = assigned.clone();
        def.is_reference_library = false;
        entry.push(def);
        assigned
    }

    /// Retrieve an exact pinned component snapshot (`IC@vN`).
    pub fn get(&self, comp_ref: &ComponentRef) -> Option<&CustomComponentDef> {
        self.versions
            .get(&comp_ref.id.0)?
            .iter()
            .find(|c| c.component_ref.version == comp_ref.version)
    }

    /// Retrieve the latest published version of a component ID.
    pub fn latest(&self, id: &str) -> Option<&CustomComponentDef> {
        self.versions.get(id)?.last()
    }

    /// Return all latest custom component definitions across the player's library.
    pub fn all_latest(&self) -> Vec<&CustomComponentDef> {
        self.versions.values().filter_map(|v| v.last()).collect()
    }
}

/// Per-tier mastery breakdown for the campaign dashboard and Tech-Tree header.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TierMastery {
    pub tier: TierId,
    pub total_levels: usize,
    pub cleared_levels: usize,
    pub core_total: usize,
    pub core_cleared: usize,
    pub total_medals: usize,
    pub mastery_percent: f32,
}

/// Overall campaign mastery summary.
#[derive(Debug, Clone, PartialEq)]
pub struct CampaignSummary {
    pub total_levels: usize,
    pub cleared_levels: usize,
    pub total_medals: usize,
    pub total_xp: u32,
    pub tiers: Vec<TierMastery>,
}

/// Crash-safe atomic JSON progress store.
///
/// Defaults on macOS to `~/Library/Application Support/BitLevel/progress.json`
/// (resolved via `dirs::data_dir()`), and supports custom paths for tests and portable workspaces.
#[derive(Debug, Clone)]
pub struct ProgressStore {
    path: PathBuf,
}

impl ProgressStore {
    /// Create a store targeting the OS standard application data directory
    /// (`~/Library/Application Support/BitLevel/progress.json` on macOS).
    pub fn default_location() -> Self {
        let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
        Self {
            path: base.join("BitLevel").join("progress.json"),
        }
    }

    /// Create a store targeting a specific file path (ideal for unit tests and portable saves).
    pub fn at_path(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Load the saved [`SaveBundle`] from disk, returning [`SaveBundle::default()`] if no save exists yet.
    pub fn load(&self) -> Result<SaveBundle, CurriculumError> {
        if !self.path.exists() {
            return Ok(SaveBundle::default());
        }
        let raw = fs::read_to_string(&self.path)?;
        let bundle: SaveBundle = serde_json::from_str(&raw)?;
        Ok(bundle)
    }

    /// Atomically persist `bundle` to disk via sibling temp file + `fs::rename`, preventing
    /// partial or corrupted save files on unexpected crashes.
    pub fn save_atomic(&self, bundle: &SaveBundle) -> Result<(), CurriculumError> {
        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let tmp_name = format!(
            ".{}.tmp.{}",
            self.path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("progress.json"),
            std::process::id()
        );
        let tmp_path = self.path.with_file_name(tmp_name);
        let json = serde_json::to_string_pretty(bundle)?;
        fs::write(&tmp_path, json)?;
        fs::rename(&tmp_path, &self.path)?;
        Ok(())
    }
}

/// Evaluate whether `level_id` is currently unlocked under `progress.play_mode` and prerequisite completions.
pub fn is_level_unlocked(progress: &PlayerProgress, level_id: &LevelId) -> bool {
    if progress.is_level_unlocked(level_id) {
        return true;
    }
    let Some(spec) = level_by_id(level_id) else {
        return false;
    };
    if spec.prerequisites.is_empty() {
        return true;
    }
    spec.prerequisites.iter().all(|prereq| {
        progress
            .completions
            .get(prereq)
            .is_some_and(|c| c.cleared)
    })
}

/// Return all components (both verified Reference Library ICs and player's latest custom Factory ICs)
/// available to place inside `level_id`.
pub fn available_components_for_level(
    bundle: &SaveBundle,
    level_id: &LevelId,
) -> Vec<CustomComponentDef> {
    let mut out = Vec::new();
    let unlocked_all = bundle.progress.play_mode == PlayMode::Sandbox;
    let is_tier6 = level_id.0.starts_with("6.") || level_id.0 == "T6-SKIP";

    for comp in reference_library_components() {
        let id = &comp.component_ref.id.0;
        if unlocked_all
            || bundle.progress.unlocked_components.contains(id)
            || (bundle.progress.play_mode == PlayMode::AsicFocus && is_tier6)
        {
            out.push(comp);
        }
    }

    for custom in bundle.user_components.all_latest() {
        out.push(custom.clone());
    }

    out
}

/// Record a passing verification report into `bundle`:
/// - Enforces Tier 6 single-netlist group lock (`require_same_netlist_group`) when configured
/// - Updates personal-best metrics, medals, and first-clear XP
/// - Unlocks declared components, tools, Fast-Track skips, and newly satisfied downstream levels!
pub fn record_level_completion(
    bundle: &mut SaveBundle,
    report: &VerificationReport,
    used_guided_hints: bool,
) -> Result<Vec<LevelId>, CurriculumError> {
    if !report.passed {
        return Ok(Vec::new());
    }
    let spec = level_by_id(&report.level_id)
        .ok_or_else(|| CurriculumError::LevelNotFound(report.level_id.0.clone()))?;

    // Enforce anti-hardcoding single-netlist group lock if applicable
    if let Some(group) = &spec.medals.require_same_netlist_group
        && let Some(actual_hash) = report.netlist_hash
    {
        if let Some(&expected_hash) = bundle.progress.netlist_group_hashes.get(group) {
            if expected_hash != actual_hash {
                return Err(CurriculumError::NetlistGroupMismatch {
                    group: group.clone(),
                    expected: expected_hash.to_hex(),
                    actual: actual_hash.to_hex(),
                });
            }
        } else {
            bundle
                .progress
                .netlist_group_hashes
                .insert(group.clone(), actual_hash);
        }
    }

    let was_cleared = bundle
        .progress
        .completions
        .get(&report.level_id)
        .is_some_and(|c| c.cleared);

    // Award XP on first clear + bonus XP for new ArchitectCrown medal
    let prev_had_crown = bundle
        .progress
        .completions
        .get(&report.level_id)
        .is_some_and(|c| c.medals.contains(&Medal::ArchitectCrown));

    bundle.progress.record_report(report, used_guided_hints);

    if !was_cleared {
        bundle.total_xp = bundle.total_xp.saturating_add(spec.xp_reward);
    }
    let now_has_crown = bundle
        .progress
        .completions
        .get(&report.level_id)
        .is_some_and(|c| c.medals.contains(&Medal::ArchitectCrown));
    if !prev_had_crown && now_has_crown {
        bundle.total_xp = bundle.total_xp.saturating_add(50);
    }

    // Unlock declared components and tools
    for comp in &spec.unlocks_components {
        bundle.progress.unlocked_components.insert(comp.clone());
    }
    for tool in &spec.unlocks_tools {
        bundle.progress.unlocked_tools.insert(tool.clone());
    }

    let mut newly_unlocked = Vec::new();

    // If this was a Placement Trial, apply full Fast-Track skip-ahead unlocks
    if spec.track == LevelTrack::PlacementTrial {
        let outcome = apply_fast_track_pass(&mut bundle.progress, &spec.id)?;
        newly_unlocked.extend(outcome.unlocked_levels);
    }

    // Unlock any downstream levels whose prerequisites are now 100% cleared
    for candidate in default_campaign_levels() {
        if bundle.progress.unlocked_levels.contains(&candidate.id) {
            continue;
        }
        if !candidate.prerequisites.is_empty()
            && candidate.prerequisites.iter().all(|p| {
                bundle
                    .progress
                    .completions
                    .get(p)
                    .is_some_and(|c| c.cleared)
            })
        {
            bundle.progress.unlocked_levels.insert(candidate.id.clone());
            newly_unlocked.push(candidate.id);
        }
    }

    Ok(newly_unlocked)
}

/// Compute per-tier and overall campaign mastery statistics for UI dashboards.
pub fn compute_campaign_summary(bundle: &SaveBundle, levels: &[LevelSpec]) -> CampaignSummary {
    let mut tiers = Vec::with_capacity(7);
    let mut total_cleared = 0usize;
    let mut total_medals = 0usize;

    for tier in TierId::ALL {
        let tier_levels: Vec<&LevelSpec> = levels.iter().filter(|l| l.tier == tier).collect();
        let total_levels = tier_levels.len();
        let core_total = tier_levels
            .iter()
            .filter(|l| l.track == LevelTrack::CoreSpine)
            .count();

        let mut cleared_levels = 0usize;
        let mut core_cleared = 0usize;
        let mut tier_medals = 0usize;

        for lvl in &tier_levels {
            if let Some(comp) = bundle.progress.completions.get(&lvl.id) {
                if comp.cleared {
                    cleared_levels += 1;
                    if lvl.track == LevelTrack::CoreSpine {
                        core_cleared += 1;
                    }
                }
                tier_medals += comp.medals.len();
            }
        }

        let mastery_percent = if total_levels == 0 {
            0.0
        } else {
            (cleared_levels as f32 / total_levels as f32) * 100.0
        };

        total_cleared += cleared_levels;
        total_medals += tier_medals;

        tiers.push(TierMastery {
            tier,
            total_levels,
            cleared_levels,
            core_total,
            core_cleared,
            total_medals: tier_medals,
            mastery_percent,
        });
    }

    CampaignSummary {
        total_levels: levels.len(),
        cleared_levels: total_cleared,
        total_medals,
        total_xp: bundle.total_xp,
        tiers,
    }
}
