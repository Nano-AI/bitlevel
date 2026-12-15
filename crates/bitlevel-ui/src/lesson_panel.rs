//! Guided Concept Lesson Drawer, Structured Markdown Renderer (headings, truth tables,
//! bullet lists, code blocks), 4-Tier Progressive Hint Accordion, and Live Verification Matrix.

use crate::app::BitLevelApp;
use crate::theme;
use bitlevel_core::{HintEntry, HintTier, LevelTrack, Medal, VerificationReport};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Render the left-docked Guided Lesson, 4-Tier Progressive Hints, and Verification Results panel.
pub fn render(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let Some(spec) = app.controller.active_level().cloned() else {
        return render_sandbox_guide(app, cx);
    };

    let tier_accent = theme::tier_color(spec.tier);
    let revealed = app.controller.revealed_hints;
    let last_report = app.controller.last_verification.clone();
    let has_next = app.next_level_id().is_some();

    let mut content = div()
        .id("lesson-panel-scroll")
        .v_flex()
        .flex_1()
        .overflow_y_scroll()
        .p_3()
        .gap_3();

    // -----------------------------------------------------------------------
    // 1. Level Header & Target Medal Thresholds
    // -----------------------------------------------------------------------
    let mut par_chips: Vec<Div> = Vec::new();
    if let Some(g) = spec.medals.par_gates {
        par_chips.push(theme::icon_pill(
            format!("Par ≤ {g} gates"),
            theme::BG_SURFACE,
            theme::MEDAL_SILVER,
        ));
    }
    if let Some(c) = spec.medals.par_cells {
        par_chips.push(theme::icon_pill(
            format!("Par ≤ {c} cells"),
            theme::BG_SURFACE,
            theme::MEDAL_SILVER,
        ));
    }
    if let Some(d) = spec.medals.par_delay {
        par_chips.push(theme::icon_pill(
            format!("Delay ≤ {d}"),
            theme::BG_SURFACE,
            theme::MEDAL_GOLD,
        ));
    }
    if let Some(cy) = spec.medals.par_cycles {
        par_chips.push(theme::icon_pill(
            format!("Cycles ≤ {cy}"),
            theme::BG_SURFACE,
            theme::MEDAL_GOLD,
        ));
    }
    if let Some(max_c) = spec.medals.max_cells {
        par_chips.push(theme::icon_pill(
            format!("Ceiling {max_c} cells"),
            theme::BG_SURFACE,
            theme::MEDAL_SILICON,
        ));
    }

    content = content.child(
        theme::card()
            .border_t_2()
            .border_color(tier_accent)
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(theme::badge(
                        format!("Tier {} • {}", spec.tier as u8, spec.id),
                        tier_accent,
                    ))
                    .child(theme::badge(
                        track_label(spec.track),
                        rgb(theme::TEXT_SECONDARY),
                    ))
                    .child(theme::icon_pill(
                        format!("+{} XP", spec.xp_reward),
                        theme::BG_SURFACE,
                        theme::ACCENT_PRIMARY,
                    )),
            )
            .child(
                div()
                    .v_flex()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child(spec.title.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child(spec.subtitle.clone()),
                    ),
            )
            .when(!spec.concepts.is_empty(), |card| {
                card.child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap_1()
                        .children(spec.concepts.iter().map(|c| {
                            div()
                                .px_2()
                                .py(px(1.0))
                                .rounded_sm()
                                .bg(rgb(theme::BG_SURFACE))
                                .text_xs()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child(c.clone())
                        })),
                )
            })
            .when(!par_chips.is_empty(), |card| {
                card.child(div().h_flex().flex_wrap().gap_1().children(par_chips))
            }),
    );

    // -----------------------------------------------------------------------
    // 2. Primary Verification & Reset Controls
    // -----------------------------------------------------------------------
    content = content.child(
        div()
            .h_flex()
            .gap_2()
            .child(
                theme::action_btn(
                    "lesson-verify-btn",
                    "Verify & Submit",
                    Some(theme::SUCCESS),
                )
                .flex_1()
                .py(px(6.0))
                .on_click(cx.listener(|app, _, window, cx| {
                    app.run_verify(window, cx);
                })),
            )
            .child(
                theme::action_btn("lesson-reset-starter", "Reset Starter", None)
                    .py(px(6.0))
                    .on_click(cx.listener(|app, _, window, cx| {
                        app.reset_current_level_starter(window, cx);
                    })),
            ),
    );

    // -----------------------------------------------------------------------
    // 3. Live Verification Results & Per-Test-Vector Matrix
    // -----------------------------------------------------------------------
    if let Some(report) = &last_report {
        content = content.child(render_verification_card(report, spec.xp_reward, has_next, cx));
    }

    // -----------------------------------------------------------------------
    // 4. Structured Lesson View (Headings, Truth Tables, Lists, Code Cards)
    // -----------------------------------------------------------------------
    content = content.child(
        theme::card()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(theme::ACCENT_PRIMARY))
                    .child("CONCEPT BRIEFING"),
            )
            .child(render_structured_markdown(&spec.lesson_markdown)),
    );

    // -----------------------------------------------------------------------
    // 5. 4-Tier Progressive Hint Accordion + Apply Reference Solution
    // -----------------------------------------------------------------------
    content = content.child(render_hint_accordion(&spec.hints, revealed, cx));

    div()
        .v_flex()
        .size_full()
        .bg(rgb(theme::BG_PANEL))
        .border_r_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .child(
            theme::section_header("LESSON, HINTS & VERIFICATION").child(
                div()
                    .id("lesson-collapse-btn")
                    .px_1()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .cursor_pointer()
                    .hover(|s| s.text_color(rgb(theme::TEXT_PRIMARY)))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.show_lesson_drawer = false;
                        cx.notify();
                    }))
                    .child("✕"),
            ),
        )
        .child(content)
        .into_any_element()
}

