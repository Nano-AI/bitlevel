//! Pop-out visual micro-coachmarks (1–2 sentences max per step) and on-demand `? Guide`
//! progressive hint sheet replacing the permanent 340px lesson markdown wall.
//!
//! Phase 5A foundation stub — implemented in full during Phase 5B (Overlays & Map worktree).

use crate::app::{BitLevelApp, PopoutPanel};
use crate::lesson_panel;
use crate::theme;
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;

/// Render the compact floating `? Guide` pop-out overlay when `active_popout == Some(PopoutPanel::Guide)`.
pub fn render_popout(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    div()
        .absolute()
        .top(px(12.0))
        .left(px(12.0))
        .w(px(360.0))
        .max_h(px(580.0))
        .v_flex()
        .rounded_lg()
        .overflow_hidden()
        .bg(rgb(theme::BG_CHROME))
        .border_1()
        .border_color(rgb(theme::BORDER_RIM))
        .child(lesson_panel::render(app, window, cx))
        .into_any_element()
}

/// Optional 1-line floating visual micro-coachmark shown on entry levels when no pop-out is open.
pub fn render_micro_card(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Option<AnyElement> {
    if app.active_popout.is_some() || app.coachmark_dismissed {
        return None;
    }
    let spec = app.controller.active_level()?;
    if spec.id.0 != "1.01" && spec.id.0 != "1.02" {
        return None;
    }

    Some(
        theme::floating_tray()
            .absolute()
            .top(px(12.0))
            .left(px(12.0))
            .max_w(px(310.0))
            .h_flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px_3()
            .py_2()
            .child(
                div()
                    .v_flex()
                    .gap_0p5()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::ACCENT_AMBER))
                            .child(spec.title.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child(spec.subtitle.clone()),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_1()
                    .child(theme::top_bar_btn("coach-open-guide", "Guide", false).on_click(
                        cx.listener(|app, _, _, cx| {
                            app.active_popout = Some(PopoutPanel::Guide);
                            cx.notify();
                        }),
                    ))
                    .child(theme::icon_toggle_btn("coach-dismiss", "×", false).on_click(
                        cx.listener(|app, _, _, cx| {
                            app.coachmark_dismissed = true;
                            cx.notify();
                        }),
                    )),
            )
            .into_any_element(),
    )
}
