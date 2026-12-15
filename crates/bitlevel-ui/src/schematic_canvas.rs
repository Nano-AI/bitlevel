//! Interactive GPU-accelerated 2D Schematic & Circuit Canvas (`PathBuilder`, `paint_quad`,
//! `paint_path`, pan/zoom/drag, orthogonal Manhattan wiring, 4-state live signal colors,
//! component palette, and live Verilog RTL mirror).
//!
//! Phase 3B UI module contract: keep
//! `pub fn render(app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>) -> AnyElement`.

use crate::app::BitLevelApp;
use crate::controller::EditorTab;
use crate::theme;
use bitlevel_core::{
    CellKind, ComponentRef, LogicBit, LogicVec, NodeId, PinId, PortDir, SchematicGraph,
    SchematicNode, SchematicNodeKind, Vec2, Viewport, Wire, TINY_TAPEOUT_CELL_BUDGET,
};
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;
use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::Duration;

// ---------------------------------------------------------------------------
// Precision EDA Canvas Color Constants
// ---------------------------------------------------------------------------

const CANVAS_BG: u32 = 0x090C12;
const GRID_MINOR_DOT: u32 = 0x1A2233;
const GRID_MAJOR_DOT: u32 = 0x2A364F;

const SIG_ZERO_HEX: u32 = 0x475569;
const SIG_ONE_HEX: u32 = 0x10B981;
const SIG_X_HEX: u32 = 0xF59E0B;
const SIG_Z_HEX: u32 = 0x8B5CF6;
const SIG_BUS_HEX: u32 = 0x38BDF8;

const CHIP_BG: u32 = 0x131924;
const CHIP_BG_HOVER: u32 = 0x182130;
const CHIP_HEADER_BG: u32 = 0x1A2232;
const CHIP_BORDER: u32 = 0x2D3B52;
const CHIP_BORDER_SELECTED: u32 = 0x38BDF8;

const CAT_IO_ACCENT: u32 = 0x38BDF8;
const CAT_GATE_ACCENT: u32 = 0x10B981;
const CAT_ARITH_ACCENT: u32 = 0xF59E0B;
const CAT_SEQ_ACCENT: u32 = 0xA855F7;
const CAT_IC_ACCENT: u32 = 0x2DD4BF;

const MIN_ZOOM: f32 = 0.35;
const MAX_ZOOM: f32 = 2.75;
const PIN_HIT_RADIUS_PX: f32 = 13.0;
const GRID_SIZE: f32 = 16.0;

// ---------------------------------------------------------------------------
// Transient Per-Window Interactive Canvas State (stored via window.use_keyed_state)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
enum DragMode {
    None,
    DraggingNode {
        node_id: NodeId,
        grab_offset: Vec2,
        start_screen: Point<Pixels>,
        moved: bool,
    },
    Panning {
        start_screen: Point<Pixels>,
        start_pan: Vec2,
    },
}

struct SchematicUiState {
    drag_mode: DragMode,
    mouse_screen: Option<Point<Pixels>>,
    canvas_bounds: Rc<Cell<Bounds<Pixels>>>,
    hovered_pin: Option<PinId>,
    hovered_node: Option<NodeId>,
    show_verilog_mirror: bool,
    placement_seq: u32,
    ic_package_seq: u32,
    sim_task_gen: u64,
}

impl Default for SchematicUiState {
    fn default() -> Self {
        Self {
            drag_mode: DragMode::None,
            mouse_screen: None,
            canvas_bounds: Rc::new(Cell::new(Bounds::new(
                point(px(0.0), px(0.0)),
                size(px(800.0), px(500.0)),
            ))),
            hovered_pin: None,
            hovered_node: None,
            show_verilog_mirror: false,
            placement_seq: 0,
            ic_package_seq: 1,
            sim_task_gen: 0,
        }
    }
}

// ---------------------------------------------------------------------------
// Palette Metadata
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct PaletteEntry {
    id: &'static str,
    title: &'static str,
    subtitle: &'static str,
    accent: u32,
    kind: PaletteSpawnKind,
}

