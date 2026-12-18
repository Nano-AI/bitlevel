//! Interactive 6-Tier Campaign Tech-Tree Map, Rank and Medal Mastery Strip, Tier Filter Bar,
//! Fast-Track Placement Trials, Free Explore toggle, and Sandbox Launchers.
//!
//! Restyled in the Solder-Mask Flight Bench material system: zero circles, beveled steel plates,
//! bundled Barlow Condensed display headings, and JetBrains Mono telemetry.

use crate::app::{BitLevelApp, FullscreenTarget};
use crate::materials::{self, Elevation, PlateKind};
use crate::theme;
use bitlevel_core::{LevelId, LevelMode, LevelTrack, Medal, PlayMode, TierId};
use bitlevel_curriculum::{placement_trial_for_tier, LevelSpec};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

fn mono_tag(label: impl Into<SharedString>, fg_hex: u32, border_hex: u32) -> Div {
    div()
        .h_flex()
        .items_center()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px_2()
        .py_0p5()
        .rounded(px(2.0))
        .bg(rgb(theme::STEEL_900))
        .border_1()
        .border_color(rgb(border_hex))
        .font_family(theme::FONT_MONO)
        .text_size(px(theme::T11))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(fg_hex))
        .child(label.into())
}

/// Render the full-screen interactive Campaign Tech-Tree and Sandbox Launcher.
pub fn render(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let summary = app.controller.campaign_summary();
    let (rank_title, rank_color) = engineer_rank(summary.total_xp, summary.cleared_levels);
    let free_explore = app.controller.save_bundle.progress.play_mode == PlayMode::Sandbox;
    let selected_filter = app.selected_tier_filter;

    let (mut bronze, mut silver, mut gold, mut silicon) = (0usize, 0usize, 0usize, 0usize);
    for comp in app.controller.save_bundle.progress.completions.values() {
        if comp.medals.contains(&Medal::Cleared) {
            bronze += 1;
        }
        if comp.medals.contains(&Medal::EfficiencyStar) {
            silver += 1;
        }
        if comp.medals.contains(&Medal::SpeedStar) {
            gold += 1;
        }
        if comp.medals.contains(&Medal::ArchitectCrown) {
            silicon += 1;
        }
    }

    let overall_pct = if summary.total_levels > 0 {
        (summary.cleared_levels as f32 / summary.total_levels as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let visible_tiers: Vec<TierId> = match selected_filter {
        Some(t) => vec![t],
        None => TierId::ALL.to_vec(),
    };

    div()
        .id("tech-tree-scroll")
        .v_flex()
        .size_full()
        .overflow_y_scroll()
        .bg(rgb(theme::STEEL_950))
        .p_6()
        .gap_5()
        // -------------------------------------------------------------------
        // 1. Campaign Header & Mastery Strip
        // -------------------------------------------------------------------
        .child(
            materials::panel(Elevation::Raised)
                .v_flex()
                .gap_4()
                .p_5()
                .child(
                    div()
                        .h_flex()
                        .justify_between()
                        .items_start()
                        .gap_4()
                        .when(app.is_fullscreen_target(&FullscreenTarget::CampaignMap), |h| {
                            h.pr(px(284.0))
                        })
                        .child(
                            div()
                                .v_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_2p5()
                                        .child(
                                            div()
                                                .font_family(theme::FONT_DISPLAY)
                                                .text_size(px(theme::T28))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(theme::INK))
                                                .child("HARDWARE CAMPAIGN"),
                                        )
                                        .child(mono_tag(rank_title, rank_color, rank_color)),
                                )
                                .child(
                                    div()
                                        .text_size(px(theme::T13))
                                        .text_color(rgb(theme::INK_2))
                                        .child("Build logic gates, sequential circuits, synthesizable Verilog, a 16-bit RISC CPU, Tiny-C programs, and a 32K-cell ASIC."),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    materials::plate_button(
                                        "toggle-free-explore",
                                        if free_explore {
                                            "FREE EXPLORE: ON"
                                        } else {
                                            "UNLOCK ALL LEVELS"
                                        },
                                        if free_explore {
                                            PlateKind::Primary
                                        } else {
                                            PlateKind::Secondary
                                        },
                                        free_explore,
                                    )
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        let next = if app.controller.save_bundle.progress.play_mode
                                            == PlayMode::Sandbox
                                        {
                                            PlayMode::Guided
                                        } else {
                                            PlayMode::Sandbox
                                        };
                                        app.controller.set_play_mode(next);
                                        let msg = if next == PlayMode::Sandbox {
                                            "Free explore enabled. Every level and all 25 Reference ICs are available."
                                        } else {
                                            "Guided campaign progression restored."
                                        };
                                        app.set_status(msg, false, cx);
                                    })),
                                )
                                .child(mono_tag(
                                    format!("{} XP", summary.total_xp),
                                    theme::AMBER,
                                    theme::STEEL_500,
                                ))
                                .child({
                                    let is_fs =
                                        app.is_fullscreen_target(&FullscreenTarget::CampaignMap);
                                    materials::plate_button(
                                        "tech-tree-fullscreen",
                                        if is_fs { "Exit Fullscreen" } else { "Fullscreen" },
                                        PlateKind::Secondary,
                                        is_fs,
                                    )
                                    .h(px(28.0))
                                    .px_2p5()
                                    .text_size(px(theme::T11))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.toggle_fullscreen_target(
                                            FullscreenTarget::CampaignMap,
                                            cx,
                                        );
                                    }))
                                }),
                        ),
                )
                // Progress Bar + Rectangular Medal Summary
                .child(
                    div()
                        .h_flex()
                        .justify_between()
                        .items_center()
                        .gap_4()
                        .child(
                            div()
                                .v_flex()
                                .flex_1()
                                .gap_1p5()
                                .child(
                                    div()
                                        .h_flex()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(px(theme::T13))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(theme::INK))
                                                .child(format!(
                                                    "Campaign progress: {} / {} levels cleared",
                                                    summary.cleared_levels, summary.total_levels
                                                )),
                                        )
                                        .child(
                                            div()
                                                .font_family(theme::FONT_MONO)
                                                .text_size(px(theme::T11))
                                                .text_color(rgb(theme::INK_3))
                                                .child(format!("{:.0}%", overall_pct * 100.0)),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .h(px(8.0))
                                        .rounded(px(2.0))
                                        .bg(rgb(theme::STEEL_950))
                                        .border_1()
                                        .border_color(rgb(theme::STEEL_500))
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .h_full()
                                                .w(relative(overall_pct))
                                                .bg(rgb(theme::AMBER)),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(mono_tag(
                                    format!("SILICON {silicon}"),
                                    theme::MEDAL_SILICON,
                                    theme::STEEL_500,
                                ))
                                .child(mono_tag(
                                    format!("GOLD {gold}"),
                                    theme::MEDAL_GOLD,
                                    theme::STEEL_500,
                                ))
                                .child(mono_tag(
                                    format!("SILVER {silver}"),
                                    theme::MEDAL_SILVER,
                                    theme::STEEL_500,
                                ))
                                .child(mono_tag(
                                    format!("BRONZE {bronze}"),
                                    theme::MEDAL_BRONZE,
                                    theme::STEEL_500,
                                )),
                        ),
                )
                // Quick Sandbox Launchers
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_2()
                        .pt_3()
                        .border_t_1()
                        .border_color(rgb(theme::STEEL_500))
                        .child(materials::engraved("SANDBOXES", theme::T11))
                        .children(
                            [
                                (0usize, "LOGIC & RTL SANDBOX"),
                                (1usize, "BL-16 COMPUTER SANDBOX"),
                                (2usize, "TINY TAPEOUT ASIC LAB"),
                            ]
                            .into_iter()
                            .map(|(idx, label)| {
                                let btn_id: SharedString = format!("sandbox-launch-{idx}").into();
                                materials::plate_button(btn_id, label, PlateKind::Secondary, false)
                                    .h(px(28.0))
                                    .px_2p5()
                                    .text_size(px(theme::T11))
                                    .on_click(cx.listener(move |app, _, window, cx| {
                                        app.select_sandbox(idx, window, cx);
                                    }))
                            }),
                        ),
                ),
        )
        // -------------------------------------------------------------------
        // 2. Tier Filter Bar
        // -------------------------------------------------------------------
        .child(
            div()
                .h_flex()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(
                    materials::plate_button(
                        "filter-all-tiers",
                        format!(
                            "ALL TIERS ({}/{})",
                            summary.cleared_levels, summary.total_levels
                        ),
                        if selected_filter.is_none() {
                            PlateKind::Secondary
                        } else {
                            PlateKind::Ghost
                        },
                        selected_filter.is_none(),
                    )
                    .h(px(28.0))
                    .px_2p5()
                    .text_size(px(theme::T11))
                    .when(selected_filter.is_none(), |btn| {
                        btn.border_color(rgb(theme::AMBER))
                    })
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.selected_tier_filter = None;
                        cx.notify();
                    })),
                )
                .children(TierId::ALL.into_iter().map(|tier| {
                    let mastery = summary.tiers.iter().find(|t| t.tier == tier);
                    let (cleared, total) = mastery
                        .map(|m| (m.cleared_levels, m.total_levels))
                        .unwrap_or((0, 0));
                    let is_sel = selected_filter == Some(tier);
                    let id: SharedString = format!("filter-tier-{}", tier as u8).into();
                    let label = format!("{} ({cleared}/{total})", tier_short_name(tier));
                    materials::plate_button(
                        id,
                        label,
                        if is_sel {
                            PlateKind::Secondary
                        } else {
                            PlateKind::Ghost
                        },
                        is_sel,
                    )
                    .h(px(28.0))
                    .px_2p5()
                    .text_size(px(theme::T11))
                    .when(is_sel, |btn| btn.border_color(rgb(theme::AMBER)))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.selected_tier_filter = Some(tier);
                        cx.notify();
                    }))
                })),
        )
        // -------------------------------------------------------------------
        // 3. Interactive Tier Swimlanes
        // -------------------------------------------------------------------
        .children(
            visible_tiers
                .into_iter()
                .map(|tier| render_tier_swimlane(app, tier, cx)),
        )
        .into_any_element()
}

