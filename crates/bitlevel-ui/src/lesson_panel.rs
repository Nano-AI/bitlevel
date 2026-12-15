//! Guided Concept Lesson Drawer, Structured Markdown Renderer, 4-Tier Progressive Hint
//! Accordion, and Live Verification Matrix.
//!
//! Restyled in the Solder-Mask Flight Bench material system: zero circular dots, bundled
//! Barlow Condensed headings, JetBrains Mono telemetry, and steel plate controls.

use crate::app::BitLevelApp;
use crate::materials::{self, Elevation, PlateKind};
use crate::theme;
use bitlevel_core::{HintEntry, HintTier, LevelTrack, Medal, VerificationReport};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

fn mono_chip(label: impl Into<SharedString>, fg_col: Rgba, border_col: Rgba) -> Div {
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
        .border_color(border_col)
        .font_family(theme::FONT_MONO)
        .text_size(px(theme::T11))
        .font_weight(FontWeight::BOLD)
        .text_color(fg_col)
        .child(label.into())
}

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
        .gap_4();

    // -----------------------------------------------------------------------
    // 1. Level Header & Target Medal Thresholds
    // -----------------------------------------------------------------------
    let mut par_chips: Vec<Div> = Vec::new();
    if let Some(g) = spec.medals.par_gates {
        par_chips.push(mono_chip(
            format!("PAR <= {g} GATES"),
            rgb(theme::INK_2),
            rgb(theme::STEEL_500),
        ));
    }
    if let Some(c) = spec.medals.par_cells {
        par_chips.push(mono_chip(
            format!("PAR <= {c} CELLS"),
            rgb(theme::INK_2),
            rgb(theme::STEEL_500),
        ));
    }
    if let Some(d) = spec.medals.par_delay {
        par_chips.push(mono_chip(
            format!("DELAY <= {d}"),
            rgb(theme::INK_2),
            rgb(theme::STEEL_500),
        ));
    }
    if let Some(cy) = spec.medals.par_cycles {
        par_chips.push(mono_chip(
            format!("CYCLES <= {cy}"),
            rgb(theme::INK_2),
            rgb(theme::STEEL_500),
        ));
    }
    if let Some(max_c) = spec.medals.max_cells {
        par_chips.push(mono_chip(
            format!("MAX {max_c} CELLS"),
            rgb(theme::MEDAL_SILICON),
            rgb(theme::STEEL_500),
        ));
    }

    content = content.child(
        div()
            .v_flex()
            .gap_2()
            .pb_3()
            .border_b_1()
            .border_color(rgb(theme::STEEL_500))
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5()
                    .child(mono_chip(
                        format!("TIER {} · {}", spec.tier as u8, spec.id),
                        tier_accent,
                        tier_accent,
                    ))
                    .child(mono_chip(
                        track_label(spec.track),
                        rgb(theme::INK_2),
                        rgb(theme::STEEL_500),
                    ))
                    .child(mono_chip(
                        format!("+{} XP", spec.xp_reward),
                        rgb(theme::AMBER),
                        rgb(theme::STEEL_500),
                    )),
            )
            .child(
                div()
                    .v_flex()
                    .gap_0p5()
                    .child(
                        div()
                            .font_family(theme::FONT_DISPLAY)
                            .text_size(px(theme::T20))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme::INK))
                            .child(spec.title.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(theme::T13))
                            .text_color(rgb(theme::INK_2))
                            .child(spec.subtitle.clone()),
                    ),
            )
            .when(!spec.concepts.is_empty(), |hdr| {
                hdr.child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap_1()
                        .children(spec.concepts.iter().map(|c| {
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(2.0))
                                .bg(rgb(theme::STEEL_900))
                                .border_1()
                                .border_color(rgb(theme::STEEL_600))
                                .font_family(theme::FONT_MONO)
                                .text_size(px(theme::T11))
                                .text_color(rgb(theme::INK_3))
                                .child(c.clone())
                        })),
                )
            })
            .when(!par_chips.is_empty(), |hdr| {
                hdr.child(div().h_flex().flex_wrap().gap_1().children(par_chips))
            })
            // Primary Verify & Reset Actions
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .pt_1()
                    .child(
                        materials::plate_button(
                            "lesson-verify-btn",
                            "TEST CIRCUIT",
                            PlateKind::Primary,
                            false,
                        )
                        .flex_1()
                        .gap_1p5()
                        .child(
                            div()
                                .px_1()
                                .py(px(1.0))
                                .rounded(px(2.0))
                                .bg(theme::rgba_hex(theme::STEEL_950, 0.25))
                                .font_family(theme::FONT_MONO)
                                .text_size(px(theme::T11))
                                .text_color(rgb(theme::STEEL_950))
                                .child("⌘⏎"),
                        )
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.run_verify(window, cx);
                        })),
                    )
                    .child(
                        materials::plate_button(
                            "lesson-reset-starter",
                            "RESET STARTER",
                            PlateKind::Secondary,
                            false,
                        )
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.reset_current_level_starter(window, cx);
                        })),
                    ),
            ),
    );

    // -----------------------------------------------------------------------
    // 2. Live Verification Results & Per-Test-Vector Matrix
    // -----------------------------------------------------------------------
    if let Some(report) = &last_report {
        content = content.child(render_verification_card(report, spec.xp_reward, has_next, cx));
    }

    // -----------------------------------------------------------------------
    // 3. Structured Lesson Briefing
    // -----------------------------------------------------------------------
    content = content.child(
        div()
            .v_flex()
            .gap_2()
            .pb_3()
            .border_b_1()
            .border_color(rgb(theme::STEEL_500))
            .child(materials::engraved("CONCEPT BRIEFING", theme::T11))
            .child(render_structured_markdown(&spec.lesson_markdown)),
    );

    // -----------------------------------------------------------------------
    // 4. 4-Tier Progressive Hint Accordion + Apply Reference Solution
    // -----------------------------------------------------------------------
    content = content.child(render_hint_accordion(&spec.hints, revealed, cx));

    materials::panel(Elevation::Raised)
        .v_flex()
        .size_full()
        .rounded(px(0.0))
        .border_0()
        .border_r_1()
        .border_color(rgb(theme::STEEL_500))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .h(px(36.0))
                .px_3()
                .bg(rgb(theme::STEEL_800))
                .border_b_1()
                .border_color(rgb(theme::STEEL_500))
                .child(materials::engraved("LESSON AND HINTS", theme::T13))
                .child(
                    materials::plate_button("lesson-collapse-btn", "×", PlateKind::Ghost, false)
                        .h(px(24.0))
                        .px_2()
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.show_lesson_drawer = false;
                            cx.notify();
                        })),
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
                "Open hardware sandbox".into(),
                "Build freely with every logic gate, Verilog module, BL-16 CPU, and BitPIO ASIC block."
                    .into(),
            )
        });

    materials::panel(Elevation::Raised)
        .v_flex()
        .size_full()
        .rounded(px(0.0))
        .border_0()
        .border_r_1()
        .border_color(rgb(theme::STEEL_500))
        .child(
            div()
                .h_flex()
                .items_center()
                .h(px(36.0))
                .px_3()
                .bg(rgb(theme::STEEL_800))
                .border_b_1()
                .border_color(rgb(theme::STEEL_500))
                .child(materials::engraved("SANDBOX", theme::T13)),
        )
        .child(
            div()
                .v_flex()
                .gap_3()
                .p_3()
                .child(
                    div()
                        .v_flex()
                        .gap_1()
                        .child(
                            div()
                                .font_family(theme::FONT_DISPLAY)
                                .text_size(px(theme::T20))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme::INK))
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(theme::T13))
                                .text_color(rgb(theme::INK_2))
                                .child(desc),
                        ),
                )
                .child(
                    materials::plate_button(
                        "sandbox-back-tree",
                        "BACK TO CAMPAIGN",
                        PlateKind::Secondary,
                        false,
                    )
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.controller.screen = crate::controller::AppScreen::TechTree;
                        cx.notify();
                    })),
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
        rgb(theme::SIG_ONE)
    } else {
        rgb(theme::SIG_X)
    };
    let headline = if report.passed {
        format!("PASSED ({}/{})", report.passed_tests, report.total_tests)
    } else {
        format!(
            "FAILED ({}/{} PASSED)",
            report.passed_tests, report.total_tests
        )
    };

    let mut box_el = materials::panel(Elevation::Flush)
        .v_flex()
        .gap_2()
        .p_3()
        .border_color(accent)
        .child(
            div()
                .h_flex()
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .font_family(theme::FONT_DISPLAY)
                        .text_size(px(theme::T15))
                        .font_weight(FontWeight::BOLD)
                        .text_color(accent)
                        .child(headline),
                )
                .when(report.passed && has_next, |row| {
                    row.child(
                        materials::plate_button(
                            "verify-next-lvl",
                            "NEXT MISSION",
                            PlateKind::Primary,
                            false,
                        )
                        .h(px(28.0))
                        .px_2p5()
                        .text_size(px(theme::T11))
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.navigate_next_level(window, cx);
                        })),
                    )
                }),
        );

    if report.passed {
        box_el = box_el.child(
            div()
                .h_flex()
                .flex_wrap()
                .gap_1()
                .children(report.earned_medals.iter().map(|m| {
                    let c = theme::medal_color(*m);
                    mono_chip(medal_label(*m), c, c)
                }))
                .child(mono_chip(
                    format!("+{xp_reward} XP"),
                    rgb(theme::AMBER),
                    rgb(theme::STEEL_500),
                )),
        );
    }

    let m = &report.metrics;
    box_el = box_el.child(
        div()
            .h_flex()
            .flex_wrap()
            .gap_2()
            .font_family(theme::FONT_MONO)
            .text_size(px(theme::T11))
            .text_color(rgb(theme::INK_2))
            .child(format!("GATES {}", m.gate_count))
            .child(format!("DELAY {}", m.propagation_delay))
            .child(format!(
                "CELLS {} ({:.1}%)",
                m.standard_cells,
                m.budget_percent()
            ))
            .child(format!("CYCLES {}", report.total_cycles)),
    );

    if !report.results.is_empty() {
        let mut table = materials::well()
            .v_flex()
            .overflow_hidden()
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .px_2()
                    .py_1()
                    .bg(rgb(theme::STEEL_800))
                    .border_b_1()
                    .border_color(rgb(theme::STEEL_500))
                    .font_family(theme::FONT_MONO)
                    .text_size(px(theme::T11))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(theme::INK_3))
                    .child("VECTOR")
                    .child("EXPECTED / ACTUAL"),
            );

        for res in report.results.iter().take(12) {
            let status_col = if res.passed {
                rgb(theme::SIG_ONE)
            } else {
                rgb(theme::SIG_X)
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
                    .gap_0p5()
                    .px_2()
                    .py_1()
                    .border_b_1()
                    .border_color(rgb(theme::STEEL_700))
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
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .font_family(theme::FONT_MONO)
                                            .text_size(px(theme::T11))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(status_col)
                                            .child(icon),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(theme::T13))
                                            .text_color(rgb(theme::INK))
                                            .child(res.name.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .font_family(theme::FONT_MONO)
                                    .text_size(px(theme::T11))
                                    .text_color(if res.passed {
                                        rgb(theme::INK_3)
                                    } else {
                                        rgb(theme::AMBER)
                                    })
                                    .child(exp_act),
                            ),
                    )
                    .when(!res.passed, |row| {
                        row.child(
                            div()
                                .text_size(px(theme::T13))
                                .text_color(rgb(theme::INK_2))
                                .child(res.detail.clone()),
                        )
                    }),
            );
        }

        if report.results.len() > 12 {
            table = table.child(
                div()
                    .px_2()
                    .py_1()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(theme::T11))
                    .text_color(rgb(theme::INK_3))
                    .child(format!("… +{} more test vectors", report.results.len() - 12)),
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
        (HintTier::ConceptPrimer, "1. Concept primer"),
        (HintTier::SocraticPrompt, "2. Socratic prompt"),
        (HintTier::GhostBlueprint, "3. Blueprint skeleton"),
        (HintTier::WorkedWalkthrough, "4. Worked solution"),
    ];

    let mut section = div()
        .v_flex()
        .gap_2()
        .child(
            div()
                .h_flex()
                .justify_between()
                .items_center()
                .child(materials::engraved(format!("HINTS ({revealed}/4)"), theme::T11))
                .when(revealed < 4, |row| {
                    row.child(
                        materials::plate_button(
                            "hint-reveal-next",
                            "REVEAL NEXT HINT",
                            PlateKind::Secondary,
                            false,
                        )
                        .h(px(26.0))
                        .px_2()
                        .border_color(rgb(theme::AMBER))
                        .text_size(px(theme::T11))
                        .text_color(rgb(theme::AMBER))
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

        let mut item = materials::well()
            .v_flex()
            .gap_1p5()
            .p_2p5()
            .border_color(if is_open {
                rgb(theme::AMBER)
            } else {
                rgb(theme::STEEL_600)
            })
            .child(
                div()
                    .id(row_id)
                    .h_flex()
                    .justify_between()
                    .items_center()
                    .cursor(CursorStyle::Arrow)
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
                            .font_family(theme::FONT_DISPLAY)
                            .text_size(px(theme::T15))
                            .font_weight(FontWeight::BOLD)
                            .text_color(if is_open {
                                rgb(theme::INK)
                            } else {
                                rgb(theme::INK_2)
                            })
                            .child(label),
                    )
                    .child(
                        div()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(theme::T11))
                            .text_color(rgb(theme::INK_3))
                            .child(if is_open { "▾" } else { "REVEAL ▸" }),
                    ),
            );

        if is_open && let Some(h) = entry {
            item = item
                .child(
                    div()
                        .font_family(theme::FONT_DISPLAY)
                        .text_size(px(theme::T15))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme::AMBER))
                        .child(h.title.clone()),
                )
                .child(render_structured_markdown(&h.markdown));

            if let Some(code) = &h.skeleton_code {
                item = item.child(render_code_block(code));
            }
        }

        section = section.child(item);
    }

    section = section.child(
        div()
            .h_flex()
            .justify_between()
            .items_center()
            .pt_1()
            .child(
                div()
                    .text_size(px(theme::T13))
                    .text_color(rgb(theme::INK_3))
                    .child("Need a working example?"),
            )
            .child(
                materials::plate_button(
                    "apply-ref-solution",
                    "APPLY REFERENCE",
                    PlateKind::Secondary,
                    false,
                )
                .h(px(28.0))
                .px_2p5()
                .text_size(px(theme::T11))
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

        if let Some(h1) = trimmed.strip_prefix("# ") {
            out = out.child(
                div()
                    .font_family(theme::FONT_DISPLAY)
                    .text_size(px(theme::T20))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(theme::INK))
                    .pt_1()
                    .child(strip_inline_markers(h1)),
            );
            i += 1;
            continue;
        }
        if let Some(h2) = trimmed.strip_prefix("## ") {
            out = out.child(
                div()
                    .font_family(theme::FONT_DISPLAY)
                    .text_size(px(theme::T15))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(theme::AMBER))
                    .pt_1()
                    .child(strip_inline_markers(h2)),
            );
            i += 1;
            continue;
        }
        if let Some(h3) = trimmed.strip_prefix("### ") {
            out = out.child(
                div()
                    .font_family(theme::FONT_DISPLAY)
                    .text_size(px(theme::T15))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::INK))
                    .child(strip_inline_markers(h3)),
            );
            i += 1;
            continue;
        }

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
                            .text_size(px(theme::T13))
                            .text_color(rgb(theme::AMBER))
                            .child("▸"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(theme::T13))
                            .text_color(rgb(theme::INK_2))
                            .child(strip_inline_markers(item)),
                    ),
            );
            i += 1;
            continue;
        }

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
                .text_size(px(theme::T13))
                .text_color(rgb(theme::INK_2))
                .child(strip_inline_markers(&joined)),
        );
    }

    out
}

