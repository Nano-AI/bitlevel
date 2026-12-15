//! Full-bleed GPU-accelerated 2D Schematic & Circuit Canvas ("Anodized Silicon Bench").
//!
//! Features:
//! - 85%+ full-bleed matte graphite PCB (`#16181B`) with dual-scale dot & crosshair fiducial grid
//! - Progressive floating Vector Component Dock (`unlocked_dock_kinds()`) with real drag-and-drop
//!   onto the board (snapping translucent vector ghost + quick-click placement fallback)
//! - True vector ANSI logic gates, tactile switches/dome LEDs, Pin-1 DIP ICs (`gate_shapes.rs`)
//! - Animated signal-energy pulses along active wires + live inline multi-bit bus readout pills
//! - Smooth macOS trackpad pan (`ScrollDelta::Pixels`), Cmd/Ctrl exponential zoom, mouse-wheel
//!   clamped zoom (`ScrollDelta::Lines`), native trackpad `on_pinch`, middle-mouse & Space+drag pan
//! - Dual wiring (drag-to-wire AND click-to-wire), wire hit-testing & right/double-click delete
//! - Single-snapshot drag undo (`begin_drag_snapshot` + `move_node_live`), `Shift+drag` box
//!   selection + multi-node move & delete, focus tracking, and `on_mouse_up_out` safety.

use crate::app::{BitLevelApp, DockDragState};
use crate::controller::default_geometry_for_kind;
use crate::gate_shapes::{
    self, HardwareNodeStyle, VectorPinStub,
};
use crate::theme;
use bitlevel_core::{
    CellKind, ComponentRef, LogicBit, LogicVec, NodeId, PinId, PortDir, SchematicGraph,
    SchematicNode, SchematicNodeKind, Vec2, Viewport, Wire, WireId,
};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::Duration;

// ---------------------------------------------------------------------------
// Canvas Geometry & Interaction Constants
// ---------------------------------------------------------------------------

const MIN_ZOOM: f32 = 0.35;
const MAX_ZOOM: f32 = 2.75;
const PIN_HIT_RADIUS_PX: f32 = 15.0;
const WIRE_HIT_THRESHOLD_PX: f32 = 8.0;
const GRID_SIZE: f32 = 16.0;
const DRAG_THRESHOLD_PX: f32 = 4.0;
const WIRE_DRAG_THRESHOLD_PX: f32 = 6.0;

// ---------------------------------------------------------------------------
// Transient Per-Window Interactive Canvas State (stored via window.use_keyed_state)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum DragMode {
    None,
    DraggingNodes {
        /// `(node_id, world_grab_offset)` for every node moving together in this drag.
        nodes: Vec<(NodeId, Vec2)>,
        primary_node: NodeId,
        start_screen: Point<Pixels>,
        moved: bool,
    },
    Wiring {
        from: PinId,
        start_screen: Point<Pixels>,
        dragged: bool,
    },
    Panning {
        button: MouseButton,
        start_screen: Point<Pixels>,
        start_pan: Vec2,
    },
    BoxSelecting {
        start_world: Vec2,
        current_world: Vec2,
    },
}

struct SchematicUiState {
    drag_mode: DragMode,
    mouse_screen: Option<Point<Pixels>>,
    canvas_bounds: Rc<Cell<Bounds<Pixels>>>,
    dock_bounds: Rc<Cell<Bounds<Pixels>>>,
    canvas_focus: FocusHandle,
    hovered_pin: Option<PinId>,
    hovered_node: Option<NodeId>,
    hovered_wire: Option<WireId>,
    selected_nodes: BTreeSet<NodeId>,
    selected_wire: Option<WireId>,
    space_held: bool,
    show_ic_popover: bool,
    placement_seq: u32,
    sim_task_gen: u64,
}

impl SchematicUiState {
    fn new(focus_handle: FocusHandle) -> Self {
        Self {
            drag_mode: DragMode::None,
            mouse_screen: None,
            canvas_bounds: Rc::new(Cell::new(Bounds::new(
                point(px(0.0), px(0.0)),
                size(px(1000.0), px(640.0)),
            ))),
            dock_bounds: Rc::new(Cell::new(Bounds::new(
                point(px(0.0), px(0.0)),
                size(px(0.0), px(0.0)),
            ))),
            canvas_focus: focus_handle,
            hovered_pin: None,
            hovered_node: None,
            hovered_wire: None,
            selected_nodes: BTreeSet::new(),
            selected_wire: None,
            space_held: false,
            show_ic_popover: false,
            placement_seq: 0,
            sim_task_gen: 0,
        }
    }
}

// ---------------------------------------------------------------------------
// Pure Coordinate, Zoom/Pan, Routing, Hit-Testing & Selection Math (Unit Tested)
// ---------------------------------------------------------------------------

/// Convert world coordinates to window-space screen coordinates.
pub(crate) fn world_to_screen(
    world: Vec2,
    viewport: Viewport,
    origin: Point<Pixels>,
) -> Point<Pixels> {
    point(
        px(origin.x.as_f32() + viewport.pan.x + world.x * viewport.zoom),
        px(origin.y.as_f32() + viewport.pan.y + world.y * viewport.zoom),
    )
}

/// Convert window-space screen coordinates to schematic world coordinates.
pub(crate) fn screen_to_world(
    screen: Point<Pixels>,
    viewport: Viewport,
    origin: Point<Pixels>,
) -> Vec2 {
    let z = viewport.zoom.max(0.05);
    Vec2::new(
        (screen.x.as_f32() - origin.x.as_f32() - viewport.pan.x) / z,
        (screen.y.as_f32() - origin.y.as_f32() - viewport.pan.y) / z,
    )
}

/// Zoom the viewport smoothly around a cursor anchor point in screen coordinates.
pub(crate) fn zoom_around_cursor(
    viewport: Viewport,
    cursor: Point<Pixels>,
    origin: Point<Pixels>,
    factor: f32,
) -> Viewport {
    let world_before = screen_to_world(cursor, viewport, origin);
    let new_zoom = (viewport.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
    Viewport {
        zoom: new_zoom,
        pan: Vec2::new(
            cursor.x.as_f32() - origin.x.as_f32() - world_before.x * new_zoom,
            cursor.y.as_f32() - origin.y.as_f32() - world_before.y * new_zoom,
        ),
    }
}

/// Apply trackpad pan vs Cmd/Ctrl logarithmic zoom vs mouse-wheel discrete zoom cleanly.
///
/// - `ScrollDelta::Pixels(p)` without Ctrl/Cmd: smooth two-finger trackpad pan.
/// - `ScrollDelta::Pixels(p)` with Ctrl/Cmd: continuous logarithmic cursor-anchored zoom.
/// - `ScrollDelta::Lines(l)`: clamped `1.12^lines` discrete mouse-wheel cursor-anchored zoom.
pub(crate) fn apply_scroll_event(
    viewport: Viewport,
    delta: ScrollDelta,
    cursor: Point<Pixels>,
    origin: Point<Pixels>,
    zoom_modifier: bool,
) -> Viewport {
    match delta {
        ScrollDelta::Pixels(p) => {
            if zoom_modifier {
                let dy = p.y.as_f32();
                if dy.abs() <= 0.01 {
                    return viewport;
                }
                let factor = (dy * 0.005).exp().clamp(0.85, 1.18);
                zoom_around_cursor(viewport, cursor, origin, factor)
            } else {
                Viewport {
                    zoom: viewport.zoom,
                    pan: Vec2::new(
                        viewport.pan.x + p.x.as_f32(),
                        viewport.pan.y + p.y.as_f32(),
                    ),
                }
            }
        }
        ScrollDelta::Lines(l) => {
            if l.y.abs() <= 0.001 {
                return viewport;
            }
            let factor = 1.12_f32.powf(l.y.clamp(-4.0, 4.0));
            zoom_around_cursor(viewport, cursor, origin, factor)
        }
    }
}

/// Apply a native macOS trackpad pinch-to-zoom delta anchored around `cursor`.
pub(crate) fn apply_pinch_zoom(
    viewport: Viewport,
    delta: f32,
    cursor: Point<Pixels>,
    origin: Point<Pixels>,
) -> Viewport {
    if delta.abs() <= 1e-4 {
        return viewport;
    }
    let factor = (1.0 + delta).clamp(0.75, 1.35);
    zoom_around_cursor(viewport, cursor, origin, factor)
}

/// Compute a viewport that fits all schematic nodes comfortably inside `canvas_size`.
pub(crate) fn compute_fit_viewport(graph: &SchematicGraph, canvas_size: Size<Pixels>) -> Viewport {
    if graph.nodes.is_empty()
        || canvas_size.width.as_f32() <= 20.0
        || canvas_size.height.as_f32() <= 20.0
    {
        return Viewport::default();
    }
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    for node in &graph.nodes {
        min_x = min_x.min(node.position.x);
        min_y = min_y.min(node.position.y);
        max_x = max_x.max(node.position.x + node.size.x);
        max_y = max_y.max(node.position.y + node.size.y);
    }

    let content_w = (max_x - min_x).max(64.0);
    let content_h = (max_y - min_y).max(64.0);
    let pad = 72.0;
    let avail_w = (canvas_size.width.as_f32() - pad * 2.0).max(80.0);
    let avail_h = (canvas_size.height.as_f32() - pad * 2.0).max(80.0);
    let zoom = (avail_w / content_w)
        .min(avail_h / content_h)
        .clamp(MIN_ZOOM, 1.6);

    let center_x = (min_x + max_x) * 0.5;
    let center_y = (min_y + max_y) * 0.5;
    Viewport {
        zoom,
        pan: Vec2::new(
            canvas_size.width.as_f32() * 0.5 - center_x * zoom,
            canvas_size.height.as_f32() * 0.5 - center_y * zoom,
        ),
    }
}

/// Compute an orthogonal Manhattan route (in world coordinates) between two pin positions.
/// Handles both forward (`p1.x >= p0.x`) and backward (`p1.x < p0.x`) feedback loops cleanly.
pub(crate) fn manhattan_wire_points(p0: Vec2, p1: Vec2) -> Vec<Vec2> {
    if (p0.y - p1.y).abs() < 1.0 && p1.x >= p0.x {
        return vec![p0, p1];
    }

    let stub = 20.0;
    if p1.x >= p0.x + stub * 1.5 {
        let mid_x = ((p0.x + p1.x) * 0.5 / 8.0).round() * 8.0;
        vec![p0, Vec2::new(mid_x, p0.y), Vec2::new(mid_x, p1.y), p1]
    } else {
        // Feedback / reverse wire: exit right, route around cleanly, enter left
        let out_x = p0.x + stub;
        let in_x = p1.x - stub;
        let mid_y = if (p1.y - p0.y).abs() < 40.0 {
            p0.y.min(p1.y) - 36.0
        } else {
            (p0.y + p1.y) * 0.5
        };
        vec![
            p0,
            Vec2::new(out_x, p0.y),
            Vec2::new(out_x, mid_y),
            Vec2::new(in_x, mid_y),
            Vec2::new(in_x, p1.y),
            p1,
        ]
    }
}

/// Compute the snapped world top-left coordinate so a dropped component of `node_size` lands
/// centered directly under `cursor_screen`.
pub(crate) fn drop_world_pos_for_cursor(
    cursor_screen: Point<Pixels>,
    viewport: Viewport,
    origin: Point<Pixels>,
    node_size: Vec2,
) -> Vec2 {
    let world = screen_to_world(cursor_screen, viewport, origin);
    Vec2::new(world.x - node_size.x * 0.5, world.y - node_size.y * 0.5).snap(GRID_SIZE)
}

/// Squared Euclidean distance from point `p` to line segment `a..=b`.
pub(crate) fn point_to_segment_dist_sq(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let vx = b.x - a.x;
    let vy = b.y - a.y;
    let len_sq = vx * vx + vy * vy;
    if len_sq <= 1e-6 {
        let dx = p.x - a.x;
        let dy = p.y - a.y;
        return dx * dx + dy * dy;
    }
    let t = (((p.x - a.x) * vx + (p.y - a.y) * vy) / len_sq).clamp(0.0, 1.0);
    let proj_x = a.x + vx * t;
    let proj_y = a.y + vy * t;
    let dx = p.x - proj_x;
    let dy = p.y - proj_y;
    dx * dx + dy * dy
}

/// Hit-test schematic pins in screen space, returning the closest pin within `radius_px`.
pub(crate) fn hit_test_pin(
    graph: &SchematicGraph,
    screen: Point<Pixels>,
    viewport: Viewport,
    origin: Point<Pixels>,
    radius_px: f32,
) -> Option<PinId> {
    let mut best: Option<(PinId, f32)> = None;
    let max_d2 = radius_px * radius_px;

    for node in &graph.nodes {
        for (idx, pin) in node.pins.iter().enumerate() {
            let world = Vec2::new(node.position.x + pin.offset.x, node.position.y + pin.offset.y);
            let sp = world_to_screen(world, viewport, origin);
            let dx = sp.x.as_f32() - screen.x.as_f32();
            let dy = sp.y.as_f32() - screen.y.as_f32();
            let d2 = dx * dx + dy * dy;
            if d2 <= max_d2 && best.is_none_or(|(_, prev)| d2 < prev) {
                best = Some((
                    PinId {
                        node: node.id,
                        index: idx as u16,
                    },
                    d2,
                ));
            }
        }
    }
    best.map(|(pid, _)| pid)
}

/// Hit-test schematic nodes in world space (top-most node wins).
pub(crate) fn hit_test_node(graph: &SchematicGraph, world: Vec2) -> Option<NodeId> {
    for node in graph.nodes.iter().rev() {
        if world.x >= node.position.x
            && world.x <= node.position.x + node.size.x
            && world.y >= node.position.y
            && world.y <= node.position.y + node.size.y
        {
            return Some(node.id);
        }
    }
    None
}

/// Hit-test every Manhattan segment of every wire in screen space, returning the closest wire
/// within `threshold_px`.
pub(crate) fn hit_test_wire(
    graph: &SchematicGraph,
    screen: Point<Pixels>,
    viewport: Viewport,
    origin: Point<Pixels>,
    threshold_px: f32,
) -> Option<WireId> {
    let p = Vec2::new(screen.x.as_f32(), screen.y.as_f32());
    let max_d2 = threshold_px * threshold_px;
    let mut best: Option<(WireId, f32)> = None;

    for wire in &graph.wires {
        let Some(p0) = graph.pin_world_pos(wire.from) else {
            continue;
        };
        let Some(p1) = graph.pin_world_pos(wire.to) else {
            continue;
        };
        let pts_screen: Vec<Vec2> = manhattan_wire_points(p0, p1)
            .into_iter()
            .map(|w| {
                let sp = world_to_screen(w, viewport, origin);
                Vec2::new(sp.x.as_f32(), sp.y.as_f32())
            })
            .collect();

        for seg in pts_screen.windows(2) {
            let d2 = point_to_segment_dist_sq(p, seg[0], seg[1]);
            if d2 <= max_d2 && best.is_none_or(|(_, prev)| d2 < prev) {
                best = Some((wire.id, d2));
            }
        }
    }
    best.map(|(wid, _)| wid)
}

/// Return every node whose bounding rectangle intersects the world-space box between `a` and `b`.
pub(crate) fn nodes_in_world_rect(graph: &SchematicGraph, a: Vec2, b: Vec2) -> BTreeSet<NodeId> {
    let min_x = a.x.min(b.x);
    let max_x = a.x.max(b.x);
    let min_y = a.y.min(b.y);
    let max_y = a.y.max(b.y);
    graph
        .nodes
        .iter()
        .filter(|n| {
            n.position.x + n.size.x >= min_x
                && n.position.x <= max_x
                && n.position.y + n.size.y >= min_y
                && n.position.y <= max_y
        })
        .map(|n| n.id)
        .collect()
}

fn is_node_deletable(kind: &SchematicNodeKind) -> bool {
    !matches!(
        kind,
        SchematicNodeKind::InputPort { .. }
            | SchematicNodeKind::OutputPort { .. }
            | SchematicNodeKind::InOutPort { .. }
    )
}

fn next_placement_world_pos(viewport: Viewport, bounds: Bounds<Pixels>, seq: u32) -> Vec2 {
    let center_screen = point(
        bounds.origin.x + bounds.size.width * 0.5,
        bounds.origin.y + bounds.size.height * 0.5,
    );
    let base = screen_to_world(center_screen, viewport, bounds.origin);
    let col = (seq % 4) as f32;
    let row = ((seq / 4) % 4) as f32;
    Vec2::new(
        base.x - 40.0 + (col - 1.5) * 32.0,
        base.y - 24.0 + (row - 1.5) * 32.0,
    )
    .snap(GRID_SIZE)
}

// ---------------------------------------------------------------------------
// Signal & Text Helpers (100% Anodized Silicon Bench Palette)
// ---------------------------------------------------------------------------

fn signal_hex_for_vec(val: Option<&LogicVec>, width: usize) -> (u32, bool, bool) {
    match val {
        Some(v) => {
            if v.has_unknown() {
                (theme::SIG_X, false, false)
            } else if v.has_high_z() {
                (theme::SIG_Z, false, true)
            } else if v.width() > 1 || width > 1 {
                if v.to_u128() == Some(0) {
                    (theme::SIG_LOW, false, false)
                } else {
                    (theme::SIG_BUS, true, false)
                }
            } else if v.get(0) == LogicBit::One {
                (theme::SIG_HIGH, true, false)
            } else {
                (theme::SIG_LOW, false, false)
            }
        }
        None => {
            if width > 1 {
                (theme::SIG_BUS, false, false)
            } else {
                (theme::SIG_LOW, false, false)
            }
        }
    }
}

fn format_compact_val(val: Option<&LogicVec>, width: usize) -> String {
    match val {
        Some(v) if v.width() == 1 => match v.get(0) {
            LogicBit::Zero => "0".into(),
            LogicBit::One => "1".into(),
            LogicBit::X => "X".into(),
            LogicBit::Z => "Z".into(),
        },
        Some(v) => format!("0x{}", v.to_hex_string()),
        None => {
            if width > 1 {
                format!("0x{:0width$}", 0, width = width.div_ceil(4))
            } else {
                "0".into()
            }
        }
    }
}

fn signal_state_label(val: Option<&LogicVec>, width: usize) -> &'static str {
    match val {
        Some(v) => {
            if v.has_unknown() {
                "X"
            } else if v.has_high_z() {
                "HI-Z"
            } else if v.width() > 1 || width > 1 {
                if v.to_u128() == Some(0) {
                    "ZERO"
                } else {
                    "BUS"
                }
            } else if v.get(0) == LogicBit::One {
                "HIGH"
            } else {
                "LOW"
            }
        }
        None => {
            if width > 1 {
                "BUS"
            } else {
                "LOW"
            }
        }
    }
}

