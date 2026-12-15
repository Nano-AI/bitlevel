//! Plain-language mission objectives: what the player is trying to make happen, and why,
//! in words a non-engineer understands. Shown in the top bar and at the top of the concept card;
//! the technical goal (`MissionBrief::goal`) stays available as the precise spec.

use bitlevel_core::LevelId;

/// One plain sentence (≤ 28 words): "Make … so that …". `None` falls back to the technical goal.
pub fn objective(id: &LevelId) -> Option<&'static str> {
    Some(match id.0.as_str() {
        "1.02" => "Make a warning light that turns on whenever the cargo hatch is open, so nobody launches with it open.",
        _ => return None,
    })
}
