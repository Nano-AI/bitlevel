//! Zero-text-wall Visual Micro-Coachmarks & On-Demand Pop-Out `? Guide` Sheet.
//!
//! - `render_micro_card`: Unobtrusive 1-sentence floating onboarding tip anchored at top-left
//!   with a Signal Amber left rim, `Got it` dismiss, and `?` button. Never blocks the board.
//! - `render_popout`: Compact 368px floating pop-out guide opened ONLY when the player clicks `[?]`,
//!   distilling the level into a crisp goal line, 3–4 short scannable bullet takeaways, a compact
//!   mini truth table (when present), and a 4-tier progressive Hint Stepper (`1 Idea` → `4 Solution`).

use crate::app::{BitLevelApp, PopoutPanel};
use crate::theme;
use bitlevel_core::{HintEntry, HintTier, LevelMode};
use bitlevel_curriculum::LevelSpec;
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Distilled, scannable guide summary extracted from a level's curriculum markdown (zero prose walls).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConciseGuide {
    pub goal: String,
    pub steps: Vec<String>,
    pub table_rows: Vec<Vec<String>>,
}

/// Produce a crisp 1-sentence actionable micro-tip tailored to the current level & mode.
pub(crate) fn micro_tip_for_level(spec: &LevelSpec) -> String {
    match spec.id.0.as_str() {
        "1.01" => "Drag NAND from the bottom dock onto the board, wire a & b → NAND → y, then flip inputs.".into(),
        "1.02" => "Drag one NAND gate and wire input a into BOTH of its inputs to invert the signal.".into(),
        "1.03" => "Combine NAND gates to build AND/OR — click any bottom Truth Table dot column to test live.".into(),
        _ => match spec.mode {
            LevelMode::Schematic => format!(
                "Drag unlocked gates from the dock, wire pins, and press Verify (⌘⏎) — {}.",
                short_clause(&spec.subtitle, 46)
            ),
            LevelMode::DualMirror => "Build on the board or click [Code] (⌘B) to edit live Verilog side-by-side.".into(),
            LevelMode::Verilog => "Write synthesizable Verilog in [Code] (⌘B), then press Verify (⌘⏎) to test.".into(),
            LevelMode::Assembly => "Write BL-16 assembly in [Code] (⌘B) and watch registers & displays react live.".into(),
            LevelMode::TinyC => "Edit Tiny-C in [Code] (⌘B) — inspect live IR, BL-16 ASM, and hardware output.".into(),
            LevelMode::AsicProtocol => "Load or edit BitPIO firmware in [Code] (⌘B) — watch live bytes stream onto the CRT.".into(),
            LevelMode::FastTrackTrial => "Fast-Track Trial: solve directly in code or schematic to unlock the next tier.".into(),
            LevelMode::Sandbox => "Open bench: drag any component, open [Code] (⌘B), and build freely.".into(),
        },
    }
}

/// Extract a concise, scannable guide (`goal`, max 4 short bullets, optional compact table)
/// from `spec.lesson_markdown` so the pop-out Guide never dumps a wall of text.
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

        // Capture compact markdown truth table (max 6 rows incl. header)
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

    // Fallback: pull concise first sentences if lesson had no bullet points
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

