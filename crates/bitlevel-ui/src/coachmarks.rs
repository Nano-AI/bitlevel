//! Entry points app.rs and the top bar already call, routed to the guided teaching layer in
//! `guide_steps.rs`:
//! - `render_brief_sheet`: the BRIEF button / `?` reopens the mission's concept card.
//! - `render_popout`: the guide pop-out shows the full step list with progress.

use crate::app::BitLevelApp;
use crate::guide_steps;
use gpui_kit::*;

/// Concept card, reopened over the bench while `app.brief_open` is set.
pub fn render_brief_sheet(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Option<AnyElement> {
    app.brief_open
        .then(|| guide_steps::render_concept(app, window, cx))
}

/// Compact list of every step in the mission, current one highlighted.
pub fn render_popout(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    guide_steps::render_step_list(app, cx)
}