fn render_code_block(code: &str) -> Div {
    materials::well()
        .v_flex()
        .gap_0p5()
        .p_2()
        .bg(rgb(theme::STEEL_950))
        .children(code.lines().map(|line| {
            div()
                .font_family(theme::FONT_MONO)
                .text_size(px(theme::T11))
                .text_color(rgb(theme::SIG_BUS))
                .child(line.to_string())
        }))
}

fn render_markdown_table(rows: &[&str]) -> Div {
    let mut table = materials::well()
        .v_flex()
        .bg(rgb(theme::STEEL_950))
        .overflow_hidden();

    let mut logical_row = 0usize;
    for raw in rows {
        let cells: Vec<String> = raw
            .trim_matches('|')
            .split('|')
            .map(|c| strip_inline_markers(c.trim()))
            .collect();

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
                .py_1()
                .bg(if is_header {
                    rgb(theme::STEEL_800)
                } else {
                    rgb(theme::STEEL_950)
                })
                .border_b_1()
                .border_color(rgb(theme::STEEL_600))
                .children(cells.into_iter().map(|cell| {
                    div()
                        .flex_1()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(theme::T11))
                        .font_weight(if is_header {
                            FontWeight::BOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if is_header {
                            rgb(theme::AMBER)
                        } else {
                            rgb(theme::INK)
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
        LevelTrack::CoreSpine => "CORE SPINE",
        LevelTrack::SideQuest => "SIDE-QUEST",
        LevelTrack::PlacementTrial => "FAST-TRACK TRIAL",
        LevelTrack::StretchBoss => "STRETCH BOSS",
    }
}

fn medal_label(medal: Medal) -> &'static str {
    match medal {
        Medal::Cleared => "BRONZE: CLEARED",
        Medal::EfficiencyStar => "SILVER: AREA PAR",
        Medal::SpeedStar => "GOLD: SPEED PAR",
        Medal::ArchitectCrown => "SILICON: CROWN",
    }
}
