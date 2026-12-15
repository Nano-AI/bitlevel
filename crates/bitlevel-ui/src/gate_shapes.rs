//! True vector ANSI hardware gate silhouettes (`PathBuilder`), tactile I/O switches/lamps,
//! Pin-1 notched DIP IC packages, mini dock icons, animated signal flow pulses, and inline
//! multi-bit bus value capsules.
//!
//! Phase 5A foundation stub — implemented in full during Phase 5B (Canvas & Vector Hardware worktree).

use crate::theme;
use bitlevel_core::{CellKind, SchematicNodeKind};
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;

/// Visual state flags passed to vector hardware painters.
#[derive(Debug, Clone, Copy)]
pub struct HardwareNodeStyle {
    pub zoom: f32,
    pub selected: bool,
    pub hovered: bool,
    pub live_color_hex: u32,
    pub live_is_high: bool,
}

/// Paint a scaled vector ANSI gate or hardware component silhouette inside `bounds`.
///
/// Phase 5B replaces the fallback rectangle with exact curved `PathBuilder` silhouettes for
/// `AND`, `NAND`, `OR`, `NOR`, `XOR`, `XNOR`, `NOT`, `MUX`, tactile rocker switches, 3-layer
/// dome LEDs, crystal oscillators, and DIP ICs with gull-wing pins & Pin-1 notches.
pub fn paint_hardware_node_body(
    kind: &SchematicNodeKind,
    bounds: Bounds<Pixels>,
    style: HardwareNodeStyle,
    window: &mut Window,
) {
    let bg = if style.hovered {
        rgb(theme::BG_HOVER)
    } else {
        rgb(theme::BG_CERAMIC)
    };
    let border = if style.selected {
        rgb(theme::ACCENT_AMBER)
    } else if style.live_is_high {
        rgb(style.live_color_hex)
    } else {
        rgb(theme::BORDER_RIM)
    };
    let radius = match kind {
        SchematicNodeKind::Primitive(CellKind::Not | CellKind::Nand | CellKind::And) => {
            px(8.0 * style.zoom.clamp(0.6, 1.4))
        }
        _ => px(5.0 * style.zoom.clamp(0.6, 1.4)),
    };

    window.paint_quad(quad(
        bounds,
        radius,
        bg,
        px(1.4),
        border,
        BorderStyle::Solid,
    ));
}

/// Render a miniature vector gate icon element for the progressive bottom/side Component Dock.
pub fn dock_gate_icon(kind: &SchematicNodeKind, accent_hex: u32) -> AnyElement {
    let glyph = short_dock_glyph(kind);
    div()
        .h_flex()
        .items_center()
        .justify_center()
        .w(px(32.0))
        .h(px(20.0))
        .rounded_sm()
        .bg(rgb(theme::BG_CERAMIC))
        .border_1()
        .border_color(rgb(accent_hex))
        .font_family("Menlo")
        .text_size(px(9.5))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(theme::TEXT_PRIMARY))
        .child(glyph)
        .into_any_element()
}

/// Paint animated signal-energy pulses traveling along an active wire polyline (`from -> to`).
pub fn paint_wire_energy_pulses(
    points: &[Point<Pixels>],
    phase: f32,
    is_bus: bool,
    zoom: f32,
    window: &mut Window,
) {
    if points.len() < 2 {
        return;
    }
    let pulse_col = if is_bus {
        rgb(theme::ACCENT_AMBER)
    } else {
        rgb(theme::SIG_HIGH_CORE)
    };
    let r = (2.6 * zoom.clamp(0.7, 1.4)).max(1.5);
    let t = phase.fract();
    // Place one subtle pulse bead along the first segment in the stub implementation
    let a = points[0];
    let b = points[1];
    let px_x = a.x.as_f32() + (b.x.as_f32() - a.x.as_f32()) * t;
    let px_y = a.y.as_f32() + (b.y.as_f32() - a.y.as_f32()) * t;
    window.paint_quad(quad(
        Bounds::new(point(px(px_x - r), px(px_y - r)), size(px(r * 2.0), px(r * 2.0))),
        px(r),
        pulse_col,
        px(0.0),
        transparent_black(),
        BorderStyle::Solid,
    ));
}

/// Short human-readable label for dock tiles and ghost previews.
pub fn short_dock_glyph(kind: &SchematicNodeKind) -> &'static str {
    match kind {
        SchematicNodeKind::InputPort { .. } => "IN",
        SchematicNodeKind::OutputPort { .. } => "OUT",
        SchematicNodeKind::InOutPort { .. } => "IO",
        SchematicNodeKind::ClockSource { .. } => "CLK",
        SchematicNodeKind::Probe { .. } => "PRB",
        SchematicNodeKind::CustomComponent(_) => "IC",
        SchematicNodeKind::Primitive(ck) => match ck {
            CellKind::Nand => "NAND",
            CellKind::Not => "NOT",
            CellKind::And => "AND",
            CellKind::Or => "OR",
            CellKind::Nor => "NOR",
            CellKind::Xor => "XOR",
            CellKind::Xnor => "XNOR",
            CellKind::Mux { .. } => "MUX",
            CellKind::Dff { .. } => "DFF",
            CellKind::Dlatch => "LTCH",
            CellKind::Add => "ADD",
            CellKind::Sub => "SUB",
            CellKind::Sram { .. } => "SRAM",
            CellKind::Const(_) => "1/0",
            _ => "GATE",
        },
    }
}
