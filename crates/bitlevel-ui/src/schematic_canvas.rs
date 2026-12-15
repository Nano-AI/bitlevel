//! Full-bleed GPU-accelerated 2D Schematic & Circuit Canvas ("Solder-Mask Flight Bench").
//!
//! Features:
//! - Green-black solder-mask PCB (`#0A1310`) with hairline drafting grid, copper perimeter rulers
//!   (`A B C …` / `1 2 3 …`), corner registration brackets, four-edge vignette, and bottom-right
//!   PCB title block
//! - 45°-chamfered copper traces (`COPPER_DIM` + `COPPER_HI` highlight at logic 0, glowing
//!   `SIG_ONE` phosphor at logic 1, tinned `SIG_BUS` with rectangular `T11` value plates)
//! - Event-driven edge-sweep transition animation in topological gate order — idle boards request
//!   zero animation frames
//! - Rectangular SMD solder pads (`6×6` input, `10×6` directional notched output) & four-corner
//!   hover/wiring brackets (zero circular dots, rings, or halos)
//! - Bidirectional Verilog ↔ hardware highlighting & VHW synth error hazard overlay
//! - Smooth macOS trackpad pan (`ScrollDelta::Pixels`), Cmd/Ctrl exponential zoom, mouse-wheel
//!   clamped zoom (`ScrollDelta::Lines`), native trackpad `on_pinch`, middle-mouse & Space+drag pan
//! - Dual wiring (drag-to-wire AND click-to-wire), wire hit-testing & right/double-click delete,
//!   single-snapshot drag undo, `Shift+drag` box selection, focus tracking, and `on_mouse_up_out`.

use crate::app::BitLevelApp;
use crate::controller::{BenchMode, default_geometry_for_kind};
use crate::gate_shapes::{self, HardwareNodeStyle, VectorPinStub};
use crate::materials::{self, Elevation};
use crate::theme;
use bitlevel_core::{
    CellKind, LogicBit, LogicVec, NodeId, PinId, PortDir, SchematicGraph, SchematicNode,
    SchematicNodeKind, Vec2, Viewport, Wire, WireId,
};
use bitlevel_curriculum::LampColor;
use gpui_kit::component::input::Position;
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// Canvas Geometry & Interaction Constants
// ---------------------------------------------------------------------------

const MIN_ZOOM: f32 = 0.35;
const MAX_ZOOM: f32 = 2.75;
const PIN_HIT_RADIUS_PX: f32 = 15.0;
const WIRE_HIT_THRESHOLD_PX: f32 = 8.0;
const GRID_SIZE: f32 = 16.0;
const MAJOR_GRID_SIZE: f32 = GRID_SIZE * 5.0; // 80 world units
const RULER_GUTTER_PX: f32 = 22.0;
const DRAG_THRESHOLD_PX: f32 = 4.0;
const WIRE_DRAG_THRESHOLD_PX: f32 = 6.0;
const STAGE_SWEEP_DELAY_MS: u64 = 40;
const MATERIALIZE_DURATION_MS: u64 = 200;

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

/// Active edge-sweep transition on a single trace.
#[derive(Debug, Clone, Copy)]
struct WireTransition {
    old_color_hex: u32,
    old_is_high: bool,
    start: Instant,
}

pub(crate) struct SchematicUiState {
    drag_mode: DragMode,
    mouse_screen: Option<Point<Pixels>>,
    canvas_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) dock_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) canvas_focus: FocusHandle,
    hovered_pin: Option<PinId>,
    hovered_node: Option<NodeId>,
    hovered_wire: Option<WireId>,
    selected_nodes: BTreeSet<NodeId>,
    selected_wire: Option<WireId>,
    space_held: bool,
    pub(crate) show_ic_popover: bool,
    placement_seq: u32,
    sim_task_gen: u64,
    /// Last-seen `(color_hex, is_high)` per wire for transition detection.
    prev_wire_states: BTreeMap<WireId, (u32, bool)>,
    /// Active edge-sweep waves (`start` may be slightly in the future for downstream depth delay).
    transitions: BTreeMap<WireId, WireTransition>,
    /// Last-seen level/mode key so switching levels resets transitions without false sweeps.
    last_graph_context: String,
    /// Last-seen VHW stable keys to detect newly materialized nodes.
    prev_stable_keys: BTreeSet<u64>,
    /// Active materialize animations for newly synthesized VHW nodes.
    node_materializations: BTreeMap<NodeId, Instant>,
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
            prev_wire_states: BTreeMap::new(),
            transitions: BTreeMap::new(),
            last_graph_context: String::new(),
            prev_stable_keys: BTreeSet::new(),
            node_materializations: BTreeMap::new(),
        }
    }
}