#[derive(Clone)]
enum PaletteSpawnKind {
    InputPort,
    OutputPort,
    Clock,
    ConstOne,
    ConstZero,
    Probe,
    Primitive(CellKind, &'static str),
    RefIc(&'static str),
}

fn palette_categories() -> Vec<(&'static str, u32, Vec<PaletteEntry>)> {
    vec![
        (
            "I/O & CLOCK",
            CAT_IO_ACCENT,
            vec![
                PaletteEntry {
                    id: "pal-input",
                    title: "INPUT",
                    subtitle: "1b toggle switch",
                    accent: CAT_IO_ACCENT,
                    kind: PaletteSpawnKind::InputPort,
                },
                PaletteEntry {
                    id: "pal-output",
                    title: "OUTPUT",
                    subtitle: "1b LED probe",
                    accent: CAT_IO_ACCENT,
                    kind: PaletteSpawnKind::OutputPort,
                },
                PaletteEntry {
                    id: "pal-clk",
                    title: "CLK",
                    subtitle: "Clock source",
                    accent: CAT_IO_ACCENT,
                    kind: PaletteSpawnKind::Clock,
                },
                PaletteEntry {
                    id: "pal-const1",
                    title: "CONST 1",
                    subtitle: "Tie HIGH (VCC)",
                    accent: CAT_IO_ACCENT,
                    kind: PaletteSpawnKind::ConstOne,
                },
                PaletteEntry {
                    id: "pal-const0",
                    title: "CONST 0",
                    subtitle: "Tie LOW (GND)",
                    accent: CAT_IO_ACCENT,
                    kind: PaletteSpawnKind::ConstZero,
                },
                PaletteEntry {
                    id: "pal-probe",
                    title: "PROBE",
                    subtitle: "Signal tap",
                    accent: CAT_IO_ACCENT,
                    kind: PaletteSpawnKind::Probe,
                },
            ],
        ),
        (
            "LOGIC GATES",
            CAT_GATE_ACCENT,
            vec![
                PaletteEntry {
                    id: "pal-nand",
                    title: "NAND",
                    subtitle: "~(a & b)",
                    accent: CAT_GATE_ACCENT,
                    kind: PaletteSpawnKind::Primitive(CellKind::Nand, "NAND"),
                },
                PaletteEntry {
                    id: "pal-not",
                    title: "NOT",
                    subtitle: "~a inverter",
                    accent: CAT_GATE_ACCENT,
                    kind: PaletteSpawnKind::Primitive(CellKind::Not, "NOT"),
                },
                PaletteEntry {
                    id: "pal-and",
                    title: "AND",
                    subtitle: "a & b",
                    accent: CAT_GATE_ACCENT,
                    kind: PaletteSpawnKind::Primitive(CellKind::And, "AND"),
                },
                PaletteEntry {
                    id: "pal-or",
                    title: "OR",
                    subtitle: "a | b",
                    accent: CAT_GATE_ACCENT,
                    kind: PaletteSpawnKind::Primitive(CellKind::Or, "OR"),
                },
                PaletteEntry {
                    id: "pal-nor",
                    title: "NOR",
                    subtitle: "~(a | b)",
                    accent: CAT_GATE_ACCENT,
                    kind: PaletteSpawnKind::Primitive(CellKind::Nor, "NOR"),
                },
                PaletteEntry {
                    id: "pal-xor",
                    title: "XOR",
                    subtitle: "a ^ b parity",
                    accent: CAT_GATE_ACCENT,
                    kind: PaletteSpawnKind::Primitive(CellKind::Xor, "XOR"),
                },
                PaletteEntry {
                    id: "pal-xnor",
                    title: "XNOR",
                    subtitle: "~(a ^ b) eq",
                    accent: CAT_GATE_ACCENT,
                    kind: PaletteSpawnKind::Primitive(CellKind::Xnor, "XNOR"),
                },
            ],
        ),
        (
            "MUX & ARITH",
            CAT_ARITH_ACCENT,
            vec![
                PaletteEntry {
                    id: "pal-mux2",
                    title: "MUX2",
                    subtitle: "2:1 selector",
                    accent: CAT_ARITH_ACCENT,
                    kind: PaletteSpawnKind::Primitive(CellKind::Mux { select_bits: 1 }, "MUX2"),
                },
                PaletteEntry {
                    id: "pal-add8",
                    title: "ADD8",
                    subtitle: "8-bit adder IC",
                    accent: CAT_ARITH_ACCENT,
                    kind: PaletteSpawnKind::RefIc("ADD8"),
                },
                PaletteEntry {
                    id: "pal-alu8",
                    title: "ALU8",
                    subtitle: "8-bit ALU IC",
                    accent: CAT_ARITH_ACCENT,
                    kind: PaletteSpawnKind::RefIc("ALU8"),
                },
            ],
        ),
        (
            "SEQUENTIAL",
            CAT_SEQ_ACCENT,
            vec![
                PaletteEntry {
                    id: "pal-dff",
                    title: "DFF",
                    subtitle: "Edge flip-flop",
                    accent: CAT_SEQ_ACCENT,
                    kind: PaletteSpawnKind::Primitive(
                        CellKind::Dff {
                            async_reset: true,
                            reset_value: LogicVec::zeros(1),
                        },
                        "DFF",
                    ),
                },
                PaletteEntry {
                    id: "pal-reg8",
                    title: "REG8",
                    subtitle: "8-bit register",
                    accent: CAT_SEQ_ACCENT,
                    kind: PaletteSpawnKind::RefIc("REG8"),
                },
                PaletteEntry {
                    id: "pal-sram",
                    title: "SRAM",
                    subtitle: "16x8 memory",
                    accent: CAT_SEQ_ACCENT,
                    kind: PaletteSpawnKind::Primitive(
                        CellKind::Sram {
                            depth: 16,
                            width: 8,
                        },
                        "SRAM",
                    ),
                },
            ],
        ),
    ]
}

// ---------------------------------------------------------------------------
// Pure Coordinate, Routing & Hit-Testing Helpers (Unit Tested)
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

/// Compute a viewport that fits all schematic nodes comfortably inside `canvas_size`.
pub(crate) fn compute_fit_viewport(graph: &SchematicGraph, canvas_size: Size<Pixels>) -> Viewport {
    if graph.nodes.is_empty() || canvas_size.width.as_f32() <= 20.0 || canvas_size.height.as_f32() <= 20.0 {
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
    let pad = 64.0;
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

// ---------------------------------------------------------------------------
// Signal & Category Styling Helpers
// ---------------------------------------------------------------------------

fn signal_hex_for_vec(val: Option<&LogicVec>, width: usize) -> (u32, bool) {
    match val {
        Some(v) => {
            if v.has_unknown() {
                (SIG_X_HEX, false)
            } else if v.has_high_z() {
                (SIG_Z_HEX, false)
            } else if v.width() > 1 || width > 1 {
                if v.to_u128() == Some(0) {
                    (SIG_ZERO_HEX, false)
                } else {
                    (SIG_BUS_HEX, true)
                }
            } else if v.get(0) == LogicBit::One {
                (SIG_ONE_HEX, true)
            } else {
                (SIG_ZERO_HEX, false)
            }
        }
        None => {
            if width > 1 {
                (SIG_BUS_HEX, false)
            } else {
                (SIG_ZERO_HEX, false)
            }
        }
    }
}

fn rgba_with_alpha(hex: u32, alpha: f32) -> Rgba {
    let mut c = rgb(hex);
    c.a = alpha;
    c
}

fn node_category_accent(kind: &SchematicNodeKind) -> u32 {
    match kind {
        SchematicNodeKind::InputPort { .. }
        | SchematicNodeKind::OutputPort { .. }
        | SchematicNodeKind::InOutPort { .. }
        | SchematicNodeKind::Probe { .. }
        | SchematicNodeKind::ClockSource { .. } => CAT_IO_ACCENT,
        SchematicNodeKind::CustomComponent(_) => CAT_IC_ACCENT,
        SchematicNodeKind::Primitive(cell) => match cell {
            CellKind::Mux { .. }
            | CellKind::Add
            | CellKind::Sub
            | CellKind::Mul
            | CellKind::Shl
            | CellKind::Shr
            | CellKind::Sar
            | CellKind::Eq
            | CellKind::Lt
            | CellKind::Ltu => CAT_ARITH_ACCENT,
            CellKind::Dff { .. }
            | CellKind::Dlatch
            | CellKind::Sram { .. }
            | CellKind::Rom { .. } => CAT_SEQ_ACCENT,
            _ => CAT_GATE_ACCENT,
        },
    }
}

fn primitive_short_title(kind: &CellKind) -> String {
    match kind {
        CellKind::Nand => "NAND".into(),
        CellKind::And => "AND".into(),
        CellKind::Or => "OR".into(),
        CellKind::Nor => "NOR".into(),
        CellKind::Xor => "XOR".into(),
        CellKind::Xnor => "XNOR".into(),
        CellKind::Not => "NOT".into(),
        CellKind::Buf => "BUF".into(),
        CellKind::Const(v) => format!("CONST {}", v),
        CellKind::Mux { select_bits } => format!("MUX{}", 1usize << (*select_bits).min(4)),
        CellKind::Add => "ADD".into(),
        CellKind::Sub => "SUB".into(),
        CellKind::Mul => "MUL".into(),
        CellKind::Shl => "SHL".into(),
        CellKind::Shr => "SHR".into(),
        CellKind::Sar => "SAR".into(),
        CellKind::Eq => "EQ".into(),
        CellKind::Lt => "LT".into(),
        CellKind::Ltu => "LTU".into(),
        CellKind::Split { .. } => "SPLIT".into(),
        CellKind::Concat => "CONCAT".into(),
        CellKind::Dff { .. } => "DFF".into(),
        CellKind::Dlatch => "DLATCH".into(),
        CellKind::TriBuf => "TRIBUF".into(),
        CellKind::PullUp => "PULLUP".into(),
        CellKind::PullDown => "PULLDN".into(),
        CellKind::Sram { depth, width } => format!("SRAM {depth}x{width}"),
        CellKind::Rom { width, .. } => format!("ROM x{width}"),
        CellKind::CustomInst {
            component_id,
            version,
        } => format!("{component_id}@v{version}"),
        CellKind::Bl16Core { pipelined } => {
            if *pipelined {
                "BL16-PIPE".into()
            } else {
                "BL16-CPU".into()
            }
        }
        CellKind::BitPioCore { sm_count, .. } => format!("BitPIO x{sm_count}"),
    }
}

fn has_inversion_bubble(kind: &SchematicNodeKind) -> bool {
    matches!(
        kind,
        SchematicNodeKind::Primitive(
            CellKind::Nand | CellKind::Not | CellKind::Nor | CellKind::Xnor
        )
    )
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

fn next_unique_name(graph: &SchematicGraph, prefix: &str) -> String {
    let used: BTreeSet<&str> = graph
        .nodes
        .iter()
        .flat_map(|n| {
            let port_name = match &n.kind {
                SchematicNodeKind::InputPort { name, .. }
                | SchematicNodeKind::OutputPort { name, .. }
                | SchematicNodeKind::InOutPort { name, .. } => Some(name.as_str()),
                _ => None,
            };
            [Some(n.label.as_str()), port_name].into_iter().flatten()
        })
        .collect();
    for idx in 1..1000 {
        let candidate = format!("{prefix}{idx}");
        if !used.contains(candidate.as_str()) {
            return candidate;
        }
    }
    format!("{prefix}X")
}

fn next_placement_world_pos(
    viewport: Viewport,
    bounds: Bounds<Pixels>,
    seq: u32,
) -> Vec2 {
    let center_screen = point(
        bounds.origin.x + bounds.size.width * 0.5,
        bounds.origin.y + bounds.size.height * 0.5,
    );
    let base = screen_to_world(center_screen, viewport, bounds.origin);
    let col = (seq % 4) as f32;
    let row = ((seq / 4) % 4) as f32;
    Vec2::new(
        base.x - 48.0 + (col - 1.5) * 32.0,
        base.y - 24.0 + (row - 1.5) * 32.0,
    )
    .snap(GRID_SIZE)
}

// ---------------------------------------------------------------------------
// Canvas Vector & Text Painting Helpers
// ---------------------------------------------------------------------------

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

fn paint_centered_text(
    window: &mut Window,
    cx: &mut App,
    text: impl Into<SharedString>,
    center: Point<Pixels>,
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
    let origin = point(
        px(center.x.as_f32() - line.width.as_f32() * 0.5),
        px(center.y.as_f32() - font_size * 0.62),
    );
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
// Snapshot for Canvas Paint Closure (cheap immutable data captured per frame)
// ---------------------------------------------------------------------------

struct WirePaintItem {
    points_world: Vec<Vec2>,
    width: usize,
    color_hex: u32,
    is_active_high: bool,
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

struct CanvasPaintSnapshot {
    viewport: Viewport,
    wires: Vec<WirePaintItem>,
    nodes: Vec<NodePaintItem>,
    wiring_from: Option<(PinId, Vec2)>,
    mouse_screen: Option<Point<Pixels>>,
    hovered_pin: Option<PinId>,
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
            let (color_hex, is_active_high) = signal_hex_for_vec(val.as_ref(), w.width);
            Some(WirePaintItem {
                points_world: manhattan_wire_points(p0, p1),
                width: w.width,
                color_hex,
                is_active_high,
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
                let (color_hex, is_active_high) = signal_hex_for_vec(val.as_ref(), p.width);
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
                SchematicNodeKind::OutputPort { .. } | SchematicNodeKind::Probe { .. } => {
                    ctrl.live_pin_value(PinId { node: node.id, index: 0 })
                }
                SchematicNodeKind::ClockSource { .. } => {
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
            let (live_color_hex, live_is_high) =
                signal_hex_for_vec(primary_val.as_ref(), primary_width);
            let live_display_val = format_compact_val(primary_val.as_ref(), primary_width);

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
                selected: ctrl.selected_node == Some(node.id),
                hovered: ui.hovered_node == Some(node.id),
            }
        })
        .collect();

    let wiring_from = ctrl
        .wiring_from_pin
        .and_then(|pid| graph.pin_world_pos(pid).map(|pos| (pid, pos)));

    CanvasPaintSnapshot {
        viewport: ctrl.viewport,
        wires,
        nodes,
        wiring_from,
        mouse_screen: ui.mouse_screen,
        hovered_pin: ui.hovered_pin,
    }
}

// ---------------------------------------------------------------------------
// Canvas Paint Routine
// ---------------------------------------------------------------------------

fn paint_schematic_canvas(
    bounds: Bounds<Pixels>,
    snap: &CanvasPaintSnapshot,
    window: &mut Window,
    cx: &mut App,
) {
    let vp = snap.viewport;
    let origin = bounds.origin;

    // 1. Background fill
    window.paint_quad(fill(bounds, rgb(CANVAS_BG)));

    // Clip all canvas vector & text drawing tightly to the canvas viewport
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        // 2. Precision dot-grid scaled by viewport.zoom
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

            // Cap dot count defensively for extreme zoom-outs
            if (end_x - start_x) * (end_y - start_y) <= 14_000 {
                for gx in start_x..=end_x {
                    let wx = gx as f32 * minor_step_world;
                    let is_major_x = (wx / major_step_world).round() * major_step_world == wx;
                    for gy in start_y..=end_y {
                        let wy = gy as f32 * minor_step_world;
                        let is_major = is_major_x
                            && (wy / major_step_world).round() * major_step_world == wy;
                        let sp = world_to_screen(Vec2::new(wx, wy), vp, origin);
                        let dot_r = if is_major { 1.4 } else { 0.9 };
                        let dot_col = if is_major {
                            rgb(GRID_MAJOR_DOT)
                        } else {
                            rgb(GRID_MINOR_DOT)
                        };
                        window.paint_quad(fill(
                            Bounds::new(
                                point(px(sp.x.as_f32() - dot_r), px(sp.y.as_f32() - dot_r)),
                                size(px(dot_r * 2.0), px(dot_r * 2.0)),
                            ),
                            dot_col,
                        ));
                    }
                }
            }
        }

        // 3. Orthogonal Manhattan Wires
        for wire in &snap.wires {
            let screen_pts: Vec<Point<Pixels>> = wire
                .points_world
                .iter()
                .map(|&p| world_to_screen(p, vp, origin))
                .collect();
            let base_w = if wire.width > 1 { 3.0 } else { 2.0 } * vp.zoom.clamp(0.65, 1.5);
            let corner_r = 6.0 * vp.zoom;

            // Outer glow pass for active HIGH (`1`) or active bus wires
            if wire.is_active_high
                && let Some(glow_path) =
                    build_orthogonal_path(&screen_pts, px(base_w + 4.5), corner_r, false)
            {
                window.paint_path(glow_path, rgba_with_alpha(wire.color_hex, 0.22));
            }

            // Core crisp wire stroke
            if let Some(path) = build_orthogonal_path(&screen_pts, px(base_w), corner_r, false) {
                window.paint_path(path, rgb(wire.color_hex));
            }

            // Bus width badge pill at midpoint for multi-bit wires
            if wire.width > 1 && screen_pts.len() >= 2 {
                let mid_idx = screen_pts.len() / 2;
                let a = screen_pts[mid_idx - 1];
                let b = screen_pts[mid_idx];
                let mid = point(px((a.x.as_f32() + b.x.as_f32()) * 0.5), px((a.y.as_f32() + b.y.as_f32()) * 0.5));
                let pill_w = 24.0 * vp.zoom.clamp(0.75, 1.2);
                let pill_h = 14.0 * vp.zoom.clamp(0.75, 1.2);
                let pill_bounds = Bounds::new(
                    point(px(mid.x.as_f32() - pill_w * 0.5), px(mid.y.as_f32() - pill_h * 0.5)),
                    size(px(pill_w), px(pill_h)),
                );
                window.paint_quad(quad(
                    pill_bounds,
                    px(3.0),
                    rgb(0x0D1522),
                    px(1.0),
                    rgb(wire.color_hex),
                    BorderStyle::Solid,
                ));
                paint_centered_text(
                    window,
                    cx,
                    format!("[{}]", wire.width),
                    mid,
                    8.5 * vp.zoom.clamp(0.75, 1.2),
                    FontWeight::BOLD,
                    rgb(wire.color_hex),
                );
            }
        }

        // 4. Rubber-band interactive wire preview while wiring
        if let Some((src_pin, src_world)) = snap.wiring_from {
            let target_screen = snap
                .hovered_pin
                .filter(|&hp| hp != src_pin && hp.node != src_pin.node)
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
                let snapped_to_pin = snap
                    .hovered_pin
                    .is_some_and(|hp| hp != src_pin && hp.node != src_pin.node);
                let preview_col = if snapped_to_pin {
                    SIG_ONE_HEX
                } else {
                    SIG_BUS_HEX
                };
                if let Some(path) =
                    build_orthogonal_path(&route_screen, px(2.2), 6.0 * vp.zoom, true)
                {
                    window.paint_path(path, rgb(preview_col));
                }
            }
        }

        // 5. Hardware IC / Gate / Switch / Probe Nodes
        for node in &snap.nodes {
            paint_node(node, snap, vp, origin, window, cx);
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
    let accent = node_category_accent(&node.kind);

    // Subtle selection outer halo
    if node.selected {
        let halo = Bounds::new(
            point(px(tl.x.as_f32() - 3.0), px(tl.y.as_f32() - 3.0)),
            size(px(w + 6.0), px(h + 6.0)),
        );
        window.paint_quad(quad(
            halo,
            px(8.0 * vp.zoom.clamp(0.7, 1.3)),
            rgba_with_alpha(CHIP_BORDER_SELECTED, 0.14),
            px(1.5),
            rgb(CHIP_BORDER_SELECTED),
            BorderStyle::Solid,
        ));
    }

    let body_bg = if node.hovered {
        rgb(CHIP_BG_HOVER)
    } else {
        rgb(CHIP_BG)
    };
    let border_col = if node.selected {
        rgb(CHIP_BORDER_SELECTED)
    } else if node.hovered {
        rgb(theme::BORDER_STRONG)
    } else {
        rgb(CHIP_BORDER)
    };

    match &node.kind {
        // --- Interactive INPUT Toggle Switch ---
        SchematicNodeKind::InputPort { name, width }
        | SchematicNodeKind::InOutPort { name, width, .. } => {
            let led_col = node.live_color_hex;
            window.paint_quad(quad(
                rect,
                px(6.0 * vp.zoom),
                body_bg,
                px(1.2),
                if node.live_is_high {
                    rgb(led_col)
                } else {
                    border_col
                },
                BorderStyle::Solid,
            ));

            // Left glowing tactile toggle switch cap
            let cap_w = (w * 0.34).max(14.0 * vp.zoom);
            let cap_rect = Bounds::new(
                point(px(tl.x.as_f32() + 3.0 * vp.zoom), px(tl.y.as_f32() + 3.0 * vp.zoom)),
                size(px(cap_w), px(h - 6.0 * vp.zoom)),
            );
            if node.live_is_high {
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(cap_rect.origin.x.as_f32() - 2.0), px(cap_rect.origin.y.as_f32() - 2.0)),
                        size(
                            px(cap_rect.size.width.as_f32() + 4.0),
                            px(cap_rect.size.height.as_f32() + 4.0),
                        ),
                    ),
                    rgba_with_alpha(led_col, 0.25),
                ));
            }
            window.paint_quad(quad(
                cap_rect,
                px(4.0 * vp.zoom),
                if node.live_is_high {
                    rgb(led_col)
                } else {
                    rgb(0x1E293B)
                },
                px(1.0),
                if node.live_is_high {
                    rgb(0x6EE7B7)
                } else {
                    rgb(0x334155)
                },
                BorderStyle::Solid,
            ));
            paint_centered_text(
                window,
                cx,
                node.live_display_val.clone(),
                point(
                    px(cap_rect.origin.x.as_f32() + cap_rect.size.width.as_f32() * 0.5),
                    px(tl.y.as_f32() + h * 0.5),
                ),
                (if *width > 1 { 8.5 } else { 11.0 }) * vp.zoom,
                FontWeight::BOLD,
                if node.live_is_high {
                    rgb(0x06140E)
                } else {
                    rgb(theme::TEXT_SECONDARY)
                },
            );

            // Port name on the right half
            let label_center = point(
                px(tl.x.as_f32() + cap_w + (w - cap_w) * 0.5),
                px(tl.y.as_f32() + h * 0.5),
            );
            paint_centered_text(
                window,
                cx,
                name.clone(),
                label_center,
                10.0 * vp.zoom,
                FontWeight::SEMIBOLD,
                rgb(theme::TEXT_PRIMARY),
            );
        }

        // --- Output LED Probe ---
        SchematicNodeKind::OutputPort { name, .. } | SchematicNodeKind::Probe { label: name } => {
            let led_col = node.live_color_hex;
            window.paint_quad(quad(
                rect,
                px(6.0 * vp.zoom),
                body_bg,
                px(1.2),
                if node.live_is_high {
                    rgb(led_col)
                } else {
                    border_col
                },
                BorderStyle::Solid,
            ));

            // Glowing LED jewel on the right
            let led_d = (h * 0.56).min(18.0 * vp.zoom);
            let led_x = tl.x.as_f32() + w - led_d - 6.0 * vp.zoom;
            let led_y = tl.y.as_f32() + (h - led_d) * 0.5;
            if node.live_is_high || led_col == SIG_X_HEX || led_col == SIG_Z_HEX {
                let halo_pad = 3.5 * vp.zoom;
                window.paint_quad(quad(
                    Bounds::new(
                        point(px(led_x - halo_pad), px(led_y - halo_pad)),
                        size(px(led_d + halo_pad * 2.0), px(led_d + halo_pad * 2.0)),
                    ),
                    px((led_d + halo_pad * 2.0) * 0.5),
                    rgba_with_alpha(led_col, 0.28),
                    px(0.0),
                    transparent_black(),
                    BorderStyle::Solid,
                ));
            }
            window.paint_quad(quad(
                Bounds::new(point(px(led_x), px(led_y)), size(px(led_d), px(led_d))),
                px(led_d * 0.5),
                rgb(led_col),
                px(1.0),
                rgba_with_alpha(0xFFFFFF, 0.35),
                BorderStyle::Solid,
            ));

            // Name & live readout on the left
            paint_text(
                window,
                cx,
                name.clone(),
                point(px(tl.x.as_f32() + 8.0 * vp.zoom), px(tl.y.as_f32() + 4.0 * vp.zoom)),
                9.5 * vp.zoom,
                FontWeight::SEMIBOLD,
                rgb(theme::TEXT_PRIMARY),
            );
            paint_text(
                window,
                cx,
                node.live_display_val.clone(),
                point(px(tl.x.as_f32() + 8.0 * vp.zoom), px(tl.y.as_f32() + h * 0.52)),
                8.5 * vp.zoom,
                FontWeight::BOLD,
                rgb(led_col),
            );
        }

        // --- Clock Source ---
        SchematicNodeKind::ClockSource { .. } => {
            window.paint_quad(quad(
                rect,
                px(6.0 * vp.zoom),
                body_bg,
                px(1.2),
                rgb(CAT_IO_ACCENT),
                BorderStyle::Solid,
            ));
            // Tiny square wave glyph
            let gx = tl.x.as_f32() + 8.0 * vp.zoom;
            let gy_hi = tl.y.as_f32() + 9.0 * vp.zoom;
            let gy_lo = tl.y.as_f32() + h - 9.0 * vp.zoom;
            let step = 6.0 * vp.zoom;
            let mut pb = PathBuilder::stroke(px(1.6 * vp.zoom.clamp(0.7, 1.4)));
            pb.move_to(point(px(gx), px(gy_lo)));
            pb.line_to(point(px(gx + step), px(gy_lo)));
            pb.line_to(point(px(gx + step), px(gy_hi)));
            pb.line_to(point(px(gx + step * 2.0), px(gy_hi)));
            pb.line_to(point(px(gx + step * 2.0), px(gy_lo)));
            pb.line_to(point(px(gx + step * 3.0), px(gy_lo)));
            if let Ok(path) = pb.build() {
                window.paint_path(path, rgb(SIG_ONE_HEX));
            }
            paint_text(
                window,
                cx,
                "CLK",
                point(px(tl.x.as_f32() + 30.0 * vp.zoom), px(tl.y.as_f32() + h * 0.28)),
                10.0 * vp.zoom,
                FontWeight::BOLD,
                rgb(theme::TEXT_PRIMARY),
            );
        }

        // --- Logic Gates, Arithmetic, Sequential & Custom ICs ---
        SchematicNodeKind::Primitive(_) | SchematicNodeKind::CustomComponent(_) => {
            let title = match &node.kind {
                SchematicNodeKind::Primitive(ck) => primitive_short_title(ck),
                SchematicNodeKind::CustomComponent(cref) => cref.display_tag(),
                _ => node.label.clone(),
            };

            // Main IC silicon chassis
            window.paint_quad(quad(
                rect,
                px(5.0 * vp.zoom),
                body_bg,
                px(1.2),
                border_col,
                BorderStyle::Solid,
            ));

            // Top precision accent stripe (hardware IC header)
            let stripe_h = (3.5 * vp.zoom).max(2.0);
            window.paint_quad(quad(
                Bounds::new(tl, size(px(w), px(stripe_h))),
                px(2.0),
                rgb(accent),
                px(0.0),
                transparent_black(),
                BorderStyle::Solid,
            ));

            // Subtle header strip background for taller ICs
            if h >= 52.0 * vp.zoom {
                window.paint_quad(fill(
                    Bounds::new(
                        point(tl.x, px(tl.y.as_f32() + stripe_h)),
                        size(px(w), px(14.0 * vp.zoom)),
                    ),
                    rgb(CHIP_HEADER_BG),
                ));
            }

            // Pin-1 IC notch dot
            window.paint_quad(quad(
                Bounds::new(
                    point(px(tl.x.as_f32() + 5.0 * vp.zoom), px(tl.y.as_f32() + stripe_h + 3.0 * vp.zoom)),
                    size(px(3.5 * vp.zoom), px(3.5 * vp.zoom)),
                ),
                px(2.0 * vp.zoom),
                rgba_with_alpha(accent, 0.7),
                px(0.0),
                transparent_black(),
                BorderStyle::Solid,
            ));

            // Bold monospace gate/IC title centered
            paint_centered_text(
                window,
                cx,
                title,
                point(px(tl.x.as_f32() + w * 0.5), px(tl.y.as_f32() + h * 0.44)),
                10.5 * vp.zoom,
                FontWeight::BOLD,
                rgb(theme::TEXT_PRIMARY),
            );

            // Instance tag (`U1`, etc.) cleanly underneath
            if !node.label.is_empty() && h >= 36.0 * vp.zoom {
                paint_centered_text(
                    window,
                    cx,
                    node.label.clone(),
                    point(px(tl.x.as_f32() + w * 0.5), px(tl.y.as_f32() + h * 0.74)),
                    8.0 * vp.zoom,
                    FontWeight::MEDIUM,
                    rgb(theme::TEXT_MUTED),
                );
            }

            // Inversion bubble on right edge for inverting gates (NAND/NOT/NOR/XNOR)
            if has_inversion_bubble(&node.kind) {
                let br = 3.5 * vp.zoom;
                let bx = tl.x.as_f32() + w - br;
                let by = tl.y.as_f32() + h * 0.5 - br;
                window.paint_quad(quad(
                    Bounds::new(point(px(bx), px(by)), size(px(br * 2.0), px(br * 2.0))),
                    px(br),
                    rgb(CANVAS_BG),
                    px(1.5),
                    rgb(accent),
                    BorderStyle::Solid,
                ));
            }
        }
    }

    // --- Paint Pin Terminals & Inner Pin Labels ---
    let is_compact_io = matches!(
        node.kind,
        SchematicNodeKind::InputPort { .. }
            | SchematicNodeKind::OutputPort { .. }
            | SchematicNodeKind::InOutPort { .. }
            | SchematicNodeKind::Probe { .. }
            | SchematicNodeKind::ClockSource { .. }
    );

    for pin in &node.pins {
        let p_world = Vec2::new(
            node.position.x + pin.offset.x,
            node.position.y + pin.offset.y,
        );
        let sp = world_to_screen(p_world, vp, origin);
        let is_hovered = snap.hovered_pin == Some(pin.pin_id);
        let is_wiring_src = snap.wiring_from.is_some_and(|(src, _)| src == pin.pin_id);

        // Pin highlight ring on hover or active wiring source
        if is_hovered || is_wiring_src {
            let hr = 7.5 * vp.zoom.clamp(0.75, 1.3);
            let ring_col = if is_wiring_src {
                SIG_BUS_HEX
            } else {
                SIG_ONE_HEX
            };
            window.paint_quad(quad(
                Bounds::new(
                    point(px(sp.x.as_f32() - hr), px(sp.y.as_f32() - hr)),
                    size(px(hr * 2.0), px(hr * 2.0)),
                ),
                px(hr),
                rgba_with_alpha(ring_col, 0.25),
                px(1.5),
                rgb(ring_col),
                BorderStyle::Solid,
            ));
        }

        // Live HIGH glow halo on energized pins
        if pin.is_active_high && !is_hovered && !is_wiring_src {
            let gr = 5.8 * vp.zoom.clamp(0.7, 1.3);
            window.paint_quad(quad(
                Bounds::new(
                    point(px(sp.x.as_f32() - gr), px(sp.y.as_f32() - gr)),
                    size(px(gr * 2.0), px(gr * 2.0)),
                ),
                px(gr),
                rgba_with_alpha(pin.color_hex, 0.24),
                px(0.0),
                transparent_black(),
                BorderStyle::Solid,
            ));
        }

        // Terminal solder pad (circular for Output/InOut drivers, crisp rounded-square socket for Inputs)
        let r = if is_hovered || is_wiring_src {
            4.6
        } else {
            3.6
        } * vp.zoom.clamp(0.7, 1.35);
        let pad_radius = match pin.dir {
            PortDir::Input => r * 0.45,
            PortDir::Output | PortDir::InOut => r,
        };
        window.paint_quad(quad(
            Bounds::new(
                point(px(sp.x.as_f32() - r), px(sp.y.as_f32() - r)),
                size(px(r * 2.0), px(r * 2.0)),
            ),
            px(pad_radius),
            rgb(pin.color_hex),
            px(1.0),
            rgb(0x0B0F17),
            BorderStyle::Solid,
        ));

        // Named pin label inside chip edges (for gates & ICs)
        if !is_compact_io && vp.zoom >= 0.6 {
            let label = if pin.width > 1 {
                format!("{}[{}]", pin.name, pin.width)
            } else {
                pin.name.clone()
            };
            let font_sz = 7.8 * vp.zoom;
            if pin.offset.x <= 1.0 {
                // Left edge input pin
                paint_text(
                    window,
                    cx,
                    label,
                    point(px(sp.x.as_f32() + 6.0 * vp.zoom), px(sp.y.as_f32() - font_sz * 0.6)),
                    font_sz,
                    FontWeight::MEDIUM,
                    rgb(theme::TEXT_SECONDARY),
                );
            } else if (pin.offset.x - node.size.x).abs() <= 1.5 {
                // Right edge output pin
                let approx_w = (label.len() as f32) * font_sz * 0.62;
                paint_text(
                    window,
                    cx,
                    label,
                    point(
                        px(sp.x.as_f32() - approx_w - 6.0 * vp.zoom),
                        px(sp.y.as_f32() - font_sz * 0.6),
                    ),
                    font_sz,
                    FontWeight::MEDIUM,
                    rgb(theme::TEXT_SECONDARY),
                );
            } else {
                // Bottom edge select pin (e.g. MUX `sel`)
                paint_centered_text(
                    window,
                    cx,
                    label,
                    point(sp.x, px(sp.y.as_f32() - 8.5 * vp.zoom)),
                    font_sz,
                    FontWeight::MEDIUM,
                    rgb(theme::TEXT_SECONDARY),
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Palette Placement Helper
// ---------------------------------------------------------------------------

fn spawn_palette_entry(
    app: &mut BitLevelApp,
    ui_state: &Entity<SchematicUiState>,
    entry_kind: PaletteSpawnKind,
    cx: &mut Context<BitLevelApp>,
) {
    let (bounds, seq) = ui_state.update(cx, |s, _| {
        let seq = s.placement_seq;
        s.placement_seq = s.placement_seq.wrapping_add(1);
        (s.canvas_bounds.get(), seq)
    });

    let pos = next_placement_world_pos(app.controller.viewport, bounds, seq);
    let (node_kind, label) = match entry_kind {
        PaletteSpawnKind::InputPort => {
            let name = next_unique_name(&app.controller.schematic, "in");
            (
                SchematicNodeKind::InputPort {
                    name: name.clone(),
                    width: 1,
                },
                name,
            )
        }
        PaletteSpawnKind::OutputPort => {
            let name = next_unique_name(&app.controller.schematic, "out");
            (
                SchematicNodeKind::OutputPort {
                    name: name.clone(),
                    width: 1,
                },
                name,
            )
        }
        PaletteSpawnKind::Clock => {
            let name = next_unique_name(&app.controller.schematic, "CLK");
            (SchematicNodeKind::ClockSource { period_ticks: 2 }, name)
        }
        PaletteSpawnKind::ConstOne => {
            let name = next_unique_name(&app.controller.schematic, "HI");
            (
                SchematicNodeKind::Primitive(CellKind::Const(LogicVec::ones(1))),
                name,
            )
        }
        PaletteSpawnKind::ConstZero => {
            let name = next_unique_name(&app.controller.schematic, "LO");
            (
                SchematicNodeKind::Primitive(CellKind::Const(LogicVec::zeros(1))),
                name,
            )
        }
        PaletteSpawnKind::Probe => {
            let name = next_unique_name(&app.controller.schematic, "P");
            (SchematicNodeKind::Probe { label: name.clone() }, name)
        }
        PaletteSpawnKind::Primitive(cell_kind, prefix) => {
            let tag = match prefix {
                "DFF" => "FF",
                "SRAM" => "MEM",
                _ => "U",
            };
            let label = next_unique_name(&app.controller.schematic, tag);
            (SchematicNodeKind::Primitive(cell_kind), label)
        }
        PaletteSpawnKind::RefIc(ic_id) => {
            let label = next_unique_name(&app.controller.schematic, "IC");
            (
                SchematicNodeKind::CustomComponent(ComponentRef::new(ic_id, 1)),
                label,
            )
        }
    };

    app.controller.place_component(node_kind, label, pos);
    cx.notify();
}

fn spawn_custom_ic(
    app: &mut BitLevelApp,
    ui_state: &Entity<SchematicUiState>,
    comp_ref: ComponentRef,
    cx: &mut Context<BitLevelApp>,
) {
    let (bounds, seq) = ui_state.update(cx, |s, _| {
        let seq = s.placement_seq;
        s.placement_seq = s.placement_seq.wrapping_add(1);
        (s.canvas_bounds.get(), seq)
    });
    let pos = next_placement_world_pos(app.controller.viewport, bounds, seq);
    let label = next_unique_name(&app.controller.schematic, "IC");
    app.controller
        .place_component(SchematicNodeKind::CustomComponent(comp_ref), label, pos);
    cx.notify();
}

// ---------------------------------------------------------------------------
// Sub-Views: Toolbar, Component Palette, Live Verilog Mirror, Status HUD
// ---------------------------------------------------------------------------

fn signal_state_label(val: Option<&LogicVec>, width: usize) -> &'static str {
    match val {
        Some(v) => {
            if v.has_unknown() {
                "UNKNOWN"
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

/// Structured live readout displayed in the top-right canvas Hover HUD.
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

/// Build the live Pin/Node hover HUD readout for immediate tactile wiring & inspection feedback.
pub(crate) fn describe_hover_target(
    ctrl: &crate::controller::GameController,
    hovered_pin: Option<PinId>,
    hovered_node: Option<NodeId>,
) -> Option<HoverReadout> {
    if let Some(pin_id) = hovered_pin {
        let node = ctrl.schematic.node(pin_id.node)?;
        let pin = node.pins.get(pin_id.index as usize)?;
        let val = ctrl.live_pin_value(pin_id);
        let (accent_hex, _) = signal_hex_for_vec(val.as_ref(), pin.width);
        let kind_tag = match pin.dir {
            PortDir::Input => "IN",
            PortDir::Output => "OUT",
            PortDir::InOut => "IO",
        };
        let action_hint = match ctrl.wiring_from_pin {
            Some(src) if src == pin_id => "Click to cancel wire",
            Some(src) if src.node == pin_id.node => "Click another component pin to connect",
            Some(_) => "Click to connect wire",
            None => "Click to start wire",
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
            "Click to toggle 0/1 • Drag to move",
        ),
        SchematicNodeKind::InOutPort { name, width, .. } => (
            "INOUT",
            name.clone(),
            *width,
            ctrl.input_port_states
                .get(name)
                .cloned()
                .or_else(|| ctrl.live_pin_value(PinId { node: node.id, index: 0 })),
            "Click to toggle • Drag to move",
        ),
        SchematicNodeKind::OutputPort { name, width } => (
            "OUTPUT",
            name.clone(),
            *width,
            ctrl.live_pin_value(PinId { node: node.id, index: 0 }),
            "Fixed output probe • Drag to move",
        ),
        SchematicNodeKind::Probe { label } => (
            "PROBE",
            label.clone(),
            1,
            ctrl.live_pin_value(PinId { node: node.id, index: 0 }),
            "Drag to move • Del to remove",
        ),
        SchematicNodeKind::ClockSource { .. } => (
            "CLK",
            node.label.clone(),
            1,
            ctrl.live_pin_value(PinId { node: node.id, index: 0 }),
            "Drives clock edges • Drag to move",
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
                format!("{} ({})", primitive_short_title(cell), node.label),
                out_val.as_ref().map_or(1, LogicVec::width),
                out_val,
                "Drag to move • Del to remove",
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
                format!("{} ({})", comp_ref.display_tag(), node.label),
                out_val.as_ref().map_or(1, LogicVec::width),
                out_val,
                "Drag to move • Del to remove",
            )
        }
    };

    let (accent_hex, _) = signal_hex_for_vec(val.as_ref(), width_bits);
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

fn render_mini_toolbar(
    app: &mut BitLevelApp,
    ui_state: Entity<SchematicUiState>,
    cx: &mut Context<BitLevelApp>,
) -> impl IntoElement {
    let zoom_pct = (app.controller.viewport.zoom * 100.0).round() as i32;
    let can_undo = !app.controller.undo_stack.is_empty();
    let can_redo = !app.controller.redo_stack.is_empty();
    let can_delete = app.controller.selected_node.is_some_and(|id| {
        app.controller.schematic.node(id).is_some_and(|n| {
            !matches!(
                n.kind,
                SchematicNodeKind::InputPort { .. }
                    | SchematicNodeKind::OutputPort { .. }
                    | SchematicNodeKind::InOutPort { .. }
            )
        })
    });
    let is_running = app.controller.sim_running;
    let show_mirror = ui_state.read(cx).show_verilog_mirror;

    let ui_zoom_out = ui_state.clone();
    let ui_zoom_in = ui_state.clone();
    let ui_fit = ui_state.clone();
    let ui_run = ui_state.clone();
    let ui_pkg = ui_state.clone();
    let ui_mirror = ui_state.clone();

    let undo_btn = {
        let btn = theme::action_btn("sch-undo", "Undo", None);
        if can_undo {
            btn.on_click(cx.listener(|app, _, _, cx| {
                app.controller.undo();
                cx.notify();
            }))
        } else {
            btn.opacity(0.4).cursor(CursorStyle::Arrow)
        }
    };
    let redo_btn = {
        let btn = theme::action_btn("sch-redo", "Redo", None);
        if can_redo {
            btn.on_click(cx.listener(|app, _, _, cx| {
                app.controller.redo();
                cx.notify();
            }))
        } else {
            btn.opacity(0.4).cursor(CursorStyle::Arrow)
        }
    };
    let delete_btn = {
        let btn = theme::action_btn(
            "sch-delete",
            "Delete",
            if can_delete {
                Some(theme::DANGER)
            } else {
                None
            },
        );
        if can_delete {
            btn.on_click(cx.listener(|app, _, _, cx| {
                app.controller.delete_selected();
                cx.notify();
            }))
        } else {
            btn.opacity(0.4).cursor(CursorStyle::Arrow)
        }
    };

    div()
        .h_flex()
        .items_center()
        .justify_between()
        .gap_2()
        .px_3()
        .py_1()
        .min_w_0()
        .overflow_hidden()
        .bg(rgb(theme::BG_TOOLBAR))
        .border_b_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .child(
            // Left: Zoom & Edit Controls
            div()
                .h_flex()
                .items_center()
                .gap_1()
                .flex_shrink_0()
                .child(theme::action_btn("sch-zoom-out", "−", None).on_click(cx.listener(
                    move |app, _, _, cx| {
                        let bounds = ui_zoom_out.read(cx).canvas_bounds.get();
                        let center = point(
                            bounds.origin.x + bounds.size.width * 0.5,
                            bounds.origin.y + bounds.size.height * 0.5,
                        );
                        app.controller.viewport = zoom_around_cursor(
                            app.controller.viewport,
                            center,
                            bounds.origin,
                            0.85,
                        );
                        cx.notify();
                    },
                )))
                .child(
                    theme::action_btn("sch-zoom-100", format!("{zoom_pct}%"), None).on_click(
                        cx.listener(|app, _, _, cx| {
                            app.controller.viewport.zoom = 1.0;
                            cx.notify();
                        }),
                    ),
                )
                .child(theme::action_btn("sch-zoom-in", "+", None).on_click(cx.listener(
                    move |app, _, _, cx| {
                        let bounds = ui_zoom_in.read(cx).canvas_bounds.get();
                        let center = point(
                            bounds.origin.x + bounds.size.width * 0.5,
                            bounds.origin.y + bounds.size.height * 0.5,
                        );
                        app.controller.viewport = zoom_around_cursor(
                            app.controller.viewport,
                            center,
                            bounds.origin,
                            1.18,
                        );
                        cx.notify();
                    },
                )))
                .child(theme::action_btn("sch-zoom-fit", "Fit", None).on_click(cx.listener(
                    move |app, _, _, cx| {
                        let bounds = ui_fit.read(cx).canvas_bounds.get();
                        app.controller.viewport =
                            compute_fit_viewport(&app.controller.schematic, bounds.size);
                        cx.notify();
                    },
                )))
                .child(div().w(px(1.0)).h_4().mx_1().bg(rgb(theme::BORDER_SUBTLE)))
                .child(undo_btn)
                .child(redo_btn)
                .child(delete_btn),
        )
        .child(
            // Center: Live Simulation Transport
            div()
                .h_flex()
                .items_center()
                .gap_1()
                .flex_shrink_0()
                .child(theme::action_btn("sch-step-clk", "Step clock", None).on_click(cx.listener(
                    |app, _, _, cx| {
                        app.controller.step_clock();
                        cx.notify();
                    },
                )))
                .child(
                    theme::action_btn(
                        "sch-run-toggle",
                        if is_running { "Pause" } else { "Run" },
                        if is_running {
                            Some(SIG_ONE_HEX)
                        } else {
                            None
                        },
                    )
                    .on_click(cx.listener(move |app, _, window, cx| {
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
                    })),
                )
                .child(theme::action_btn("sch-reset-sim", "Reset sim", None).on_click(
                    cx.listener(|app, _, _, cx| {
                        app.controller.reset_sim();
                        cx.notify();
                    }),
                )),
        )
        .child(
            // Right: IC Packaging, Reference, & Verilog Mirror Toggle
            div()
                .h_flex()
                .items_center()
                .gap_1()
                .flex_shrink_0()
                .child(
                    theme::action_btn("sch-package-ic", "Package IC", None).on_click(
                        cx.listener(move |app, _, _, cx| {
                            let seq = ui_pkg.update(cx, |s, _| {
                                let v = s.ic_package_seq;
                                s.ic_package_seq += 1;
                                v
                            });
                            let stem = app
                                .controller
                                .active_level()
                                .map(|l| l.id.0.replace('.', "_"))
                                .unwrap_or_else(|| format!("MOD_{seq}"));
                            let ic_name = format!("CUSTOM_{stem}");
                            match app.controller.package_custom_ic(ic_name) {
                                Ok(comp_ref) => app.set_status(
                                    format!(
                                        "Packaged {} into Component Factory.",
                                        comp_ref.display_tag()
                                    ),
                                    false,
                                    cx,
                                ),
                                Err(err) => app.set_status(err, true, cx),
                            }
                        }),
                    ),
                )
                .child(theme::action_btn("sch-load-ref", "Load reference", None).on_click(
                    cx.listener(|app, _, window, cx| {
                        app.controller.load_reference_solution();
                        app.sync_editors_from_controller(window, cx);
                        app.set_status(
                            "Loaded reference solution into workspace.",
                            false,
                            cx,
                        );
                    }),
                ))
                .child(
                    theme::action_btn(
                        "sch-verilog-mirror",
                        "Verilog mirror",
                        if show_mirror {
                            Some(theme::ACCENT_PRIMARY)
                        } else {
                            None
                        },
                    )
                    .on_click(cx.listener(move |_app, _, _, cx| {
                        ui_mirror.update(cx, |s, _| {
                            s.show_verilog_mirror = !s.show_verilog_mirror;
                        });
                        cx.notify();
                    })),
                ),
        )
}

fn render_component_palette(
    app: &mut BitLevelApp,
    ui_state: Entity<SchematicUiState>,
    cx: &mut Context<BitLevelApp>,
) -> impl IntoElement {
    let categories = palette_categories();

    // Collect player-packaged Custom ICs and Reference Library ICs
    let mut custom_ics: Vec<(ComponentRef, String, bool)> = Vec::new();
    for versions in app.controller.save_bundle.user_components.versions.values() {
        for def in versions {
            custom_ics.push((
                def.component_ref.clone(),
                def.display_name.clone(),
                false,
            ));
        }
    }
    let available_refs = app.controller.available_components();
    let mut seen_refs: BTreeSet<String> = custom_ics
        .iter()
        .map(|(r, _, _)| r.display_tag())
        .collect();
    for def in available_refs {
        let tag = def.component_ref.display_tag();
        if seen_refs.insert(tag) {
            custom_ics.push((
                def.component_ref.clone(),
                def.display_name.clone(),
                def.is_reference_library,
            ));
        }
    }
    // Also surface key Reference Library ICs so sandbox/exploration always has rich chips
    for entry in &app.controller.reference_library {
        let tag = entry.component.component_ref.display_tag();
        if seen_refs.insert(tag) {
            custom_ics.push((
                entry.component.component_ref.clone(),
                entry.component.display_name.clone(),
                true,
            ));
        }
    }

    let mut list = div()
        .id("schematic-palette-scroll")
        .v_flex()
        .flex_1()
        .overflow_y_scroll()
        .p_2()
        .gap_3();

    for (cat_title, accent, entries) in categories {
        let mut group = div()
            .v_flex()
            .gap_1()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(6.0))
                    .px_1()
                    .pb(px(2.0))
                    .child(
                        div()
                            .w(px(6.0))
                            .h(px(6.0))
                            .rounded_full()
                            .bg(rgb(accent)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(cat_title),
                    ),
            );

        for entry in entries {
            let ui_clone = ui_state.clone();
            let spawn_kind = entry.kind.clone();
            group = group.child(
                div()
                    .id(entry.id)
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_sm()
                    .bg(rgb(theme::BG_PANEL))
                    .border_1()
                    .border_color(rgb(theme::BORDER_SUBTLE))
                    .hover(move |s| {
                        s.bg(rgb(theme::BG_HOVER))
                            .border_color(rgb(entry.accent))
                    })
                    .active(move |s| s.bg(rgb(theme::BG_ACTIVE)))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        spawn_palette_entry(app, &ui_clone, spawn_kind.clone(), cx);
                    }))
                    .child(
                        div()
                            .v_flex()
                            .min_w_0()
                            .overflow_hidden()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT_PRIMARY))
                                    .whitespace_nowrap()
                                    .child(entry.title),
                            )
                            .child(
                                div()
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .text_size(px(10.0))
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(entry.subtitle),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(entry.accent))
                            .child("+"),
                    ),
            );
        }

        list = list.child(group);
    }

    // Dynamic Custom & Reference ICs Category
    let mut ic_group = div()
        .v_flex()
        .gap_1()
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .px_1()
                .pb(px(2.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .w(px(6.0))
                                .h(px(6.0))
                                .rounded_full()
                                .bg(rgb(CAT_IC_ACCENT)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child("CUSTOM & REF ICs"),
                        ),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(format!("{}", custom_ics.len())),
                ),
        );

    for (idx, (comp_ref, display_name, is_ref)) in custom_ics.into_iter().enumerate() {
        let ui_clone = ui_state.clone();
        let tag = comp_ref.display_tag();
        let pill_col = if is_ref { CAT_IC_ACCENT } else { theme::MEDAL_GOLD };
        let id: SharedString = format!("pal-ic-{idx}-{tag}").into();
        ic_group = ic_group.child(
            div()
                .id(id)
                .h_flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px_2()
                .py_1()
                .rounded_sm()
                .bg(rgb(theme::BG_PANEL))
                .border_1()
                .border_color(rgb(theme::BORDER_SUBTLE))
                .hover(move |s| s.bg(rgb(theme::BG_HOVER)).border_color(rgb(pill_col)))
                .active(move |s| s.bg(rgb(theme::BG_ACTIVE)))
                .on_click(cx.listener(move |app, _, _, cx| {
                    spawn_custom_ic(app, &ui_clone, comp_ref.clone(), cx);
                }))
                .child(
                    div()
                        .v_flex()
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(pill_col))
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(tag),
                        )
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(rgb(theme::TEXT_MUTED))
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(display_name),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(pill_col))
                        .child("+"),
                ),
        );
    }