fn render_tier_swimlane(
    app: &BitLevelApp,
    tier: TierId,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let accent = theme::tier_color(tier);
    let tier_levels: Vec<&LevelSpec> = app
        .controller
        .catalog
        .iter()
        .filter(|l| l.tier == tier)
        .collect();

    let core_levels: Vec<&LevelSpec> = tier_levels
        .iter()
        .copied()
        .filter(|l| l.track == LevelTrack::CoreSpine)
        .collect();
    let bonus_levels: Vec<&LevelSpec> = tier_levels
        .iter()
        .copied()
        .filter(|l| matches!(l.track, LevelTrack::SideQuest | LevelTrack::StretchBoss))
        .collect();

    let cleared_count = tier_levels
        .iter()
        .filter(|l| {
            app.controller
                .save_bundle
                .progress
                .completions
                .get(&l.id)
                .is_some_and(|c| c.cleared)
        })
        .count();
    let total_count = tier_levels.len();
    let trial_id = placement_trial_for_tier(tier);
    let trial_btn_id: SharedString = format!("fast-track-t{}", tier as u8).into();

    let mut container = materials::panel(Elevation::Flush)
        .v_flex()
        .gap_3()
        .p_4()
        // Swimlane Header
        .child(
            div()
                .h_flex()
                .justify_between()
                .items_center()
                .gap_3()
                .pb_2()
                .border_b_1()
                .border_color(rgb(theme::STEEL_500))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_2()
                        .child(div().w(px(6.0)).h(px(16.0)).rounded(px(1.5)).bg(accent))
                        .child(
                            div()
                                .font_family(theme::FONT_DISPLAY)
                                .text_size(px(theme::T20))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme::INK))
                                .child(tier.title().to_uppercase()),
                        )
                        .child(
                            div()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(theme::T11))
                                .text_color(rgb(theme::INK_3))
                                .child(format!("{cleared_count}/{total_count}")),
                        ),
                )
                .child(
                    materials::plate_button(
                        trial_btn_id,
                        format!("FAST-TRACK TRIAL ({})", trial_id),
                        PlateKind::Secondary,
                        false,
                    )
                    .h(px(28.0))
                    .px_2p5()
                    .border_color(rgb(theme::AMBER))
                    .text_size(px(theme::T11))
                    .text_color(rgb(theme::AMBER))
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.select_level(trial_id.clone(), window, cx);
                    })),
                ),
        )
        // Core Spine Grid
        .child(
            div()
                .v_flex()
                .gap_2()
                .child(materials::engraved("CORE SPINE", theme::T11))
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap_3()
                        .children(
                            core_levels
                                .into_iter()
                                .map(|spec| render_level_card(app, spec, accent, cx)),
                        ),
                ),
        );

    if !bonus_levels.is_empty() {
        container = container.child(
            div()
                .v_flex()
                .gap_2()
                .pt_3()
                .border_t_1()
                .border_color(rgb(theme::STEEL_500))
                .child(materials::engraved(
                    if tier == TierId::Tier6ProtocolAsic {
                        "STRETCH PROTOCOL BOSSES"
                    } else {
                        "OPTIONAL SIDE-QUESTS"
                    },
                    theme::T11,
                ))
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap_3()
                        .children(
                            bonus_levels
                                .into_iter()
                                .map(|spec| render_level_card(app, spec, accent, cx)),
                        ),
                ),
        );
    }

    container.into_any_element()
}