/// Shared per-window canvas state. The parts bay reads it for the dock bounds, the canvas focus
/// handle and the IC popover flag; both call this from `BitLevelApp::render` so the key matches.
pub(crate) fn ui_state(
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Entity<SchematicUiState> {
    window.use_keyed_state("bitlevel-schematic-ui-v2", cx, |_, cx| {
        SchematicUiState::new(cx.focus_handle())
    })
}

// ---------------------------------------------------------------------------
// Pure Coordinate, Zoom/Pan, Routing, Hit-Testing, Depth & Drafting Math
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
    let pad = 76.0;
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

/// World-space polyline for a wire: uses explicit `wire.waypoints` (e.g. from `SynthLayout` track
/// routing) when present, otherwise computes a clean Manhattan route.
fn wire_world_points(graph: &SchematicGraph, wire: &Wire) -> Option<Vec<Vec2>> {
    let p0 = graph.pin_world_pos(wire.from)?;
    let p1 = graph.pin_world_pos(wire.to)?;
    if wire.waypoints.is_empty() {
        Some(manhattan_wire_points(p0, p1))
    } else {
        let mut pts = Vec::with_capacity(wire.waypoints.len() + 2);
        pts.push(p0);
        pts.extend_from_slice(&wire.waypoints);
        pts.push(p1);
        Some(pts)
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

/// Hit-test every segment of every wire in screen space, returning the closest wire within
/// `threshold_px`.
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
        let Some(world_pts) = wire_world_points(graph, wire) else {
            continue;
        };
        let pts_screen: Vec<Vec2> = world_pts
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

/// Compute topological depth (number of combinational hops from inputs/clocks/consts) for every
/// wire so edge-sweep signal waves propagate gate-by-gate across the board.
pub(crate) fn compute_wire_depths(graph: &SchematicGraph) -> BTreeMap<WireId, u32> {
    let mut node_depth: BTreeMap<NodeId, u32> = BTreeMap::new();
    let mut out_edges: BTreeMap<NodeId, Vec<(NodeId, WireId)>> = BTreeMap::new();
    for w in &graph.wires {
        out_edges
            .entry(w.from.node)
            .or_default()
            .push((w.to.node, w.id));
    }

    let mut queue = VecDeque::new();
    for node in &graph.nodes {
        let is_source = matches!(
            node.kind,
            SchematicNodeKind::InputPort { .. }
                | SchematicNodeKind::InOutPort { .. }
                | SchematicNodeKind::ClockSource { .. }
                | SchematicNodeKind::Primitive(
                    CellKind::Const(_) | CellKind::PullUp | CellKind::PullDown | CellKind::Dff { .. } | CellKind::Dlatch
                )
        );
        if is_source {
            node_depth.insert(node.id, 0);
            queue.push_back(node.id);
        }
    }

    while let Some(u) = queue.pop_front() {
        let d = node_depth[&u];
        if d >= 10 {
            continue;
        }
        if let Some(neighbors) = out_edges.get(&u) {
            for &(v, _) in neighbors {
                let next_d = d + 1;
                if node_depth.get(&v).is_none_or(|&prev| next_d < prev) {
                    node_depth.insert(v, next_d);
                    queue.push_back(v);
                }
            }
        }
    }

    let mut wire_depths = BTreeMap::new();
    for w in &graph.wires {
        let d = node_depth.get(&w.from.node).copied().unwrap_or(0);
        wire_depths.insert(w.id, d.min(10));
    }
    wire_depths
}

/// Format an engineering drafting sheet column label (`0 -> "A"`, `1 -> "B"`, …, `26 -> "AA"`).
pub(crate) fn drafting_col_label(col_index: i32) -> String {
    if col_index < 0 {
        return format!("-{}", drafting_col_label(-col_index - 1));
    }
    let mut n = col_index;
    let mut chars = Vec::new();
    loop {
        let rem = (n % 26) as u8;
        chars.push((b'A' + rem) as char);
        n = n / 26 - 1;
        if n < 0 {
            break;
        }
    }
    chars.into_iter().rev().collect()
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
// Signal & Text Helpers (Solder-Mask Flight Bench Palette)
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
                    (theme::SIG_ZERO, false, false)
                } else {
                    (theme::SIG_BUS, true, false)
                }
            } else if v.get(0) == LogicBit::One {
                (theme::SIG_ONE, true, false)
            } else {
                (theme::SIG_ZERO, false, false)
            }
        }
        None => {
            if width > 1 {
                (theme::SIG_BUS, false, false)
            } else {
                (theme::SIG_ZERO, false, false)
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

fn paint_mono_text(
    window: &mut Window,
    cx: &mut App,
    text: impl Into<SharedString>,
    origin: Point<Pixels>,
    font_size: f32,
    weight: FontWeight,
    color: Rgba,
) {
    let s: SharedString = text.into();
    if s.is_empty() {
        return;
    }
    let clamped = font_size.max(theme::T11);
    let run = TextRun {
        len: s.len(),
        font: theme::mono_font(weight),
        color: color.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(s, px(clamped), &[run], None);
    let _ = line.paint(origin, px(clamped * 1.2), TextAlign::Left, None, window, cx);
}

/// Build a 45°-chamfered PCB copper trace polyline path from screen-space points.
/// Every 90° bend is replaced with a true 45° chamfer of `min(chamfer_px, seg/2)`.
pub(crate) fn build_chamfered_points(
    points: &[Point<Pixels>],
    chamfer_px: f32,
) -> Vec<Point<Pixels>> {
    if points.len() < 3 || chamfer_px < 1.0 {
        return points.to_vec();
    }
    let mut out = Vec::with_capacity(points.len() * 2);
    out.push(points[0]);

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

        let c = chamfer_px.min(len1 * 0.45).min(len2 * 0.45);
        if c >= 1.5 && len1 > 0.1 && len2 > 0.1 {
            out.push(point(
                px(curr.x.as_f32() - (v1x / len1) * c),
                px(curr.y.as_f32() - (v1y / len1) * c),
            ));
            out.push(point(
                px(curr.x.as_f32() + (v2x / len2) * c),
                px(curr.y.as_f32() + (v2y / len2) * c),
            ));
        } else {
            out.push(curr);
        }
    }

    out.push(*points.last().unwrap());
    out
}

/// Build a stroked GPUI [`Path`] along a 45°-chamfered PCB trace polyline.
fn build_orthogonal_path(
    points: &[Point<Pixels>],
    stroke_width: Pixels,
    chamfer_px: f32,
    dashed: bool,
) -> Option<Path<Pixels>> {
    if points.len() < 2 {
        return None;
    }
    let chamfered = build_chamfered_points(points, chamfer_px);
    let mut pb = PathBuilder::stroke(stroke_width);
    if dashed {
        pb = pb.dash_array(&[px(7.0), px(5.0)]);
    }
    pb.move_to(chamfered[0]);
    for pt in &chamfered[1..] {
        pb.line_to(*pt);
    }
    pb.build().ok()
}

/// Paint four crisp L-shaped corner brackets around `bounds` (replaces circular hover/source halos).
fn paint_corner_brackets(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    arm: f32,
    stroke_w: f32,
    color: Rgba,
) {
    let x0 = bounds.origin.x.as_f32();
    let y0 = bounds.origin.y.as_f32();
    let x1 = x0 + bounds.size.width.as_f32();
    let y1 = y0 + bounds.size.height.as_f32();
    let a = arm.max(3.0);

    let mut pb = PathBuilder::stroke(px(stroke_w.max(1.2)));
    // Top-left
    pb.move_to(point(px(x0), px(y0 + a)));
    pb.line_to(point(px(x0), px(y0)));
    pb.line_to(point(px(x0 + a), px(y0)));
    // Top-right
    pb.move_to(point(px(x1 - a), px(y0)));
    pb.line_to(point(px(x1), px(y0)));
    pb.line_to(point(px(x1), px(y0 + a)));
    // Bottom-right
    pb.move_to(point(px(x1), px(y1 - a)));
    pb.line_to(point(px(x1), px(y1)));
    pb.line_to(point(px(x1 - a), px(y1)));
    // Bottom-left
    pb.move_to(point(px(x0 + a), px(y1)));
    pb.line_to(point(px(x0), px(y1)));
    pb.line_to(point(px(x0), px(y1 - a)));

    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

/// Paint a single PCB copper/phosphor/bus trace polyline (with layered highlight/underlay).
#[allow(clippy::too_many_arguments)]
fn paint_trace_polyline(
    window: &mut Window,
    pts: &[Point<Pixels>],
    base_w: f32,
    chamfer: f32,
    color_hex: u32,
    is_active_high: bool,
    is_bus: bool,
    is_high_z: bool,
    alpha: f32,
) {
    if pts.len() < 2 {
        return;
    }

    // Active logic-1 phosphor underlay bloom
    if is_active_high
        && !is_bus
        && let Some(glow) = build_orthogonal_path(pts, px(base_w + 5.0), chamfer, false)
    {
        window.paint_path(glow, theme::rgba_hex(color_hex, 0.22 * alpha));
    }

    // Core trace stroke
    if let Some(core) = build_orthogonal_path(pts, px(base_w), chamfer, is_high_z) {
        window.paint_path(core, theme::rgba_hex(color_hex, alpha));
    }

    // Center metallic / phosphor specular core line
    if color_hex == theme::SIG_ZERO {
        if let Some(hi) = build_orthogonal_path(pts, px(1.0), chamfer, false) {
            window.paint_path(hi, theme::rgba_hex(theme::COPPER_HI, 0.35 * alpha));
        }
    } else if is_active_high && !is_bus {
        if let Some(hi) = build_orthogonal_path(pts, px(1.0), chamfer, false) {
            window.paint_path(hi, theme::rgba_hex(theme::SIG_ONE_CORE, 0.60 * alpha));
        }
    } else if is_bus
        && is_active_high
        && let Some(hi) = build_orthogonal_path(pts, px(1.0), chamfer, false)
    {
        window.paint_path(hi, theme::rgba_hex(0xFFFFFF, 0.22 * alpha));
    }
}

// ---------------------------------------------------------------------------
// Immutable Per-Frame Canvas Paint Snapshot
// ---------------------------------------------------------------------------

struct WireSweepSnapshot {
    old_color_hex: u32,
    old_is_high: bool,
    progress: f32, // 0.0 = still waiting for upstream delay, 0..1 = mid-sweep
}

struct WirePaintItem {
    points_world: Vec<Vec2>,
    width: usize,
    color_hex: u32,
    is_active_high: bool,
    is_high_z: bool,
    hovered: bool,
    selected: bool,
    bus_label: Option<String>,
    sweep: Option<WireSweepSnapshot>,
}

struct PinPaintItem {
    pin_id: PinId,
    name: String,
    dir: PortDir,
    width: usize,
    offset: Vec2,
    color_hex: u32,
}

struct NodePaintItem {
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
    verilog_highlighted: bool,
    alpha: f32,
    y_settle_px: f32,
}

struct DockGhostSnapshot {
    kind: SchematicNodeKind,
    label: String,
    world_pos: Vec2,
    node_size: Vec2,
}

struct TitleBlockInfo {
    mission_tag: String,
    codename: String,
    rev_tag: String,
}

struct CanvasPaintSnapshot {
    viewport: Viewport,
    board_alpha: f32,
    wires: Vec<WirePaintItem>,
    nodes: Vec<NodePaintItem>,
    wiring_from: Option<(PinId, Vec2)>,
    mouse_screen: Option<Point<Pixels>>,
    hovered_pin: Option<PinId>,
    selection_box: Option<(Vec2, Vec2)>,
    dock_ghost: Option<DockGhostSnapshot>,
    title_block: TitleBlockInfo,
}

fn mission_lamp_hex(lamp: LampColor) -> u32 {
    match lamp {
        LampColor::Amber => theme::AMBER,
        LampColor::Green => theme::SIG_ONE,
        LampColor::Red => theme::SIG_X,
        LampColor::Ice => theme::SIG_Z,
    }
}

fn build_paint_snapshot(
    app: &BitLevelApp,
    ui: &SchematicUiState,
    active_verilog_line: Option<u32>,
    now: Instant,
) -> CanvasPaintSnapshot {
    let ctrl = &app.controller;
    let graph = ctrl.board_graph();
    let vhw_halted = ctrl.bench_mode == BenchMode::VerilogHw && ctrl.synth_error.is_some();
    let board_alpha = if vhw_halted { 0.40 } else { 1.0 };

    let sweep_secs = theme::MOTION_SWEEP.as_secs_f32().max(0.01);

    let wires = graph
        .wires
        .iter()
        .filter_map(|w: &Wire| {
            let points_world = wire_world_points(graph, w)?;
            let val = ctrl
                .live_pin_value(w.from)
                .or_else(|| ctrl.live_pin_value(w.to));
            let (color_hex, is_active_high, is_high_z) = signal_hex_for_vec(val.as_ref(), w.width);
            let bus_label = if w.width > 1 {
                Some(gate_shapes::format_bus_pill_text(val.as_ref(), w.width))
            } else {
                None
            };
            let sweep = ui.transitions.get(&w.id).map(|tr| {
                let progress = if now <= tr.start {
                    0.0
                } else {
                    let raw = now.saturating_duration_since(tr.start).as_secs_f32() / sweep_secs;
                    theme::ease_out_cubic(raw)
                };
                WireSweepSnapshot {
                    old_color_hex: tr.old_color_hex,
                    old_is_high: tr.old_is_high,
                    progress,
                }
            });
            Some(WirePaintItem {
                points_world,
                width: w.width,
                color_hex,
                is_active_high,
                is_high_z,
                hovered: ui.hovered_wire == Some(w.id),
                selected: ui.selected_wire == Some(w.id),
                bus_label,
                sweep,
            })
        })
        .collect();

    let node_lines = if ctrl.bench_mode == BenchMode::VerilogHw {
        ctrl.synth_layout.as_ref().map(|sl| &sl.node_lines)
    } else {
        None
    };

    let mat_secs = (MATERIALIZE_DURATION_MS as f32) / 1000.0;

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
                let (color_hex, _, _) = signal_hex_for_vec(val.as_ref(), p.width);
                pins.push(PinPaintItem {
                    pin_id,
                    name: p.name.clone(),
                    dir: p.dir,
                    width: p.width,
                    offset: p.offset,
                    color_hex,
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
            let (mut live_color_hex, live_is_high, _) =
                signal_hex_for_vec(primary_val.as_ref(), primary_width);

            // Apply mission-defined annunciator lamp color on active 1-bit OutputPorts
            if let SchematicNodeKind::OutputPort { name, width: 1 } = &node.kind
                && live_is_high
                && let Some(lamp) = ctrl
                    .active_mission
                    .as_ref()
                    .and_then(|m| m.label_for(name))
                    .and_then(|pl| pl.lamp)
            {
                live_color_hex = mission_lamp_hex(lamp);
            }

            // Use mission machine port labels on board switches & annunciator lamps
            let display_label = match &node.kind {
                SchematicNodeKind::InputPort { name, .. }
                | SchematicNodeKind::OutputPort { name, .. }
                | SchematicNodeKind::InOutPort { name, .. } => ctrl.port_display_label(name),
                _ => node.label.clone(),
            };

            let live_display_val = format_compact_val(primary_val.as_ref(), primary_width);
            let is_selected =
                ctrl.selected_node == Some(node.id) || ui.selected_nodes.contains(&node.id);

            let verilog_highlighted = active_verilog_line
                .zip(node_lines.and_then(|m| m.get(&node.id)))
                .is_some_and(|(ln, &(s, e))| ln >= s && ln <= e);

            let (mat_alpha, y_settle_px) = match ui.node_materializations.get(&node.id) {
                Some(&started) => {
                    let t = theme::ease_out_cubic(
                        now.saturating_duration_since(started).as_secs_f32() / mat_secs,
                    );
                    (t, (1.0 - t) * -4.0)
                }
                None => (1.0, 0.0),
            };

            NodePaintItem {
                label: display_label,
                kind: node.kind.clone(),
                position: node.position,
                size: node.size,
                pins,
                live_display_val,
                live_color_hex,
                live_is_high,
                selected: is_selected,
                hovered: ui.hovered_node == Some(node.id),
                verilog_highlighted,
                alpha: (board_alpha * mat_alpha).clamp(0.05, 1.0),
                y_settle_px,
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

    let title_block = if let Some(mission) = &ctrl.active_mission {
        TitleBlockInfo {
            mission_tag: format!("MISSION {}", mission.level.0),
            codename: mission.codename.clone(),
            rev_tag: match ctrl.bench_mode {
                BenchMode::Build => "REV A".into(),
                BenchMode::VerilogHw => "RTL HW".into(),
                BenchMode::Firmware => "FW REV".into(),
            },
        }
    } else {
        TitleBlockInfo {
            mission_tag: format!("LEVEL {}", ctrl.active_level_id.0),
            codename: ctrl
                .active_level()
                .map(|l| l.title.to_uppercase())
                .unwrap_or_else(|| "SANDBOX".into()),
            rev_tag: "REV A".into(),
        }
    };

    CanvasPaintSnapshot {
        viewport: ctrl.viewport,
        board_alpha,
        wires,
        nodes,
        wiring_from,
        mouse_screen: ui.mouse_screen,
        hovered_pin: ui.hovered_pin,
        selection_box,
        dock_ghost,
        title_block,
    }
}

// ---------------------------------------------------------------------------
// Solder-Mask PCB Background, Rulers, Registration Marks & Title Block
// ---------------------------------------------------------------------------

fn paint_solder_mask_board(
    bounds: Bounds<Pixels>,
    snap: &CanvasPaintSnapshot,
    window: &mut Window,
    cx: &mut App,
) {
    let vp = snap.viewport;
    let origin = bounds.origin;
    let bx = origin.x.as_f32();
    let by = origin.y.as_f32();
    let bw = bounds.size.width.as_f32();
    let bh = bounds.size.height.as_f32();

    // 1. Deep solder-mask base fill
    window.paint_quad(fill(bounds, rgb(theme::MASK_DEEP)));

    // 2. Full-length hairline drafting grid (zero polka-dot quads!)
    let world_tl = screen_to_world(origin, vp, origin);
    let world_br = screen_to_world(point(px(bx + bw), px(by + bh)), vp, origin);

    // Minor hairlines (16 world units) — drawn only at zoom >= 0.9
    if vp.zoom >= 0.9 {
        let start_x = (world_tl.x / GRID_SIZE).floor() as i32;
        let end_x = (world_br.x / GRID_SIZE).ceil() as i32;
        let start_y = (world_tl.y / GRID_SIZE).floor() as i32;
        let end_y = (world_br.y / GRID_SIZE).ceil() as i32;

        if end_x - start_x <= 240 {
            for gx in start_x..=end_x {
                if gx.rem_euclid(5) == 0 {
                    continue;
                }
                let sp = world_to_screen(Vec2::new(gx as f32 * GRID_SIZE, 0.0), vp, origin);
                if sp.x.as_f32() >= bx + RULER_GUTTER_PX && sp.x.as_f32() <= bx + bw {
                    window.paint_quad(fill(
                        Bounds::new(
                            point(px(sp.x.as_f32().round()), px(by + RULER_GUTTER_PX)),
                            size(px(1.0), px((bh - RULER_GUTTER_PX).max(0.0))),
                        ),
                        rgb(theme::MASK_HAIR),
                    ));
                }
            }
        }
        if end_y - start_y <= 200 {
            for gy in start_y..=end_y {
                if gy.rem_euclid(5) == 0 {
                    continue;
                }
                let sp = world_to_screen(Vec2::new(0.0, gy as f32 * GRID_SIZE), vp, origin);
                if sp.y.as_f32() >= by + RULER_GUTTER_PX && sp.y.as_f32() <= by + bh {
                    window.paint_quad(fill(
                        Bounds::new(
                            point(px(bx + RULER_GUTTER_PX), px(sp.y.as_f32().round())),
                            size(px((bw - RULER_GUTTER_PX).max(0.0)), px(1.0)),
                        ),
                        rgb(theme::MASK_HAIR),
                    ));
                }
            }
        }
    }

    // Major hairlines (80 world units) + crisp copper cross-ticks at intersections
    let maj_start_x = (world_tl.x / MAJOR_GRID_SIZE).floor() as i32;
    let maj_end_x = (world_br.x / MAJOR_GRID_SIZE).ceil() as i32;
    let maj_start_y = (world_tl.y / MAJOR_GRID_SIZE).floor() as i32;
    let maj_end_y = (world_br.y / MAJOR_GRID_SIZE).ceil() as i32;

    if maj_end_x - maj_start_x <= 120 && maj_end_y - maj_start_y <= 120 {
        for mx in maj_start_x..=maj_end_x {
            let sp = world_to_screen(Vec2::new(mx as f32 * MAJOR_GRID_SIZE, 0.0), vp, origin);
            if sp.x.as_f32() >= bx + RULER_GUTTER_PX && sp.x.as_f32() <= bx + bw {
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(sp.x.as_f32().round()), px(by + RULER_GUTTER_PX)),
                        size(px(1.0), px((bh - RULER_GUTTER_PX).max(0.0))),
                    ),
                    rgb(theme::MASK_HAIR_MAJOR),
                ));
            }
        }
        for my in maj_start_y..=maj_end_y {
            let sp = world_to_screen(Vec2::new(0.0, my as f32 * MAJOR_GRID_SIZE), vp, origin);
            if sp.y.as_f32() >= by + RULER_GUTTER_PX && sp.y.as_f32() <= by + bh {
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(bx + RULER_GUTTER_PX), px(sp.y.as_f32().round())),
                        size(px((bw - RULER_GUTTER_PX).max(0.0)), px(1.0)),
                    ),
                    rgb(theme::MASK_HAIR_MAJOR),
                ));
            }
        }

        // Subtle copper drafting cross-ticks at major intersections
        if MAJOR_GRID_SIZE * vp.zoom >= 28.0 && (maj_end_x - maj_start_x) * (maj_end_y - maj_start_y) <= 900 {
            let tick_col = theme::rgba_hex(theme::COPPER, 0.24);
            for mx in maj_start_x..=maj_end_x {
                let sx = world_to_screen(Vec2::new(mx as f32 * MAJOR_GRID_SIZE, 0.0), vp, origin)
                    .x
                    .as_f32()
                    .round();
                if sx < bx + RULER_GUTTER_PX || sx > bx + bw {
                    continue;
                }
                for my in maj_start_y..=maj_end_y {
                    let sy = world_to_screen(Vec2::new(0.0, my as f32 * MAJOR_GRID_SIZE), vp, origin)
                        .y
                        .as_f32()
                        .round();
                    if sy < by + RULER_GUTTER_PX || sy > by + bh {
                        continue;
                    }
                    window.paint_quad(fill(
                        Bounds::new(point(px(sx - 3.0), px(sy)), size(px(7.0), px(1.0))),
                        tick_col,
                    ));
                    window.paint_quad(fill(
                        Bounds::new(point(px(sx), px(sy - 3.0)), size(px(1.0), px(7.0))),
                        tick_col,
                    ));
                }
            }
        }
    }

    // 3. Four-edge directional board vignette (120px deep) + 1px inner top bevel
    let vig = 120.0_f32.min(bw * 0.25).min(bh * 0.25);
    let dark = theme::rgba_hex(theme::SHADOW_INK, 0.44);
    let clear = theme::rgba_hex(theme::SHADOW_INK, 0.0);
    // Top vignette
    window.paint_quad(fill(
        Bounds::new(point(px(bx), px(by + RULER_GUTTER_PX)), size(px(bw), px(vig))),
        linear_gradient(
            180.0,
            linear_color_stop(dark, 0.0),
            linear_color_stop(clear, 1.0),
        ),
    ));
    // Bottom vignette
    window.paint_quad(fill(
        Bounds::new(point(px(bx), px(by + bh - vig)), size(px(bw), px(vig))),
        linear_gradient(
            0.0,
            linear_color_stop(dark, 0.0),
            linear_color_stop(clear, 1.0),
        ),
    ));
    // Left vignette
    window.paint_quad(fill(
        Bounds::new(point(px(bx + RULER_GUTTER_PX), px(by)), size(px(vig), px(bh))),
        linear_gradient(
            90.0,
            linear_color_stop(dark, 0.0),
            linear_color_stop(clear, 1.0),
        ),
    ));
    // Right vignette
    window.paint_quad(fill(
        Bounds::new(point(px(bx + bw - vig), px(by)), size(px(vig), px(bh))),
        linear_gradient(
            270.0,
            linear_color_stop(dark, 0.0),
            linear_color_stop(clear, 1.0),
        ),
    ));

    // 4. Bottom-right PCB engineering title block (260x44, drawn under parts)
    if bw >= 340.0 && bh >= 160.0 {
        let tb_w = 264.0;
        let tb_h = 44.0;
        let tb_x = bx + bw - tb_w - 14.0;
        let tb_y = by + bh - tb_h - 14.0;
        let tb = Bounds::new(point(px(tb_x), px(tb_y)), size(px(tb_w), px(tb_h)));
        let rule_col = theme::rgba_hex(theme::COPPER, 0.50);

        window.paint_quad(quad(
            tb,
            px(0.0),
            rgb(theme::MASK),
            px(1.0),
            rule_col,
            BorderStyle::Solid,
        ));
        // Horizontal row divider
        window.paint_quad(fill(
            Bounds::new(point(px(tb_x), px(tb_y + 22.0)), size(px(tb_w), px(1.0))),
            rule_col,
        ));
        // Top row vertical dividers
        window.paint_quad(fill(
            Bounds::new(point(px(tb_x + 76.0), px(tb_y)), size(px(1.0), px(22.0))),
            rule_col,
        ));
        window.paint_quad(fill(
            Bounds::new(point(px(tb_x + 196.0), px(tb_y)), size(px(1.0), px(22.0))),
            rule_col,
        ));
        // Bottom row vertical divider
        window.paint_quad(fill(
            Bounds::new(point(px(tb_x + 186.0), px(tb_y + 22.0)), size(px(1.0), px(22.0))),
            rule_col,
        ));

        window.with_content_mask(Some(ContentMask { bounds: tb }), |window| {
            paint_mono_text(
                window,
                cx,
                "BITLEVEL",
                point(px(tb_x + 7.0), px(tb_y + 4.5)),
                theme::T11,
                FontWeight::BOLD,
                rgb(theme::COPPER),
            );
            paint_mono_text(
                window,
                cx,
                snap.title_block.mission_tag.clone(),
                point(px(tb_x + 83.0), px(tb_y + 4.5)),
                theme::T11,
                FontWeight::SEMIBOLD,
                rgb(theme::SILK_DIM),
            );
            paint_mono_text(
                window,
                cx,
                snap.title_block.rev_tag.clone(),
                point(px(tb_x + 204.0), px(tb_y + 4.5)),
                theme::T11,
                FontWeight::MEDIUM,
                rgb(theme::COPPER),
            );
            paint_mono_text(
                window,
                cx,
                snap.title_block.codename.clone(),
                point(px(tb_x + 7.0), px(tb_y + 26.5)),
                theme::T11,
                FontWeight::SEMIBOLD,
                rgb(theme::SILK_DIM),
            );
            paint_mono_text(
                window,
                cx,
                "SHEET 1/1",
                point(px(tb_x + 193.0), px(tb_y + 26.5)),
                theme::T11,
                FontWeight::MEDIUM,
                rgb(theme::SILK_DIM),
            );
        });
    }

    // 5. Four 14px copper L-bracket registration marks at inner board corners
    if bw >= 120.0 && bh >= 120.0 {
        let reg_bounds = Bounds::new(
            point(px(bx + RULER_GUTTER_PX + 8.0), px(by + RULER_GUTTER_PX + 8.0)),
            size(
                px((bw - RULER_GUTTER_PX - 16.0).max(20.0)),
                px((bh - RULER_GUTTER_PX - 16.0).max(20.0)),
            ),
        );
        paint_corner_brackets(
            window,
            reg_bounds,
            14.0,
            1.4,
            theme::rgba_hex(theme::COPPER, 0.60),
        );
    }

    // 6. Copper drafting perimeter rulers (22px top & left gutters)
    let rule_border = theme::rgba_hex(theme::COPPER, 0.50);
    // Top gutter
    window.paint_quad(fill(
        Bounds::new(point(px(bx), px(by)), size(px(bw), px(RULER_GUTTER_PX))),
        rgb(theme::MASK),
    ));
    window.paint_quad(fill(
        Bounds::new(
            point(px(bx), px(by + RULER_GUTTER_PX - 1.0)),
            size(px(bw), px(1.0)),
        ),
        rule_border,
    ));
    // Left gutter
    window.paint_quad(fill(
        Bounds::new(point(px(bx), px(by)), size(px(RULER_GUTTER_PX), px(bh))),
        rgb(theme::MASK),
    ));
    window.paint_quad(fill(
        Bounds::new(
            point(px(bx + RULER_GUTTER_PX - 1.0), px(by)),
            size(px(1.0), px(bh)),
        ),
        rule_border,
    ));

    // Top ruler ticks & column labels (A, B, C, ...)
    let show_minor_ticks = GRID_SIZE * vp.zoom >= 10.0;
    let minor_tick_col = theme::rgba_hex(theme::COPPER, 0.45);
    if show_minor_ticks {
        let sx0 = (world_tl.x / GRID_SIZE).floor() as i32;
        let sx1 = (world_br.x / GRID_SIZE).ceil() as i32;
        if sx1 - sx0 <= 240 {
            for gx in sx0..=sx1 {
                if gx.rem_euclid(5) == 0 {
                    continue;
                }
                let sx = world_to_screen(Vec2::new(gx as f32 * GRID_SIZE, 0.0), vp, origin)
                    .x
                    .as_f32()
                    .round();
                if sx > bx + RULER_GUTTER_PX && sx < bx + bw {
                    window.paint_quad(fill(
                        Bounds::new(
                            point(px(sx), px(by + RULER_GUTTER_PX - 5.0)),
                            size(px(1.0), px(4.0)),
                        ),
                        minor_tick_col,
                    ));
                }
            }
        }
    }
    if maj_end_x - maj_start_x <= 100 {
        for mx in maj_start_x..=maj_end_x {
            let sx = world_to_screen(Vec2::new(mx as f32 * MAJOR_GRID_SIZE, 0.0), vp, origin)
                .x
                .as_f32()
                .round();
            if sx > bx + RULER_GUTTER_PX + 2.0 && sx < bx + bw - 14.0 {
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(sx), px(by + RULER_GUTTER_PX - 9.0)),
                        size(px(1.0), px(8.0)),
                    ),
                    rgb(theme::COPPER),
                ));
                if MAJOR_GRID_SIZE * vp.zoom >= 26.0 {
                    paint_mono_text(
                        window,
                        cx,
                        drafting_col_label(mx),
                        point(px(sx + 4.0), px(by + 3.5)),
                        theme::T11,
                        FontWeight::MEDIUM,
                        rgb(theme::COPPER),
                    );
                }
            }
        }
    }

    // Left ruler ticks & row labels (1, 2, 3, ...)
    if show_minor_ticks {
        let sy0 = (world_tl.y / GRID_SIZE).floor() as i32;
        let sy1 = (world_br.y / GRID_SIZE).ceil() as i32;
        if sy1 - sy0 <= 200 {
            for gy in sy0..=sy1 {
                if gy.rem_euclid(5) == 0 {
                    continue;
                }
                let sy = world_to_screen(Vec2::new(0.0, gy as f32 * GRID_SIZE), vp, origin)
                    .y
                    .as_f32()
                    .round();
                if sy > by + RULER_GUTTER_PX && sy < by + bh {
                    window.paint_quad(fill(
                        Bounds::new(
                            point(px(bx + RULER_GUTTER_PX - 5.0), px(sy)),
                            size(px(4.0), px(1.0)),
                        ),
                        minor_tick_col,
                    ));
                }
            }
        }
    }
    if maj_end_y - maj_start_y <= 100 {
        for my in maj_start_y..=maj_end_y {
            let sy = world_to_screen(Vec2::new(0.0, my as f32 * MAJOR_GRID_SIZE), vp, origin)
                .y
                .as_f32()
                .round();
            if sy > by + RULER_GUTTER_PX + 2.0 && sy < by + bh - 14.0 {
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(bx + RULER_GUTTER_PX - 9.0), px(sy)),
                        size(px(8.0), px(1.0)),
                    ),
                    rgb(theme::COPPER),
                ));
                if MAJOR_GRID_SIZE * vp.zoom >= 26.0 {
                    paint_mono_text(
                        window,
                        cx,
                        format!("{}", my + 1),
                        point(px(bx + 3.0), px(sy + 3.0)),
                        theme::T11,
                        FontWeight::MEDIUM,
                        rgb(theme::COPPER),
                    );
                }
            }
        }
    }

    // Top-left ruler corner junction plate
    window.paint_quad(quad(
        Bounds::new(
            point(px(bx), px(by)),
            size(px(RULER_GUTTER_PX), px(RULER_GUTTER_PX)),
        ),
        px(0.0),
        rgb(theme::MASK),
        px(1.0),
        rule_border,
        BorderStyle::Solid,
    ));
    // 1px inner top bevel line along board frame
    window.paint_quad(fill(
        Bounds::new(point(px(bx), px(by)), size(px(bw), px(1.0))),
        theme::rgba_hex(0xFFFFFF, 0.04),
    ));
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

    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        // 1. Green-black solder-mask PCB, hairline grid, vignette, title block & copper rulers
        paint_solder_mask_board(bounds, snap, window, cx);

        // 2. 45°-Chamfered Copper Traces + Event-Driven Edge-Sweep Waves + Bus Readout Plates
        for wire in &snap.wires {
            let screen_pts: Vec<Point<Pixels>> = wire
                .points_world
                .iter()
                .map(|&p| world_to_screen(p, vp, origin))
                .collect();
            let is_bus = wire.width > 1;
            let base_w = if is_bus { 4.0 } else { 2.2 } * vp.zoom.clamp(0.65, 1.5);
            let chamfer = 8.0 * vp.zoom;

            // Hover / selection highlight halo
            if wire.selected || wire.hovered {
                let hi_col = if wire.selected {
                    theme::AMBER
                } else {
                    theme::SILK
                };
                if let Some(hi_path) =
                    build_orthogonal_path(&screen_pts, px(base_w + 5.5), chamfer, false)
                {
                    window.paint_path(hi_path, theme::rgba_hex(hi_col, 0.28 * snap.board_alpha));
                }
            }

            let target_col = if wire.selected {
                theme::AMBER
            } else {
                wire.color_hex
            };

            if let Some(sweep) = &wire.sweep {
                // Draw full trace in the previous signal color
                paint_trace_polyline(
                    window,
                    &screen_pts,
                    base_w,
                    chamfer,
                    sweep.old_color_hex,
                    sweep.old_is_high,
                    is_bus,
                    false,
                    snap.board_alpha,
                );
                // Overdraw leading prefix from driver -> sink in the new color
                if sweep.progress > 0.0 {
                    let chamfered = build_chamfered_points(&screen_pts, chamfer);
                    let prefix = gate_shapes::sample_polyline_prefix(&chamfered, sweep.progress);
                    if prefix.len() >= 2 {
                        paint_trace_polyline(
                            window,
                            &prefix,
                            base_w,
                            0.0,
                            target_col,
                            wire.is_active_high,
                            is_bus,
                            wire.is_high_z,
                            snap.board_alpha,
                        );
                        // Bright leading-edge wave crest (crisp 6px square spark at sweep head)
                        if let Some(&tip) = prefix.last() {
                            let tip_col = if wire.is_active_high {
                                theme::SIG_ONE_CORE
                            } else {
                                theme::COPPER_HI
                            };
                            let s = (base_w + 2.5).clamp(4.0, 8.0);
                            window.paint_quad(quad(
                                Bounds::new(
                                    point(px(tip.x.as_f32() - s * 0.5), px(tip.y.as_f32() - s * 0.5)),
                                    size(px(s), px(s)),
                                ),
                                px(1.0),
                                theme::rgba_hex(tip_col, 0.90 * snap.board_alpha),
                                px(0.0),
                                transparent_black(),
                                BorderStyle::Solid,
                            ));
                        }
                    }
                }
            } else {
                paint_trace_polyline(
                    window,
                    &screen_pts,
                    base_w,
                    chamfer,
                    target_col,
                    wire.is_active_high,
                    is_bus,
                    wire.is_high_z,
                    snap.board_alpha,
                );
            }

            // Crisp rectangular multi-bit bus readout plate (`0x5A`)
            if let Some(label) = &wire.bus_label {
                gate_shapes::paint_bus_value_pill(
                    &screen_pts,
                    label,
                    target_col,
                    vp.zoom,
                    window,
                    cx,
                );
            }
        }

        // 3. Chamfered Rubber-Band Preview while Wiring
        if let Some((src_pin, src_world)) = snap.wiring_from {
            let valid_snap = snap
                .hovered_pin
                .filter(|&hp| hp != src_pin && hp.node != src_pin.node);
            let target_screen = valid_snap
                .and_then(|hp| {
                    snap.nodes
                        .iter()
                        .find(|n| n.pins.first().is_some_and(|p| p.pin_id.node == hp.node))
                        .and_then(|n| {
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
                    theme::SIG_ONE
                } else if same_node_hover {
                    theme::SIG_X
                } else {
                    theme::AMBER
                };
                if let Some(path) =
                    build_orthogonal_path(&route_screen, px(2.2), 8.0 * vp.zoom, true)
                {
                    window.paint_path(path, rgb(preview_col));
                }
            }
        }

        // 4. Physical Vector Hardware Nodes & Rectangular SMD Solder Pads
        for node in &snap.nodes {
            paint_node(node, snap, vp, origin, window, cx);
        }

        // 5. Snapping Translucent Vector Ghost during Parts-Bay-to-Canvas Drag-and-Drop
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

        // 6. Shift+Drag Box-Selection Marquee
        if let Some((a, b)) = snap.selection_box {
            let sa = world_to_screen(a, vp, origin);
            let sb = world_to_screen(b, vp, origin);
            let x0 = sa.x.as_f32().min(sb.x.as_f32());
            let y0 = sa.y.as_f32().min(sb.y.as_f32());
            let x1 = sa.x.as_f32().max(sb.x.as_f32());
            let y1 = sa.y.as_f32().max(sb.y.as_f32());
            window.paint_quad(quad(
                Bounds::new(point(px(x0), px(y0)), size(px(x1 - x0), px(y1 - y0))),
                px(2.0),
                theme::rgba_hex(theme::AMBER, 0.12),
                px(1.2),
                rgb(theme::AMBER),
                BorderStyle::Solid,
            ));
        }
    });
}