    list = list.child(ic_group);

    div()
        .v_flex()
        .w(px(184.0))
        .flex_shrink_0()
        .h_full()
        .min_h_0()
        .bg(rgb(theme::BG_SURFACE))
        .border_r_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .child(theme::section_header("PALETTE"))
        .child(list)
}

fn render_verilog_mirror_pane(
    app: &BitLevelApp,
    cx: &mut Context<BitLevelApp>,
) -> impl IntoElement {
    let source = if app.controller.live_verilog_mirror.trim().is_empty() {
        "// Place gates and wire pins to emit live synthesizable Verilog RTL.\n".to_string()
    } else {
        app.controller.live_verilog_mirror.clone()
    };

    let lines: Vec<(usize, String)> = source
        .lines()
        .enumerate()
        .map(|(i, line)| (i + 1, line.to_string()))
        .collect();

    div()
        .v_flex()
        .w(px(308.0))
        .flex_shrink_0()
        .h_full()
        .min_h_0()
        .bg(rgb(0x0D121B))
        .border_l_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .child(
            theme::section_header("VERILOG MIRROR")
                .child(
                    theme::action_btn("sch-copy-verilog", "Edit in RTL", None).on_click(
                        cx.listener(|app, _, window, cx| {
                            app.controller.verilog_source =
                                app.controller.live_verilog_mirror.clone();
                            app.controller.active_tab = EditorTab::Verilog;
                            app.sync_editors_from_controller(window, cx);
                            app.controller.sync_and_simulate();
                            app.set_status(
                                "Copied live Verilog mirror into Verilog RTL editor.",
                                false,
                                cx,
                            );
                        }),
                    ),
                ),
        )
        .child(
            div()
                .id("verilog-mirror-scroll")
                .v_flex()
                .flex_1()
                .overflow_y_scroll()
                .p_2()
                .gap(px(2.0))
                .children(lines.into_iter().map(|(lineno, line)| {
                    let trimmed = line.trim_start();
                    let col = if trimmed.starts_with("//") {
                        theme::TEXT_MUTED
                    } else if trimmed.starts_with("module ")
                        || trimmed.starts_with("endmodule")
                        || trimmed.starts_with("input ")
                        || trimmed.starts_with("output ")
                        || trimmed.starts_with("inout ")
                    {
                        theme::ACCENT_PRIMARY
                    } else if trimmed.starts_with("assign ") || trimmed.starts_with("wire ") {
                        SIG_ONE_HEX
                    } else if trimmed.starts_with("always") {
                        SIG_Z_HEX
                    } else {
                        theme::TEXT_PRIMARY
                    };

                    div()
                        .h_flex()
                        .gap_2()
                        .text_size(px(11.0))
                        .font_family("Menlo")
                        .child(
                            div()
                                .w(px(24.0))
                                .text_right()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child(format!("{lineno}")),
                        )
                        .child(div().text_color(rgb(col)).child(line))
                })),
        )
}

