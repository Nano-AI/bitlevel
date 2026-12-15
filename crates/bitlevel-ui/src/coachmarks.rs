//! Flight-Manual Mission Brief Sheet, Micro-Coachmarks, and Pop-Out Guide.
//!
//! - `render_brief_sheet`: 420px wide floating flight-manual sheet anchored under the mission bar
//!   showing the mission codename, situation, goal, port legend table, and 4-tier hint stepper.
//! - `render_micro_card`: 1-sentence onboarding tip anchored at top-left.
//! - `render_popout`: 368px floating guide drawer opened on demand with concise steps, table, and
//!   4-tier hint stepper.

use crate::app::{BitLevelApp, PopoutPanel};
use crate::materials::{self, Elevation, LampState, PlateKind};
use crate::theme;
use bitlevel_core::{HintEntry, HintTier, LevelMode, PortDir};
use bitlevel_curriculum::{LampColor, LevelSpec, PortRole};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Distilled guide summary extracted from a level's curriculum markdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConciseGuide {
    pub goal: String,
    pub steps: Vec<String>,
    pub table_rows: Vec<Vec<String>>,
}

/// Produce a crisp 1-sentence actionable micro-tip tailored to the current level and mode.
pub(crate) fn micro_tip_for_level(spec: &LevelSpec) -> String {
    match spec.id.0.as_str() {
        "1.01" => "Drag NAND out of the parts bay onto the board, wire a and b into it, then wire y.".into(),
        "1.02" => "Drag one NAND gate and wire input a into BOTH of its inputs to invert the signal.".into(),
        "1.03" => "Combine NAND gates for AND and OR. Click any Test Panel column to drive inputs live.".into(),
        _ => match spec.mode {
            LevelMode::Schematic => format!(
                "Place parts from the bay, wire the pins, then press Test Circuit (⌘⏎): {}.",
                short_clause(&spec.subtitle, 46)
            ),
            LevelMode::DualMirror => "Build on the board or switch to Verilog (⌘2) to edit live RTL side by side.".into(),
            LevelMode::Verilog => "Write synthesizable Verilog in the code panel (⌘2), then press Test Circuit (⌘⏎).".into(),
            LevelMode::Assembly => "Write BL-16 assembly in Firmware mode (⌘3) and watch registers react live.".into(),
            LevelMode::TinyC => "Edit Tiny-C in Firmware mode (⌘3) to inspect IR, BL-16 ASM, and hardware output.".into(),
            LevelMode::AsicProtocol => "Load or edit BitPIO firmware in Firmware mode (⌘3) to stream bytes to the CRT.".into(),
            LevelMode::FastTrackTrial => "Fast-Track Trial: pass this build in schematic or code to open the next tier.".into(),
            LevelMode::Sandbox => "Open bench: drag any component or open Verilog mode to build freely.".into(),
        },
    }
}

/// Extract a concise guide (`goal`, max 4 short bullets, optional compact table) from `spec`.
pub(crate) fn extract_concise_guide(spec: &LevelSpec) -> ConciseGuide {
    let mut steps = Vec::new();
    let mut table_rows = Vec::new();
    let mut in_code = false;

    for raw_line in spec.lesson_markdown.lines() {
        let line = raw_line.trim();
        if line.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code || line.is_empty() {
            continue;
        }

        if line.starts_with('|') && line.ends_with('|') && table_rows.len() < 6 {
            let cells: Vec<String> = line
                .trim_matches('|')
                .split('|')
                .map(|c| strip_md_inline(c.trim()))
                .collect();
            let is_sep = cells
                .iter()
                .all(|c| !c.is_empty() && c.chars().all(|ch| ch == '-' || ch == ':' || ch == ' '));
            if !is_sep && !cells.is_empty() {
                table_rows.push(cells);
            }
            continue;
        }

        if let Some(bullet) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* "))
            && steps.len() < 4
        {
            let cleaned = strip_md_inline(bullet);
            if !cleaned.is_empty() {
                steps.push(short_clause(&cleaned, 110));
            }
        }
    }

    if steps.is_empty() {
        for raw_line in spec.lesson_markdown.lines() {
            let line = raw_line.trim();
            if line.is_empty()
                || line.starts_with('#')
                || line.starts_with('|')
                || line.starts_with("```")
            {
                continue;
            }
            let cleaned = strip_md_inline(line);
            if cleaned.len() >= 12 {
                steps.push(short_clause(&cleaned, 110));
                if steps.len() >= 3 {
                    break;
                }
            }
        }
    }

    let goal = if !spec.summary.trim().is_empty() {
        short_clause(spec.summary.trim(), 120)
    } else {
        spec.subtitle.clone()
    };

    ConciseGuide {
        goal,
        steps,
        table_rows,
    }
}

