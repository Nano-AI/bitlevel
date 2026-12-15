//! Machine bay: the live contraption for the active mission (Phase 6 missions slot).
//!
//! Contract stub: [`render_bay`] returns `None`, so the bay stays unmounted. The missions
//! worktree draws the 26-machine catalog here and mounts it through the same slot.

use crate::app::BitLevelApp;
use gpui_kit::*;

/// Width of the machine bay column.
pub const BAY_W: f32 = 300.0;

/// Render the machine bay, or `None` when the mission has no machine yet.
pub fn render_bay(
    _app: &mut BitLevelApp,
    _window: &mut Window,
    _cx: &mut Context<BitLevelApp>,
) -> Option<AnyElement> {
    None
}
