//! Docked Avionics Test Panel (120px) built from rectangular backlit annunciator cells.
//!
//! - Combinational / Truth-Table missions: row headers show mission port labels (`KEY 1 (a)`),
//!   divider, `EXPECTED`, and `YOURS`. Every 1-bit cell is a 30x22 rectangular annunciator lamp
//!   (zero circles). Failing `YOURS` cells layer diagonal hazard stripes over the red lens so
//!   mismatches remain readable without color. Clicking a column injects those inputs onto the
//!   live board and frames the column in amber corner brackets.
//! - Sequential missions without a truth table: shows a rectangular per-cycle signal strip
//!   derived from `controller.waveform`, clickable to scrub to any cycle.

use crate::app::BitLevelApp;
use crate::controller::TruthTableRowEval;
use crate::materials::{self, Elevation, LampState, PlateKind};
use crate::theme;
use bitlevel_core::{LogicBit, LogicVec};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Docked height of the bottom test panel.
pub const PANEL_HEIGHT: f32 = 120.0;

/// Maximum number of truth-table columns rendered in the strip.
const MAX_RENDERED_COLUMNS: usize = 64;

/// Maximum number of sequential cycle columns rendered in the cycle-strip fallback.
const MAX_CYCLE_COLUMNS: u64 = 32;

/// Cell dimensions (`30x22`, `2px` radius, `4px` gaps) matching spec §4.5.
const CELL_W: f32 = 30.0;
const CELL_H: f32 = 22.0;

// ---------------------------------------------------------------------------
// Pure Classification & Formatting Helpers (Unit Tested)
// ---------------------------------------------------------------------------

/// Visual state of a single 1-bit annunciator cell in the test panel.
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

/// Format a multi-bit [`LogicVec`] as a compact tabular hex plate (`0x0F`, `0xA5`, `0xXX`).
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

/// Format a port header with its mission display label when present (`KEY 1 (a)` vs `a`).
pub(crate) fn format_port_header(display: &str, raw: &str) -> String {
    if display.eq_ignore_ascii_case(raw) || display.trim().is_empty() {
        raw.to_string()
    } else {
        format!("{display} ({raw})")
    }
}

// ---------------------------------------------------------------------------
// Rectangular Annunciator Cell Builders (Zero Circles)
// ---------------------------------------------------------------------------

/// Row role for choosing backlit lens hue (`Input` = amber, `Expected`/`Actual` = green).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CellRole {
    Input,
    Expected,
    Actual,
}

/// Render a 1-bit 30x22 rectangular annunciator lamp cell with optional hazard-stripe mismatch.
fn render_bit_cell(state: LedPipState, role: CellRole, match_override: Option<bool>) -> Div {
    let legend = match state {
        LedPipState::High => "1",
        LedPipState::Low => "0",
        LedPipState::Unknown => "X",
        LedPipState::HighZ => "Z",
        LedPipState::Missing => "--",
    };

    let mismatched = match_override == Some(false);
    let lamp_state = if mismatched {
        LampState::Red
    } else {
        match state {
            LedPipState::High => match role {
                CellRole::Input => LampState::Amber,
                CellRole::Expected | CellRole::Actual => LampState::Green,
            },
            LedPipState::Low | LedPipState::Missing => LampState::Off,
            LedPipState::Unknown => LampState::Red,
            LedPipState::HighZ => LampState::Ice,
        }
    };

    let base = materials::annunciator(legend, lamp_state, CELL_W, CELL_H)
        .relative()
        .overflow_hidden()
        .font_weight(FontWeight::BOLD)
        .when(
            match_override == Some(true) && state == LedPipState::Low,
            |el| el.border_color(theme::rgba_hex(theme::SIG_ONE, 0.55)),
        )
        .when(mismatched || state == LedPipState::Unknown, |el| {
            el.border_color(rgb(theme::SIG_X))
        });

    if mismatched || state == LedPipState::Unknown {
        // Layer diagonal hazard stripes over failing cells so failure is readable without color
        base.child(
            canvas(
                |_, _, _| {},
                |bounds, _, window, _| {
                    materials::paint_hazard_stripes(
                        window,
                        bounds,
                        theme::rgba_hex(theme::SIG_X, 0.45),
                    );
                },
            )
            .absolute()
            .inset_0(),
        )
    } else {
        base
    }
}

