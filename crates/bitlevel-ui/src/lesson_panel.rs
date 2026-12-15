//! Interactive Concept Lesson drawer, 4-tier progressive Hint Ladder, and Fast-Track trial briefing.
//!
//! Phase 3B UI module contract: keep `pub fn render(app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>) -> AnyElement`.

use crate::app::BitLevelApp;
use crate::theme;
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;

/// Render the left-docked Concept Lesson & 4-tier progressive Hints panel.
pub fn render(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let (title, summary, total_hints) = app
        .controller
        .active_level()
        .map(|l| (l.title.clone(), l.summary.clone(), l.hints.len()))
        .unwrap_or_else(|| ("Sandbox".into(), "Open-ended digital hardware playground.".into(), 0));
    let revealed = app.controller.revealed_hints;

    div()
        .v_flex()
        .size_full()
        .bg(rgb(theme::BG_PANEL))
        .border_r_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .child(theme::section_header("LESSON & HINTS"))
        .child(
            div()
                .v_flex()
                .gap_3()
                .p_3()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme::TEXT_PRIMARY))
                        .child(title),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(summary),
                )
                .child(
                    theme::action_btn(
                        "reveal-hint-btn",
                        format!("Reveal Hint ({revealed}/{total_hints})"),
                        None,
                    )
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.controller.reveal_next_hint();
                        cx.notify();
                    })),
                ),
        )
        .into_any_element()
}
