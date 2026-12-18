//! Compact markdown renderer for a level's full lesson, shown behind "Learn more" on the concept card.
//! Handles the subset the curriculum uses: headings, paragraphs, bullets, tables and code fences.

use crate::app::BitLevelApp;
use crate::theme;
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Full-window readable view of the active mission's brief and lesson (`FullscreenTarget::Lesson`).
pub fn render_fullscreen(
    app: &mut BitLevelApp,
    _window: &mut Window,
    _cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let spec = app.controller.active_level().cloned();
    let objective = spec
        .as_ref()
        .and_then(|s| bitlevel_curriculum::mission_objective(&s.id));
    let situation = app
        .controller
        .active_mission
        .as_ref()
        .map(|m| m.situation.clone())
        .filter(|s| !s.trim().is_empty());

    let header = div()
        .h_flex()
        .items_center()
        .justify_between()
        .flex_shrink_0()
        .h(px(48.0))
        .pl_6()
        .pr(px(284.0))
        .bg(rgb(theme::STEEL_900))
        .border_b_1()
        .border_color(rgb(theme::STEEL_700))
        .child(
            div()
                .h_flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(theme::T11))
                        .text_color(rgb(theme::AMBER))
                        .child(format!(
                            "Mission {}",
                            spec.as_ref()
                                .map(|s| s.id.0.as_str())
                                .unwrap_or(app.controller.active_level_id.0.as_str())
                        )),
                )
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::INK))
                        .child(
                            spec.as_ref()
                                .map(|s| s.title.clone())
                                .unwrap_or_else(|| "Sandbox Reference".to_string()),
                        ),
                ),
        );

    let body = div()
        .id("lesson-fullscreen-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p_8()
        .child(
            div()
                .v_flex()
                .w_full()
                .max_w(px(780.0))
                .mx_auto()
                .gap_5()
                .when(objective.is_some() || situation.is_some(), |col| {
                    col.child(
                        div()
                            .v_flex()
                            .gap_2()
                            .p_4()
                            .rounded(px(6.0))
                            .bg(rgb(theme::STEEL_900))
                            .when_some(objective, |c, text| {
                                c.child(
                                    div()
                                        .text_size(px(17.0))
                                        .line_height(px(24.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme::INK))
                                        .child(text),
                                )
                            })
                            .when_some(situation, |c, text| {
                                c.child(
                                    div()
                                        .text_size(px(theme::T13))
                                        .line_height(px(20.0))
                                        .text_color(rgb(theme::INK_2))
                                        .child(text),
                                )
                            }),
                    )
                })
                .child(match spec.as_ref() {
                    Some(s) if !s.lesson_markdown.trim().is_empty() => {
                        render_markdown(&s.lesson_markdown)
                    }
                    _ => div()
                        .text_size(px(theme::T13))
                        .text_color(rgb(theme::INK_3))
                        .child("Open any campaign mission to read its full lesson guide here."),
                }),
        );

    div()
        .v_flex()
        .size_full()
        .min_w_0()
        .min_h_0()
        .bg(rgb(theme::STEEL_950))
        .child(header)
        .child(body)
        .into_any_element()
}

/// Render `markdown` as flat, quiet blocks (sans body text, mono only for code and table cells).
pub fn render_markdown(markdown: &str) -> Div {
    let mut out = div().flex().flex_col().gap_2();
    let lines: Vec<&str> = markdown.lines().map(str::trim).collect();
    let mut i = 0usize;

    while i < lines.len() {
        let line = lines[i];
        if line.is_empty() {
            i += 1;
            continue;
        }

        if line.starts_with("```") {
            i += 1;
            let start = i;
            while i < lines.len() && !lines[i].starts_with("```") {
                i += 1;
            }
            out = out.child(code_block(&lines[start..i]));
            i += 1;
            continue;
        }

        if line.starts_with('|') {
            let start = i;
            while i < lines.len() && lines[i].starts_with('|') {
                i += 1;
            }
            out = out.child(table(&lines[start..i]));
            continue;
        }

        if let Some(h) = line.strip_prefix('#') {
            let level = 1 + h.chars().take_while(|c| *c == '#').count();
            // The card already shows the mission title, so a top heading would repeat it.
            if level > 1 {
                out = out.child(
                    div()
                        .pt_1()
                        .text_size(px(theme::T13))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::INK))
                        .child(strip(h.trim_start_matches('#').trim())),
                );
            }
            i += 1;
            continue;
        }

        if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            out = out.child(
                div()
                    .flex()
                    .gap_2()
                    .child(div().text_color(rgb(theme::INK_3)).child("•"))
                    .child(body(strip(item))),
            );
            i += 1;
            continue;
        }

        let start = i;
        while i < lines.len()
            && !lines[i].is_empty()
            && !lines[i].starts_with(['#', '|'])
            && !lines[i].starts_with("- ")
            && !lines[i].starts_with("* ")
            && !lines[i].starts_with("```")
        {
            i += 1;
        }
        out = out.child(body(strip(&lines[start..i].join(" "))));
    }
    out
}

fn body(text: String) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .text_size(px(theme::T13))
        .line_height(px(19.0))
        .text_color(rgb(theme::INK_2))
        .child(text)
}

fn code_block(lines: &[&str]) -> Div {
    div()
        .flex()
        .flex_col()
        .p_2()
        .rounded(px(4.0))
        .bg(rgb(theme::STEEL_950))
        .font_family(theme::FONT_MONO)
        .text_size(px(theme::T11))
        .text_color(rgb(theme::SIG_BUS))
        .children(lines.iter().map(|l| div().child(l.to_string())))
}

fn table(rows: &[&str]) -> Div {
    let mut t = div()
        .flex()
        .flex_col()
        .rounded(px(4.0))
        .bg(rgb(theme::STEEL_950))
        .overflow_hidden();
    let mut first = true;
    for raw in rows {
        let cells: Vec<String> = raw.trim_matches('|').split('|').map(|c| strip(c.trim())).collect();
        if cells.iter().all(|c| c.chars().all(|ch| matches!(ch, '-' | ':' | ' '))) {
            continue;
        }
        t = t.child(
            div()
                .flex()
                .px_2()
                .py_1()
                .when(first, |r| r.bg(rgb(theme::STEEL_900)))
                .font_family(theme::FONT_MONO)
                .text_size(px(theme::T11))
                .text_color(rgb(if first { theme::INK_2 } else { theme::INK }))
                .children(cells.into_iter().map(|c| div().flex_1().child(c))),
        );
        first = false;
    }
    t
}

fn strip(text: &str) -> String {
    text.replace(['`', '*'], "")
}
