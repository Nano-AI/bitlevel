//! Compact, collapsible truth-table strip along the bottom of the workbench (flat, ≤ 100px).
//!
//! Rows: the input(s), `Expected`, `Yours`. Each column is one test case; clicking it sets the
//! board switches to that case, and the column matching the current switches is highlighted.
//! `Yours` stays neutral (`–`) until your circuit actually drives the output to 0/1; only a
//! driven value that disagrees with `Expected` turns red (DESIGN.md rule 6).
//! Sequential missions without a truth table show a per-cycle strip from the waveform instead.

use crate::app::{BitLevelApp, FullscreenTarget};
use crate::controller::TruthTableRowEval;
use crate::mission_bar::{self, soften_caps};
use crate::theme;
use bitlevel_core::{LogicBit, LogicVec};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::BTreeMap;

/// Maximum number of truth-table columns rendered in the strip.
const MAX_RENDERED_COLUMNS: usize = 64;

/// Maximum number of sequential cycle columns rendered in the cycle-strip fallback.
const MAX_CYCLE_COLUMNS: u64 = 32;

/// Value cell size.
const CELL_W: f32 = 26.0;
const CELL_H: f32 = 18.0;
const ROW_GAP: f32 = 3.0;

// ---------------------------------------------------------------------------
// Pure helpers (unit tested)
// ---------------------------------------------------------------------------

/// How a `Yours` cell reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Nothing driven yet (missing, `Z` or `X`): neutral, never red.
    Pending,
    Match,
    Mismatch,
}

/// Judge one output: only a fully driven (0/1) value can match or mismatch.
pub(crate) fn verdict(actual: Option<&LogicVec>, expected: &LogicVec) -> Verdict {
    match actual {
        Some(v) if v.is_fully_known() => {
            if v == expected {
                Verdict::Match
            } else {
                Verdict::Mismatch
            }
        }
        _ => Verdict::Pending,
    }
}

/// Format a value as `0`/`1` (1 bit) or compact hex (`0x0F`).
pub(crate) fn format_compact_hex(val: &LogicVec) -> String {
    if val.width() == 1 {
        return match val.get(0) {
            LogicBit::Zero => "0".into(),
            LogicBit::One => "1".into(),
            LogicBit::X => "X".into(),
            LogicBit::Z => "Z".into(),
        };
    }
    let hex_digits = val.width().div_ceil(4).max(1);
    if let Some(n) = val.to_u128() {
        format!("0x{n:0width$X}", width = hex_digits)
    } else {
        format!("0x{}", val.to_hex_string())
    }
}

/// Compute `(passed, total)` counts across evaluated truth-table rows.
pub(crate) fn count_passing_rows(rows: &[TruthTableRowEval]) -> (usize, usize) {
    let passed = rows.iter().filter(|r| r.matched).count();
    (passed, rows.len())
}

/// `true` when the board switches currently equal this row's inputs.
pub(crate) fn row_matches_inputs(
    row: &TruthTableRowEval,
    board: &BTreeMap<String, LogicVec>,
) -> bool {
    !row.inputs.is_empty() && row.inputs.iter().all(|(k, v)| board.get(k) == Some(v))
}

/// Sentence-case a port label (`HATCH SHUT` -> `Hatch shut`).
fn sentence(label: &str) -> String {
    let soft = soften_caps(label);
    let mut words = soft.split(' ');
    let first = words.next().unwrap_or_default().to_string();
    std::iter::once(first)
        .chain(words.map(|w| {
            if w.chars().count() > 1 && w.chars().all(|c| !c.is_lowercase()) {
                w.to_string()
            } else {
                w.to_lowercase()
            }
        }))
        .collect::<Vec<_>>()
        .join(" ")
}

// ---------------------------------------------------------------------------
// Flat cells
// ---------------------------------------------------------------------------

/// A plain value cell: logic 1 = green fill, logic 0 = dark fill.
fn value_cell(val: &LogicVec) -> Div {
    let one = val.width() == 1 && val.get(0) == LogicBit::One;
    let wide = val.width() > 1;
    cell_frame(wide)
        .bg(if one {
            rgb(theme::SIG_ONE)
        } else {
            rgb(theme::STEEL_900)
        })
        .text_color(if one {
            rgb(theme::STEEL_950)
        } else if wide {
            rgb(theme::SIG_BUS)
        } else {
            rgb(theme::INK_3)
        })
        .child(format_compact_hex(val))
}

/// A `Yours` cell judged against `expected`.
fn yours_cell(actual: Option<&LogicVec>, expected: &LogicVec) -> Div {
    match (verdict(actual, expected), actual) {
        (Verdict::Match, Some(v)) => value_cell(v),
        (Verdict::Mismatch, Some(v)) => cell_frame(v.width() > 1)
            .bg(rgb(theme::SIG_X))
            .text_color(rgb(theme::STEEL_950))
            .child(format_compact_hex(v)),
        _ => cell_frame(expected.width() > 1)
            .text_color(rgb(theme::INK_3))
            .child("–"),
    }
}