fn strip_md_inline(raw: &str) -> String {
    raw.replace("**", "").replace('`', "").trim().to_string()
}

fn short_clause(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let cut: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{}…", cut.trim_end())
    }
}

/// Optional 1-sentence floating onboarding coachmark shown on entry levels.
pub fn render_micro_card(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Option<AnyElement> {
    if app.active_popout.is_some() || app.coachmark_dismissed || app.brief_open {
        return None;
    }
    let spec = app.controller.active_level()?;
    let is_onboarding = matches!(
        spec.id.0.as_str(),
        "1.01" | "1.02" | "1.03" | "2.01" | "3.01" | "4.01" | "5.01" | "6.01"
    );
    if !is_onboarding {
        return None;
    }
    if app
        .controller
        .last_verification
        .as_ref()
        .is_some_and(|r| r.passed && r.level_id == spec.id)
    {
        return None;
    }

    let tip = micro_tip_for_level(spec);

    Some(
        materials::panel(Elevation::Floating)
            .absolute()
            .top(px(12.0))
            .left(px(12.0))
            .max_w(px(440.0))
            .h_flex()
            .items_center()
            .justify_between()
            .gap_2p5()
            .pl_2p5()
            .pr_2()
            .py_1p5()
            .border_l(px(3.0))
            .border_color(rgb(theme::AMBER))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(theme::T13))
                    .text_color(rgb(theme::INK))
                    .child(tip),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_1()
                    .flex_shrink_0()
                    .child(
                        materials::plate_button("coach-open-brief", "BRIEF", PlateKind::Ghost, false)
                            .h(px(24.0))
                            .px_2()
                            .text_size(px(theme::T11))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.brief_open = true;
                                cx.notify();
                            })),
                    )
                    .child(
                        materials::plate_button("coach-dismiss", "DISMISS", PlateKind::Secondary, false)
                            .h(px(24.0))
                            .px_2()
                            .text_size(px(theme::T11))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.coachmark_dismissed = true;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element(),
    )
}

// ---------------------------------------------------------------------------
// Flight-Manual Brief Sheet (Phase 6 Mission Briefing)
// ---------------------------------------------------------------------------