fn render_status_hud(app: &BitLevelApp) -> impl IntoElement {
    let m = &app.controller.cell_metrics;
    let delay_ps = m.propagation_delay.saturating_mul(18);
    let cells = m.standard_cells;
    let budget = m.budget_limit.max(TINY_TAPEOUT_CELL_BUDGET);
    let (cell_col, budget_tag) = if cells > budget {
        (theme::DANGER, "OVER")
    } else if cells > (budget * 3) / 4 {
        (theme::WARNING, "NEAR")
    } else {
        (SIG_ONE_HEX, "OK")
    };

    div()
        .absolute()
        .bottom_2()
        .left_2()
        .v_flex()
        .gap_1()
        .px_3()
        .py_2()
        .rounded_md()
        .bg(rgba(0x0B0F17EB))
        .border_1()
        .border_color(rgb(theme::BORDER_DEFAULT))
        .child(
            div()
                .h_flex()
                .items_center()
                .gap_3()
                .text_xs()
                .font_family("Menlo")
                .child(
                    div()
                        .h_flex()
                        .gap_1()
                        .child(div().text_color(rgb(theme::TEXT_MUTED)).child("GATES"))
                        .child(
                            div()
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme::TEXT_PRIMARY))
                                .child(format!("{}", m.gate_count)),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .gap_1()
                        .child(div().text_color(rgb(theme::TEXT_MUTED)).child("DELAY"))
                        .child(
                            div()
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme::ACCENT_PRIMARY))
                                .child(format!("{delay_ps} ps")),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_1()
                        .child(div().text_color(rgb(theme::TEXT_MUTED)).child("CELLS"))
                        .child(
                            div()
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(cell_col))
                                .child(format!("{cells} / {budget}")),
                        )
                        .child(
                            div()
                                .px_1()
                                .rounded_sm()
                                .bg(rgb(theme::BG_SURFACE))
                                .border_1()
                                .border_color(rgb(cell_col))
                                .text_size(px(9.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(cell_col))
                                .child(budget_tag),
                        ),
                ),
        )
        .child(
            div()
                .text_size(px(10.0))
                .text_color(rgb(theme::TEXT_MUTED))
                .child("Pin→pin to wire • Click INPUT to toggle • Drag to move or pan • Scroll to zoom"),
        )
}

