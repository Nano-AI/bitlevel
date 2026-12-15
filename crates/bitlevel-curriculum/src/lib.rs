//! Declarative 6-tier campaign catalog, Fast-Track placement trials, 4-tier progressive hints,
//! verified Reference Library ICs, Sandbox presets, and atomic player progress persistence.

pub mod catalog;
pub mod debriefs;
pub mod fast_track;
pub mod guides;
pub mod missions;
pub mod model;
pub mod progress;
pub mod reference_lib;
pub mod tier1;
pub mod tier2;
pub mod tier3;
pub mod tier4;
pub mod tier5;
pub mod tier6;
pub mod translate;

pub use catalog::{
    catalog_counts, default_campaign_levels, level_by_id, levels_in_tier,
    starter_schematic_from_ports, tiny_tapeout_ports, validate_campaign_dag, CatalogCounts,
};
pub use fast_track::{
    apply_fast_track_pass, next_tier_gate_levels, placement_trial_for_tier, sandbox_presets,
    unlocked_reference_ics, FastTrackOutcome, SandboxPreset,
};
pub use debriefs::objective as mission_objective;
pub use guides::{concept_for, guided_steps, Concept, ConceptTable, GuideStep, StepCheck};
pub use missions::{
    mission_for, ContraptionKind, LampColor, MissionBrief, PayoffStep, PortLabel, PortRole,
};
pub use model::{
    CpuProgramExpectation, CurriculumError, LevelSpec, MedalThresholds, ProtocolTestSpec,
    StarterTemplates, TechTreePos, VerificationSpec,
};
pub use progress::{
    available_components_for_level, compute_campaign_summary, is_level_unlocked,
    record_level_completion, CampaignSummary, ProgressStore, SaveBundle, TierMastery,
    UserComponentLibrary,
};
pub use translate::{translation_for, Translation, PHRASEBOOK};
pub use reference_lib::{
    reference_component_by_id, reference_library_components, reference_library_entries,
    reference_verilog, ReferenceIcEntry,
};

#[cfg(test)]
mod tests {
    use super::*;
    use bitlevel_core::{
        LevelId, LevelTrack, Medal, NetlistHash, PlayMode, TierId, VerificationReport,
        TINY_TAPEOUT_CELL_BUDGET,
    };

    #[test]
    fn campaign_has_exact_86_levels_across_all_6_tiers() {
        let levels = default_campaign_levels();
        let counts = catalog_counts(&levels);

        assert_eq!(counts.core_spine, 62, "expected 62 core spine levels");
        assert_eq!(
            counts.side_quests + counts.stretch_bosses,
            18,
            "expected 18 side-quests + stretch bosses"
        );
        assert_eq!(
            counts.placement_trials, 6,
            "expected 6 fast-track placement trials"
        );
        assert_eq!(counts.total, 86, "expected 86 total playable levels");

        for tier in TierId::ALL {
            let tier_lvls = levels_in_tier(tier);
            assert!(
                tier_lvls.len() >= 13,
                "tier {:?} should have >= 13 levels, got {}",
                tier,
                tier_lvls.len()
            );
            let trials = tier_lvls
                .iter()
                .filter(|l| l.track == LevelTrack::PlacementTrial)
                .count();
            assert_eq!(trials, 1, "tier {:?} must have exactly 1 placement trial", tier);
        }
    }

    #[test]
    fn campaign_prerequisite_graph_is_valid_acyclic_dag() {
        let levels = default_campaign_levels();
        validate_campaign_dag(&levels).expect("campaign DAG must be acyclic with zero dangling IDs");
    }