/// Rectangular micro-glyph for a mission port role (never a circle).
fn render_role_glyph(role: PortRole, lamp: Option<LampColor>) -> Div {
    let lamp_state = match lamp.unwrap_or(LampColor::Green) {
        LampColor::Amber => LampState::Amber,
        LampColor::Green => LampState::Green,
        LampColor::Red => LampState::Red,
        LampColor::Ice => LampState::Ice,
    };

    match role {
        PortRole::Lamp => materials::annunciator("LMP", lamp_state, 34.0, 16.0),
        PortRole::Key => div()
            .h_flex()
            .items_center()
            .justify_center()
            .gap(px(2.0))
            .w(px(34.0))
            .h(px(16.0))
            .rounded(px(2.0))
            .bg(rgb(theme::STEEL_900))
            .border_1()
            .border_color(rgb(theme::COPPER))
            .child(div().w(px(5.0)).h(px(8.0)).bg(rgb(theme::AMBER)))
            .child(div().w(px(10.0)).h(px(3.0)).bg(rgb(theme::COPPER_HI))),
        PortRole::Switch => div()
            .h_flex()
            .items_center()
            .w(px(34.0))
            .h(px(16.0))
            .p(px(2.0))
            .rounded(px(2.0))
            .bg(rgb(theme::STEEL_900))
            .border_1()
            .border_color(rgb(theme::STEEL_500))
            .child(div().w(px(14.0)).h_full().bg(rgb(theme::SIG_ONE)))
            .child(div().flex_1().h_full().bg(rgb(theme::STEEL_700))),
        PortRole::Button => div()
            .h_flex()
            .items_center()
            .justify_center()
            .w(px(34.0))
            .h(px(16.0))
            .rounded(px(2.0))
            .bg(rgb(theme::STEEL_700))
            .border_1()
            .border_color(rgb(theme::AMBER))
            .child(div().w(px(12.0)).h(px(6.0)).bg(rgb(theme::AMBER))),
        PortRole::DipBank => div()
            .h_flex()
            .items_center()
            .justify_center()
            .gap(px(2.0))
            .w(px(34.0))
            .h(px(16.0))
            .rounded(px(2.0))
            .bg(rgb(theme::STEEL_900))
            .border_1()
            .border_color(rgb(theme::STEEL_500))
            .child(div().w(px(4.0)).h(px(8.0)).bg(rgb(theme::SIG_ONE)))
            .child(div().w(px(4.0)).h(px(8.0)).bg(rgb(theme::STEEL_600)))
            .child(div().w(px(4.0)).h(px(8.0)).bg(rgb(theme::SIG_ONE)))
            .child(div().w(px(4.0)).h(px(8.0)).bg(rgb(theme::STEEL_600))),
        PortRole::Clock => div()
            .h_flex()
            .items_center()
            .justify_center()
            .w(px(34.0))
            .h(px(16.0))
            .rounded(px(2.0))
            .bg(rgb(theme::STEEL_900))
            .border_1()
            .border_color(rgb(theme::SIG_Z))
            .font_family(theme::FONT_MONO)
            .text_size(px(theme::T11))
            .text_color(rgb(theme::SIG_Z))
            .child("CLK"),
        PortRole::Actuator => div()
            .h_flex()
            .items_center()
            .justify_center()
            .gap(px(2.0))
            .w(px(34.0))
            .h(px(16.0))
            .rounded(px(2.0))
            .bg(rgb(theme::STEEL_900))
            .border_1()
            .border_color(rgb(theme::AMBER))
            .child(div().w(px(14.0)).h(px(4.0)).bg(rgb(theme::AMBER)))
            .child(div().w(px(4.0)).h(px(8.0)).bg(rgb(theme::SILK))),
        PortRole::Display => div()
            .h_flex()
            .items_center()
            .justify_center()
            .w(px(34.0))
            .h(px(16.0))
            .rounded(px(2.0))
            .bg(rgb(theme::STEEL_950))
            .border_1()
            .border_color(rgb(theme::AMBER))
            .font_family(theme::FONT_MONO)
            .text_size(px(theme::T11))
            .text_color(rgb(theme::AMBER))
            .child("88"),
        PortRole::Meter => div()
            .h_flex()
            .items_end()
            .justify_center()
            .gap(px(2.0))
            .w(px(34.0))
            .h(px(16.0))
            .pb(px(2.0))
            .rounded(px(2.0))
            .bg(rgb(theme::STEEL_950))
            .border_1()
            .border_color(rgb(theme::STEEL_500))
            .child(div().w(px(4.0)).h(px(4.0)).bg(rgb(theme::SIG_ONE)))
            .child(div().w(px(4.0)).h(px(7.0)).bg(rgb(theme::AMBER)))
            .child(div().w(px(4.0)).h(px(10.0)).bg(rgb(theme::SIG_X))),
    }
}

/// Rectangular direction tag for fallback level ports when no authored mission exists.
fn render_dir_glyph(dir: PortDir) -> Div {
    let (label, accent) = match dir {
        PortDir::Input => ("IN", theme::AMBER),
        PortDir::Output => ("OUT", theme::SIG_ONE),
        PortDir::InOut => ("I/O", theme::SIG_Z),
    };
    div()
        .h_flex()
        .items_center()
        .justify_center()
        .w(px(34.0))
        .h(px(16.0))
        .rounded(px(2.0))
        .bg(rgb(theme::STEEL_900))
        .border_1()
        .border_color(rgb(accent))
        .font_family(theme::FONT_MONO)
        .text_size(px(theme::T11))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(accent))
        .child(label)
}

fn role_tag_label(role: PortRole) -> &'static str {
    match role {
        PortRole::Switch => "SWITCH",
        PortRole::Key => "KEY",
        PortRole::Button => "BUTTON",
        PortRole::DipBank => "DIP BANK",
        PortRole::Clock => "CLOCK",
        PortRole::Lamp => "LAMP",
        PortRole::Actuator => "ACTUATOR",
        PortRole::Display => "DISPLAY",
        PortRole::Meter => "METER",
    }
}