fn render_hover_hud(readout: Option<HoverReadout>) -> Option<impl IntoElement> {
    let info = readout?;
    Some(
        div()
            .absolute()
            .top_2()
            .right_2()
            .v_flex()
            .gap_1()
            .px_3()
            .py_2()
            .rounded_md()
            .bg(rgba(0x0B0F17EE))
            .border_1()
            .border_color(rgb(info.accent_hex))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .px(px(5.0))
                            .py(px(1.0))
                            .rounded_sm()
                            .bg(rgb(theme::BG_ELEVATED))
                            .text_size(px(9.5))
                            .font_family("Menlo")
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child(info.kind_tag),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_family("Menlo")
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child(info.title),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .font_family("Menlo")
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(format!("{}b", info.width_bits)),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded_sm()
                            .bg(rgb(0x090C12))
                            .border_1()
                            .border_color(rgb(info.accent_hex))
                            .font_family("Menlo")
                            .text_size(px(10.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(info.accent_hex))
                            .child(format!("{} {}", info.value_text, info.state_label)),
                    ),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(theme::TEXT_SECONDARY))
                    .child(info.action_hint),
            ),
    )
}

fn render_wiring_banner(
    app: &BitLevelApp,
    cx: &mut Context<BitLevelApp>,
) -> Option<impl IntoElement> {
    let src_pin = app.controller.wiring_from_pin?;
    let node = app.controller.schematic.node(src_pin.node)?;
    let pin_name = node
        .pins
        .get(src_pin.index as usize)
        .map(|p| p.name.as_str())
        .unwrap_or("pin");

    Some(
        div()
            .absolute()
            .top_2()
            .left_2()
            .h_flex()
            .items_center()
            .gap_2()
            .px_3()
            .py(px(5.0))
            .rounded_md()
            .bg(rgba(0x0C1B2BE8))
            .border_1()
            .border_color(rgb(SIG_BUS_HEX))
            .child(
                div()
                    .w(px(7.0))
                    .h(px(7.0))
                    .rounded_full()
                    .bg(rgb(SIG_BUS_HEX)),
            )
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::TEXT_PRIMARY))
                    .child(format!(
                        "Wiring from {}.{} — click target pin to connect (Esc to cancel)",
                        node.label, pin_name
                    )),
            )
            .child(
                theme::action_btn("sch-cancel-wire", "Cancel", None).on_click(cx.listener(
                    |app, _, _, cx| {
                        app.controller.wiring_from_pin = None;
                        cx.notify();
                    },
                )),
            ),
    )
}