/// Render a multi-bit value as a rectangular mono hex plate (`min_w 48px`, `h 22px`).
fn render_hex_plate(val: Option<&LogicVec>, match_override: Option<bool>) -> Div {
    let mismatched = match_override == Some(false);
    let (label, fg_col, border_col, bg_col) = match val {
        Some(v) => {
            let txt = format_compact_hex(v);
            let default_fg = if v.has_unknown() {
                rgb(theme::SIG_X)
            } else if v.has_high_z() {
                rgb(theme::SIG_Z)
            } else if v.to_u128() == Some(0) {
                rgb(theme::INK_3)
            } else {
                rgb(theme::SIG_BUS)
            };
            match match_override {
                Some(true) => (
                    txt,
                    rgb(theme::SIG_ONE),
                    rgb(theme::SIG_ONE),
                    theme::rgba_hex(theme::SIG_ONE, 0.14),
                ),
                Some(false) => (
                    txt,
                    rgb(theme::STEEL_950),
                    rgb(theme::SIG_X),
                    rgb(theme::LAMP_RED_TOP),
                ),
                None => (
                    txt,
                    default_fg,
                    rgb(theme::STEEL_500),
                    rgb(theme::STEEL_900),
                ),
            }
        }
        None => (
            "--".into(),
            rgb(theme::INK_3),
            rgb(theme::STEEL_500),
            rgb(theme::LAMP_OFF),
        ),
    };

    let plate = div()
        .relative()
        .overflow_hidden()
        .h(px(CELL_H))
        .min_w(px(46.0))
        .px(px(6.0))
        .rounded(px(2.0))
        .bg(bg_col)
        .border_1()
        .border_color(border_col)
        .flex()
        .items_center()
        .justify_center()
        .font_family(theme::FONT_MONO)
        .text_size(px(theme::T11))
        .font_weight(FontWeight::BOLD)
        .whitespace_nowrap()
        .text_color(fg_col)
        .child(label);

    if mismatched {
        plate.child(
            canvas(
                |_, _, _| {},
                |bounds, _, window, _| {
                    materials::paint_hazard_stripes(
                        window,
                        bounds,
                        theme::rgba_hex(theme::SIG_X, 0.40),
                    );
                },
            )
            .absolute()
            .inset_0(),
        )
    } else {
        plate
    }
}

/// Render a single value cell (either a 30x22 annunciator lamp or a wider mono hex plate).
fn render_signal_cell(
    val: Option<&LogicVec>,
    width_hint: usize,
    role: CellRole,
    match_override: Option<bool>,
) -> Div {
    let width = val.map(|v| v.width()).unwrap_or(width_hint);
    if width <= 1 {
        render_bit_cell(classify_pip(val), role, match_override)
    } else {
        render_hex_plate(val, match_override)
    }
}

/// Render a cluster of output cells for `EXPECTED` or `YOURS`.
fn render_output_cluster(
    pairs: &[(String, Option<&LogicVec>, usize)],
    role: CellRole,
    expected_pairs: Option<&[(String, LogicVec)]>,
) -> Div {
    let mut row = div()
        .h(px(CELL_H))
        .h_flex()
        .items_center()
        .justify_center()
        .gap(px(4.0));

    for (idx, (_name, val, width)) in pairs.iter().enumerate() {
        let match_override = expected_pairs.and_then(|exps| {
            let (_, exp_v) = exps.get(idx)?;
            Some(val.is_some_and(|actual_v| actual_v == exp_v))
        });
        row = row.child(render_signal_cell(*val, *width, role, match_override));
    }
    row
}