fn render_sandbox_guide(app: &BitLevelApp, cx: &mut Context<BitLevelApp>) -> AnyElement {
    let (title, desc) = app
        .controller
        .active_sandbox_idx
        .and_then(|i| app.controller.sandbox_presets.get(i))
        .map(|p| (p.title.clone(), p.description.clone()))
        .unwrap_or_else(|| {
            (
                "Open Hardware Sandbox".into(),
                "Build freely with every logic gate, Verilog module, BL-16 CPU, and BitPIO ASIC block."
                    .into(),
            )
        });

    div()
        .v_flex()
        .size_full()
        .bg(rgb(theme::BG_PANEL))
        .border_r_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .child(theme::section_header("SANDBOX PLAYGROUND"))
        .child(
            div()
                .v_flex()
                .gap_3()
                .p_3()
                .child(
                    theme::card()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::BOLD)
                                .child(title),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::TEXT_SECONDARY))
                                .child(desc),
                        ),
                )
                .child(
                    theme::action_btn("sandbox-back-tree", "← Back to Tech Tree", None).on_click(
                        cx.listener(|app, _, _, cx| {
                            app.controller.screen = crate::controller::AppScreen::TechTree;
                            cx.notify();
                        }),
                    ),
                ),
        )
        .into_any_element()
}

