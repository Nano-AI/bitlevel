//! Right-docked Hardware Inspector: live Truth Table / Ports, Diagnostics, Verification Results,
//! Medal Breakdown, `BL-16` Register/Stack Inspector, and `BitPIO` FIFO/OSR/ISR telemetry.
//!
//! Phase 3B UI module contract: keep `pub fn render(app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>) -> AnyElement`.

use crate::app::BitLevelApp;
use crate::theme;
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;

/// Render the right-docked Hardware Inspector, Diagnostics, and Verification Results panel.
pub fn render(
    app: &mut BitLevelApp,
    _window: &mut Window,
    _cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let m = &app.controller.cell_metrics;
    let diag_count = app.controller.diagnostics.len();
    let verify_summary = match &app.controller.last_verification {
        Some(rep) if rep.passed => format!("PASS ({}/{})", rep.passed_tests, rep.total_tests),
        Some(rep) => format!("FAIL ({}/{})", rep.passed_tests, rep.total_tests),
        None => "Not verified yet".into(),
    };

    div()
        .v_flex()
        .size_full()
        .bg(rgb(theme::BG_PANEL))
        .border_l_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .child(theme::section_header("INSPECTOR & VERIFICATION"))
        .child(
            div()
                .v_flex()
                .gap_2()
                .p_3()
                .child(
                    theme::card()
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::TEXT_SECONDARY))
                                .child("Verification"),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(verify_summary),
                        ),
                )
                .child(
                    theme::card()
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(theme::TEXT_SECONDARY))
                                .child("Area & Timing"),
                        )
                        .child(div().text_xs().child(format!(
                            "Gates: {} • Cells: {} ({:.1}% of 32K) • Delay: {}",
                            m.gate_count,
                            m.standard_cells,
                            m.budget_percent(),
                            m.propagation_delay
                        )))
                        .child(div().text_xs().text_color(rgb(theme::TEXT_MUTED)).child(
                            format!("Diagnostics: {diag_count}"),
                        )),
                ),
        )
        .into_any_element()
}