/// Paint a rectangular SMD pad (input: 6×6 square; output/inout: 10×6 notched directional polygon).
fn paint_smd_pad(
    window: &mut Window,
    center: Point<Pixels>,
    dir: PortDir,
    fill_hex: u32,
    zoom: f32,
    alpha: f32,
) {
    let z = zoom.clamp(0.70, 1.40);
    let cx = center.x.as_f32();
    let cy = center.y.as_f32();

    match dir {
        PortDir::Input => {
            let s = 6.0 * z;
            let rect = Bounds::new(
                point(px(cx - s * 0.5), px(cy - s * 0.5)),
                size(px(s), px(s)),
            );
            window.paint_quad(quad(
                rect,
                px(1.0),
                theme::rgba_hex(fill_hex, alpha),
                px(1.0),
                theme::rgba_hex(theme::SHADOW_INK, alpha),
                BorderStyle::Solid,
            ));
        }
        PortDir::Output | PortDir::InOut => {
            let w = 10.0 * z;
            let h = 6.0 * z;
            let notch = 2.0 * z;
            let x0 = cx - w * 0.5;
            let y0 = cy - h * 0.5;
            let x1 = cx + w * 0.5;
            let y1 = cy + h * 0.5;
            // Pointed directional SMD pad (arrow-chamfer pointing right along signal flow)
            let pts = [
                point(px(x0), px(y0)),
                point(px(x1 - notch), px(y0)),
                point(px(x1), px(cy)),
                point(px(x1 - notch), px(y1)),
                point(px(x0), px(y1)),
            ];
            let mut fill_pb = PathBuilder::fill();
            fill_pb.add_polygon(&pts, true);
            if let Ok(path) = fill_pb.build() {
                window.paint_path(path, theme::rgba_hex(fill_hex, alpha));
            }
            let mut stroke_pb = PathBuilder::stroke(px(1.0));
            stroke_pb.add_polygon(&pts, true);
            if let Ok(path) = stroke_pb.build() {
                window.paint_path(path, theme::rgba_hex(theme::SHADOW_INK, alpha));
            }
        }
    }
}