/// Paint four amber L-brackets around the active previewed truth-table column.
fn render_amber_brackets() -> AnyElement {
    canvas(
        |_, _, _| {},
        |bounds, _, window, _| {
            let x0 = bounds.origin.x.as_f32() + 1.0;
            let y0 = bounds.origin.y.as_f32() + 1.0;
            let x1 = bounds.origin.x.as_f32() + bounds.size.width.as_f32() - 1.0;
            let y1 = bounds.origin.y.as_f32() + bounds.size.height.as_f32() - 1.0;
            let arm = 7.0;
            let col = rgb(theme::AMBER);

            let mut p = PathBuilder::stroke(px(1.8));
            // Top-left
            p.move_to(point(px(x0), px(y0 + arm)));
            p.line_to(point(px(x0), px(y0)));
            p.line_to(point(px(x0 + arm), px(y0)));
            // Top-right
            p.move_to(point(px(x1 - arm), px(y0)));
            p.line_to(point(px(x1), px(y0)));
            p.line_to(point(px(x1), px(y0 + arm)));
            // Bottom-left
            p.move_to(point(px(x0), px(y1 - arm)));
            p.line_to(point(px(x0), px(y1)));
            p.line_to(point(px(x0 + arm), px(y1)));
            // Bottom-right
            p.move_to(point(px(x1 - arm), px(y1)));
            p.line_to(point(px(x1), px(y1)));
            p.line_to(point(px(x1), px(y1 - arm)));

            if let Ok(path) = p.build() {
                window.paint_path(path, col);
            }
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

// ---------------------------------------------------------------------------
// Sequential Cycle-Strip Fallback (for levels without a truth table)
// ---------------------------------------------------------------------------

fn render_cycle_strip(app: &mut BitLevelApp, cx: &mut Context<BitLevelApp>) -> Option<AnyElement> {
    let wf = &app.controller.waveform;
    if wf.signals.is_empty() || wf.total_cycles == 0 {
        return None;
    }

    let sigs: Vec<_> = wf.signals.iter().take(3).cloned().collect();
    let total_cycles = wf.total_cycles.min(MAX_CYCLE_COLUMNS);
    let active_cycle = app.controller.scrub_cycle;

    let mut labels = div()
        .v_flex()
        .justify_center()
        .flex_shrink_0()
        .gap(px(4.0))
        .pr_3()
        .border_r_1()
        .border_color(rgb(theme::STEEL_500))
        .child(
            div()
                .h(px(16.0))
                .h_flex()
                .items_center()
                .justify_end()
                .font_family(theme::FONT_DISPLAY)
                .font_weight(FontWeight::BOLD)
                .text_size(px(theme::T11))
                .text_color(rgb(theme::INK_3))
                .child("CYCLE"),
        );

    for sig in &sigs {
        let disp = app.controller.port_display_label(&sig.name);
        let text = format_port_header(&disp, &sig.name);
        labels = labels.child(
            div()
                .h(px(CELL_H))
                .h_flex()
                .items_center()
                .justify_end()
                .font_family(theme::FONT_MONO)
                .text_size(px(theme::T13))
                .text_color(rgb(theme::INK_2))
                .whitespace_nowrap()
                .child(text),
        );
    }

    let mut cols = div().h_flex().items_center().gap(px(4.0));
    for c in 0..total_cycles {
        let is_sel = active_cycle == Some(c);
        let col_id: SharedString = format!("cycle-strip-col-{c}").into();
        let mut col = div()
            .id(col_id)
            .relative()
            .v_flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .gap(px(4.0))
            .px(px(4.0))
            .py(px(3.0))
            .rounded(px(2.0))
            .cursor(CursorStyle::Arrow)
            .bg(if is_sel {
                rgb(theme::STEEL_900)
            } else {
                rgb(theme::STEEL_800)
            })
            .hover(|s| s.bg(rgb(theme::STEEL_600)))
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
                    .h(px(16.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(theme::T11))
                    .text_color(if is_sel {
                        rgb(theme::AMBER)
                    } else {
                        rgb(theme::INK_3)
                    })
                    .child(format!("T{c}")),
            );

        for sig in &sigs {
            let val = sig.value_at(c);
            col = col.child(render_signal_cell(val, sig.width, CellRole::Actual, None));
        }
        if is_sel {
            col = col.child(render_amber_brackets());
        }
        cols = cols.child(col);
    }

    let panel = materials::panel(Elevation::Raised)
        .id("cycle-strip-panel")
        .h_flex()
        .items_center()
        .w_full()
        .h(px(PANEL_HEIGHT))
        .px_3()
        .gap_3()
        .rounded(px(0.0))
        .border_0()
        .border_t_1()
        .border_color(rgb(theme::STEEL_500))
        .bg(rgb(theme::STEEL_800))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(labels)
        .child(
            div()
                .id("cycle-strip-scroll")
                .flex_1()
                .min_w_0()
                .overflow_x_scroll()
                .child(cols),
        )
        .child(
            div()
                .v_flex()
                .items_end()
                .justify_center()
                .gap(px(4.0))
                .pl_3()
                .border_l_1()
                .border_color(rgb(theme::STEEL_500))
                .child(materials::engraved("CYCLE TRACE", theme::T11))
                .child(
                    materials::plate_button(
                        "cycle-strip-step",
                        "STEP CLK",
                        PlateKind::Secondary,
                        false,
                    )
                    .h(px(28.0))
                    .px_2p5()
                    .text_size(px(theme::T11))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.controller.step_clock();
                        cx.notify();
                    })),
                ),
        );

    Some(panel.into_any_element())
}

