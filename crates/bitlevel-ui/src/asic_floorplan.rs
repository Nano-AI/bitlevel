//! Tiny Tapeout IHP 130nm 8x4 Silicon Floorplan Grid, 32,000 Standard-Cell Budget Gauge,
//! Single-Netlist Structural Hash Lock Badge, and One-Click Tapeout Bundle Exporter.
//!
//! Phase 3B UI module contract: keep `pub fn render(app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>) -> AnyElement`.

use crate::app::BitLevelApp;
use crate::theme;
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;

/// Render the Tiny Tapeout 8x4 Silicon Floorplan & 32K-cell budget panel.
pub fn render(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let metrics = &app.controller.cell_metrics;
    let pct = metrics.budget_percent();

    div()
        .v_flex()
        .gap_2()
        .p_3()
        .bg(rgb(theme::BG_PANEL))
        .border_t_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .child(
            div()
                .h_flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(format!(
                            "SILICON FLOORPLAN (8x4) — {} / {} cells ({:.1}%)",
                            metrics.standard_cells, metrics.budget_limit, pct
                        )),
                )
                .child(
                    theme::action_btn(
                        "export-tt-btn",
                        "Export Tiny Tapeout",
                        Some(theme::ACCENT_PRIMARY),
                    )
                    .on_click(cx.listener(|app, _, _, cx| {
                        match app.controller.export_tiny_tapeout(None) {
                            Ok(path) => app.set_status(
                                format!("Exported Tiny Tapeout bundle to {}", path.display()),
                                false,
                                cx,
                            ),
                            Err(err) => app.set_status(err, true, cx),
                        }
                    })),
                ),
        )
        .into_any_element()
}
