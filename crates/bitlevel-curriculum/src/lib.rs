//! Declarative 6-tier campaign catalog, Fast-Track placement trials, 4-tier progressive hints,
//! Reference Library ICs, and atomic player progress persistence.

use bitlevel_core::{HintEntry, LevelId, LevelMode, LevelTrack, PortDef, TierId};
use serde::{Deserialize, Serialize};

/// Declarative level descriptor shared between the campaign map and workspace runner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LevelSpec {
    pub id: LevelId,
    pub tier: TierId,
    pub track: LevelTrack,
    pub mode: LevelMode,
    pub title: String,
    pub summary: String,
    pub prerequisites: Vec<LevelId>,
    pub ports: Vec<PortDef>,
    pub hints: Vec<HintEntry>,
}

/// Scaffold catalog entry point (populated with full 6-tier campaign in Phase 2B).
pub fn default_campaign_levels() -> Vec<LevelSpec> {
    vec![LevelSpec {
        id: LevelId::new("1.01"),
        tier: TierId::Tier1Logic,
        track: LevelTrack::CoreSpine,
        mode: LevelMode::Schematic,
        title: "First Spark (NAND)".into(),
        summary: "Explore the universal NAND gate and verify its 4-row truth table.".into(),
        prerequisites: Vec::new(),
        ports: vec![
            PortDef::input("a", 1),
            PortDef::input("b", 1),
            PortDef::output("y", 1),
        ],
        hints: Vec::new(),
    }]
}
