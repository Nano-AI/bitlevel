//! Declarative 7-tier campaign catalog, Fast-Track placement trials, 4-tier progressive hints,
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
pub mod tier7;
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
    Rv32CheckKind, StarterTemplates, TechTreePos, VerificationSpec,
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
    fn campaign_has_exact_99_levels_across_all_7_tiers() {
        let levels = default_campaign_levels();
        let counts = catalog_counts(&levels);

        assert_eq!(counts.core_spine, 74, "expected 74 core spine levels");
        assert_eq!(
            counts.side_quests + counts.stretch_bosses,
            18,
            "expected 18 side-quests + stretch bosses"
        );
        assert_eq!(
            counts.placement_trials, 7,
            "expected 7 fast-track placement trials"
        );
        assert_eq!(counts.total, 99, "expected 99 total playable levels");

        for tier in TierId::ALL {
            let tier_lvls = levels_in_tier(tier);
            let min_lvls = if tier == TierId::Tier7Machine32 { 11 } else { 13 };
            assert!(
                tier_lvls.len() >= min_lvls,
                "tier {:?} should have >= {} levels, got {}",
                tier,
                min_lvls,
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
        assert_eq!(summary.total_levels, 99);
        assert_eq!(summary.cleared_levels, 2);
        assert_eq!(summary.tiers.len(), 7);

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

    #[test]
    fn tier7_reference_solutions_synthesize_and_pass_every_mission() {
        use bitlevel_core::{HintTier, Severity};
        use bitlevel_hdl::{synthesize_verilog_with_options, SynthOptions};
        use bitlevel_sim::rv32_kit::{doom_cartridge, test_kit};
        use bitlevel_sim::{
            check_cpu, verify_sequential, verify_truth_table, ComponentLibrary, DoomMachine,
            MedalThresholds as SimThresholds, Rv32, Rv32Stop, TurboSim,
        };

        // Check T6-SKIP unlocks 7.01 and T7-SKIP, and T7-SKIP unlocks all Tier 7 levels.
        let mut bundle = SaveBundle::default();
        let t6_rep = VerificationReport::empty_pass(LevelId::new("T6-SKIP"));
        let from_t6 = record_level_completion(&mut bundle, &t6_rep, false).expect("T6-SKIP passes");
        assert!(from_t6.contains(&LevelId::new("7.01")));
        assert!(from_t6.contains(&LevelId::new("T7-SKIP")));

        let t7_rep = VerificationReport::empty_pass(LevelId::new("T7-SKIP"));
        record_level_completion(&mut bundle, &t7_rep, false).expect("T7-SKIP passes");
        for lvl in levels_in_tier(TierId::Tier7Machine32) {
            assert!(
                is_level_unlocked(&bundle.progress, &lvl.id),
                "T7-SKIP must unlock {}",
                lvl.id
            );
        }

        // Verify inline RV32 binaries directly on the RV32 reference model.
        for (name, prog, exp_console) in [
            ("first_light", tier7::first_light_program(), "OK\n"),
            ("hello_from_c", tier7::hello_from_c_program(), "Hello from C!\n"),
        ] {
            let mut m = DoomMachine::new(&prog);
            let stop = Rv32::new().run(&mut m, 10_000);
            assert_eq!(stop, Some(Rv32Stop::Halted(0)), "{name}: {}", m.console());
            assert_eq!(m.console(), exp_console, "{name} console");
        }

        // Synthesize and verify every single Tier 7 level's WorkedWalkthrough RTL.
        let lib = ComponentLibrary::default();
        let tier7_levels = levels_in_tier(TierId::Tier7Machine32);
        assert_eq!(tier7_levels.len(), 11);

        for lvl in tier7_levels {
            let rtl = lvl
                .hints
                .iter()
                .find(|h| h.tier == HintTier::WorkedWalkthrough)
                .and_then(|h| h.skeleton_code.as_deref())
                .unwrap_or_else(|| panic!("{} missing WorkedWalkthrough RTL", lvl.id));
            let mod_name = lvl.id.0.replace('.', "_");
            let synth = synthesize_verilog_with_options(
                &mod_name,
                rtl,
                SynthOptions {
                    lower_arithmetic_to_gates: false,
                    run_linter: true,
                },
            );
            let allow_unused_dmem_rdata = matches!(lvl.id.0.as_str(), "7.04" | "7.05");
            let bad_diags: Vec<_> = synth
                .diagnostics
                .iter()
                .filter(|d| {
                    d.severity == Severity::Error
                        || !(allow_unused_dmem_rdata
                            && d.code == "HDL-W006"
                            && d.message.contains("dmem_rdata"))
                })
                .collect();
            assert!(
                bad_diags.is_empty(),
                "{} unexpected diagnostics: {:#?}",
                lvl.id,
                bad_diags
            );
            let nl = synth
                .netlist
                .unwrap_or_else(|| panic!("{} failed to synthesize", lvl.id));

            match &lvl.verification_spec {
                VerificationSpec::VerilogRtl { vectors, .. } => {
                    let is_seq = vectors.iter().any(|v| v.cycle > 0);
                    let rep = if is_seq {
                        verify_sequential(lvl.id.clone(), &nl, &lib, vectors, SimThresholds::default())
                    } else {
                        verify_truth_table(lvl.id.clone(), &nl, &lib, vectors, SimThresholds::default())
                    };
                    assert!(rep.passed, "{} failed verification: {:#?}", lvl.id, rep.results);
                }
                VerificationSpec::Rv32Core { checks } => {
                    for check in checks {
                        match check {
                            Rv32CheckKind::InlineProgram {
                                name,
                                program,
                                expected_console,
                                max_cycles,
                            } => {
                                let res = check_cpu(&nl, program, *max_cycles)
                                    .unwrap_or_else(|d| panic!("{} {name}: {d:#?}", lvl.id));
                                assert!(res.passed, "{} {name}: {:?}", lvl.id, res.failure_message);
                                if let Some(exp) = expected_console {
                                    assert_eq!(res.console, *exp, "{} {name} console", lvl.id);
                                }
                            }
                            Rv32CheckKind::KitGroups { groups, max_cycles } => {
                                let kit = test_kit();
                                for grp in groups {
                                    let (_, bin) = kit
                                        .iter()
                                        .find(|(n, _)| *n == grp.as_str())
                                        .unwrap_or_else(|| panic!("unknown kit group {grp}"));
                                    let res = check_cpu(&nl, bin, *max_cycles)
                                        .unwrap_or_else(|d| panic!("{} {grp}: {d:#?}", lvl.id));
                                    assert!(
                                        res.passed,
                                        "{} kit {grp}: {:?} (console: {:?})",
                                        lvl.id,
                                        res.failure_message,
                                        res.console
                                    );
                                }
                            }
                            Rv32CheckKind::DoomBoot { max_cycles } => {
                                let mut sim = TurboSim::compile_cpu(&nl)
                                    .unwrap_or_else(|d| panic!("{} doom compile: {d:#?}", lvl.id));
                                sim.reset_cpu();
                                let mut m = DoomMachine::new(doom_cartridge());
                                sim.run_cpu(&mut m, *max_cycles);
                                let console = m.console();
                                assert!(
                                    m.frames() >= 1
                                        || (console.contains("Z_Init")
                                            && console.contains("IWAD file 'doom1.wad' not found!")),
                                    "{} Doom boot did not complete startup: {console}",
                                    lvl.id
                                );
                                assert_eq!(m.unmapped_writes(), 0, "{} unmapped Doom writes", lvl.id);
                            }
                        }
                    }
                }
                other => panic!("{} unexpected VerificationSpec: {other:?}", lvl.id),
            }
        }
    }
}