/// Render the 420px flight-manual brief sheet below the mission bar when `app.brief_open` is set.
///
/// Reads `app.controller.active_mission` when available and falls back to `LevelSpec` title,
/// summary, and port declarations when mission copy is absent.
pub fn render_brief_sheet(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Option<AnyElement> {
    if !app.brief_open {
        return None;
    }

    let mission = app.controller.active_mission.clone();
    let spec = app.controller.active_level().cloned();

    let (level_id_str, codename, situation, goal) = match (&mission, &spec) {
        (Some(m), Some(s)) => (
            m.level.0.clone(),
            m.codename.clone(),
            if m.situation.trim().is_empty() {
                s.subtitle.clone()
            } else {
                m.situation.clone()
            },
            if m.goal.trim().is_empty() {
                s.summary.clone()
            } else {
                m.goal.clone()
            },
        ),
        (Some(m), None) => (
            m.level.0.clone(),
            m.codename.clone(),
            m.situation.clone(),
            m.goal.clone(),
        ),
        (None, Some(s)) => (
            s.id.0.clone(),
            s.title.to_uppercase(),
            s.subtitle.clone(),
            if s.summary.trim().is_empty() {
                s.subtitle.clone()
            } else {
                s.summary.clone()
            },
        ),
        (None, None) => {
            let (title, desc) = app
                .controller
                .active_sandbox_idx
                .and_then(|i| app.controller.sandbox_presets.get(i))
                .map(|p| (p.title.to_uppercase(), p.description.clone()))
                .unwrap_or_else(|| {
                    (
                        "HARDWARE SANDBOX".into(),
                        "Open bench with unlocked parts and hardware displays.".into(),
                    )
                });
            ("SANDBOX".into(), title, desc, "Build and test freely.".into())
        }
    };

    // Build Port Legend rows (from MissionBrief.port_labels, falling back to LevelSpec.ports).
    let mut port_rows: Vec<Div> = Vec::new();
    if let Some(m) = &mission
        && !m.port_labels.is_empty()
    {
        for pl in &m.port_labels {
            let width_suffix = spec
                .as_ref()
                .and_then(|s| s.ports.iter().find(|p| p.name == pl.port))
                .filter(|p| p.width > 1)
                .map(|p| format!("[{}:0]", p.width - 1))
                .unwrap_or_default();

            port_rows.push(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_2p5()
                    .py_1p5()
                    .border_b_1()
                    .border_color(rgb(theme::STEEL_700))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(render_role_glyph(pl.role, pl.lamp))
                            .child(
                                div()
                                    .font_family(theme::FONT_DISPLAY)
                                    .font_weight(FontWeight::BOLD)
                                    .text_size(px(theme::T15))
                                    .text_color(rgb(theme::INK))
                                    .whitespace_nowrap()
                                    .child(pl.label.clone()),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .font_family(theme::FONT_MONO)
                                    .text_size(px(theme::T11))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(theme::AMBER))
                                    .child(format!("{}{width_suffix}", pl.port)),
                            )
                            .child(
                                div()
                                    .font_family(theme::FONT_MONO)
                                    .text_size(px(theme::T11))
                                    .text_color(rgb(theme::INK_3))
                                    .child(role_tag_label(pl.role)),
                            ),
                    ),
            );
        }
    } else if let Some(s) = &spec {
        for p in &s.ports {
            let port_mono = if p.width > 1 {
                format!("{}[{}:0]", p.name, p.width - 1)
            } else {
                p.name.clone()
            };
            port_rows.push(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_2p5()
                    .py_1p5()
                    .border_b_1()
                    .border_color(rgb(theme::STEEL_700))
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .child(render_dir_glyph(p.dir))
                            .child(
                                div()
                                    .font_family(theme::FONT_DISPLAY)
                                    .font_weight(FontWeight::BOLD)
                                    .text_size(px(theme::T15))
                                    .text_color(rgb(theme::INK))
                                    .whitespace_nowrap()
                                    .child(p.name.to_uppercase()),
                            ),
                    )
                    .child(
                        div()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(theme::T11))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme::AMBER))
                            .child(port_mono),
                    ),
            );
        }
    }

    // 4-Tier Hint Stepper restyled as tactile steel plate buttons.
    let revealed = app.controller.revealed_hints;
    let hint_tiers = [
        (1usize, HintTier::ConceptPrimer, "1 IDEA"),
        (2usize, HintTier::SocraticPrompt, "2 PROMPT"),
        (3usize, HintTier::GhostBlueprint, "3 BLUEPRINT"),
        (4usize, HintTier::WorkedWalkthrough, "4 SOLUTION"),
    ];
    let active_hint: Option<HintEntry> = spec.as_ref().and_then(|s| {
        if revealed > 0 {
            let target_tier = hint_tiers[revealed.min(4) - 1].1;
            s.hints.iter().find(|h| h.tier == target_tier).cloned()
        } else {
            None
        }
    });

    let hint_block = spec.as_ref().map(|_| {
        let stepper_row = div()
            .h_flex()
            .items_center()
            .gap_1()
            .children(hint_tiers.into_iter().map(|(step_num, _, label)| {
                let is_active = revealed == step_num;
                let is_unlocked = revealed >= step_num;
                let btn_id: SharedString = format!("brief-hint-step-{step_num}").into();
                let kind = if is_active {
                    PlateKind::Primary
                } else if is_unlocked {
                    PlateKind::Secondary
                } else {
                    PlateKind::Ghost
                };
                materials::plate_button(btn_id, label, kind, is_active)
                    .flex_1()
                    .h(px(28.0))
                    .px_1p5()
                    .text_size(px(theme::T11))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.controller.revealed_hints = step_num;
                        cx.notify();
                    }))
            }));

        div()
            .v_flex()
            .gap_2()
            .pt_2p5()
            .border_t_1()
            .border_color(rgb(theme::STEEL_500))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(materials::engraved(
                        format!("HINTS · {revealed}/4"),
                        theme::T11,
                    ))
                    .when(revealed < 4, |row| {
                        row.child(
                            materials::plate_button(
                                "brief-next-hint",
                                "NEXT HINT",
                                PlateKind::Secondary,
                                false,
                            )
                            .h(px(24.0))
                            .px_2()
                            .text_size(px(theme::T11))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.controller.reveal_next_hint();
                                cx.notify();
                            })),
                        )
                    }),
            )
            .child(stepper_row)
            .when_some(active_hint, |sec, entry| {
                let short_hint = short_clause(&strip_md_inline(&entry.markdown), 260);
                sec.child(
                    materials::well()
                        .v_flex()
                        .gap_1p5()
                        .p_2p5()
                        .child(
                            div()
                                .font_family(theme::FONT_DISPLAY)
                                .font_weight(FontWeight::BOLD)
                                .text_size(px(theme::T15))
                                .text_color(rgb(theme::AMBER))
                                .child(entry.title),
                        )
                        .child(
                            div()
                                .text_size(px(theme::T13))
                                .text_color(rgb(theme::INK_2))
                                .child(short_hint),
                        )
                        .when_some(entry.skeleton_code, |card, code| {
                            card.child(
                                div()
                                    .v_flex()
                                    .p_2()
                                    .rounded(px(2.0))
                                    .bg(rgb(theme::STEEL_950))
                                    .border_1()
                                    .border_color(rgb(theme::STEEL_600))
                                    .font_family(theme::FONT_MONO)
                                    .text_size(px(theme::T11))
                                    .text_color(rgb(theme::SIG_ONE))
                                    .children(
                                        code.lines().take(12).map(|l| div().child(l.to_string())),
                                    ),
                            )
                        }),
                )
            })
    });

    // Header strip: `BRIEF · <level id>` + close plate button.
    let header_strip = div()
        .h_flex()
        .items_center()
        .justify_between()
        .px_3()
        .py_2()
        .bg(rgb(theme::STEEL_800))
        .border_b_1()
        .border_color(rgb(theme::STEEL_500))
        .child(
            div()
                .h_flex()
                .items_center()
                .gap_2()
                .child(div().w(px(6.0)).h(px(14.0)).rounded(px(1.0)).bg(rgb(theme::AMBER)))
                .child(
                    div()
                        .font_family(theme::FONT_MONO)
                        .font_weight(FontWeight::BOLD)
                        .text_size(px(theme::T11))
                        .text_color(rgb(theme::INK_2))
                        .child(format!("BRIEF · {level_id_str}")),
                ),
        )
        .child(
            materials::plate_button("brief-sheet-close", "CLOSE", PlateKind::Ghost, false)
                .h(px(24.0))
                .px_2()
                .text_size(px(theme::T11))
                .on_click(cx.listener(|app, _, _, cx| {
                    app.brief_open = false;
                    cx.notify();
                })),
        );

    let mut body = div()
        .id("brief-sheet-scroll")
        .v_flex()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p_3()
        .gap_3()
        // Codename
        .child(
            div()
                .font_family(theme::FONT_DISPLAY)
                .font_weight(FontWeight::BOLD)
                .text_size(px(theme::T28))
                .line_height(px(30.0))
                .text_color(rgb(theme::INK))
                .child(codename),
        )
        // SITUATION
        .child(
            div()
                .v_flex()
                .gap_1()
                .child(materials::engraved("SITUATION", theme::T11))
                .child(
                    div()
                        .text_size(px(theme::T13))
                        .text_color(rgb(theme::INK_2))
                        .child(situation),
                ),
        )
        // GOAL
        .child(
            div()
                .v_flex()
                .gap_1()
                .child(materials::engraved("GOAL", theme::T11))
                .child(
                    materials::well()
                        .px_2p5()
                        .py_2()
                        .border_l(px(3.0))
                        .border_color(rgb(theme::AMBER))
                        .text_size(px(theme::T15))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme::INK))
                        .child(goal),
                ),
        );

    // PORT LEGEND
    if !port_rows.is_empty() {
        body = body.child(
            div()
                .v_flex()
                .gap_1()
                .child(materials::engraved("PORT LEGEND", theme::T11))
                .child(
                    materials::well()
                        .v_flex()
                        .overflow_hidden()
                        .children(port_rows),
                ),
        );
    }

    // HINTS
    if let Some(hints) = hint_block {
        body = body.child(hints);
    }

    Some(
        materials::panel(Elevation::Floating)
            .id("mission-brief-sheet")
            .absolute()
            .top(px(76.0))
            .right(px(24.0))
            .w(px(420.0))
            .max_h(px(560.0))
            .v_flex()
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(header_strip)
            .child(body)
            .into_any_element(),
    )
}

