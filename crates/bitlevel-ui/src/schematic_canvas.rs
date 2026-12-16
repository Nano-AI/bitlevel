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

use crate::app::BitLevelApp;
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
    hovered_node: Option<NodeId>,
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

/// Title line and body text a panel node (device, editor, note) paints.
fn panel_text(ctrl: &crate::controller::GameController, node: &SchematicNode) -> (String, String) {
    use bitlevel_core::DeviceKind as D;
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
                D::Keyboard { .. } => ctrl
                    .input_value(&bitlevel_core::keyboard_port_name(node.id))
                    .and_then(|v| v.to_u64())
                    .map(|code| held_key_label(code as u8))
                    .unwrap_or_default(),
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

/// Key cap text for the ASCII code a Keyboard node holds (empty when no key is held).
fn held_key_label(code: u8) -> String {
    match code {
        0 => String::new(),
        13 => "enter".into(),
        32 => "space".into(),
        8 => "bksp".into(),
        9 => "tab".into(),
        c if c.is_ascii_graphic() => (c as char).to_string(),
        c => format!("{c}"),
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

/// Paint one line of default UI-sans text. `align` places `anchor_x` at the left edge (0.0), the
/// center (0.5) or the right edge (1.0) of the text; `center_y` is the vertical center.
#[allow(clippy::too_many_arguments)]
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
#[allow(clippy::too_many_arguments)]
fn paint_port_name(
    window: &mut Window,
    cx: &mut App,
    node: &NodePaintItem,
    x: f32,
    mid_y: f32,
    label_px: f32,
    label_col: Rgba,
    z: f32,
    align: f32,
) {
    let has_caption = node.caption.is_some() && z >= 0.7;
    let name_y = if has_caption { mid_y - 7.0 * z } else { mid_y };
    paint_ui_text(window, cx, node.label.clone(), x, name_y, label_px, FontWeight::MEDIUM, label_col, align);
    if let Some(cap) = node.caption.filter(|_| has_caption) {
        paint_ui_text(
            window,
            cx,
            cap,
            x,
            mid_y + 9.0 * z,
            (label_px * 0.8).max(theme::T11),
            FontWeight::NORMAL,
            theme::rgba_hex(theme::INK_3, node.alpha),
            align,
        );
    }
}

fn paint_ui_text(
    window: &mut Window,
    cx: &mut App,
    text: impl Into<SharedString>,
    anchor_x: f32,
    center_y: f32,
    font_size: f32,
    weight: FontWeight,
    color: Rgba,
    align: f32,
) {
    let s: SharedString = text.into();
    if s.is_empty() {
        return;
    }
    let size_px = font_size.max(theme::T11);
    let mut font = window.text_style().font();
    font.weight = weight;
    let run = TextRun {
        len: s.len(),
        font,
        color: color.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().shape_line(s, px(size_px), &[run], None);
    let x = anchor_x - line.width.as_f32() * align;
    let _ = line.paint(
        point(px(x), px(center_y - size_px * 0.62)),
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
    points_world: Vec<Vec2>,
    width: usize,
    color_hex: u32,
    is_high_z: bool,
    hovered: bool,
    selected: bool,
    bus_label: Option<String>,
    pulse: Option<WirePulse>,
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
    viewport: Viewport,
    board_alpha: f32,
    wires: Vec<WirePaintItem>,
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

fn is_panel_kind(kind: &SchematicNodeKind) -> bool {
    matches!(
        kind,
        SchematicNodeKind::Device(_) | SchematicNodeKind::Editor { .. } | SchematicNodeKind::Note { .. }
    )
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

fn build_paint_snapshot(
    app: &BitLevelApp,
    ui: &SchematicUiState,
    active_verilog_line: Option<u32>,
    device: Option<DeviceSnapshot>,
    now: Instant,
) -> CanvasPaintSnapshot {
    let ctrl = &app.controller;
    let graph = ctrl.board_graph();
    let vhw_halted = ctrl.bench_mode == BenchMode::VerilogHw && ctrl.synth_error.is_some();
    let board_alpha = if vhw_halted { 0.40 } else { 1.0 };
    let contended = contended_sinks(graph);
    let driven: BTreeSet<PinId> = graph.wires.iter().map(|w| w.to).collect();
    let pulse_secs = WIRE_PULSE.as_secs_f32();

    let device = device.map(|d| {
        let (pos, size) = device_world_rect(graph, d.world_size());
        DeviceItem { device: d, pos, size }
    });
    let terminal_edge = device.as_ref().map(|d| d.pos.x);

    let wires = graph
        .wires
        .iter()
        .filter_map(|w: &Wire| {
            let points_world = wire_world_points(graph, w)?;
            let val = ctrl
                .live_pin_value(w.from)
                .or_else(|| ctrl.live_pin_value(w.to));
            let (color_hex, _, is_high_z) =
                signal_hex_for_vec(val.as_ref(), w.width, contended.contains(&w.to));
            let pulse = ui.transitions.get(&w.id).map(|tr| WirePulse {
                old_color_hex: tr.old_color_hex,
                progress: if now <= tr.start {
                    0.0
                } else {
                    theme::ease_out_cubic(now.saturating_duration_since(tr.start).as_secs_f32() / pulse_secs)
                },
            });
            Some(WirePaintItem {
                points_world,
                width: w.width,
                color_hex,
                is_high_z,
                hovered: ui.hovered_wire == Some(w.id),
                selected: ui.selected_wire == Some(w.id),
                bus_label: (w.width > 1).then(|| gate_shapes::format_bus_pill_text(val.as_ref(), w.width)),
                pulse,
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
            let pins = node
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
                        signal_hex_for_vec(val.as_ref(), p.width, contended.contains(&pin_id));
                    PinPaintItem {
                        pin_id,
                        name: p.name.clone(),
                        dir: p.dir,
                        width: p.width,
                        offset: p.offset,
                        color_hex,
                        blocked: driven.contains(&pin_id) || width_blocks(ctrl, pin_id),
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
                signal_hex_for_vec(primary_val.as_ref(), primary_width, contended.contains(&pin0));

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

            let (label, live_display_val) = if is_panel_kind(&node.kind) {
                panel_text(ctrl, node)
            } else {
                (label, format_compact_val(primary_val.as_ref(), primary_width))
            };

            NodePaintItem {
                label,
                caption,
                kind: node.kind.clone(),
                position: node.position,
                size: node.size,
                pins,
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
        viewport: ctrl.viewport,
        board_alpha,
        wires,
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
    snap: &CanvasPaintSnapshot,
    window: &mut Window,
    cx: &mut App,
) {
    let vp = snap.viewport;
    let origin = bounds.origin;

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
                cxp,
                cyp,
                theme::T15,
                FontWeight::MEDIUM,
                rgb(theme::INK_3),
                0.5,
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
            let wire_w = 1.5 * vp.zoom.clamp(0.7, 1.5);
            for route in &ghost.wires {
                let pts: Vec<Point<Pixels>> = route.iter().map(|&p| world_to_screen(p, vp, origin)).collect();
                paint_trace(window, &pts, wire_w, 6.0 * vp.zoom, theme::rgba_hex(theme::AMBER, 0.55), true);
            }
            for (kind, label, pos, node_size) in &ghost.parts {
                let tl = world_to_screen(*pos, vp, origin);
                let rect = Bounds::new(tl, size(px(node_size.x * vp.zoom), px(node_size.y * vp.zoom)));
                gate_shapes::paint_blueprint_ghost(kind, label, rect, vp.zoom, window, cx);
            }
        }

        // 4. Flat wires: copper 0, green 1, bright segment travels on value change
        for wire in &snap.wires {
            let screen_pts: Vec<Point<Pixels>> = wire
                .points_world
                .iter()
                .map(|&p| world_to_screen(p, vp, origin))
                .collect();
            let is_bus = wire.width > 1;
            let base_w = if is_bus { 3.5 } else { 2.0 } * vp.zoom.clamp(0.7, 1.5);
            let chamfer = 6.0 * vp.zoom;
            let a = snap.board_alpha;

            if wire.selected {
                paint_trace(window, &screen_pts, base_w + 4.0, chamfer, theme::rgba_hex(theme::AMBER, a), false);
            } else if wire.hovered {
                paint_trace(window, &screen_pts, base_w + 3.0, chamfer, theme::rgba_hex(theme::STEEL_500, a), false);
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

            if let Some(label) = &wire.bus_label {
                gate_shapes::paint_bus_value_pill(&screen_pts, label, wire.color_hex, vp.zoom, window, cx);
            }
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
                paint_trace(window, &route, 2.0 * vp.zoom.clamp(0.8, 1.4), 6.0 * vp.zoom, rgb(col), !valid);
            }
        }

        // 6. Nodes, port labels and pins
        for node in &snap.nodes {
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
    let label_px = (13.0 * z.clamp(0.8, 1.3)).max(theme::T11);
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
                2.0 * z.clamp(0.7, 1.5),
                0.0,
                theme::rgba_hex(pin.color_hex, node.alpha),
                false,
            );
            if z >= 0.5 {
                paint_ui_text(
                    window,
                    cx,
                    node.label.clone(),
                    edge - 6.0 * z,
                    p.y.as_f32() - 11.0 * z.clamp(0.8, 1.3),
                    label_px,
                    FontWeight::MEDIUM,
                    label_col,
                    1.0,
                );
            }
        }
    } else {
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
            &stubs,
            style,
            window,
            cx,
        );

        // Port names sit beside the part (never truncated): left of switches, right of lamps.
        if z >= 0.5 {
            let mid_y = tl.y.as_f32() + h * 0.5;
            match node.kind {
                SchematicNodeKind::InputPort { .. } | SchematicNodeKind::InOutPort { .. } => {
                    let x = tl.x.as_f32() - PORT_LABEL_GAP * z;
                    paint_port_name(window, cx, node, x, mid_y, label_px, label_col, z, 1.0);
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
                    paint_port_name(window, cx, node, x, mid_y, label_px, label_col, z, 0.0);
                }
                _ => {}
            }
        }
    }

    // Verilog source-line link: amber brackets around the matching gate
    if node.verilog_highlighted {
        let pad = 6.0 * z.clamp(0.75, 1.3);
        paint_corner_brackets(
            window,
            Bounds::new(
                point(px(tl.x.as_f32() - pad), px(tl.y.as_f32() - pad)),
                size(px(w + pad * 2.0), px(h + pad * 2.0)),
            ),
            (9.0 * z).clamp(6.0, 14.0),
            2.0,
            rgb(theme::AMBER),
        );
    }

    let is_dip_ic = matches!(
        gate_shapes::classify_silhouette(&node.kind),
        gate_shapes::HardwareSilhouetteKind::DipIc | gate_shapes::HardwareSilhouetteKind::Panel
    );
    let dot_r = (3.2 * z).clamp(2.5, 4.5);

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

        // Pin names inside multi-pin DIP ICs and panels (>= 11px; hidden below zoom 0.78);
        // a device's single `bus` pin needs no name.
        if is_dip_ic && z >= 0.78 && pin.name != "bus" {
            let label = if pin.width > 1 {
                format!("{}[{}]", pin.name, pin.width)
            } else {
                pin.name.clone()
            };
            let font_sz = (11.0 * z.clamp(0.95, 1.2)).max(theme::T11);
            let inset = (w * 0.12).max(9.0 * z);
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
                let approx_w = (label.len() as f32) * font_sz * 0.62;
                paint_mono_text(
                    window,
                    cx,
                    label,
                    point(px(sp.x.as_f32() - approx_w - inset), px(sp.y.as_f32() - font_sz * 0.58)),
                    font_sz,
                    FontWeight::MEDIUM,
                    col,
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
        let (accent_hex, _, _) = signal_hex_for_vec(
            val.as_ref(),
            pin.width,
            contended_sinks(ctrl.board_graph()).contains(&pin_id),
        );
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
        let (accent_hex, _, _) = signal_hex_for_vec(
            val.as_ref(),
            wire.width,
            contended_sinks(ctrl.board_graph()).contains(&wire.to),
        );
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
            (
                "IC",
                format!("{} {}", comp_ref.id.0, node.label),
                out_val.as_ref().map_or(1, LogicVec::width),
                out_val,
                "Drag to move · Delete removes",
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

fn render_hover_pill(readout: Option<HoverReadout>) -> Option<impl IntoElement> {
    let info = readout?;
    Some(
        div()
            .absolute()
            .top(px(OVERLAY_INSET))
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
        let has_ghost = app.controller.ghost_blueprint_active()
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

    // 1. Prune selections, detect wire signal transitions for edge-sweep, and detect VHW node materializations
    let needs_anim_frame = {
        let ctrl = &app.controller;
        let graph = ctrl.board_graph();
        let valid_ids: BTreeSet<NodeId> = graph.nodes.iter().map(|n| n.id).collect();
        let valid_wires: BTreeSet<WireId> = graph.wires.iter().map(|w| w.id).collect();
        let context_key = format!(
            "{}::{:?}::{:?}",
            ctrl.active_level_id.0, ctrl.active_sandbox_idx, ctrl.bench_mode
        );
        // A machine built from nodes is fitted into view like a mission machine.
        let fit_on_open = device.is_some() || (ctrl.is_layered() && !ctrl.layer.nodes.is_empty());
        let reduce_motion = theme::reduce_motion();
        let pulse_new_wires = ctrl.bench_mode == BenchMode::Build;
        let contended = contended_sinks(graph);

        let mut current_wire_states: BTreeMap<WireId, (u32, bool)> = BTreeMap::new();
        for w in &graph.wires {
            let val = ctrl
                .live_pin_value(w.from)
                .or_else(|| ctrl.live_pin_value(w.to));
            let (col, is_high, _) =
                signal_hex_for_vec(val.as_ref(), w.width, contended.contains(&w.to));
            current_wire_states.insert(w.id, (col, is_high));
        }
        let wire_depths = compute_wire_depths(graph);

        let vhw_keys: Option<&BTreeMap<NodeId, u64>> = if ctrl.bench_mode == BenchMode::VerilogHw {
            ctrl.synth_layout.as_ref().map(|sl| &sl.stable_keys)
        } else {
            None
        };

        ui_state.update(cx, |s, _| {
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
                s.autofit_pending = fit_on_open;
                s.show_help = false;
                s.ghost_hidden = false;
                return false;
            }

            // Value changes (and, in Build mode, freshly connected wires) send a pulse down the
            // wire, staggered by topological depth so it visibly propagates gate by gate.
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
                        let depth = wire_depths.get(&wid).copied().unwrap_or(0) as u64;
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

            // Prune finished or removed wire transitions
            s.transitions.retain(|wid, tr| {
                valid_wires.contains(wid) && now < tr.start + WIRE_PULSE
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

    app.controller.prune_selection();

    // Event-driven animation: only request frames while a pulse, materialize or the device animates.
    if needs_anim_frame || device.as_ref().is_some_and(DeviceSnapshot::is_animating) {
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
    if app.controller.ghost_blueprint_active() {
        let level = &app.controller.active_level_id.0;
        if ui_state.read(cx).ghost.as_ref().is_none_or(|(id, _)| id != level) {
            let ghost = app.controller.active_level().and_then(|spec| {
                crate::verilog_layout::ghost_blueprint(
                    spec,
                    &app.controller.schematic,
                    &app.controller.build_component_library(),
                )
            });
            let level = level.clone();
            ui_state.update(cx, |s, _| s.ghost = Some((level, ghost)));
        }
    }

    let snapshot = build_paint_snapshot(app, ui_state.read(cx), active_verilog_line, device, now);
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
                if let Some(wire_id) = hit_test_wire(
                    app.controller.board_graph(),
                    ev.position,
                    vp,
                    bounds.origin,
                    WIRE_HIT_THRESHOLD_PX,
                ) {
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
        .on_modifiers_changed(cx.listener(move |app, ev: &ModifiersChangedEvent, window, _| {
            if focus_mods.is_focused(window) {
                crate::system_board::modifiers(app, ev.modifiers);
            }
        }))
        .on_key_up(cx.listener(move |app, ev: &KeyUpEvent, window, cx| {
            if !focus_keys_up.is_focused(window) {
                return;
            }
            if crate::system_board::key(app, &ev.keystroke.key, ev.keystroke.modifiers, false) {
                cx.stop_propagation();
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
                if !app.controller.board_takes_edits() {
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
        .children(overlays)
        .child(render_floating_controls(app, ui_state, cx))
        .children(render_help_popover(show_help))
        .children(render_wiring_chip(app, cx))
        .children(render_synth_error(app))
        .children(render_hover_pill(hover_readout))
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
}