fn render_verification_card(
    report: &VerificationReport,
    xp_reward: u32,
    has_next: bool,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let accent = if report.passed {
        rgb(theme::SUCCESS)
    } else {
        rgb(theme::DANGER)
    };
    let headline = if report.passed {
        format!("PASSED ({}/{})", report.passed_tests, report.total_tests)
    } else {
        format!(
            "FAILED ({}/{} passed)",
            report.passed_tests, report.total_tests
        )
    };

    let mut box_el = theme::card()
        .border_1()
        .border_color(accent)
        // Hero Banner
        .child(
            div()
                .h_flex()
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .text_color(accent)
                        .child(headline),
                )
                .when(report.passed && has_next, |row| {
                    row.child(
                        theme::action_btn("verify-next-lvl", "Next Level →", Some(theme::SUCCESS))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.navigate_next_level(window, cx);
                            })),
                    )
                }),
        );

    // Earned Medals + XP on PASS
    if report.passed {
        box_el = box_el.child(
            div()
                .h_flex()
                .flex_wrap()
                .gap_1()
                .children(report.earned_medals.iter().map(|m| {
                    theme::badge(medal_label(*m), theme::medal_color(*m))
                }))
                .child(theme::icon_pill(
                    format!("+{xp_reward} XP"),
                    theme::BG_SURFACE,
                    theme::ACCENT_PRIMARY,
                )),
        );
    }

    // Metrics Strip
    let m = &report.metrics;
    box_el = box_el.child(
        div()
            .h_flex()
            .flex_wrap()
            .gap_2()
            .text_xs()
            .text_color(rgb(theme::TEXT_SECONDARY))
            .child(format!("Gates: {}", m.gate_count))
            .child(format!("• Delay: {}", m.propagation_delay))
            .child(format!(
                "• Cells: {} ({:.1}%)",
                m.standard_cells,
                m.budget_percent()
            ))
            .child(format!("• Cycles: {}", report.total_cycles)),
    );

    // Per-Test-Vector Matrix (show up to 12 vectors cleanly)
    if !report.results.is_empty() {
        let mut table = div()
            .v_flex()
            .gap(px(3.0))
            .p_2()
            .rounded_sm()
            .bg(rgb(theme::BG_VOID))
            .border_1()
            .border_color(rgb(theme::BORDER_SUBTLE))
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .pb(px(3.0))
                    .border_b_1()
                    .border_color(rgb(theme::BORDER_SUBTLE))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("TEST VECTOR")
                    .child("EXP / ACT"),
            );

        for res in report.results.iter().take(12) {
            let status_col = if res.passed {
                rgb(theme::SUCCESS)
            } else {
                rgb(theme::DANGER)
            };
            let icon = if res.passed { "✓" } else { "✗" };
            let exp_act = match (&res.expected, &res.actual) {
                (Some(e), Some(a)) if !res.passed => format!("exp {e} | got {a}"),
                (Some(e), _) => e.clone(),
                _ => res.detail.clone(),
            };

            table = table.child(
                div()
                    .v_flex()
                    .gap(px(1.0))
                    .py(px(2.0))
                    .border_b_1()
                    .border_color(rgb(theme::BG_SURFACE))
                    .child(
                        div()
                            .h_flex()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(status_col)
                                            .child(icon),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(theme::TEXT_PRIMARY))
                                            .child(res.name.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if res.passed {
                                        rgb(theme::TEXT_MUTED)
                                    } else {
                                        rgb(theme::WARNING)
                                    })
                                    .child(exp_act),
                            ),
                    )
                    .when(!res.passed, |row| {
                        row.child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::TEXT_SECONDARY))
                                .child(res.detail.clone()),
                        )
                    }),
            );
        }

        if report.results.len() > 12 {
            table = table.child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(format!("... +{} more test vectors", report.results.len() - 12)),
            );
        }

        box_el = box_el.child(table);
    }

    box_el.into_any_element()
}