fn paint_node(
    node: &NodePaintItem,
    snap: &CanvasPaintSnapshot,
    vp: Viewport,
    origin: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let tl_raw = world_to_screen(node.position, vp, origin);
    let tl = point(tl_raw.x, px(tl_raw.y.as_f32() + node.y_settle_px));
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
        alpha: node.alpha,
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

    // Bidirectional Verilog source-line highlight: crisp AMBER brackets around matching gate
    if node.verilog_highlighted {
        let pad = 6.0 * vp.zoom.clamp(0.75, 1.3);
        let bracket_bounds = Bounds::new(
            point(px(tl.x.as_f32() - pad), px(tl.y.as_f32() - pad)),
            size(px(w + pad * 2.0), px(h + pad * 2.0)),
        );
        paint_corner_brackets(
            window,
            bracket_bounds,
            (9.0 * vp.zoom).clamp(6.0, 14.0),
            2.0,
            rgb(theme::AMBER),
        );
    }

    // Paint rectangular SMD solder pads, corner hover/wiring brackets, and DIP IC pin labels
    let is_dip_ic = matches!(
        gate_shapes::classify_silhouette(&node.kind),
        gate_shapes::HardwareSilhouetteKind::DipIc
    );

    for pin in &node.pins {
        let p_world = Vec2::new(
            node.position.x + pin.offset.x,
            node.position.y + pin.offset.y,
        );
        let sp_raw = world_to_screen(p_world, vp, origin);
        let sp = point(sp_raw.x, px(sp_raw.y.as_f32() + node.y_settle_px));
        let is_hovered = snap.hovered_pin == Some(pin.pin_id);
        let is_wiring_src = snap.wiring_from.is_some_and(|(src, _)| src == pin.pin_id);
        let is_invalid_target = is_hovered
            && snap
                .wiring_from
                .is_some_and(|(src, _)| src != pin.pin_id && src.node == pin.pin_id.node);

        // Pin hover / wiring source: four 4px corner brackets (replaces circular rings!)
        if is_hovered || is_wiring_src {
            let half = 8.0 * vp.zoom.clamp(0.75, 1.3);
            let bracket_col = if is_invalid_target {
                theme::SIG_X
            } else if is_wiring_src {
                theme::AMBER
            } else {
                theme::SIG_ONE
            };
            let b = Bounds::new(
                point(px(sp.x.as_f32() - half), px(sp.y.as_f32() - half)),
                size(px(half * 2.0), px(half * 2.0)),
            );
            paint_corner_brackets(window, b, 4.5, 1.6, rgb(bracket_col));
        }

        // Rectangular SMD solder pad (gold at logic 0, energized signal color when live)
        let pad_fill = if pin.color_hex == theme::SIG_ZERO {
            theme::PIN_GOLD
        } else {
            pin.color_hex
        };
        paint_smd_pad(window, sp, pin.dir, pad_fill, vp.zoom, node.alpha);

        // Inner pin silkscreen labels for multi-pin DIP ICs (>= 11px floor; hidden below zoom 0.78)
        if is_dip_ic && vp.zoom >= 0.78 {
            let label = if pin.width > 1 {
                format!("{}[{}]", pin.name, pin.width)
            } else {
                pin.name.clone()
            };
            let font_sz = (11.0 * vp.zoom.clamp(0.95, 1.2)).max(theme::T11);
            let inset = (w * 0.12).max(9.0 * vp.zoom);
            if pin.offset.x <= 1.0 {
                let extra = if pin.name.eq_ignore_ascii_case("clk") {
                    7.0 * vp.zoom
                } else {
                    0.0
                };
                paint_mono_text(
                    window,
                    cx,
                    label,
                    point(
                        px(sp.x.as_f32() + inset + extra),
                        px(sp.y.as_f32() - font_sz * 0.58),
                    ),
                    font_sz,
                    FontWeight::MEDIUM,
                    theme::rgba_hex(theme::SILK_DIM, node.alpha),
                );
            } else if (pin.offset.x - node.size.x).abs() <= 1.5 {
                let approx_w = (label.len() as f32) * font_sz * 0.62;
                paint_mono_text(
                    window,
                    cx,
                    label,
                    point(
                        px(sp.x.as_f32() - approx_w - inset),
                        px(sp.y.as_f32() - font_sz * 0.58),
                    ),
                    font_sz,
                    FontWeight::MEDIUM,
                    theme::rgba_hex(theme::SILK_DIM, node.alpha),
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Compact Hover Readout Model & Overlay
// ---------------------------------------------------------------------------

/// Structured live readout displayed in the compact Hover Readout Plate.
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

/// Build the live Pin/Wire/Node hover readout data.
pub(crate) fn describe_hover_target(
    ctrl: &crate::controller::GameController,
    hovered_pin: Option<PinId>,
    hovered_node: Option<NodeId>,
    hovered_wire: Option<WireId>,
) -> Option<HoverReadout> {
    if let Some(pin_id) = hovered_pin {
        let node = ctrl.board_graph().node(pin_id.node)?;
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
            Some(_) => "Release or click to wire",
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
        let wire = ctrl.board_graph().wires.iter().find(|w| w.id == wire_id)?;
        let val = ctrl
            .live_pin_value(wire.from)
            .or_else(|| ctrl.live_pin_value(wire.to));
        let (accent_hex, _, _) = signal_hex_for_vec(val.as_ref(), wire.width);
        let src_name = ctrl
            .board_graph()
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
    let node = ctrl.board_graph().node(node_id)?;
    let (kind_tag, title, width_bits, val, action_hint) = match &node.kind {
        SchematicNodeKind::InputPort { name, width } => (
            "INPUT",
            ctrl.port_display_label(name),
            *width,
            ctrl.input_port_states
                .get(name)
                .cloned()
                .or_else(|| ctrl.live_pin_value(PinId { node: node.id, index: 0 })),
            "Click to toggle 0/1",
        ),
        SchematicNodeKind::InOutPort { name, width, .. } => (
            "INOUT",
            ctrl.port_display_label(name),
            *width,
            ctrl.input_port_states
                .get(name)
                .cloned()
                .or_else(|| ctrl.live_pin_value(PinId { node: node.id, index: 0 })),
            "Click to toggle",
        ),
        SchematicNodeKind::OutputPort { name, width } => (
            "OUTPUT",
            ctrl.port_display_label(name),
            *width,
            ctrl.live_pin_value(PinId { node: node.id, index: 0 }),
            "Annunciator output",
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
            let hint = if ctrl.bench_mode == BenchMode::VerilogHw {
                "Click to jump to Verilog source"
            } else {
                "Drag to move · Del/R-click delete"
            };
            (
                tag,
                format!("{} {}", gate_shapes::dock_tile_label(&node.kind), node.label),
                out_val.as_ref().map_or(1, LogicVec::width),
                out_val,
                hint,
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
        materials::panel(Elevation::Floating)
            .absolute()
            .top(px(32.0))
            .right(px(14.0))
            .h_flex()
            .items_center()
            .gap_2()
            .px_2p5()
            .py_1()
            .border_color(rgb(info.accent_hex))
            .child(
                div()
                    .w(px(4.0))
                    .h(px(14.0))
                    .rounded(px(1.0))
                    .flex_shrink_0()
                    .bg(rgb(info.accent_hex)),
            )
            .child(
                div()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(theme::T11))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::INK))
                    .child(format!(
                        "{} · {}b · {} {}",
                        info.title, info.width_bits, info.value_text, info.state_label
                    )),
            )
            .child(
                div()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(theme::T11))
                    .text_color(rgb(theme::INK_3))
                    .child(info.action_hint),
            ),
    )
}

// ---------------------------------------------------------------------------
// Docked Bottom-Left Board Controls Cluster (32px Raised Steel Plates)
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
            .h(px(26.0))
            .px_2()
            .min_w(px(28.0))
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
                .border_color(rgb(theme::SIG_ONE))
                .text_color(rgb(theme::SIG_ONE));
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

    materials::panel(Elevation::Raised)
        .absolute()
        .bottom(px(14.0))
        .left(px(RULER_GUTTER_PX + 12.0))
        .h(px(34.0))
        .px_1p5()
        .h_flex()
        .items_center()
        .gap_1()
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
                .font_family(theme::FONT_MONO)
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
        .child(mini_btn("flt-fit", "FIT".into(), false, true).on_click(cx.listener(
            move |app, _, _, cx| {
                let bounds = ui_fit.read(cx).canvas_bounds.get();
                app.controller.viewport =
                    compute_fit_viewport(app.controller.board_graph(), bounds.size);
                cx.notify();
            },
        )))
        .child(div().w(px(1.0)).h(px(16.0)).mx_0p5().bg(rgb(theme::STEEL_500)))
        .child(undo_btn)
        .child(redo_btn)
        .child(div().w(px(1.0)).h(px(16.0)).mx_0p5().bg(rgb(theme::STEEL_500)))
        .child(mini_btn("flt-step", "⏭".into(), false, true).on_click(cx.listener(
            |app, _, _, cx| {
                app.controller.step_clock();
                cx.notify();
            },
        )))
        .child(run_btn)
}

fn render_wiring_chip(app: &BitLevelApp, cx: &mut Context<BitLevelApp>) -> Option<impl IntoElement> {
    let src_pin = app.controller.wiring_from_pin?;
    let node = app.controller.board_graph().node(src_pin.node)?;
    let pin_name = node
        .pins
        .get(src_pin.index as usize)
        .map(|p| p.name.as_str())
        .unwrap_or("pin");

    Some(
        materials::panel(Elevation::Floating)
            .absolute()
            .top(px(32.0))
            .left(px(RULER_GUTTER_PX + 12.0))
            .h_flex()
            .items_center()
            .gap_2()
            .px_2p5()
            .py_1()
            .border_color(rgb(theme::AMBER))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .w(px(4.0))
                    .h(px(14.0))
                    .rounded(px(1.0))
                    .bg(rgb(theme::AMBER)),
            )
            .child(
                div()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(theme::T11))
                    .text_color(rgb(theme::INK))
                    .child(format!("WIRE {}.{} → TARGET PIN (ESC)", node.label, pin_name)),
            )
            .child(
                theme::icon_toggle_btn("sch-cancel-wire", "×", false)
                    .h(px(22.0))
                    .min_w(px(22.0))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.controller.wiring_from_pin = None;
                        cx.notify();
                    })),
            ),
    )
}

