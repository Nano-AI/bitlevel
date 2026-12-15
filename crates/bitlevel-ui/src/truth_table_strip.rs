//! Interactive Bottom Live Visual Truth Table Strip: glowing colored LED dots for
//! `Inputs`, `Target`, and `Yours`, with clickable columns that inject that test row live onto
//! the schematic board.
//!
//! Phase 5A foundation stub — implemented in full during Phase 5B (Visual Payoffs worktree).

use crate::app::BitLevelApp;
use crate::theme;
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;

/// Render the bottom-center Live Visual Truth Table strip when the active level has truth-table vectors.
pub fn render(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Option<AnyElement> {
    let rows = app.controller.evaluate_truth_table_live();
    if rows.is_empty() || rows.len() > 16 {
        return None;
    }

    let selected_row = app.controller.hardware_displays.truth_table_preview_row;
    let all_pass = rows.iter().all(|r| r.matched);

    let mut cols = div().h_flex().items_center().gap_1p5();
    for row in rows {
        let idx = row.index;
        let is_sel = selected_row == Some(idx);
        let dot_col = if row.matched {
            rgb(theme::SIG_HIGH)
        } else {
            rgb(theme::SIG_X)
        };
        let col_id: SharedString = format!("tt-strip-col-{idx}").into();
        cols = cols.child(
            div()
                .id(col_id)
                .v_flex()
                .items_center()
                .gap_1()
                .px_1p5()
                .py_1()
                .rounded_sm()
                .cursor(CursorStyle::Arrow)
                .bg(if is_sel {
                    rgb(theme::BG_ACTIVE)
                } else {
                    rgb(theme::BG_RECESSED)
                })
                .border_1()
                .border_color(if is_sel {
                    rgb(theme::ACCENT_AMBER)
                } else {
                    rgb(theme::BORDER_SUBTLE)
                })
                .hover(|s| s.bg(rgb(theme::BG_HOVER)))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.controller.apply_truth_table_row(idx);
                    cx.notify();
                }))
                .child(div().size(px(10.0)).rounded_full().bg(dot_col))
                .child(
                    div()
                        .font_family("Menlo")
                        .text_size(px(9.0))
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(format!("#{idx}")),
                ),
        );
    }

    let strip = theme::floating_tray()
        .h_flex()
        .items_center()
        .gap_3()
        .px_3()
        .py_1p5()
        .border_color(if all_pass {
            rgb(theme::SIG_HIGH)
        } else {
            rgb(theme::BORDER_RIM)
        })
        .child(
            div()
                .font_family("Menlo")
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::TEXT_SECONDARY))
                .child("TRUTH TABLE"),
        )
        .child(cols);

    Some(strip.into_any_element())
}