fn render_hint_accordion(
    hints: &[HintEntry],
    revealed: usize,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let tiers = [
        (HintTier::ConceptPrimer, "1. Concept Primer"),
        (HintTier::SocraticPrompt, "2. Socratic Prompt"),
        (HintTier::GhostBlueprint, "3. Blueprint Skeleton"),
        (HintTier::WorkedWalkthrough, "4. Worked Solution"),
    ];

    let mut section = theme::card()
        .child(
            div()
                .h_flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme::WARNING))
                        .child(format!("PROGRESSIVE HINTS ({revealed}/4)")),
                )
                .when(revealed < 4, |row| {
                    row.child(
                        theme::action_btn("hint-reveal-next", "Reveal Next Hint", None)
                            .border_color(rgb(theme::WARNING))
                            .text_color(rgb(theme::WARNING))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.controller.reveal_next_hint();
                                cx.notify();
                            })),
                    )
                }),
        );

    for (idx, (tier, label)) in tiers.into_iter().enumerate() {
        let step_num = idx + 1;
        let is_open = revealed >= step_num;
        let entry = hints.iter().find(|h| h.tier == tier);
        let row_id: SharedString = format!("hint-tier-{step_num}").into();

        let mut item = div()
            .v_flex()
            .gap_1()
            .p_2()
            .rounded_sm()
            .bg(rgb(theme::BG_SURFACE))
            .border_1()
            .border_color(if is_open {
                rgb(theme::BORDER_STRONG)
            } else {
                rgb(theme::BORDER_SUBTLE)
            })
            .child(
                div()
                    .id(row_id)
                    .h_flex()
                    .justify_between()
                    .items_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |app, _, _, cx| {
                        if app.controller.revealed_hints < step_num {
                            app.controller.revealed_hints = step_num;
                        } else if app.controller.revealed_hints == step_num {
                            app.controller.revealed_hints = step_num - 1;
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if is_open {
                                rgb(theme::TEXT_PRIMARY)
                            } else {
                                rgb(theme::TEXT_SECONDARY)
                            })
                            .child(label),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(if is_open { "▾" } else { "Reveal ▸" }),
                    ),
            );

        if is_open && let Some(h) = entry {
            item = item
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme::ACCENT_PRIMARY))
                        .child(h.title.clone()),
                )
                .child(render_structured_markdown(&h.markdown));

            if let Some(code) = &h.skeleton_code {
                item = item.child(render_code_block(code));
            }
        }

        section = section.child(item);
    }

    // One-click Apply Reference Solution unblock button
    section = section.child(
        div()
            .h_flex()
            .justify_between()
            .items_center()
            .pt_1()
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("Stuck? Study a working design:"),
            )
            .child(
                theme::action_btn("apply-ref-solution", "Apply Reference Solution", None)
                    .border_color(rgb(theme::ACCENT_PRIMARY))
                    .text_color(rgb(theme::ACCENT_PRIMARY))
                    .on_click(cx.listener(|app, _, window, cx| {
                        app.apply_reference_solution(window, cx);
                    })),
            ),
    );

    section.into_any_element()
}

// ---------------------------------------------------------------------------
// Clean Lightweight Markdown-to-GPUI Block Renderer
// ---------------------------------------------------------------------------

fn render_structured_markdown(markdown: &str) -> Div {
    let mut out = div().v_flex().gap_2();
    let lines: Vec<&str> = markdown.lines().collect();
    let mut i = 0usize;

    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Fenced code block ```
        if trimmed.starts_with("```") {
            i += 1;
            let mut block = Vec::new();
            while i < lines.len() && !lines[i].trim().starts_with("```") {
                block.push(lines[i]);
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            out = out.child(render_code_block(&block.join("\n")));
            continue;
        }

        // Markdown table (`| a | b |`)
        if trimmed.starts_with('|') && trimmed.ends_with('|') {
            let mut rows = Vec::new();
            while i < lines.len() {
                let row_t = lines[i].trim();
                if !(row_t.starts_with('|') && row_t.ends_with('|')) {
                    break;
                }
                rows.push(row_t);
                i += 1;
            }
            out = out.child(render_markdown_table(&rows));
            continue;
        }

        // Headings
        if let Some(h1) = trimmed.strip_prefix("# ") {
            out = out.child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(theme::TEXT_PRIMARY))
                    .pt_1()
                    .child(strip_inline_markers(h1)),
            );
            i += 1;
            continue;
        }
        if let Some(h2) = trimmed.strip_prefix("## ") {
            out = out.child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(theme::ACCENT_PRIMARY))
                    .pt_1()
                    .child(strip_inline_markers(h2)),
            );
            i += 1;
            continue;
        }
        if let Some(h3) = trimmed.strip_prefix("### ") {
            out = out.child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::TEXT_PRIMARY))
                    .child(strip_inline_markers(h3)),
            );
            i += 1;
            continue;
        }

        // Bullet or numbered list item
        if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            out = out.child(
                div()
                    .h_flex()
                    .items_start()
                    .gap_2()
                    .pl_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::ACCENT_PRIMARY))
                            .child("•"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child(strip_inline_markers(item)),
                    ),
            );
            i += 1;
            continue;
        }

        // Standard paragraph line (coalesce consecutive plain lines)
        let mut para = vec![trimmed];
        i += 1;
        while i < lines.len() {
            let next = lines[i].trim();
            if next.is_empty()
                || next.starts_with('#')
                || next.starts_with("```")
                || next.starts_with('|')
                || next.starts_with("- ")
                || next.starts_with("* ")
            {
                break;
            }
            para.push(next);
            i += 1;
        }

        let joined = para.join(" ");
        out = out.child(
            div()
                .text_xs()
                .text_color(rgb(theme::TEXT_SECONDARY))
                .child(strip_inline_markers(&joined)),
        );
    }

    out
}

