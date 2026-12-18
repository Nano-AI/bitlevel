//! The board: a flat, zoomable schematic canvas where the player builds.
//!
//! - Flat solder-mask board with a faint grid that scales with zoom (no rulers or title block)
//! - Inputs are slide switches (click to flip), outputs are round lamps, gates are flat ANSI shapes;
//!   port names sit beside the part so they are never truncated
//! - Copper wires at 0, green at 1, a short bright pulse travels along a wire when its value changes
//!   (topological order, idle boards request zero frames, `theme::reduce_motion()` disables it)
//! - Undriven / unknown signals are neutral grey; red only for real contention (two drivers on a pin)
//! - The mission machine (`board_device`) sits on the board right of the outputs; outputs become its
//!   terminals so the player wires straight into it
//! - Pan: scroll / two-finger, Space-drag, middle-drag. Zoom: pinch, Cmd-scroll, Cmd= / Cmd-,
//!   Cmd0 fits. Wiring by drag or click-click.
//! - Selection (spec 8g): click selects one (and opens its properties card when it has settings),
//!   Shift-click adds/removes, drag on empty board box-selects, Delete removes, Esc clears;
//!   double-click runs the node's main action (`board_overlays`).

use crate::app::{BitLevelApp, FullscreenTarget};
use crate::board_device::{self, DeviceSnapshot};
use crate::controller::{BenchMode, default_geometry_for_kind};
use crate::gate_shapes::{self, HardwareNodeStyle, VectorPinStub};
use crate::theme::{self, FocusRing as _};
use bitlevel_core::{
    CellKind, LogicBit, LogicVec, NodeId, PinId, PortDir, SchematicGraph, SchematicNode,
    SchematicNodeKind, Vec2, Viewport, Wire, WireId,
};
use gpui_kit::component::input::Position;
use gpui_kit::assets::IconName;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// Canvas Geometry & Interaction Constants
// ---------------------------------------------------------------------------

const MIN_ZOOM: f32 = 0.15;
const MAX_ZOOM: f32 = 2.75;
const PIN_HIT_RADIUS_PX: f32 = 15.0;
const WIRE_HIT_THRESHOLD_PX: f32 = 8.0;
const GRID_SIZE: f32 = 16.0;
const MAJOR_GRID_SIZE: f32 = GRID_SIZE * 5.0; // 80 world units
/// Neutral grey for undriven / unknown signals (red is reserved for real contention).
const SIG_UNKNOWN: u32 = theme::STEEL_RIM_HI;
/// Travel time of the value-change pulse along one wire (plus a short per-stage stagger).
const WIRE_PULSE: Duration = Duration::from_millis(240);
/// Length of the bright pulse segment, as a fraction of the wire.
const PULSE_SPAN: f32 = 0.22;
/// Gap between a port part and its name label (world units).
const PORT_LABEL_GAP: f32 = 8.0;
/// Extra world margin FIT keeps around nodes for the port labels drawn beside them.
const PORT_LABEL_ROOM: f32 = 96.0;
/// Floating toolbar inset from the board edge.
const OVERLAY_INSET: f32 = 12.0;
/// Flat tone for floating board chrome (toolbar, popovers, chips): one step above the board.
const FLOAT_FILL: u32 = theme::STEEL_800;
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
        /// Pressed on a node inside a multi-selection: a click without moving selects just it.
        collapse: bool,
    },
    /// Dragging the bottom-right corner of a Note or Editor node.
    Resizing {
        node: NodeId,
        start_world: Vec2,
        start_size: Vec2,
        /// The undo step is taken on the first move, so a click on the grip adds none.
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
        /// Selection kept from before the box (Shift-drag adds to it).
        base: BTreeSet<NodeId>,
    },
}

/// Active edge-sweep transition on a single trace.
#[derive(Debug, Clone, Copy)]
struct WireTransition {
    old_color_hex: u32,
    start: Instant,
}

pub(crate) struct SchematicUiState {
    drag_mode: DragMode,
    mouse_screen: Option<Point<Pixels>>,
    pub(crate) canvas_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) dock_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) canvas_focus: FocusHandle,
    hovered_pin: Option<PinId>,
    pub(crate) hovered_node: Option<NodeId>,
    hovered_wire: Option<WireId>,
    selected_wire: Option<WireId>,
    space_held: bool,
    /// The board held keyboard focus last frame (losing it releases key-bound inputs).
    had_focus: bool,
    /// Properties card fields and the Note being edited (`board_overlays`).
    pub(crate) overlays: crate::board_overlays::OverlayState,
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
    /// Board controls popover ("?" in the toolbar).
    show_help: bool,
    /// Fit the board (incl. the machine device) once the canvas has real bounds after a level switch.
    autofit_pending: bool,
    /// Hint ghost blueprint, built once per level: `(level id, ghost)`, `None` = no reference.
    ghost: Option<(String, Option<SchematicGraph>)>,
    /// The player hid the ghost blueprint from the toolbar (reset on level change).
    ghost_hidden: bool,
    /// Last-seen `(board_revision, input_generation)` checked for edge-sweep wire transitions.
    last_edge_board_rev: u64,
    last_edge_sim_rev: u64,
    /// Cached static board geometry (wire routes, AABBs, depths, contention, pill anchors) keyed by
    /// `(board_revision, context_key)` so pan/zoom/hover/ticks never re-run routing or O(W²) layout.
    cached_geometry: Option<Rc<CachedBoardGeometry>>,
    /// Cached world-space paint snapshot reused across idle, hover, pan, zoom, and Fast-run frames.
    cached_snapshot: Option<(SnapshotCacheKey, Rc<CanvasPaintSnapshot>)>,
}

struct CachedWireRoute {
    wire_id: WireId,
    from_pin: PinId,
    to_pin: PinId,
    width: usize,
    points_world: Vec<Vec2>,
    aabb: (f32, f32, f32, f32),
}

struct CachedPillAnchor {
    wire_idx: usize,
    center_world: Vec2,
    aabb: (f32, f32, f32, f32),
}