fn mono_font(weight: FontWeight) -> Font {
    Font {
        family: "Menlo".into(),
        features: FontFeatures::default(),
        fallbacks: None,
        weight,
        style: FontStyle::Normal,
    }
}

fn paint_text(
    window: &mut Window,
    cx: &mut App,
    text: impl Into<SharedString>,
    origin: Point<Pixels>,
    font_size: f32,
    weight: FontWeight,
    color: Rgba,
) {
    let s: SharedString = text.into();
    if s.is_empty() || font_size < 5.0 {
        return;
    }
    let run = TextRun {
        len: s.len(),
        font: mono_font(weight),
        color: color.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(s, px(font_size), &[run], None);
    let _ = line.paint(origin, px(font_size * 1.25), TextAlign::Left, None, window, cx);
}

/// Build a smooth-cornered orthogonal polyline path from screen-space points.
fn build_orthogonal_path(
    points: &[Point<Pixels>],
    stroke_width: Pixels,
    corner_radius: f32,
    dashed: bool,
) -> Option<Path<Pixels>> {
    if points.len() < 2 {
        return None;
    }
    let mut pb = PathBuilder::stroke(stroke_width);
    if dashed {
        pb = pb.dash_array(&[px(7.0), px(5.0)]);
    }
    pb.move_to(points[0]);

    for i in 1..points.len() - 1 {
        let prev = points[i - 1];
        let curr = points[i];
        let next = points[i + 1];

        let v1x = curr.x.as_f32() - prev.x.as_f32();
        let v1y = curr.y.as_f32() - prev.y.as_f32();
        let len1 = (v1x * v1x + v1y * v1y).sqrt();

        let v2x = next.x.as_f32() - curr.x.as_f32();
        let v2y = next.y.as_f32() - curr.y.as_f32();
        let len2 = (v2x * v2x + v2y * v2y).sqrt();

        let r = corner_radius.min(len1 * 0.4).min(len2 * 0.4);
        if r >= 1.5 && len1 > 0.1 && len2 > 0.1 {
            let enter = point(
                px(curr.x.as_f32() - (v1x / len1) * r),
                px(curr.y.as_f32() - (v1y / len1) * r),
            );
            let exit = point(
                px(curr.x.as_f32() + (v2x / len2) * r),
                px(curr.y.as_f32() + (v2y / len2) * r),
            );
            pb.line_to(enter);
            pb.curve_to(exit, curr);
        } else {
            pb.line_to(curr);
        }
    }

    pb.line_to(*points.last().unwrap());
    pb.build().ok()
}

// ---------------------------------------------------------------------------
// Immutable Per-Frame Canvas Paint Snapshot
// ---------------------------------------------------------------------------

struct WirePaintItem {
    points_world: Vec<Vec2>,
    width: usize,
    color_hex: u32,
    is_active_high: bool,
    is_high_z: bool,
    hovered: bool,
    selected: bool,
    bus_label: Option<String>,
}

struct PinPaintItem {
    pin_id: PinId,
    name: String,
    dir: PortDir,
    width: usize,
    offset: Vec2,
    color_hex: u32,
    is_active_high: bool,
}

struct NodePaintItem {
    id: NodeId,
    label: String,
    kind: SchematicNodeKind,
    position: Vec2,
    size: Vec2,
    pins: Vec<PinPaintItem>,
    live_display_val: String,
    live_color_hex: u32,
    live_is_high: bool,
    selected: bool,
    hovered: bool,
}

struct DockGhostSnapshot {
    kind: SchematicNodeKind,
    label: String,
    world_pos: Vec2,
    node_size: Vec2,
}

struct CanvasPaintSnapshot {
    viewport: Viewport,
    pulse_phase: f32,
    wires: Vec<WirePaintItem>,
    nodes: Vec<NodePaintItem>,
    wiring_from: Option<(PinId, Vec2)>,
    mouse_screen: Option<Point<Pixels>>,
    hovered_pin: Option<PinId>,
    selection_box: Option<(Vec2, Vec2)>,
    dock_ghost: Option<DockGhostSnapshot>,
}

fn build_paint_snapshot(app: &BitLevelApp, ui: &SchematicUiState) -> CanvasPaintSnapshot {
    let ctrl = &app.controller;
    let graph = &ctrl.schematic;

    let wires = graph
        .wires
        .iter()
        .filter_map(|w: &Wire| {
            let p0 = graph.pin_world_pos(w.from)?;
            let p1 = graph.pin_world_pos(w.to)?;
            let val = ctrl
                .live_pin_value(w.from)
                .or_else(|| ctrl.live_pin_value(w.to));
            let (color_hex, is_active_high, is_high_z) = signal_hex_for_vec(val.as_ref(), w.width);
            let bus_label = if w.width > 1 {
                Some(gate_shapes::format_bus_pill_text(val.as_ref(), w.width))
            } else {
                None
            };
            Some(WirePaintItem {
                points_world: manhattan_wire_points(p0, p1),
                width: w.width,
                color_hex,
                is_active_high,
                is_high_z,
                hovered: ui.hovered_wire == Some(w.id),
                selected: ui.selected_wire == Some(w.id),
                bus_label,
            })
        })
        .collect();

    let nodes = graph
        .nodes
        .iter()
        .map(|node: &SchematicNode| {
            let mut pins = Vec::with_capacity(node.pins.len());
            for (idx, p) in node.pins.iter().enumerate() {
                let pin_id = PinId {
                    node: node.id,
                    index: idx as u16,
                };
                let val = ctrl.live_pin_value(pin_id);
                let (color_hex, is_active_high, _) = signal_hex_for_vec(val.as_ref(), p.width);
                pins.push(PinPaintItem {
                    pin_id,
                    name: p.name.clone(),
                    dir: p.dir,
                    width: p.width,
                    offset: p.offset,
                    color_hex,
                    is_active_high,
                });
            }

            let primary_val: Option<LogicVec> = match &node.kind {
                SchematicNodeKind::InputPort { name, .. }
                | SchematicNodeKind::InOutPort { name, .. } => ctrl
                    .input_port_states
                    .get(name)
                    .cloned()
                    .or_else(|| ctrl.live_pin_value(PinId { node: node.id, index: 0 })),
                SchematicNodeKind::OutputPort { .. }
                | SchematicNodeKind::Probe { .. }
                | SchematicNodeKind::ClockSource { .. } => {
                    ctrl.live_pin_value(PinId { node: node.id, index: 0 })
                }
                _ => node
                    .pins
                    .iter()
                    .enumerate()
                    .find(|(_, p)| p.dir == PortDir::Output)
                    .and_then(|(idx, _)| {
                        ctrl.live_pin_value(PinId {
                            node: node.id,
                            index: idx as u16,
                        })
                    }),
            };

            let primary_width = match &node.kind {
                SchematicNodeKind::InputPort { width, .. }
                | SchematicNodeKind::OutputPort { width, .. }
                | SchematicNodeKind::InOutPort { width, .. } => *width,
                _ => 1,
            };
            let (live_color_hex, live_is_high, _) =
                signal_hex_for_vec(primary_val.as_ref(), primary_width);
            let live_display_val = format_compact_val(primary_val.as_ref(), primary_width);
            let is_selected =
                ctrl.selected_node == Some(node.id) || ui.selected_nodes.contains(&node.id);

            NodePaintItem {
                id: node.id,
                label: node.label.clone(),
                kind: node.kind.clone(),
                position: node.position,
                size: node.size,
                pins,
                live_display_val,
                live_color_hex,
                live_is_high,
                selected: is_selected,
                hovered: ui.hovered_node == Some(node.id),
            }
        })
        .collect();

    let wiring_from = ctrl
        .wiring_from_pin
        .and_then(|pid| graph.pin_world_pos(pid).map(|pos| (pid, pos)));

    let selection_box = match ui.drag_mode {
        DragMode::BoxSelecting {
            start_world,
            current_world,
        } => Some((start_world, current_world)),
        _ => None,
    };

    let dock_ghost = app.dock_drag.as_ref().and_then(|drag| {
        if !drag.is_dragging {
            return None;
        }
        let bounds = ui.canvas_bounds.get();
        let lib = ctrl.build_component_library();
        let (node_size, _) = default_geometry_for_kind(&drag.kind, &lib);
        let world_pos =
            drop_world_pos_for_cursor(drag.screen_pos, ctrl.viewport, bounds.origin, node_size);
        Some(DockGhostSnapshot {
            kind: drag.kind.clone(),
            label: drag.label.to_string(),
            world_pos,
            node_size,
        })
    });

    CanvasPaintSnapshot {
        viewport: ctrl.viewport,
        pulse_phase: app.pulse_phase,
        wires,
        nodes,
        wiring_from,
        mouse_screen: ui.mouse_screen,
        hovered_pin: ui.hovered_pin,
        selection_box,
        dock_ghost,
    }
}

// ---------------------------------------------------------------------------
// Canvas Vector & Signal Painting Pipeline
// ---------------------------------------------------------------------------

fn paint_schematic_canvas(
    bounds: Bounds<Pixels>,
    snap: &CanvasPaintSnapshot,
    window: &mut Window,
    cx: &mut App,
) {
    let vp = snap.viewport;
    let origin = bounds.origin;

    // 1. Matte graphite PCB solder-mask background
    window.paint_quad(fill(bounds, rgb(theme::BG_CANVAS)));

    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        // 2. Dual-scale millimeter dot & major `+` crosshair fiducial grid
        let minor_step_world = if vp.zoom < 0.55 {
            GRID_SIZE * 2.0
        } else {
            GRID_SIZE
        };
        let major_step_world = GRID_SIZE * 5.0;
        let minor_step_px = minor_step_world * vp.zoom;

        if minor_step_px >= 6.0 {
            let world_tl = screen_to_world(origin, vp, origin);
            let world_br = screen_to_world(
                point(origin.x + bounds.size.width, origin.y + bounds.size.height),
                vp,
                origin,
            );
            let start_x = (world_tl.x / minor_step_world).floor() as i32;
            let end_x = (world_br.x / minor_step_world).ceil() as i32;
            let start_y = (world_tl.y / minor_step_world).floor() as i32;
            let end_y = (world_br.y / minor_step_world).ceil() as i32;

            if (end_x - start_x) * (end_y - start_y) <= 14_000 {
                for gx in start_x..=end_x {
                    let wx = gx as f32 * minor_step_world;
                    let is_major_x = (wx / major_step_world).round() * major_step_world == wx;
                    for gy in start_y..=end_y {
                        let wy = gy as f32 * minor_step_world;
                        let is_major = is_major_x
                            && (wy / major_step_world).round() * major_step_world == wy;
                        let sp = world_to_screen(Vec2::new(wx, wy), vp, origin);
                        if is_major {
                            // Subtle PCB fiducial `+` crosshair
                            let arm = 2.6;
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(px(sp.x.as_f32() - arm), px(sp.y.as_f32() - 0.5)),
                                    size(px(arm * 2.0), px(1.0)),
                                ),
                                rgb(theme::GRID_MAJOR),
                            ));
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(px(sp.x.as_f32() - 0.5), px(sp.y.as_f32() - arm)),
                                    size(px(1.0), px(arm * 2.0)),
                                ),
                                rgb(theme::GRID_MAJOR),
                            ));
                        } else {
                            let dot_r = 0.85;
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(px(sp.x.as_f32() - dot_r), px(sp.y.as_f32() - dot_r)),
                                    size(px(dot_r * 2.0), px(dot_r * 2.0)),
                                ),
                                rgb(theme::GRID_MINOR),
                            ));
                        }
                    }
                }
            }
        }

        // 3. Orthogonal Manhattan Copper Traces + Animated Signal Pulses + Bus Readout Pills
        for wire in &snap.wires {
            let screen_pts: Vec<Point<Pixels>> = wire
                .points_world
                .iter()
                .map(|&p| world_to_screen(p, vp, origin))
                .collect();
            let base_w = if wire.width > 1 { 3.2 } else { 2.0 } * vp.zoom.clamp(0.65, 1.5);
            let corner_r = 6.0 * vp.zoom;

            // Hover / selection highlight halo
            if wire.selected || wire.hovered {
                let hi_col = if wire.selected {
                    theme::ACCENT_AMBER
                } else {
                    theme::TEXT_PRIMARY
                };
                if let Some(hi_path) =
                    build_orthogonal_path(&screen_pts, px(base_w + 5.5), corner_r, false)
                {
                    window.paint_path(hi_path, theme::rgba_hex(hi_col, 0.28));
                }
            } else if wire.is_active_high
                && let Some(glow_path) =
                    build_orthogonal_path(&screen_pts, px(base_w + 4.5), corner_r, false)
            {
                window.paint_path(glow_path, theme::rgba_hex(wire.color_hex, 0.20));
            }

            // Core trace stroke (dashed for High-Z `Z`)
            let stroke_col = if wire.selected {
                theme::ACCENT_AMBER
            } else {
                wire.color_hex
            };
            if let Some(path) =
                build_orthogonal_path(&screen_pts, px(base_w), corner_r, wire.is_high_z)
            {
                window.paint_path(path, rgb(stroke_col));
            }

            // Luminous traveling energy pulses along active HIGH / active BUS traces
            if wire.is_active_high {
                gate_shapes::paint_wire_energy_pulses(
                    &screen_pts,
                    snap.pulse_phase,
                    wire.width > 1,
                    vp.zoom,
                    window,
                );
            }

            // Crisp inline live numeric value pill on multi-bit bus traces (`0x5A`, `0x0F`)
            if let Some(label) = &wire.bus_label {
                gate_shapes::paint_bus_value_pill(
                    &screen_pts,
                    label,
                    stroke_col,
                    vp.zoom,
                    window,
                    cx,
                );
            }
        }

        // 4. Orthogonal Rubber-Band Preview while Wiring
        if let Some((src_pin, src_world)) = snap.wiring_from {
            let valid_snap = snap
                .hovered_pin
                .filter(|&hp| hp != src_pin && hp.node != src_pin.node);
            let target_screen = valid_snap
                .and_then(|hp| {
                    snap.nodes.iter().find(|n| n.id == hp.node).and_then(|n| {
                        n.pins.get(hp.index as usize).map(|pl| {
                            world_to_screen(
                                Vec2::new(n.position.x + pl.offset.x, n.position.y + pl.offset.y),
                                vp,
                                origin,
                            )
                        })
                    })
                })
                .or(snap.mouse_screen);

            if let Some(dst_screen) = target_screen {
                let dst_world = screen_to_world(dst_screen, vp, origin);
                let route_screen: Vec<Point<Pixels>> = manhattan_wire_points(src_world, dst_world)
                    .into_iter()
                    .map(|p| world_to_screen(p, vp, origin))
                    .collect();
                let same_node_hover = snap
                    .hovered_pin
                    .is_some_and(|hp| hp != src_pin && hp.node == src_pin.node);
                let preview_col = if valid_snap.is_some() {
                    theme::SIG_HIGH
                } else if same_node_hover {
                    theme::SIG_X
                } else {
                    theme::ACCENT_AMBER
                };
                if let Some(path) =
                    build_orthogonal_path(&route_screen, px(2.2), 6.0 * vp.zoom, true)
                {
                    window.paint_path(path, rgb(preview_col));
                }
            }
        }

        // 5. Vector Hardware Nodes (ANSI Gates, Switches, Dome LEDs, DIP ICs) & Solder Pads
        for node in &snap.nodes {
            paint_node(node, snap, vp, origin, window, cx);
        }

        // 6. Snapping Translucent Vector Ghost during Dock-to-Canvas Drag-and-Drop
        if let Some(ghost) = &snap.dock_ghost {
            let tl = world_to_screen(ghost.world_pos, vp, origin);
            let rect = Bounds::new(
                tl,
                size(px(ghost.node_size.x * vp.zoom), px(ghost.node_size.y * vp.zoom)),
            );
            gate_shapes::paint_dock_drag_ghost(
                &ghost.kind,
                &ghost.label,
                rect,
                vp.zoom,
                window,
                cx,
            );
        }

        // 7. Shift+Drag Box-Selection Marquee
        if let Some((a, b)) = snap.selection_box {
            let sa = world_to_screen(a, vp, origin);
            let sb = world_to_screen(b, vp, origin);
            let x0 = sa.x.as_f32().min(sb.x.as_f32());
            let y0 = sa.y.as_f32().min(sb.y.as_f32());
            let x1 = sa.x.as_f32().max(sb.x.as_f32());
            let y1 = sa.y.as_f32().max(sb.y.as_f32());
            window.paint_quad(quad(
                Bounds::new(point(px(x0), px(y0)), size(px(x1 - x0), px(y1 - y0))),
                px(3.0),
                theme::rgba_hex(theme::ACCENT_AMBER, 0.12),
                px(1.2),
                rgb(theme::ACCENT_AMBER),
                BorderStyle::Solid,
            ));
        }
    });
}

