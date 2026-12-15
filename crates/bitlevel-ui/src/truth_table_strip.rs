//! Interactive Bottom Live Visual Truth Table Strip ("Anodized Silicon Bench"):
//!
//! Renders a sleek, tactile glowing-LED matrix anchored cleanly at the bottom of the
//! schematic board (`~88–104px` tall, recessed matte bench `#111316`, zero prose walls).
//!
//! - Crisp monospace row labels on the left: each input port (`a`, `b`, `sel`...),
//!   **`Desired`**, and **`Live`** (the player's actual evaluated output).
//! - Clickable vertical columns for each test vector (up to 16 visible at once,
//!   horizontally scrollable if wider):
//!   - 1-bit signals render as glowing circular hardware **LED pips**
//!     (`1` = Phosphor Lime-Mint `#3EE67B`, `0` = recessed dark glass lens,
//!     `X` = Vermilion `#F25C54`, `Z` = Quartz Ice `#7EB8DA`).
//!   - Multi-bit values render as crisp tabular hex pills (`0x0F`, `0xA5`).
//!   - The `Live` row wraps each cell in an emerald match ring or a vermilion/amber
//!     mismatch halo so players diagnose failing cases at a glance.
//! - Clicking ANY column injects those exact inputs onto the live board via
//!   `controller.apply_truth_table_row(col_idx)` and highlights the column in Signal Amber.
//! - Right edge shows a compact `N/M` pass counter pill (`3/4` amber → `4/4 ✓` emerald)
//!   that triggers verification on click when all rows match.

use crate::app::BitLevelApp;
use crate::controller::TruthTableRowEval;
use crate::theme;
use bitlevel_core::{LogicBit, LogicVec};
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;

/// Maximum number of truth-table columns rendered in the strip (keeps layout snappy).
const MAX_RENDERED_COLUMNS: usize = 64;
/// Standard row height (`px`) shared by the label gutter and every test column.
const ROW_H: f32 = 17.0;
/// Diameter (`px`) of 1-bit tactile LED jewel pips.
const LED_SIZE: f32 = 11.0;

// ---------------------------------------------------------------------------
// Pure Classification & Formatting Helpers (Unit Tested)
// ---------------------------------------------------------------------------

/// Visual state of a single 1-bit LED pip in the Truth Table Strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LedPipState {
    High,
    Low,
    Unknown,
    HighZ,
    Missing,
}

/// Classify an optional 1-bit (or multi-bit summary) [`LogicVec`] into a [`LedPipState`].
pub(crate) fn classify_pip(val: Option<&LogicVec>) -> LedPipState {
    let Some(vec) = val else {
        return LedPipState::Missing;
    };
    if vec.width() == 1 {
        match vec.get(0) {
            LogicBit::One => LedPipState::High,
            LogicBit::Zero => LedPipState::Low,
            LogicBit::X => LedPipState::Unknown,
            LogicBit::Z => LedPipState::HighZ,
        }
    } else if vec.has_unknown() {
        LedPipState::Unknown
    } else if vec.has_high_z() {
        LedPipState::HighZ
    } else if vec.to_u128() == Some(0) {
        LedPipState::Low
    } else {
        LedPipState::High
    }
}

/// Format a multi-bit [`LogicVec`] as a compact tabular hex pill (`0x0F`, `0xA5`, `0xXX`).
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

// ---------------------------------------------------------------------------
// Tactile Signal Cell Builders
// ---------------------------------------------------------------------------