fn render_code_block(code: &str) -> Div {
    div()
        .v_flex()
        .gap(px(2.0))
        .p_2()
        .rounded_sm()
        .bg(rgb(theme::BG_VOID))
        .border_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .children(code.lines().map(|line| {
            div()
                .text_xs()
                .font_family("Menlo")
                .text_color(rgb(theme::SIG_BUS))
                .child(line.to_string())
        }))
}

fn render_markdown_table(rows: &[&str]) -> Div {
    let mut table = div()
        .v_flex()
        .rounded_sm()
        .bg(rgb(theme::BG_VOID))
        .border_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .overflow_hidden();

    let mut logical_row = 0usize;
    for raw in rows {
        let cells: Vec<String> = raw
            .trim_matches('|')
            .split('|')
            .map(|c| strip_inline_markers(c.trim()))
            .collect();

        // Skip separator row (`|---|---|`)
        if cells
            .iter()
            .all(|c| !c.is_empty() && c.chars().all(|ch| ch == '-' || ch == ':' || ch == ' '))
        {
            continue;
        }

        let is_header = logical_row == 0;
        logical_row += 1;

        table = table.child(
            div()
                .h_flex()
                .px_2()
                .py(px(3.0))
                .bg(if is_header {
                    rgb(theme::BG_TOOLBAR)
                } else {
                    rgb(theme::BG_VOID)
                })
                .border_b_1()
                .border_color(rgb(theme::BORDER_SUBTLE))
                .children(cells.into_iter().map(|cell| {
                    div()
                        .flex_1()
                        .text_xs()
                        .font_family("Menlo")
                        .font_weight(if is_header {
                            FontWeight::BOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if is_header {
                            rgb(theme::ACCENT_PRIMARY)
                        } else {
                            rgb(theme::TEXT_PRIMARY)
                        })
                        .child(cell)
                })),
        );
    }

    table
}

fn strip_inline_markers(text: &str) -> String {
    text.replace("**", "").replace('`', "")
}

fn track_label(track: LevelTrack) -> &'static str {
    match track {
        LevelTrack::CoreSpine => "Core Spine",
        LevelTrack::SideQuest => "Side-Quest",
        LevelTrack::PlacementTrial => "Fast-Track Trial",
        LevelTrack::StretchBoss => "Stretch Boss",
    }
}

fn medal_label(medal: Medal) -> &'static str {
    match medal {
        Medal::Cleared => "Bronze: Cleared",
        Medal::EfficiencyStar => "Silver: Area Par",
        Medal::SpeedStar => "Gold: Speed Par",
        Medal::ArchitectCrown => "Silicon: Crown",
    }
}