    #[test]
    fn every_level_has_substantive_lesson_four_hints_checks_and_non_overlapping_layout() {
        let levels = default_campaign_levels();
        for lvl in &levels {
            assert!(
                lvl.lesson_markdown.trim().len() >= 100,
                "level {} has too-short lesson_markdown ({} chars)",
                lvl.id,
                lvl.lesson_markdown.len()
            );
            assert!(
                lvl.has_complete_hint_ladder(),
                "level {} is missing one or more of the 4 progressive hint tiers",
                lvl.id
            );
            assert!(
                lvl.verification_spec.has_executable_checks(),
                "level {} has empty verification_spec",
                lvl.id
            );
            assert!(!lvl.ports.is_empty(), "level {} has no ports", lvl.id);
            assert!(!lvl.concepts.is_empty(), "level {} has no concept tags", lvl.id);
        }

        // Verify no two Tech-Tree nodes overlap (minimum Euclidean distance >= 80 units)
        for i in 0..levels.len() {
            for j in (i + 1)..levels.len() {
                let a = levels[i].tech_tree_pos;
                let b = levels[j].tech_tree_pos;
                let dist = ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt();
                assert!(
                    dist >= 80.0,
                    "tech-tree overlap between {} ({:?}) and {} ({:?}): dist={:.1}",
                    levels[i].id,
                    a,
                    levels[j].id,
                    b,
                    dist
                );
            }
        }
    }

    #[test]
    fn reference_library_ics_and_asic_budget_are_valid() {
        let entries = reference_library_entries();
        assert!(entries.len() >= 24, "expected >= 24 verified Reference Library ICs");

        for entry in &entries {
            assert!(entry.component.is_reference_library);
            assert!(!entry.component.ports.is_empty());
            assert!(!entry.component.netlist.cells.is_empty());
            assert!(
                entry.verilog_source.contains("module "),
                "reference IC {} missing Verilog module",
                entry.component.component_ref.id.0
            );
        }

        let asic_top = reference_component_by_id("PROTOCOL_ASIC_TOP")
            .expect("PROTOCOL_ASIC_TOP must exist in Reference Library");
        assert!(
            asic_top.metrics.standard_cells <= TINY_TAPEOUT_CELL_BUDGET,
            "PROTOCOL_ASIC_TOP exceeds 32K cell budget: {}",
            asic_top.metrics.standard_cells
        );
        assert!(asic_top.metrics.fits_budget());
        assert!(reference_verilog("ALU8").is_some());
    }

    #[test]
    fn fast_track_trial_unlocks_next_tier_and_reference_ics() {
        let mut bundle = SaveBundle::default();
        assert!(is_level_unlocked(&bundle.progress, &LevelId::new("1.01")));
        assert!(is_level_unlocked(&bundle.progress, &LevelId::new("T1-SKIP")));
        assert!(!is_level_unlocked(&bundle.progress, &LevelId::new("2.01")));

        let mut report = VerificationReport::empty_pass(LevelId::new("T1-SKIP"));
        report.earned_medals = vec![Medal::Cleared, Medal::EfficiencyStar, Medal::ArchitectCrown];
        let newly_unlocked =
            record_level_completion(&mut bundle, &report, false).expect("T1-SKIP should apply");

        assert!(newly_unlocked.contains(&LevelId::new("2.01")));
        assert!(newly_unlocked.contains(&LevelId::new("T2-SKIP")));
        assert!(is_level_unlocked(&bundle.progress, &LevelId::new("2.01")));
        assert!(bundle.progress.unlocked_components.contains("ALU8"));
        assert_eq!(bundle.progress.play_mode, PlayMode::FastTrack);
        assert!(bundle.total_xp >= 250);

        let refs = unlocked_reference_ics(&bundle.progress);
        assert!(refs.iter().any(|c| c.component_ref.id.0 == "ALU8"));
    }

    #[test]
    fn atomic_save_load_versioned_ics_and_single_netlist_lock() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "bitlevel_curriculum_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        let save_path = tmp_dir.join("progress.json");
        let store = ProgressStore::at_path(&save_path);

        // Fresh load returns default without error
        let mut bundle = store.load().expect("default load should succeed");
        assert_eq!(bundle.total_xp, 0);