fn paint_node(
    node: &NodePaintItem,
    snap: &CanvasPaintSnapshot,
    vp: Viewport,
    origin: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let tl = world_to_screen(node.position, vp, origin);
    let w = node.size.x * vp.zoom;
    let h = node.size.y * vp.zoom;
    let rect = Bounds::new(tl, size(px(w), px(h)));

    let stubs: Vec<VectorPinStub> = node
        .pins
        .iter()
        .map(|p| VectorPinStub {
            name: p.name.clone(),
            dir: p.dir,
            offset: p.offset,
            color_hex: p.color_hex,
        })
        .collect();

    let style = HardwareNodeStyle {
        zoom: vp.zoom,
        selected: node.selected,
        hovered: node.hovered,
        live_color_hex: node.live_color_hex,
        live_is_high: node.live_is_high,
        alpha: 1.0,
    };

    gate_shapes::paint_hardware_node_full(
        &node.kind,
        &node.label,
        &node.live_display_val,
        rect,
        node.size,
        &stubs,
        style,
        window,
        cx,
    );

    // Paint terminal solder pads & DIP IC inner pin labels
    let is_dip_ic = matches!(
        gate_shapes::classify_silhouette(&node.kind),
        gate_shapes::HardwareSilhouetteKind::DipIc
    );

    for pin in &node.pins {
        let p_world = Vec2::new(
            node.position.x + pin.offset.x,
            node.position.y + pin.offset.y,
        );
        let sp = world_to_screen(p_world, vp, origin);
        let is_hovered = snap.hovered_pin == Some(pin.pin_id);
        let is_wiring_src = snap.wiring_from.is_some_and(|(src, _)| src == pin.pin_id);
        let is_invalid_target = is_hovered
            && snap
                .wiring_from
                .is_some_and(|(src, _)| src != pin.pin_id && src.node == pin.pin_id.node);

        // Pin highlight ring on hover or active wiring source
        if is_hovered || is_wiring_src {
            let hr = 7.8 * vp.zoom.clamp(0.75, 1.3);
            let ring_col = if is_invalid_target {
                theme::SIG_X
            } else if is_wiring_src {
                theme::ACCENT_AMBER
            } else {
                theme::SIG_HIGH
            };
            window.paint_quad(quad(
                Bounds::new(
                    point(px(sp.x.as_f32() - hr), px(sp.y.as_f32() - hr)),
                    size(px(hr * 2.0), px(hr * 2.0)),
                ),
                px(hr),
                theme::rgba_hex(ring_col, 0.25),
                px(1.5),
                rgb(ring_col),
                BorderStyle::Solid,
            ));
        }

        // Live HIGH glow halo on energized pins
        if pin.is_active_high && !is_hovered && !is_wiring_src {
            let gr = 5.6 * vp.zoom.clamp(0.7, 1.3);
            window.paint_quad(quad(
                Bounds::new(
                    point(px(sp.x.as_f32() - gr), px(sp.y.as_f32() - gr)),
                    size(px(gr * 2.0), px(gr * 2.0)),
                ),
                px(gr),
                theme::rgba_hex(pin.color_hex, 0.24),
                px(0.0),
                transparent_black(),
                BorderStyle::Solid,
            ));
        }

        // Metallic gold solder pad (energized pins light up in signal color; resting pins gleam gold)
        let r = if is_hovered || is_wiring_src {
            4.5
        } else {
            3.5
        } * vp.zoom.clamp(0.7, 1.35);
        let pad_radius = match pin.dir {
            PortDir::Input => r * 0.45,
            PortDir::Output | PortDir::InOut => r,
        };
        let pad_fill = if pin.color_hex == theme::SIG_LOW {
            theme::PIN_GOLD
        } else {
            pin.color_hex
        };
        window.paint_quad(quad(
            Bounds::new(
                point(px(sp.x.as_f32() - r), px(sp.y.as_f32() - r)),
                size(px(r * 2.0), px(r * 2.0)),
            ),
            px(pad_radius),
            rgb(pad_fill),
            px(1.0),
            rgb(theme::BG_VOID),
            BorderStyle::Solid,
        ));

        // Inner pin silkscreen labels for multi-pin DIP IC packages (keeps curved ANSI gates clean!)
        if is_dip_ic && vp.zoom >= 0.65 {
            let label = if pin.width > 1 {
                format!("{}[{}]", pin.name, pin.width)
            } else {
                pin.name.clone()
            };
            let font_sz = 7.4 * vp.zoom;
            let inset = (w * 0.11).max(7.0 * vp.zoom);
            if pin.offset.x <= 1.0 {
                let extra = if pin.name.eq_ignore_ascii_case("clk") {
                    7.0 * vp.zoom
                } else {
                    0.0
                };
                paint_text(
                    window,
                    cx,
                    label,
                    point(
                        px(sp.x.as_f32() + inset + extra),
                        px(sp.y.as_f32() - font_sz * 0.58),
                    ),
                    font_sz,
                    FontWeight::MEDIUM,
                    rgb(theme::TEXT_SECONDARY),
                );
            } else if (pin.offset.x - node.size.x).abs() <= 1.5 {
                let approx_w = (label.len() as f32) * font_sz * 0.62;
                paint_text(
                    window,
                    cx,
                    label,
                    point(
                        px(sp.x.as_f32() - approx_w - inset),
                        px(sp.y.as_f32() - font_sz * 0.58),
                    ),
                    font_sz,
                    FontWeight::MEDIUM,
                    rgb(theme::TEXT_SECONDARY),
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Compact Hover Readout Model & Overlay
// ---------------------------------------------------------------------------

/// Structured live readout displayed in the compact Hover Readout Pill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HoverReadout {
    pub kind_tag: &'static str,
    pub title: String,
    pub width_bits: usize,
    pub value_text: String,
    pub state_label: &'static str,
    pub accent_hex: u32,
    pub action_hint: &'static str,
}

/// Build the live Pin/Wire/Node hover readout pill data.
pub(crate) fn describe_hover_target(
    ctrl: &crate::controller::GameController,
    hovered_pin: Option<PinId>,
    hovered_node: Option<NodeId>,
    hovered_wire: Option<WireId>,
) -> Option<HoverReadout> {
    if let Some(pin_id) = hovered_pin {
        let node = ctrl.schematic.node(pin_id.node)?;
        let pin = node.pins.get(pin_id.index as usize)?;
        let val = ctrl.live_pin_value(pin_id);
        let (accent_hex, _, _) = signal_hex_for_vec(val.as_ref(), pin.width);
        let kind_tag = match pin.dir {
            PortDir::Input => "IN",
            PortDir::Output => "OUT",
            PortDir::InOut => "IO",
        };
        let action_hint = match ctrl.wiring_from_pin {
            Some(src) if src == pin_id => "Click to cancel",
            Some(src) if src.node == pin_id.node => "Pick another gate",
            Some(_) => "Release/click to wire",
            None => "Drag or click to wire",
        };
        return Some(HoverReadout {
            kind_tag,
            title: format!("{}.{}", node.label, pin.name),
            width_bits: pin.width,
            value_text: format_compact_val(val.as_ref(), pin.width),
            state_label: signal_state_label(val.as_ref(), pin.width),
            accent_hex,
            action_hint,
        });
    }

    if let Some(wire_id) = hovered_wire {
        let wire = ctrl.schematic.wires.iter().find(|w| w.id == wire_id)?;
        let val = ctrl
            .live_pin_value(wire.from)
            .or_else(|| ctrl.live_pin_value(wire.to));
        let (accent_hex, _, _) = signal_hex_for_vec(val.as_ref(), wire.width);
        let src_name = ctrl
            .schematic
            .node(wire.from.node)
            .and_then(|n| {
                n.pins
                    .get(wire.from.index as usize)
                    .map(|p| format!("{}.{}", n.label, p.name))
            })
            .unwrap_or_else(|| "trace".into());
        return Some(HoverReadout {
            kind_tag: "WIRE",
            title: src_name,
            width_bits: wire.width,
            value_text: format_compact_val(val.as_ref(), wire.width),
            state_label: signal_state_label(val.as_ref(), wire.width),
            accent_hex,
            action_hint: "Right-click or double-click to cut",
        });
    }

    let node_id = hovered_node?;
    let node = ctrl.schematic.node(node_id)?;
    let (kind_tag, title, width_bits, val, action_hint) = match &node.kind {
        SchematicNodeKind::InputPort { name, width } => (
            "INPUT",
            name.clone(),
            *width,
            ctrl.input_port_states
                .get(name)
                .cloned()
                .or_else(|| ctrl.live_pin_value(PinId { node: node.id, index: 0 })),
            "Click to toggle 0/1",
        ),
        SchematicNodeKind::InOutPort { name, width, .. } => (
            "INOUT",
            name.clone(),
            *width,
            ctrl.input_port_states
                .get(name)
                .cloned()
                .or_else(|| ctrl.live_pin_value(PinId { node: node.id, index: 0 })),
            "Click to toggle",
        ),
        SchematicNodeKind::OutputPort { name, width } => (
            "OUTPUT",
            name.clone(),
            *width,
            ctrl.live_pin_value(PinId { node: node.id, index: 0 }),
            "Live lamp",
        ),
        SchematicNodeKind::Probe { label } => (
            "PROBE",
            label.clone(),
            1,
            ctrl.live_pin_value(PinId { node: node.id, index: 0 }),
            "Del or right-click to remove",
        ),
        SchematicNodeKind::ClockSource { .. } => (
            "CLK",
            node.label.clone(),
            1,
            ctrl.live_pin_value(PinId { node: node.id, index: 0 }),
            "Clock oscillator",
        ),
        SchematicNodeKind::Primitive(cell) => {
            let out_val = node
                .pins
                .iter()
                .enumerate()
                .find(|(_, p)| p.dir == PortDir::Output)
                .and_then(|(idx, _)| {
                    ctrl.live_pin_value(PinId {
                        node: node.id,
                        index: idx as u16,
                    })
                });
            let tag = match cell {
                CellKind::Dff { .. } | CellKind::Dlatch | CellKind::Sram { .. } => "SEQ",
                CellKind::Mux { .. } | CellKind::Add | CellKind::Sub => "ARITH",
                _ => "GATE",
            };
            (
                tag,
                format!("{} {}", gate_shapes::dock_tile_label(&node.kind), node.label),
                out_val.as_ref().map_or(1, LogicVec::width),
                out_val,
                "Drag to move · Del/R-click delete",
            )
        }
        SchematicNodeKind::CustomComponent(comp_ref) => {
            let out_val = node
                .pins
                .iter()
                .enumerate()
                .find(|(_, p)| p.dir == PortDir::Output)
                .and_then(|(idx, _)| {
                    ctrl.live_pin_value(PinId {
                        node: node.id,
                        index: idx as u16,
                    })
                });
            (
                "IC",
                format!("{} {}", comp_ref.id.0, node.label),
                out_val.as_ref().map_or(1, LogicVec::width),
                out_val,
                "Drag to move · Del/R-click delete",
            )
        }
    };

    let (accent_hex, _, _) = signal_hex_for_vec(val.as_ref(), width_bits);
    Some(HoverReadout {
        kind_tag,
        title,
        width_bits,
        value_text: format_compact_val(val.as_ref(), width_bits),
        state_label: signal_state_label(val.as_ref(), width_bits),
        accent_hex,
        action_hint,
    })
}

fn render_hover_pill(readout: Option<HoverReadout>) -> Option<impl IntoElement> {
    let info = readout?;
    Some(
        theme::floating_tray()
            .absolute()
            .top(px(50.0))
            .right(px(12.0))
            .h_flex()
            .items_center()
            .gap_2()
            .px_2p5()
            .py_1()
            .border_color(rgb(info.accent_hex))
            .child(
                div()
                    .size(px(6.0))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(rgb(info.accent_hex)),
            )
            .child(
                div()
                    .font_family("Menlo")
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::TEXT_PRIMARY))
                    .child(format!(
                        "{} · {}b · {} {}",
                        info.title, info.width_bits, info.value_text, info.state_label
                    )),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(info.action_hint),
            ),
    )
}

// ---------------------------------------------------------------------------
// Floating Top-Right Mini Controls Pill (32px)
// ---------------------------------------------------------------------------

fn render_floating_controls(
    app: &mut BitLevelApp,
    ui_state: Entity<SchematicUiState>,
    cx: &mut Context<BitLevelApp>,
) -> impl IntoElement {
    let zoom_pct = (app.controller.viewport.zoom * 100.0).round() as i32;
    let can_undo = !app.controller.undo_stack.is_empty();
    let can_redo = !app.controller.redo_stack.is_empty();
    let is_running = app.controller.sim_running;

    let ui_zoom_out = ui_state.clone();
    let ui_zoom_in = ui_state.clone();
    let ui_fit = ui_state.clone();
    let ui_run = ui_state.clone();

    let mini_btn = |id: &'static str, label: String, active: bool, enabled: bool| {
        let mut el = theme::top_bar_btn(id, label, active)
            .h(px(24.0))
            .px_1p5()
            .min_w(px(24.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        if !enabled {
            el = el.opacity(0.35);
        }
        el
    };

    let undo_btn = {
        let btn = mini_btn("flt-undo", "↶".into(), false, can_undo);
        if can_undo {
            btn.on_click(cx.listener(|app, _, _, cx| {
                app.controller.undo();
                cx.notify();
            }))
        } else {
            btn
        }
    };
    let redo_btn = {
        let btn = mini_btn("flt-redo", "↷".into(), false, can_redo);
        if can_redo {
            btn.on_click(cx.listener(|app, _, _, cx| {
                app.controller.redo();
                cx.notify();
            }))
        } else {
            btn
        }
    };

    let run_btn = {
        let mut btn = mini_btn(
            "flt-run",
            if is_running { "⏸".into() } else { "▶".into() },
            is_running,
            true,
        );
        if is_running {
            btn = btn
                .border_color(rgb(theme::SIG_HIGH))
                .text_color(rgb(theme::SIG_HIGH));
        }
        btn.on_click(cx.listener(move |app, _, window, cx| {
            app.controller.sim_running = !app.controller.sim_running;
            if app.controller.sim_running {
                let task_gen = ui_run.update(cx, |s, _| {
                    s.sim_task_gen = s.sim_task_gen.wrapping_add(1);
                    s.sim_task_gen
                });
                let ui_check = ui_run.clone();
                cx.spawn_in(window, async move |this, cx| {
                    loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(240))
                            .await;
                        let keep_going = cx
                            .update(|_window, cx| {
                                if ui_check.read(cx).sim_task_gen != task_gen {
                                    return false;
                                }
                                this.update(cx, |app, cx| {
                                    if !app.controller.sim_running {
                                        return false;
                                    }
                                    app.controller.step_clock();
                                    cx.notify();
                                    true
                                })
                                .unwrap_or(false)
                            })
                            .unwrap_or(false);
                        if !keep_going {
                            break;
                        }
                    }
                })
                .detach();
            }
            cx.notify();
        }))
    };

    theme::floating_tray()
        .absolute()
        .top(px(12.0))
        .right(px(12.0))
        .h(px(32.0))
        .px_1p5()
        .h_flex()
        .items_center()
        .gap_0p5()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(mini_btn("flt-zoom-out", "−".into(), false, true).on_click(cx.listener(
            move |app, _, _, cx| {
                let bounds = ui_zoom_out.read(cx).canvas_bounds.get();
                let center = point(
                    bounds.origin.x + bounds.size.width * 0.5,
                    bounds.origin.y + bounds.size.height * 0.5,
                );
                app.controller.viewport =
                    zoom_around_cursor(app.controller.viewport, center, bounds.origin, 0.85);
                cx.notify();
            },
        )))
        .child(
            mini_btn("flt-zoom-100", format!("{zoom_pct}%"), false, true)
                .font_family("Menlo")
                .on_click(cx.listener(|app, _, _, cx| {
                    app.controller.viewport.zoom = 1.0;
                    cx.notify();
                })),
        )
        .child(mini_btn("flt-zoom-in", "+".into(), false, true).on_click(cx.listener(
            move |app, _, _, cx| {
                let bounds = ui_zoom_in.read(cx).canvas_bounds.get();
                let center = point(
                    bounds.origin.x + bounds.size.width * 0.5,
                    bounds.origin.y + bounds.size.height * 0.5,
                );
                app.controller.viewport =
                    zoom_around_cursor(app.controller.viewport, center, bounds.origin, 1.18);
                cx.notify();
            },
        )))
        .child(mini_btn("flt-fit", "Fit".into(), false, true).on_click(cx.listener(
            move |app, _, _, cx| {
                let bounds = ui_fit.read(cx).canvas_bounds.get();
                app.controller.viewport =
                    compute_fit_viewport(&app.controller.schematic, bounds.size);
                cx.notify();
            },
        )))
        .child(div().w(px(1.0)).h(px(14.0)).mx_0p5().bg(rgb(theme::BORDER_SUBTLE)))
        .child(undo_btn)
        .child(redo_btn)
        .child(div().w(px(1.0)).h(px(14.0)).mx_0p5().bg(rgb(theme::BORDER_SUBTLE)))
        .child(mini_btn("flt-step", "⏭".into(), false, true).on_click(cx.listener(
            |app, _, _, cx| {
                app.controller.step_clock();
                cx.notify();
            },
        )))
        .child(run_btn)
}

// ---------------------------------------------------------------------------
// Progressive Floating Vector Component Dock (Drag-and-Drop + Quick-Click)
// ---------------------------------------------------------------------------

fn render_floating_dock(
    app: &mut BitLevelApp,
    ui_state: Entity<SchematicUiState>,
    cx: &mut Context<BitLevelApp>,
) -> impl IntoElement {
    let dock_kinds = app.controller.unlocked_dock_kinds();
    let horizontal = dock_kinds.len() <= 4;
    let show_ic_trigger = app.controller.is_code_unlocked();
    let ic_open = ui_state.read(cx).show_ic_popover;
    let dock_bounds_cell = ui_state.read(cx).dock_bounds.clone();
    let canvas_focus = ui_state.read(cx).canvas_focus.clone();

    let mut tiles = if horizontal {
        div()
            .id("floating-dock-horiz")
            .h_flex()
            .items_center()
            .gap_1p5()
    } else {
        div()
            .id("floating-dock-scroll")
            .v_flex()
            .items_center()
            .gap_1()
            .max_h(px(440.0))
            .overflow_y_scroll()
    };

    for (idx, kind) in dock_kinds.into_iter().enumerate() {
        let label = gate_shapes::dock_tile_label(&kind);
        let tile_id: SharedString = format!("dock-tile-{idx}-{label}").into();
        let kind_drag = kind.clone();
        let label_drag: SharedString = label.clone().into();
        let focus_clone = canvas_focus.clone();
        let is_active_drag = app
            .dock_drag
            .as_ref()
            .is_some_and(|d| d.kind == kind && d.is_dragging);

        tiles = tiles.child(
            div()
                .id(tile_id)
                .v_flex()
                .items_center()
                .justify_center()
                .gap(px(2.0))
                .w(px(56.0))
                .h(px(48.0))
                .flex_shrink_0()
                .rounded_sm()
                .cursor(CursorStyle::Arrow)
                .bg(if is_active_drag {
                    rgb(theme::BG_ACTIVE)
                } else {
                    rgb(theme::BG_SURFACE)
                })
                .border_1()
                .border_color(if is_active_drag {
                    rgb(theme::ACCENT_AMBER)
                } else {
                    rgb(theme::BORDER_SUBTLE)
                })
                .hover(|s| {
                    s.bg(rgb(theme::BG_HOVER))
                        .border_color(rgb(theme::ACCENT_AMBER))
                })
                .active(|s| s.bg(rgb(theme::BG_ACTIVE)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        window.focus(&focus_clone, cx);
                        app.dock_drag = Some(DockDragState {
                            kind: kind_drag.clone(),
                            label: label_drag.clone(),
                            screen_pos: ev.position,
                            start_pos: ev.position,
                            is_dragging: false,
                        });
                        cx.notify();
                    }),
                )
                .child(gate_shapes::dock_gate_icon(
                    &kind,
                    size(px(40.0), px(24.0)),
                ))
                .child(
                    div()
                        .font_family("Menlo")
                        .text_size(px(9.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .whitespace_nowrap()
                        .child(label),
                ),
        );
    }

    if show_ic_trigger {
        let ui_ic = ui_state.clone();
        tiles = tiles.child(
            div()
                .id("dock-ics-toggle")
                .v_flex()
                .items_center()
                .justify_center()
                .w(px(56.0))
                .h(px(30.0))
                .flex_shrink_0()
                .rounded_sm()
                .cursor(CursorStyle::Arrow)
                .bg(if ic_open {
                    rgb(theme::BG_ACTIVE)
                } else {
                    rgb(theme::BG_RECESSED)
                })
                .border_1()
                .border_color(if ic_open {
                    rgb(theme::ACCENT_AMBER)
                } else {
                    rgb(theme::BORDER_SUBTLE)
                })
                .hover(|s| {
                    s.bg(rgb(theme::BG_HOVER))
                        .border_color(rgb(theme::BORDER_RIM))
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |_app, _, _, cx| {
                    ui_ic.update(cx, |s, _| s.show_ic_popover = !s.show_ic_popover);
                    cx.notify();
                }))
                .child(
                    div()
                        .font_family("Menlo")
                        .text_size(px(9.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(if ic_open {
                            rgb(theme::ACCENT_AMBER)
                        } else {
                            rgb(theme::PIN_GOLD)
                        })
                        .child("ICs ▸"),
                ),
        );
    }

    // Track dock screen bounds so dropping a dragged tile back onto the dock cancels cleanly
    let bounds_tracker = canvas(
        move |bounds, _, _| {
            dock_bounds_cell.set(bounds);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0();

    theme::floating_tray()
        .relative()
        .p_1p5()
        .child(bounds_tracker)
        .child(tiles)
}

fn render_custom_ic_popover(
    app: &mut BitLevelApp,
    ui_state: Entity<SchematicUiState>,
    cx: &mut Context<BitLevelApp>,
) -> Option<impl IntoElement> {
    if !ui_state.read(cx).show_ic_popover || !app.controller.is_code_unlocked() {
        return None;
    }

    let mut custom_ics: Vec<(ComponentRef, String)> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for versions in app.controller.save_bundle.user_components.versions.values() {
        for def in versions {
            if seen.insert(def.component_ref.display_tag()) {
                custom_ics.push((def.component_ref.clone(), def.display_name.clone()));
            }
        }
    }
    for def in app.controller.available_components() {
        if seen.insert(def.component_ref.display_tag()) {
            custom_ics.push((def.component_ref.clone(), def.display_name.clone()));
        }
    }
    for entry in &app.controller.reference_library {
        if seen.insert(entry.component.component_ref.display_tag()) {
            custom_ics.push((
                entry.component.component_ref.clone(),
                entry.component.display_name.clone(),
            ));
        }
    }

    let canvas_focus = ui_state.read(cx).canvas_focus.clone();
    let ui_close = ui_state.clone();

    let mut list = div()
        .id("dock-ic-popover-list")
        .v_flex()
        .gap_1()
        .max_h(px(300.0))
        .overflow_y_scroll();

    for (idx, (comp_ref, display_name)) in custom_ics.into_iter().enumerate() {
        let kind = SchematicNodeKind::CustomComponent(comp_ref.clone());
        let tag = comp_ref.id.0.clone();
        let row_id: SharedString = format!("ic-pop-{idx}-{tag}").into();
        let label_drag: SharedString = tag.clone().into();
        let focus_clone = canvas_focus.clone();
        let ui_hide = ui_state.clone();

        list = list.child(
            div()
                .id(row_id)
                .h_flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .rounded_sm()
                .cursor(CursorStyle::Arrow)
                .bg(rgb(theme::BG_SURFACE))
                .border_1()
                .border_color(rgb(theme::BORDER_SUBTLE))
                .hover(|s| {
                    s.bg(rgb(theme::BG_HOVER))
                        .border_color(rgb(theme::ACCENT_AMBER))
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        window.focus(&focus_clone, cx);
                        ui_hide.update(cx, |s, _| s.show_ic_popover = false);
                        app.dock_drag = Some(DockDragState {
                            kind: kind.clone(),
                            label: label_drag.clone(),
                            screen_pos: ev.position,
                            start_pos: ev.position,
                            is_dragging: false,
                        });
                        cx.notify();
                    }),
                )
                .child(gate_shapes::dock_gate_icon(
                    &SchematicNodeKind::CustomComponent(comp_ref),
                    size(px(28.0), px(18.0)),
                ))
                .child(
                    div()
                        .v_flex()
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            div()
                                .font_family("Menlo")
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::PIN_GOLD))
                                .child(tag),
                        )
                        .child(
                            div()
                                .text_size(px(9.5))
                                .text_color(rgb(theme::TEXT_MUTED))
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(display_name),
                        ),
                ),
        );
    }

    Some(
        theme::floating_tray()
            .absolute()
            .left(px(86.0))
            .bottom(px(14.0))
            .w(px(210.0))
            .v_flex()
            .gap_1p5()
            .p_2()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_family("Menlo")
                            .text_size(px(10.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child("IC LIBRARY · DRAG TO BOARD"),
                    )
                    .child(
                        theme::icon_toggle_btn("ic-pop-close", "×", false)
                            .h(px(20.0))
                            .min_w(px(20.0))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                ui_close.update(cx, |s, _| s.show_ic_popover = false);
                                cx.notify();
                            })),
                    ),
            )
            .child(list),
    )
}