fn render_synth_hazard_overlay(app: &BitLevelApp) -> Option<impl IntoElement> {
    if app.controller.bench_mode != BenchMode::VerilogHw {
        return None;
    }
    let err = app.controller.synth_error.as_ref()?;
    let first_line = err.lines().next().unwrap_or(err.as_str());
    Some(
        div()
            .absolute()
            .top(px(RULER_GUTTER_PX + 8.0))
            .left(px(RULER_GUTTER_PX + 12.0))
            .right(px(14.0))
            .child(materials::hazard_bar(format!("SYNTH HALTED · {first_line}"))),
    )
}

// ---------------------------------------------------------------------------
// Public Entry Point
// ---------------------------------------------------------------------------

/// Render the Solder-Mask Flight Bench Schematic PCB Canvas with drafting rulers, 45° chamfered
/// copper traces, edge-sweep transition waves, bidirectional Verilog highlighting, and docked
/// board controls.
pub fn render(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let ui_state = ui_state(window, cx);
    let now = Instant::now();

    // 1. Prune selections, detect wire signal transitions for edge-sweep, and detect VHW node materializations
    let needs_anim_frame = {
        let ctrl = &app.controller;
        let graph = ctrl.board_graph();
        let valid_ids: BTreeSet<NodeId> = graph.nodes.iter().map(|n| n.id).collect();
        let valid_wires: BTreeSet<WireId> = graph.wires.iter().map(|w| w.id).collect();
        let context_key = format!("{}::{:?}", ctrl.active_level_id.0, ctrl.bench_mode);
        let reduce_motion = theme::reduce_motion();

        let mut current_wire_states: BTreeMap<WireId, (u32, bool)> = BTreeMap::new();
        for w in &graph.wires {
            let val = ctrl
                .live_pin_value(w.from)
                .or_else(|| ctrl.live_pin_value(w.to));
            let (col, is_high, _) = signal_hex_for_vec(val.as_ref(), w.width);
            current_wire_states.insert(w.id, (col, is_high));
        }
        let wire_depths = compute_wire_depths(graph);

        let vhw_keys: Option<&BTreeMap<NodeId, u64>> = if ctrl.bench_mode == BenchMode::VerilogHw {
            ctrl.synth_layout.as_ref().map(|sl| &sl.stable_keys)
        } else {
            None
        };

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

            if s.last_graph_context != context_key {
                s.last_graph_context = context_key;
                s.prev_wire_states = current_wire_states;
                s.transitions.clear();
                s.node_materializations.clear();
                s.prev_stable_keys = vhw_keys
                    .map(|m| m.values().copied().collect())
                    .unwrap_or_default();
                return false;
            }

            // Detect signal transitions on existing wires -> enqueue topological edge-sweep waves
            if !reduce_motion {
                for (&wid, &(new_col, new_high)) in &current_wire_states {
                    if let Some(&(old_col, old_high)) = s.prev_wire_states.get(&wid)
                        && (old_col != new_col || old_high != new_high)
                    {
                        let depth = wire_depths.get(&wid).copied().unwrap_or(0) as u64;
                        let start = now + Duration::from_millis(depth * STAGE_SWEEP_DELAY_MS);
                        s.transitions.insert(
                            wid,
                            WireTransition {
                                old_color_hex: old_col,
                                old_is_high: old_high,
                                start,
                            },
                        );
                    }
                }
            }
            s.prev_wire_states = current_wire_states;

            // Prune finished or removed wire transitions
            s.transitions.retain(|wid, tr| {
                valid_wires.contains(wid) && now < tr.start + theme::MOTION_SWEEP
            });

            // Detect newly synthesized nodes in VHW mode for 200ms materialize animation
            if let Some(keys) = vhw_keys {
                if !reduce_motion && !s.prev_stable_keys.is_empty() {
                    for (&nid, &key) in keys {
                        if !s.prev_stable_keys.contains(&key) {
                            s.node_materializations.entry(nid).or_insert(now);
                        }
                    }
                }
                s.prev_stable_keys = keys.values().copied().collect();
            } else {
                s.prev_stable_keys.clear();
                s.node_materializations.clear();
            }
            let mat_dur = Duration::from_millis(MATERIALIZE_DURATION_MS);
            s.node_materializations
                .retain(|nid, started| valid_ids.contains(nid) && now < *started + mat_dur);

            !s.transitions.is_empty() || !s.node_materializations.is_empty()
        })
    };

    // Event-driven animation: ONLY request a next frame while a sweep or materialize is active!
    if needs_anim_frame {
        window.request_animation_frame();
    }

    // Active Verilog editor line (1-based) for bidirectional source -> gate highlighting
    let active_verilog_line = if app.controller.bench_mode == BenchMode::VerilogHw {
        Some(app.verilog_editor.read(cx).cursor_position().line + 1)
    } else {
        None
    };

    let snapshot = build_paint_snapshot(app, ui_state.read(cx), active_verilog_line, now);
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
        .bg(rgb(theme::MASK_DEEP))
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

                // 1. Pin hit has top priority (drag-to-wire AND click-to-wire)
                let editable = app.controller.board_is_editable();
                if let Some(pin_id) = hit_test_pin(
                    app.controller.board_graph(),
                    ev.position,
                    vp,
                    bounds.origin,
                    PIN_HIT_RADIUS_PX,
                )
                .filter(|_| editable)
                {
                    if let Some(src_pin) = app.controller.wiring_from_pin {
                        if src_pin == pin_id {
                            app.controller.wiring_from_pin = None;
                            ui_down.update(cx, |s, _| s.drag_mode = DragMode::None);
                        } else if app.controller.connect_pins(src_pin, pin_id).is_some() {
                            app.controller.wiring_from_pin = None;
                            ui_down.update(cx, |s, _| s.drag_mode = DragMode::None);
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
                if let Some(node_id) = hit_test_node(app.controller.board_graph(), world_pt) {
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
                            app.controller.board_graph().node(id).map(|n| {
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

                // 4. Wire hit: select wire, or double-click wire to delete immediately
                if let Some(wire_id) = hit_test_wire(
                    app.controller.board_graph(),
                    ev.position,
                    vp,
                    bounds.origin,
                    WIRE_HIT_THRESHOLD_PX,
                ) {
                    app.controller.selected_node = None;
                    if ev.click_count >= 2 && editable {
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

                // 5. Empty canvas: Shift+drag starts Box-Selection Marquee; plain drag pans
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
                if !app.controller.board_is_editable() {
                    return;
                }

                let bounds = ui_right.read(cx).canvas_bounds.get();
                let vp = app.controller.viewport;

                if let Some(wire_id) = hit_test_wire(
                    app.controller.board_graph(),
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
                if let Some(node_id) = hit_test_node(app.controller.board_graph(), world_pt) {
                    let deletable = app
                        .controller
                        .board_graph()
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
                app.controller.board_graph(),
                ev.position,
                vp,
                bounds.origin,
                PIN_HIT_RADIUS_PX,
            );
            let world_pt = screen_to_world(ev.position, vp, bounds.origin);
            let hovered_node = if hovered_pin.is_some() {
                None
            } else {
                hit_test_node(app.controller.board_graph(), world_pt)
            };
            let hovered_wire = if hovered_pin.is_some() || hovered_node.is_some() {
                None
            } else {
                hit_test_wire(
                    app.controller.board_graph(),
                    ev.position,
                    vp,
                    bounds.origin,
                    WIRE_HIT_THRESHOLD_PX,
                )
            };

            let mut needs_redraw = app.controller.wiring_from_pin.is_some();
            let editable = app.controller.board_is_editable();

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
                        if editable && (moved || dist > DRAG_THRESHOLD_PX) {
                            if !moved {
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
                            nodes_in_world_rect(app.controller.board_graph(), start_world, world_pt);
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
        // Mouse up (Left): finish drag-wiring, toggle INPUT switch, or jump to Verilog source line
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |app, ev: &MouseUpEvent, window, cx| {
                let bounds = ui_up.read(cx).canvas_bounds.get();
                let drag = ui_up.update(cx, |s, _| {
                    std::mem::replace(&mut s.drag_mode, DragMode::None)
                });

                match drag {
                    DragMode::Wiring { from, dragged, .. } => {
                        if dragged {
                            if let Some(target) = hit_test_pin(
                                app.controller.board_graph(),
                                ev.position,
                                app.controller.viewport,
                                bounds.origin,
                                PIN_HIT_RADIUS_PX,
                            ) && target != from
                                && app.controller.board_is_editable()
                            {
                                app.controller.connect_pins(from, target);
                            }
                            app.controller.wiring_from_pin = None;
                            cx.notify();
                        }
                    }
                    DragMode::DraggingNodes {
                        primary_node,
                        moved: false,
                        ..
                    } => {
                        let is_input = app.controller.board_graph().node(primary_node).is_some_and(|n| {
                            matches!(
                                n.kind,
                                SchematicNodeKind::InputPort { .. }
                                    | SchematicNodeKind::InOutPort { .. }
                            )
                        });
                        if is_input {
                            app.controller.toggle_input_pin(primary_node);
                            cx.notify();
                        } else if app.controller.bench_mode == BenchMode::VerilogHw
                            && let Some(&(start_line, _)) = app
                                .controller
                                .synth_layout
                                .as_ref()
                                .and_then(|sl| sl.node_lines.get(&primary_node))
                        {
                            // Bidirectional link: clicking a synthesized gate jumps the Verilog editor to its source line
                            let target_pos = Position::new(start_line.saturating_sub(1), 0);
                            app.verilog_editor.update(cx, |ed, cx| {
                                ed.set_cursor_position(target_pos, window, cx);
                            });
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
        // Pointer released outside canvas bounds: guarantee drags NEVER get stuck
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
                "backspace" | "delete" if app.controller.board_is_editable() => {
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

    // Outer wrapper captures Parts-Bay-to-Canvas drag move & drop seamlessly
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
        .bg(rgb(theme::MASK_DEEP))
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
                if !app.controller.board_is_editable() {
                    cx.notify();
                    return;
                }
                let (canvas_bounds, dock_bounds, seq) = ui_dock_up.update(cx, |s, _| {
                    let seq = s.placement_seq;
                    s.placement_seq = s.placement_seq.wrapping_add(1);
                    (s.canvas_bounds.get(), s.dock_bounds.get(), seq)
                });
                let lib = app.controller.build_component_library();
                let (node_size, _) = default_geometry_for_kind(&drag.kind, &lib);

                if drag.is_dragging {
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
                    let pos = next_placement_world_pos(app.controller.viewport, canvas_bounds, seq);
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
        .child(render_floating_controls(app, ui_state, cx))
        .children(render_wiring_chip(app, cx))
        .children(render_synth_hazard_overlay(app))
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

        let wheel = apply_scroll_event(vp, ScrollDelta::Lines(point(0.0, 2.0)), cursor, origin, false);
        assert!((wheel.zoom - 1.12_f32.powi(2)).abs() < 1e-4);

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
    fn chamfered_copper_trace_inserts_45_degree_corners() {
        let pts = vec![
            point(px(0.0), px(0.0)),
            point(px(100.0), px(0.0)),
            point(px(100.0), px(100.0)),
        ];
        let chamfered = build_chamfered_points(&pts, 8.0);
        assert_eq!(chamfered.len(), 4);
        assert_eq!(chamfered[1], point(px(92.0), px(0.0)));
        assert_eq!(chamfered[2], point(px(100.0), px(8.0)));
    }

    #[::core::prelude::v1::test]
    fn drafting_column_labels_cover_single_multi_and_negative_indices() {
        assert_eq!(drafting_col_label(0), "A");
        assert_eq!(drafting_col_label(25), "Z");
        assert_eq!(drafting_col_label(26), "AA");
        assert_eq!(drafting_col_label(-1), "-A");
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
            .board_graph()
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