// ---------------------------------------------------------------------------
// On-Demand Pop-Out Guide Drawer
// ---------------------------------------------------------------------------

/// Render the 368px floating `? Guide` pop-out sheet (concise goal, bullet steps,
/// compact truth table, and 4-tier progressive Hint Stepper).
pub fn render_popout(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let Some(spec) = app.controller.active_level().cloned() else {
        return render_sandbox_popout(app, cx);
    };

    let guide = extract_concise_guide(&spec);
    let tier_accent = theme::tier_color(spec.tier);
    let revealed = app.controller.revealed_hints;

    let mut par_tags: Vec<SharedString> = Vec::new();
    if let Some(g) = spec.medals.par_gates {
        par_tags.push(format!("PAR <= {g}G").into());
    }
    if let Some(d) = spec.medals.par_delay {
        par_tags.push(format!("DELAY <= {d}").into());
    }
    if let Some(c) = spec.medals.par_cells {
        par_tags.push(format!("CELLS <= {c}").into());
    }
    if let Some(cy) = spec.medals.par_cycles {
        par_tags.push(format!("CYCLES <= {cy}").into());
    }

    let hint_tiers = [
        (1usize, HintTier::ConceptPrimer, "1 IDEA"),
        (2usize, HintTier::SocraticPrompt, "2 PROMPT"),
        (3usize, HintTier::GhostBlueprint, "3 BLUEPRINT"),
        (4usize, HintTier::WorkedWalkthrough, "4 SOLUTION"),
    ];

    let active_hint: Option<&HintEntry> = if revealed > 0 {
        let target_tier = hint_tiers[revealed.min(4) - 1].1;
        spec.hints.iter().find(|h| h.tier == target_tier)
    } else {
        None
    };

    let mut body = div()
        .id("guide-popout-scroll")
        .v_flex()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p_3()
        .gap_3();

    // 1. Concise Mission Header
    body = body.child(
        div()
            .v_flex()
            .gap_1p5()
            .pb_2p5()
            .border_b_1()
            .border_color(rgb(theme::STEEL_500))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(div().w(px(6.0)).h(px(14.0)).rounded(px(1.5)).bg(tier_accent))
                            .child(
                                div()
                                    .font_family(theme::FONT_DISPLAY)
                                    .text_size(px(theme::T15))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(theme::INK))
                                    .child(format!("{} · {}", spec.id, spec.title)),
                            ),
                    )
                    .child(
                        div()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(theme::T11))
                            .text_color(rgb(theme::AMBER))
                            .child(format!("+{} XP", spec.xp_reward)),
                    ),
            )
            .child(
                div()
                    .text_size(px(theme::T13))
                    .text_color(rgb(theme::INK_2))
                    .child(guide.goal),
            )
            .when(!par_tags.is_empty(), |hdr| {
                hdr.child(
                    div().h_flex().flex_wrap().gap_1().children(par_tags.into_iter().map(|t| {
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(2.0))
                            .bg(rgb(theme::STEEL_900))
                            .border_1()
                            .border_color(rgb(theme::STEEL_500))
                            .font_family(theme::FONT_MONO)
                            .text_size(px(theme::T11))
                            .text_color(rgb(theme::INK_3))
                            .child(t)
                    })),
                )
            }),
    );

    // 2. Scannable Key Steps
    if !guide.steps.is_empty() {
        body = body.child(
            div()
                .v_flex()
                .gap_1p5()
                .child(materials::engraved("KEY STEPS", theme::T11))
                .children(guide.steps.into_iter().map(|step| {
                    div()
                        .h_flex()
                        .items_start()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(theme::T13))
                                .text_color(rgb(theme::AMBER))
                                .child("▸"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .text_size(px(theme::T13))
                                .text_color(rgb(theme::INK_2))
                                .child(step),
                        )
                })),
        );
    }

    // 3. Optional Compact Reference Table
    if guide.table_rows.len() >= 2 {
        let mut tbl = materials::well().v_flex().overflow_hidden();

        for (r_idx, row) in guide.table_rows.iter().enumerate() {
            let is_hdr = r_idx == 0;
            tbl = tbl.child(
                div()
                    .h_flex()
                    .px_2()
                    .py_1()
                    .bg(if is_hdr {
                        rgb(theme::STEEL_800)
                    } else {
                        rgb(theme::STEEL_900)
                    })
                    .border_b_1()
                    .border_color(rgb(theme::STEEL_600))
                    .children(row.iter().map(|cell| {
                        div()
                            .flex_1()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(theme::T11))
                            .font_weight(if is_hdr {
                                FontWeight::BOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if is_hdr {
                                rgb(theme::INK)
                            } else {
                                rgb(theme::INK_2)
                            })
                            .child(cell.clone())
                    })),
            );
        }
        body = body.child(tbl);
    }

    // 4. 4-Tier Progressive Hint Stepper
    let stepper_bar = div()
        .h_flex()
        .items_center()
        .gap_1()
        .children(hint_tiers.into_iter().map(|(step_num, _, label)| {
            let is_active = revealed == step_num;
            let is_unlocked = revealed >= step_num;
            let id: SharedString = format!("guide-hint-step-{step_num}").into();
            let kind = if is_active {
                PlateKind::Primary
            } else if is_unlocked {
                PlateKind::Secondary
            } else {
                PlateKind::Ghost
            };
            materials::plate_button(id, label, kind, is_active)
                .flex_1()
                .h(px(26.0))
                .px_1()
                .text_size(px(theme::T11))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.controller.revealed_hints = step_num;
                    cx.notify();
                }))
        }));

    let hint_section = div()
        .v_flex()
        .gap_2()
        .pt_2()
        .border_t_1()
        .border_color(rgb(theme::STEEL_500))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .child(materials::engraved(
                    format!("HINT STEPPER ({revealed}/4)"),
                    theme::T11,
                ))
                .when(revealed < 4, |row| {
                    row.child(
                        materials::plate_button(
                            "guide-next-hint",
                            "NEXT HINT",
                            PlateKind::Secondary,
                            false,
                        )
                        .h(px(24.0))
                        .px_2()
                        .text_size(px(theme::T11))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.controller.reveal_next_hint();
                            cx.notify();
                        })),
                    )
                }),
        )
        .child(stepper_bar)
        .when_some(active_hint, |sec, entry| {
            let short_hint = short_clause(&strip_md_inline(&entry.markdown), 240);
            sec.child(
                materials::well()
                    .v_flex()
                    .gap_1p5()
                    .p_2p5()
                    .child(
                        div()
                            .font_family(theme::FONT_DISPLAY)
                            .text_size(px(theme::T15))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme::AMBER))
                            .child(entry.title.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(theme::T13))
                            .text_color(rgb(theme::INK_2))
                            .child(short_hint),
                    )
                    .when_some(entry.skeleton_code.as_ref(), |card, code| {
                        card.child(
                            div()
                                .v_flex()
                                .p_2()
                                .rounded(px(2.0))
                                .bg(rgb(theme::STEEL_950))
                                .border_1()
                                .border_color(rgb(theme::STEEL_600))
                                .font_family(theme::FONT_MONO)
                                .text_size(px(theme::T11))
                                .text_color(rgb(theme::SIG_ONE))
                                .children(
                                    code.lines().take(12).map(|l| div().child(l.to_string())),
                                ),
                        )
                    }),
            )
        });

    body = body.child(hint_section);

    let footer = div()
        .h_flex()
        .items_center()
        .justify_between()
        .gap_2()
        .px_3()
        .py_2()
        .bg(rgb(theme::STEEL_800))
        .border_t_1()
        .border_color(rgb(theme::STEEL_500))
        .child(
            materials::plate_button("guide-reset-starter", "RESET STARTER", PlateKind::Ghost, false)
                .h(px(28.0))
                .px_2()
                .text_size(px(theme::T11))
                .on_click(cx.listener(|app, _, window, cx| {
                    app.reset_current_level_starter(window, cx);
                })),
        )
        .child(
            materials::plate_button(
                "guide-load-ref",
                "LOAD REFERENCE",
                PlateKind::Secondary,
                false,
            )
            .h(px(28.0))
            .px_2p5()
            .text_size(px(theme::T11))
            .on_click(cx.listener(|app, _, window, cx| {
                app.apply_reference_solution(window, cx);
                app.active_popout = None;
            })),
        );

    materials::panel(Elevation::Floating)
        .id("guide-popout-drawer")
        .absolute()
        .top(px(12.0))
        .left(px(12.0))
        .bottom(px(16.0))
        .w(px(368.0))
        .v_flex()
        .overflow_hidden()
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .px_3()
                .py_2()
                .bg(rgb(theme::STEEL_800))
                .border_b_1()
                .border_color(rgb(theme::STEEL_500))
                .child(materials::engraved("GUIDE AND HINTS", theme::T13))
                .child(
                    materials::plate_button("guide-close-btn", "×", PlateKind::Ghost, false)
                        .h(px(24.0))
                        .px_2()
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.active_popout = None;
                            cx.notify();
                        })),
                ),
        )
        .child(body)
        .child(footer)
        .into_any_element()
}