fn render_level_card(
    app: &BitLevelApp,
    spec: &LevelSpec,
    tier_accent: Rgba,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let unlocked = app.controller.is_level_unlocked(&spec.id);
    let completion = app
        .controller
        .save_bundle
        .progress
        .completions
        .get(&spec.id);
    let cleared = completion.is_some_and(|c| c.cleared);
    let is_active = app.controller.active_level_id == spec.id;

    let bg_col = if is_active {
        rgb(theme::STEEL_600)
    } else if unlocked {
        rgb(theme::STEEL_700)
    } else {
        rgb(theme::STEEL_900)
    };

    let border_col = if cleared {
        rgb(theme::SIG_ONE)
    } else if is_active {
        tier_accent
    } else if unlocked {
        rgb(theme::STEEL_500)
    } else {
        rgb(theme::STEEL_700)
    };

    let card_id: SharedString = format!("lvl-card-{}", spec.id.0).into();
    let level_id_click = spec.id.clone();
    let prereq_text = if spec.prerequisites.is_empty() {
        "Entry".to_string()
    } else {
        let joined: Vec<&str> = spec.prerequisites.iter().map(|p| p.0.as_str()).collect();
        format!("← {}", joined.join(", "))
    };
    let prereq_hint = prereq_text.clone();

    let status_pill = if cleared {
        let medals_count = completion.map(|c| c.medals.len()).unwrap_or(1);
        mono_tag(format!("✓ {medals_count}★"), theme::SIG_ONE, theme::SIG_ONE)
    } else if unlocked {
        mono_tag(mode_label(spec.mode), theme::INK_2, theme::STEEL_500)
    } else {
        mono_tag("LOCKED", theme::INK_3, theme::STEEL_700)
    };

    div()
        .id(card_id)
        .v_flex()
        .justify_between()
        .w(px(236.0))
        .min_h(px(116.0))
        .p_3()
        .gap_2()
        .rounded(px(3.0))
        .bg(bg_col)
        .border_1()
        .border_color(border_col)
        .opacity(if unlocked { 1.0 } else { 0.56 })
        .hover(move |s| {
            if unlocked {
                s.bg(rgb(theme::STEEL_600)).border_color(tier_accent)
            } else {
                s.opacity(0.70)
            }
        })
        .active(move |s| {
            if unlocked {
                s.bg(rgb(theme::STEEL_900))
            } else {
                s
            }
        })
        .on_click(cx.listener(move |app, _, window, cx| {
            if app.controller.is_level_unlocked(&level_id_click) {
                app.select_level(level_id_click.clone(), window, cx);
            } else {
                app.set_status(
                    format!(
                        "Level {} requires {}. Clear its prerequisite, pass the Fast-Track trial, or enable Unlock all levels.",
                        level_id_click, prereq_hint
                    ),
                    true,
                    cx,
                );
            }
        }))
        .child(
            div()
                .h_flex()
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(theme::T11))
                        .font_weight(FontWeight::BOLD)
                        .text_color(if unlocked {
                            tier_accent
                        } else {
                            rgb(theme::INK_3)
                        })
                        .child(spec.id.0.clone()),
                )
                .child(status_pill),
        )
        .child(
            div()
                .v_flex()
                .gap_0p5()
                .child(
                    div()
                        .font_family(theme::FONT_DISPLAY)
                        .text_size(px(theme::T15))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme::INK))
                        .child(spec.title.clone()),
                )
                .child(
                    div()
                        .text_size(px(theme::T13))
                        .text_color(rgb(theme::INK_3))
                        .child(spec.subtitle.clone()),
                ),
        )
        .child(
            div()
                .h_flex()
                .justify_between()
                .items_center()
                .pt_1p5()
                .border_t_1()
                .border_color(rgb(theme::STEEL_500))
                .child(
                    div()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(theme::T11))
                        .text_color(rgb(theme::INK_3))
                        .child(prereq_text),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_1()
                        .when_some(completion, |row, comp| {
                            row.children(comp.medals.iter().map(|m| {
                                div()
                                    .w(px(7.0))
                                    .h(px(5.0))
                                    .rounded(px(1.0))
                                    .bg(theme::medal_color(*m))
                            }))
                        })
                        .child(
                            div()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(theme::T11))
                                .text_color(rgb(theme::INK_2))
                                .child(format!("+{} XP", spec.xp_reward)),
                        ),
                ),
        )
        .into_any_element()
}