struct CachedBoardGeometry {
    board_revision: u64,
    context_key: String,
    valid_ids: BTreeSet<NodeId>,
    valid_wires: BTreeSet<WireId>,
    contended: BTreeSet<PinId>,
    driven: BTreeSet<PinId>,
    wire_depths: BTreeMap<WireId, u32>,
    wire_routes: Vec<CachedWireRoute>,
    pill_anchors: Vec<CachedPillAnchor>,
    keyboard_node_ids: Vec<NodeId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SnapshotCacheKey {
    board_revision: u64,
    fast_frozen: bool,
    sim_token: u64,
    machine_outputs_len: usize,
    selected: Vec<NodeId>,
    hovered_pin: Option<PinId>,
    pub(crate) hovered_node: Option<NodeId>,
    hovered_wire: Option<WireId>,
    selected_wire: Option<WireId>,
    wiring_from: Option<PinId>,
    active_verilog_line: Option<u32>,
    keyboard_texts: Vec<(NodeId, String)>,
    dock_dragging: bool,
    vhw_halted: bool,
    ghost_active: bool,
    ghost_hidden: bool,
    has_device: bool,
}

impl SchematicUiState {
    fn new(focus_handle: FocusHandle) -> Self {
        Self {
            drag_mode: DragMode::None,
            mouse_screen: None,
            canvas_bounds: Rc::new(Cell::new(Bounds::new(
                point(px(0.0), px(0.0)),
                size(px(0.0), px(0.0)),
            ))),
            dock_bounds: Rc::new(Cell::new(Bounds::new(
                point(px(0.0), px(0.0)),
                size(px(0.0), px(0.0)),
            ))),
            canvas_focus: focus_handle,
            hovered_pin: None,
            hovered_node: None,
            hovered_wire: None,
            selected_wire: None,
            space_held: false,
            had_focus: false,
            overlays: Default::default(),
            show_ic_popover: false,
            placement_seq: 0,
            sim_task_gen: 0,
            prev_wire_states: BTreeMap::new(),
            transitions: BTreeMap::new(),
            last_graph_context: String::new(),
            prev_stable_keys: BTreeSet::new(),
            node_materializations: BTreeMap::new(),
            show_help: false,
            autofit_pending: false,
            ghost: None,
            ghost_hidden: false,
            last_edge_board_rev: u64::MAX,
            last_edge_sim_rev: u64::MAX,
            cached_geometry: None,
            cached_snapshot: None,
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

/// World-space bounds `(min, max)` of every node, widened by `PORT_LABEL_ROOM` for the port names
/// drawn beside switches and lamps, plus the on-board machine device when present.
fn board_content_bounds(graph: &SchematicGraph, device: Option<(Vec2, Vec2)>) -> Option<(Vec2, Vec2)> {
    let mut min = Vec2::new(f32::INFINITY, f32::INFINITY);
    let mut max = Vec2::new(f32::NEG_INFINITY, f32::NEG_INFINITY);
    let mut grow = |lo: Vec2, hi: Vec2| {
        min = Vec2::new(min.x.min(lo.x), min.y.min(lo.y));
        max = Vec2::new(max.x.max(hi.x), max.y.max(hi.y));
    };
    for node in &graph.nodes {
        let (pad_l, pad_r) = match node.kind {
            SchematicNodeKind::InputPort { .. } | SchematicNodeKind::InOutPort { .. } => (PORT_LABEL_ROOM, 0.0),
            SchematicNodeKind::OutputPort { .. } | SchematicNodeKind::Probe { .. } => (0.0, PORT_LABEL_ROOM),
            _ => (0.0, 0.0),
        };
        grow(
            Vec2::new(node.position.x - pad_l, node.position.y),
            Vec2::new(node.position.x + node.size.x + pad_r, node.position.y + node.size.y),
        );
    }
    if let Some((pos, sz)) = device {
        grow(pos, Vec2::new(pos.x + sz.x, pos.y + sz.y));
    }
    min.x.is_finite().then_some((min, max))
}

/// Compute a viewport that fits the board content (nodes, port labels, machine device) inside
/// `canvas_size`, never zooming in past `max_zoom`.
pub(crate) fn compute_fit_viewport(
    graph: &SchematicGraph,
    device: Option<(Vec2, Vec2)>,
    canvas_size: Size<Pixels>,
    max_zoom: f32,
) -> Viewport {
    let Some((lo, hi)) = board_content_bounds(graph, device) else {
        return Viewport::default();
    };
    if canvas_size.width.as_f32() <= 20.0 || canvas_size.height.as_f32() <= 20.0 {
        return Viewport::default();
    }
    let content_w = (hi.x - lo.x).max(64.0);
    let content_h = (hi.y - lo.y).max(64.0);
    let pad = 48.0;
    let avail_w = (canvas_size.width.as_f32() - pad * 2.0).max(80.0);
    let avail_h = (canvas_size.height.as_f32() - pad * 2.0).max(80.0);
    let zoom = (avail_w / content_w)
        .min(avail_h / content_h)
        .clamp(MIN_ZOOM, max_zoom);
    let center_x = (lo.x + hi.x) * 0.5;
    let center_y = (lo.y + hi.y) * 0.5;
    Viewport {
        zoom,
        pan: Vec2::new(
            canvas_size.width.as_f32() * 0.5 - center_x * zoom,
            canvas_size.height.as_f32() * 0.5 - center_y * zoom,
        ),
    }
}

/// Viewport a board opens with: the whole board (plus the mission machine at `device`). On a
/// Verilog board whose circuit is too big for that to stay readable, the player's parts instead
/// (the Editor and a machine built from nodes); the circuit then runs on past the right edge.
pub(crate) fn open_fit_viewport(
    ctrl: &crate::controller::GameController,
    device: Option<(Vec2, Vec2)>,
    canvas_size: Size<Pixels>,
) -> Viewport {
    /// Below this the parts' titles and buttons get hard to use.
    const READABLE_ZOOM: f32 = 0.6;
    let whole = compute_fit_viewport(ctrl.board_graph(), device, canvas_size, 1.0);
    if whole.zoom < READABLE_ZOOM && ctrl.is_layered() && !ctrl.layer.nodes.is_empty() {
        return compute_fit_viewport(&ctrl.layer, None, canvas_size, 1.0);
    }
    whole
}

/// Place the machine device (footprint `dev_size`) to the right of the mission output ports,
/// vertically centered on them, so the outputs read as terminals on its left edge.
/// Returns world `(top_left, size)`.
pub(crate) fn device_world_rect(graph: &SchematicGraph, dev_size: (f32, f32)) -> (Vec2, Vec2) {
    let outs: Vec<&SchematicNode> = graph
        .nodes
        .iter()
        .filter(|n| matches!(n.kind, SchematicNodeKind::OutputPort { .. }))
        .collect();
    let pool: Vec<&SchematicNode> = if outs.is_empty() { graph.nodes.iter().collect() } else { outs };
    let (mut x, mut y0, mut y1) = (0.0_f32, f32::INFINITY, f32::NEG_INFINITY);
    for n in &pool {
        x = x.max(n.position.x + n.size.x);
        y0 = y0.min(n.position.y);
        y1 = y1.max(n.position.y + n.size.y);
    }
    if !y0.is_finite() {
        (y0, y1) = (0.0, 0.0);
    }
    let w = dev_size.0.max(GRID_SIZE * 4.0);
    let h = dev_size.1.max(y1 - y0 + GRID_SIZE * 2.0);
    let top = ((y0 + y1) * 0.5 - h * 0.5).max(y0 - h);
    (Vec2::new(x, top).snap(GRID_SIZE), Vec2::new(w, h))
}

/// Input pins driven by two or more wires: the only place an `X` is a real error (contention).
fn contended_sinks(graph: &SchematicGraph) -> BTreeSet<PinId> {
    let mut seen = BTreeSet::new();
    let mut contended = BTreeSet::new();
    for w in &graph.wires {
        if !seen.insert(w.to) {
            contended.insert(w.to);
        }
    }
    contended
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

fn pin_world_pos_from_map(node_map: &HashMap<NodeId, &SchematicNode>, pin: PinId) -> Option<Vec2> {
    let node = node_map.get(&pin.node)?;
    let layout = node.pins.get(pin.index as usize)?;
    Some(Vec2::new(
        node.position.x + layout.offset.x,
        node.position.y + layout.offset.y,
    ))
}

fn wire_world_points_with_map(
    graph: &SchematicGraph,
    node_map: &HashMap<NodeId, &SchematicNode>,
    wire: &Wire,
) -> Option<Vec<Vec2>> {
    let p0 = pin_world_pos_from_map(node_map, wire.from)?;
    let p1 = pin_world_pos_from_map(node_map, wire.to)?;
    if !wire.waypoints.is_empty() {
        let mut pts = Vec::with_capacity(wire.waypoints.len() + 2);
        pts.push(p0);
        pts.extend_from_slice(&wire.waypoints);
        pts.push(p1);
        return Some(pts);
    }
    let to_is_bus = node_map.get(&wire.to.node).is_some_and(|n| {
        matches!(n.kind, SchematicNodeKind::Device(bitlevel_core::DeviceKind::MemoryBus))
            && n.pins.get(wire.to.index as usize).is_some_and(|p| p.name == "devices")
    });
    let from_is_bus = node_map.get(&wire.from.node).is_some_and(|n| {
        matches!(n.kind, SchematicNodeKind::Device(bitlevel_core::DeviceKind::MemoryBus))
            && n.pins.get(wire.from.index as usize).is_some_and(|p| p.name == "devices")
    });
    if to_is_bus && p0.x < p1.x - 16.0 {
        return Some(route_memory_bus_wire(graph, wire.from.node, wire.to.node, p0, p1));
    }
    if from_is_bus && p1.x < p0.x - 16.0 {
        let mut rev = route_memory_bus_wire(graph, wire.to.node, wire.from.node, p1, p0);
        rev.reverse();
        return Some(rev);
    }
    Some(manhattan_wire_points(p0, p1))
}

/// World-space polyline for a wire: uses explicit `wire.waypoints` (e.g. from `SynthLayout` track
/// routing) when present; routes MemoryBus device wires into a clean collector trunk; otherwise
/// computes an obstacle-aware or clean Manhattan route.
#[allow(dead_code)]
fn wire_world_points(graph: &SchematicGraph, wire: &Wire) -> Option<Vec<Vec2>> {
    let p0 = graph.pin_world_pos(wire.from)?;
    let p1 = graph.pin_world_pos(wire.to)?;
    if !wire.waypoints.is_empty() {
        let mut pts = Vec::with_capacity(wire.waypoints.len() + 2);
        pts.push(p0);
        pts.extend_from_slice(&wire.waypoints);
        pts.push(p1);
        return Some(pts);
    }
    let to_is_bus = graph.node(wire.to.node).is_some_and(|n| {
        matches!(n.kind, SchematicNodeKind::Device(bitlevel_core::DeviceKind::MemoryBus))
            && n.pins.get(wire.to.index as usize).is_some_and(|p| p.name == "devices")
    });
    let from_is_bus = graph.node(wire.from.node).is_some_and(|n| {
        matches!(n.kind, SchematicNodeKind::Device(bitlevel_core::DeviceKind::MemoryBus))
            && n.pins.get(wire.from.index as usize).is_some_and(|p| p.name == "devices")
    });
    if to_is_bus && p0.x < p1.x - 16.0 {
        return Some(route_memory_bus_wire(graph, wire.from.node, wire.to.node, p0, p1));
    }
    if from_is_bus && p1.x < p0.x - 16.0 {
        let mut rev = route_memory_bus_wire(graph, wire.to.node, wire.from.node, p1, p0);
        rev.reverse();
        return Some(rev);
    }
    Some(manhattan_wire_points(p0, p1))
}

fn seg_hits_node(
    a: Vec2,
    b: Vec2,
    graph: &SchematicGraph,
    skip_a: NodeId,
    skip_b: NodeId,
    pad: f32,
) -> bool {
    let min_x = a.x.min(b.x);
    let max_x = a.x.max(b.x);
    let min_y = a.y.min(b.y);
    let max_y = a.y.max(b.y);
    graph.nodes.iter().any(|n| {
        n.id != skip_a
            && n.id != skip_b
            && max_x > n.position.x - pad
            && min_x < n.position.x + n.size.x + pad
            && max_y > n.position.y - pad
            && min_y < n.position.y + n.size.y + pad
    })
}

/// Route a device bus wire cleanly from `p0` (device right edge) into `p1` (MemoryBus `devices`
/// pin) via a shared collector trunk just left of the hub, avoiding intermediate node bodies.
fn route_memory_bus_wire(
    graph: &SchematicGraph,
    src_node: NodeId,
    bus_node: NodeId,
    p0: Vec2,
    p1: Vec2,
) -> Vec<Vec2> {
    let trunk_x = (p1.x - 24.0).max(p0.x + 16.0);
    let direct_h = Vec2::new(trunk_x, p0.y);
    let direct_v = Vec2::new(trunk_x, p1.y);
    if !seg_hits_node(p0, direct_h, graph, src_node, bus_node, 4.0)
        && !seg_hits_node(direct_h, direct_v, graph, src_node, bus_node, 4.0)
    {
        return vec![p0, direct_h, direct_v, p1];
    }

    // Step right of `src_node` into the nearest open column gap, then take a clear horizontal
    // corridor across to `trunk_x`.
    let blocking_left = graph
        .nodes
        .iter()
        .filter(|n| {
            n.id != src_node
                && n.id != bus_node
                && n.position.x > p0.x + 8.0
                && n.position.x < trunk_x
        })
        .map(|n| n.position.x)
        .fold(trunk_x, f32::min);
    let mid_x = (((p0.x + blocking_left) * 0.5) / 16.0)
        .round()
        .mul_add(16.0, 0.0)
        .clamp(p0.x + 24.0, (blocking_left - 16.0).max(p0.x + 24.0));

    let mut y_intervals: Vec<(f32, f32)> = graph
        .nodes
        .iter()
        .filter(|n| {
            n.id != src_node
                && n.id != bus_node
                && n.position.x + n.size.x > mid_x - 4.0
                && n.position.x < trunk_x + 4.0
        })
        .map(|n| (n.position.y - 8.0, n.position.y + n.size.y + 8.0))
        .collect();
    y_intervals.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f32, f32)> = Vec::new();
    for (lo, hi) in y_intervals {
        if let Some(last) = merged.last_mut()
            && lo <= last.1
        {
            last.1 = last.1.max(hi);
            continue;
        }
        merged.push((lo, hi));
    }
    let y_min = graph
        .nodes
        .iter()
        .map(|n| n.position.y)
        .fold(0.0_f32, f32::min);
    let y_max = graph
        .nodes
        .iter()
        .map(|n| n.position.y + n.size.y)
        .fold(0.0_f32, f32::max);

    let mut candidates = vec![p0.y, p1.y, y_min - 24.0, y_max + 24.0];
    for w in merged.windows(2) {
        if w[1].0 >= w[0].1 {
            candidates.push(((w[0].1 + w[1].0) * 0.5 / 8.0).round() * 8.0);
        }
    }
    let ch_y = candidates
        .into_iter()
        .filter(|&y| {
            !seg_hits_node(
                Vec2::new(mid_x, y),
                Vec2::new(trunk_x, y),
                graph,
                src_node,
                bus_node,
                4.0,
            ) && !seg_hits_node(
                Vec2::new(mid_x, p0.y),
                Vec2::new(mid_x, y),
                graph,
                src_node,
                bus_node,
                4.0,
            )
        })
        .min_by(|a, b| {
            let ca = (a - p1.y).abs() + (a - p0.y).abs() * 0.25;
            let cb = (b - p1.y).abs() + (b - p0.y).abs() * 0.25;
            ca.total_cmp(&cb)
        })
        .unwrap_or(p1.y);

    vec![
        p0,
        Vec2::new(mid_x, p0.y),
        Vec2::new(mid_x, ch_y),
        Vec2::new(trunk_x, ch_y),
        Vec2::new(trunk_x, p1.y),
        p1,
    ]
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

/// Hit-test precomputed wire routes in screen space using world-AABB prefiltering (zero allocs).
fn hit_test_cached_wire(
    routes: &[CachedWireRoute],
    screen: Point<Pixels>,
    viewport: Viewport,
    origin: Point<Pixels>,
    threshold_px: f32,
) -> Option<WireId> {
    let p = Vec2::new(screen.x.as_f32(), screen.y.as_f32());
    let world_pt = screen_to_world(screen, viewport, origin);
    let world_pad = threshold_px / viewport.zoom.max(0.05);
    let max_d2 = threshold_px * threshold_px;
    let mut best: Option<(WireId, f32)> = None;

    for wr in routes {
        if !rect_overlaps_padded(wr.aabb, (world_pt.x, world_pt.y, world_pt.x, world_pt.y), world_pad) {
            continue;
        }
        for seg in wr.points_world.windows(2) {
            let s0 = world_to_screen(seg[0], viewport, origin);
            let s1 = world_to_screen(seg[1], viewport, origin);
            let d2 = point_to_segment_dist_sq(
                p,
                Vec2::new(s0.x.as_f32(), s0.y.as_f32()),
                Vec2::new(s1.x.as_f32(), s1.y.as_f32()),
            );
            if d2 <= max_d2 && best.is_none_or(|(_, prev)| d2 < prev) {
                best = Some((wr.wire_id, d2));
            }
        }
    }
    best.map(|(wid, _)| wid)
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
        for seg in world_pts.windows(2) {
            let s0 = world_to_screen(seg[0], viewport, origin);
            let s1 = world_to_screen(seg[1], viewport, origin);
            let d2 = point_to_segment_dist_sq(
                p,
                Vec2::new(s0.x.as_f32(), s0.y.as_f32()),
                Vec2::new(s1.x.as_f32(), s1.y.as_f32()),
            );
            if d2 <= max_d2 && best.is_none_or(|(_, prev)| d2 < prev) {
                best = Some((wire.id, d2));
            }
        }
    }
    best.map(|(wid, _)| wid)
}

/// Screen size of the resize grip in a Note / Editor node's bottom-right corner.
const RESIZE_GRIP_PX: f32 = 14.0;

/// Whether `world` lies on the resize grip of a resizable (Note / Editor) node.
pub(crate) fn in_resize_corner(node: &SchematicNode, world: Vec2, zoom: f32) -> bool {
    let grip = RESIZE_GRIP_PX / zoom.max(0.01);
    matches!(node.kind, SchematicNodeKind::Note { .. } | SchematicNodeKind::Editor { .. })
        && world.x >= node.position.x + node.size.x - grip
        && world.y >= node.position.y + node.size.y - grip
}

/// `0x2000_0000`: an address as the board shows it.
pub(crate) fn format_addr(addr: u32) -> String {
    format!("0x{:04X}_{:04X}", addr >> 16, addr & 0xFFFF)
}

/// Format the live Keyboard node readout (`A · 0x61`, plus `Doom 0x61 · FIRE` when bus-wired).
fn format_keyboard_readout(app: &BitLevelApp, node_id: NodeId) -> String {
    let Some(info) = app.keyboard_pressed_key(node_id) else {
        return String::new();
    };
    let primary = format!("{} · 0x{:02x}", info.label, info.ascii_or_code);
    match (info.doom_key_code, info.doom_name) {
        (Some(dk), Some(name)) => format!("{primary}\nDoom 0x{dk:02x} · {name}"),
        (Some(dk), None) => format!("{primary}\nDoom 0x{dk:02x}"),
        (None, _) => primary,
    }
}

/// Title line and body text a panel node (device, editor, note) paints.
fn panel_text(app: &BitLevelApp, node: &SchematicNode) -> (String, String) {
    use bitlevel_core::DeviceKind as D;
    let ctrl = &app.controller;
    let file_name = || {
        ctrl.device_file(node.id)
            .map(|p| crate::app::file_label(p))
            .unwrap_or_default()
    };
    match &node.kind {
        SchematicNodeKind::Note { text } => (String::new(), text.clone()),
        SchematicNodeKind::Editor { .. } => ("Verilog".into(), String::new()),
        SchematicNodeKind::Device(d) => {
            let shows_addr = d.is_bus_only() || ctrl.device_on_bus(node.id);
            let title = match d.base().filter(|_| shows_addr) {
                Some(base) => format!("{} · {}", d.title(), format_addr(base)),
                None => d.title().to_string(),
            };
            let body = match d {
                D::Keyboard { .. } => format_keyboard_readout(app, node.id),
                D::Terminal { .. } => ctrl.terminal_text(node.id).to_string(),
                D::Cartridge { size_reg, .. } => {
                    let file = file_name();
                    let file = if file.is_empty() { "No file".into() } else { file };
                    format!("{file}\nsize @ {}", format_addr(*size_reg))
                }
                D::Ram { .. } => file_name(),
                _ => String::new(),
            };
            (title, body)
        }
        _ => (node.label.clone(), String::new()),
    }
}

/// The key a 1-bit input is bound to, as its key cap shows it.
pub(crate) fn bound_key_cap(kind: &SchematicNodeKind) -> Option<&str> {
    match kind {
        SchematicNodeKind::InputPort { key: Some(k), .. } => Some(k.as_str()),
        _ => None,
    }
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

/// `(color, is_high, is_floating)` for a value. Unknown and undriven read neutral grey; an `X` is
/// red only when `contended` (a pin with two drivers).
fn signal_hex_for_vec(val: Option<&LogicVec>, width: usize, contended: bool) -> (u32, bool, bool) {
    match val {
        Some(v) if v.has_unknown() => (if contended { theme::SIG_X } else { SIG_UNKNOWN }, false, false),
        Some(v) if v.has_high_z() => (SIG_UNKNOWN, false, true),
        Some(v) if v.width() > 1 || width > 1 => {
            if v.to_u128() == Some(0) {
                (theme::SIG_ZERO, false, false)
            } else {
                (theme::SIG_BUS, true, false)
            }
        }
        Some(v) if v.get(0) == LogicBit::One => (theme::SIG_ONE, true, false),
        Some(_) => (theme::SIG_ZERO, false, false),
        None => (SIG_UNKNOWN, false, false),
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
        None if width > 1 => format!("[{width}b]"),
        None => "–".into(),
    }
}

fn signal_state_label(val: Option<&LogicVec>, width: usize) -> &'static str {
    match val {
        Some(v) if v.has_unknown() => "unknown",
        Some(v) if v.has_high_z() => "floating",
        Some(v) if v.width() > 1 || width > 1 => {
            if v.to_u128() == Some(0) {
                "zero"
            } else {
                "bus"
            }
        }
        Some(v) if v.get(0) == LogicBit::One => "high",
        Some(_) => "low",
        None => "not connected",
    }
}

/// Human name for a pin: mission ports use their machine label ("HATCH SHUT"), gate pins read
/// "NAND input a" / "NAND output" instead of raw `NAND.a` / `Y.in`.
fn pin_display_name(
    ctrl: &crate::controller::GameController,
    node: &bitlevel_core::SchematicNode,
    pin_name: &str,
    dir: PortDir,
) -> String {
    match &node.kind {
        SchematicNodeKind::InputPort { name, .. }
        | SchematicNodeKind::OutputPort { name, .. }
        | SchematicNodeKind::InOutPort { name, .. } => ctrl.port_display_label(name),
        SchematicNodeKind::Primitive(CellKind::Split { .. }) => match pin_name.strip_prefix('y') {
            Some(bit) => format!("Splitter bit {bit}"),
            None => "Splitter bus input".into(),
        },
        SchematicNodeKind::Primitive(CellKind::Concat) => {
            // Joiner bit i is named in{bits-1-i:03} (Concat reads MSB first).
            let bits = node.pins.iter().filter(|p| p.dir == PortDir::Input).count();
            match pin_name.strip_prefix("in").and_then(|k| k.parse::<usize>().ok()) {
                Some(k) if k < bits => format!("Joiner bit {}", bits - 1 - k),
                _ => "Joiner bus output".into(),
            }
        }
        _ if dir == PortDir::Output => format!("{} output", node.label),
        _ => format!("{} input {}", node.label, pin_name),
    }
}

/// What a 1 means on a mission port, in plain words (shown under the port name on the board).
fn port_caption(ctrl: &crate::controller::GameController, port: &str) -> Option<&'static str> {
    use bitlevel_curriculum::PortRole::*;
    Some(match ctrl.active_mission.as_ref()?.label_for(port)?.role {
        Key => "turned = 1",
        Switch => "on = 1",
        Button => "pressed = 1",
        Clock => "clock",
        Lamp => "lit = 1",
        Actuator => "runs at 1",
        DipBank | Display | Meter => return None,
    })
}

/// Port name beside a switch/lamp, with its caption underneath when it has one.
fn paint_port_name(
    window: &mut Window,
    cx: &mut App,
    node: &NodePaintItem,
    mid_y: f32,
    z: f32,
    args: UiTextArgs,
) {
    let has_caption = node.caption.is_some();
    let name_y = if has_caption { mid_y - 7.0 * z } else { mid_y };
    paint_ui_text(
        window,
        cx,
        node.label.clone(),
        UiTextArgs {
            center_y: name_y,
            ..args
        },
    );
    if let Some(cap) = node.caption {
        paint_ui_text(
            window,
            cx,
            cap,
            UiTextArgs {
                center_y: mid_y + 9.0 * z,
                font_size: args.font_size * 0.8,
                weight: FontWeight::NORMAL,
                color: theme::rgba_hex(theme::INK_3, node.alpha),
                ..args
            },
        );
    }
}

struct UiTextArgs {
    anchor_x: f32,
    center_y: f32,
    font_size: f32,
    weight: FontWeight,
    color: Rgba,
    align: f32,
}

fn paint_ui_text(
    window: &mut Window,
    cx: &mut App,
    text: impl Into<SharedString>,
    args: UiTextArgs,
) {
    let s: SharedString = text.into();
    if s.is_empty() {
        return;
    }
    let size_px = args.font_size.max(1.5);
    if size_px < 3.5 {
        let est_w = (s.chars().count().max(1) as f32) * size_px * 0.55;
        let left_x = args.anchor_x - est_w * args.align;
        gate_shapes::paint_micro_text_bar(
            window,
            point(px(left_x), px(args.center_y - size_px * 0.5)),
            est_w,
            size_px,
            args.color,
        );
        return;
    }
    let mut ui_f = font(".SystemUIFont");
    ui_f.weight = args.weight;
    let line = gate_shapes::shape_line_cached(window, s, size_px, ui_f, args.color);
    let x = args.anchor_x - line.width.as_f32() * args.align;
    let _ = line.paint(
        point(px(x), px(args.center_y - size_px * 0.62)),
        px(size_px * 1.25),
        TextAlign::Left,
        None,
        window,
        cx,
    );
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
    let clamped = font_size.max(1.5);
    if clamped < 3.5 {
        let est_w = (s.chars().count().max(1) as f32) * clamped * 0.55;
        gate_shapes::paint_micro_text_bar(window, origin, est_w, clamped, color);
        return;
    }
    let line = gate_shapes::shape_line_cached(window, s, clamped, theme::mono_font(weight), color);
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

/// Paint a flat wire stroke.
fn paint_trace(
    window: &mut Window,
    pts: &[Point<Pixels>],
    width: f32,
    chamfer: f32,
    color: Rgba,
    dashed: bool,
) {
    if let Some(path) = build_orthogonal_path(pts, px(width), chamfer, dashed) {
        window.paint_path(path, color);
    }
}

fn paint_ring(window: &mut Window, center: Point<Pixels>, r: f32, stroke: f32, color: Rgba) {
    window.paint_quad(quad(
        Bounds::new(
            point(px(center.x.as_f32() - r), px(center.y.as_f32() - r)),
            size(px(r * 2.0), px(r * 2.0)),
        ),
        px(r),
        transparent_black(),
        px(stroke),
        color,
        BorderStyle::Solid,
    ));
}

/// Bright tone of a signal color, used for the traveling pulse segment.
fn pulse_hex(color_hex: u32) -> u32 {
    match color_hex {
        theme::SIG_ONE => theme::SIG_ONE_CORE,
        theme::SIG_ZERO => theme::COPPER_HI,
        _ => theme::SILK,
    }
}

// ---------------------------------------------------------------------------
// Immutable Per-Frame Canvas Paint Snapshot
// ---------------------------------------------------------------------------

struct WirePulse {
    old_color_hex: u32,
    progress: f32, // 0.0 = still waiting for upstream delay, 0..1 = traveling
}

struct WirePaintItem {
    #[cfg(test)]
    from_pin: PinId,
    #[cfg(test)]
    to_pin: PinId,
    points_world: Vec<Vec2>,
    aabb: (f32, f32, f32, f32),
    width: usize,
    color_hex: u32,
    is_high_z: bool,
    hovered: bool,
    selected: bool,
    bus_label: Option<String>,
    pulse: Option<WirePulse>,
}

struct PlacedBusPill {
    center_world: Vec2,
    aabb: (f32, f32, f32, f32),
    label: String,
    color_hex: u32,
}

struct PinPaintItem {
    pin_id: PinId,
    name: String,
    dir: PortDir,
    width: usize,
    offset: Vec2,
    color_hex: u32,
    /// Not offered as a wiring target: an input that already has a driver, or a pin whose bus
    /// width doesn't fit the wire in progress.
    blocked: bool,
}

struct NodePaintItem {
    label: String,
    kind: SchematicNodeKind,
    position: Vec2,
    size: Vec2,
    pins: Vec<PinPaintItem>,
    stubs: Vec<VectorPinStub>,
    live_display_val: String,
    live_color_hex: u32,
    live_is_high: bool,
    selected: bool,
    hovered: bool,
    verilog_highlighted: bool,
    alpha: f32,
    y_settle_px: f32,
    /// World x of the machine device's left edge when this output port is one of its terminals.
    terminal_edge: Option<f32>,
    /// Plain meaning of a 1 on this port ("turned = 1"), from the mission's port role.
    caption: Option<&'static str>,
}

struct DockGhostSnapshot {
    kind: SchematicNodeKind,
    label: String,
    world_pos: Vec2,
    node_size: Vec2,
}

struct DeviceItem {
    device: DeviceSnapshot,
    pos: Vec2,
    size: Vec2,
}

struct CanvasPaintSnapshot {
    board_alpha: f32,
    wires: Vec<WirePaintItem>,
    bus_pills: Vec<PlacedBusPill>,
    nodes: Vec<NodePaintItem>,
    wiring_from: Option<(PinId, Vec2, PortDir)>,
    mouse_screen: Option<Point<Pixels>>,
    hovered_pin: Option<PinId>,
    selection_box: Option<(Vec2, Vec2)>,
    dock_ghost: Option<DockGhostSnapshot>,
    device: Option<DeviceItem>,
    /// Gap between the inputs and the outputs/machine, in world units: (left x, right x, centre y).
    empty_hint: Option<(f32, f32, f32)>,
    ghost: Option<GhostPaint>,
}

/// The hint's ghost blueprint in world units: faint parts `(kind, label, position, size)` and
/// dashed wire routes. Paint-only: never hit-tested, selected or compiled.
struct GhostPaint {
    parts: Vec<(SchematicNodeKind, String, Vec2, Vec2)>,
    wires: Vec<Vec<Vec2>>,
}

/// The ghost blueprint to paint this frame, if the player revealed it and hasn't hidden it.
/// Wires to the switches and outputs follow the board's live port positions.
fn ghost_paint(ctrl: &crate::controller::GameController, ui: &SchematicUiState) -> Option<GhostPaint> {
    if ui.ghost_hidden || !ctrl.ghost_blueprint_active() {
        return None;
    }
    let ghost = ui
        .ghost
        .as_ref()
        .filter(|(id, _)| *id == ctrl.active_level_id.0)?
        .1
        .as_ref()?;
    let board = &ctrl.schematic;
    let pin_pos = |pin: PinId| {
        let on_port = ghost.node(pin.node).is_some_and(|n| is_port_kind(&n.kind));
        if on_port { board.pin_world_pos(pin) } else { ghost.pin_world_pos(pin) }
    };
    Some(GhostPaint {
        parts: ghost
            .nodes
            .iter()
            .filter(|n| !is_port_kind(&n.kind))
            .map(|n| (n.kind.clone(), n.label.clone(), n.position, n.size))
            .collect(),
        wires: ghost
            .wires
            .iter()
            .filter_map(|w| Some(manhattan_wire_points(pin_pos(w.from)?, pin_pos(w.to)?)))
            .collect(),
    })
}

fn is_port_kind(kind: &SchematicNodeKind) -> bool {
    matches!(
        kind,
        SchematicNodeKind::InputPort { .. }
            | SchematicNodeKind::OutputPort { .. }
            | SchematicNodeKind::InOutPort { .. }
            | SchematicNodeKind::ClockSource { .. }
    )
}

/// Machine device placement for the current board, if the mission has one.
fn current_device_rect(ctrl: &crate::controller::GameController) -> Option<(Vec2, Vec2)> {
    board_device::snapshot(ctrl).map(|d| device_world_rect(ctrl.board_graph(), d.world_size()))
}

fn build_board_geometry(
    graph: &SchematicGraph,
    board_revision: u64,
    context_key: String,
) -> CachedBoardGeometry {
    let valid_ids: BTreeSet<NodeId> = graph.nodes.iter().map(|n| n.id).collect();
    let valid_wires: BTreeSet<WireId> = graph.wires.iter().map(|w| w.id).collect();
    let contended = contended_sinks(graph);
    let driven: BTreeSet<PinId> = graph.wires.iter().map(|w| w.to).collect();
    let wire_depths = compute_wire_depths(graph);

    let node_map: HashMap<NodeId, &SchematicNode> =
        graph.nodes.iter().map(|n| (n.id, n)).collect();
    let mut wire_routes = Vec::with_capacity(graph.wires.len());
    for w in &graph.wires {
        if let Some(points_world) = wire_world_points_with_map(graph, &node_map, w) {
            let aabb = polyline_aabb(&points_world);
            wire_routes.push(CachedWireRoute {
                wire_id: w.id,
                from_pin: w.from,
                to_pin: w.to,
                width: w.width,
                points_world,
                aabb,
            });
        }
    }

    let node_rects: Vec<(f32, f32, f32, f32)> = graph
        .nodes
        .iter()
        .map(|n| (n.position.x, n.position.y, n.position.x + n.size.x, n.position.y + n.size.y))
        .collect();
    let pill_inputs: Vec<PillWireInput<'_>> = wire_routes
        .iter()
        .map(|wr| {
            let sample = (wr.width > 1).then(|| format!("[{}b]", wr.width));
            PillWireInput {
                from_pin: wr.from_pin,
                to_pin: wr.to_pin,
                points_world: &wr.points_world,
                sample_label: sample,
            }
        })
        .collect();
    let pill_anchors = place_bus_pills_core(&pill_inputs, &node_rects);
    let keyboard_node_ids = graph
        .nodes
        .iter()
        .filter(|n| {
            matches!(
                n.kind,
                SchematicNodeKind::Device(bitlevel_core::DeviceKind::Keyboard { .. })
            )
        })
        .map(|n| n.id)
        .collect();

    CachedBoardGeometry {
        board_revision,
        context_key,
        valid_ids,
        valid_wires,
        contended,
        driven,
        wire_depths,
        wire_routes,
        pill_anchors,
        keyboard_node_ids,
    }
}

fn build_paint_snapshot(
    app: &BitLevelApp,
    ui: &SchematicUiState,
    geom: &CachedBoardGeometry,
    active_verilog_line: Option<u32>,
    device: Option<DeviceSnapshot>,
    now: Instant,
) -> CanvasPaintSnapshot {
    let ctrl = &app.controller;
    let graph = ctrl.board_graph();
    // Width of the pin a wire is being drawn from: same-width pins never need the (O(N)) adapter check.
    let wiring_src_width = ctrl.wiring_from_pin.and_then(|src| {
        graph.node(src.node)?.pins.get(src.index as usize).map(|l| l.width)
    });
    let vhw_halted = ctrl.bench_mode == BenchMode::VerilogHw && ctrl.synth_error.is_some();
    let board_alpha = if vhw_halted { 0.40 } else { 1.0 };
    let pulse_secs = WIRE_PULSE.as_secs_f32();

    let device = device.map(|d| {
        let (pos, size) = device_world_rect(graph, d.world_size());
        DeviceItem { device: d, pos, size }
    });
    let terminal_edge = device.as_ref().map(|d| d.pos.x);

    let wires: Vec<WirePaintItem> = geom
        .wire_routes
        .iter()
        .map(|wr| {
            let val = ctrl
                .live_pin_value(wr.from_pin)
                .or_else(|| ctrl.live_pin_value(wr.to_pin));
            let (color_hex, _, is_high_z) =
                signal_hex_for_vec(val.as_ref(), wr.width, geom.contended.contains(&wr.to_pin));
            let pulse = ui.transitions.get(&wr.wire_id).map(|tr| WirePulse {
                old_color_hex: tr.old_color_hex,
                progress: if now <= tr.start {
                    0.0
                } else {
                    theme::ease_out_cubic(
                        now.saturating_duration_since(tr.start).as_secs_f32() / pulse_secs,
                    )
                },
            });
            let bus_label = (wr.width > 1)
                .then(|| gate_shapes::format_bus_pill_text(val.as_ref(), wr.width));
            WirePaintItem {
                #[cfg(test)]
                from_pin: wr.from_pin,
                #[cfg(test)]
                to_pin: wr.to_pin,
                points_world: wr.points_world.clone(),
                aabb: wr.aabb,
                width: wr.width,
                color_hex,
                is_high_z,
                hovered: ui.hovered_wire == Some(wr.wire_id),
                selected: ui.selected_wire == Some(wr.wire_id),
                bus_label,
                pulse,
            }
        })
        .collect();

    let bus_pills: Vec<PlacedBusPill> = geom
        .pill_anchors
        .iter()
        .filter_map(|anchor| {
            let wire = &wires[anchor.wire_idx];
            let label = wire.bus_label.clone()?;
            Some(PlacedBusPill {
                center_world: anchor.center_world,
                aabb: anchor.aabb,
                label,
                color_hex: wire.color_hex,
            })
        })
        .collect();

    let node_lines = if ctrl.bench_mode == BenchMode::VerilogHw {
        ctrl.synth_layout.as_ref().map(|sl| &sl.node_lines)
    } else {
        None
    };
    let mat_secs = (MATERIALIZE_DURATION_MS as f32) / 1000.0;

    let nodes: Vec<NodePaintItem> = graph
        .nodes
        .iter()
        .map(|node: &SchematicNode| {
            let pins: Vec<PinPaintItem> = node
                .pins
                .iter()
                .enumerate()
                .map(|(idx, p)| {
                    let pin_id = PinId {
                        node: node.id,
                        index: idx as u16,
                    };
                    let val = ctrl.live_pin_value(pin_id);
                    let (color_hex, _, _) =
                        signal_hex_for_vec(val.as_ref(), p.width, geom.contended.contains(&pin_id));
                    PinPaintItem {
                        pin_id,
                        name: p.name.clone(),
                        dir: p.dir,
                        width: p.width,
                        offset: p.offset,
                        color_hex,
                        blocked: geom.driven.contains(&pin_id)
                            || (wiring_src_width.is_some_and(|w| w != p.width)
                                && width_blocks(ctrl, pin_id)),
                    }
                })
                .collect();

            let pin0 = PinId { node: node.id, index: 0 };
            let primary_val: Option<LogicVec> = match &node.kind {
                SchematicNodeKind::InputPort { name, .. }
                | SchematicNodeKind::InOutPort { name, .. } => ctrl
                    .input_port_states
                    .get(name)
                    .cloned()
                    .or_else(|| ctrl.live_pin_value(pin0)),
                // A running machine's CPU drives its own output ports (`system_board`).
                SchematicNodeKind::OutputPort { name, .. } => ctrl
                    .machine_outputs
                    .get(name)
                    .cloned()
                    .or_else(|| ctrl.live_pin_value(pin0)),
                SchematicNodeKind::Probe { .. }
                | SchematicNodeKind::ClockSource { .. } => ctrl.live_pin_value(pin0),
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
                signal_hex_for_vec(primary_val.as_ref(), primary_width, geom.contended.contains(&pin0));

            // Mission machine port labels on board switches & lamps
            let label = match &node.kind {
                SchematicNodeKind::InputPort { name, .. }
                | SchematicNodeKind::OutputPort { name, .. }
                | SchematicNodeKind::InOutPort { name, .. } => ctrl.port_display_label(name),
                _ => node.label.clone(),
            };
            let caption = match &node.kind {
                SchematicNodeKind::InputPort { name, .. }
                | SchematicNodeKind::OutputPort { name, .. }
                | SchematicNodeKind::InOutPort { name, .. } => port_caption(ctrl, name),
                _ => None,
            };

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

            let (label, live_display_val) = if gate_shapes::is_panel_kind(&node.kind) {
                panel_text(app, node)
            } else {
                (label, format_compact_val(primary_val.as_ref(), primary_width))
            };

            let stubs: Vec<VectorPinStub> = pins
                .iter()
                .map(|p| VectorPinStub {
                    name: p.name.clone(),
                    dir: p.dir,
                    offset: p.offset,
                    color_hex: p.color_hex,
                })
                .collect();

            NodePaintItem {
                label,
                caption,
                kind: node.kind.clone(),
                position: node.position,
                size: node.size,
                pins,
                stubs,
                live_display_val,
                live_color_hex,
                live_is_high,
                selected: ctrl.selected.contains(&node.id),
                hovered: ui.hovered_node == Some(node.id),
                verilog_highlighted,
                alpha: (board_alpha * mat_alpha).clamp(0.05, 1.0),
                y_settle_px,
                terminal_edge: terminal_edge
                    .filter(|_| matches!(node.kind, SchematicNodeKind::OutputPort { .. })),
            }
        })
        .collect();

    let wiring_from = ctrl.wiring_from_pin.and_then(|pid| {
        let dir = graph.node(pid.node)?.pins.get(pid.index as usize)?.dir;
        graph.pin_world_pos(pid).map(|pos| (pid, pos, dir))
    });

    let selection_box = match ui.drag_mode {
        DragMode::BoxSelecting {
            start_world,
            current_world,
            ..
        } => Some((start_world, current_world)),
        _ => None,
    };

    let dock_ghost = app.dock_drag.as_ref().and_then(|drag| {
        if !drag.is_dragging {
            return None;
        }
        let bounds = ui.canvas_bounds.get();
        let lib = ctrl.component_library();
        let (node_size, _) = default_geometry_for_kind(&drag.kind, lib);
        let world_pos =
            drop_world_pos_for_cursor(drag.screen_pos, ctrl.viewport, bounds.origin, node_size);
        Some(DockGhostSnapshot {
            kind: drag.kind.clone(),
            label: drag.label.to_string(),
            world_pos,
            node_size,
        })
    });

    let ghost = ghost_paint(ctrl, ui);
    let empty_hint = (ctrl.bench_mode == BenchMode::Build
        && ctrl.board_is_editable()
        && dock_ghost.is_none()
        && ghost.is_none()
        && graph.nodes.iter().all(|n| is_port_kind(&n.kind)))
    .then(|| {
        let ins = graph.nodes.iter().filter(|n| matches!(n.kind, SchematicNodeKind::InputPort { .. } | SchematicNodeKind::InOutPort { .. }));
        let left = ins.clone().map(|n| n.position.x + n.size.x).fold(f32::MIN, f32::max);
        let outs_left = graph
            .nodes
            .iter()
            .filter(|n| matches!(n.kind, SchematicNodeKind::OutputPort { .. }))
            .map(|n| n.position.x)
            .chain(device.as_ref().map(|d| d.pos.x))
            .fold(f32::MAX, f32::min);
        let ys: Vec<f32> = graph.nodes.iter().map(|n| n.position.y + n.size.y * 0.5).collect();
        let cy = if ys.is_empty() { 0.0 } else { ys.iter().sum::<f32>() / ys.len() as f32 };
        (left, outs_left, cy)
    })
    .filter(|(l, r, _)| l.is_finite() && r.is_finite() && r > l);

    CanvasPaintSnapshot {
        board_alpha,
        wires,
        bus_pills,
        nodes,
        wiring_from,
        mouse_screen: ui.mouse_screen,
        hovered_pin: ui.hovered_pin,
        selection_box,
        dock_ghost,
        device,
        empty_hint,
        ghost,
    }
}

#[inline]
fn polyline_aabb(pts: &[Vec2]) -> (f32, f32, f32, f32) {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for p in pts {
        min_x = min_x.min(p.x);
        min_y = min_y.min(p.y);
        max_x = max_x.max(p.x);
        max_y = max_y.max(p.y);
    }
    (min_x, min_y, max_x, max_y)
}

#[inline]
fn rect_overlaps_padded(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32), pad: f32) -> bool {
    a.2 + pad > b.0 && a.0 - pad < b.2 && a.3 + pad > b.1 && a.1 - pad < b.3
}

#[inline]
fn segment_hits_rect(p0: Vec2, p1: Vec2, r: (f32, f32, f32, f32)) -> bool {
    let min_x = p0.x.min(p1.x);
    let max_x = p0.x.max(p1.x);
    let min_y = p0.y.min(p1.y);
    let max_y = p0.y.max(p1.y);
    max_x >= r.0 && min_x <= r.2 && max_y >= r.1 && min_y <= r.3
}

const PILL_GRID_CELL: f32 = 256.0;

#[derive(Default)]
struct SpatialRectIndex {
    cells: HashMap<(i32, i32), Vec<usize>>,
}

impl SpatialRectIndex {
    fn insert(&mut self, idx: usize, r: (f32, f32, f32, f32)) {
        if !r.0.is_finite() || !r.1.is_finite() || !r.2.is_finite() || !r.3.is_finite() {
            return;
        }
        let x0 = (r.0 / PILL_GRID_CELL).floor() as i32;
        let x1 = (r.2 / PILL_GRID_CELL).floor() as i32;
        let y0 = (r.1 / PILL_GRID_CELL).floor() as i32;
        let y1 = (r.3 / PILL_GRID_CELL).floor() as i32;
        if x1 - x0 > 64 || y1 - y0 > 64 {
            return;
        }
        for gx in x0..=x1 {
            for gy in y0..=y1 {
                self.cells.entry((gx, gy)).or_default().push(idx);
            }
        }
    }

    fn for_each_candidate(
        &self,
        r: (f32, f32, f32, f32),
        pad: f32,
        seen: &mut [u32],
        stamp: &mut u32,
        mut f: impl FnMut(usize) -> bool,
    ) {
        *stamp = stamp.wrapping_add(1);
        if *stamp == 0 {
            seen.fill(0);
            *stamp = 1;
        }
        let cur = *stamp;
        let x0 = ((r.0 - pad) / PILL_GRID_CELL).floor() as i32;
        let x1 = ((r.2 + pad) / PILL_GRID_CELL).floor() as i32;
        let y0 = ((r.1 - pad) / PILL_GRID_CELL).floor() as i32;
        let y1 = ((r.3 + pad) / PILL_GRID_CELL).floor() as i32;
        for gx in x0..=x1 {
            for gy in y0..=y1 {
                let Some(bucket) = self.cells.get(&(gx, gy)) else {
                    continue;
                };
                for &idx in bucket {
                    if let Some(slot) = seen.get_mut(idx) {
                        if *slot == cur {
                            continue;
                        }
                        *slot = cur;
                    }
                    if f(idx) {
                        return;
                    }
                }
            }
        }
    }
}

struct PillWireInput<'a> {
    from_pin: PinId,
    to_pin: PinId,
    points_world: &'a [Vec2],
    sample_label: Option<String>,
}

/// Spatial-accelerated world-coordinate placement of multi-bit wire `[32b]` pills (`O(W)` average).
fn place_bus_pills_core(
    wires: &[PillWireInput<'_>],
    node_rects: &[(f32, f32, f32, f32)],
) -> Vec<CachedPillAnchor> {
    struct PlacedRecord {
        rect: (f32, f32, f32, f32),
        label: String,
        from_pin: PinId,
        to_pin: PinId,
    }

    let mut node_grid = SpatialRectIndex::default();
    for (idx, &nr) in node_rects.iter().enumerate() {
        node_grid.insert(idx, nr);
    }
    struct SegEntry {
        wire_idx: usize,
        p0: Vec2,
        p1: Vec2,
    }
    let mut seg_entries: Vec<SegEntry> = Vec::with_capacity(wires.len() * 3);
    let mut seg_grid = SpatialRectIndex::default();
    for (w_idx, w) in wires.iter().enumerate() {
        for seg in w.points_world.windows(2) {
            let entry_idx = seg_entries.len();
            let seg_rect = (
                seg[0].x.min(seg[1].x),
                seg[0].y.min(seg[1].y),
                seg[0].x.max(seg[1].x),
                seg[0].y.max(seg[1].y),
            );
            seg_entries.push(SegEntry {
                wire_idx: w_idx,
                p0: seg[0],
                p1: seg[1],
            });
            seg_grid.insert(entry_idx, seg_rect);
        }
    }
    let mut pill_grid = SpatialRectIndex::default();

    let mut node_seen = vec![0_u32; node_rects.len()];
    let mut seg_seen = vec![0_u32; seg_entries.len()];
    let mut wire_hit_stamp = vec![0_u32; wires.len()];
    let mut wire_stamp = 0_u32;
    let mut pill_seen = vec![0_u32; wires.len()];
    let mut stamp = 0_u32;

    let mut placed: Vec<PlacedRecord> = Vec::new();
    let mut out = Vec::new();

    // Process wires with shorter unique spans first so tight local wires get clean placements
    // before long trunk wires sweep across remaining open segments.
    let mut order: Vec<usize> = (0..wires.len())
        .filter(|&i| wires[i].sample_label.is_some() && wires[i].points_world.len() >= 2)
        .collect();
    order.sort_by_key(|&i| {
        let len: f32 = wires[i]
            .points_world
            .windows(2)
            .map(|s| (s[1].x - s[0].x).hypot(s[1].y - s[0].y))
            .sum();
        len.round() as i32
    });

    let mut candidates: Vec<(Vec2, f32)> = Vec::with_capacity(24);
    for w_idx in order {
        let wire = &wires[w_idx];
        let Some(label) = &wire.sample_label else {
            continue;
        };
        let pill_sz = gate_shapes::bus_pill_world_size(label);
        let hw = pill_sz.x * 0.5;
        let hh = pill_sz.y * 0.5;

        candidates.clear();
        let mut longest_mid = wire.points_world[0];
        let mut longest_len = -1.0_f32;
        for (seg_idx, seg) in wire.points_world.windows(2).enumerate() {
            let dx = seg[1].x - seg[0].x;
            let dy = seg[1].y - seg[0].y;
            let seg_len = dx.hypot(dy);
            if seg_len > longest_len {
                longest_len = seg_len;
                longest_mid = Vec2::new((seg[0].x + seg[1].x) * 0.5, (seg[0].y + seg[1].y) * 0.5);
            }
            if seg_len < 16.0 {
                continue;
            }
            let is_horiz = dy.abs() <= dx.abs();
            let orient_cost = if is_horiz { 0.0 } else { 40.0 };
            let stub_bonus = if seg_idx == 0 && seg_len >= pill_sz.x + 12.0 {
                -15.0
            } else {
                0.0
            };
            for t in [0.5_f32, 0.35, 0.65, 0.22, 0.78] {
                let edge_margin = (t.min(1.0 - t)) * seg_len;
                if seg_len >= 28.0 && edge_margin < 8.0 {
                    continue;
                }
                let pt = Vec2::new(seg[0].x + dx * t, seg[0].y + dy * t);
                let dist_cost = (t - 0.5).abs() * 20.0;
                candidates.push((pt, orient_cost + stub_bonus + dist_cost));
            }
        }
        if candidates.is_empty() {
            candidates.push((longest_mid, 100.0));
        }

        let mut best_pt = None;
        let mut best_score = f32::INFINITY;
        for &(pt, base_cost) in &candidates {
            let rect = (pt.x - hw, pt.y - hh, pt.x + hw, pt.y + hh);
            let mut hits_pill = false;
            pill_grid.for_each_candidate(rect, 4.0, &mut pill_seen, &mut stamp, |pi| {
                if rect_overlaps_padded(rect, placed[pi].rect, 4.0) {
                    hits_pill = true;
                    return true;
                }
                false
            });
            if hits_pill {
                continue;
            }

            let mut hits_node = false;
            node_grid.for_each_candidate(rect, 3.0, &mut node_seen, &mut stamp, |ni| {
                if rect_overlaps_padded(rect, node_rects[ni], 3.0) {
                    hits_node = true;
                    return true;
                }
                false
            });

            let mut other_wire_crossings = 0usize;
            wire_stamp = wire_stamp.wrapping_add(1);
            if wire_stamp == 0 {
                wire_hit_stamp.fill(0);
                wire_stamp = 1;
            }
            let cur_ws = wire_stamp;
            seg_grid.for_each_candidate(rect, 0.0, &mut seg_seen, &mut stamp, |si| {
                let s = &seg_entries[si];
                if s.wire_idx != w_idx
                    && wire_hit_stamp[s.wire_idx] != cur_ws
                    && segment_hits_rect(s.p0, s.p1, rect)
                {
                    wire_hit_stamp[s.wire_idx] = cur_ws;
                    other_wire_crossings += 1;
                }
                false
            });

            let score = base_cost
                + if hits_node { 20_000.0 } else { 0.0 }
                + (other_wire_crossings as f32) * 500.0;
            if score < best_score {
                best_score = score;
                best_pt = Some((pt, rect));
            }
        }

        let Some((chosen_pt, chosen_rect)) = best_pt else {
            continue;
        };
        let mut duplicate_bundle = false;
        pill_grid.for_each_candidate(chosen_rect, 48.0, &mut pill_seen, &mut stamp, |pi| {
            let p = &placed[pi];
            if p.label == *label
                && (p.to_pin == wire.to_pin || p.from_pin == wire.from_pin)
                && ((p.rect.0 + p.rect.2) * 0.5 - chosen_pt.x)
                    .hypot((p.rect.1 + p.rect.3) * 0.5 - chosen_pt.y)
                    < 48.0
            {
                duplicate_bundle = true;
                return true;
            }
            false
        });
        if duplicate_bundle {
            continue;
        }

        let pill_idx = placed.len();
        placed.push(PlacedRecord {
            rect: chosen_rect,
            label: label.clone(),
            from_pin: wire.from_pin,
            to_pin: wire.to_pin,
        });
        pill_grid.insert(pill_idx, chosen_rect);
        out.push(CachedPillAnchor {
            wire_idx: w_idx,
            center_world: chosen_pt,
            aabb: chosen_rect,
        });
    }
    out
}

/// Place multi-bit wire `[32b]` / live hex pills in world coordinates so they never pile on top
/// of each other, cover node bodies, or obscure parallel routing bundles.
#[cfg(test)]
fn place_bus_pills(wires: &[WirePaintItem], nodes: &[NodePaintItem]) -> Vec<PlacedBusPill> {
    let node_rects: Vec<(f32, f32, f32, f32)> = nodes
        .iter()
        .map(|n| (n.position.x, n.position.y, n.position.x + n.size.x, n.position.y + n.size.y))
        .collect();
    let inputs: Vec<PillWireInput<'_>> = wires
        .iter()
        .map(|w| PillWireInput {
            from_pin: w.from_pin,
            to_pin: w.to_pin,
            points_world: &w.points_world,
            sample_label: w.bus_label.clone(),
        })
        .collect();
    place_bus_pills_core(&inputs, &node_rects)
        .into_iter()
        .filter_map(|anchor| {
            let w = &wires[anchor.wire_idx];
            Some(PlacedBusPill {
                center_world: anchor.center_world,
                aabb: anchor.aabb,
                label: w.bus_label.clone()?,
                color_hex: w.color_hex,
            })
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Board Background
// ---------------------------------------------------------------------------

/// Flat solder-mask fill with a faint grid that follows zoom: minor lines fade out as they get
/// dense, major lines (every 5 cells) stay.
fn paint_board_grid(bounds: Bounds<Pixels>, vp: Viewport, window: &mut Window) {
    window.paint_quad(fill(bounds, rgb(theme::MASK_DEEP)));
    let origin = bounds.origin;
    let (bx, by) = (origin.x.as_f32(), origin.y.as_f32());
    let (bw, bh) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
    let world_tl = screen_to_world(origin, vp, origin);
    let world_br = screen_to_world(point(px(bx + bw), px(by + bh)), vp, origin);

    let minor_px = GRID_SIZE * vp.zoom;
    let minor_alpha = ((minor_px - 9.0) / 8.0).clamp(0.0, 1.0);
    for (step, every, alpha, hex) in [
        (GRID_SIZE, 5, minor_alpha, theme::MASK_HAIR),
        (MAJOR_GRID_SIZE, 1, 1.0, theme::MASK_HAIR_MAJOR),
    ] {
        if alpha <= 0.0 {
            continue;
        }
        let col = theme::rgba_hex(hex, alpha);
        let (x0, x1) = ((world_tl.x / step).floor() as i32, (world_br.x / step).ceil() as i32);
        let (y0, y1) = ((world_tl.y / step).floor() as i32, (world_br.y / step).ceil() as i32);
        if x1 - x0 > 400 || y1 - y0 > 400 {
            continue;
        }
        for gx in x0..=x1 {
            if every > 1 && gx.rem_euclid(every) == 0 {
                continue;
            }
            let sx = world_to_screen(Vec2::new(gx as f32 * step, 0.0), vp, origin).x.as_f32().round();
            window.paint_quad(fill(
                Bounds::new(point(px(sx), px(by)), size(px(1.0), px(bh))),
                col,
            ));
        }
        for gy in y0..=y1 {
            if every > 1 && gy.rem_euclid(every) == 0 {
                continue;
            }
            let sy = world_to_screen(Vec2::new(0.0, gy as f32 * step), vp, origin).y.as_f32().round();
            window.paint_quad(fill(
                Bounds::new(point(px(bx), px(sy)), size(px(bw), px(1.0))),
                col,
            ));
        }
    }
}

// ---------------------------------------------------------------------------
// Canvas Vector & Signal Painting Pipeline
// ---------------------------------------------------------------------------

fn paint_schematic_canvas(
    bounds: Bounds<Pixels>,
    vp: Viewport,
    snap: &CanvasPaintSnapshot,
    window: &mut Window,
    cx: &mut App,
) {
    let origin = bounds.origin;
    let br_screen = point(
        bounds.origin.x + bounds.size.width,
        bounds.origin.y + bounds.size.height,
    );
    let vis_tl = screen_to_world(origin, vp, origin);
    let vis_br = screen_to_world(br_screen, vp, origin);
    // Generous margin keeps port labels, pin halos, key caps, and thick traces smooth at edges.
    let vis_rect = (vis_tl.x, vis_tl.y, vis_br.x, vis_br.y);
    let cull_pad = 160.0;

    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        // 1. Board + grid
        paint_board_grid(bounds, vp, window);

        // 2. Empty-board affordance
        if let Some((gl, gr, gy)) = snap.empty_hint {
            // Sit in the gap between inputs and outputs, never across a terminal lead.
            let left = world_to_screen(Vec2::new(gl, gy), vp, origin);
            let right = world_to_screen(Vec2::new(gr, gy), vp, origin).x.as_f32();
            let gap = right - left.x.as_f32();
            let (hw, hh) = ((gap - 48.0).min(300.0), 72.0);
            let cxp = left.x.as_f32() + gap * 0.5;
            let cyp = left.y.as_f32();
            if hw >= 140.0 {
            let mut pb = PathBuilder::stroke(px(1.5)).dash_array(&[px(6.0), px(5.0)]);
            let (x0, y0, x1, y1) = (cxp - hw * 0.5, cyp - hh * 0.5, cxp + hw * 0.5, cyp + hh * 0.5);
            pb.add_polygon(
                &[
                    point(px(x0), px(y0)),
                    point(px(x1), px(y0)),
                    point(px(x1), px(y1)),
                    point(px(x0), px(y1)),
                ],
                true,
            );
            if let Ok(path) = pb.build() {
                window.paint_path(path, rgb(theme::STEEL_500));
            }
            paint_ui_text(
                window,
                cx,
                "Drag a part from the tray",
                UiTextArgs {
                    anchor_x: cxp,
                    center_y: cyp,
                    font_size: theme::T15,
                    weight: FontWeight::MEDIUM,
                    color: rgb(theme::INK_3),
                    align: 0.5,
                },
            );
            }
        }

        // 3. Machine device (under wires so terminal leads read on top)
        if let Some(dev) = &snap.device {
            let tl = world_to_screen(dev.pos, vp, origin);
            let rect = Bounds::new(tl, size(px(dev.size.x * vp.zoom), px(dev.size.y * vp.zoom)));
            dev.device.paint(rect, vp.zoom, window);
        }

        // 3b. Hint ghost blueprint: faint parts and dashed amber wires under the real board
        if let Some(ghost) = &snap.ghost {
            let wire_w = (1.5 * vp.zoom).max(1.0);
            for route in &ghost.wires {
                let aabb = polyline_aabb(route);
                if !rect_overlaps_padded(aabb, vis_rect, 16.0) {
                    continue;
                }
                let pts: Vec<Point<Pixels>> = route.iter().map(|&p| world_to_screen(p, vp, origin)).collect();
                paint_trace(window, &pts, wire_w, 6.0 * vp.zoom, theme::rgba_hex(theme::AMBER, 0.55), true);
            }
            for (kind, label, pos, node_size) in &ghost.parts {
                let nr = (pos.x, pos.y, pos.x + node_size.x, pos.y + node_size.y);
                if !rect_overlaps_padded(nr, vis_rect, cull_pad) {
                    continue;
                }
                let tl = world_to_screen(*pos, vp, origin);
                let rect = Bounds::new(tl, size(px(node_size.x * vp.zoom), px(node_size.y * vp.zoom)));
                gate_shapes::paint_blueprint_ghost(kind, label, rect, vp.zoom, window, cx);
            }
        }

        // 4. Flat wires: copper 0, green 1, bright segment travels on value change (frustum-culled)
        let mut screen_pts: Vec<Point<Pixels>> = Vec::with_capacity(8);
        for wire in &snap.wires {
            if !rect_overlaps_padded(wire.aabb, vis_rect, 12.0) {
                continue;
            }
            screen_pts.clear();
            screen_pts.extend(wire.points_world.iter().map(|&p| world_to_screen(p, vp, origin)));
            let is_bus = wire.width > 1;
            let base_w = ((if is_bus { 3.5 } else { 2.0 }) * vp.zoom).max(1.0);
            let chamfer = 6.0 * vp.zoom;
            let a = snap.board_alpha;

            if wire.selected {
                paint_trace(window, &screen_pts, base_w + 4.0 * vp.zoom.max(0.5), chamfer, theme::rgba_hex(theme::AMBER, a), false);
            } else if wire.hovered {
                paint_trace(window, &screen_pts, base_w + 3.0 * vp.zoom.max(0.5), chamfer, theme::rgba_hex(theme::STEEL_500, a), false);
            }

            match &wire.pulse {
                Some(pulse) => {
                    paint_trace(window, &screen_pts, base_w, chamfer, theme::rgba_hex(pulse.old_color_hex, a), false);
                    if pulse.progress > 0.0 {
                        let chamfered = build_chamfered_points(&screen_pts, chamfer);
                        let done = gate_shapes::sample_polyline_prefix(&chamfered, pulse.progress);
                        paint_trace(window, &done, base_w, 0.0, theme::rgba_hex(wire.color_hex, a), false);
                        let head = gate_shapes::sample_polyline_span(
                            &chamfered,
                            (pulse.progress - PULSE_SPAN).max(0.0),
                            pulse.progress,
                        );
                        paint_trace(
                            window,
                            &head,
                            base_w + 1.0,
                            0.0,
                            theme::rgba_hex(pulse_hex(wire.color_hex), a),
                            false,
                        );
                    }
                }
                None => paint_trace(
                    window,
                    &screen_pts,
                    base_w,
                    chamfer,
                    theme::rgba_hex(wire.color_hex, a),
                    wire.is_high_z,
                ),
            }
        }

        // 4b. Non-overlapping bus width / live value pills placed in clear world corridors (culled)
        for pill in &snap.bus_pills {
            if !rect_overlaps_padded(pill.aabb, vis_rect, 16.0) {
                continue;
            }
            let center = world_to_screen(pill.center_world, vp, origin);
            gate_shapes::paint_bus_value_pill_at(center, &pill.label, pill.color_hex, vp.zoom, window, cx);
        }

        // 5. Live preview wire while wiring (green when it will snap to a valid pin)
        if let Some((src_pin, src_world, src_dir)) = snap.wiring_from {
            let snap_target = snap.hovered_pin.and_then(|hp| {
                let node = snap.nodes.iter().find(|n| n.pins.first().is_some_and(|p| p.pin_id.node == hp.node))?;
                let pin = node.pins.get(hp.index as usize)?;
                Some((pin, Vec2::new(node.position.x + pin.offset.x, node.position.y + pin.offset.y)))
            });
            let valid = snap_target.is_some_and(|(p, _)| is_valid_target(src_pin, src_dir, p));
            let invalid_hover = snap_target.is_some_and(|(p, _)| p.pin_id != src_pin) && !valid;
            let dst_world = match snap_target {
                Some((_, w)) if valid => Some(w),
                _ => snap.mouse_screen.map(|m| screen_to_world(m, vp, origin)),
            };
            if let Some(dst_world) = dst_world {
                let route: Vec<Point<Pixels>> = manhattan_wire_points(src_world, dst_world)
                    .into_iter()
                    .map(|p| world_to_screen(p, vp, origin))
                    .collect();
                let col = if valid {
                    theme::SIG_ONE
                } else if invalid_hover {
                    theme::SIG_X
                } else {
                    theme::AMBER
                };
                paint_trace(window, &route, (2.0 * vp.zoom).max(1.0), 6.0 * vp.zoom, rgb(col), !valid);
            }
        }

        // 6. Nodes, port labels and pins (frustum-culled with port-label margin)
        for node in &snap.nodes {
            let nr = (
                node.position.x,
                node.position.y,
                node.position.x + node.size.x,
                node.position.y + node.size.y,
            );
            if !rect_overlaps_padded(nr, vis_rect, cull_pad) {
                continue;
            }
            paint_node(node, snap, vp, origin, window, cx);
        }

        // 7. Snapping ghost while dragging a part from the tray
        if let Some(ghost) = &snap.dock_ghost {
            let tl = world_to_screen(ghost.world_pos, vp, origin);
            let rect = Bounds::new(
                tl,
                size(px(ghost.node_size.x * vp.zoom), px(ghost.node_size.y * vp.zoom)),
            );
            gate_shapes::paint_dock_drag_ghost(&ghost.kind, &ghost.label, rect, vp.zoom, window, cx);
        }

        // 8. Box selection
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
                theme::rgba_hex(theme::AMBER, 0.10),
                px(1.0),
                rgb(theme::AMBER),
                BorderStyle::Solid,
            ));
        }
    });
}

/// Does the wire being drawn have the wrong bus width for `pin`?
fn width_blocks(ctrl: &crate::controller::GameController, pin: PinId) -> bool {
    ctrl.wiring_from_pin
        .is_some_and(|src| ctrl.wire_width_problem(src, pin).is_some())
}

/// Can a wire started at `src` (direction `src_dir`) end on `pin`? Different part, opposite
/// direction, not blocked (already driven, or the wrong bus width).
fn is_valid_target(src: PinId, src_dir: PortDir, pin: &PinPaintItem) -> bool {
    if pin.pin_id.node == src.node || pin.blocked {
        return false;
    }
    matches!(
        (src_dir, pin.dir),
        (PortDir::Output, PortDir::Input)
            | (PortDir::Input, PortDir::Output)
            | (PortDir::InOut, _)
            | (_, PortDir::InOut)
    )
}

fn paint_node(
    node: &NodePaintItem,
    snap: &CanvasPaintSnapshot,
    vp: Viewport,
    origin: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let z = vp.zoom;
    let tl_raw = world_to_screen(node.position, vp, origin);
    let tl = point(tl_raw.x, px(tl_raw.y.as_f32() + node.y_settle_px));
    let w = node.size.x * z;
    let h = node.size.y * z;
    let rect = Bounds::new(tl, size(px(w), px(h)));
    let label_px = 13.0 * z;
    let label_col = theme::rgba_hex(theme::SILK, node.alpha);

    if let Some(edge_x) = node.terminal_edge {
        // Output port as a machine terminal: a lead from the pin into the device edge, name above.
        if let Some(pin) = node.pins.first() {
            let p = world_to_screen(
                Vec2::new(node.position.x + pin.offset.x, node.position.y + pin.offset.y),
                vp,
                origin,
            );
            let edge = world_to_screen(Vec2::new(edge_x, 0.0), vp, origin).x.as_f32();
            paint_trace(
                window,
                &[p, point(px(edge), p.y)],
                (2.0 * z).max(1.0),
                0.0,
                theme::rgba_hex(pin.color_hex, node.alpha),
                false,
            );
            paint_ui_text(
                window,
                cx,
                node.label.clone(),
                UiTextArgs {
                    anchor_x: edge - 6.0 * z,
                    center_y: p.y.as_f32() - 11.0 * z,
                    font_size: label_px,
                    weight: FontWeight::MEDIUM,
                    color: label_col,
                    align: 1.0,
                },
            );
        }
    } else {
        let style = HardwareNodeStyle {
            zoom: z,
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
            &node.stubs,
            style,
            window,
            cx,
        );

        // Port names sit beside the part (never truncated): left of switches, right of lamps.
        let mid_y = tl.y.as_f32() + h * 0.5;
        match node.kind {
            SchematicNodeKind::InputPort { .. } | SchematicNodeKind::InOutPort { .. } => {
                let x = tl.x.as_f32() - PORT_LABEL_GAP * z;
                paint_port_name(
                    window,
                    cx,
                    node,
                    mid_y,
                    z,
                    UiTextArgs {
                        anchor_x: x,
                        center_y: mid_y,
                        font_size: label_px,
                        weight: FontWeight::MEDIUM,
                        color: label_col,
                        align: 1.0,
                    },
                );
                // A key-bound input wears its key cap just below the switch (spec 8e).
                if let Some(key) = bound_key_cap(&node.kind) {
                    let lit = node.live_is_high;
                    gate_shapes::paint_key_cap(
                        window,
                        cx,
                        point(px(tl.x.as_f32() + w * 0.5), px(tl.y.as_f32() + h + 14.0 * z)),
                        key,
                        z,
                        node.alpha,
                        lit,
                    );
                }
            }
            SchematicNodeKind::OutputPort { .. } | SchematicNodeKind::Probe { .. } => {
                let x = tl.x.as_f32() + w + PORT_LABEL_GAP * z;
                paint_port_name(
                    window,
                    cx,
                    node,
                    mid_y,
                    z,
                    UiTextArgs {
                        anchor_x: x,
                        center_y: mid_y,
                        font_size: label_px,
                        weight: FontWeight::MEDIUM,
                        color: label_col,
                        align: 0.0,
                    },
                );
            }
            _ => {}
        }
    }

    // Verilog source-line link: amber brackets around the matching gate
    if node.verilog_highlighted {
        let pad = 6.0 * z;
        paint_corner_brackets(
            window,
            Bounds::new(
                point(px(tl.x.as_f32() - pad), px(tl.y.as_f32() - pad)),
                size(px(w + pad * 2.0), px(h + pad * 2.0)),
            ),
            (9.0 * z).max(3.0),
            (2.0 * z).max(1.0),
            rgb(theme::AMBER),
        );
    }

    let silhouette = gate_shapes::classify_silhouette(&node.kind);
    let is_dip_ic = matches!(
        silhouette,
        gate_shapes::HardwareSilhouetteKind::DipIc | gate_shapes::HardwareSilhouetteKind::Panel
    );
    let is_panel = silhouette == gate_shapes::HardwareSilhouetteKind::Panel;
    // MemoryBus and Keyboard draw their own integrated internal bus/gate port labels inside their panels.
    let paints_integrated_pins = matches!(
        node.kind,
        SchematicNodeKind::Device(
            bitlevel_core::DeviceKind::MemoryBus | bitlevel_core::DeviceKind::Keyboard { .. }
        )
    );
    let dot_r = (3.2 * z).clamp(1.2, 6.0);

    for pin in &node.pins {
        let p_world = Vec2::new(node.position.x + pin.offset.x, node.position.y + pin.offset.y);
        let sp_raw = world_to_screen(p_world, vp, origin);
        let sp = point(sp_raw.x, px(sp_raw.y.as_f32() + node.y_settle_px));
        let hovered = snap.hovered_pin == Some(pin.pin_id);

        // Pin feedback: hovered pin, wiring source, and every valid target while wiring
        match snap.wiring_from {
            Some((src, _, _)) if src == pin.pin_id => {
                paint_ring(window, sp, dot_r + 4.0, 1.5, rgb(theme::AMBER));
            }
            Some((src, _, src_dir)) => {
                let valid = is_valid_target(src, src_dir, pin);
                if hovered {
                    let col = if valid { theme::SIG_ONE } else { theme::SIG_X };
                    paint_ring(window, sp, dot_r + 5.0, 2.0, rgb(col));
                } else if valid {
                    paint_ring(window, sp, dot_r + 3.5, 1.5, theme::rgba_hex(theme::AMBER, 0.55));
                }
            }
            None if hovered => {
                paint_ring(window, sp, dot_r + 4.0, 1.5, theme::rgba_hex(theme::SILK, 0.85));
            }
            None => {}
        }

        window.paint_quad(quad(
            Bounds::new(
                point(px(sp.x.as_f32() - dot_r), px(sp.y.as_f32() - dot_r)),
                size(px(dot_r * 2.0), px(dot_r * 2.0)),
            ),
            px(dot_r),
            theme::rgba_hex(pin.color_hex, node.alpha),
            px(0.0),
            transparent_black(),
            BorderStyle::Solid,
        ));

        // Pin names inside multi-pin DIP ICs and panels (scaled smoothly at every zoom).
        if is_dip_ic && !paints_integrated_pins && pin.name != "bus" {
            let label = if pin.width > 1 {
                format!("{}[{}]", pin.name, pin.width)
            } else {
                pin.name.clone()
            };
            let font_sz = 10.5 * z;
            let inset = if is_panel {
                8.0 * z
            } else {
                (w * 0.09).clamp(3.0 * z, 9.0 * z) + 5.0 * z
            };
            let col = theme::rgba_hex(theme::SILK_DIM, node.alpha);
            if pin.offset.x <= 1.0 {
                let extra = if pin.name.eq_ignore_ascii_case("clk") { 7.0 * z } else { 0.0 };
                paint_mono_text(
                    window,
                    cx,
                    label,
                    point(px(sp.x.as_f32() + inset + extra), px(sp.y.as_f32() - font_sz * 0.58)),
                    font_sz,
                    FontWeight::MEDIUM,
                    col,
                );
            } else if (pin.offset.x - node.size.x).abs() <= 1.5 {
                let y = sp.y.as_f32() - font_sz * 0.58;
                if font_sz < 3.5 {
                    let est_w = (label.chars().count().max(1) as f32) * font_sz * 0.55;
                    gate_shapes::paint_micro_text_bar(
                        window,
                        point(px(sp.x.as_f32() - est_w - inset), px(y)),
                        est_w,
                        font_sz,
                        col,
                    );
                } else {
                    let shaped = gate_shapes::shape_line_cached(
                        window,
                        label.into(),
                        font_sz,
                        theme::mono_font(FontWeight::MEDIUM),
                        col,
                    );
                    let _ = shaped.paint(
                        point(px(sp.x.as_f32() - shaped.width.as_f32() - inset), px(y)),
                        px(font_sz * 1.2),
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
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

/// Build the live Pin/Wire/Node hover readout data using a precomputed contention set.
fn describe_hover_target_with_contended(
    ctrl: &crate::controller::GameController,
    hovered_pin: Option<PinId>,
    hovered_node: Option<NodeId>,
    hovered_wire: Option<WireId>,
    contended: Option<&BTreeSet<PinId>>,
) -> Option<HoverReadout> {
    if let Some(pin_id) = hovered_pin {
        let node = ctrl.board_graph().node(pin_id.node)?;
        let pin = node.pins.get(pin_id.index as usize)?;
        let val = ctrl.live_pin_value(pin_id);
        let is_contended = match contended {
            Some(set) => set.contains(&pin_id),
            None => contended_sinks(ctrl.board_graph()).contains(&pin_id),
        };
        let (accent_hex, _, _) = signal_hex_for_vec(val.as_ref(), pin.width, is_contended);
        let kind_tag = match pin.dir {
            PortDir::Input => "IN",
            PortDir::Output => "OUT",
            PortDir::InOut => "IO",
        };
        let action_hint = match ctrl.wiring_from_pin {
            Some(src) if src == pin_id => "Click to cancel",
            Some(src) if src.node == pin_id.node => "Pick a pin on another part",
            Some(src) => ctrl
                .wire_width_problem(src, pin_id)
                .unwrap_or("Release or click to wire"),
            None => "Drag or click to wire",
        };
        return Some(HoverReadout {
            kind_tag,
            title: pin_display_name(ctrl, node, &pin.name, pin.dir),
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
        let is_contended = match contended {
            Some(set) => set.contains(&wire.to),
            None => contended_sinks(ctrl.board_graph()).contains(&wire.to),
        };
        let (accent_hex, _, _) = signal_hex_for_vec(val.as_ref(), wire.width, is_contended);
        let src_name = ctrl
            .board_graph()
            .node(wire.from.node)
            .and_then(|n| {
                n.pins
                    .get(wire.from.index as usize)
                    .map(|p| format!("From {}", pin_display_name(ctrl, n, &p.name, p.dir)))
            })
            .unwrap_or_else(|| "trace".into());
        return Some(HoverReadout {
            kind_tag: "WIRE",
            title: src_name,
            width_bits: wire.width,
            value_text: format_compact_val(val.as_ref(), wire.width),
            state_label: signal_state_label(val.as_ref(), wire.width),
            accent_hex,
            action_hint: "Click, then Delete to remove",
        });
    }

    let node_id = hovered_node?;
    let node = ctrl.board_graph().node(node_id)?;
    let (kind_tag, title, width_bits, val, action_hint) = match &node.kind {
        // Panels show their own state; no hover pill.
        SchematicNodeKind::Device(_)
        | SchematicNodeKind::Editor { .. }
        | SchematicNodeKind::Note { .. } => return None,
        SchematicNodeKind::InputPort { name, width, .. } => (
            "INPUT",
            ctrl.port_display_label(name),
            *width,
            ctrl.input_port_states
                .get(name)
                .cloned()
                .or_else(|| ctrl.live_pin_value(PinId { node: node.id, index: 0 })),
            "Click to flip 0 / 1",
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
            "Lights when its input is 1",
        ),
        SchematicNodeKind::Probe { label } => (
            "PROBE",
            label.clone(),
            1,
            ctrl.live_pin_value(PinId { node: node.id, index: 0 }),
            "Delete removes it",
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
                "Drag to move · Delete removes"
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
            let name = ctrl
                .custom_component_def(comp_ref)
                .map(|d| d.display_name.as_str())
                .unwrap_or(&comp_ref.id.0);
            let hint = if ctrl.is_user_custom_component(comp_ref) {
                "Click to rename or edit definition · Drag to move"
            } else {
                "Drag to move · Delete removes"
            };
            (
                "IC",
                format!("{name} {}", node.label),
                out_val.as_ref().map_or(1, LogicVec::width),
                out_val,
                hint,
            )
        }
    };

    let (accent_hex, _, _) = signal_hex_for_vec(val.as_ref(), width_bits, false);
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

/// Build the live Pin/Wire/Node hover readout data (for callers without cached geometry).
#[cfg(test)]
pub(crate) fn describe_hover_target(
    ctrl: &crate::controller::GameController,
    hovered_pin: Option<PinId>,
    hovered_node: Option<NodeId>,
    hovered_wire: Option<WireId>,
) -> Option<HoverReadout> {
    describe_hover_target_with_contended(ctrl, hovered_pin, hovered_node, hovered_wire, None)
}

fn render_hover_pill(readout: Option<HoverReadout>, exit_pill_visible: bool) -> Option<impl IntoElement> {
    let info = readout?;
    let top_y = if exit_pill_visible {
        OVERLAY_INSET + 46.0
    } else {
        OVERLAY_INSET
    };
    Some(
        div()
            .absolute()
            .top(px(top_y))
            .right(px(OVERLAY_INSET))
            .h_flex()
            .gap_2()
            .px_2p5()
            .py_1p5()
            .rounded(px(6.0))
            .bg(rgb(FLOAT_FILL))
            .child(
                div()
                    .size(px(8.0))
                    .rounded(px(2.0))
                    .flex_shrink_0()
                    .bg(rgb(info.accent_hex)),
            )
            .child(
                div()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(theme::T11))
                    .text_color(rgb(theme::INK))
                    .child(format!("{} = {}", info.title, info.value_text)),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(theme::INK_3))
                    .child(info.action_hint),
            ),
    )
}

// ---------------------------------------------------------------------------
// Floating Board Toolbar (bottom-left, flat ghost icon buttons) & Controls Popover
// ---------------------------------------------------------------------------

/// Flat ghost button for the board toolbar: no fill at rest, a tone on hover, darker when pressed.
/// `keys` is a GPUI keystroke spec shown in the tooltip.
fn tool_btn(
    id: &'static str,
    content: impl IntoElement,
    tip: &'static str,
    keys: Option<&'static str>,
    enabled: bool,
    selected: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(28.0))
        .min_w(px(28.0))
        .px_1()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .text_size(px(16.0))
        .text_color(rgb(if enabled { theme::INK_2 } else { theme::STEEL_RIM_HI }))
        .when(selected, |d| d.bg(rgb(theme::STEEL_600)).text_color(rgb(theme::INK)))
        .when(enabled, |d| {
            d.hover(|s| s.bg(rgb(theme::STEEL_600)).text_color(rgb(theme::INK)))
                .active(|s| s.bg(rgb(theme::STEEL_700)))
        })
        .tooltip(move |window, cx| {
            Tooltip::new(tip)
                .key_binding(keys.and_then(|k| Keystroke::parse(k).ok()).map(Kbd::new))
                .build(window, cx)
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .when(enabled, |d| d.focus_ring())
        .child(content)
}

fn toolbar_divider() -> Div {
    div().w(px(1.0)).h(px(16.0)).mx_1().bg(rgb(theme::STEEL_600))
}

fn board_has_clock(graph: &SchematicGraph) -> bool {
    graph.nodes.iter().any(|n| {
        matches!(
            n.kind,
            SchematicNodeKind::ClockSource { .. }
                | SchematicNodeKind::Primitive(
                    CellKind::Dff { .. } | CellKind::Dlatch | CellKind::Sram { .. }
                )
        )
    })
}

/// Zoom by `factor` around the center of the board.
fn zoom_board_center(app: &mut BitLevelApp, bounds: Bounds<Pixels>, factor: f32) {
    let center = point(
        bounds.origin.x + bounds.size.width * 0.5,
        bounds.origin.y + bounds.size.height * 0.5,
    );
    app.controller.viewport = zoom_around_cursor(app.controller.viewport, center, bounds.origin, factor);
}

fn fit_board(app: &mut BitLevelApp, bounds: Bounds<Pixels>) {
    let device = current_device_rect(&app.controller);
    app.controller.viewport = compute_fit_viewport(app.controller.board_graph(), device, bounds.size, 1.6);
}

/// Start the free-running clock task (stepped every 240 ms until `sim_running` turns off).
fn start_clock_task(
    ui_state: &Entity<SchematicUiState>,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) {
    let task_gen = ui_state.update(cx, |s, _| {
        s.sim_task_gen = s.sim_task_gen.wrapping_add(1);
        s.sim_task_gen
    });
    let ui_check = ui_state.clone();
    cx.spawn_in(window, async move |this, cx| {
        loop {
            cx.background_executor().timer(Duration::from_millis(240)).await;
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

fn render_floating_controls(
    app: &mut BitLevelApp,
    ui_state: Entity<SchematicUiState>,
    cx: &mut Context<BitLevelApp>,
) -> impl IntoElement {
    let zoom_pct = (app.controller.viewport.zoom * 100.0).round() as i32;
    let editable = app.controller.board_takes_edits();
    let can_undo = editable && !app.controller.undo_stack.is_empty();
    let can_redo = editable && !app.controller.redo_stack.is_empty();
    let has_clock = board_has_clock(app.controller.board_graph());
    let is_running = app.controller.sim_running;
    let show_help = ui_state.read(cx).show_help;
    // The blueprint toggle appears only once the hint revealed a ghost for this level.
    let ghost_shown = {
        let ui = ui_state.read(cx);
        let has_ghost = app.controller.editing_component().is_none()
            && app.controller.ghost_blueprint_active()
            && ui
                .ghost
                .as_ref()
                .is_some_and(|(id, g)| *id == app.controller.active_level_id.0 && g.is_some());
        has_ghost.then_some(!ui.ghost_hidden)
    };

    let (ui_out, ui_in, ui_fit, ui_run, ui_help, ui_ghost) = (
        ui_state.clone(),
        ui_state.clone(),
        ui_state.clone(),
        ui_state.clone(),
        ui_state.clone(),
        ui_state.clone(),
    );

    div()
        .absolute()
        .bottom(px(OVERLAY_INSET))
        .left(px(OVERLAY_INSET))
        .h_flex()
        .p_1()
        .gap_0p5()
        .rounded(px(6.0))
        .bg(rgb(FLOAT_FILL))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            tool_btn("flt-zoom-out", IconName::ZoomOut, "Zoom out", Some("cmd--"), true, false)
                .on_click(cx.listener(move |app, _, _, cx| {
                    zoom_board_center(app, ui_out.read(cx).canvas_bounds.get(), 1.0 / 1.18);
                    cx.notify();
                })),
        )
        .child(
            tool_btn(
                "flt-zoom-100",
                div()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(theme::T11))
                    .child(format!("{zoom_pct}%")),
                "Reset zoom to 100%",
                None,
                true,
                false,
            )
            .w(px(48.0))
            .on_click(cx.listener(|app, _, _, cx| {
                app.controller.viewport.zoom = 1.0;
                cx.notify();
            })),
        )
        .child(
            tool_btn("flt-zoom-in", IconName::ZoomIn, "Zoom in", Some("cmd-="), true, false)
                .on_click(cx.listener(move |app, _, _, cx| {
                    zoom_board_center(app, ui_in.read(cx).canvas_bounds.get(), 1.18);
                    cx.notify();
                })),
        )
        .child(
            tool_btn("flt-fit", IconName::Scan, "Fit the board", Some("cmd-0"), true, false)
                .on_click(cx.listener(move |app, _, _, cx| {
                    fit_board(app, ui_fit.read(cx).canvas_bounds.get());
                    cx.notify();
                })),
        )
        .child(toolbar_divider())
        .child({
            let btn = tool_btn("flt-undo", IconName::Undo2, "Undo", Some("cmd-z"), can_undo, false);
            if can_undo {
                btn.on_click(cx.listener(|app, _, _, cx| {
                    app.controller.undo();
                    cx.notify();
                }))
            } else {
                btn
            }
        })
        .child({
            let btn = tool_btn("flt-redo", IconName::Redo2, "Redo", Some("shift-cmd-z"), can_redo, false);
            if can_redo {
                btn.on_click(cx.listener(|app, _, _, cx| {
                    app.controller.redo();
                    cx.notify();
                }))
            } else {
                btn
            }
        })
        .when(has_clock, |bar| {
            bar.child(toolbar_divider())
                .child(
                    tool_btn("flt-step", IconName::StepForward, "Step the clock once", Some("space"), true, false)
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.controller.step_clock();
                            cx.notify();
                        })),
                )
                .child(
                    tool_btn(
                        "flt-run",
                        if is_running { IconName::Pause } else { IconName::Play },
                        if is_running { "Pause the clock" } else { "Run the clock" },
                        None,
                        true,
                        is_running,
                    )
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.controller.sim_running = !app.controller.sim_running;
                        if app.controller.sim_running {
                            start_clock_task(&ui_run, window, cx);
                        }
                        cx.notify();
                    })),
                )
        })
        .when_some(ghost_shown, |bar, shown| {
            bar.child(toolbar_divider()).child(
                tool_btn(
                    "flt-ghost",
                    if shown { IconName::Eye } else { IconName::EyeOff },
                    if shown { "Hide the blueprint" } else { "Show the blueprint" },
                    None,
                    true,
                    shown,
                )
                .on_click(cx.listener(move |_app, _, _, cx| {
                    ui_ghost.update(cx, |s, _| s.ghost_hidden = !s.ghost_hidden);
                    cx.notify();
                })),
            )
        })
        .child(toolbar_divider())
        .child({
            let is_fs = app.is_fullscreen_target(&FullscreenTarget::Board);
            tool_btn(
                "flt-fullscreen",
                if is_fs { IconName::Minimize } else { IconName::Maximize },
                if is_fs { "Exit fullscreen board" } else { "Fullscreen board" },
                Some("shift-cmd-f"),
                true,
                is_fs,
            )
            .on_click(cx.listener(|app, _, _, cx| {
                app.toggle_fullscreen_target(FullscreenTarget::Board, cx);
            }))
        })
        .child(toolbar_divider())
        .child(
            tool_btn(
                "flt-help",
                div().font_weight(FontWeight::SEMIBOLD).text_size(px(13.0)).child("?"),
                "Board controls",
                None,
                true,
                show_help,
            )
            .on_click(cx.listener(move |_app, _, _, cx| {
                ui_help.update(cx, |s, _| s.show_help = !s.show_help);
                cx.notify();
            })),
        )
}

/// "?" popover: every board gesture and shortcut in one short list.
fn render_help_popover(show: bool) -> Option<impl IntoElement> {
    if !show {
        return None;
    }
    const ROWS: [(&str, &str); 10] = [
        ("Place a part", "Drag from the tray"),
        ("Wire two pins", "Drag pin to pin, or click both"),
        ("Flip a switch", "Click it"),
        ("Move parts", "Drag them"),
        ("Select several", "Drag on the board, Shift-click"),
        ("Delete selection", "Delete"),
        ("Pan", "Scroll, Space-drag, middle-drag"),
        ("Zoom", "Pinch, ⌘ scroll, ⌘= / ⌘−"),
        ("Fit the board", "⌘0"),
        ("Undo / redo", "⌘Z / ⇧⌘Z"),
    ];
    Some(
        div()
            .absolute()
            .bottom(px(OVERLAY_INSET + 44.0))
            .left(px(OVERLAY_INSET))
            .w(px(336.0))
            .v_flex()
            .gap_1p5()
            .p_3()
            .rounded(px(6.0))
            .bg(rgb(FLOAT_FILL))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(px(theme::T13))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::INK))
                    .pb_1()
                    .child("Board controls"),
            )
            .children(ROWS.iter().map(|(what, how)| {
                div()
                    .h_flex()
                    .justify_between()
                    .gap_3()
                    .text_size(px(theme::T13))
                    .child(div().text_color(rgb(theme::INK_2)).child(*what))
                    .child(div().text_color(rgb(theme::INK_3)).child(*how))
            })),
    )
}

fn render_wiring_chip(app: &BitLevelApp, cx: &mut Context<BitLevelApp>) -> Option<impl IntoElement> {
    let src_pin = app.controller.wiring_from_pin?;
    let node = app.controller.board_graph().node(src_pin.node)?;
    let pin_name = node
        .pins
        .get(src_pin.index as usize)
        .map(|p| p.name.as_str())
        .unwrap_or("pin");
    let from = match &node.kind {
        SchematicNodeKind::InputPort { name, .. }
        | SchematicNodeKind::OutputPort { name, .. }
        | SchematicNodeKind::InOutPort { name, .. } => app.controller.port_display_label(name),
        _ => node
            .pins
            .get(src_pin.index as usize)
            .map(|p| pin_display_name(&app.controller, node, pin_name, p.dir))
            .unwrap_or_else(|| node.label.clone()),
    };

    Some(
        div()
            .absolute()
            .bottom(px(OVERLAY_INSET + 44.0))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .h_flex()
                    .gap_2()
                    .pl_3()
                    .pr_1()
                    .py_1()
                    .rounded(px(6.0))
                    .bg(rgb(FLOAT_FILL))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(div().size(px(8.0)).rounded(px(2.0)).bg(rgb(theme::AMBER)))
                    .child(
                        div()
                            .text_size(px(theme::T13))
                            .text_color(rgb(theme::INK))
                            .child(format!("Wiring from {from}: click a highlighted pin")),
                    )
                    .child(
                        tool_btn("sch-cancel-wire", IconName::Close, "Cancel wiring", Some("escape"), true, false)
                            .text_size(px(14.0))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.controller.wiring_from_pin = None;
                                cx.notify();
                            })),
                    ),
            ),
    )
}

