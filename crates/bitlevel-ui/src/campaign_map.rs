//! Pop-out single-tier Constellation / Node-Path Campaign Map modal (`Esc` to close),
//! replacing the full-screen 86-card vertical Tech Tree wall.
//!
//! Phase 5A foundation stub — implemented in full during Phase 5B (Overlays & Map worktree).

use crate::app::BitLevelApp;
use crate::tech_tree;
use crate::theme;
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;

/// Render the pop-out Campaign Map modal backdrop and single-tier node-path surface.
pub fn render(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    div()
        .id("campaign-map-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .p_6()
        .bg(rgba(theme::MODAL_SCRIM_RGBA))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|app, _, _, cx| {
                app.active_popout = None;
                cx.notify();
            }),
        )
        .child(
            div()
                .id("campaign-map-modal")
                .v_flex()
                .w_full()
                .max_w(px(1140.0))
                .h_full()
                .max_h(px(740.0))
                .rounded_lg()
                .overflow_hidden()
                .bg(rgb(theme::BG_CHROME))
                .border_1()
                .border_color(rgb(theme::BORDER_RIM))
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(
                    theme::section_header("Campaign map").child(
                        theme::icon_toggle_btn("map-close-btn", "×", false).on_click(cx.listener(
                            |app, _, _, cx| {
                                app.active_popout = None;
                                cx.notify();
                            },
                        )),
                    ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .child(tech_tree::render(app, window, cx)),
                ),
        )
        .into_any_element()
}
