//! The mission's machine drawn ON the board as a device you wire into (Turing Complete style).
//!
//! Contract between the board (schematic_canvas.rs calls this) and the machine (this file, owned by
//! the machine agent). The canvas paint closure is `'static`, so it receives an owned snapshot.
//!
//! - `snapshot(controller)` → `None` means "no device for this mission" (board falls back to plain lamps).
//! - `world_size()` is the device's footprint in board world units; the board places it to the right of
//!   the output ports and draws the output ports as terminals on the device's left edge.
//! - `paint(screen_bounds, zoom, window)` draws the device flat (no shadows, outlines or glow) into the
//!   given screen rect; every stroke width and text size must scale with `zoom`.
//! - `is_animating()` → the canvas requests another frame while true.

use crate::controller::GameController;
use gpui_kit::*;

#[derive(Debug, Clone, Default)]
pub struct DeviceSnapshot {}

impl DeviceSnapshot {
    pub fn world_size(&self) -> (f32, f32) {
        (0.0, 0.0)
    }

    pub fn paint(&self, _screen_bounds: Bounds<Pixels>, _zoom: f32, _window: &mut Window) {}

    pub fn is_animating(&self) -> bool {
        false
    }
}

pub fn snapshot(_controller: &GameController) -> Option<DeviceSnapshot> {
    None
}
