//! Interactive 6-Tier Campaign Tech-Tree Map, Rank & Medal Mastery Strip, Tier Filter Bar,
//! Fast-Track Placement Trials, Free Explore (Unlock All) toggle, and Sandbox Launchers.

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

    // Count medals by tier across completed levels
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
                                                .child("BitLevel Hardware Campaign"),
                                        )
                                        .child(theme::badge(rank_title, rgb(rank_color))),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(theme::TEXT_SECONDARY))
                                        .child("From a single NAND gate to synthesizable Verilog, a custom 16-bit RISC CPU, Tiny-C, and a 32K-cell Protocol Emulator ASIC."),
                                ),
                        )
                        // Free Explore (Unlock All) toggle + Quick Stats
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    theme::action_btn(
                                        "toggle-free-explore",
                                        if free_explore {
                                            "Free Explore: ON (All 86 Unlocked)"
                                        } else {
                                            "Free Explore (Unlock All)"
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
                                            "Free Explore enabled — all 86 levels & 25 Reference ICs unlocked."
                                        } else {
                                            "Guided Campaign mode restored."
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
                // Progress Bar + Medal Breakdown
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
                                .gap_1()
                                .child(
                                    div()
                                        .h_flex()
                                        .justify_between()
                                        .text_xs()
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(theme::TEXT_PRIMARY))
                                                .child(format!(
                                                    "Campaign Mastery: {} / {} Levels Cleared",
                                                    summary.cleared_levels, summary.total_levels
                                                )),
                                        )
                                        .child(
                                            div()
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
                                .gap_2()
                                .child(theme::badge(
                                    format!("Silicon {silicon}"),
                                    rgb(theme::MEDAL_SILICON),
                                ))
                                .child(theme::badge(
                                    format!("Gold {gold}"),
                                    rgb(theme::MEDAL_GOLD),
                                ))
                                .child(theme::badge(
                                    format!("Silver {silver}"),
                                    rgb(theme::MEDAL_SILVER),
                                ))
                                .child(theme::badge(
                                    format!("Bronze {bronze}"),
                                    rgb(theme::MEDAL_BRONZE),
                                )),
                        ),
                )
                // Quick Sandbox Launchers
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_2()
                        .pt_2()
                        .border_t_1()
                        .border_color(rgb(theme::BORDER_SUBTLE))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child("SANDBOX LABS:"),
                        )
                        .children(
                            [
                                (0usize, "Logic & RTL Sandbox", theme::ACCENT_PRIMARY),
                                (1usize, "BL-16 Computer Sandbox", theme::WARNING),
                                (2usize, "Tiny Tapeout ASIC Lab", theme::MEDAL_SILICON),
                            ]
                            .into_iter()
                            .map(|(idx, label, col)| {
                                let btn_id: SharedString = format!("sandbox-launch-{idx}").into();
                                theme::action_btn(btn_id, label, None)
                                    .border_color(rgb(col))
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
                .gap_2()
                .child(
                    theme::action_btn(
                        "filter-all-tiers",
                        format!("All Tiers ({}/{})", summary.cleared_levels, summary.total_levels),
                        if selected_filter.is_none() {
                            Some(theme::ACCENT_PRIMARY)
                        } else {
                            None
                        },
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
                    theme::action_btn(
                        id,
                        label,
                        if is_sel {
                            Some(theme::ACCENT_PRIMARY)
                        } else {
                            None
                        },
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.selected_tier_filter = Some(tier);
                        cx.notify();
                    }))
                })),
        )
        // -------------------------------------------------------------------
        // 3. Interactive Tier Swimlanes
        // -------------------------------------------------------------------
        .children(visible_tiers.into_iter().map(|tier| {
            render_tier_swimlane(app, tier, cx)
        }))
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
        .border_t_2()
        .border_color(accent)
        // Swimlane Header
        .child(
            div()
                .h_flex()
                .justify_between()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_2()
                        .child(theme::badge(format!("TIER {}", tier as u8), accent))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme::TEXT_PRIMARY))
                                .child(tier.title()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child(format!("{cleared_count} / {total_count} cleared")),
                        ),
                )
                .child(
                    theme::action_btn(
                        trial_btn_id,
                        format!("Fast-Track Trial ⚡ ({})", trial_id),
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
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child("CORE CAMPAIGN SPINE"),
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

    // Side-Quests & Stretch Bosses
    if !bonus_levels.is_empty() {
        container = container.child(
            div()
                .v_flex()
                .gap_2()
                .pt_2()
                .border_t_1()
                .border_color(rgb(theme::BORDER_SUBTLE))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(if tier == TierId::Tier6ProtocolAsic {
                            "STRETCH PROTOCOL BOSSES (COMPETITION PREP)"
                        } else {
                            "OPTIONAL MASTERY SIDE-QUESTS"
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

    let border_col = if cleared {
        rgb(theme::SUCCESS)
    } else if is_active {
        tier_accent
    } else if unlocked {
        rgb(theme::BORDER_STRONG)
    } else {
        rgb(theme::BORDER_SUBTLE)
    };

    let card_id: SharedString = format!("lvl-card-{}", spec.id.0).into();
    let level_id_click = spec.id.clone();
    let prereq_text = if spec.prerequisites.is_empty() {
        "Entry Node".to_string()
    } else {
        let joined: Vec<&str> = spec.prerequisites.iter().map(|p| p.0.as_str()).collect();
        format!("← {}", joined.join(", "))
    };
    let prereq_hint = prereq_text.clone();

    let status_pill = if cleared {
        let medals_count = completion.map(|c| c.medals.len()).unwrap_or(1);
        theme::badge(format!("✓ {medals_count}★"), rgb(theme::SUCCESS))
    } else if unlocked {
        theme::badge(mode_label(spec.mode), tier_accent)
    } else {
        theme::badge("Locked", rgb(theme::TEXT_MUTED))
    };

    div()
        .id(card_id)
        .v_flex()
        .justify_between()
        .w(px(236.0))
        .min_h(px(116.0))
        .p_3()
        .gap_2()
        .rounded_md()
        .bg(if unlocked {
            rgb(theme::BG_ELEVATED)
        } else {
            rgb(theme::BG_PANEL)
        })
        .border_1()
        .border_color(border_col)
        .opacity(if unlocked { 1.0 } else { 0.58 })
        .cursor_pointer()
        .hover(move |s| {
            if unlocked {
                s.bg(rgb(theme::BG_HOVER)).border_color(tier_accent)
            } else {
                s.opacity(0.75)
            }
        })
        .on_click(cx.listener(move |app, _, window, cx| {
            if app.controller.is_level_unlocked(&level_id_click) {
                app.select_level(level_id_click.clone(), window, cx);
            } else {
                app.set_status(
                    format!(
                        "Level {} requires {} (or toggle Free Explore / pass Fast-Track Trial).",
                        level_id_click, prereq_hint
                    ),
                    true,
                    cx,
                );
            }
        }))
        // Top row: ID + Status/Mode pill
        .child(
            div()
                .h_flex()
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    div()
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
        // Middle: Title & Subtitle
        .child(
            div()
                .v_flex()
                .gap(px(2.0))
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
        // Footer: Prerequisite connector + XP / Earned Medal dots
        .child(
            div()
                .h_flex()
                .justify_between()
                .items_center()
                .pt_1()
                .border_t_1()
                .border_color(rgb(theme::BORDER_SUBTLE))
                .child(
                    div()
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
                                    .size(px(7.0))
                                    .rounded_full()
                                    .bg(theme::medal_color(*m))
                            }))
                        })
                        .child(
                            div()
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
        TierId::Tier1Logic => "T1: Logic",
        TierId::Tier2Sequential => "T2: Sequential",
        TierId::Tier3HdlBridge => "T3: Verilog RTL",
        TierId::Tier4CpuArch => "T4: BL-16 CPU",
        TierId::Tier5AssemblyC => "T5: ASM & Tiny-C",
        TierId::Tier6ProtocolAsic => "T6: Protocol ASIC",
    }
}

fn mode_label(mode: LevelMode) -> &'static str {
    match mode {
        LevelMode::Schematic => "Schematic",
        LevelMode::Verilog => "Verilog",
        LevelMode::DualMirror => "Dual Mirror",
        LevelMode::Assembly => "ASM",
        LevelMode::TinyC => "Tiny-C",
        LevelMode::AsicProtocol => "ASIC",
        LevelMode::FastTrackTrial => "Fast-Track",
        LevelMode::Sandbox => "Sandbox",
    }
}

fn engineer_rank(xp: u32, cleared: usize) -> (&'static str, u32) {
    if xp >= 6_000 || cleared >= 60 {
        ("Silicon Tapeout Master", theme::MEDAL_SILICON)
    } else if xp >= 3_800 || cleared >= 42 {
        ("Systems & Firmware Architect", theme::MEDAL_GOLD)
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

/// Helper used by tests to ensure level navigation helper exists cleanly.
#[allow(dead_code)]
fn _assert_level_id_type(_id: &LevelId) {}
