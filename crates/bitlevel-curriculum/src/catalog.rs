//! Campaign catalog assembly, starter-schematic synthesis, and DAG validation across Tiers 1–7.

use crate::model::{CurriculumError, LevelSpec};
use crate::{tier1, tier2, tier3, tier4, tier5, tier6, tier7};
use bitlevel_core::{
    LevelId, LevelTrack, PinLayout, PortDef, PortDir, SchematicGraph, SchematicNodeKind, TierId,
    Vec2,
};
use std::collections::{BTreeMap, BTreeSet};

/// Build a clean starter [`SchematicGraph`] pre-populated with left-aligned inputs and right-aligned outputs.
pub fn starter_schematic_from_ports(name: &str, ports: &[PortDef]) -> SchematicGraph {
    let mut g = SchematicGraph::new(name);
    let mut in_y = 60.0f32;
    let mut out_y = 60.0f32;
    for port in ports {
        match port.dir {
            PortDir::Input => {
                g.add_node(
                    port.name.to_uppercase(),
                    SchematicNodeKind::InputPort {
                        name: port.name.clone(),
                        width: port.width,
                        key: None,
                    },
                    Vec2::new(40.0, in_y),
                    Vec2::new(72.0, 32.0),
                    vec![PinLayout {
                        name: "out".into(),
                        dir: PortDir::Output,
                        width: port.width,
                        offset: Vec2::new(72.0, 16.0),
                    }],
                );
                in_y += 64.0;
            }
            PortDir::Output => {
                g.add_node(
                    port.name.to_uppercase(),
                    SchematicNodeKind::OutputPort {
                        name: port.name.clone(),
                        width: port.width,
                    },
                    Vec2::new(520.0, out_y),
                    Vec2::new(72.0, 32.0),
                    vec![PinLayout {
                        name: "in".into(),
                        dir: PortDir::Input,
                        width: port.width,
                        offset: Vec2::new(0.0, 16.0),
                    }],
                );
                out_y += 64.0;
            }
            PortDir::InOut => {
                g.add_node(
                    port.name.to_uppercase(),
                    SchematicNodeKind::InOutPort {
                        name: port.name.clone(),
                        width: port.width,
                        pullup: port.pullup,
                    },
                    Vec2::new(520.0, out_y),
                    Vec2::new(84.0, 32.0),
                    vec![PinLayout {
                        name: "io".into(),
                        dir: PortDir::InOut,
                        width: port.width,
                        offset: Vec2::new(0.0, 16.0),
                    }],
                );
                out_y += 64.0;
            }
        }
    }
    g
}

/// Standard Tiny Tapeout 8x4 tile ASIC pinout shared across Tier 6 levels.
pub fn tiny_tapeout_ports() -> Vec<PortDef> {
    vec![
        PortDef::input("clk", 1),
        PortDef::input("rst_n", 1),
        PortDef::input("ena", 1),
        PortDef::input("ui_in", 8),
        PortDef::output("uo_out", 8),
        PortDef::inout("uio", 8, true, true),
    ]
}

/// Returns the complete 99-level BitLevel campaign catalog across Tiers 1–7:
/// - **74 Core Spine levels** (`14 + 10 + 10 + 10 + 10 + 10 + 10`, Tier 1 counting its two warm-ups)
/// - **18 Side-Quests & Stretch Bosses** (`3 + 3 + 2 + 2 + 3 + 5 + 0`)
/// - **7 Fast-Track Placement Trials** (`T1-SKIP` .. `T7-SKIP`)
pub fn default_campaign_levels() -> Vec<LevelSpec> {
    let mut levels = Vec::with_capacity(99);
    levels.extend(tier1::levels());
    levels.extend(tier2::levels());
    levels.extend(tier3::levels());
    levels.extend(tier4::levels());
    levels.extend(tier5::levels());
    levels.extend(tier6::levels());
    levels.extend(tier7::levels());
    levels
}

/// Look up a single level by its [`LevelId`].
pub fn level_by_id(id: &LevelId) -> Option<LevelSpec> {
    default_campaign_levels().into_iter().find(|l| &l.id == id)
}

/// Return all levels belonging to a specific [`TierId`].
pub fn levels_in_tier(tier: TierId) -> Vec<LevelSpec> {
    default_campaign_levels()
        .into_iter()
        .filter(|l| l.tier == tier)
        .collect()
}

/// Summary counts of campaign tracks for telemetry and validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogCounts {
    pub total: usize,
    pub core_spine: usize,
    pub side_quests: usize,
    pub stretch_bosses: usize,
    pub placement_trials: usize,
}

/// Compute campaign level counts across all tracks.
pub fn catalog_counts(levels: &[LevelSpec]) -> CatalogCounts {
    let mut counts = CatalogCounts {
        total: levels.len(),
        core_spine: 0,
        side_quests: 0,
        stretch_bosses: 0,
        placement_trials: 0,
    };
    for lvl in levels {
        match lvl.track {
            LevelTrack::CoreSpine => counts.core_spine += 1,
            LevelTrack::SideQuest => counts.side_quests += 1,
            LevelTrack::StretchBoss => counts.stretch_bosses += 1,
            LevelTrack::PlacementTrial => counts.placement_trials += 1,
        }
    }
    counts
}

/// Validate that the campaign prerequisite graph is a well-formed DAG with unique IDs,
/// zero dangling prerequisites, and zero cycles.
pub fn validate_campaign_dag(levels: &[LevelSpec]) -> Result<(), CurriculumError> {
    let mut index: BTreeMap<&str, &LevelSpec> = BTreeMap::new();
    for lvl in levels {
        if index.insert(lvl.id.0.as_str(), lvl).is_some() {
            return Err(CurriculumError::InvalidDag(format!(
                "duplicate level id `{}`",
                lvl.id
            )));
        }
    }

    // Check dangling prerequisites
    for lvl in levels {
        for prereq in &lvl.prerequisites {
            if !index.contains_key(prereq.0.as_str()) {
                return Err(CurriculumError::InvalidDag(format!(
                    "level `{}` references unknown prerequisite `{}`",
                    lvl.id, prereq
                )));
            }
        }
    }

    // Kahn's topological sort cycle detection
    let mut in_degree: BTreeMap<&str, usize> = BTreeMap::new();
    let mut dependents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for lvl in levels {
        in_degree.insert(lvl.id.0.as_str(), lvl.prerequisites.len());
        for prereq in &lvl.prerequisites {
            dependents
                .entry(prereq.0.as_str())
                .or_default()
                .push(lvl.id.0.as_str());
        }
    }

    let mut queue: Vec<&str> = in_degree
        .iter()
        .filter_map(|(&id, &deg)| if deg == 0 { Some(id) } else { None })
        .collect();
    let mut visited = BTreeSet::new();

    while let Some(curr) = queue.pop() {
        visited.insert(curr);
        if let Some(children) = dependents.get(curr) {
            for &child in children {
                if let Some(deg) = in_degree.get_mut(child) {
                    *deg -= 1;
                    if *deg == 0 {
                        queue.push(child);
                    }
                }
            }
        }
    }

    if visited.len() != levels.len() {
        return Err(CurriculumError::InvalidDag(format!(
            "cycle detected in campaign prerequisites ({} of {} reachable)",
            visited.len(),
            levels.len()
        )));
    }

    Ok(())
}