fn render_sandbox_popout(app: &BitLevelApp, cx: &mut Context<BitLevelApp>) -> AnyElement {
    let (title, desc) = app
        .controller
        .active_sandbox_idx
        .and_then(|i| app.controller.sandbox_presets.get(i))
        .map(|p| (p.title.clone(), p.description.clone()))
        .unwrap_or_else(|| {
            (
                "Hardware sandbox".into(),
                "Build freely with every gate, Verilog module, BL-16 CPU, and BitPIO ASIC.".into(),
            )
        });

    materials::panel(Elevation::Floating)
        .id("guide-sandbox-popout")
        .absolute()
        .top(px(12.0))
        .left(px(12.0))
        .w(px(340.0))
        .v_flex()
        .overflow_hidden()
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .px_3()
                .py_2()
                .bg(rgb(theme::STEEL_800))
                .border_b_1()
                .border_color(rgb(theme::STEEL_500))
                .child(materials::engraved("SANDBOX BENCH", theme::T13))
                .child(
                    materials::plate_button("guide-sb-close", "×", PlateKind::Ghost, false)
                        .h(px(24.0))
                        .px_2()
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.active_popout = None;
                            cx.notify();
                        })),
                ),
        )
        .child(
            div()
                .v_flex()
                .gap_2()
                .p_3()
                .child(
                    div()
                        .font_family(theme::FONT_DISPLAY)
                        .text_size(px(theme::T15))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme::INK))
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(theme::T13))
                        .text_color(rgb(theme::INK_2))
                        .child(desc),
                )
                .child(
                    materials::plate_button(
                        "guide-sb-map",
                        "OPEN CAMPAIGN MAP",
                        PlateKind::Primary,
                        false,
                    )
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.active_popout = Some(PopoutPanel::Map);
                        cx.notify();
                    })),
                ),
        )
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use bitlevel_core::LevelId;
    use bitlevel_curriculum::default_campaign_levels;

    #[::core::prelude::v1::test]
    fn micro_tips_and_concise_guides_stay_short_and_scannable() {
        let catalog = default_campaign_levels();
        for id_str in ["1.01", "1.02", "3.01", "4.01", "5.01", "6.07"] {
            let spec = catalog
                .iter()
                .find(|l| l.id == LevelId::new(id_str))
                .unwrap_or_else(|| panic!("missing level {id_str}"));

            let tip = micro_tip_for_level(spec);
            assert!(!tip.is_empty() && tip.chars().count() <= 140);

            let guide = extract_concise_guide(spec);
            assert!(!guide.goal.is_empty());
            assert!(guide.steps.len() <= 4);
            assert!(guide.table_rows.len() <= 6);
        }
    }
}