/// Render a 1-bit glowing LED jewel pip.
fn render_led_pip(state: LedPipState) -> Div {
    match state {
        LedPipState::High => div()
            .relative()
            .size(px(LED_SIZE))
            .flex_shrink_0()
            .rounded_full()
            .bg(rgb(theme::SIG_HIGH))
            .border_1()
            .border_color(theme::rgba_hex(theme::SIG_HIGH_CORE, 0.80))
            // Specular glass highlight dot at top-left
            .child(
                div()
                    .absolute()
                    .top(px(1.5))
                    .left(px(2.0))
                    .size(px(3.0))
                    .rounded_full()
                    .bg(theme::rgba_hex(theme::SIG_HIGH_CORE, 0.85)),
            ),
        LedPipState::Low => div()
            .size(px(LED_SIZE))
            .flex_shrink_0()
            .rounded_full()
            .bg(rgb(0x191C22))
            .border_1()
            .border_color(rgb(theme::BORDER_RIM))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .size(px(3.0))
                    .rounded_full()
                    .bg(rgb(0x2B303B)),
            ),
        LedPipState::Unknown => div()
            .size(px(LED_SIZE))
            .flex_shrink_0()
            .rounded_full()
            .bg(theme::rgba_hex(theme::SIG_X, 0.28))
            .border_1()
            .border_color(rgb(theme::SIG_X))
            .flex()
            .items_center()
            .justify_center()
            .font_family("Menlo")
            .text_size(px(7.5))
            .font_weight(FontWeight::BOLD)
            .text_color(rgb(theme::SIG_X))
            .child("X"),
        LedPipState::HighZ => div()
            .size(px(LED_SIZE))
            .flex_shrink_0()
            .rounded_full()
            .bg(theme::rgba_hex(theme::SIG_Z, 0.22))
            .border_1()
            .border_color(rgb(theme::SIG_Z))
            .flex()
            .items_center()
            .justify_center()
            .font_family("Menlo")
            .text_size(px(7.5))
            .font_weight(FontWeight::BOLD)
            .text_color(rgb(theme::SIG_Z))
            .child("Z"),
        LedPipState::Missing => div()
            .size(px(LED_SIZE))
            .flex_shrink_0()
            .rounded_full()
            .bg(rgb(theme::BG_VOID))
            .border_1()
            .border_color(rgb(theme::BORDER_SUBTLE)),
    }
}

/// Render a multi-bit value as a crisp tabular monospace hex pill.
fn render_hex_pill(val: Option<&LogicVec>, match_override: Option<bool>) -> Div {
    let (label, fg_col, border_col, bg_col) = match val {
        Some(v) => {
            let txt = format_compact_hex(v);
            let default_fg = if v.has_unknown() {
                rgb(theme::SIG_X)
            } else if v.has_high_z() {
                rgb(theme::SIG_Z)
            } else if v.to_u128() == Some(0) {
                rgb(theme::TEXT_MUTED)
            } else {
                rgb(theme::ACCENT_AMBER)
            };
            match match_override {
                Some(true) => (
                    txt,
                    rgb(theme::SIG_HIGH),
                    rgb(theme::SIG_HIGH),
                    theme::rgba_hex(theme::SIG_HIGH, 0.12),
                ),
                Some(false) => (
                    txt,
                    rgb(theme::SIG_X),
                    rgb(theme::SIG_X),
                    theme::rgba_hex(theme::SIG_X, 0.15),
                ),
                None => (txt, default_fg, rgb(theme::BORDER_DEFAULT), rgb(theme::BG_VOID)),
            }
        }
        None => (
            "—".into(),
            rgb(theme::TEXT_MUTED),
            rgb(theme::BORDER_SUBTLE),
            rgb(theme::BG_VOID),
        ),
    };

    div()
        .h(px(14.0))
        .px(px(4.0))
        .rounded(px(3.0))
        .bg(bg_col)
        .border_1()
        .border_color(border_col)
        .flex()
        .items_center()
        .justify_center()
        .font_family("Menlo")
        .text_size(px(9.0))
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .text_color(fg_col)
        .child(label)
}

/// Render a single value cell (either a 1-bit LED pip or a multi-bit hex pill).
fn render_signal_value(
    val: Option<&LogicVec>,
    width_hint: usize,
    match_override: Option<bool>,
) -> Div {
    let width = val.map(|v| v.width()).unwrap_or(width_hint);
    if width <= 1 {
        let pip = render_led_pip(classify_pip(val));
        match match_override {
            Some(true) => div()
                .p(px(1.5))
                .rounded_full()
                .border_1()
                .border_color(theme::rgba_hex(theme::SIG_HIGH, 0.75))
                .bg(theme::rgba_hex(theme::SIG_HIGH, 0.10))
                .child(pip),
            Some(false) => div()
                .p(px(1.5))
                .rounded_full()
                .border_1()
                .border_color(rgb(theme::SIG_X))
                .bg(theme::rgba_hex(theme::SIG_X, 0.18))
                .child(pip),
            None => div().p(px(1.5)).child(pip),
        }
    } else {
        render_hex_pill(val, match_override)
    }
}

