//! Interactive 6-Tier Campaign Tech-Tree Map, Rank & Medal Mastery Strip, Tier Filter Bar,
//! Fast-Track Placement Trials, Free Explore (Unlock All) toggle, and Sandbox Launchers.
//!
//! Styled per GPUI Kit Design Guides: flat layered surfaces, hairline boundaries, restrained
//! accent budget, native arrow cursors, and clear sentence-case microcopy.

use crate::app::BitLevelApp;
use crate::theme;
use bitlevel_core::{LevelId, LevelMode, LevelTrack, Medal, PlayMode, TierId};
use bitlevel_curriculum::{placement_trial_for_tier, LevelSpec};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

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
        .bg(rgb(theme::BG_CANVAS))
        .p_6()
        .gap_5()
        // -------------------------------------------------------------------
        // 1. Campaign Header & Mastery Strip
        // -------------------------------------------------------------------
        .child(
            div()
                .v_flex()
                .gap_4()
                .p_5()
                .rounded_lg()
                .bg(rgb(theme::BG_PANEL))
                .border_1()
                .border_color(rgb(theme::BORDER_DEFAULT))
                .child(
                    div()
                        .h_flex()
                        .justify_between()
                        .items_start()
                        .gap_4()
                        .child(
                            div()
                                .v_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_xl()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(theme::TEXT_PRIMARY))
                                                .child("Hardware campaign"),
                                        )
                                        .child(theme::badge(rank_title, rgb(rank_color))),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(theme::TEXT_SECONDARY))
                                        .child("Progress from a single NAND gate to synthesizable Verilog, a 16-bit RISC CPU, Tiny-C, and a 32K-cell Protocol Emulator ASIC."),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    theme::action_btn(
                                        "toggle-free-explore",
                                        if free_explore {
                                            "Free explore: On"
                                        } else {
                                            "Unlock all levels"
                                        },
                                        if free_explore {
                                            Some(theme::ACCENT_SECONDARY)
                                        } else {
                                            None
                                        },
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
                                            "Free explore enabled. All 86 levels and 25 Reference ICs are available."
                                        } else {
                                            "Guided campaign progression restored."
                                        };
                                        app.set_status(msg, false, cx);
                                    })),
                                )
                                .child(theme::icon_pill(
                                    format!("{} XP", summary.total_xp),
                                    theme::BG_SURFACE,
                                    theme::ACCENT_PRIMARY,
                                )),
                        ),
                )
                // Progress Bar + Restrained Medal Summary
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
                                        .text_xs()
                                        .child(
                                            div()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rgb(theme::TEXT_PRIMARY))
                                                .child(format!(
                                                    "Campaign progress: {} / {} levels cleared",
                                                    summary.cleared_levels, summary.total_levels
                                                )),
                                        )
                                        .child(
                                            div()
                                                .font_family("Menlo")
                                                .text_color(rgb(theme::TEXT_MUTED))
                                                .child(format!("{:.0}%", overall_pct * 100.0)),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .h(px(6.0))
                                        .rounded_full()
                                        .bg(rgb(theme::BG_VOID))
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .h_full()
                                                .w(relative(overall_pct))
                                                .bg(rgb(theme::ACCENT_PRIMARY)),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(theme::icon_pill(
                                    format!("Silicon {silicon}"),
                                    theme::BG_SURFACE,
                                    theme::MEDAL_SILICON,
                                ))
                                .child(theme::icon_pill(
                                    format!("Gold {gold}"),
                                    theme::BG_SURFACE,
                                    theme::MEDAL_GOLD,
                                ))
                                .child(theme::icon_pill(
                                    format!("Silver {silver}"),
                                    theme::BG_SURFACE,
                                    theme::MEDAL_SILVER,
                                ))
                                .child(theme::icon_pill(
                                    format!("Bronze {bronze}"),
                                    theme::BG_SURFACE,
                                    theme::MEDAL_BRONZE,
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
                        .border_color(rgb(theme::BORDER_SUBTLE))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child("Sandboxes"),
                        )
                        .children(
                            [
                                (0usize, "Logic & RTL sandbox"),
                                (1usize, "BL-16 computer sandbox"),
                                (2usize, "Tiny Tapeout ASIC lab"),
                            ]
                            .into_iter()
                            .map(|(idx, label)| {
                                let btn_id: SharedString = format!("sandbox-launch-{idx}").into();
                                theme::action_btn(btn_id, label, None).on_click(cx.listener(
                                    move |app, _, window, cx| {
                                        app.select_sandbox(idx, window, cx);
                                    },
                                ))
                            }),
                        ),
                ),
        )
        // -------------------------------------------------------------------
        // 2. Tier Filter Bar (Quiet segmented filter strip)
        // -------------------------------------------------------------------
        .child(
            div()
                .h_flex()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(
                    theme::ghost_btn(
                        "filter-all-tiers",
                        format!(
                            "All tiers ({}/{})",
                            summary.cleared_levels, summary.total_levels
                        ),
                        selected_filter.is_none(),
                    )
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
                    theme::ghost_btn(id, label, is_sel).on_click(cx.listener(
                        move |app, _, _, cx| {
                            app.selected_tier_filter = Some(tier);
                            cx.notify();
                        },
                    ))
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

    let mut container = div()
        .v_flex()
        .gap_3()
        .p_4()
        .rounded_lg()
        .bg(rgb(theme::BG_SURFACE))
        .border_1()
        .border_color(rgb(theme::BORDER_DEFAULT))
        // Swimlane Header
        .child(
            div()
                .h_flex()
                .justify_between()
                .items_center()
                .gap_3()
                .pb_2()
                .border_b_1()
                .border_color(rgb(theme::BORDER_SUBTLE))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_2()
                        .child(div().size(px(8.0)).rounded_full().bg(accent))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::TEXT_PRIMARY))
                                .child(tier.title()),
                        )
                        .child(
                            div()
                                .font_family("Menlo")
                                .text_xs()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child(format!("{cleared_count}/{total_count}")),
                        ),
                )
                .child(
                    theme::action_btn(
                        trial_btn_id,
                        format!("Fast-track trial ({})", trial_id),
                        None,
                    )
                    .border_color(rgb(theme::WARNING))
                    .text_color(rgb(theme::WARNING))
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
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child("Core spine"),
                )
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
                .border_color(rgb(theme::BORDER_SUBTLE))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(if tier == TierId::Tier6ProtocolAsic {
                            "Stretch protocol bosses"
                        } else {
                            "Optional side-quests"
                        }),
                )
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
        rgb(theme::BG_ACTIVE)
    } else if unlocked {
        rgb(theme::BG_PANEL)
    } else {
        rgb(theme::BG_VOID)
    };

    let border_col = if cleared {
        rgb(theme::SUCCESS)
    } else if is_active {
        tier_accent
    } else if unlocked {
        rgb(theme::BORDER_DEFAULT)
    } else {
        rgb(theme::BORDER_SUBTLE)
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
        theme::badge(format!("✓ {medals_count}★"), rgb(theme::SUCCESS))
    } else if unlocked {
        theme::icon_pill(mode_label(spec.mode), theme::BG_SURFACE, theme::TEXT_SECONDARY)
    } else {
        theme::icon_pill("Locked", theme::BG_VOID, theme::TEXT_MUTED)
    };

    div()
        .id(card_id)
        .v_flex()
        .justify_between()
        .w(px(236.0))
        .min_h(px(112.0))
        .p_3()
        .gap_2()
        .rounded_md()
        .bg(bg_col)
        .border_1()
        .border_color(border_col)
        .opacity(if unlocked { 1.0 } else { 0.56 })
        .hover(move |s| {
            if unlocked {
                s.bg(rgb(theme::BG_HOVER)).border_color(tier_accent)
            } else {
                s.opacity(0.7)
            }
        })
        .active(move |s| {
            if unlocked {
                s.bg(rgb(theme::BG_ACTIVE))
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
                        .font_family("Menlo")
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(if unlocked {
                            tier_accent
                        } else {
                            rgb(theme::TEXT_MUTED)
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
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_PRIMARY))
                        .child(spec.title.clone()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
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
                .border_color(rgb(theme::BORDER_SUBTLE))
                .child(
                    div()
                        .font_family("Menlo")
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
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
                                    .size(px(6.0))
                                    .rounded_full()
                                    .bg(theme::medal_color(*m))
                            }))
                        })
                        .child(
                            div()
                                .font_family("Menlo")
                                .text_xs()
                                .text_color(rgb(theme::TEXT_SECONDARY))
                                .child(format!("+{} XP", spec.xp_reward)),
                        ),
                ),
        )
        .into_any_element()
}