/// Optional 1-sentence floating onboarding coachmark shown unobtrusively on entry levels.
pub fn render_micro_card(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Option<AnyElement> {
    if app.active_popout.is_some() || app.coachmark_dismissed {
        return None;
    }
    let spec = app.controller.active_level()?;
    // Surface unobtrusive 1-line coachmark on first-visit intro levels across tiers
    let is_onboarding = matches!(
        spec.id.0.as_str(),
        "1.01" | "1.02" | "1.03" | "2.01" | "3.01" | "4.01" | "5.01" | "6.01"
    );
    if !is_onboarding {
        return None;
    }
    // Automatically hide once player already verified & cleared this level in this session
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
        theme::floating_tray()
            .absolute()
            .top(px(12.0))
            .left(px(12.0))
            .max_w(px(420.0))
            .h_flex()
            .items_center()
            .justify_between()
            .gap_2p5()
            .pl_2p5()
            .pr_2()
            .py_1p5()
            .border_l(px(3.0))
            .border_color(rgb(theme::ACCENT_AMBER))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_PRIMARY))
                    .child(tip),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_1()
                    .flex_shrink_0()
                    .child(
                        theme::icon_toggle_btn("coach-open-guide", "?", false).on_click(
                            cx.listener(|app, _, _, cx| {
                                app.active_popout = Some(PopoutPanel::Guide);
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        theme::top_bar_btn("coach-dismiss", "Got it", false).on_click(
                            cx.listener(|app, _, _, cx| {
                                app.coachmark_dismissed = true;
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .into_any_element(),
    )
}

/// Brief sheet sliding down under the mission bar (situation, goal, port legend, hint stepper).
/// Contract stub: the missions worktree implements it; `app.rs` already mounts it while
/// `brief_open` is set.
pub fn render_brief_sheet(
    _app: &mut BitLevelApp,
    _window: &mut Window,
    _cx: &mut Context<BitLevelApp>,
) -> Option<AnyElement> {
    None
}

/// Render the sleek 368px floating `? Guide` pop-out sheet (concise goal, bullet steps,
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
        par_tags.push(format!("Par ≤ {g}g").into());
    }
    if let Some(d) = spec.medals.par_delay {
        par_tags.push(format!("Delay ≤ {d}").into());
    }
    if let Some(c) = spec.medals.par_cells {
        par_tags.push(format!("Cells ≤ {c}").into());
    }
    if let Some(cy) = spec.medals.par_cycles {
        par_tags.push(format!("Cycles ≤ {cy}").into());
    }

    let hint_tiers = [
        (1usize, HintTier::ConceptPrimer, "1 Idea"),
        (2usize, HintTier::SocraticPrompt, "2 Prompt"),
        (3usize, HintTier::GhostBlueprint, "3 Blueprint"),
        (4usize, HintTier::WorkedWalkthrough, "4 Solution"),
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
            .border_color(rgb(theme::BORDER_SUBTLE))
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
                            .child(div().size(px(7.0)).rounded_full().bg(tier_accent))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(theme::TEXT_PRIMARY))
                                    .child(format!("{} · {}", spec.id, spec.title)),
                            ),
                    )
                    .child(
                        div()
                            .font_family("Menlo")
                            .text_xs()
                            .text_color(rgb(theme::ACCENT_AMBER))
                            .child(format!("+{} XP", spec.xp_reward)),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_SECONDARY))
                    .child(guide.goal),
            )
            .when(!par_tags.is_empty(), |hdr| {
                hdr.child(
                    div().h_flex().flex_wrap().gap_1().children(
                        par_tags
                            .into_iter()
                            .map(|t| theme::icon_pill(t, theme::BG_RECESSED, theme::TEXT_MUTED)),
                    ),
                )
            }),
    );

    // 2. Scannable Key Steps (3–4 short bullets max)
    if !guide.steps.is_empty() {
        body = body.child(
            div()
                .v_flex()
                .gap_1p5()
                .child(
                    div()
                        .font_family("Menlo")
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child("KEY STEPS"),
                )
                .children(guide.steps.into_iter().map(|step| {
                    div()
                        .h_flex()
                        .items_start()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::ACCENT_AMBER))
                                .child("▸"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .text_xs()
                                .text_color(rgb(theme::TEXT_SECONDARY))
                                .child(step),
                        )
                })),
        );
    }

    // 3. Optional Compact Reference Table
    if guide.table_rows.len() >= 2 {
        let mut tbl = div()
            .v_flex()
            .rounded_sm()
            .bg(rgb(theme::BG_RECESSED))
            .border_1()
            .border_color(rgb(theme::BORDER_SUBTLE))
            .overflow_hidden();

        for (r_idx, row) in guide.table_rows.iter().enumerate() {
            let is_hdr = r_idx == 0;
            tbl = tbl.child(
                div()
                    .h_flex()
                    .px_2()
                    .py_1()
                    .bg(if is_hdr {
                        rgb(theme::BG_SURFACE)
                    } else {
                        rgb(theme::BG_RECESSED)
                    })
                    .border_b_1()
                    .border_color(rgb(theme::BORDER_SUBTLE))
                    .children(row.iter().map(|cell| {
                        div()
                            .flex_1()
                            .font_family("Menlo")
                            .text_size(px(10.5))
                            .font_weight(if is_hdr {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if is_hdr {
                                rgb(theme::TEXT_PRIMARY)
                            } else {
                                rgb(theme::TEXT_SECONDARY)
                            })
                            .child(cell.clone())
                    })),
            );
        }
        body = body.child(tbl);
    }

    // 4. 4-Tier Progressive Hint Stepper (1 focused card at a time)
    let stepper_bar = div()
        .h_flex()
        .items_center()
        .gap_1()
        .p_0p5()
        .rounded_md()
        .bg(rgb(theme::BG_RECESSED))
        .border_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .children(hint_tiers.into_iter().map(|(step_num, _, label)| {
            let is_active = revealed == step_num;
            let is_unlocked = revealed >= step_num;
            let id: SharedString = format!("guide-hint-step-{step_num}").into();
            div()
                .id(id)
                .flex_1()
                .h_flex()
                .items_center()
                .justify_center()
                .h(px(24.0))
                .rounded_sm()
                .cursor(CursorStyle::Arrow)
                .bg(if is_active {
                    rgb(theme::BG_ACTIVE)
                } else {
                    rgba(0x00000000)
                })
                .border_1()
                .border_color(if is_active {
                    rgb(theme::ACCENT_AMBER)
                } else {
                    rgba(0x00000000)
                })
                .text_size(px(10.5))
                .font_weight(if is_active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if is_active {
                    rgb(theme::TEXT_PRIMARY)
                } else if is_unlocked {
                    rgb(theme::TEXT_SECONDARY)
                } else {
                    rgb(theme::TEXT_MUTED)
                })
                .hover(|s| s.bg(rgb(theme::BG_HOVER)))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.controller.revealed_hints = step_num;
                    cx.notify();
                }))
                .child(label)
        }));

    let hint_section = div()
        .v_flex()
        .gap_2()
        .pt_2()
        .border_t_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .font_family("Menlo")
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(format!("HINT STEPPER ({revealed}/4)")),
                )
                .when(revealed < 4, |row| {
                    row.child(
                        theme::top_bar_btn("guide-next-hint", "Next hint →", false).on_click(
                            cx.listener(|app, _, _, cx| {
                                app.controller.reveal_next_hint();
                                cx.notify();
                            }),
                        ),
                    )
                }),
        )
        .child(stepper_bar)
        .when_some(active_hint, |sec, entry| {
            let short_hint = short_clause(&strip_md_inline(&entry.markdown), 240);
            sec.child(
                div()
                    .v_flex()
                    .gap_1p5()
                    .p_2p5()
                    .rounded_md()
                    .bg(rgb(theme::BG_SURFACE))
                    .border_1()
                    .border_color(rgb(theme::BORDER_DEFAULT))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::ACCENT_AMBER))
                            .child(entry.title.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child(short_hint),
                    )
                    .when_some(entry.skeleton_code.as_ref(), |card, code| {
                        card.child(
                            div()
                                .v_flex()
                                .p_2()
                                .rounded_sm()
                                .bg(rgb(theme::BG_RECESSED))
                                .border_1()
                                .border_color(rgb(theme::BORDER_SUBTLE))
                                .font_family("Menlo")
                                .text_size(px(10.5))
                                .text_color(rgb(theme::SIG_HIGH))
                                .children(code.lines().take(12).map(|l| div().child(l.to_string()))),
                        )
                    }),
            )
        });

    body = body.child(hint_section);

    // Compact action footer
    let footer = div()
        .h_flex()
        .items_center()
        .justify_between()
        .gap_2()
        .px_3()
        .py_2()
        .bg(rgb(theme::BG_TOOLBAR))
        .border_t_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .child(
            theme::top_bar_btn("guide-reset-starter", "Reset starter", false).on_click(
                cx.listener(|app, _, window, cx| {
                    app.reset_current_level_starter(window, cx);
                }),
            ),
        )
        .child(
            theme::action_btn("guide-load-ref", "Load reference", None).on_click(cx.listener(
                |app, _, window, cx| {
                    app.apply_reference_solution(window, cx);
                    app.active_popout = None;
                },
            )),
        );

    div()
        .id("guide-popout-drawer")
        .absolute()
        .top(px(12.0))
        .left(px(12.0))
        .bottom(px(16.0))
        .w(px(368.0))
        .v_flex()
        .rounded_lg()
        .overflow_hidden()
        .bg(rgb(theme::BG_CHROME))
        .border_1()
        .border_color(rgb(theme::BORDER_RIM))
        .child(
            theme::section_header("Guide & hints").child(
                theme::icon_toggle_btn("guide-close-btn", "×", false).on_click(cx.listener(
                    |app, _, _, cx| {
                        app.active_popout = None;
                        cx.notify();
                    },
                )),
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

    div()
        .id("guide-sandbox-popout")
        .absolute()
        .top(px(12.0))
        .left(px(12.0))
        .w(px(340.0))
        .v_flex()
        .rounded_lg()
        .overflow_hidden()
        .bg(rgb(theme::BG_CHROME))
        .border_1()
        .border_color(rgb(theme::BORDER_RIM))
        .child(
            theme::section_header("Sandbox bench").child(
                theme::icon_toggle_btn("guide-sb-close", "×", false).on_click(cx.listener(
                    |app, _, _, cx| {
                        app.active_popout = None;
                        cx.notify();
                    },
                )),
            ),
        )
        .child(
            div()
                .v_flex()
                .gap_2()
                .p_3()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_PRIMARY))
                        .child(title),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(desc),
                )
                .child(
                    theme::action_btn("guide-sb-map", "Open Campaign Map", Some(theme::ACCENT_AMBER))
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