fn render_wiring_chip(app: &BitLevelApp, cx: &mut Context<BitLevelApp>) -> Option<impl IntoElement> {
    let src_pin = app.controller.wiring_from_pin?;
    let node = app.controller.schematic.node(src_pin.node)?;
    let pin_name = node
        .pins
        .get(src_pin.index as usize)
        .map(|p| p.name.as_str())
        .unwrap_or("pin");

    Some(
        theme::floating_tray()
            .absolute()
            .top(px(12.0))
            .left(px(12.0))
            .h_flex()
            .items_center()
            .gap_2()
            .px_2p5()
            .py_1()
            .border_color(rgb(theme::ACCENT_AMBER))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .size(px(6.0))
                    .rounded_full()
                    .bg(rgb(theme::ACCENT_AMBER)),
            )
            .child(
                div()
                    .font_family("Menlo")
                    .text_size(px(11.0))
                    .text_color(rgb(theme::TEXT_PRIMARY))
                    .child(format!("Wire {}.{} → target pin (Esc)", node.label, pin_name)),
            )
            .child(
                theme::icon_toggle_btn("sch-cancel-wire", "×", false)
                    .h(px(20.0))
                    .min_w(px(20.0))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.controller.wiring_from_pin = None;
                        cx.notify();
                    })),
            ),
    )
}