fn tier_short_name(tier: TierId) -> &'static str {
    match tier {
        TierId::Tier1Logic => "T1 Logic",
        TierId::Tier2Sequential => "T2 Sequential",
        TierId::Tier3HdlBridge => "T3 Verilog",
        TierId::Tier4CpuArch => "T4 BL-16 CPU",
        TierId::Tier5AssemblyC => "T5 ASM & C",
        TierId::Tier6ProtocolAsic => "T6 ASIC",
    }
}

fn mode_label(mode: LevelMode) -> &'static str {
    match mode {
        LevelMode::Schematic => "Schematic",
        LevelMode::Verilog => "Verilog",
        LevelMode::DualMirror => "Dual mirror",
        LevelMode::Assembly => "ASM",
        LevelMode::TinyC => "Tiny-C",
        LevelMode::AsicProtocol => "ASIC",
        LevelMode::FastTrackTrial => "Fast-track",
        LevelMode::Sandbox => "Sandbox",
    }
}

fn engineer_rank(xp: u32, cleared: usize) -> (&'static str, u32) {
    if xp >= 6_000 || cleared >= 60 {
        ("Silicon Tapeout Master", theme::MEDAL_SILICON)
    } else if xp >= 3_800 || cleared >= 42 {
        ("Systems Architect", theme::MEDAL_GOLD)
    } else if xp >= 2_000 || cleared >= 28 {
        ("CPU Architect", theme::WARNING)
    } else if xp >= 900 || cleared >= 16 {
        ("RTL Engineer", theme::ACCENT_SECONDARY)
    } else if xp >= 250 || cleared >= 6 {
        ("Logic Designer", theme::SUCCESS)
    } else {
        ("Gate Apprentice", theme::ACCENT_PRIMARY)
    }
}

#[allow(dead_code)]
fn _assert_level_id_type(_id: &LevelId) {}