fn cell_frame(wide: bool) -> Div {
    div()
        .h(px(CELL_H))
        .when(wide, |el| el.min_w(px(44.0)).px_1())
        .when(!wide, |el| el.w(px(CELL_W)))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .rounded(px(3.0))
        .font_family(theme::FONT_MONO)
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(theme::T11))
        .whitespace_nowrap()
}

fn cell_row() -> Div {
    div().h(px(CELL_H)).h_flex().justify_center().gap(px(3.0))
}

fn row_label(text: impl Into<SharedString>, color: u32) -> Div {
    div()
        .h(px(CELL_H))
        .h_flex()
        .justify_end()
        .text_size(px(theme::T13))
        .text_color(rgb(color))
        .whitespace_nowrap()
        .child(text.into())
}

/// Ghost chevron that collapses/expands the strip.
fn collapse_toggle(collapsed: bool, cx: &mut Context<BitLevelApp>) -> Stateful<Div> {
    div()
        .id("tt-strip-collapse")
        .size(px(22.0))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .rounded(px(4.0))
        .cursor(CursorStyle::PointingHand)
        .text_size(px(theme::T13))
        .text_color(rgb(theme::INK_3))
        .hover(|s| s.bg(rgb(theme::STEEL_600)).text_color(rgb(theme::INK)))
        .tooltip(move |w, cx| {
            mission_bar::tooltip(
                if collapsed {
                    "Show truth table"
                } else {
                    "Hide truth table"
                },
                None,
                w,
                cx,
            )
        })
        .on_click(cx.listener(|app, _, _, cx| {
            app.truth_table_collapsed = !app.truth_table_collapsed;
            cx.notify();
        }))
        .child(if collapsed { "▸" } else { "▾" })
}

fn pass_count(passed: usize, total: usize) -> Div {
    let all = total > 0 && passed == total;
    div()
        .flex_shrink_0()
        .text_size(px(theme::T13))
        .whitespace_nowrap()
        .text_color(if all {
            rgb(theme::SIG_ONE)
        } else {
            rgb(theme::INK_2)
        })
        .child(format!("{passed}/{total} pass"))
}

fn strip_shell(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .h_flex()
        .items_start()
        .w_full()
        .px_2()
        .py(px(6.0))
        .gap_3()
        .bg(rgb(theme::STEEL_800))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

// ---------------------------------------------------------------------------
// Sequential cycle strip (levels without a truth table)
// ---------------------------------------------------------------------------

fn render_cycle_strip(app: &mut BitLevelApp, cx: &mut Context<BitLevelApp>) -> Option<AnyElement> {
    let wf = &app.controller.waveform;
    if wf.signals.is_empty() || wf.total_cycles == 0 {
        return None;
    }
    let collapsed = app.truth_table_collapsed;
    let sigs: Vec<_> = wf.signals.iter().take(3).cloned().collect();
    let total_cycles = wf.total_cycles.min(MAX_CYCLE_COLUMNS);
    let active_cycle = app.controller.scrub_cycle;

    let step_btn = div()
        .id("cycle-strip-step")
        .h(px(24.0))
        .px_2p5()
        .flex()
        .items_center()
        .flex_shrink_0()
        .rounded(px(4.0))
        .bg(rgb(theme::STEEL_600))
        .hover(|s| s.bg(rgb(theme::STEEL_500)))
        .active(|s| s.bg(rgb(theme::STEEL_900)))
        .cursor(CursorStyle::PointingHand)
        .text_size(px(theme::T13))
        .tooltip(|w, cx| mission_bar::tooltip("Step the clock once", Some("Space"), w, cx))
        .on_click(cx.listener(|app, _, _, cx| {
            app.controller.step_clock();
            cx.notify();
        }))
        .child("Step clock");

    if collapsed {
        return Some(
            strip_shell("cycle-strip-panel")
                .items_center()
                .child(collapse_toggle(true, cx))
                .child(row_label("Cycles", theme::INK_2))
                .child(step_btn)
                .child(strip_expand_btn(
                    "cycle-strip-fullscreen",
                    "Fullscreen waveform",
                    FullscreenTarget::Waveform,
                    cx,
                ))
                .into_any_element(),
        );
    }

    let mut labels = div()
        .v_flex()
        .flex_shrink_0()
        .gap(px(ROW_GAP))
        .pt(px(3.0))
        .child(row_label("Cycle", theme::INK_3));
    for sig in &sigs {
        labels = labels.child(row_label(
            sentence(&app.controller.port_display_label(&sig.name)),
            theme::INK_2,
        ));
    }

    let mut cols = div().h_flex().items_start().gap(px(2.0));
    for c in 0..total_cycles {
        let is_sel = active_cycle == Some(c);
        let mut col = div()
            .id(SharedString::from(format!("cycle-strip-col-{c}")))
            .v_flex()
            .items_center()
            .flex_shrink_0()
            .gap(px(ROW_GAP))
            .p(px(3.0))
            .rounded(px(4.0))
            .cursor(CursorStyle::PointingHand)
            .when(is_sel, |el| el.bg(rgb(theme::STEEL_600)))
            .when(!is_sel, |el| el.hover(|s| s.bg(rgb(theme::STEEL_700))))
            .on_click(cx.listener(move |app, _, _, cx| {
                let next = if app.controller.scrub_cycle == Some(c) {
                    None
                } else {
                    Some(c)
                };
                app.controller.scrub_to_cycle(next);
                cx.notify();
            }))
            .child(
                div()
                    .h(px(CELL_H))
                    .flex()
                    .items_center()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(theme::T11))
                    .text_color(if is_sel {
                        rgb(theme::AMBER)
                    } else {
                        rgb(theme::INK_3)
                    })
                    .child(format!("{c}")),
            );
        for sig in &sigs {
            col = col.child(match sig.value_at(c) {
                Some(v) if v.is_fully_known() => value_cell(v),
                _ => cell_frame(sig.width > 1)
                    .text_color(rgb(theme::INK_3))
                    .child("–"),
            });
        }
        cols = cols.child(col);
    }

    Some(
        strip_shell("cycle-strip-panel")
            .child(collapse_toggle(false, cx))
            .child(labels)
            .child(
                div()
                    .id("cycle-strip-scroll")
                    .min_w_0()
                    .overflow_x_scroll()
                    .child(cols),
            )
            .child(div().pt(px(3.0)).child(step_btn))
            .child(div().pt(px(3.0)).child(strip_expand_btn(
                "cycle-strip-fullscreen",
                "Fullscreen waveform",
                FullscreenTarget::Waveform,
                cx,
            )))
            .into_any_element(),
    )
}