fn tier_short_name(tier: TierId) -> &'static str {
    match tier {
        TierId::Tier1Logic => "T1 LOGIC",
        TierId::Tier2Sequential => "T2 SEQUENTIAL",
        TierId::Tier3HdlBridge => "T3 VERILOG",
        TierId::Tier4CpuArch => "T4 BL-16 CPU",
        TierId::Tier5AssemblyC => "T5 ASM & C",
        TierId::Tier6ProtocolAsic => "T6 ASIC",
        TierId::Tier7Machine32 => "T7 32-BIT",
    }
}

fn mode_label(mode: LevelMode) -> &'static str {
    match mode {
        LevelMode::Schematic => "SCHEMATIC",
        LevelMode::Verilog => "VERILOG",
        LevelMode::DualMirror => "DUAL MIRROR",
        LevelMode::Assembly => "ASM",
        LevelMode::TinyC => "TINY-C",
        LevelMode::AsicProtocol => "ASIC",
        LevelMode::FastTrackTrial => "FAST-TRACK",
        LevelMode::Sandbox => "SANDBOX",
    }
}

fn engineer_rank(xp: u32, cleared: usize) -> (&'static str, u32) {
    if xp >= 6_000 || cleared >= 60 {
        ("SILICON TAPEOUT MASTER", theme::MEDAL_SILICON)
    } else if xp >= 3_800 || cleared >= 42 {
        ("SYSTEMS ARCHITECT", theme::MEDAL_GOLD)
    } else if xp >= 2_000 || cleared >= 28 {
        ("CPU ARCHITECT", theme::AMBER)
    } else if xp >= 900 || cleared >= 16 {
        ("RTL ENGINEER", theme::PIN_GOLD)
    } else if xp >= 250 || cleared >= 6 {
        ("LOGIC DESIGNER", theme::SIG_ONE)
    } else {
        ("GATE APPRENTICE", theme::AMBER)
    }
}

#[allow(dead_code)]
fn _assert_level_id_type(_id: &LevelId) {}
