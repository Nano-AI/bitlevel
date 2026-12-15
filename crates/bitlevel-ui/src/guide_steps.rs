//! Guided mission steps: concept card + one-step-at-a-time card anchored on the board.
//!
//! Integration contract (owned by app.rs, do not move): `render` is called once per frame and its
//! element is added as an absolutely-positioned child of the board area (above the canvas).

use crate::app::BitLevelApp;
use gpui_kit::*;

/// Returns the guided-step overlay for the current mission, or `None` when there is nothing to show.
pub fn render(
    _app: &mut BitLevelApp,
    _window: &mut Window,
    _cx: &mut Context<BitLevelApp>,
) -> Option<AnyElement> {
    None
}