/// Bottom-right selection action bar: lets the player extract selected logic into a reusable
/// component (`Make Component`) or delete the selection.
fn render_selection_actions(app: &BitLevelApp, cx: &mut Context<BitLevelApp>) -> Option<impl IntoElement> {
    if !app.controller.board_takes_edits() || app.controller.wiring_from_pin.is_some() {
        return None;
    }
    let count = app.controller.selected.len();
    if count == 0 {
        return None;
    }
    let extract_check = app.controller.can_extract_selection_to_component();
    let can_extract = extract_check.is_ok();
    let disabled_reason = extract_check.err().unwrap_or("");
    let count_label = if count == 1 {
        "1 selected".to_string()
    } else {
        format!("{count} selected")
    };

    Some(
        div()
            .id("selection-actions-bar")
            .absolute()
            .bottom(px(OVERLAY_INSET))
            .right(px(OVERLAY_INSET))
            .h_flex()
            .items_center()
            .gap_1p5()
            .p_1()
            .pl_2p5()
            .rounded(px(6.0))
            .bg(rgb(FLOAT_FILL))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(theme::T11))
                    .text_color(rgb(theme::INK_2))
                    .child(count_label),
            )
            .child({
                let btn = crate::materials::plate_button(
                    "sel-make-component",
                    "Make Component",
                    crate::materials::PlateKind::Secondary,
                    false,
                )
                .h(px(26.0))
                .px_2p5()
                .rounded(px(4.0))
                .text_size(px(theme::T13))
                .when(!can_extract, |b| b.opacity(0.45).cursor(CursorStyle::Arrow));
                if can_extract {
                    btn.on_click(cx.listener(|app, _, _, cx| {
                        match app.controller.extract_selection_to_component(None) {
                            Ok(comp_ref) => {
                                let name = app
                                    .controller
                                    .custom_component_def(&comp_ref)
                                    .map(|d| d.display_name.as_str())
                                    .unwrap_or(&comp_ref.id.0);
                                app.set_status(
                                    format!(
                                        "Created {name} — click it to rename or edit definition."
                                    ),
                                    false,
                                    cx,
                                );
                            }
                            Err(err) => app.set_status(err, true, cx),
                        }
                        cx.notify();
                    }))
                } else {
                    btn.tooltip(move |w, cx| crate::mission_bar::tooltip(disabled_reason, None, w, cx))
                }
            })
            .when(count == 1, |bar| {
                let single_id = app.controller.selected.first().copied();
                bar.when_some(single_id, |b, id| {
                    b.child(
                        tool_btn(
                            "sel-fullscreen",
                            IconName::Maximize,
                            "Fullscreen selected node",
                            Some("shift-cmd-f"),
                            true,
                            false,
                        )
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.enter_fullscreen_target(FullscreenTarget::Node(id), cx);
                        })),
                    )
                })
            })
            .child(
                tool_btn(
                    "sel-delete",
                    IconName::Delete,
                    "Delete selection",
                    Some("delete"),
                    true,
                    false,
                )
                .on_click(cx.listener(|app, _, _, cx| {
                    app.controller.delete_selected();
                    cx.notify();
                })),
            ),
    )
}