// ---------------------------------------------------------------------------
// Public entry point
// ---------------------------------------------------------------------------

/// Ghost expand button on the bottom strip (`Waveform` for sequential cycles, `Board` for truth table).
fn strip_expand_btn(
    id: &'static str,
    tip: &'static str,
    target: FullscreenTarget,
    cx: &mut Context<BitLevelApp>,
) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(22.0))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .rounded(px(4.0))
        .cursor(CursorStyle::PointingHand)
        .text_size(px(theme::T13))
        .text_color(rgb(theme::INK_3))
        .hover(|s| s.bg(rgb(theme::STEEL_600)).text_color(rgb(theme::INK)))
        .tooltip(move |w, cx| mission_bar::tooltip(tip, None, w, cx))
        .on_click(cx.listener(move |app, _, _, cx| {
            app.toggle_fullscreen_target(target.clone(), cx);
        }))
        .child("⤢")
}

/// Render the bottom truth-table strip (or the cycle strip for sequential missions).
pub fn render(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Option<AnyElement> {
    if app.controller.active_truth_table_vectors().is_empty() {
        return render_cycle_strip(app, cx);
    }
    let rows = app.controller.evaluate_truth_table_live();
    if rows.is_empty() {
        return render_cycle_strip(app, cx);
    }

    let (passed, total) = count_passing_rows(&rows);
    let collapsed = app.truth_table_collapsed;

    if collapsed {
        return Some(
            strip_shell("truth-table-strip-shell")
                .items_center()
                .child(collapse_toggle(true, cx))
                .child(row_label("Truth table", theme::INK_2))
                .child(pass_count(passed, total))
                .child(strip_expand_btn(
                    "tt-strip-fullscreen",
                    "Fullscreen board",
                    FullscreenTarget::Board,
                    cx,
                ))
                .into_any_element(),
        );
    }

    let input_names: Vec<String> = rows[0].inputs.iter().map(|(k, _)| k.clone()).collect();
    let stacked_inputs = input_names.len() <= 2;

    let mut labels = div().v_flex().flex_shrink_0().gap(px(ROW_GAP)).pt(px(3.0));
    if stacked_inputs {
        for name in &input_names {
            labels = labels.child(row_label(
                sentence(&app.controller.port_display_label(name)),
                theme::INK_2,
            ));
        }
    } else {
        labels = labels.child(row_label("Inputs", theme::INK_2));
    }
    labels = labels
        .child(row_label("Expected", theme::INK_3))
        .child(row_label("Yours", theme::INK_3));

    let board_inputs = &app.controller.input_port_states;
    let mut cols = div().h_flex().items_start().gap(px(2.0));
    for row in &rows[..rows.len().min(MAX_RENDERED_COLUMNS)] {
        let idx = row.index;
        let current = row_matches_inputs(row, board_inputs);

        let mut col = div()
            .id(SharedString::from(format!("tt-strip-col-{idx}")))
            .v_flex()
            .items_center()
            .flex_shrink_0()
            .gap(px(ROW_GAP))
            .p(px(3.0))
            .rounded(px(4.0))
            .cursor(CursorStyle::PointingHand)
            .when(current, |el| el.bg(rgb(theme::STEEL_600)))
            .when(!current, |el| {
                el.hover(|s| s.bg(rgb(theme::STEEL_700)))
                    .active(|s| s.bg(rgb(theme::STEEL_900)))
            })
            .tooltip(|w, cx| mission_bar::tooltip("Set the switches to this case", None, w, cx))
            .on_click(cx.listener(move |app, _, _, cx| {
                app.controller.apply_truth_table_row(idx);
                cx.notify();
            }));

        if stacked_inputs {
            for (_, val) in &row.inputs {
                col = col.child(cell_row().child(value_cell(val)));
            }
        } else {
            let mut in_row = cell_row();
            for (_, val) in &row.inputs {
                in_row = in_row.child(value_cell(val));
            }
            col = col.child(in_row);
        }

        let mut exp_row = cell_row();
        let mut yours_row = cell_row();
        for (i, (_, exp)) in row.expected.iter().enumerate() {
            let act = row.actual.get(i).and_then(|(_, v)| v.as_ref());
            exp_row = exp_row.child(value_cell(exp));
            yours_row = yours_row.child(yours_cell(act, exp));
        }
        cols = cols.child(col.child(exp_row).child(yours_row));
    }

    Some(
        strip_shell("truth-table-strip-shell")
            .child(collapse_toggle(false, cx))
            .child(labels)
            .child(
                div()
                    .id("tt-strip-cols-scroll")
                    .min_w_0()
                    .overflow_x_scroll()
                    .child(cols),
            )
            .child(div().pt(px(4.0)).child(pass_count(passed, total)))
            .child(div().pt(px(3.0)).child(strip_expand_btn(
                "tt-strip-fullscreen",
                "Fullscreen board",
                FullscreenTarget::Board,
                cx,
            )))
            .into_any_element(),
    )
}

// ---------------------------------------------------------------------------
// Unit tests (`use gpui_kit::*;` shadows `#[test]`, use full attribute path)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn row(index: usize, inputs: &[(&str, u64)], matched: bool) -> TruthTableRowEval {
        TruthTableRowEval {
            index,
            label: format!("r{index}"),
            inputs: inputs
                .iter()
                .map(|(k, v)| (k.to_string(), LogicVec::from_u64(*v, 1)))
                .collect(),
            expected: vec![],
            actual: vec![],
            matched,
        }
    }

    #[::core::prelude::v1::test]
    fn undriven_outputs_are_neutral_not_red() {
        let one = LogicVec::from_bit(LogicBit::One);
        let zero = LogicVec::from_bit(LogicBit::Zero);
        assert_eq!(verdict(None, &one), Verdict::Pending);
        assert_eq!(
            verdict(Some(&LogicVec::from_bit(LogicBit::Z)), &one),
            Verdict::Pending
        );
        assert_eq!(
            verdict(Some(&LogicVec::from_bit(LogicBit::X)), &zero),
            Verdict::Pending
        );
        assert_eq!(verdict(Some(&one), &one), Verdict::Match);
        assert_eq!(verdict(Some(&zero), &one), Verdict::Mismatch);
    }

    #[::core::prelude::v1::test]
    fn compact_hex_and_pass_counting() {
        assert_eq!(format_compact_hex(&LogicVec::from_u64(0x0F, 8)), "0x0F");
        assert_eq!(format_compact_hex(&LogicVec::from_u64(0x5, 4)), "0x5");
        assert_eq!(format_compact_hex(&LogicVec::from_bit(LogicBit::One)), "1");
        let rows = vec![row(0, &[], true), row(1, &[], false), row(2, &[], true)];
        assert_eq!(count_passing_rows(&rows), (2, 3));
    }

    #[::core::prelude::v1::test]
    fn current_column_tracks_board_inputs() {
        let r = row(0, &[("a", 1), ("b", 0)], false);
        let mut board = BTreeMap::new();
        board.insert("a".to_string(), LogicVec::from_u64(1, 1));
        assert!(!row_matches_inputs(&r, &board));
        board.insert("b".to_string(), LogicVec::from_u64(0, 1));
        assert!(row_matches_inputs(&r, &board));
    }

    #[::core::prelude::v1::test]
    fn port_labels_read_in_sentence_case() {
        assert_eq!(sentence("HATCH SHUT"), "Hatch shut");
        assert_eq!(sentence("KEY 1"), "Key 1");
        assert_eq!(sentence("a"), "a");
    }
}