// ---------------------------------------------------------------------------
// Public Entry Point
// ---------------------------------------------------------------------------

/// Render the interactive Schematic Editor canvas, component palette, and live Verilog mirror.
pub fn render(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let ui_state = window.use_keyed_state("bitlevel-schematic-ui", cx, |_, _| {
        SchematicUiState::default()
    });

    let snapshot = build_paint_snapshot(app, ui_state.read(cx));
    let (show_mirror, bounds_cell, hovered_pin, hovered_node, drag_mode) = {
        let ui = ui_state.read(cx);
        (
            ui.show_verilog_mirror,
            ui.canvas_bounds.clone(),
            ui.hovered_pin,
            ui.hovered_node,
            ui.drag_mode,
        )
    };
    let hover_readout = describe_hover_target(&app.controller, hovered_pin, hovered_node);
    let canvas_cursor = if app.controller.wiring_from_pin.is_some() || hovered_pin.is_some() {
        CursorStyle::Crosshair
    } else if drag_mode != DragMode::None {
        CursorStyle::ClosedHand
    } else {
        CursorStyle::Arrow
    };

    let ui_down = ui_state.clone();
    let ui_right = ui_state.clone();
    let ui_move = ui_state.clone();
    let ui_up = ui_state.clone();
    let ui_scroll = ui_state.clone();

    let interactive_canvas = div()
        .id("schematic-canvas-surface")
        .relative()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .size_full()
        .overflow_hidden()
        .cursor(canvas_cursor)
        .bg(rgb(CANVAS_BG))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |app, ev: &MouseDownEvent, _window, cx| {
                let bounds = ui_down.read(cx).canvas_bounds.get();
                let vp = app.controller.viewport;

                // 1. Check pin hit first (wiring has top priority)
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
                        } else if app.controller.connect_pins(src_pin, pin_id).is_none() {
                            // If incompatible/same-node, restart wiring from clicked pin
                            app.controller.wiring_from_pin = Some(pin_id);
                        }
                    } else {
                        app.controller.wiring_from_pin = Some(pin_id);
                    }
                    ui_down.update(cx, |s, _| {
                        s.drag_mode = DragMode::None;
                        s.mouse_screen = Some(ev.position);
                    });
                    cx.notify();
                    return;
                }

                // 2. Clicking non-pin while wiring cancels wiring cleanly
                if app.controller.wiring_from_pin.is_some() {
                    app.controller.wiring_from_pin = None;
                    cx.notify();
                    return;
                }

                // 3. Check node hit: select & start drag (INPUT toggles on clean click-release!)
                let world_pt = screen_to_world(ev.position, vp, bounds.origin);
                if let Some(node_id) = hit_test_node(&app.controller.schematic, world_pt) {
                    app.controller.selected_node = Some(node_id);
                    if let Some(node) = app.controller.schematic.node(node_id) {
                        let grab_offset = Vec2::new(
                            world_pt.x - node.position.x,
                            world_pt.y - node.position.y,
                        );
                        ui_down.update(cx, |s, _| {
                            s.drag_mode = DragMode::DraggingNode {
                                node_id,
                                grab_offset,
                                start_screen: ev.position,
                                moved: false,
                            };
                            s.mouse_screen = Some(ev.position);
                        });
                    }
                    cx.notify();
                    return;
                }

                // 4. Empty canvas click: clear selection & start viewport pan
                app.controller.selected_node = None;
                ui_down.update(cx, |s, _| {
                    s.drag_mode = DragMode::Panning {
                        start_screen: ev.position,
                        start_pan: vp.pan,
                    };
                    s.mouse_screen = Some(ev.position);
                });
                cx.notify();
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |app, _ev: &MouseDownEvent, _window, cx| {
                if app.controller.wiring_from_pin.is_some() {
                    app.controller.wiring_from_pin = None;
                    ui_right.update(cx, |s, _| s.drag_mode = DragMode::None);
                    cx.notify();
                }
            }),
        )
        .on_mouse_move(cx.listener(move |app, ev: &MouseMoveEvent, _window, cx| {
            let bounds = ui_move.read(cx).canvas_bounds.get();
            let vp = app.controller.viewport;
            let drag = ui_move.read(cx).drag_mode;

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

            let mut needs_redraw = app.controller.wiring_from_pin.is_some();

            match drag {
                DragMode::DraggingNode {
                    node_id,
                    grab_offset,
                    start_screen,
                    moved,
                } => {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        let dist = ((ev.position.x.as_f32() - start_screen.x.as_f32()).powi(2)
                            + (ev.position.y.as_f32() - start_screen.y.as_f32()).powi(2))
                        .sqrt();
                        if moved || dist > 4.0 {
                            let target = Vec2::new(
                                world_pt.x - grab_offset.x,
                                world_pt.y - grab_offset.y,
                            );
                            app.controller.move_node(node_id, target);
                            ui_move.update(cx, |s, _| {
                                s.drag_mode = DragMode::DraggingNode {
                                    node_id,
                                    grab_offset,
                                    start_screen,
                                    moved: true,
                                };
                            });
                            needs_redraw = true;
                        }
                    } else {
                        ui_move.update(cx, |s, _| s.drag_mode = DragMode::None);
                    }
                }
                DragMode::Panning {
                    start_screen,
                    start_pan,
                } => {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        let dx = ev.position.x.as_f32() - start_screen.x.as_f32();
                        let dy = ev.position.y.as_f32() - start_screen.y.as_f32();
                        app.controller.viewport.pan =
                            Vec2::new(start_pan.x + dx, start_pan.y + dy);
                        needs_redraw = true;
                    } else {
                        ui_move.update(cx, |s, _| s.drag_mode = DragMode::None);
                    }
                }
                DragMode::None => {}
            }

            let hover_changed = ui_move.update(cx, |s, _| {
                let changed = s.hovered_pin != hovered_pin || s.hovered_node != hovered_node;
                s.hovered_pin = hovered_pin;
                s.hovered_node = hovered_node;
                s.mouse_screen = Some(ev.position);
                changed
            });

            if needs_redraw || hover_changed {
                cx.notify();
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |app, _ev: &MouseUpEvent, _window, cx| {
                let drag = ui_up.update(cx, |s, _| {
                    let prev = s.drag_mode;
                    s.drag_mode = DragMode::None;
                    prev
                });

                if let DragMode::DraggingNode {
                    node_id,
                    moved: false,
                    ..
                } = drag
                {
                    let is_input = app.controller.schematic.node(node_id).is_some_and(|n| {
                        matches!(
                            n.kind,
                            SchematicNodeKind::InputPort { .. }
                                | SchematicNodeKind::InOutPort { .. }
                        )
                    });
                    if is_input {
                        app.controller.toggle_input_pin(node_id);
                        cx.notify();
                    }
                }
            }),
        )
        .on_scroll(cx.listener(move |app, ev: &ScrollEvent, _window, cx| {
            let bounds = ui_scroll.read(cx).canvas_bounds.get();
            let dy = match ev.delta {
                ScrollDelta::Pixels(p) => p.y.as_f32(),
                ScrollDelta::Lines(l) => l.y * 24.0,
            };
            if dy.abs() > 0.01 {
                let factor = if dy > 0.0 { 1.09 } else { 0.917 };
                app.controller.viewport = zoom_around_cursor(
                    app.controller.viewport,
                    ev.position,
                    bounds.origin,
                    factor,
                );
                cx.notify();
            }
        }))
        .on_key_down(cx.listener(|app, ev: &KeyDownEvent, _window, cx| {
            match ev.keystroke.key.as_str() {
                "escape" => {
                    app.controller.wiring_from_pin = None;
                    app.controller.selected_node = None;
                    cx.notify();
                }
                "backspace" | "delete" => {
                    app.controller.delete_selected();
                    cx.notify();
                }
                _ => {}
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
        )
        .children(render_wiring_banner(app, cx))
        .children(render_hover_hud(hover_readout))
        .child(render_status_hud(app));

    let mut body = div()
        .h_flex()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .size_full()
        .overflow_hidden()
        .child(render_component_palette(app, ui_state.clone(), cx))
        .child(interactive_canvas);

    if show_mirror {
        body = body.child(render_verilog_mirror_pane(app, cx));
    }

    div()
        .v_flex()
        .size_full()
        .min_w_0()
        .min_h_0()
        .bg(rgb(CANVAS_BG))
        .child(render_mini_toolbar(app, ui_state, cx))
        .child(body)
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Unit Tests (Note: `use gpui_kit::*;` shadows `#[test]`, use full attribute path)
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
    fn manhattan_router_handles_forward_and_feedback_wires() {
        let fwd = manhattan_wire_points(Vec2::new(80.0, 40.0), Vec2::new(220.0, 120.0));
        assert_eq!(fwd.len(), 4);
        assert_eq!(fwd[0], Vec2::new(80.0, 40.0));
        assert_eq!(fwd[3], Vec2::new(220.0, 120.0));
        // Orthogonal check: each segment changes only X or only Y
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
    fn pin_and_node_hit_testing_selects_expected_targets() {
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

        let origin = point(px(0.0), px(0.0));
        let vp = Viewport::default();
        let out_pin_screen = world_to_screen(Vec2::new(180.0, 124.0), vp, origin);

        assert_eq!(
            hit_test_pin(&graph, out_pin_screen, vp, origin, PIN_HIT_RADIUS_PX),
            Some(PinId { node: n0, index: 1 })
        );
        assert_eq!(hit_test_node(&graph, Vec2::new(140.0, 120.0)), Some(n0));
        assert_eq!(hit_test_node(&graph, Vec2::new(10.0, 10.0)), None);
    }

    #[::core::prelude::v1::test]
    fn hover_hud_describes_live_pin_and_node_states() {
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

        // Hovering INPUT node shows toggle guidance and initial LOW value
        let node_hud = describe_hover_target(&ctrl, None, Some(in_node)).expect("node readout");
        assert_eq!(node_hud.kind_tag, "INPUT");
        assert_eq!(node_hud.value_text, "0");
        assert_eq!(node_hud.state_label, "LOW");

        // Toggling input updates live pin readout to HIGH
        ctrl.toggle_input_pin(in_node);
        let pin = PinId {
            node: in_node,
            index: 0,
        };
        let pin_hud = describe_hover_target(&ctrl, Some(pin), None).expect("pin readout");
        assert_eq!(pin_hud.kind_tag, "OUT");
        assert_eq!(pin_hud.value_text, "1");
        assert_eq!(pin_hud.state_label, "HIGH");
        assert_eq!(pin_hud.action_hint, "Click to start wire");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
