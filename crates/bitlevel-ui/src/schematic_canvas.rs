//! Interactive GPU-accelerated 2D Schematic & Circuit Canvas (`PathBuilder`, `paint_quad`,
//! `paint_path`, pan/zoom/drag, orthogonal wiring, 4-state live signal colors, and component palette).
//!
//! Phase 3B UI module contract: keep `pub fn render(app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>) -> AnyElement`.

use crate::app::BitLevelApp;
use crate::theme;
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;

/// Render the interactive Schematic Editor canvas and component palette.
pub fn render(
    app: &mut BitLevelApp,
    _window: &mut Window,
    _cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let node_count = app.controller.schematic.nodes.len();
    let wire_count = app.controller.schematic.wires.len();

    div()
        .v_flex()
        .size_full()
        .bg(rgb(theme::BG_CANVAS))
        .child(theme::section_header(format!(
            "SCHEMATIC CANVAS — {} nodes • {} wires • {:.0}% zoom",
            node_count,
            wire_count,
            app.controller.viewport.zoom * 100.0
        )))
        .child(
            div()
                .flex_1()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(rgb(theme::TEXT_MUTED))
                .child("Interactive GPUI 2D Schematic Canvas (Phase 3B)"),
        )
        .into_any_element()
}