        // Publish immutable IC@v1 and IC@v2
        let base_alu = reference_component_by_id("ALU8").unwrap();
        let v1 = bundle.user_components.publish_version(base_alu.clone());
        let v2 = bundle.user_components.publish_version(base_alu);
        assert_eq!(v1.display_tag(), "ALU8@v1");
        assert_eq!(v2.display_tag(), "ALU8@v2");
        assert!(bundle.user_components.get(&v1).is_some());
        assert!(bundle.user_components.get(&v2).is_some());

        // Single-netlist group enforcement in Tier 6 (UART + SPI must match hardware hash)
        let mut uart_rep = VerificationReport::empty_pass(LevelId::new("6.07"));
        uart_rep.netlist_hash = Some(NetlistHash(0xDEAD_BEEF_1234_5678));
        record_level_completion(&mut bundle, &uart_rep, false).expect("first group hash locks");

        let mut spi_bad = VerificationReport::empty_pass(LevelId::new("6.08"));
        spi_bad.netlist_hash = Some(NetlistHash(0xCAFE_BABE_0000_0001));
        let err = record_level_completion(&mut bundle, &spi_bad, false)
            .expect_err("different netlist hash must be rejected in same group");
        assert!(matches!(err, CurriculumError::NetlistGroupMismatch { .. }));

        let mut spi_good = VerificationReport::empty_pass(LevelId::new("6.08"));
        spi_good.netlist_hash = Some(NetlistHash(0xDEAD_BEEF_1234_5678));
        record_level_completion(&mut bundle, &spi_good, false)
            .expect("matching netlist hash succeeds");

        // Atomic save and reload round-trip
        store.save_atomic(&bundle).expect("atomic save succeeds");
        let reloaded = store.load().expect("reload succeeds");
        assert_eq!(bundle, reloaded);

        let summary = compute_campaign_summary(&reloaded, &default_campaign_levels());
        assert_eq!(summary.total_levels, 86);
        assert_eq!(summary.cleared_levels, 2);
        assert_eq!(summary.tiers.len(), 6);

        let presets = sandbox_presets();
        assert_eq!(presets.len(), 3);

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn privacy_sanitization_audit_contains_zero_institutional_or_pii_markers() {
        let levels = default_campaign_levels();
        let presets = sandbox_presets();
        let refs = reference_library_entries();

        let mut corpus = String::new();
        for lvl in &levels {
            corpus.push_str(&lvl.title);
            corpus.push('\n');
            corpus.push_str(&lvl.subtitle);
            corpus.push('\n');
            corpus.push_str(&lvl.summary);
            corpus.push('\n');
            corpus.push_str(&lvl.lesson_markdown);
            corpus.push('\n');
            for h in &lvl.hints {
                corpus.push_str(&h.title);
                corpus.push('\n');
                corpus.push_str(&h.markdown);
                corpus.push('\n');
                if let Some(code) = &h.skeleton_code {
                    corpus.push_str(code);
                    corpus.push('\n');
                }
            }
        }
        for p in &presets {
            corpus.push_str(&p.title);
            corpus.push_str(&p.description);
        }
        for r in &refs {
            corpus.push_str(&r.component.display_name);
            corpus.push_str(&r.component.description);
            corpus.push_str(r.verilog_source);
        }

        let lower = corpus.to_ascii_lowercase();
        let forbidden_terms = [
            "university",
            "syllabus",
            "professor",
            "instructor",
            "semester",
            "quarter",
            "midterm",
            "homework",
            "gradebook",
            ".edu",
            "@gmail",
            "cse 3",
            "cse 4",
            "cs 2",
            "cs 3",
            "ece 2",
            "ece 3",
            "math 1",
            "math 2",
            "math 3",
        ];

        for term in forbidden_terms {
            assert!(
                !lower.contains(term),
                "privacy audit failed: forbidden term `{term}` found in curriculum corpus"
            );
        }
    }
}