// ---------------------------------------------------------------------------
// Public Entry Point
// ---------------------------------------------------------------------------

/// Render the docked 120px Test Panel along the bottom of the workbench.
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

    let (passed_count, total_count) = count_passing_rows(&rows);
    let all_pass = total_count > 0 && passed_count == total_count;
    let selected_row = app.controller.hardware_displays.truth_table_preview_row;

    // Canonical input port list from the first vector
    let input_names: Vec<String> = rows[0].inputs.iter().map(|(k, _)| k.clone()).collect();
    let compact_inputs = input_names.len() > 2;

    // Left header gutter (T13 mono port headers + EXPECTED + YOURS)
    let mut labels = div()
        .v_flex()
        .justify_center()
        .flex_shrink_0()
        .gap(px(4.0))
        .pr_3()
        .border_r_1()
        .border_color(rgb(theme::STEEL_500))
        // Spacer matching the 5px column pass-lamp bar at the top of each column
        .child(div().h(px(5.0)));

    if compact_inputs {
        labels = labels.child(
            div()
                .h(px(CELL_H))
                .h_flex()
                .items_center()
                .justify_end()
                .font_family(theme::FONT_MONO)
                .text_size(px(theme::T13))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme::INK_2))
                .whitespace_nowrap()
                .child("INPUTS"),
        );
    } else {
        for name in &input_names {
            let display = app.controller.port_display_label(name);
            let label_text = format_port_header(&display, name);
            labels = labels.child(
                div()
                    .h(px(CELL_H))
                    .h_flex()
                    .items_center()
                    .justify_end()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(theme::T13))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme::INK_2))
                    .whitespace_nowrap()
                    .child(label_text),
            );
        }
    }

    labels = labels
        .child(div().h(px(1.0)).w_full().bg(rgb(theme::STEEL_500)))
        .child(
            div()
                .h(px(CELL_H))
                .h_flex()
                .items_center()
                .justify_end()
                .font_family(theme::FONT_DISPLAY)
                .text_size(px(theme::T13))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(theme::INK_2))
                .whitespace_nowrap()
                .child("EXPECTED"),
        )
        .child(
            div()
                .h(px(CELL_H))
                .h_flex()
                .items_center()
                .justify_end()
                .font_family(theme::FONT_DISPLAY)
                .text_size(px(theme::T13))
                .font_weight(FontWeight::BOLD)
                .text_color(if all_pass {
                    rgb(theme::SIG_ONE)
                } else {
                    rgb(theme::AMBER)
                })
                .whitespace_nowrap()
                .child("YOURS"),
        );

    // Horizontally scrollable vector columns
    let visible_rows = &rows[..rows.len().min(MAX_RENDERED_COLUMNS)];
    let mut cols_inner = div().h_flex().items_center().gap(px(4.0));

    for row in visible_rows {
        let idx = row.index;
        let is_sel = selected_row == Some(idx);
        let col_id: SharedString = format!("tt-strip-col-{idx}").into();

        let mut col = div()
            .id(col_id)
            .relative()
            .v_flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .gap(px(4.0))
            .px(px(5.0))
            .py(px(4.0))
            .rounded(px(2.0))
            .cursor(CursorStyle::Arrow)
            .bg(if is_sel {
                rgb(theme::STEEL_900)
            } else {
                rgb(theme::STEEL_800)
            })
            .border_1()
            .border_color(if is_sel {
                rgb(theme::AMBER)
            } else if row.matched {
                rgb(theme::STEEL_600)
            } else {
                theme::rgba_hex(theme::SIG_X, 0.45)
            })
            .hover(|s| s.bg(rgb(theme::STEEL_700)))
            .active(|s| s.bg(rgb(theme::STEEL_950)))
            .on_click(cx.listener(move |app, _, _, cx| {
                app.controller.apply_truth_table_row(idx);
                cx.notify();
            }))
            // Column header pass/fail thin rectangular lamp
            .child(
                div()
                    .w_full()
                    .h(px(5.0))
                    .rounded(px(2.0))
                    .bg(if row.matched {
                        rgb(theme::LAMP_GREEN_TOP)
                    } else {
                        rgb(theme::LAMP_RED_BOT)
                    }),
            );

        if compact_inputs {
            let mut in_row = div()
                .h(px(CELL_H))
                .h_flex()
                .items_center()
                .justify_center()
                .gap(px(4.0));
            for (_name, val) in &row.inputs {
                in_row = in_row.child(render_signal_cell(
                    Some(val),
                    val.width(),
                    CellRole::Input,
                    None,
                ));
            }
            col = col.child(in_row);
        } else {
            for (_name, val) in &row.inputs {
                col = col.child(render_signal_cell(
                    Some(val),
                    val.width(),
                    CellRole::Input,
                    None,
                ));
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
            .child(div().h(px(1.0)).w_full().bg(rgb(theme::STEEL_500)))
            .child(render_output_cluster(
                &desired_pairs,
                CellRole::Expected,
                None,
            ))
            .child(render_output_cluster(
                &live_pairs,
                CellRole::Actual,
                Some(&row.expected),
            ));

        if is_sel {
            col = col.child(render_amber_brackets());
        }

        cols_inner = cols_inner.child(col);
    }

    let cols_scroll = div()
        .id("tt-strip-cols-scroll")
        .flex_1()
        .min_w_0()
        .overflow_x_scroll()
        .child(cols_inner);

    // Right edge summary plate
    let summary_plate = div()
        .v_flex()
        .items_end()
        .justify_center()
        .flex_shrink_0()
        .gap(px(4.0))
        .pl_3()
        .border_l_1()
        .border_color(rgb(theme::STEEL_500))
        .child(
            div()
                .font_family(theme::FONT_DISPLAY)
                .font_weight(FontWeight::BOLD)
                .text_size(px(theme::T20))
                .text_color(if all_pass {
                    rgb(theme::SIG_ONE)
                } else {
                    rgb(theme::AMBER)
                })
                .whitespace_nowrap()
                .child(format!("{passed_count}/{total_count} PASS")),
        )
        .child(if all_pass {
            materials::plate_button("tt-strip-pass-pill", "SUBMIT", PlateKind::Primary, false)
                .h(px(28.0))
                .px_3()
                .text_size(px(theme::T13))
                .on_click(cx.listener(|app, _, window, cx| {
                    app.run_verify(window, cx);
                }))
                .into_any_element()
        } else {
            div()
                .font_family(theme::FONT_MONO)
                .text_size(px(theme::T11))
                .text_color(rgb(theme::INK_3))
                .whitespace_nowrap()
                .child("Click column to drive")
                .into_any_element()
        });

    let panel = materials::panel(Elevation::Raised)
        .id("truth-table-strip-shell")
        .h_flex()
        .items_center()
        .w_full()
        .min_h(px(PANEL_HEIGHT))
        .px_3()
        .py(px(6.0))
        .gap_3()
        .rounded(px(0.0))
        .border_0()
        .border_t_1()
        .border_color(if all_pass {
            rgb(theme::SIG_ONE)
        } else {
            rgb(theme::STEEL_500)
        })
        .bg(rgb(theme::STEEL_800))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(labels)
        .child(cols_scroll)
        .child(summary_plate);

    Some(panel.into_any_element())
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
        assert_eq!(format_compact_hex(&LogicVec::from_bit(LogicBit::One)), "1");
        assert_eq!(format_compact_hex(&LogicVec::from_bit(LogicBit::Z)), "Z");

        assert_eq!(format_port_header("KEY 1", "a"), "KEY 1 (a)");
        assert_eq!(format_port_header("a", "a"), "a");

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