/// Render a row of one or more output values (handles multi-output levels like Half/Full Adder cleanly).
fn render_output_cluster(
    pairs: &[(String, Option<&LogicVec>, usize)],
    expected_pairs: Option<&[(String, LogicVec)]>,
) -> Div {
    let mut row = div()
        .h(px(ROW_H))
        .h_flex()
        .items_center()
        .justify_center()
        .gap(px(3.0));

    for (idx, (_name, val, width)) in pairs.iter().enumerate() {
        let match_override = expected_pairs.and_then(|exps| {
            let (_, exp_v) = exps.get(idx)?;
            Some(val.is_some_and(|actual_v| actual_v == exp_v))
        });
        row = row.child(render_signal_value(*val, *width, match_override));
    }
    row
}

// ---------------------------------------------------------------------------
// Public Entry Point
// ---------------------------------------------------------------------------

/// Render the bottom-center Live Visual Truth Table Strip when the active level has truth-table vectors.
pub fn render(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Option<AnyElement> {
    if app.controller.active_truth_table_vectors().is_empty() {
        return None;
    }

    let rows = app.controller.evaluate_truth_table_live();
    if rows.is_empty() {
        return None;
    }

    let (passed_count, total_count) = count_passing_rows(&rows);
    let all_pass = total_count > 0 && passed_count == total_count;
    let selected_row = app.controller.hardware_displays.truth_table_preview_row;

    // Extract canonical input port labels from the first vector
    let input_names: Vec<String> = rows[0].inputs.iter().map(|(k, _)| k.clone()).collect();
    let multi_input = input_names.len() > 3;

    // Left gutter: crisp monospace row labels aligned with every column
    let mut labels = div()
        .v_flex()
        .justify_center()
        .flex_shrink_0()
        .gap(px(2.0))
        .pr_2()
        .border_r_1()
        .border_color(rgb(theme::BORDER_SUBTLE));

    if multi_input {
        // When a level has > 3 inputs, keep strip within ~96px by grouping inputs onto one compact row
        labels = labels.child(
            div()
                .h(px(ROW_H))
                .h_flex()
                .items_center()
                .justify_end()
                .font_family("Menlo")
                .text_size(px(10.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme::TEXT_MUTED))
                .whitespace_nowrap()
                .child("Inputs"),
        );
    } else {
        for name in &input_names {
            labels = labels.child(
                div()
                    .h(px(ROW_H))
                    .h_flex()
                    .items_center()
                    .justify_end()
                    .font_family("Menlo")
                    .text_size(px(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme::TEXT_SECONDARY))
                    .whitespace_nowrap()
                    .child(name.clone()),
            );
        }
    }

    labels = labels
        .child(div().h(px(1.0)).w_full().my(px(1.0)).bg(rgb(theme::BORDER_SUBTLE)))
        .child(
            div()
                .h(px(ROW_H))
                .h_flex()
                .items_center()
                .justify_end()
                .font_family("Menlo")
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::TEXT_SECONDARY))
                .whitespace_nowrap()
                .child("Desired"),
        )
        .child(
            div()
                .h(px(ROW_H))
                .h_flex()
                .items_center()
                .justify_end()
                .font_family("Menlo")
                .text_size(px(10.0))
                .font_weight(FontWeight::BOLD)
                .text_color(if all_pass {
                    rgb(theme::SIG_HIGH)
                } else {
                    rgb(theme::ACCENT_AMBER)
                })
                .whitespace_nowrap()
                .child("Live"),
        );

    // Horizontally scrollable vector columns (up to 16 comfortably visible, scrollable if wider)
    let visible_rows = &rows[..rows.len().min(MAX_RENDERED_COLUMNS)];
    let mut cols_inner = div().h_flex().items_center().gap(px(4.0));

    for row in visible_rows {
        let idx = row.index;
        let is_sel = selected_row == Some(idx);
        let col_id: SharedString = format!("tt-strip-col-{idx}").into();

        let (col_bg, col_border) = if is_sel {
            (rgb(theme::BG_SURFACE), rgb(theme::ACCENT_AMBER))
        } else if row.matched {
            (
                theme::rgba_hex(theme::SIG_HIGH, 0.04),
                rgb(theme::BORDER_SUBTLE),
            )
        } else {
            (
                theme::rgba_hex(theme::SIG_X, 0.05),
                theme::rgba_hex(theme::SIG_X, 0.30),
            )
        };

        let mut col = div()
            .id(col_id)
            .v_flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .min_w(px(28.0))
            .gap(px(2.0))
            .px(px(5.0))
            .py(px(4.0))
            .rounded(px(5.0))
            .cursor(CursorStyle::Arrow)
            .bg(col_bg)
            .border_1()
            .border_color(col_border)
            .hover(move |s| {
                if is_sel {
                    s.bg(rgb(theme::BG_HOVER))
                } else {
                    s.bg(rgb(theme::BG_HOVER))
                        .border_color(rgb(theme::BORDER_STRONG))
                }
            })
            .active(|s| s.bg(rgb(theme::BG_ACTIVE)).border_color(rgb(theme::ACCENT_AMBER)))
            .on_click(cx.listener(move |app, _, _, cx| {
                app.controller.apply_truth_table_row(idx);
                cx.notify();
            }));

        if multi_input {
            let mut in_row = div()
                .h(px(ROW_H))
                .h_flex()
                .items_center()
                .justify_center()
                .gap(px(2.0));
            for (_name, val) in &row.inputs {
                in_row = in_row.child(render_signal_value(Some(val), val.width(), None));
            }
            col = col.child(in_row);
        } else {
            for (_name, val) in &row.inputs {
                col = col.child(
                    div()
                        .h(px(ROW_H))
                        .h_flex()
                        .items_center()
                        .justify_center()
                        .child(render_signal_value(Some(val), val.width(), None)),
                );
            }
        }

        let desired_pairs: Vec<(String, Option<&LogicVec>, usize)> = row
            .expected
            .iter()
            .map(|(n, v)| (n.clone(), Some(v), v.width()))
            .collect();
        let live_pairs: Vec<(String, Option<&LogicVec>, usize)> = row
            .expected
            .iter()
            .enumerate()
            .map(|(i, (n, exp_v))| {
                let act_v = row.actual.get(i).and_then(|(_, opt)| opt.as_ref());
                (n.clone(), act_v, exp_v.width())
            })
            .collect();

        col = col
            .child(div().h(px(1.0)).w_full().my(px(1.0)).bg(rgb(theme::BORDER_SUBTLE)))
            .child(render_output_cluster(&desired_pairs, None))
            .child(render_output_cluster(&live_pairs, Some(&row.expected)));

        cols_inner = cols_inner.child(col);
    }

    let cols_scroll = div()
        .id("tt-strip-cols-scroll")
        .max_w(px(620.0))
        .overflow_x_scroll()
        .child(cols_inner);

    // Right edge: compact `N/M` pass counter pill (`3/4` amber -> `4/4 ✓` emerald)
    let pass_pill = if all_pass {
        div()
            .id("tt-strip-pass-pill")
            .v_flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .gap(px(2.0))
            .px_2p5()
            .py_1p5()
            .rounded_sm()
            .cursor(CursorStyle::Arrow)
            .bg(rgb(theme::SIG_HIGH))
            .border_1()
            .border_color(theme::rgba_hex(theme::SIG_HIGH_CORE, 0.7))
            .hover(|s| s.opacity(0.92))
            .active(|s| s.opacity(0.82))
            .on_click(cx.listener(|app, _, window, cx| {
                app.run_verify(window, cx);
            }))
            .child(
                div()
                    .font_family("Menlo")
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(theme::TEXT_INVERSE))
                    .whitespace_nowrap()
                    .child(format!("{passed_count}/{total_count} ✓")),
            )
            .child(
                div()
                    .text_size(px(9.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::TEXT_INVERSE))
                    .whitespace_nowrap()
                    .child("Verify"),
            )
    } else {
        div()
            .id("tt-strip-pass-pill")
            .v_flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .gap(px(2.0))
            .px_2p5()
            .py_1p5()
            .rounded_sm()
            .bg(rgb(theme::BG_VOID))
            .border_1()
            .border_color(rgb(theme::ACCENT_AMBER))
            .child(
                div()
                    .font_family("Menlo")
                    .text_xs()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(theme::ACCENT_AMBER))
                    .whitespace_nowrap()
                    .child(format!("{passed_count}/{total_count}")),
            )
            .child(
                div()
                    .text_size(px(9.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme::TEXT_MUTED))
                    .whitespace_nowrap()
                    .child("PASS"),
            )
    };

    let strip = div()
        .id("truth-table-strip-shell")
        .h_flex()
        .items_center()
        .gap_2p5()
        .min_h(px(86.0))
        .max_h(px(108.0))
        .px_3()
        .py(px(6.0))
        .rounded_md()
        .bg(theme::rgba_hex(theme::BG_RECESSED, 0.96))
        .border_1()
        .border_color(if all_pass {
            rgb(theme::SIG_HIGH)
        } else {
            rgb(theme::BORDER_RIM)
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(labels)
        .child(cols_scroll)
        .child(
            div()
                .pl_2()
                .border_l_1()
                .border_color(rgb(theme::BORDER_SUBTLE))
                .child(pass_pill),
        );

    Some(strip.into_any_element())
}

// ---------------------------------------------------------------------------
// Unit Tests (`use gpui_kit::*;` shadows `#[test]`, use full attribute path)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn truth_table_pip_classification_all_four_states_and_missing() {
        assert_eq!(classify_pip(None), LedPipState::Missing);
        assert_eq!(
            classify_pip(Some(&LogicVec::from_bit(LogicBit::One))),
            LedPipState::High
        );
        assert_eq!(
            classify_pip(Some(&LogicVec::from_bit(LogicBit::Zero))),
            LedPipState::Low
        );
        assert_eq!(
            classify_pip(Some(&LogicVec::from_bit(LogicBit::X))),
            LedPipState::Unknown
        );
        assert_eq!(
            classify_pip(Some(&LogicVec::from_bit(LogicBit::Z))),
            LedPipState::HighZ
        );
        // Multi-bit buses classify cleanly as Low (0), High (non-zero), Unknown, or HighZ
        assert_eq!(classify_pip(Some(&LogicVec::zeros(8))), LedPipState::Low);
        assert_eq!(
            classify_pip(Some(&LogicVec::from_u64(0xA5, 8))),
            LedPipState::High
        );
        assert_eq!(
            classify_pip(Some(&LogicVec::unknown(4))),
            LedPipState::Unknown
        );
    }

    #[::core::prelude::v1::test]
    fn truth_table_compact_hex_and_pass_counting() {
        assert_eq!(format_compact_hex(&LogicVec::from_u64(0x0F, 8)), "0x0F");
        assert_eq!(format_compact_hex(&LogicVec::from_u64(0xA5, 8)), "0xA5");
        assert_eq!(format_compact_hex(&LogicVec::from_u64(0x5, 4)), "0x5");
        assert_eq!(
            format_compact_hex(&LogicVec::from_bit(LogicBit::One)),
            "1"
        );
        assert_eq!(format_compact_hex(&LogicVec::from_bit(LogicBit::Z)), "Z");

        let rows = vec![
            TruthTableRowEval {
                index: 0,
                label: "r0".into(),
                inputs: vec![],
                expected: vec![],
                actual: vec![],
                matched: true,
            },
            TruthTableRowEval {
                index: 1,
                label: "r1".into(),
                inputs: vec![],
                expected: vec![],
                actual: vec![],
                matched: false,
            },
            TruthTableRowEval {
                index: 2,
                label: "r2".into(),
                inputs: vec![],
                expected: vec![],
                actual: vec![],
                matched: true,
            },
        ];
        assert_eq!(count_passing_rows(&rows), (2, 3));
    }
}