fn render_synth_error(app: &BitLevelApp) -> Option<impl IntoElement> {
    if app.controller.bench_mode != BenchMode::VerilogHw {
        return None;
    }
    let err = app.controller.synth_error.as_ref()?;
    let first_line = err.lines().next().unwrap_or(err.as_str());
    Some(
        div()
            .absolute()
            .top(px(OVERLAY_INSET))
            .right(px(OVERLAY_INSET))
            .max_w(px(440.0))
            .h_flex()
            .gap_2()
            .px_3()
            .py_1p5()
            .rounded(px(6.0))
            .bg(theme::rgba_hex(theme::DANGER, 0.16))
            .child(div().size(px(8.0)).rounded(px(2.0)).flex_shrink_0().bg(rgb(theme::DANGER)))
            .child(
                div()
                    .min_w_0()
                    .text_size(px(theme::T13))
                    .text_color(rgb(theme::INK))
                    .child(format!("Synthesis stopped: {first_line}")),
            ),
    )
}

// ---------------------------------------------------------------------------
// Public Entry Point
// ---------------------------------------------------------------------------

/// Render the board: canvas, on-board machine device, floating toolbar and overlays.
pub fn render(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let ui_state = ui_state(window, cx);
    let now = Instant::now();
    let device = board_device::snapshot(&app.controller);
    let fast_frozen = app.is_fast_run_active();

    let board_rev = app.controller.board_revision();
    let editing_tag = app.controller.editing_component().map(|c| c.display_tag());
    let context_key = format!(
        "{}::{:?}::{:?}::{:?}",
        app.controller.active_level_id.0,
        app.controller.active_sandbox_idx,
        app.controller.bench_mode,
        editing_tag
    );

    // 0. Ensure static board geometry (wire routes, AABBs, depths, contention, bus pill anchors)
    // is built once per `(board_revision, context_key)` rather than every frame.
    let geom: Rc<CachedBoardGeometry> = {
        let existing = ui_state.read(cx).cached_geometry.as_ref().and_then(|g| {
            (g.board_revision == board_rev && g.context_key == context_key).then(|| Rc::clone(g))
        });
        if let Some(g) = existing {
            g
        } else {
            let built = Rc::new(build_board_geometry(
                app.controller.board_graph(),
                board_rev,
                context_key.clone(),
            ));
            ui_state.update(cx, |s, _| {
                s.cached_geometry = Some(Rc::clone(&built));
                s.cached_snapshot = None;
            });
            built
        }
    };

    // 1. Prune selections, detect wire signal transitions for edge-sweep, and detect VHW node materializations
    let needs_anim_frame = if fast_frozen {
        false
    } else {
        let ctrl = &app.controller;
        let sim_rev = ctrl.sim_revision();
        let fit_on_open = device.is_some()
            || ctrl.editing_component().is_some()
            || (ctrl.is_layered() && !ctrl.layer.nodes.is_empty());
        let reduce_motion = theme::reduce_motion();
        let pulse_new_wires = ctrl.bench_mode == BenchMode::Build;
        let vhw_keys: Option<&BTreeMap<NodeId, u64>> = if ctrl.bench_mode == BenchMode::VerilogHw {
            ctrl.synth_layout.as_ref().map(|sl| &sl.stable_keys)
        } else {
            None
        };

        let ui_read = ui_state.read(cx);
        let context_changed = ui_read.last_graph_context != context_key;
        // Wire values only change with the sim revision (ticks, inputs, scrub) or the board itself;
        // animation frames in between just age the running pulses.
        let values_changed = context_changed
            || ui_read.last_edge_board_rev != board_rev
            || ui_read.last_edge_sim_rev != sim_rev;
        let need_edge_scan = values_changed
            || !ui_read.transitions.is_empty()
            || !ui_read.node_materializations.is_empty();

        if !need_edge_scan
            && ui_read.selected_wire.is_none_or(|w| geom.valid_wires.contains(&w))
            && ui_read.hovered_wire.is_none_or(|w| geom.valid_wires.contains(&w))
        {
            false
        } else {
            let current_wire_states: Option<BTreeMap<WireId, (u32, bool)>> = values_changed.then(|| {
                geom.wire_routes
                    .iter()
                    .map(|wr| {
                        let val = ctrl
                            .live_pin_value(wr.from_pin)
                            .or_else(|| ctrl.live_pin_value(wr.to_pin));
                        let (col, is_high, _) = signal_hex_for_vec(
                            val.as_ref(),
                            wr.width,
                            geom.contended.contains(&wr.to_pin),
                        );
                        (wr.wire_id, (col, is_high))
                    })
                    .collect()
            });

            ui_state.update(cx, |s, _| {
                if let Some(wid) = s.selected_wire
                    && !geom.valid_wires.contains(&wid)
                {
                    s.selected_wire = None;
                }
                if let Some(wid) = s.hovered_wire
                    && !geom.valid_wires.contains(&wid)
                {
                    s.hovered_wire = None;
                }

                s.last_edge_board_rev = board_rev;
                s.last_edge_sim_rev = sim_rev;

                if let Some(current_wire_states) = current_wire_states {
                    if s.last_graph_context != context_key {
                        s.last_graph_context = context_key;
                        s.prev_wire_states = current_wire_states;
                        s.transitions.clear();
                        s.node_materializations.clear();
                        s.prev_stable_keys = vhw_keys
                            .map(|m| m.values().copied().collect())
                            .unwrap_or_default();
                        s.autofit_pending = fit_on_open;
                        s.show_help = false;
                        s.ghost_hidden = false;
                        s.cached_snapshot = None;
                        return false;
                    }

                    if !reduce_motion {
                        for (&wid, &(new_col, new_high)) in &current_wire_states {
                            let old = match s.prev_wire_states.get(&wid) {
                                Some(&prev) => Some(prev),
                                None if pulse_new_wires => Some((SIG_UNKNOWN, false)),
                                None => None,
                            };
                            if let Some((old_col, old_high)) = old
                                && (old_col != new_col || old_high != new_high)
                            {
                                let depth = geom.wire_depths.get(&wid).copied().unwrap_or(0) as u64;
                                let start = now + Duration::from_millis(depth * STAGE_SWEEP_DELAY_MS);
                                s.transitions.insert(
                                    wid,
                                    WireTransition {
                                        old_color_hex: old_col,
                                        start,
                                    },
                                );
                            }
                        }
                    }
                    s.prev_wire_states = current_wire_states;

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
                }

                s.transitions.retain(|wid, tr| {
                    geom.valid_wires.contains(wid) && now < tr.start + WIRE_PULSE
                });
                let mat_dur = Duration::from_millis(MATERIALIZE_DURATION_MS);
                s.node_materializations
                    .retain(|nid, started| geom.valid_ids.contains(nid) && now < *started + mat_dur);

                !s.transitions.is_empty() || !s.node_materializations.is_empty()
            })
        }
    };

    app.controller.prune_selection();

    // Event-driven animation: only request frames while a pulse, materialize or the device animates.
    if !fast_frozen && (needs_anim_frame || device.as_ref().is_some_and(DeviceSnapshot::is_animating)) {
        window.request_animation_frame();
    }

    // After a level switch, fit the board once the canvas has real bounds so the machine is in view.
    let canvas_bounds = ui_state.read(cx).canvas_bounds.get();
    if ui_state.read(cx).autofit_pending && canvas_bounds.size.width.as_f32() > 50.0 {
        let rect = device
            .as_ref()
            .map(|d| device_world_rect(app.controller.board_graph(), d.world_size()));
        app.controller.viewport = open_fit_viewport(&app.controller, rect, canvas_bounds.size);
        ui_state.update(cx, |s, _| s.autofit_pending = false);
    }

    // Active Verilog editor line (1-based) for bidirectional source -> gate highlighting
    let active_verilog_line = if app.controller.bench_mode == BenchMode::VerilogHw {
        Some(app.verilog_editor.read(cx).cursor_position().line + 1)
    } else {
        None
    };

    // Build the hint's ghost blueprint once per level, the first time the player reveals it.
    if app.controller.editing_component().is_none() && app.controller.ghost_blueprint_active() {
        let level = &app.controller.active_level_id.0;
        if ui_state.read(cx).ghost.as_ref().is_none_or(|(id, _)| id != level) {
            let ghost = app.controller.active_level().and_then(|spec| {
                crate::verilog_layout::ghost_blueprint(
                    spec,
                    &app.controller.schematic,
                    app.controller.component_library(),
                )
            });
            let level = level.clone();
            ui_state.update(cx, |s, _| s.ghost = Some((level, ghost)));
        }
    }

    let snapshot: Rc<CanvasPaintSnapshot> = {
        let ui_ref = ui_state.read(cx);
        let keyboard_texts: Vec<(NodeId, String)> = geom
            .keyboard_node_ids
            .iter()
            .map(|&nid| (nid, format_keyboard_readout(app, nid)))
            .collect();
        let sim_token = if fast_frozen {
            0
        } else {
            app.controller.sim_revision().wrapping_mul(0x9E37_79B9_7F4A_7C15)
                ^ app.controller.pulse_tick
                ^ app.controller.scrub_cycle.unwrap_or(u64::MAX)
        };
        let key = SnapshotCacheKey {
            board_revision: board_rev,
            fast_frozen,
            sim_token,
            machine_outputs_len: if fast_frozen { 0 } else { app.controller.machine_outputs.len() },
            selected: app.controller.selected.iter().copied().collect(),
            hovered_pin: ui_ref.hovered_pin,
            hovered_node: ui_ref.hovered_node,
            hovered_wire: ui_ref.hovered_wire,
            selected_wire: ui_ref.selected_wire,
            wiring_from: app.controller.wiring_from_pin,
            active_verilog_line,
            keyboard_texts,
            dock_dragging: app.dock_drag.as_ref().is_some_and(|d| d.is_dragging),
            vhw_halted: app.controller.bench_mode == BenchMode::VerilogHw
                && app.controller.synth_error.is_some(),
            ghost_active: app.controller.editing_component().is_none()
                && app.controller.ghost_blueprint_active(),
            ghost_hidden: ui_ref.ghost_hidden,
            has_device: device.is_some(),
        };
        let can_reuse = !needs_anim_frame
            && !key.dock_dragging
            // Snapshot is world-space: panning needs no rebuild.
            && matches!(ui_ref.drag_mode, DragMode::None | DragMode::Panning { .. })
            && app.controller.wiring_from_pin.is_none()
            && (fast_frozen || !app.controller.sim_running)
            && !device.as_ref().is_some_and(DeviceSnapshot::is_animating);
        if can_reuse
            && let Some((cached_key, cached_snap)) = &ui_ref.cached_snapshot
            && *cached_key == key
        {
            Rc::clone(cached_snap)
        } else {
            let built = Rc::new(build_paint_snapshot(
                app,
                ui_ref,
                &geom,
                active_verilog_line,
                device,
                now,
            ));
            if can_reuse {
                ui_state.update(cx, |s, _| s.cached_snapshot = Some((key, Rc::clone(&built))));
            }
            built
        }
    };
    let paint_vp = app.controller.viewport;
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

    // The board is the main work surface: give it keyboard focus when nothing else has it, so
    // Delete, Esc, Space-pan and the zoom shortcuts work without a click first.
    if window.focused(cx).is_none() {
        window.focus(&canvas_focus, cx);
    }
    // Losing keyboard focus lets go of every key-bound input and held Keyboard key.
    let has_focus = canvas_focus.is_focused(window);
    if ui_state.read(cx).had_focus && !has_focus {
        app.controller.release_bound_keys();
        crate::system_board::release_held(app);
    }
    ui_state.update(cx, |s, _| s.had_focus = has_focus);
    let overlays = crate::board_overlays::render(app, &ui_state, window, cx);

    let show_help = ui_state.read(cx).show_help;
    let hovering_switch = hovered_pin.is_none()
        && hovered_node
            .and_then(|id| app.controller.board_graph().node(id))
            .is_some_and(|n| {
                matches!(
                    n.kind,
                    SchematicNodeKind::InputPort { .. } | SchematicNodeKind::InOutPort { .. }
                )
            });

    let hover_readout = if drag_mode_active || app.dock_drag.is_some() {
        None
    } else {
        describe_hover_target_with_contended(
            &app.controller,
            hovered_pin,
            hovered_node,
            hovered_wire,
            Some(&geom.contended),
        )
    };

    let canvas_cursor = if app.dock_drag.as_ref().is_some_and(|d| d.is_dragging) {
        CursorStyle::ClosedHand
    } else if app.controller.wiring_from_pin.is_some() || hovered_pin.is_some() {
        CursorStyle::Crosshair
    } else if drag_mode_active {
        CursorStyle::ClosedHand
    } else if space_held {
        CursorStyle::OpenHand
    } else if hovering_switch {
        CursorStyle::PointingHand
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
    let focus_keys = canvas_focus.clone();
    let focus_keys_up = canvas_focus.clone();
    let focus_mods = canvas_focus.clone();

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
        // drag on empty board to box-select, Space+drag pan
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
                let editable = app.controller.board_takes_edits();
                if let Some(pin_id) = hit_test_pin(
                    app.controller.board_graph(),
                    ev.position,
                    vp,
                    bounds.origin,
                    PIN_HIT_RADIUS_PX,
                )
                .filter(|p| app.controller.pin_takes_wires(*p))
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

                // 3. Node hit: resize corner, double-click action, or select (Shift toggles) & drag
                let world_pt = screen_to_world(ev.position, vp, bounds.origin);
                if let Some(node_id) = hit_test_node(app.controller.board_graph(), world_pt) {
                    let node = app.controller.board_graph().node(node_id).cloned();
                    if let Some(n) = node.as_ref().filter(|n| app.controller.node_is_editable(n.id) && in_resize_corner(n, world_pt, vp.zoom)) {
                        ui_down.update(cx, |s, _| {
                            s.drag_mode = DragMode::Resizing {
                                node: node_id,
                                start_world: world_pt,
                                start_size: n.size,
                                moved: false,
                            };
                        });
                        cx.notify();
                        return;
                    }
                    if ev.click_count >= 2
                        && node.as_ref().is_some_and(|n| crate::board_overlays::has_main_action(&n.kind))
                    {
                        app.controller.click_node(node_id, false);
                        ui_down.update(cx, |s, _| s.drag_mode = DragMode::None);
                        crate::board_overlays::node_main_action(app, &ui_down, node_id, window, cx);
                        cx.notify();
                        return;
                    }
                    let shift = ev.modifiers.shift;
                    let already = app.controller.selected.contains(&node_id);
                    if shift || !already {
                        app.controller.click_node(node_id, shift);
                    } else {
                        app.controller.selected_node = Some(node_id);
                    }
                    let collapse = !shift && already && app.controller.selected.len() > 1;
                    ui_down.update(cx, |s, _| s.selected_wire = None);
                    let dragged_ids: Vec<NodeId> = if app.controller.selected.contains(&node_id) {
                        app.controller.selected.iter().copied().collect()
                    } else {
                        Vec::new()
                    };

                    // Only the player's parts move; a synthesized circuit follows its code.
                    let nodes_with_offsets: Vec<(NodeId, Vec2)> = dragged_ids
                        .into_iter()
                        .filter(|id| app.controller.node_is_editable(*id))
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
                            collapse,
                        };
                        s.mouse_screen = Some(ev.position);
                    });
                    cx.notify();
                    return;
                }

                // 4. Wire hit: select wire, or double-click wire to delete immediately
                let wire_hit = if let Some(cached) = ui_down.read(cx).cached_geometry.as_ref() {
                    hit_test_cached_wire(
                        &cached.wire_routes,
                        ev.position,
                        vp,
                        bounds.origin,
                        WIRE_HIT_THRESHOLD_PX,
                    )
                } else {
                    hit_test_wire(
                        app.controller.board_graph(),
                        ev.position,
                        vp,
                        bounds.origin,
                        WIRE_HIT_THRESHOLD_PX,
                    )
                };
                if let Some(wire_id) = wire_hit {
                    app.controller.clear_selection();
                    if ev.click_count >= 2 && editable {
                        app.controller.delete_wire(wire_id);
                        ui_down.update(cx, |s, _| {
                            s.selected_wire = None;
                            s.hovered_wire = None;
                            s.drag_mode = DragMode::None;
                        });
                    } else {
                        ui_down.update(cx, |s, _| {
                            s.selected_wire = Some(wire_id);
                            s.drag_mode = DragMode::None;
                        });
                    }
                    cx.notify();
                    return;
                }

                // 5. Empty board: drag draws a selection box (Shift keeps the selection);
                //    a plain click clears the selection and closes the properties card.
                if !ev.modifiers.shift {
                    app.controller.clear_selection();
                }
                let base = app.controller.selected.clone();
                ui_down.update(cx, |s, _| {
                    s.selected_wire = None;
                    s.show_ic_popover = false;
                    s.show_help = false;
                    s.drag_mode = DragMode::BoxSelecting {
                        start_world: world_pt,
                        current_world: world_pt,
                        base,
                    };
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
                if !app.controller.board_takes_edits() {
                    return;
                }

                let bounds = ui_right.read(cx).canvas_bounds.get();
                let vp = app.controller.viewport;

                let wire_hit = if let Some(cached) = ui_right.read(cx).cached_geometry.as_ref() {
                    hit_test_cached_wire(
                        &cached.wire_routes,
                        ev.position,
                        vp,
                        bounds.origin,
                        WIRE_HIT_THRESHOLD_PX,
                    )
                } else {
                    hit_test_wire(
                        app.controller.board_graph(),
                        ev.position,
                        vp,
                        bounds.origin,
                        WIRE_HIT_THRESHOLD_PX,
                    )
                };
                if let Some(wire_id) = wire_hit {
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
                        ui_right.update(cx, |s, _| s.hovered_node = None);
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
            let world_pt = screen_to_world(ev.position, vp, bounds.origin);
            let is_wiring = app.controller.wiring_from_pin.is_some();

            // Skip all hover hit-testing while actively panning, dragging nodes, marquee-selecting,
            // or resizing; during wiring only pin hit-testing is needed for snap feedback.
            let (hovered_pin, hovered_node, hovered_wire) = match &drag {
                DragMode::Panning { .. }
                | DragMode::DraggingNodes { .. }
                | DragMode::BoxSelecting { .. }
                | DragMode::Resizing { .. } => (None, None, None),
                DragMode::Wiring { .. } => {
                    let pin = hit_test_pin(
                        app.controller.board_graph(),
                        ev.position,
                        vp,
                        bounds.origin,
                        PIN_HIT_RADIUS_PX,
                    );
                    (pin, None, None)
                }
                DragMode::None => {
                    let pin = hit_test_pin(
                        app.controller.board_graph(),
                        ev.position,
                        vp,
                        bounds.origin,
                        PIN_HIT_RADIUS_PX,
                    );
                    if pin.is_some() || is_wiring {
                        (pin, None, None)
                    } else if let Some(node) = hit_test_node(app.controller.board_graph(), world_pt)
                    {
                        (None, Some(node), None)
                    } else {
                        let wire = if let Some(cached) = ui_move.read(cx).cached_geometry.as_ref()
                        {
                            hit_test_cached_wire(
                                &cached.wire_routes,
                                ev.position,
                                vp,
                                bounds.origin,
                                WIRE_HIT_THRESHOLD_PX,
                            )
                        } else {
                            hit_test_wire(
                                app.controller.board_graph(),
                                ev.position,
                                vp,
                                bounds.origin,
                                WIRE_HIT_THRESHOLD_PX,
                            )
                        };
                        (None, None, wire)
                    }
                }
            };

            let mut needs_redraw = is_wiring;
            let editable = app.controller.board_takes_edits();

            match drag {
                DragMode::DraggingNodes {
                    nodes,
                    primary_node,
                    start_screen,
                    moved,
                    collapse,
                } => {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        let dist = ((ev.position.x.as_f32() - start_screen.x.as_f32()).powi(2)
                            + (ev.position.y.as_f32() - start_screen.y.as_f32()).powi(2))
                        .sqrt();
                        if editable && !nodes.is_empty() && (moved || dist > DRAG_THRESHOLD_PX) {
                            if !moved {
                                app.controller.begin_drag_snapshot();
                            }
                            app.controller.move_nodes_live(nodes.iter().map(|(nid, off)| {
                                (*nid, Vec2::new(world_pt.x - off.x, world_pt.y - off.y))
                            }));
                            if !moved {
                                ui_move.update(cx, |s, _| {
                                    s.drag_mode = DragMode::DraggingNodes {
                                        nodes,
                                        primary_node,
                                        start_screen,
                                        moved: true,
                                        collapse,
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
                DragMode::BoxSelecting { start_world, base, .. } => {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        app.controller.box_select(start_world, world_pt, false);
                        app.controller.selected.extend(base.iter().copied());
                        ui_move.update(cx, |s, _| {
                            s.drag_mode = DragMode::BoxSelecting {
                                start_world,
                                current_world: world_pt,
                                base,
                            };
                        });
                        needs_redraw = true;
                    } else {
                        ui_move.update(cx, |s, _| s.drag_mode = DragMode::None);
                    }
                }
                DragMode::Resizing {
                    node,
                    start_world,
                    start_size,
                    moved,
                } => {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        if !moved {
                            app.controller.begin_drag_snapshot();
                            ui_move.update(cx, |s, _| {
                                s.drag_mode = DragMode::Resizing {
                                    node,
                                    start_world,
                                    start_size,
                                    moved: true,
                                };
                            });
                        }
                        app.controller.resize_node_live(
                            node,
                            Vec2::new(
                                start_size.x + world_pt.x - start_world.x,
                                start_size.y + world_pt.y - start_world.y,
                            ),
                        );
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
                                && app.controller.board_takes_edits()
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
                        collapse,
                        ..
                    } => {
                        if collapse {
                            app.controller.click_node(primary_node, false);
                        }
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
        .on_key_down(cx.listener(move |app, ev: &KeyDownEvent, window, cx| {
            // Only keys typed while the board itself has focus are board shortcuts.
            if !focus_keys.is_focused(window) {
                return;
            }
            let mods = ev.keystroke.modifiers;
            // A machine's Keyboard selected on its own takes every key (⌘Esc lets go).
            if crate::system_board::key(app, &ev.keystroke.key, mods, true) {
                cx.stop_propagation();
                cx.notify();
                return;
            }
            // Key-bound inputs and a selected Keyboard node get the key before any shortcut.
            if !mods.platform && !mods.control && app.controller.key_event(&ev.keystroke.key, true) {
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if mods.platform || mods.control {
                let bounds = ui_key_down.read(cx).canvas_bounds.get();
                let handled = match ev.keystroke.key.as_str() {
                    "=" | "+" => {
                        zoom_board_center(app, bounds, 1.18);
                        true
                    }
                    "-" => {
                        zoom_board_center(app, bounds, 1.0 / 1.18);
                        true
                    }
                    "0" => {
                        fit_board(app, bounds);
                        true
                    }
                    _ => false,
                };
                if handled {
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
            }
            match ev.keystroke.key.as_str() {
                "escape" if ui_key_down.read(cx).show_help => {
                    ui_key_down.update(cx, |s, _| s.show_help = false);
                    cx.stop_propagation();
                    cx.notify();
                }
                "escape" => {
                    let had_local = app.dock_drag.is_some()
                        || app.controller.wiring_from_pin.is_some()
                        || app.controller.selected_node.is_some()
                        || ui_key_down.read(cx).selected_wire.is_some()
                        || !app.controller.selected.is_empty();
                    if had_local {
                        app.dock_drag = None;
                        app.controller.wiring_from_pin = None;
                        app.controller.clear_selection();
                        ui_key_down.update(cx, |s, _| {
                            s.selected_wire = None;
                            s.drag_mode = DragMode::None;
                            s.show_ic_popover = false;
                        });
                        cx.stop_propagation();
                        cx.notify();
                    }
                }
                "backspace" | "delete" if app.controller.board_takes_edits() => {
                    let sel_wire = ui_key_down.update(cx, |s, _| s.selected_wire.take());
                    if !app.controller.selected.is_empty() || app.controller.selected_node.is_some() {
                        app.controller.delete_selected();
                        cx.stop_propagation();
                        cx.notify();
                    } else if let Some(wid) = sel_wire {
                        app.controller.delete_wire(wid);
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
        .on_modifiers_changed(cx.listener(move |app, ev: &ModifiersChangedEvent, window, cx| {
            if focus_mods.is_focused(window) {
                crate::system_board::modifiers(app, ev.modifiers);
                cx.notify();
            }
        }))
        .on_key_up(cx.listener(move |app, ev: &KeyUpEvent, window, cx| {
            if !focus_keys_up.is_focused(window) {
                return;
            }
            if crate::system_board::key(app, &ev.keystroke.key, ev.keystroke.modifiers, false) {
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if app.controller.key_event(&ev.keystroke.key, false) {
                cx.notify();
            }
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
                    paint_schematic_canvas(bounds, paint_vp, &snapshot, window, cx);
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
                if !app.controller.board_takes_edits() {
                    cx.notify();
                    return;
                }
                let (canvas_bounds, dock_bounds, seq) = ui_dock_up.update(cx, |s, _| {
                    let seq = s.placement_seq;
                    s.placement_seq = s.placement_seq.wrapping_add(1);
                    (s.canvas_bounds.get(), s.dock_bounds.get(), seq)
                });
                let lib = app.controller.component_library();
                let (node_size, _) = default_geometry_for_kind(&drag.kind, lib);

                if drag.is_dragging {
                    if canvas_bounds.contains(&ev.position) && !dock_bounds.contains(&ev.position) {
                        let drop_pos = drop_world_pos_for_cursor(
                            ev.position,
                            app.controller.viewport,
                            canvas_bounds.origin,
                            node_size,
                        );
                        if let SchematicNodeKind::CustomComponent(comp_ref) = &drag.kind {
                            if let Err(err) =
                                app.controller.place_custom_component(comp_ref.clone(), drop_pos)
                            {
                                app.set_status(err, true, cx);
                            }
                        } else {
                            app.controller.place_component_at(drag.kind, drop_pos);
                        }
                    }
                } else {
                    let pos = next_placement_world_pos(app.controller.viewport, canvas_bounds, seq);
                    if let SchematicNodeKind::CustomComponent(comp_ref) = &drag.kind {
                        if let Err(err) = app.controller.place_custom_component(comp_ref.clone(), pos) {
                            app.set_status(err, true, cx);
                        }
                    } else {
                        app.controller.place_component_at(drag.kind, pos);
                    }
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
        .children(overlays)
        .child(render_floating_controls(app, ui_state, cx))
        .children(render_selection_actions(app, cx))
        .children(render_help_popover(show_help))
        .children(render_wiring_chip(app, cx))
        .children(render_synth_error(app))
        .children(render_hover_pill(hover_readout, app.fullscreen_target().is_some()))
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
    fn unknown_is_neutral_contention_is_red_and_device_sits_right_of_outputs() {
        let x = LogicVec::from_bit(LogicBit::X);
        assert_eq!(signal_hex_for_vec(Some(&x), 1, false).0, SIG_UNKNOWN);
        assert_eq!(signal_hex_for_vec(Some(&x), 1, true).0, theme::SIG_X);
        assert_eq!(signal_hex_for_vec(None, 1, false).0, SIG_UNKNOWN);
        assert_eq!(format_compact_val(None, 1), "–");

        let mut graph = SchematicGraph::new("dev");
        let out_pin = vec![PinLayout {
            name: "in".into(),
            dir: PortDir::Input,
            width: 1,
            offset: Vec2::new(0.0, 16.0),
        }];
        let y = graph.add_node(
            "y",
            SchematicNodeKind::OutputPort { name: "y".into(), width: 1 },
            Vec2::new(320.0, 96.0),
            Vec2::new(64.0, 32.0),
            out_pin,
        );
        let drv = |g: &mut SchematicGraph, name: &str| {
            g.add_node(
                name,
                SchematicNodeKind::Primitive(CellKind::Not),
                Vec2::new(160.0, 96.0),
                Vec2::new(64.0, 32.0),
                vec![PinLayout {
                    name: "y".into(),
                    dir: PortDir::Output,
                    width: 1,
                    offset: Vec2::new(64.0, 16.0),
                }],
            )
        };
        let a = drv(&mut graph, "a");
        let b = drv(&mut graph, "b");
        let sink = PinId { node: y, index: 0 };
        graph.add_wire(PinId { node: a, index: 0 }, sink, 1, Vec::new());
        assert!(contended_sinks(&graph).is_empty());
        graph.add_wire(PinId { node: b, index: 0 }, sink, 1, Vec::new());
        assert!(contended_sinks(&graph).contains(&sink));

        let (pos, sz) = device_world_rect(&graph, (160.0, 128.0));
        assert_eq!(pos.x, 384.0, "device starts at the output port's right edge");
        assert!(pos.y <= 96.0 && pos.y + sz.y >= 128.0, "device spans the output port");

        let canvas = size(px(800.0), px(600.0));
        let vp = compute_fit_viewport(&graph, Some((pos, sz)), canvas, 1.6);
        let br = world_to_screen(Vec2::new(pos.x + sz.x, pos.y + sz.y), vp, point(px(0.0), px(0.0)));
        assert!(br.x.as_f32() <= 800.0 && br.y.as_f32() <= 600.0, "FIT keeps the device in view");

        let target = PinPaintItem {
            pin_id: sink,
            name: "in".into(),
            dir: PortDir::Input,
            width: 1,
            offset: Vec2::new(0.0, 16.0),
            color_hex: SIG_UNKNOWN,
            blocked: false,
        };
        let src = PinId { node: a, index: 0 };
        assert!(is_valid_target(src, PortDir::Output, &target));
        assert!(!is_valid_target(src, PortDir::Output, &PinPaintItem { blocked: true, ..target }));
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
    fn key_bound_inputs_show_their_key_cap() {
        let bound = SchematicNodeKind::InputPort { name: "go".into(), width: 1, key: Some("space".into()) };
        let free = SchematicNodeKind::InputPort { name: "go".into(), width: 1, key: None };
        assert_eq!(bound_key_cap(&bound), Some("space"));
        assert_eq!(bound_key_cap(&free), None);
        assert_eq!(bound_key_cap(&SchematicNodeKind::Primitive(CellKind::Not)), None);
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
        assert_eq!(node_hud.state_label, "low");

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
        assert_eq!(pin_hud.state_label, "high");

        let wire_hud =
            describe_hover_target(&ctrl, None, None, Some(wire_id)).expect("wire readout");
        assert_eq!(wire_hud.kind_tag, "WIRE");
        assert_eq!(wire_hud.value_text, "1");
        assert_eq!(wire_hud.state_label, "high");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[::core::prelude::v1::test]
    fn bus_pills_never_overlap_each_other_on_dense_memory_bus() {
        let hub_pin = PinId { node: NodeId(99), index: 0 };
        let make_wire = |idx: u32, y: f32| {
            let points_world = vec![
                Vec2::new(192.0, y),
                Vec2::new(264.0, y),
                Vec2::new(264.0, 512.0),
                Vec2::new(288.0, 512.0),
            ];
            let aabb = polyline_aabb(&points_world);
            WirePaintItem {
                from_pin: PinId { node: NodeId(idx), index: 0 },
                to_pin: hub_pin,
                points_world,
                aabb,
                width: 32,
                color_hex: theme::SIG_BUS,
                is_high_z: false,
                hovered: false,
                selected: false,
                bus_label: Some("[32b]".to_string()),
                pulse: None,
            }
        };
        let wires = vec![
            make_wire(1, 576.0),
            make_wire(2, 688.0),
            make_wire(3, 800.0),
            make_wire(4, 888.0),
        ];
        let pills = place_bus_pills(&wires, &[]);
        assert_eq!(pills.len(), 4);
        let sz = gate_shapes::bus_pill_world_size("[32b]");
        for i in 0..pills.len() {
            for j in (i + 1)..pills.len() {
                let a = (
                    pills[i].center_world.x - sz.x * 0.5,
                    pills[i].center_world.y - sz.y * 0.5,
                    pills[i].center_world.x + sz.x * 0.5,
                    pills[i].center_world.y + sz.y * 0.5,
                );
                let b = (
                    pills[j].center_world.x - sz.x * 0.5,
                    pills[j].center_world.y - sz.y * 0.5,
                    pills[j].center_world.x + sz.x * 0.5,
                    pills[j].center_world.y + sz.y * 0.5,
                );
                assert!(
                    !rect_overlaps_padded(a, b, 1.0),
                    "pills {i} and {j} overlap: {:?} vs {:?}",
                    pills[i].center_world,
                    pills[j].center_world
                );
            }
        }
    }

    #[::core::prelude::v1::test]
    fn doom_board_geometry_cache_and_steady_state_prep_under_1ms() {
        let dir = std::env::temp_dir().join(format!(
            "bitlevel_perf_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let store = bitlevel_curriculum::ProgressStore::at_path(dir.join("save.json"));
        let mut ctrl = crate::controller::GameController::with_progress_store(store);
        ctrl.select_sandbox(4);
        ctrl.load_reference_solution();
        assert!(ctrl.synth_error.is_none(), "{:?}", ctrl.synth_error);

        let graph = ctrl.board_graph();
        assert!(
            graph.nodes.len() > 100 && graph.wires.len() > 200,
            "expected large Doom CPU board, got {} nodes / {} wires",
            graph.nodes.len(),
            graph.wires.len()
        );

        let t0 = std::time::Instant::now();
        let geom = build_board_geometry(graph, ctrl.board_revision(), "doom".into());
        let build_elapsed = t0.elapsed();
        assert!(
            build_elapsed.as_secs_f64() * 1000.0 < 100.0,
            "one-shot board geometry + spatial bus pill build took {:.2}ms (expected < 100ms)",
            build_elapsed.as_secs_f64() * 1000.0
        );
        assert!(!geom.pill_anchors.is_empty());

        // Verify frustum culling skips offscreen items on a 1200x800 viewport over the large CPU.
        let vis_rect = (0.0_f32, 0.0_f32, 1200.0_f32, 800.0_f32);
        let visible_nodes = graph
            .nodes
            .iter()
            .filter(|n| {
                rect_overlaps_padded(
                    (
                        n.position.x,
                        n.position.y,
                        n.position.x + n.size.x,
                        n.position.y + n.size.y,
                    ),
                    vis_rect,
                    160.0,
                )
            })
            .count();
        assert!(
            visible_nodes < graph.nodes.len(),
            "frustum culling should skip offscreen nodes ({visible_nodes} / {})",
            graph.nodes.len()
        );

        // Steady-state frame simulation across 60 frames: real pointer hit-testing
        // (`hit_test_pin` + `hit_test_node` + `hit_test_cached_wire`), viewport frustum culling,
        // and cached snapshot `Rc::clone` MUST all stay well under 1.0 ms/frame.
        let cached = std::rc::Rc::new(geom);
        let vp = Viewport {
            pan: Vec2::new(0.0, 0.0),
            zoom: 1.0,
        };
        let origin = point(px(0.0), px(0.0));
        let t_frames = std::time::Instant::now();
        let mut sink = 0usize;
        for f in 0..60 {
            let cursor = point(px(200.0 + (f as f32) * 8.0), px(180.0 + (f as f32) * 5.0));
            let world_pt = screen_to_world(cursor, vp, origin);
            let hp = hit_test_pin(graph, cursor, vp, origin, PIN_HIT_RADIUS_PX);
            let hn = if hp.is_none() {
                hit_test_node(graph, world_pt)
            } else {
                None
            };
            let hw = if hp.is_none() && hn.is_none() {
                hit_test_cached_wire(&cached.wire_routes, cursor, vp, origin, WIRE_HIT_THRESHOLD_PX)
            } else {
                None
            };
            let reuse = std::rc::Rc::clone(&cached);
            let vis_wires = reuse
                .wire_routes
                .iter()
                .filter(|wr| rect_overlaps_padded(wr.aabb, vis_rect, 12.0))
                .count();
            let vis_pills = reuse
                .pill_anchors
                .iter()
                .filter(|pa| rect_overlaps_padded(pa.aabb, vis_rect, 16.0))
                .count();
            sink += vis_wires
                + vis_pills
                + usize::from(hp.is_some())
                + usize::from(hn.is_some())
                + usize::from(hw.is_some());
        }
        let per_frame_ms = (t_frames.elapsed().as_secs_f64() * 1000.0) / 60.0;
        assert!(sink > 0);
        assert!(
            per_frame_ms < 1.0,
            "steady-state frame prep + hit-test + cull took {per_frame_ms:.4}ms/frame (expected < 1ms)"
        );
        println!(
            "[perf] Doom board: {} nodes, {} wires, {} pills | geom+pills={:.2}ms | culled visible={}/{} | steady_hit+cull+cache={:.4}ms/frame",
            graph.nodes.len(),
            graph.wires.len(),
            cached.pill_anchors.len(),
            build_elapsed.as_secs_f64() * 1000.0,
            visible_nodes,
            graph.nodes.len(),
            per_frame_ms
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