// ---------------------------------------------------------------------------
// Public Entry Point
// ---------------------------------------------------------------------------

/// Render the 85%+ full-bleed interactive Schematic PCB Canvas, progressive floating Vector
/// Component Dock, and compact floating canvas controls.
pub fn render(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let ui_state = window.use_keyed_state("bitlevel-schematic-ui-v2", cx, |_, cx| {
        SchematicUiState::new(cx.focus_handle())
    });

    // Keep multi-selection pruned if nodes were deleted/reset by undo or level switch
    {
        let valid_ids: BTreeSet<NodeId> =
            app.controller.schematic.nodes.iter().map(|n| n.id).collect();
        let valid_wires: BTreeSet<WireId> =
            app.controller.schematic.wires.iter().map(|w| w.id).collect();
        ui_state.update(cx, |s, _| {
            s.selected_nodes.retain(|id| valid_ids.contains(id));
            if let Some(wid) = s.selected_wire
                && !valid_wires.contains(&wid)
            {
                s.selected_wire = None;
            }
            if let Some(wid) = s.hovered_wire
                && !valid_wires.contains(&wid)
            {
                s.hovered_wire = None;
            }
        });
    }

    let snapshot = build_paint_snapshot(app, ui_state.read(cx));
    let (
        bounds_cell,
        canvas_focus,
        hovered_pin,
        hovered_node,
        hovered_wire,
        drag_mode_active,
        space_held,
    ) = {
        let ui = ui_state.read(cx);
        (
            ui.canvas_bounds.clone(),
            ui.canvas_focus.clone(),
            ui.hovered_pin,
            ui.hovered_node,
            ui.hovered_wire,
            ui.drag_mode != DragMode::None,
            ui.space_held,
        )
    };

    let hover_readout = if drag_mode_active || app.dock_drag.is_some() {
        None
    } else {
        describe_hover_target(&app.controller, hovered_pin, hovered_node, hovered_wire)
    };

    let canvas_cursor = if app.dock_drag.as_ref().is_some_and(|d| d.is_dragging) {
        CursorStyle::ClosedHand
    } else if app.controller.wiring_from_pin.is_some() || hovered_pin.is_some() {
        CursorStyle::Crosshair
    } else if drag_mode_active {
        CursorStyle::ClosedHand
    } else if space_held {
        CursorStyle::OpenHand
    } else {
        CursorStyle::Arrow
    };

    let ui_down = ui_state.clone();
    let ui_mid = ui_state.clone();
    let ui_right = ui_state.clone();
    let ui_move = ui_state.clone();
    let ui_up = ui_state.clone();
    let ui_up_mid = ui_state.clone();
    let ui_up_out = ui_state.clone();
    let ui_up_mid_out = ui_state.clone();
    let ui_scroll = ui_state.clone();
    let ui_pinch = ui_state.clone();
    let ui_key_down = ui_state.clone();
    let ui_key_up = ui_state.clone();

    let focus_left = canvas_focus.clone();
    let focus_mid = canvas_focus.clone();
    let focus_right = canvas_focus.clone();

    let interactive_canvas = div()
        .id("schematic-canvas-surface")
        .relative()
        .size_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .cursor(canvas_cursor)
        .bg(rgb(theme::BG_CANVAS))
        .track_focus(&canvas_focus)
        // Left mouse down: Pin wiring, Wire select/double-click delete, Node select/drag,
        // Shift+drag box-select, Space+drag / empty-canvas pan
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                window.focus(&focus_left, cx);
                let bounds = ui_down.read(cx).canvas_bounds.get();
                let vp = app.controller.viewport;
                let space_pan = ui_down.read(cx).space_held;

                // Space+Left-Drag always pans cleanly from anywhere on the board
                if space_pan {
                    ui_down.update(cx, |s, _| {
                        s.drag_mode = DragMode::Panning {
                            button: MouseButton::Left,
                            start_screen: ev.position,
                            start_pan: vp.pan,
                        };
                        s.mouse_screen = Some(ev.position);
                    });
                    cx.notify();
                    return;
                }

                // 1. Pin hit has top priority (supports BOTH drag-to-wire AND click-to-wire!)
                if let Some(pin_id) = hit_test_pin(
                    &app.controller.schematic,
                    ev.position,
                    vp,
                    bounds.origin,
                    PIN_HIT_RADIUS_PX,
                ) {
                    if let Some(src_pin) = app.controller.wiring_from_pin {
                        if src_pin == pin_id {
                            app.controller.wiring_from_pin = None;
                            ui_down.update(cx, |s, _| s.drag_mode = DragMode::None);
                        } else if app.controller.connect_pins(src_pin, pin_id).is_some() {
                            app.controller.wiring_from_pin = None;
                            ui_down.update(cx, |s, _| s.drag_mode = DragMode::None);
                        } else {
                            // Same node or duplicate: restart drag-wiring from clicked pin
                            app.controller.wiring_from_pin = Some(pin_id);
                            ui_down.update(cx, |s, _| {
                                s.drag_mode = DragMode::Wiring {
                                    from: pin_id,
                                    start_screen: ev.position,
                                    dragged: false,
                                };
                            });
                        }
                    } else {
                        app.controller.wiring_from_pin = Some(pin_id);
                        ui_down.update(cx, |s, _| {
                            s.drag_mode = DragMode::Wiring {
                                from: pin_id,
                                start_screen: ev.position,
                                dragged: false,
                            };
                        });
                    }
                    ui_down.update(cx, |s, _| {
                        s.selected_wire = None;
                        s.mouse_screen = Some(ev.position);
                    });
                    cx.notify();
                    return;
                }

                // 2. Clicking non-pin while in click-wiring mode cancels wiring cleanly
                if app.controller.wiring_from_pin.is_some() {
                    app.controller.wiring_from_pin = None;
                    ui_down.update(cx, |s, _| s.drag_mode = DragMode::None);
                    cx.notify();
                    return;
                }

                // 3. Node hit: select (or Shift-toggle) & prepare single-snapshot drag
                let world_pt = screen_to_world(ev.position, vp, bounds.origin);
                if let Some(node_id) = hit_test_node(&app.controller.schematic, world_pt) {
                    let shift = ev.modifiers.shift;
                    let dragged_ids: Vec<NodeId> = ui_down.update(cx, |s, _| {
                        s.selected_wire = None;
                        if shift {
                            if !s.selected_nodes.remove(&node_id) {
                                s.selected_nodes.insert(node_id);
                            }
                        } else if !s.selected_nodes.contains(&node_id) {
                            s.selected_nodes.clear();
                            s.selected_nodes.insert(node_id);
                        }
                        if s.selected_nodes.is_empty() {
                            vec![node_id]
                        } else {
                            s.selected_nodes.iter().copied().collect()
                        }
                    });
                    app.controller.selected_node = Some(node_id);

                    let nodes_with_offsets: Vec<(NodeId, Vec2)> = dragged_ids
                        .into_iter()
                        .filter_map(|id| {
                            app.controller.schematic.node(id).map(|n| {
                                (
                                    id,
                                    Vec2::new(
                                        world_pt.x - n.position.x,
                                        world_pt.y - n.position.y,
                                    ),
                                )
                            })
                        })
                        .collect();

                    ui_down.update(cx, |s, _| {
                        s.drag_mode = DragMode::DraggingNodes {
                            nodes: nodes_with_offsets,
                            primary_node: node_id,
                            start_screen: ev.position,
                            moved: false,
                        };
                        s.mouse_screen = Some(ev.position);
                    });
                    cx.notify();
                    return;
                }

                // 4. Wire hit: select wire, or double-click wire to delete immediately!
                if let Some(wire_id) = hit_test_wire(
                    &app.controller.schematic,
                    ev.position,
                    vp,
                    bounds.origin,
                    WIRE_HIT_THRESHOLD_PX,
                ) {
                    app.controller.selected_node = None;
                    if ev.click_count >= 2 {
                        app.controller.delete_wire(wire_id);
                        ui_down.update(cx, |s, _| {
                            s.selected_nodes.clear();
                            s.selected_wire = None;
                            s.hovered_wire = None;
                            s.drag_mode = DragMode::None;
                        });
                    } else {
                        ui_down.update(cx, |s, _| {
                            s.selected_nodes.clear();
                            s.selected_wire = Some(wire_id);
                            s.drag_mode = DragMode::None;
                        });
                    }
                    cx.notify();
                    return;
                }

                // 5. Empty canvas: Shift+drag starts Box-Selection Marquee; plain drag pans!
                app.controller.selected_node = None;
                ui_down.update(cx, |s, _| {
                    s.selected_wire = None;
                    s.selected_nodes.clear();
                    s.show_ic_popover = false;
                    if ev.modifiers.shift {
                        s.drag_mode = DragMode::BoxSelecting {
                            start_world: world_pt,
                            current_world: world_pt,
                        };
                    } else {
                        s.drag_mode = DragMode::Panning {
                            button: MouseButton::Left,
                            start_screen: ev.position,
                            start_pan: vp.pan,
                        };
                    }
                    s.mouse_screen = Some(ev.position);
                });
                cx.notify();
            }),
        )
        // Middle mouse down: always pan smoothly
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                window.focus(&focus_mid, cx);
                let vp = app.controller.viewport;
                ui_mid.update(cx, |s, _| {
                    s.drag_mode = DragMode::Panning {
                        button: MouseButton::Middle,
                        start_screen: ev.position,
                        start_pan: vp.pan,
                    };
                    s.mouse_screen = Some(ev.position);
                });
                cx.notify();
            }),
        )
        // Right mouse down: cancel wiring, delete wire under cursor, or delete gate under cursor
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                window.focus(&focus_right, cx);
                if app.controller.wiring_from_pin.is_some() {
                    app.controller.wiring_from_pin = None;
                    ui_right.update(cx, |s, _| s.drag_mode = DragMode::None);
                    cx.notify();
                    return;
                }
                if app.dock_drag.is_some() {
                    app.dock_drag = None;
                    cx.notify();
                    return;
                }

                let bounds = ui_right.read(cx).canvas_bounds.get();
                let vp = app.controller.viewport;

                if let Some(wire_id) = hit_test_wire(
                    &app.controller.schematic,
                    ev.position,
                    vp,
                    bounds.origin,
                    WIRE_HIT_THRESHOLD_PX,
                ) {
                    app.controller.delete_wire(wire_id);
                    ui_right.update(cx, |s, _| {
                        s.selected_wire = None;
                        s.hovered_wire = None;
                    });
                    cx.notify();
                    return;
                }

                let world_pt = screen_to_world(ev.position, vp, bounds.origin);
                if let Some(node_id) = hit_test_node(&app.controller.schematic, world_pt) {
                    let deletable = app
                        .controller
                        .schematic
                        .node(node_id)
                        .is_some_and(|n| is_node_deletable(&n.kind));
                    if deletable {
                        app.controller.delete_nodes(&[node_id]);
                        ui_right.update(cx, |s, _| {
                            s.selected_nodes.remove(&node_id);
                            s.hovered_node = None;
                        });
                        cx.notify();
                    }
                }
            }),
        )
        // Mouse move inside canvas: update drag/wiring/marquee/pan & hover targets
        .on_mouse_move(cx.listener(move |app, ev: &MouseMoveEvent, _window, cx| {
            let bounds = ui_move.read(cx).canvas_bounds.get();
            let vp = app.controller.viewport;
            let drag = ui_move.read(cx).drag_mode.clone();

            let hovered_pin = hit_test_pin(
                &app.controller.schematic,
                ev.position,
                vp,
                bounds.origin,
                PIN_HIT_RADIUS_PX,
            );
            let world_pt = screen_to_world(ev.position, vp, bounds.origin);
            let hovered_node = if hovered_pin.is_some() {
                None
            } else {
                hit_test_node(&app.controller.schematic, world_pt)
            };
            let hovered_wire = if hovered_pin.is_some() || hovered_node.is_some() {
                None
            } else {
                hit_test_wire(
                    &app.controller.schematic,
                    ev.position,
                    vp,
                    bounds.origin,
                    WIRE_HIT_THRESHOLD_PX,
                )
            };

            let mut needs_redraw = app.controller.wiring_from_pin.is_some();

            match drag {
                DragMode::DraggingNodes {
                    nodes,
                    primary_node,
                    start_screen,
                    moved,
                } => {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        let dist = ((ev.position.x.as_f32() - start_screen.x.as_f32()).powi(2)
                            + (ev.position.y.as_f32() - start_screen.y.as_f32()).powi(2))
                        .sqrt();
                        if moved || dist > DRAG_THRESHOLD_PX {
                            if !moved {
                                // Capture ONE single undo snapshot for the entire drag gesture!
                                app.controller.begin_drag_snapshot();
                            }
                            for (nid, grab_offset) in &nodes {
                                let target = Vec2::new(
                                    world_pt.x - grab_offset.x,
                                    world_pt.y - grab_offset.y,
                                );
                                app.controller.move_node_live(*nid, target);
                            }
                            if !moved {
                                ui_move.update(cx, |s, _| {
                                    s.drag_mode = DragMode::DraggingNodes {
                                        nodes,
                                        primary_node,
                                        start_screen,
                                        moved: true,
                                    };
                                });
                            }
                            needs_redraw = true;
                        }
                    } else {
                        ui_move.update(cx, |s, _| s.drag_mode = DragMode::None);
                    }
                }
                DragMode::Wiring {
                    from,
                    start_screen,
                    dragged,
                } => {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        if !dragged {
                            let dist = ((ev.position.x.as_f32() - start_screen.x.as_f32()).powi(2)
                                + (ev.position.y.as_f32() - start_screen.y.as_f32()).powi(2))
                            .sqrt();
                            if dist > WIRE_DRAG_THRESHOLD_PX {
                                ui_move.update(cx, |s, _| {
                                    s.drag_mode = DragMode::Wiring {
                                        from,
                                        start_screen,
                                        dragged: true,
                                    };
                                });
                            }
                        }
                        needs_redraw = true;
                    } else {
                        ui_move.update(cx, |s, _| s.drag_mode = DragMode::None);
                    }
                }
                DragMode::Panning {
                    button,
                    start_screen,
                    start_pan,
                } => {
                    if ev.pressed_button == Some(button) {
                        let dx = ev.position.x.as_f32() - start_screen.x.as_f32();
                        let dy = ev.position.y.as_f32() - start_screen.y.as_f32();
                        app.controller.viewport.pan =
                            Vec2::new(start_pan.x + dx, start_pan.y + dy);
                        needs_redraw = true;
                    } else {
                        ui_move.update(cx, |s, _| s.drag_mode = DragMode::None);
                    }
                }
                DragMode::BoxSelecting { start_world, .. } => {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        let selected =
                            nodes_in_world_rect(&app.controller.schematic, start_world, world_pt);
                        app.controller.selected_node = selected.iter().next().copied();
                        ui_move.update(cx, |s, _| {
                            s.selected_nodes = selected;
                            s.drag_mode = DragMode::BoxSelecting {
                                start_world,
                                current_world: world_pt,
                            };
                        });
                        needs_redraw = true;
                    } else {
                        ui_move.update(cx, |s, _| s.drag_mode = DragMode::None);
                    }
                }
                DragMode::None => {}
            }

            let hover_changed = ui_move.update(cx, |s, _| {
                let changed = s.hovered_pin != hovered_pin
                    || s.hovered_node != hovered_node
                    || s.hovered_wire != hovered_wire;
                s.hovered_pin = hovered_pin;
                s.hovered_node = hovered_node;
                s.hovered_wire = hovered_wire;
                s.mouse_screen = Some(ev.position);
                changed
            });

            if needs_redraw || hover_changed {
                cx.notify();
            }
        }))
        // Mouse up (Left): finish drag-wiring, toggle INPUT switch on clean click, or finish box-select
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |app, ev: &MouseUpEvent, _window, cx| {
                let bounds = ui_up.read(cx).canvas_bounds.get();
                let drag = ui_up.update(cx, |s, _| {
                    std::mem::replace(&mut s.drag_mode, DragMode::None)
                });

                match drag {
                    DragMode::Wiring { from, dragged, .. } => {
                        if dragged {
                            if let Some(target) = hit_test_pin(
                                &app.controller.schematic,
                                ev.position,
                                app.controller.viewport,
                                bounds.origin,
                                PIN_HIT_RADIUS_PX,
                            ) && target != from
                            {
                                app.controller.connect_pins(from, target);
                            }
                            // Releasing drag-to-wire always clears wiring cleanly (never stuck!)
                            app.controller.wiring_from_pin = None;
                            cx.notify();
                        }
                        // If !dragged: keep `wiring_from_pin = Some(from)` active for click-to-wire!
                    }
                    DragMode::DraggingNodes {
                        primary_node,
                        moved: false,
                        ..
                    } => {
                        let is_input = app.controller.schematic.node(primary_node).is_some_and(|n| {
                            matches!(
                                n.kind,
                                SchematicNodeKind::InputPort { .. }
                                    | SchematicNodeKind::InOutPort { .. }
                            )
                        });
                        if is_input {
                            app.controller.toggle_input_pin(primary_node);
                            cx.notify();
                        }
                    }
                    DragMode::BoxSelecting { .. } => {
                        cx.notify();
                    }
                    _ => {}
                }
            }),
        )
        .on_mouse_up(
            MouseButton::Middle,
            cx.listener(move |_app, _ev: &MouseUpEvent, _window, cx| {
                ui_up_mid.update(cx, |s, _| s.drag_mode = DragMode::None);
                cx.notify();
            }),
        )
        // Pointer released outside canvas bounds: guarantee drags NEVER get stuck!
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |app, _ev: &MouseUpEvent, _window, cx| {
                let drag = ui_up_out.update(cx, |s, _| {
                    std::mem::replace(&mut s.drag_mode, DragMode::None)
                });
                if let DragMode::Wiring { dragged: true, .. } = drag {
                    app.controller.wiring_from_pin = None;
                }
                cx.notify();
            }),
        )
        .on_mouse_up_out(
            MouseButton::Middle,
            cx.listener(move |_app, _ev: &MouseUpEvent, _window, cx| {
                ui_up_mid_out.update(cx, |s, _| s.drag_mode = DragMode::None);
                cx.notify();
            }),
        )
        // Trackpad pan vs Cmd/Ctrl exponential zoom vs Mouse-wheel clamped zoom
        .on_scroll(cx.listener(move |app, ev: &ScrollEvent, _window, cx| {
            let bounds = ui_scroll.read(cx).canvas_bounds.get();
            let zoom_mod = ev.modifiers.platform || ev.modifiers.control;
            app.controller.viewport = apply_scroll_event(
                app.controller.viewport,
                ev.delta,
                ev.position,
                bounds.origin,
                zoom_mod,
            );
            cx.notify();
        }))
        // Native macOS trackpad pinch-to-zoom anchored at cursor
        .on_pinch(cx.listener(move |app, ev: &PinchEvent, _window, cx| {
            let bounds = ui_pinch.read(cx).canvas_bounds.get();
            app.controller.viewport = apply_pinch_zoom(
                app.controller.viewport,
                ev.delta,
                ev.position,
                bounds.origin,
            );
            cx.notify();
        }))
        // Keyboard shortcuts on focused canvas (`Delete`, `Backspace`, `Esc`, `Space` pan)
        .on_key_down(cx.listener(move |app, ev: &KeyDownEvent, _window, cx| {
            match ev.keystroke.key.as_str() {
                "escape" => {
                    let had_local = app.dock_drag.is_some()
                        || app.controller.wiring_from_pin.is_some()
                        || app.controller.selected_node.is_some()
                        || ui_key_down.read(cx).selected_wire.is_some()
                        || !ui_key_down.read(cx).selected_nodes.is_empty();
                    if had_local {
                        app.dock_drag = None;
                        app.controller.wiring_from_pin = None;
                        app.controller.selected_node = None;
                        ui_key_down.update(cx, |s, _| {
                            s.selected_nodes.clear();
                            s.selected_wire = None;
                            s.drag_mode = DragMode::None;
                            s.show_ic_popover = false;
                        });
                        cx.stop_propagation();
                        cx.notify();
                    }
                }
                "backspace" | "delete" => {
                    let (sel_nodes, sel_wire) = ui_key_down.update(cx, |s, _| {
                        let nodes: Vec<NodeId> = s.selected_nodes.iter().copied().collect();
                        let wire = s.selected_wire.take();
                        s.selected_nodes.clear();
                        (nodes, wire)
                    });
                    if !sel_nodes.is_empty() {
                        app.controller.delete_nodes(&sel_nodes);
                        cx.stop_propagation();
                        cx.notify();
                    } else if let Some(wid) = sel_wire {
                        app.controller.delete_wire(wid);
                        cx.stop_propagation();
                        cx.notify();
                    } else if app.controller.selected_node.is_some() {
                        app.controller.delete_selected();
                        cx.stop_propagation();
                        cx.notify();
                    }
                }
                "space" if !ev.keystroke.modifiers.platform && !ev.keystroke.modifiers.control => {
                    ui_key_down.update(cx, |s, _| s.space_held = true);
                    // Suppress repeated clock ticks while holding Space to pan
                    if ev.is_held || !app.controller.is_waveform_unlocked() {
                        cx.stop_propagation();
                    }
                    cx.notify();
                }
                _ => {}
            }
        }))
        .on_key_up(cx.listener(move |_app, ev: &KeyUpEvent, _window, cx| {
            if ev.keystroke.key.as_str() == "space" {
                ui_key_up.update(cx, |s, _| s.space_held = false);
                cx.notify();
            }
        }))
        .child(
            canvas(
                move |bounds, _window, _cx| {
                    bounds_cell.set(bounds);
                },
                move |bounds, _prepaint, window, cx| {
                    paint_schematic_canvas(bounds, &snapshot, window, cx);
                },
            )
            .size_full(),
        );

    // Outer wrapper captures Dock-to-Canvas drag move & drop seamlessly across both dock and canvas!
    let ui_dock_move = ui_state.clone();
    let ui_dock_up = ui_state.clone();
    let ui_dock_up_out = ui_state.clone();

    div()
        .id("schematic-workbench-root")
        .relative()
        .size_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .bg(rgb(theme::BG_CANVAS))
        .on_mouse_move(cx.listener(move |app, ev: &MouseMoveEvent, _window, cx| {
            if let Some(drag) = app.dock_drag.as_mut() {
                if ev.pressed_button == Some(MouseButton::Left) {
                    drag.screen_pos = ev.position;
                    if !drag.is_dragging {
                        let dx = ev.position.x.as_f32() - drag.start_pos.x.as_f32();
                        let dy = ev.position.y.as_f32() - drag.start_pos.y.as_f32();
                        if (dx * dx + dy * dy).sqrt() > DRAG_THRESHOLD_PX {
                            drag.is_dragging = true;
                        }
                    }
                    ui_dock_move.update(cx, |s, _| s.mouse_screen = Some(ev.position));
                    cx.notify();
                } else {
                    app.dock_drag = None;
                    cx.notify();
                }
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |app, ev: &MouseUpEvent, _window, cx| {
                let Some(drag) = app.dock_drag.take() else {
                    return;
                };
                let (canvas_bounds, dock_bounds, seq) = ui_dock_up.update(cx, |s, _| {
                    let seq = s.placement_seq;
                    s.placement_seq = s.placement_seq.wrapping_add(1);
                    (s.canvas_bounds.get(), s.dock_bounds.get(), seq)
                });
                let lib = app.controller.build_component_library();
                let (node_size, _) = default_geometry_for_kind(&drag.kind, &lib);

                if drag.is_dragging {
                    // Drop onto board if inside canvas and not dragged back onto the dock tray
                    if canvas_bounds.contains(&ev.position) && !dock_bounds.contains(&ev.position) {
                        let drop_pos = drop_world_pos_for_cursor(
                            ev.position,
                            app.controller.viewport,
                            canvas_bounds.origin,
                            node_size,
                        );
                        app.controller.place_component_at(drag.kind, drop_pos);
                    }
                } else {
                    // Clean quick click without dragging places neatly near canvas center
                    let pos =
                        next_placement_world_pos(app.controller.viewport, canvas_bounds, seq);
                    app.controller.place_component_at(drag.kind, pos);
                }
                cx.notify();
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(move |app, _ev: &MouseUpEvent, _window, cx| {
                let cleared_drag = app.dock_drag.take().is_some();
                let cleared_mode = ui_dock_up_out.update(cx, |s, _| {
                    let had = s.drag_mode != DragMode::None;
                    s.drag_mode = DragMode::None;
                    had
                });
                if cleared_drag || cleared_mode {
                    cx.notify();
                }
            }),
        )
        .child(interactive_canvas)
        .child(
            div()
                .absolute()
                .left(px(12.0))
                .bottom(px(14.0))
                .child(render_floating_dock(app, ui_state.clone(), cx)),
        )
        .children(render_custom_ic_popover(app, ui_state.clone(), cx))
        .child(render_floating_controls(app, ui_state, cx))
        .children(render_wiring_chip(app, cx))
        .when(hover_readout.is_some(), |root| {
            root.children(render_hover_pill(hover_readout))
        })
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Unit Tests (`use gpui_kit::*;` shadows `#[test]`, use full attribute path)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use bitlevel_core::PinLayout;

    #[::core::prelude::v1::test]
    fn world_screen_roundtrip_and_cursor_zoom_invariant() {
        let origin = point(px(120.0), px(64.0));
        let vp = Viewport {
            pan: Vec2::new(32.0, 48.0),
            zoom: 1.25,
        };
        let world = Vec2::new(160.0, 96.0);
        let screen = world_to_screen(world, vp, origin);
        let back = screen_to_world(screen, vp, origin);
        assert!((back.x - world.x).abs() < 1e-3);
        assert!((back.y - world.y).abs() < 1e-3);

        // Zooming around `screen` must keep `world` anchored at the same screen coordinate
        let zoomed = zoom_around_cursor(vp, screen, origin, 1.5);
        let after = world_to_screen(world, zoomed, origin);
        assert!((after.x.as_f32() - screen.x.as_f32()).abs() < 1e-2);
        assert!((after.y.as_f32() - screen.y.as_f32()).abs() < 1e-2);
    }

    #[::core::prelude::v1::test]
    fn trackpad_pixels_pan_cmd_pixels_zoom_lines_zoom_and_pinch_zoom() {
        let origin = point(px(0.0), px(0.0));
        let cursor = point(px(300.0), px(200.0));
        let vp = Viewport {
            pan: Vec2::new(10.0, 20.0),
            zoom: 1.0,
        };

        // 1. Plain two-finger trackpad pixel scroll pans smoothly without altering zoom
        let panned = apply_scroll_event(
            vp,
            ScrollDelta::Pixels(point(px(14.0), px(-9.0))),
            cursor,
            origin,
            false,
        );
        assert!((panned.zoom - 1.0).abs() < 1e-5);
        assert!((panned.pan.x - 24.0).abs() < 1e-4);
        assert!((panned.pan.y - 11.0).abs() < 1e-4);

        // 2. Cmd/Ctrl + pixel scroll applies smooth clamped logarithmic zoom (never explodes!)
        let world_anchor = screen_to_world(cursor, vp, origin);
        let cmd_zoom = apply_scroll_event(
            vp,
            ScrollDelta::Pixels(point(px(0.0), px(20.0))),
            cursor,
            origin,
            true,
        );
        assert!(cmd_zoom.zoom > 1.05 && cmd_zoom.zoom <= 1.18);
        let after_cmd = world_to_screen(world_anchor, cmd_zoom, origin);
        assert!((after_cmd.x.as_f32() - cursor.x.as_f32()).abs() < 1e-2);
        assert!((after_cmd.y.as_f32() - cursor.y.as_f32()).abs() < 1e-2);

        // 3. Mouse wheel discrete lines zooms smoothly by 1.12^lines clamped to [-4, 4]
        let wheel = apply_scroll_event(vp, ScrollDelta::Lines(point(0.0, 2.0)), cursor, origin, false);
        assert!((wheel.zoom - 1.12_f32.powi(2)).abs() < 1e-4);

        // 4. Native trackpad pinch clamps extreme deltas safely and anchors cursor
        let pinched = apply_pinch_zoom(vp, 0.15, cursor, origin);
        assert!((pinched.zoom - 1.15).abs() < 1e-4);
        let extreme_pinch = apply_pinch_zoom(vp, 10.0, cursor, origin);
        assert!((extreme_pinch.zoom - 1.35).abs() < 1e-4);
    }

    #[::core::prelude::v1::test]
    fn manhattan_router_handles_forward_and_feedback_wires() {
        let fwd = manhattan_wire_points(Vec2::new(80.0, 40.0), Vec2::new(220.0, 120.0));
        assert_eq!(fwd.len(), 4);
        assert_eq!(fwd[0], Vec2::new(80.0, 40.0));
        assert_eq!(fwd[3], Vec2::new(220.0, 120.0));
        for seg in fwd.windows(2) {
            assert!((seg[0].x - seg[1].x).abs() < 1e-3 || (seg[0].y - seg[1].y).abs() < 1e-3);
        }

        let back = manhattan_wire_points(Vec2::new(240.0, 80.0), Vec2::new(60.0, 80.0));
        assert_eq!(back.len(), 6);
        for seg in back.windows(2) {
            assert!((seg[0].x - seg[1].x).abs() < 1e-3 || (seg[0].y - seg[1].y).abs() < 1e-3);
        }
    }

    #[::core::prelude::v1::test]
    fn pin_node_wire_hit_testing_and_box_selection() {
        let mut graph = SchematicGraph::new("hit_test");
        let n0 = graph.add_node(
            "U1",
            SchematicNodeKind::Primitive(CellKind::Nand),
            Vec2::new(100.0, 100.0),
            Vec2::new(80.0, 48.0),
            vec![
                PinLayout {
                    name: "a".into(),
                    dir: PortDir::Input,
                    width: 1,
                    offset: Vec2::new(0.0, 12.0),
                },
                PinLayout {
                    name: "y".into(),
                    dir: PortDir::Output,
                    width: 1,
                    offset: Vec2::new(80.0, 24.0),
                },
            ],
        );
        let n1 = graph.add_node(
            "U2",
            SchematicNodeKind::Primitive(CellKind::Not),
            Vec2::new(260.0, 160.0),
            Vec2::new(64.0, 40.0),
            vec![PinLayout {
                name: "a".into(),
                dir: PortDir::Input,
                width: 1,
                offset: Vec2::new(0.0, 20.0),
            }],
        );
        let wire_id = graph.add_wire(
            PinId { node: n0, index: 1 },
            PinId { node: n1, index: 0 },
            1,
            Vec::new(),
        );

        let origin = point(px(0.0), px(0.0));
        let vp = Viewport::default();
        let out_pin_screen = world_to_screen(Vec2::new(180.0, 124.0), vp, origin);

        assert_eq!(
            hit_test_pin(&graph, out_pin_screen, vp, origin, PIN_HIT_RADIUS_PX),
            Some(PinId { node: n0, index: 1 })
        );
        assert_eq!(hit_test_node(&graph, Vec2::new(140.0, 120.0)), Some(n0));
        assert_eq!(hit_test_node(&graph, Vec2::new(10.0, 10.0)), None);

        // Wire route starts at (180, 124) -> mid_x=224 -> (224, 180) -> (260, 180)
        // Clicking near the vertical segment at (224, 152) must hit `wire_id`
        let on_wire = world_to_screen(Vec2::new(227.0, 152.0), vp, origin);
        assert_eq!(
            hit_test_wire(&graph, on_wire, vp, origin, WIRE_HIT_THRESHOLD_PX),
            Some(wire_id)
        );
        let far_off = world_to_screen(Vec2::new(224.0, 300.0), vp, origin);
        assert_eq!(
            hit_test_wire(&graph, far_off, vp, origin, WIRE_HIT_THRESHOLD_PX),
            None
        );

        // Box selection covering both nodes selects both
        let boxed = nodes_in_world_rect(&graph, Vec2::new(90.0, 90.0), Vec2::new(340.0, 220.0));
        assert!(boxed.contains(&n0));
        assert!(boxed.contains(&n1));
    }

    #[::core::prelude::v1::test]
    fn dock_drop_centers_component_and_snaps_to_grid() {
        let origin = point(px(20.0), px(40.0));
        let vp = Viewport {
            pan: Vec2::new(0.0, 0.0),
            zoom: 1.0,
        };
        let drop_pos = drop_world_pos_for_cursor(
            point(px(260.0), px(200.0)),
            vp,
            origin,
            Vec2::new(80.0, 48.0),
        );
        // World cursor = (240, 160), centered top-left = (200, 136), snapped to 16 = (208, 144) or (192, 128)
        assert_eq!(drop_pos.x % GRID_SIZE, 0.0);
        assert_eq!(drop_pos.y % GRID_SIZE, 0.0);
        assert!((drop_pos.x - 200.0).abs() <= GRID_SIZE * 0.5 + 1e-3);
        assert!((drop_pos.y - 136.0).abs() <= GRID_SIZE * 0.5 + 1e-3);
    }

    #[::core::prelude::v1::test]
    fn hover_hud_describes_live_pin_wire_and_node_states() {
        let dir = std::env::temp_dir().join(format!(
            "bitlevel_hover_hud_test_{}",
            std::process::id()
        ));
        let store = bitlevel_curriculum::ProgressStore::at_path(dir.join("progress.json"));
        let mut ctrl = crate::controller::GameController::with_progress_store(store);
        ctrl.select_level(bitlevel_core::LevelId::new("1.02"));

        let in_node = ctrl
            .schematic
            .nodes
            .iter()
            .find(|n| matches!(n.kind, SchematicNodeKind::InputPort { .. }))
            .expect("input node")
            .id;

        let node_hud =
            describe_hover_target(&ctrl, None, Some(in_node), None).expect("node readout");
        assert_eq!(node_hud.kind_tag, "INPUT");
        assert_eq!(node_hud.value_text, "0");
        assert_eq!(node_hud.state_label, "LOW");

        // Place a NAND via drag-and-drop API and connect a wire from `in_node` to NAND.a
        let nand = ctrl.place_component_at(
            SchematicNodeKind::Primitive(CellKind::Nand),
            Vec2::new(208.0, 112.0),
        );
        let wire_id = ctrl
            .connect_pins(
                PinId {
                    node: in_node,
                    index: 0,
                },
                PinId {
                    node: nand,
                    index: 0,
                },
            )
            .expect("wire connected");

        // Toggling input updates live pin and wire readouts to HIGH
        ctrl.toggle_input_pin(in_node);
        let pin = PinId {
            node: in_node,
            index: 0,
        };
        let pin_hud = describe_hover_target(&ctrl, Some(pin), None, None).expect("pin readout");
        assert_eq!(pin_hud.kind_tag, "OUT");
        assert_eq!(pin_hud.value_text, "1");
        assert_eq!(pin_hud.state_label, "HIGH");

        let wire_hud =
            describe_hover_target(&ctrl, None, None, Some(wire_id)).expect("wire readout");
        assert_eq!(wire_hud.kind_tag, "WIRE");
        assert_eq!(wire_hud.value_text, "1");
        assert_eq!(wire_hud.state_label, "HIGH");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
