//! Flat hardware silhouettes for the board and the parts tray (DESIGN.md rule 8: flat fills and
//! tone, no shadows, gradients or glow): ANSI gates, slide switches, round LED lamps, clock and
//! rail parts, DIP IC packages, the edge-pulse polyline sampler and inline bus value plates.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use crate::theme;
use bitlevel_core::{CellKind, LogicBit, LogicVec, PortDir, SchematicNodeKind, Vec2};
use gpui_kit::*;

const SHAPE_CACHE_MAX_ENTRIES: usize = 4096;
const MICRO_TEXT_THRESHOLD_PX: f32 = 3.5;

#[derive(Clone, PartialEq, Eq, Hash)]
struct TextShapeKey {
    text: SharedString,
    size_q: u32,
    color_rgba: u32,
    font_hash: u64,
}

#[derive(Default)]
struct TextShapeCache {
    current: HashMap<TextShapeKey, Rc<ShapedLine>>,
    previous: HashMap<TextShapeKey, Rc<ShapedLine>>,
}

thread_local! {
    static TEXT_SHAPE_CACHE: RefCell<TextShapeCache> = RefCell::new(TextShapeCache::default());
    static SHAPE_LINE_CALLS: Cell<u64> = const { Cell::new(0) };
}

/// Number of underlying CoreText `shape_line` calls issued on this thread (for perf tests/telemetry).
#[cfg(test)]
pub(crate) fn shape_line_call_count() -> u64 {
    SHAPE_LINE_CALLS.with(Cell::get)
}

#[inline]
fn rgba_key(c: Rgba) -> u32 {
    let ch = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    (ch(c.r) << 24) | (ch(c.g) << 16) | (ch(c.b) << 8) | ch(c.a)
}

#[inline]
fn font_key(font: &Font) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    font.hash(&mut hasher);
    hasher.finish()
}

/// Look up or shape one line of text through the bounded thread-local `ShapedLine` cache.
pub(crate) fn shape_line_cached(
    window: &mut Window,
    text: SharedString,
    font_size: f32,
    font: Font,
    color: Rgba,
) -> Rc<ShapedLine> {
    let clamped = font_size.max(1.5);
    let key = TextShapeKey {
        text: text.clone(),
        size_q: (clamped * 20.0).round().max(1.0) as u32,
        color_rgba: rgba_key(color),
        font_hash: font_key(&font),
    };
    if let Some(hit) = TEXT_SHAPE_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if let Some(found) = cache.current.get(&key) {
            return Some(Rc::clone(found));
        }
        if let Some(found) = cache.previous.get(&key).cloned() {
            if cache.current.len() >= SHAPE_CACHE_MAX_ENTRIES {
                cache.previous = std::mem::take(&mut cache.current);
            }
            cache.current.insert(key.clone(), Rc::clone(&found));
            return Some(found);
        }
        None
    }) {
        return hit;
    }

    SHAPE_LINE_CALLS.with(|c| c.set(c.get().saturating_add(1)));
    let run = TextRun {
        len: text.len(),
        font,
        color: color.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = Rc::new(window.text_system().shape_line(text, px(clamped), &[run], None));
    TEXT_SHAPE_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if cache.current.len() >= SHAPE_CACHE_MAX_ENTRIES {
            cache.previous = std::mem::take(&mut cache.current);
        }
        cache.current.insert(key, Rc::clone(&shaped));
    });
    shaped
}

/// Paint a crisp proportional micro-silkscreen bar when zoomed below 3.5px so labels stay
/// visibly rendered at overview zoom (#1) without triggering CoreText shaping overhead.
#[inline]
pub(crate) fn paint_micro_text_bar(
    window: &mut Window,
    origin_left: Point<Pixels>,
    width_px: f32,
    font_size: f32,
    color: Rgba,
) {
    let w = width_px.max(2.0);
    let h = (font_size * 0.56).clamp(0.9, 2.0);
    let y = origin_left.y.as_f32() + (font_size - h) * 0.5;
    window.paint_quad(quad(
        Bounds::new(point(origin_left.x, px(y)), size(px(w), px(h))),
        px(h * 0.4),
        color,
        px(0.0),
        transparent_black(),
        BorderStyle::Solid,
    ));
}

/// Cubic Bezier circle approximation constant (`4 * (sqrt(2) - 1) / 3`).
const KAPPA: f32 = 0.552_284_8;

/// Visual state flags passed to vector hardware painters.
#[derive(Debug, Clone, Copy)]
pub struct HardwareNodeStyle {
    pub zoom: f32,
    pub selected: bool,
    pub hovered: bool,
    pub live_color_hex: u32,
    pub live_is_high: bool,
    pub alpha: f32,
}

impl Default for HardwareNodeStyle {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            selected: false,
            hovered: false,
            live_color_hex: theme::SIG_ZERO,
            live_is_high: false,
            alpha: 1.0,
        }
    }
}

/// Lightweight pin metadata passed to vector hardware painters so gold IC leads & clock chevrons
/// align accurately with every terminal pad.
#[derive(Debug, Clone)]
pub struct VectorPinStub {
    pub name: String,
    pub dir: PortDir,
    pub offset: Vec2,
    pub color_hex: u32,
}

/// Classification of the physical silhouette family rendered for a [`SchematicNodeKind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HardwareSilhouetteKind {
    And { inverted: bool },
    Or { inverted: bool },
    Xor { inverted: bool },
    Not { inverted: bool, tri_state: bool },
    Mux,
    InputSwitch,
    OutputLamp,
    ClockOscillator,
    VoltageRail,
    DipIc,
    /// Splitter (`split`) or joiner: a bus spine with one thin lead per bit.
    BusComb { split: bool },
    /// Flat rounded panel with a title line and body text: device nodes, the editor, notes.
    Panel,
}

/// Classify a [`SchematicNodeKind`] into its physical hardware silhouette family.
pub fn classify_silhouette(kind: &SchematicNodeKind) -> HardwareSilhouetteKind {
    match kind {
        SchematicNodeKind::InputPort { .. } | SchematicNodeKind::InOutPort { .. } => {
            HardwareSilhouetteKind::InputSwitch
        }
        SchematicNodeKind::OutputPort { .. } | SchematicNodeKind::Probe { .. } => {
            HardwareSilhouetteKind::OutputLamp
        }
        SchematicNodeKind::ClockSource { .. } => HardwareSilhouetteKind::ClockOscillator,
        SchematicNodeKind::CustomComponent(_) => HardwareSilhouetteKind::DipIc,
        SchematicNodeKind::Device(_)
        | SchematicNodeKind::Editor { .. }
        | SchematicNodeKind::Note { .. } => HardwareSilhouetteKind::Panel,
        SchematicNodeKind::Primitive(cell) => match cell {
            CellKind::And => HardwareSilhouetteKind::And { inverted: false },
            CellKind::Nand => HardwareSilhouetteKind::And { inverted: true },
            CellKind::Or => HardwareSilhouetteKind::Or { inverted: false },
            CellKind::Nor => HardwareSilhouetteKind::Or { inverted: true },
            CellKind::Xor => HardwareSilhouetteKind::Xor { inverted: false },
            CellKind::Xnor => HardwareSilhouetteKind::Xor { inverted: true },
            CellKind::Not => HardwareSilhouetteKind::Not {
                inverted: true,
                tri_state: false,
            },
            CellKind::Buf => HardwareSilhouetteKind::Not {
                inverted: false,
                tri_state: false,
            },
            CellKind::TriBuf => HardwareSilhouetteKind::Not {
                inverted: false,
                tri_state: true,
            },
            CellKind::Mux { .. } => HardwareSilhouetteKind::Mux,
            CellKind::Const(_) | CellKind::PullUp | CellKind::PullDown => {
                HardwareSilhouetteKind::VoltageRail
            }
            CellKind::Split { .. } => HardwareSilhouetteKind::BusComb { split: true },
            CellKind::Concat => HardwareSilhouetteKind::BusComb { split: false },
            _ => HardwareSilhouetteKind::DipIc,
        },
    }
}

/// Normalized bounding box (`u_min, v_min, u_max, v_max` in `[0, 1]`) occupied by the main
/// physical ceramic body inside a node's world bounds (excluding external pin stubs).
pub fn normalized_body_bounds(kind: &SchematicNodeKind) -> (f32, f32, f32, f32) {
    match classify_silhouette(kind) {
        HardwareSilhouetteKind::And { inverted } => {
            (0.12, 0.08, if inverted { 0.80 } else { 0.90 }, 0.92)
        }
        HardwareSilhouetteKind::Or { inverted } => {
            (0.10, 0.08, if inverted { 0.80 } else { 0.91 }, 0.92)
        }
        HardwareSilhouetteKind::Xor { inverted } => {
            (0.08, 0.08, if inverted { 0.81 } else { 0.91 }, 0.92)
        }
        HardwareSilhouetteKind::Not { inverted, .. } => {
            (0.12, 0.08, if inverted { 0.76 } else { 0.88 }, 0.92)
        }
        HardwareSilhouetteKind::Mux => (0.12, 0.06, 0.88, 0.94),
        HardwareSilhouetteKind::InputSwitch => (0.02, 0.06, 0.94, 0.94),
        HardwareSilhouetteKind::OutputLamp => (0.06, 0.06, 0.98, 0.94),
        HardwareSilhouetteKind::ClockOscillator => (0.04, 0.06, 0.92, 0.94),
        HardwareSilhouetteKind::VoltageRail => (0.06, 0.10, 0.90, 0.90),
        HardwareSilhouetteKind::DipIc => (0.09, 0.04, 0.91, 0.96),
        HardwareSilhouetteKind::BusComb { .. } => (0.0, 0.04, 1.0, 0.96),
        HardwareSilhouetteKind::Panel => (0.0, 0.0, 1.0, 1.0),
    }
}

/// Compute screen point mapped from normalized `(u, v) in [0, 1]` inside `bounds`.
#[inline]
fn uv(bounds: Bounds<Pixels>, u: f32, v: f32) -> Point<Pixels> {
    point(
        px(bounds.origin.x.as_f32() + u * bounds.size.width.as_f32()),
        px(bounds.origin.y.as_f32() + v * bounds.size.height.as_f32()),
    )
}

#[inline]
fn scaled_rgba(hex: u32, alpha: f32) -> Rgba {
    theme::rgba_hex(hex, alpha.clamp(0.0, 1.0))
}

// ---------------------------------------------------------------------------
// Flat palette (DESIGN.md rule 8: flat fills + tone, no shadows/gradients/glow)
// ---------------------------------------------------------------------------

/// Flat gate / chip body tone (one step above the board).
const BODY_FILL: u32 = theme::STEEL_600;
/// Hovered body tone.
const BODY_FILL_HOVER: u32 = theme::BG_ACTIVE;
/// Switch knob tone.
const KNOB_FILL: u32 = theme::INK_2;
/// Lens of an unlit (logic 0) lamp.
const LENS_OFF: u32 = 0x15120F;
/// Switch track tint behind the exposed `1` / `0` legend.
const TRACK_ONE: u32 = 0x1D4A31;
const TRACK_ZERO: u32 = 0x33261B;

/// Pin / lead color for a signal color: copper, green and bus keep their hue; anything else
/// (undriven, unknown, gold placeholder) reads as the neutral lead tone.
fn lead_hex(color_hex: u32) -> u32 {
    match color_hex {
        theme::SIG_ONE | theme::SIG_BUS | theme::SIG_ZERO | theme::SIG_X => color_hex,
        _ => theme::STEEL_RIM_HI,
    }
}

/// World-unit gutter reserved on the left of a Terminal node for its `data[8]` / `we` pin labels.
pub(crate) const TERMINAL_PIN_GUTTER: f32 = 60.0;

/// Scale a world/design dimension by `zoom` (keeps >= 1 px so frames stay visible).
#[inline]
pub(crate) fn zoom_px(base: f32, zoom: f32) -> Pixels {
    px((base * zoom).max(1.0))
}

/// Scale a base font size proportionally by `zoom` (clamped at 1.5 px for valid text shaping).
#[inline]
pub(crate) fn zoom_text_px(base: f32, zoom: f32) -> Pixels {
    px((base * zoom).max(1.5))
}

/// Whether `kind` is rendered as a flat rectangular panel (devices, editor, note).
pub fn is_panel_kind(kind: &SchematicNodeKind) -> bool {
    classify_silhouette(kind) == HardwareSilhouetteKind::Panel
}

/// Canonical instance-label prefix for newly placed components (e.g. `SCR1`, `TMR1`, `U1`).
pub fn node_label_prefix(kind: &SchematicNodeKind) -> &'static str {
    match kind {
        SchematicNodeKind::InputPort { .. } => "in",
        SchematicNodeKind::OutputPort { .. } => "out",
        SchematicNodeKind::InOutPort { .. } => "io",
        SchematicNodeKind::ClockSource { .. } => "CLK",
        SchematicNodeKind::Probe { .. } => "P",
        SchematicNodeKind::CustomComponent(_) => "IC",
        SchematicNodeKind::Primitive(CellKind::Dff { .. } | CellKind::Dlatch) => "FF",
        SchematicNodeKind::Primitive(CellKind::Sram { .. } | CellKind::Rom { .. }) => "MEM",
        SchematicNodeKind::Primitive(_) => "U",
        SchematicNodeKind::Device(d) => match d {
            bitlevel_core::DeviceKind::MemoryBus => "BUS",
            bitlevel_core::DeviceKind::Ram { .. } => "RAM",
            bitlevel_core::DeviceKind::Cartridge { .. } => "CART",
            bitlevel_core::DeviceKind::Screen { .. } => "SCR",
            bitlevel_core::DeviceKind::Terminal { .. } => "TERM",
            bitlevel_core::DeviceKind::Keyboard { .. } => "KBD",
            bitlevel_core::DeviceKind::Timer { .. } => "TMR",
            bitlevel_core::DeviceKind::Speaker { .. } => "SPK",
            bitlevel_core::DeviceKind::Control { .. } => "CTRL",
        },
        SchematicNodeKind::Editor { .. } => "ED",
        SchematicNodeKind::Note { .. } => "NOTE",
    }
}

/// Paint flat silkscreen text centered on `center`, scaled proportionally with `zoom` at every level.
#[allow(clippy::too_many_arguments)]
fn paint_silk_text(
    window: &mut Window,
    cx: &mut App,
    text: impl Into<SharedString>,
    center: Point<Pixels>,
    base_px: f32,
    zoom: f32,
    font: Font,
    color: Rgba,
    clip: Option<Bounds<Pixels>>,
) {
    let s: SharedString = text.into();
    if s.is_empty() {
        return;
    }
    let font_size = (base_px * zoom).max(1.5);
    if font_size < MICRO_TEXT_THRESHOLD_PX {
        let est_w = (s.chars().count().max(1) as f32) * font_size * 0.55;
        let left = point(
            px(center.x.as_f32() - est_w * 0.5),
            px(center.y.as_f32() - font_size * 0.5),
        );
        paint_micro_text_bar(window, left, est_w, font_size, color);
        return;
    }
    let shaped = shape_line_cached(window, s, font_size, font, color);
    let origin = point(
        px(center.x.as_f32() - shaped.width.as_f32() * 0.5),
        px(center.y.as_f32() - font_size * 0.62),
    );
    let line_h = px(font_size * 1.25);
    window.with_content_mask(clip.map(|bounds| ContentMask { bounds }), |window| {
        let _ = shaped.paint(origin, line_h, TextAlign::Left, None, window, cx);
    });
}

/// Paint one centered line of text scaled by `zoom`, automatically shrinking proportionally only
/// if it would exceed `max_width` so full titles never clip or truncate.
#[allow(clippy::too_many_arguments)]
fn paint_fitted_silk_text(
    window: &mut Window,
    cx: &mut App,
    text: &str,
    center: Point<Pixels>,
    max_width: f32,
    base_px: f32,
    zoom: f32,
    font: Font,
    color: Rgba,
    clip: Option<Bounds<Pixels>>,
) {
    if text.is_empty() {
        return;
    }
    let chars = text.chars().count().max(1);
    let mut font_size = (base_px * zoom).max(1.5);
    if max_width > 4.0 {
        let est_w = (chars as f32) * font_size * 0.62;
        if est_w > max_width {
            font_size = (font_size * (max_width / est_w) * 0.94).max(1.5);
        }
    }
    if font_size < MICRO_TEXT_THRESHOLD_PX {
        let est_w = ((chars as f32) * font_size * 0.55).min(if max_width > 4.0 { max_width } else { f32::MAX });
        let left = point(
            px(center.x.as_f32() - est_w * 0.5),
            px(center.y.as_f32() - font_size * 0.5),
        );
        paint_micro_text_bar(window, left, est_w, font_size, color);
        return;
    }
    let s: SharedString = text.to_string().into();
    let mut shaped = shape_line_cached(window, s.clone(), font_size, font.clone(), color);
    if max_width > 4.0 && shaped.width.as_f32() > max_width {
        let fit = (max_width / shaped.width.as_f32()) * 0.96;
        font_size = (font_size * fit).max(1.5);
        if font_size < MICRO_TEXT_THRESHOLD_PX {
            let est_w = max_width * 0.9;
            let left = point(
                px(center.x.as_f32() - est_w * 0.5),
                px(center.y.as_f32() - font_size * 0.5),
            );
            paint_micro_text_bar(window, left, est_w, font_size, color);
            return;
        }
        shaped = shape_line_cached(window, s, font_size, font, color);
    }
    let origin = point(
        px(center.x.as_f32() - shaped.width.as_f32() * 0.5),
        px(center.y.as_f32() - font_size * 0.62),
    );
    let line_h = px(font_size * 1.25);
    window.with_content_mask(clip.map(|bounds| ContentMask { bounds }), |window| {
        let _ = shaped.paint(origin, line_h, TextAlign::Left, None, window, cx);
    });
}

fn paint_circle(window: &mut Window, center: Point<Pixels>, r: f32, fill_col: Rgba) {
    window.paint_quad(quad(
        Bounds::new(
            point(px(center.x.as_f32() - r), px(center.y.as_f32() - r)),
            size(px(r * 2.0), px(r * 2.0)),
        ),
        px(r),
        fill_col,
        px(0.0),
        transparent_black(),
        BorderStyle::Solid,
    ));
}

fn paint_flat_rect(window: &mut Window, b: Bounds<Pixels>, radius: f32, fill_col: Rgba) {
    window.paint_quad(quad(b, px(radius), fill_col, px(0.0), transparent_black(), BorderStyle::Solid));
}

fn body_fill(style: HardwareNodeStyle) -> Rgba {
    scaled_rgba(if style.hovered { BODY_FILL_HOVER } else { BODY_FILL }, style.alpha)
}

// ---------------------------------------------------------------------------
// PathBuilder Silhouette Contour Builders
// ---------------------------------------------------------------------------

fn trace_and_contour(pb: &mut PathBuilder, bounds: Bounds<Pixels>, inverted: bool) {
    let u_left = 0.12;
    let u_mid = 0.48;
    let u_nose = if inverted { 0.80 } else { 0.90 };
    let v_top = 0.08;
    let v_bot = 0.92;
    let v_mid = 0.50;
    let rx = u_nose - u_mid;
    let ry = v_mid - v_top;

    pb.move_to(uv(bounds, u_left, v_top));
    pb.line_to(uv(bounds, u_mid, v_top));
    pb.cubic_bezier_to(
        uv(bounds, u_nose, v_mid),
        uv(bounds, u_mid + rx * KAPPA, v_top),
        uv(bounds, u_nose, v_mid - ry * KAPPA),
    );
    pb.cubic_bezier_to(
        uv(bounds, u_mid, v_bot),
        uv(bounds, u_nose, v_mid + ry * KAPPA),
        uv(bounds, u_mid + rx * KAPPA, v_bot),
    );
    pb.line_to(uv(bounds, u_left, v_bot));
    pb.close();
}

fn trace_or_contour(pb: &mut PathBuilder, bounds: Bounds<Pixels>, inverted: bool, x_shift: f32) {
    let u_back = 0.10 + x_shift;
    let u_ctrl_back = 0.27 + x_shift;
    let u_tip = if inverted { 0.80 } else { 0.91 };
    let v_top = 0.08;
    let v_bot = 0.92;
    let v_mid = 0.50;

    pb.move_to(uv(bounds, u_back, v_top));
    pb.cubic_bezier_to(
        uv(bounds, u_tip, v_mid),
        uv(bounds, u_back + (u_tip - u_back) * 0.48, v_top),
        uv(bounds, u_tip - (u_tip - u_back) * 0.18, 0.22),
    );
    pb.cubic_bezier_to(
        uv(bounds, u_back, v_bot),
        uv(bounds, u_tip - (u_tip - u_back) * 0.18, 0.78),
        uv(bounds, u_back + (u_tip - u_back) * 0.48, v_bot),
    );
    pb.curve_to(uv(bounds, u_back, v_top), uv(bounds, u_ctrl_back, v_mid));
    pb.close();
}

fn trace_not_contour(pb: &mut PathBuilder, bounds: Bounds<Pixels>, inverted: bool) {
    let u_left = 0.12;
    let u_tip = if inverted { 0.75 } else { 0.87 };
    pb.move_to(uv(bounds, u_left, 0.08));
    pb.line_to(uv(bounds, u_tip, 0.50));
    pb.line_to(uv(bounds, u_left, 0.92));
    pb.close();
}

fn trace_mux_contour(pb: &mut PathBuilder, bounds: Bounds<Pixels>) {
    pb.move_to(uv(bounds, 0.12, 0.06));
    pb.line_to(uv(bounds, 0.88, 0.20));
    pb.line_to(uv(bounds, 0.88, 0.80));
    pb.line_to(uv(bounds, 0.12, 0.94));
    pb.close();
}

/// Paint a flat ANSI gate body: one fill tone; a single amber stroke only when selected.
fn paint_flat_gate(
    bounds: Bounds<Pixels>,
    style: HardwareNodeStyle,
    trace: impl Fn(&mut PathBuilder, Bounds<Pixels>),
    window: &mut Window,
) {
    let mut fill_pb = PathBuilder::fill();
    trace(&mut fill_pb, bounds);
    if let Ok(path) = fill_pb.build() {
        window.paint_path(path, body_fill(style));
    }
    if style.selected {
        let mut rim = PathBuilder::stroke(px((1.5 * style.zoom.clamp(0.7, 1.6)).max(1.2)));
        trace(&mut rim, bounds);
        if let Ok(path) = rim.build() {
            window.paint_path(path, scaled_rgba(theme::AMBER, style.alpha));
        }
    }
}

/// ANSI inversion bubble: a flat ring in the body tone around a board-colored hole.
fn paint_inversion_bubble(
    center: Point<Pixels>,
    radius: f32,
    style: HardwareNodeStyle,
    window: &mut Window,
) {
    let r = radius.clamp(2.5, 7.5);
    let ring = if style.selected {
        scaled_rgba(theme::AMBER, style.alpha)
    } else {
        body_fill(style)
    };
    paint_circle(window, center, r, ring);
    paint_circle(window, center, r * 0.52, scaled_rgba(theme::MASK_DEEP, style.alpha));
}

fn paint_lead_segment(
    a: Point<Pixels>,
    b: Point<Pixels>,
    width: f32,
    color_hex: u32,
    alpha: f32,
    window: &mut Window,
) {
    let mut pb = PathBuilder::stroke(px(width.max(1.2)));
    pb.move_to(a);
    pb.line_to(b);
    if let Ok(path) = pb.build() {
        window.paint_path(path, scaled_rgba(color_hex, alpha));
    }
}

/// Paint short signal-colored leads from each pin to the silhouette body.
fn paint_gate_leads(
    bounds: Bounds<Pixels>,
    node_size: Vec2,
    pins: &[VectorPinStub],
    u_left_end: f32,
    u_right_start: f32,
    style: HardwareNodeStyle,
    window: &mut Window,
) {
    let lead_w = (2.0 * style.zoom.clamp(0.65, 1.4)).max(1.3);
    let w = node_size.x.max(1.0);
    let h = node_size.y.max(1.0);
    for pin in pins {
        let u = (pin.offset.x / w).clamp(0.0, 1.0);
        let v = (pin.offset.y / h).clamp(0.0, 1.0);
        let col = lead_hex(pin.color_hex);
        let (a, b) = if u <= 0.05 {
            (uv(bounds, 0.0, v), uv(bounds, u_left_end, v))
        } else if u >= 0.95 {
            (uv(bounds, u_right_start, v), uv(bounds, 1.0, v))
        } else if v >= 0.95 {
            (uv(bounds, u, 0.85), uv(bounds, u, 1.0))
        } else {
            continue;
        };
        paint_lead_segment(a, b, lead_w, col, style.alpha, window);
    }
}

/// Parse a hex/binary live display value (`"1"`, `"0x5A"`) into a u64 bitmask for DIP/bar-graph bits.
fn parse_live_bits(val: &str) -> u64 {
    let trimmed = val.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u64::from_str_radix(hex, 16).unwrap_or(0)
    } else if trimmed == "1" {
        1
    } else {
        trimmed.parse::<u64>().unwrap_or(0)
    }
}

/// Polygon for a DIP IC with a 45° chamfer at the Pin-1 top-left corner.
fn dip_pin1_chamfer_polygon(b: Bounds<Pixels>, chamfer: f32) -> [Point<Pixels>; 5] {
    let x0 = b.origin.x.as_f32();
    let y0 = b.origin.y.as_f32();
    let x1 = x0 + b.size.width.as_f32();
    let y1 = y0 + b.size.height.as_f32();
    let max_c = (b.size.width.as_f32() * 0.25)
        .min(b.size.height.as_f32() * 0.25)
        .max(0.5);
    let c = chamfer.clamp(0.5, max_c);
    [
        point(px(x0 + c), px(y0)),
        point(px(x1), px(y0)),
        point(px(x1), px(y1)),
        point(px(x0), px(y1)),
        point(px(x0), px(y0 + c)),
    ]
}

/// Slide-switch track inside a 1-bit input port's bounds (the lead runs from its right edge).
fn toggle_track(bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();
    Bounds::new(uv(bounds, 0.04, 0.20), size(px(w * 0.80), px(h * 0.60)))
}

/// Lamp center and bezel radius inside a 1-bit output port's bounds (lamp hugs the right edge).
fn lamp_geometry(bounds: Bounds<Pixels>) -> (Point<Pixels>, f32) {
    let h = bounds.size.height.as_f32();
    let r = h * 0.44;
    (
        point(
            px(bounds.origin.x.as_f32() + bounds.size.width.as_f32() - r - h * 0.06),
            px(bounds.origin.y.as_f32() + h * 0.5),
        ),
        r,
    )
}

fn port_width(kind: &SchematicNodeKind) -> usize {
    match kind {
        SchematicNodeKind::InputPort { width, .. }
        | SchematicNodeKind::OutputPort { width, .. }
        | SchematicNodeKind::InOutPort { width, .. } => *width,
        _ => 1,
    }
}

// ---------------------------------------------------------------------------
// Bus comb (splitter / joiner)
// ---------------------------------------------------------------------------

/// The bus spine: a narrow vertical bar near the bus side (left for a splitter, right for a joiner).
fn bus_spine(bounds: Bounds<Pixels>, split: bool) -> Bounds<Pixels> {
    let (u0, u1) = if split { (0.29, 0.46) } else { (0.54, 0.71) };
    let w = bounds.size.width.as_f32();
    Bounds::new(uv(bounds, u0, 0.04), size(px(w * (u1 - u0)), px(bounds.size.height.as_f32() * 0.92)))
}

/// The bus pin is the splitter's only input / the joiner's only output.
fn is_bus_pin(pin: &VectorPinStub, split: bool) -> bool {
    (pin.dir == PortDir::Input) == split
}

/// Thick lead from the bus pin to the spine, thin signal-colored leads from the spine to each bit.
fn paint_bus_comb_leads(
    bounds: Bounds<Pixels>,
    node_size: Vec2,
    pins: &[VectorPinStub],
    split: bool,
    style: HardwareNodeStyle,
    window: &mut Window,
) {
    let z = style.zoom.clamp(0.65, 1.4);
    let h = node_size.y.max(1.0);
    let spine = bus_spine(bounds, split);
    let spine_l = spine.origin.x.as_f32();
    let spine_r = spine_l + spine.size.width.as_f32();
    let (x0, x1) = (bounds.origin.x.as_f32(), bounds.origin.x.as_f32() + bounds.size.width.as_f32());
    for pin in pins {
        let y = bounds.origin.y.as_f32() + (pin.offset.y / h).clamp(0.0, 1.0) * bounds.size.height.as_f32();
        let bus = is_bus_pin(pin, split);
        // Each lead runs from its pin's edge to the near side of the spine.
        let (a, b) = if pin.offset.x <= 1.0 { (x0, spine_l) } else { (spine_r, x1) };
        let lead_w = if bus { 3.5 * z } else { (2.0 * z).max(1.3) };
        let col = lead_hex(pin.color_hex);
        paint_lead_segment(point(px(a), px(y)), point(px(b), px(y)), lead_w, col, style.alpha, window);
    }
}

/// Bit numbers (0 = least significant) beside each bit lead. Hidden on tiny parts and below
/// zoom 0.8 so they never drop under 11 px or collide.
#[allow(clippy::too_many_arguments)]
fn paint_bus_comb_bit_labels(
    kind: &SchematicNodeKind,
    bounds: Bounds<Pixels>,
    node_size: Vec2,
    pins: &[VectorPinStub],
    split: bool,
    style: HardwareNodeStyle,
    window: &mut Window,
    cx: &mut App,
) {
    if node_size.x < 32.0 {
        return;
    }
    let bit_pins: Vec<&VectorPinStub> = pins.iter().filter(|p| !is_bus_pin(p, split)).collect();
    let h = node_size.y.max(1.0);
    let u = if split { 0.74 } else { 0.26 };
    let legend = scaled_rgba(theme::SILK_DIM, style.alpha);
    for pin in &bit_pins {
        let text = match kind {
            // Splitter output `y{i}` carries `ranges[i]`.
            SchematicNodeKind::Primitive(CellKind::Split { ranges }) => pin
                .name
                .strip_prefix('y')
                .and_then(|i| i.parse::<usize>().ok())
                .and_then(|i| ranges.get(i))
                .map(|&(msb, lsb)| if msb == lsb { msb.to_string() } else { format!("{msb}:{lsb}") }),
            // Joiner input `in{rank}` is bit `count - 1 - rank` (rank 0 = MSB).
            _ => pin
                .name
                .strip_prefix("in")
                .and_then(|r| r.parse::<usize>().ok())
                .and_then(|r| bit_pins.len().checked_sub(r + 1))
                .map(|bit| bit.to_string()),
        };
        let Some(text) = text else { continue };
        let y = bounds.origin.y.as_f32() + (pin.offset.y / h) * bounds.size.height.as_f32();
        let center = point(uv(bounds, u, 0.0).x, px(y - 6.5 * style.zoom));
        let font = theme::mono_font(FontWeight::MEDIUM);
        paint_silk_text(window, cx, text, center, 11.0, style.zoom, font, legend, None);
    }
}

// ---------------------------------------------------------------------------
// Public Hardware Node Body Painters
// ---------------------------------------------------------------------------

/// Paint a flat ANSI gate or hardware component silhouette inside `bounds` (body only, no text).
pub fn paint_hardware_node_body(
    kind: &SchematicNodeKind,
    bounds: Bounds<Pixels>,
    style: HardwareNodeStyle,
    window: &mut Window,
) {
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();
    let z = style.zoom;
    let a = style.alpha;
    let sel_ring = |window: &mut Window, b: Bounds<Pixels>, r: f32| {
        if style.selected {
            window.paint_quad(quad(
                b,
                px(r),
                transparent_black(),
                px((1.5 * z).max(1.0)),
                scaled_rgba(theme::AMBER, a),
                BorderStyle::Solid,
            ));
        }
    };

    match classify_silhouette(kind) {
        HardwareSilhouetteKind::And { inverted } => {
            paint_flat_gate(bounds, style, |pb, b| trace_and_contour(pb, b, inverted), window);
            if inverted {
                paint_inversion_bubble(uv(bounds, 0.86, 0.50), (w * 0.062).clamp(2.5, 6.5), style, window);
            }
        }
        HardwareSilhouetteKind::Or { inverted } => {
            paint_flat_gate(bounds, style, |pb, b| trace_or_contour(pb, b, inverted, 0.0), window);
            if inverted {
                paint_inversion_bubble(uv(bounds, 0.86, 0.50), (w * 0.062).clamp(2.5, 6.5), style, window);
            }
        }
        HardwareSilhouetteKind::Xor { inverted } => {
            paint_flat_gate(bounds, style, |pb, b| trace_or_contour(pb, b, inverted, 0.08), window);
            let mut arc = PathBuilder::stroke(px((2.0 * z).max(1.4)));
            arc.move_to(uv(bounds, 0.08, 0.10));
            arc.curve_to(uv(bounds, 0.08, 0.90), uv(bounds, 0.25, 0.50));
            if let Ok(path) = arc.build() {
                let col = if style.selected { scaled_rgba(theme::AMBER, a) } else { body_fill(style) };
                window.paint_path(path, col);
            }
            if inverted {
                paint_inversion_bubble(uv(bounds, 0.87, 0.50), (w * 0.060).clamp(2.5, 6.5), style, window);
            }
        }
        HardwareSilhouetteKind::Not { inverted, tri_state } => {
            paint_flat_gate(bounds, style, |pb, b| trace_not_contour(pb, b, inverted), window);
            if inverted {
                paint_inversion_bubble(uv(bounds, 0.83, 0.50), (w * 0.072).clamp(2.5, 6.5), style, window);
            }
            if tri_state {
                let mut en_pb = PathBuilder::stroke(px((1.6 * z).max(1.1)));
                en_pb.move_to(uv(bounds, 0.0, 0.75));
                en_pb.line_to(uv(bounds, 0.44, 0.75));
                en_pb.line_to(uv(bounds, 0.44, 0.70));
                if let Ok(path) = en_pb.build() {
                    window.paint_path(path, scaled_rgba(theme::STEEL_RIM_HI, a));
                }
            }
        }
        HardwareSilhouetteKind::Mux => {
            paint_flat_gate(bounds, style, trace_mux_contour, window);
        }
        HardwareSilhouetteKind::InputSwitch => {
            if port_width(kind) <= 1 {
                // Flat slide switch: the knob sits right (toward the output) at 1, left at 0.
                let track = toggle_track(bounds);
                let tr = (4.0 * z).min(6.0);
                let track_hex = if style.live_is_high {
                    TRACK_ONE
                } else if style.live_color_hex == theme::SIG_ZERO {
                    TRACK_ZERO
                } else {
                    theme::STEEL_800
                };
                paint_flat_rect(window, track, tr, scaled_rgba(track_hex, a));
                sel_ring(window, track, tr);
                let inset = (2.5 * z).min(track.size.height.as_f32() * 0.22);
                let kw = track.size.width.as_f32() * 0.5 - inset;
                let kh = track.size.height.as_f32() - inset * 2.0;
                let kx = if style.live_is_high {
                    track.origin.x.as_f32() + track.size.width.as_f32() - inset - kw
                } else {
                    track.origin.x.as_f32() + inset
                };
                let knob = Bounds::new(
                    point(px(kx), px(track.origin.y.as_f32() + inset)),
                    size(px(kw.max(1.5)), px(kh.max(1.5))),
                );
                let knob_hex = if style.hovered { theme::INK } else { KNOB_FILL };
                paint_flat_rect(window, knob, (3.0 * z).min(5.0), scaled_rgba(knob_hex, a));
                // Grip: two short vertical grooves in the knob tone one step darker.
                let gx = knob.origin.x.as_f32() + knob.size.width.as_f32() * 0.5;
                let gh = knob.size.height.as_f32() * 0.44;
                let gy = knob.origin.y.as_f32() + (knob.size.height.as_f32() - gh) * 0.5;
                for dx in [-2.0 * z, 2.0 * z] {
                    paint_flat_rect(
                        window,
                        Bounds::new(point(px(gx + dx - 0.5), px(gy)), size(px(1.2), px(gh))),
                        0.0,
                        scaled_rgba(theme::STEEL_RIM_HI, a),
                    );
                }
            } else {
                // Multi-bit DIP switch bank plate (sliders drawn by the full painter).
                let plate = Bounds::new(uv(bounds, 0.03, 0.10), size(px(w * 0.84), px(h * 0.80)));
                paint_flat_rect(window, plate, (3.0 * z).min(5.0), body_fill(style));
                sel_ring(window, plate, (3.0 * z).min(5.0));
            }
        }
        HardwareSilhouetteKind::OutputLamp => {
            if port_width(kind) <= 1 {
                let (c, r) = lamp_geometry(bounds);
                let bezel = if style.selected { theme::AMBER } else { BODY_FILL };
                paint_circle(window, c, r, scaled_rgba(bezel, a));
                let lens = if style.live_is_high {
                    theme::SIG_ONE
                } else if style.live_color_hex == theme::SIG_ZERO {
                    LENS_OFF
                } else {
                    theme::STEEL_500
                };
                paint_circle(window, c, (r - (3.0 * z).min(r * 0.35)).max(1.0), scaled_rgba(lens, a));
            } else {
                let plate = Bounds::new(uv(bounds, 0.12, 0.10), size(px(w * 0.85), px(h * 0.80)));
                paint_flat_rect(window, plate, (3.0 * z).min(5.0), body_fill(style));
                sel_ring(window, plate, (3.0 * z).min(5.0));
            }
        }
        HardwareSilhouetteKind::ClockOscillator => {
            let body = Bounds::new(uv(bounds, 0.04, 0.10), size(px(w * 0.84), px(h * 0.80)));
            paint_flat_rect(window, body, (3.0 * z).min(5.0), body_fill(style));
            sel_ring(window, body, (3.0 * z).min(5.0));
            let wave_col = if style.live_is_high { theme::SIG_ONE } else { theme::COPPER_HI };
            let mut pb = PathBuilder::stroke(px((1.5 * z).max(1.1)));
            pb.move_to(uv(bounds, 0.14, 0.66));
            pb.line_to(uv(bounds, 0.24, 0.66));
            pb.line_to(uv(bounds, 0.24, 0.34));
            pb.line_to(uv(bounds, 0.38, 0.34));
            pb.line_to(uv(bounds, 0.38, 0.66));
            pb.line_to(uv(bounds, 0.50, 0.66));
            if let Ok(path) = pb.build() {
                window.paint_path(path, scaled_rgba(wave_col, a));
            }
        }
        HardwareSilhouetteKind::VoltageRail => {
            let is_high = match kind {
                SchematicNodeKind::Primitive(CellKind::Const(v)) => v.to_u128() != Some(0),
                SchematicNodeKind::Primitive(CellKind::PullUp) => true,
                _ => false,
            };
            let accent = if is_high { theme::SIG_ONE } else { theme::COPPER_HI };
            let body = Bounds::new(uv(bounds, 0.06, 0.10), size(px(w * 0.84), px(h * 0.80)));
            paint_flat_rect(window, body, (3.0 * z).min(5.0), body_fill(style));
            sel_ring(window, body, (3.0 * z).min(5.0));
            let mut rail = PathBuilder::stroke(px((1.5 * z).max(1.1)));
            if is_high {
                rail.move_to(uv(bounds, 0.16, 0.34));
                rail.line_to(uv(bounds, 0.32, 0.34));
                rail.move_to(uv(bounds, 0.24, 0.34));
                rail.line_to(uv(bounds, 0.24, 0.68));
            } else {
                rail.move_to(uv(bounds, 0.24, 0.30));
                rail.line_to(uv(bounds, 0.24, 0.52));
                rail.move_to(uv(bounds, 0.15, 0.52));
                rail.line_to(uv(bounds, 0.33, 0.52));
                rail.move_to(uv(bounds, 0.18, 0.62));
                rail.line_to(uv(bounds, 0.30, 0.62));
                rail.move_to(uv(bounds, 0.21, 0.72));
                rail.line_to(uv(bounds, 0.27, 0.72));
            }
            if let Ok(path) = rail.build() {
                window.paint_path(path, scaled_rgba(accent, a));
            }
        }
        HardwareSilhouetteKind::BusComb { split } => {
            let spine = bus_spine(bounds, split);
            let r = (2.0 * z).min(3.0);
            paint_flat_rect(window, spine, r, body_fill(style));
            sel_ring(window, spine, r);
        }
        HardwareSilhouetteKind::Panel => {
            let r = (6.0 * z).min(6.0);
            let fill = match kind {
                SchematicNodeKind::Note { .. } => theme::STEEL_700,
                SchematicNodeKind::Editor { .. } => theme::STEEL_900,
                _ => BODY_FILL,
            };
            paint_flat_rect(window, bounds, r, scaled_rgba(fill, a));
            if style.selected {
                sel_ring(window, bounds, r);
            } else if style.hovered {
                window.paint_quad(quad(
                    bounds,
                    px(r),
                    transparent_black(),
                    px(1.0),
                    scaled_rgba(theme::STEEL_RIM_HI, a),
                    BorderStyle::Solid,
                ));
            }
        }
        HardwareSilhouetteKind::DipIc => {
            let inset_x = (w * 0.09).clamp(3.0 * z, 9.0 * z);
            let inset_y = (h * 0.04).clamp(1.5 * z, 4.0 * z);
            let body = Bounds::new(
                point(
                    px(bounds.origin.x.as_f32() + inset_x),
                    px(bounds.origin.y.as_f32() + inset_y),
                ),
                size(px((w - inset_x * 2.0).max(2.0)), px((h - inset_y * 2.0).max(2.0))),
            );
            let bw = body.size.width.as_f32();
            if bw < 20.0 {
                // Overview fast path: crisp quad avoids 500x PathBuilder + ContentMask overhead.
                paint_flat_rect(window, body, 1.0, body_fill(style));
                if style.selected {
                    sel_ring(window, body, 1.0);
                }
            } else {
                let poly = dip_pin1_chamfer_polygon(body, 6.0 * z);
                let mut fill_pb = PathBuilder::fill();
                fill_pb.add_polygon(&poly, true);
                if let Ok(path) = fill_pb.build() {
                    window.paint_path(path, body_fill(style));
                }
                if style.selected {
                    let mut rim = PathBuilder::stroke(px((1.5 * z).max(1.0)));
                    rim.add_polygon(&poly, true);
                    if let Ok(path) = rim.build() {
                        window.paint_path(path, scaled_rgba(theme::AMBER, a));
                    }
                }
                // Orientation notch: a half-disc of board color at the top-center edge.
                let notch_r = (bw * 0.085).clamp(1.0, (6.0 * z).max(1.0));
                if notch_r >= 1.5 {
                    let nx = body.origin.x.as_f32() + bw * 0.5;
                    window.with_content_mask(Some(ContentMask { bounds: body }), |window| {
                        paint_circle(
                            window,
                            point(px(nx), body.origin.y),
                            notch_r,
                            scaled_rgba(theme::MASK_DEEP, a),
                        );
                    });
                }
            }
        }
    }
}

/// Paint a full flat hardware node on the schematic canvas: signal-colored leads, the body, and
/// its silkscreen legend. Port names are NOT painted here: the canvas draws them beside the part
/// so they are never truncated.
#[allow(clippy::too_many_arguments)]
pub fn paint_hardware_node_full(
    kind: &SchematicNodeKind,
    label: &str,
    live_display_val: &str,
    bounds: Bounds<Pixels>,
    node_size: Vec2,
    pins: &[VectorPinStub],
    style: HardwareNodeStyle,
    window: &mut Window,
    cx: &mut App,
) {
    let silhouette = classify_silhouette(kind);
    if silhouette == HardwareSilhouetteKind::Panel {
        paint_panel_node(kind, label, live_display_val, bounds, node_size, pins, style, window, cx);
        return;
    }
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();
    let z = style.zoom;
    let a = style.alpha;
    let legend = scaled_rgba(theme::SILK_DIM, a);

    // 1. Signal-colored leads underneath the body
    let (u_left, u_right) = match silhouette {
        HardwareSilhouetteKind::And { inverted } => (0.14, if inverted { 0.91 } else { 0.89 }),
        HardwareSilhouetteKind::Or { inverted } => (0.19, if inverted { 0.91 } else { 0.90 }),
        HardwareSilhouetteKind::Xor { inverted } => (0.16, if inverted { 0.92 } else { 0.90 }),
        HardwareSilhouetteKind::Not { inverted, .. } => (0.14, if inverted { 0.89 } else { 0.86 }),
        HardwareSilhouetteKind::Mux => (0.14, 0.87),
        HardwareSilhouetteKind::InputSwitch => (0.08, 0.84),
        HardwareSilhouetteKind::ClockOscillator | HardwareSilhouetteKind::VoltageRail => (0.08, 0.88),
        HardwareSilhouetteKind::OutputLamp => {
            if port_width(kind) <= 1 {
                let (c, r) = lamp_geometry(bounds);
                (((c.x.as_f32() - r - bounds.origin.x.as_f32()) / w.max(1.0)).clamp(0.0, 1.0), 0.94)
            } else {
                (0.12, 0.94)
            }
        }
        HardwareSilhouetteKind::DipIc => (0.10, 0.90),
        // Comb leads stop at the spine instead (`paint_bus_comb_leads`); panels returned above.
        HardwareSilhouetteKind::BusComb { .. } | HardwareSilhouetteKind::Panel => (0.0, 1.0),
    };
    if let HardwareSilhouetteKind::BusComb { split } = silhouette {
        paint_bus_comb_leads(bounds, node_size, pins, split, style, window);
    } else {
        paint_gate_leads(bounds, node_size, pins, u_left, u_right, style, window);
    }

    // 2. Flat body
    paint_hardware_node_body(kind, bounds, style, window);

    // 3. Legends
    match silhouette {
        HardwareSilhouetteKind::And { .. }
        | HardwareSilhouetteKind::Or { .. }
        | HardwareSilhouetteKind::Xor { .. } => {
            let u_center = match silhouette {
                HardwareSilhouetteKind::Xor { .. } => 0.50,
                HardwareSilhouetteKind::Or { .. } => 0.46,
                _ => 0.44,
            };
            paint_silk_text(
                window,
                cx,
                short_dock_glyph(kind),
                uv(bounds, u_center, 0.50),
                12.0,
                style.zoom,
                theme::display_font(FontWeight::SEMIBOLD),
                legend,
                Some(bounds),
            );
        }
        HardwareSilhouetteKind::Not { tri_state, .. } => {
            paint_silk_text(
                window,
                cx,
                short_dock_glyph(kind),
                uv(bounds, 0.36, 0.50),
                11.0,
                style.zoom,
                theme::display_font(FontWeight::SEMIBOLD),
                legend,
                Some(bounds),
            );
            if tri_state {
                paint_silk_text(
                    window,
                    cx,
                    "EN",
                    uv(bounds, 0.25, 0.78),
                    11.0,
                    style.zoom,
                    theme::mono_font(FontWeight::MEDIUM),
                    legend,
                    Some(bounds),
                );
            }
        }
        HardwareSilhouetteKind::Mux => {
            paint_silk_text(
                window,
                cx,
                "MUX",
                uv(bounds, 0.52, 0.48),
                12.0,
                style.zoom,
                theme::display_font(FontWeight::SEMIBOLD),
                legend,
                Some(bounds),
            );
            for (txt, u, v) in [("0", 0.23, 0.25), ("1", 0.23, 0.68), ("S", 0.50, 0.80)] {
                paint_silk_text(
                    window,
                    cx,
                    txt,
                    uv(bounds, u, v),
                    11.0,
                    style.zoom,
                    theme::mono_font(FontWeight::MEDIUM),
                    legend,
                    Some(bounds),
                );
            }
        }
        HardwareSilhouetteKind::InputSwitch => {
            let width = port_width(kind);
            if width <= 1 {
                // The exposed half of the track shows the value: "1" left of the knob, "0" right.
                let track = toggle_track(bounds);
                let tw = track.size.width.as_f32();
                let (u, txt, col) = if style.live_is_high {
                    (0.25, "1", theme::SIG_ONE)
                } else if style.live_color_hex == theme::SIG_ZERO {
                    (0.75, "0", theme::COPPER_HI)
                } else {
                    (0.75, "–", theme::INK_3)
                };
                paint_silk_text(
                    window,
                    cx,
                    txt,
                    point(
                        px(track.origin.x.as_f32() + tw * u),
                        px(track.origin.y.as_f32() + track.size.height.as_f32() * 0.5),
                    ),
                    11.0,
                    style.zoom,
                    theme::mono_font(FontWeight::BOLD),
                    scaled_rgba(col, a),
                    None,
                );
            } else {
                let plate = Bounds::new(uv(bounds, 0.03, 0.10), size(px(w * 0.84), px(h * 0.80)));
                let pad = (3.0 * z).max(2.0);
                let well = Bounds::new(
                    point(px(plate.origin.x.as_f32() + pad), px(plate.origin.y.as_f32() + pad)),
                    size(
                        px((plate.size.width.as_f32() * 0.55).max(14.0)),
                        px((plate.size.height.as_f32() - pad * 2.0).max(6.0)),
                    ),
                );
                if width <= 8 {
                    let bits = parse_live_bits(live_display_val);
                    let count = width.min(8);
                    let gap = 1.5;
                    let seg_w = ((well.size.width.as_f32() - gap * (count.saturating_sub(1) as f32))
                        / count as f32)
                        .max(2.0);
                    let seg_h = well.size.height.as_f32();
                    for i in 0..count {
                        let on = ((bits >> (count - 1 - i)) & 1) == 1;
                        let sx = well.origin.x.as_f32() + (i as f32) * (seg_w + gap);
                        let sy = well.origin.y.as_f32();
                        paint_flat_rect(
                            window,
                            Bounds::new(point(px(sx), px(sy)), size(px(seg_w), px(seg_h))),
                            1.0,
                            scaled_rgba(theme::STEEL_900, a),
                        );
                        let nub_h = (seg_h * 0.5).max(2.0);
                        let nub_y = if on { sy } else { sy + seg_h - nub_h };
                        paint_flat_rect(
                            window,
                            Bounds::new(point(px(sx), px(nub_y)), size(px(seg_w), px(nub_h))),
                            1.0,
                            scaled_rgba(if on { theme::SIG_ONE } else { theme::COPPER_DIM }, a),
                        );
                    }
                }
                paint_silk_text(
                    window,
                    cx,
                    live_display_val.to_string(),
                    uv(bounds, if width <= 8 { 0.74 } else { 0.45 }, 0.50),
                    11.0,
                    style.zoom,
                    theme::mono_font(FontWeight::BOLD),
                    scaled_rgba(if style.live_is_high { theme::SIG_BUS } else { theme::INK_2 }, a),
                    Some(plate),
                );
            }
        }
        HardwareSilhouetteKind::OutputLamp => {
            let width = port_width(kind);
            if width <= 1 {
                // Untested / undriven lamp: neutral dash (DESIGN.md rule 6)
                if !style.live_is_high && style.live_color_hex != theme::SIG_ZERO {
                    let (c, _) = lamp_geometry(bounds);
                    paint_silk_text(
                        window,
                        cx,
                        "–",
                        c,
                        11.0,
                        style.zoom,
                        theme::mono_font(FontWeight::BOLD),
                        scaled_rgba(theme::INK_2, a),
                        None,
                    );
                }
            } else {
                let plate = Bounds::new(uv(bounds, 0.12, 0.10), size(px(w * 0.85), px(h * 0.80)));
                let bits = parse_live_bits(live_display_val);
                let count = width.min(8);
                let gap = 1.5;
                let bar_area_w = (plate.size.width.as_f32() - 6.0).max(6.0);
                let seg_w =
                    ((bar_area_w - gap * (count.saturating_sub(1) as f32)) / count as f32).max(2.0);
                let seg_h = (plate.size.height.as_f32() * 0.30).clamp(3.0, 8.0);
                for i in 0..count {
                    let on = ((bits >> (count - 1 - i)) & 1) == 1;
                    let sx = plate.origin.x.as_f32() + 3.0 + (i as f32) * (seg_w + gap);
                    let sy = plate.origin.y.as_f32() + 3.0;
                    paint_flat_rect(
                        window,
                        Bounds::new(point(px(sx), px(sy)), size(px(seg_w), px(seg_h))),
                        1.0,
                        scaled_rgba(if on { theme::SIG_ONE } else { LENS_OFF }, a),
                    );
                }
                paint_silk_text(
                    window,
                    cx,
                    live_display_val.to_string(),
                    point(
                        px(plate.origin.x.as_f32() + plate.size.width.as_f32() * 0.5),
                        px(plate.origin.y.as_f32() + plate.size.height.as_f32() * 0.70),
                    ),
                    11.0,
                    style.zoom,
                    theme::mono_font(FontWeight::BOLD),
                    scaled_rgba(if style.live_is_high { theme::SIG_BUS } else { theme::SILK }, a),
                    Some(plate),
                );
            }
        }
        HardwareSilhouetteKind::ClockOscillator => {
            paint_silk_text(
                window,
                cx,
                "CLK",
                uv(bounds, 0.70, 0.52),
                12.0,
                style.zoom,
                theme::display_font(FontWeight::SEMIBOLD),
                legend,
                Some(bounds),
            );
        }
        HardwareSilhouetteKind::VoltageRail => {
            let (rail_text, col) = match kind {
                SchematicNodeKind::Primitive(CellKind::Const(v)) => {
                    if v.width() == 1 {
                        if v.get(0) == LogicBit::One {
                            ("VCC", theme::SIG_ONE)
                        } else {
                            ("GND", theme::SILK_DIM)
                        }
                    } else {
                        ("CONST", theme::AMBER)
                    }
                }
                SchematicNodeKind::Primitive(CellKind::PullUp) => ("VCC", theme::SIG_ONE),
                _ => ("GND", theme::SILK_DIM),
            };
            paint_silk_text(
                window,
                cx,
                rail_text,
                uv(bounds, 0.62, 0.50),
                12.0,
                style.zoom,
                theme::display_font(FontWeight::SEMIBOLD),
                scaled_rgba(col, a),
                Some(bounds),
            );
        }
        HardwareSilhouetteKind::Panel => {}
        HardwareSilhouetteKind::BusComb { split } => {
            paint_bus_comb_bit_labels(kind, bounds, node_size, pins, split, style, window, cx);
        }
        HardwareSilhouetteKind::DipIc => {
            let title = dip_ic_authoritative_title(kind, label);
            let inset_x = (w * 0.09).clamp(3.0 * z, 9.0 * z);
            let body_w = (w - inset_x * 2.0).max(2.0);
            let min_pin_y = pins
                .iter()
                .map(|p| p.offset.y)
                .fold(f32::INFINITY, f32::min);
            // Synthesized chips reserve a 24-unit header strip above pin row 0 (`y >= 30`), so the
            // title stays cleanly in its own band above all pin labels.
            if min_pin_y >= 26.0 {
                let header_h = 22.0 * style.zoom;
                let rule_y = bounds.origin.y.as_f32() + header_h;
                paint_flat_rect(
                    window,
                    Bounds::new(
                        point(px(bounds.origin.x.as_f32() + inset_x + 4.0 * style.zoom), px(rule_y)),
                        size(px((body_w - 8.0 * style.zoom).max(2.0)), px((1.0 * style.zoom).max(0.75))),
                    ),
                    0.0,
                    scaled_rgba(theme::STEEL_800, a),
                );
                paint_fitted_silk_text(
                    window,
                    cx,
                    &title,
                    point(
                        px(bounds.origin.x.as_f32() + w * 0.5),
                        px(bounds.origin.y.as_f32() + header_h * 0.55),
                    ),
                    (body_w - 14.0 * style.zoom).max(4.0),
                    12.0,
                    style.zoom,
                    theme::display_font(FontWeight::SEMIBOLD),
                    scaled_rgba(theme::SILK, a),
                    Some(bounds),
                );
            } else {
                paint_fitted_silk_text(
                    window,
                    cx,
                    &title,
                    uv(bounds, 0.50, 0.50),
                    (body_w - 12.0 * style.zoom).max(4.0),
                    12.5,
                    style.zoom,
                    theme::display_font(FontWeight::SEMIBOLD),
                    scaled_rgba(theme::SILK, a),
                    Some(bounds),
                );
            }
            // Clock chevron `▷` on any `clk` input pin
            let nh = node_size.y.max(1.0);
            for pin in pins {
                if pin.dir == PortDir::Input && pin.name.eq_ignore_ascii_case("clk") {
                    let v = (pin.offset.y / nh).clamp(0.1, 0.9);
                    let mut chev = PathBuilder::stroke(px((1.4 * style.zoom).max(0.8)));
                    chev.move_to(uv(bounds, 0.10, v - 0.06));
                    chev.line_to(uv(bounds, 0.17, v));
                    chev.line_to(uv(bounds, 0.10, v + 0.06));
                    if let Ok(path) = chev.build() {
                        window.paint_path(path, scaled_rgba(theme::AMBER, a));
                    }
                }
            }
        }
    }
}

/// Paint a translucent snapping ghost on the canvas while a part is dragged from the tray.
pub fn paint_dock_drag_ghost(
    kind: &SchematicNodeKind,
    label: &str,
    bounds: Bounds<Pixels>,
    zoom: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let style = HardwareNodeStyle {
        zoom,
        selected: false,
        hovered: false,
        live_color_hex: theme::SIG_ZERO,
        live_is_high: false,
        alpha: 0.6,
    };
    paint_hardware_node_body(kind, bounds, style, window);
    paint_silk_text(
        window,
        cx,
        label.to_uppercase(),
        uv(bounds, 0.46, 0.50),
        12.0,
        zoom,
        theme::display_font(FontWeight::SEMIBOLD),
        scaled_rgba(theme::SILK, 0.8),
        Some(bounds),
    );
}

/// Paint one part of the hint's ghost blueprint: a faint flat body with its part name in amber,
/// so it reads as "build this here", never as a real part.
pub fn paint_blueprint_ghost(
    kind: &SchematicNodeKind,
    label: &str,
    bounds: Bounds<Pixels>,
    zoom: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let style = HardwareNodeStyle {
        zoom,
        selected: false,
        hovered: false,
        live_color_hex: theme::SIG_ZERO,
        live_is_high: false,
        alpha: 0.3,
    };
    paint_hardware_node_body(kind, bounds, style, window);
    paint_silk_text(
        window,
        cx,
        label.to_string(),
        uv(bounds, 0.46, 0.50),
        12.0,
        zoom,
        theme::display_font(FontWeight::SEMIBOLD),
        scaled_rgba(theme::AMBER, 0.75),
        Some(bounds),
    );
}

// ---------------------------------------------------------------------------
// Edge-Sweep Polyline Prefix Sampler & Inline Multi-Bit Bus Readout Plate
// ---------------------------------------------------------------------------

/// Compute a prefix polyline covering `fraction` (`0.0..=1.0`) of the total arc length of
/// `points` starting from the driver end (`points[0]`). Pure function for edge-sweep animation.
pub fn sample_polyline_prefix(points: &[Point<Pixels>], fraction: f32) -> Vec<Point<Pixels>> {
    if points.len() < 2 {
        return Vec::new();
    }
    let frac = fraction.clamp(0.0, 1.0);
    if frac <= 0.0 {
        return Vec::new();
    }
    if frac >= 1.0 {
        return points.to_vec();
    }

    let mut total_len = 0.0_f32;
    for seg in points.windows(2) {
        let dx = seg[1].x.as_f32() - seg[0].x.as_f32();
        let dy = seg[1].y.as_f32() - seg[0].y.as_f32();
        total_len += (dx * dx + dy * dy).sqrt();
    }
    if total_len <= 1e-4 {
        return Vec::new();
    }

    let target = total_len * frac;
    let mut accum = 0.0_f32;
    let mut out = vec![points[0]];

    for seg in points.windows(2) {
        let dx = seg[1].x.as_f32() - seg[0].x.as_f32();
        let dy = seg[1].y.as_f32() - seg[0].y.as_f32();
        let len = (dx * dx + dy * dy).sqrt();
        if accum + len >= target {
            let local_t = if len > 1e-4 {
                ((target - accum) / len).clamp(0.0, 1.0)
            } else {
                1.0
            };
            out.push(point(
                px(seg[0].x.as_f32() + dx * local_t),
                px(seg[0].y.as_f32() + dy * local_t),
            ));
            break;
        }
        accum += len;
        out.push(seg[1]);
    }
    out
}

/// Sub-polyline between arc-length fractions `from..to` (both `0.0..=1.0`) of `points`, used for
/// the bright pulse segment that travels along a wire when its value changes.
pub fn sample_polyline_span(points: &[Point<Pixels>], from: f32, to: f32) -> Vec<Point<Pixels>> {
    let head = sample_polyline_prefix(points, to);
    if head.len() < 2 || from <= 0.0 {
        return head;
    }
    let total: f32 = points
        .windows(2)
        .map(|s| ((s[1].x - s[0].x).as_f32().powi(2) + (s[1].y - s[0].y).as_f32().powi(2)).sqrt())
        .sum();
    let mut skip = total * from.clamp(0.0, 1.0);
    let mut out = Vec::new();
    for seg in head.windows(2) {
        let dx = (seg[1].x - seg[0].x).as_f32();
        let dy = (seg[1].y - seg[0].y).as_f32();
        let len = (dx * dx + dy * dy).sqrt();
        if out.is_empty() {
            if skip >= len {
                skip -= len;
                continue;
            }
            let t = if len > 1e-4 { skip / len } else { 0.0 };
            out.push(point(px(seg[0].x.as_f32() + dx * t), px(seg[0].y.as_f32() + dy * t)));
        }
        out.push(seg[1]);
    }
    out
}

/// Find the midpoint of the longest straight segment of a wire polyline (anchor for inline
/// bus value plates).
pub fn longest_segment_midpoint(points: &[Point<Pixels>]) -> Option<Point<Pixels>> {
    if points.len() < 2 {
        return None;
    }
    let mut best_len = -1.0_f32;
    let mut best_mid = points[0];
    for seg in points.windows(2) {
        let dx = seg[1].x.as_f32() - seg[0].x.as_f32();
        let dy = seg[1].y.as_f32() - seg[0].y.as_f32();
        let len = (dx * dx + dy * dy).sqrt();
        if len > best_len {
            best_len = len;
            best_mid = point(
                px((seg[0].x.as_f32() + seg[1].x.as_f32()) * 0.5),
                px((seg[0].y.as_f32() + seg[1].y.as_f32()) * 0.5),
            );
        }
    }
    Some(best_mid)
}

/// Format a crisp numeric readout label for a multi-bit bus wire (e.g. `0x5A`, `0x0F`).
pub fn format_bus_pill_text(val: Option<&LogicVec>, width: usize) -> String {
    match val {
        Some(v) if v.has_unknown() => format!("[{width}] X"),
        Some(v) if v.has_high_z() => format!("[{width}] Z"),
        Some(v) => {
            if let Some(n) = v.to_u128() {
                if width <= 8 {
                    format!("0x{:02X}", n)
                } else {
                    format!("0x{}", v.to_hex_string())
                }
            } else {
                format!("0x{}", v.to_hex_string())
            }
        }
        None => format!("[{width}b]"),
    }
}

/// World-space `(width, height)` of a bus value/width pill for `label`.
pub fn bus_pill_world_size(label: &str) -> Vec2 {
    let base_font = 10.0_f32;
    let w = ((label.len() as f32) * base_font * 0.64 + 10.0).max(32.0);
    let h = base_font + 6.0;
    Vec2::new(w, h)
}

/// Paint a crisp 3px-radius rectangular bus value plate at a pre-computed screen `center`.
pub fn paint_bus_value_pill_at(
    center: Point<Pixels>,
    label: &str,
    accent_hex: u32,
    zoom: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let world = bus_pill_world_size(label);
    let pill_w = world.x * zoom;
    let pill_h = world.y * zoom;
    let rect = Bounds::new(
        point(
            px(center.x.as_f32() - pill_w * 0.5),
            px(center.y.as_f32() - pill_h * 0.5),
        ),
        size(px(pill_w), px(pill_h)),
    );
    window.paint_quad(quad(
        rect,
        px((3.0 * zoom).max(1.0)),
        rgb(theme::STEEL_900),
        px(0.0),
        transparent_black(),
        BorderStyle::Solid,
    ));
    paint_silk_text(
        window,
        cx,
        label.to_string(),
        center,
        10.0,
        zoom,
        theme::mono_font(FontWeight::BOLD),
        rgb(accent_hex),
        Some(rect),
    );
}

/// Paint a crisp 3px-radius rectangular bus value plate directly onto the longest straight segment
/// of a multi-bit trace (`width > 1`).
pub fn paint_bus_value_pill(
    points: &[Point<Pixels>],
    label: &str,
    accent_hex: u32,
    zoom: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(mid) = longest_segment_midpoint(points) else {
        return;
    };
    paint_bus_value_pill_at(mid, label, accent_hex, zoom, window, cx);
}

/// A flat key cap centred on `center` showing `key` (green text when `lit`, e.g. held down).
pub fn paint_key_cap(
    window: &mut Window,
    cx: &mut App,
    center: Point<Pixels>,
    key: &str,
    zoom: f32,
    alpha: f32,
    lit: bool,
) {
    paint_key_cap_fitted(window, cx, center, key, None, zoom, alpha, lit);
}

#[allow(clippy::too_many_arguments)]
fn paint_key_cap_fitted(
    window: &mut Window,
    cx: &mut App,
    center: Point<Pixels>,
    key: &str,
    max_width: Option<f32>,
    zoom: f32,
    alpha: f32,
    lit: bool,
) {
    let raw_w = (16.0 + 8.0 * key.chars().count() as f32).max(24.0) * zoom;
    let cap_w = match max_width {
        Some(m) => raw_w.min(m.max(16.0 * zoom)),
        None => raw_w,
    };
    let cap_h = 22.0 * zoom;
    let cap = Bounds::new(
        point(px(center.x.as_f32() - cap_w * 0.5), px(center.y.as_f32() - cap_h * 0.5)),
        size(px(cap_w), px(cap_h)),
    );
    paint_flat_rect(window, cap, 4.0 * zoom, scaled_rgba(theme::STEEL_800, alpha));
    paint_fitted_silk_text(
        window,
        cx,
        key,
        center,
        (cap_w - 8.0 * zoom).max(4.0),
        12.0,
        zoom,
        theme::mono_font(FontWeight::BOLD),
        scaled_rgba(if lit { theme::SIG_ONE } else { theme::INK_2 }, alpha),
        Some(cap),
    );
}

/// Height of a panel node's title strip (world units).
pub const PANEL_TITLE_H: f32 = 28.0;

/// A device, editor or note node: flat panel, pins as short leads, a one-line `title`
/// (e.g. `Screen · 0x2000_0000`) and `body` text (terminal output, the held key, a note).
/// The Editor's body is a live editor element drawn over it by the canvas.
#[allow(clippy::too_many_arguments)]
fn paint_panel_node(
    kind: &SchematicNodeKind,
    title: &str,
    body: &str,
    bounds: Bounds<Pixels>,
    node_size: Vec2,
    pins: &[VectorPinStub],
    style: HardwareNodeStyle,
    window: &mut Window,
    cx: &mut App,
) {
    let a = style.alpha;
    let zoom = style.zoom;
    paint_hardware_node_body(kind, bounds, style, window);

    // Resize grip (Note, Editor): two short diagonals in the bottom-right corner.
    if matches!(kind, SchematicNodeKind::Note { .. } | SchematicNodeKind::Editor { .. })
        && (style.hovered || style.selected)
    {
        let (r, b) = (
            bounds.origin.x.as_f32() + bounds.size.width.as_f32() - 3.0 * zoom,
            bounds.origin.y.as_f32() + bounds.size.height.as_f32() - 3.0 * zoom,
        );
        let mut grip = PathBuilder::stroke(px((1.5 * zoom).max(0.8)));
        for d in [6.0, 10.0] {
            grip.move_to(point(px(r - d * zoom), px(b)));
            grip.line_to(point(px(r), px(b - d * zoom)));
        }
        if let Ok(path) = grip.build() {
            window.paint_path(path, scaled_rgba(theme::INK_3, a));
        }
    }

    let is_keyboard = matches!(kind, SchematicNodeKind::Device(bitlevel_core::DeviceKind::Keyboard { .. }));
    let pad = 10.0 * zoom;
    let title_pad_x = 8.0 * zoom;
    let title_h = if is_keyboard { 17.0 * zoom } else { PANEL_TITLE_H * zoom };
    let title_base_px = if is_keyboard { 10.0 } else { 11.5 };
    let inner = Bounds::new(
        point(px(bounds.origin.x.as_f32() + pad), bounds.origin.y),
        size(px((bounds.size.width.as_f32() - pad * 2.0).max(1.0)), bounds.size.height),
    );
    if !title.is_empty() {
        // Fit full title + hex address inside the header and scale strictly with zoom.
        let title_w = (bounds.size.width.as_f32() - title_pad_x * 2.0).max(4.0);
        paint_fitted_silk_text(
            window,
            cx,
            title,
            point(
                px(bounds.origin.x.as_f32() + bounds.size.width.as_f32() * 0.5),
                px(bounds.origin.y.as_f32() + title_h * 0.54),
            ),
            title_w,
            title_base_px,
            zoom,
            theme::mono_font(FontWeight::MEDIUM),
            scaled_rgba(theme::INK_2, a),
            Some(bounds),
        );
    }
    let below = Bounds::new(
        point(inner.origin.x, px(bounds.origin.y.as_f32() + title_h)),
        size(inner.size.width, px((bounds.size.height.as_f32() - title_h - pad * 0.5).max(1.0))),
    );
    match kind {
        SchematicNodeKind::Note { .. } => {
            let note = Bounds::new(
                point(inner.origin.x, px(bounds.origin.y.as_f32() + pad)),
                size(inner.size.width, px((bounds.size.height.as_f32() - pad * 2.0).max(1.0))),
            );
            let (text, col) = if body.is_empty() {
                ("Double-click to write", theme::INK_3)
            } else {
                (body, theme::INK)
            };
            paint_text_block(
                window,
                cx,
                text,
                note,
                13.0 * zoom,
                ui_font(),
                scaled_rgba(col, a),
                TextBlockAlign::Top,
                true,
            );
        }
        SchematicNodeKind::Device(bitlevel_core::DeviceKind::MemoryBus) => {
            paint_memory_bus_hub(bounds, node_size, pins, zoom, a, window, cx);
        }
        SchematicNodeKind::Device(bitlevel_core::DeviceKind::Keyboard { .. }) => {
            paint_keyboard_panel(bounds, node_size, pins, body, zoom, a, window, cx);
        }
        SchematicNodeKind::Device(bitlevel_core::DeviceKind::Screen { .. }) => {
            // 320x200 picture area, letterboxed in the body.
            let fit = (below.size.width.as_f32() / 320.0).min(below.size.height.as_f32() / 200.0);
            let (sw, sh) = (320.0 * fit, 200.0 * fit);
            let scr = Bounds::new(
                point(
                    px(below.origin.x.as_f32() + (below.size.width.as_f32() - sw) * 0.5),
                    below.origin.y,
                ),
                size(px(sw), px(sh)),
            );
            paint_flat_rect(window, scr, 2.0 * zoom, scaled_rgba(0x000000, a));
        }
        SchematicNodeKind::Device(bitlevel_core::DeviceKind::Terminal { .. }) => {
            // Reserve a clean pin gutter for `data[8]` / `we` on the left edge.
            let gutter = TERMINAL_PIN_GUTTER * zoom;
            let well = Bounds::new(
                point(px(below.origin.x.as_f32() + gutter), below.origin.y),
                size(px((below.size.width.as_f32() - gutter).max(1.0)), below.size.height),
            );
            paint_flat_rect(window, well, 3.0 * zoom, scaled_rgba(theme::STEEL_900, a));
            let text_box = Bounds::new(
                point(px(well.origin.x.as_f32() + 6.0 * zoom), px(well.origin.y.as_f32() + 4.0 * zoom)),
                size(
                    px((well.size.width.as_f32() - 12.0 * zoom).max(1.0)),
                    px((well.size.height.as_f32() - 8.0 * zoom).max(1.0)),
                ),
            );
            if !body.is_empty() {
                paint_text_block(
                    window,
                    cx,
                    &format!("{body}_"),
                    text_box,
                    11.0 * zoom,
                    theme::mono_font(FontWeight::NORMAL),
                    scaled_rgba(theme::SIG_ONE, a),
                    TextBlockAlign::Bottom,
                    true,
                );
            }
        }
        _ if !body.is_empty() => {
            paint_text_block(
                window,
                cx,
                body,
                below,
                11.5 * zoom,
                ui_font(),
                scaled_rgba(theme::INK_3, a),
                TextBlockAlign::Top,
                true,
            );
        }
        _ => {}
    }
}

/// Memory bus hub internals: crisp 32-bit internal backplane bar, device feed trace,
/// color-coded CPU bus lanes, and compact address-space legend.
#[allow(clippy::too_many_arguments)]
fn paint_memory_bus_hub(
    bounds: Bounds<Pixels>,
    node_size: Vec2,
    pins: &[VectorPinStub],
    zoom: f32,
    alpha: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let bx = bounds.origin.x.as_f32();
    let by = bounds.origin.y.as_f32();
    let nw = node_size.x.max(1.0);
    let nh = node_size.y.max(1.0);
    let sx = bounds.size.width.as_f32() / nw;
    let sy = bounds.size.height.as_f32() / nh;

    let spine_x = 58.0;
    let spine_w = 8.0;
    let spine_top = 28.0;
    let spine_bot = 136.0;

    // 1. Left `devices` feed trace into the vertical bus bar
    let dev_color = pins
        .iter()
        .find(|p| p.name == "devices")
        .map(|p| lead_hex(p.color_hex))
        .unwrap_or(theme::SIG_BUS);
    let dev_y = by + 32.0 * sy;
    paint_lead_segment(
        point(px(bx), px(dev_y)),
        point(px(bx + spine_x * sx), px(dev_y)),
        3.0 * zoom,
        dev_color,
        alpha,
        window,
    );
    paint_silk_text(
        window,
        cx,
        "devices",
        point(px(bx + 29.0 * sx), px(by + 44.0 * sy)),
        8.5,
        zoom,
        theme::mono_font(FontWeight::MEDIUM),
        scaled_rgba(theme::SILK_DIM, alpha),
        Some(bounds),
    );

    // 2. Vertical 32-bit internal bus backbone bar
    let bar = Bounds::new(
        point(px(bx + spine_x * sx), px(by + spine_top * sy)),
        size(px(spine_w * sx), px((spine_bot - spine_top) * sy)),
    );
    paint_flat_rect(window, bar, (2.0 * zoom).max(1.0), scaled_rgba(theme::STEEL_800, alpha));
    let core = Bounds::new(
        point(px(bx + (spine_x + 3.0) * sx), px(by + (spine_top + 2.0) * sy)),
        size(px(2.0 * sx), px((spine_bot - spine_top - 4.0) * sy)),
    );
    paint_flat_rect(window, core, (1.0 * zoom).max(0.5), scaled_rgba(theme::AMBER, alpha * 0.75));

    // 3. Compact address-map legend on the lower left
    let legend_rows = [
        ("0x0.. RAM", theme::INK_3),
        ("0x1.. CART", theme::INK_3),
        ("0x2.. SCR", theme::INK_3),
        ("0x3.. I/O", theme::INK_3),
    ];
    for (i, (text, col)) in legend_rows.iter().enumerate() {
        paint_silk_text(
            window,
            cx,
            *text,
            point(px(bx + 29.0 * sx), px(by + (74.0 + i as f32 * 14.0) * sy)),
            8.0,
            zoom,
            theme::mono_font(FontWeight::NORMAL),
            scaled_rgba(*col, alpha),
            Some(bounds),
        );
    }

    // 4. Right CPU bus lanes from spine to each CPU pin
    let spine_right = bx + (spine_x + spine_w) * sx;
    let right_edge = bx + bounds.size.width.as_f32();
    for pin in pins {
        if pin.name == "devices" {
            continue;
        }
        let py = by + pin.offset.y * sy;
        let col = lead_hex(pin.color_hex);
        paint_lead_segment(
            point(px(spine_right), px(py)),
            point(px(spine_right + 8.0 * sx), px(py)),
            (1.6 * zoom).max(0.9),
            col,
            alpha,
            window,
        );
        paint_lead_segment(
            point(px(right_edge - 8.0 * sx), px(py)),
            point(px(right_edge), px(py)),
            (1.6 * zoom).max(0.9),
            col,
            alpha,
            window,
        );
        let lane_center_x = (spine_right + right_edge) * 0.5;
        let lane_w = (right_edge - spine_right - 16.0 * sx).max(4.0);
        paint_fitted_silk_text(
            window,
            cx,
            &pin.name,
            point(px(lane_center_x), px(py)),
            lane_w,
            9.0,
            zoom,
            theme::mono_font(FontWeight::MEDIUM),
            scaled_rgba(theme::SILK_DIM, alpha),
            Some(bounds),
        );
    }
}

/// Keyboard node body: live pressed key cap + Doom code on the left, clearly separated
/// `BUS · bus[32]` vs `GATE · key[8]` interface tags on the right.
#[allow(clippy::too_many_arguments)]
fn paint_keyboard_panel(
    bounds: Bounds<Pixels>,
    node_size: Vec2,
    pins: &[VectorPinStub],
    body: &str,
    zoom: f32,
    alpha: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let bx = bounds.origin.x.as_f32();
    let by = bounds.origin.y.as_f32();
    let sx = bounds.size.width.as_f32() / node_size.x.max(1.0);
    let sy = bounds.size.height.as_f32() / node_size.y.max(1.0);

    // Left readout zone (`x = 8..126`, `y = 22..76`)
    let mut lines = body.lines();
    let primary = lines.next().unwrap_or("");
    let secondary = lines.next().unwrap_or("");
    let held = !primary.is_empty();
    let cap_center_x = bx + 66.0 * sx;
    let cap_center_y = by + (if secondary.is_empty() { 48.0 } else { 40.0 }) * sy;
    let cap_text = if held { primary } else { "–" };
    paint_key_cap_fitted(
        window,
        cx,
        point(px(cap_center_x), px(cap_center_y)),
        cap_text,
        Some(114.0 * sx),
        zoom,
        alpha,
        held,
    );
    if !secondary.is_empty() {
        paint_fitted_silk_text(
            window,
            cx,
            secondary,
            point(px(cap_center_x), px(by + 64.0 * sy)),
            116.0 * sx,
            9.5,
            zoom,
            theme::mono_font(FontWeight::MEDIUM),
            scaled_rgba(theme::AMBER, alpha),
            Some(bounds),
        );
    }

    // Vertical divider separating key display from BUS / GATE port rail
    paint_flat_rect(
        window,
        Bounds::new(
            point(px(bx + 128.0 * sx), px(by + 22.0 * sy)),
            size(px((1.0 * zoom).max(0.75)), px(52.0 * sy)),
        ),
        0.0,
        scaled_rgba(theme::STEEL_800, alpha),
    );

    // Horizontal divider between `BUS` (`y = 24`) and `GATE` (`y = 56`) sections
    paint_flat_rect(
        window,
        Bounds::new(
            point(px(bx + 132.0 * sx), px(by + 41.0 * sy)),
            size(px(70.0 * sx), px((1.0 * zoom).max(0.75))),
        ),
        0.0,
        scaled_rgba(theme::STEEL_800, alpha),
    );

    let bus_y = pins
        .iter()
        .find(|p| p.name == "bus")
        .map(|p| p.offset.y)
        .unwrap_or(24.0);
    let key_y = pins
        .iter()
        .find(|p| p.name == "key")
        .map(|p| p.offset.y)
        .unwrap_or(56.0);

    // Top row: BUS interface (`bus[32]`)
    let bus_badge = Bounds::new(
        point(px(bx + 133.0 * sx), px(by + (bus_y - 7.0) * sy)),
        size(px(26.0 * sx), px(14.0 * sy)),
    );
    paint_flat_rect(window, bus_badge, (2.5 * zoom).max(1.0), scaled_rgba(theme::STEEL_800, alpha));
    paint_silk_text(
        window,
        cx,
        "BUS",
        point(px(bx + 146.0 * sx), px(by + bus_y * sy)),
        7.5,
        zoom,
        theme::mono_font(FontWeight::BOLD),
        scaled_rgba(theme::AMBER, alpha),
        Some(bounds),
    );
    paint_silk_text(
        window,
        cx,
        "bus[32]",
        point(px(bx + 182.0 * sx), px(by + bus_y * sy)),
        8.5,
        zoom,
        theme::mono_font(FontWeight::MEDIUM),
        scaled_rgba(theme::SILK_DIM, alpha),
        Some(bounds),
    );

    // Bottom row: GATE interface (`key[8]`)
    let gate_badge = Bounds::new(
        point(px(bx + 133.0 * sx), px(by + (key_y - 7.0) * sy)),
        size(px(28.0 * sx), px(14.0 * sy)),
    );
    paint_flat_rect(window, gate_badge, (2.5 * zoom).max(1.0), scaled_rgba(theme::STEEL_800, alpha));
    paint_silk_text(
        window,
        cx,
        "GATE",
        point(px(bx + 147.0 * sx), px(by + key_y * sy)),
        7.5,
        zoom,
        theme::mono_font(FontWeight::BOLD),
        scaled_rgba(theme::SIG_ONE, alpha),
        Some(bounds),
    );
    paint_silk_text(
        window,
        cx,
        "key[8]",
        point(px(bx + 182.0 * sx), px(by + key_y * sy)),
        8.5,
        zoom,
        theme::mono_font(FontWeight::MEDIUM),
        scaled_rgba(theme::SILK_DIM, alpha),
        Some(bounds),
    );
}

/// The platform UI sans (body text on notes and device details).
fn ui_font() -> Font {
    font(".SystemUIFont")
}

/// Vertical placement of a [`paint_text_block`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum TextBlockAlign {
    Top,
    /// Newest lines stay visible (terminals): overflow is cut at the top.
    Bottom,
}

/// Left-aligned text inside `area`, clipped to it; `wrap` breaks lines at the area width.
#[allow(clippy::too_many_arguments)]
fn paint_text_block(
    window: &mut Window,
    cx: &mut App,
    text: &str,
    area: Bounds<Pixels>,
    font_px: f32,
    font: Font,
    color: Rgba,
    align: TextBlockAlign,
    wrap: bool,
) {
    if text.is_empty() || font_px < 1.5 {
        return;
    }
    let run = TextRun {
        len: text.len(),
        font,
        color: color.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let wrap_w = wrap.then_some(area.size.width);
    let Ok(lines) = window.text_system().shape_text(
        SharedString::from(text.to_string()),
        px(font_px),
        &[run],
        wrap_w,
        None,
    ) else {
        return;
    };
    let line_h = px(font_px * 1.35);
    let total: f32 = lines.iter().map(|l| l.size(line_h).height.as_f32()).sum();
    let avail = area.size.height.as_f32();
    let mut y = area.origin.y.as_f32()
        + match align {
            TextBlockAlign::Top => 0.0,
            TextBlockAlign::Bottom => (avail - total).min(0.0),
        };
    window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
        for line in &lines {
            let _ = line.paint(point(area.origin.x, px(y)), line_h, TextAlign::Left, None, window, cx);
            y += line.size(line_h).height.as_f32();
        }
    });
}

// ---------------------------------------------------------------------------
// Labels & Accent Helpers
// ---------------------------------------------------------------------------

pub fn dock_accent_hex(kind: &SchematicNodeKind) -> u32 {
    match kind {
        SchematicNodeKind::InputPort { .. }
        | SchematicNodeKind::OutputPort { .. }
        | SchematicNodeKind::InOutPort { .. }
        | SchematicNodeKind::Probe { .. } => theme::SIG_ONE,
        SchematicNodeKind::ClockSource { .. } => theme::AMBER,
        SchematicNodeKind::CustomComponent(_) => theme::PIN_GOLD,
        SchematicNodeKind::Device(_) => theme::PIN_GOLD,
        SchematicNodeKind::Editor { .. } | SchematicNodeKind::Note { .. } => theme::INK_3,
        SchematicNodeKind::Primitive(ck) => match ck {
            CellKind::Dff { .. }
            | CellKind::Dlatch
            | CellKind::Sram { .. }
            | CellKind::Rom { .. } => theme::AMBER,
            CellKind::Mux { .. } | CellKind::Add | CellKind::Sub => theme::PIN_GOLD,
            CellKind::Const(v) if v.to_u128() != Some(0) => theme::SIG_ONE,
            CellKind::Const(_) => theme::COPPER,
            _ => theme::STEEL_RIM_HI,
        },
    }
}

/// Single authoritative title for a DIP IC: prefers descriptive synthesized `label` (e.g. `DIVU32`,
/// `DFF pc`) over the generic cell type (`DIVU`, `DFF`) without ever drawing both overlapping.
pub fn dip_ic_authoritative_title(kind: &SchematicNodeKind, label: &str) -> String {
    let canonical = dip_ic_title(kind);
    if !label.is_empty()
        && (label == canonical
            || label.starts_with(&canonical)
            || matches!(
                kind,
                SchematicNodeKind::CustomComponent(_)
                    | SchematicNodeKind::Primitive(
                        CellKind::CustomInst { .. }
                            | CellKind::Sram { .. }
                            | CellKind::Rom { .. }
                            | CellKind::Bl16Core { .. }
                            | CellKind::BitPioCore { .. }
                            | CellKind::Mux { .. }
                    )
            ))
    {
        label.to_string()
    } else {
        canonical
    }
}

fn dip_ic_title(kind: &SchematicNodeKind) -> String {
    match kind {
        SchematicNodeKind::CustomComponent(cref) => cref.id.0.clone(),
        SchematicNodeKind::Primitive(ck) => match ck {
            CellKind::Dff { .. } => "DFF".into(),
            CellKind::Dlatch => "LATCH".into(),
            CellKind::Add => "ADD".into(),
            CellKind::Sub => "SUB".into(),
            CellKind::Mul => "MUL".into(),
            CellKind::Div => "DIV".into(),
            CellKind::DivU => "DIVU".into(),
            CellKind::Rem => "REM".into(),
            CellKind::RemU => "REMU".into(),
            CellKind::Shl => "SHL".into(),
            CellKind::Shr => "SHR".into(),
            CellKind::Sar => "SAR".into(),
            CellKind::Eq => "EQ".into(),
            CellKind::Lt => "LT".into(),
            CellKind::Ltu => "LTU".into(),
            CellKind::Sram { depth, width } => format!("RAM {depth}x{width}"),
            CellKind::Rom { width, .. } => format!("ROM x{width}"),
            CellKind::CustomInst { component_id, .. } => component_id.clone(),
            CellKind::Bl16Core { .. } => "BL-16".into(),
            CellKind::BitPioCore { .. } => "BitPIO".into(),
            _ => short_dock_glyph(kind).into(),
        },
        _ => short_dock_glyph(kind).into(),
    }
}

/// Short human-readable silkscreen label for parts bay cards and ghost previews.
pub fn short_dock_glyph(kind: &SchematicNodeKind) -> &'static str {
    match kind {
        SchematicNodeKind::InputPort { .. } => "IN",
        SchematicNodeKind::OutputPort { .. } => "OUT",
        SchematicNodeKind::InOutPort { .. } => "IO",
        SchematicNodeKind::ClockSource { .. } => "CLK",
        SchematicNodeKind::Probe { .. } => "PROBE",
        SchematicNodeKind::Device(d) => match d {
            bitlevel_core::DeviceKind::MemoryBus => "BUS",
            bitlevel_core::DeviceKind::Ram { .. } => "RAM",
            bitlevel_core::DeviceKind::Cartridge { .. } => "CART",
            bitlevel_core::DeviceKind::Screen { .. } => "SCREEN",
            bitlevel_core::DeviceKind::Terminal { .. } => "TERM",
            bitlevel_core::DeviceKind::Keyboard { .. } => "KBD",
            bitlevel_core::DeviceKind::Timer { .. } => "TIMER",
            bitlevel_core::DeviceKind::Speaker { .. } => "SPEAKER",
            bitlevel_core::DeviceKind::Control { .. } => "CTRL",
        },
        SchematicNodeKind::Editor { .. } => "EDITOR",
        SchematicNodeKind::Note { .. } => "NOTE",
        SchematicNodeKind::CustomComponent(cref) => match cref.id.0.as_str() {
            "ADD8" => "ADD8",
            "ALU8" => "ALU8",
            "REG8" => "REG8",
            _ => "IC",
        },
        SchematicNodeKind::Primitive(ck) => match ck {
            CellKind::Nand => "NAND",
            CellKind::Not => "NOT",
            CellKind::And => "AND",
            CellKind::Or => "OR",
            CellKind::Nor => "NOR",
            CellKind::Xor => "XOR",
            CellKind::Xnor => "XNOR",
            CellKind::Buf => "BUF",
            CellKind::TriBuf => "TRI",
            CellKind::Mux { .. } => "MUX2",
            CellKind::Dff { .. } => "DFF",
            CellKind::Dlatch => "LATCH",
            CellKind::Add => "ADD",
            CellKind::Sub => "SUB",
            CellKind::Sram { .. } => "SRAM",
            CellKind::Split { .. } => "SPLIT",
            CellKind::Concat => "JOIN",
            CellKind::Const(v) => {
                if v.to_u128() != Some(0) {
                    "VCC"
                } else {
                    "GND"
                }
            }
            CellKind::PullUp => "VCC",
            CellKind::PullDown => "GND",
            CellKind::Bl16Core { .. } => "BL16",
            CellKind::BitPioCore { .. } => "PIO",
            _ => "IC",
        },
    }
}

/// Owned display label for parts bay tiles (preserves custom IC IDs like `ADD8`, `ALU8`, `REG8`).
pub fn dock_tile_label(kind: &SchematicNodeKind) -> String {
    match kind {
        SchematicNodeKind::CustomComponent(cref) => cref.id.0.clone(),
        _ => short_dock_glyph(kind).to_string(),
    }
}

// ---------------------------------------------------------------------------
// Unit Tests (`use gpui_kit::*;` shadows `#[test]`, use full attribute path)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use bitlevel_core::ComponentRef;

    #[::core::prelude::v1::test]
    fn classifies_all_ansi_gates_io_and_dip_ics_distinctly() {
        assert_eq!(
            classify_silhouette(&SchematicNodeKind::Primitive(CellKind::And)),
            HardwareSilhouetteKind::And { inverted: false }
        );
        assert_eq!(
            classify_silhouette(&SchematicNodeKind::Primitive(CellKind::Nand)),
            HardwareSilhouetteKind::And { inverted: true }
        );
        assert_eq!(
            classify_silhouette(&SchematicNodeKind::Primitive(CellKind::Or)),
            HardwareSilhouetteKind::Or { inverted: false }
        );
        assert_eq!(
            classify_silhouette(&SchematicNodeKind::Primitive(CellKind::Nor)),
            HardwareSilhouetteKind::Or { inverted: true }
        );
        assert_eq!(
            classify_silhouette(&SchematicNodeKind::Primitive(CellKind::Xor)),
            HardwareSilhouetteKind::Xor { inverted: false }
        );
        assert_eq!(
            classify_silhouette(&SchematicNodeKind::Primitive(CellKind::Xnor)),
            HardwareSilhouetteKind::Xor { inverted: true }
        );
        assert_eq!(
            classify_silhouette(&SchematicNodeKind::Primitive(CellKind::Not)),
            HardwareSilhouetteKind::Not {
                inverted: true,
                tri_state: false
            }
        );
        assert_eq!(
            classify_silhouette(&SchematicNodeKind::Primitive(CellKind::TriBuf)),
            HardwareSilhouetteKind::Not {
                inverted: false,
                tri_state: true
            }
        );
        assert_eq!(
            classify_silhouette(&SchematicNodeKind::Primitive(CellKind::Mux {
                select_bits: 1
            })),
            HardwareSilhouetteKind::Mux
        );
        assert_eq!(
            classify_silhouette(&SchematicNodeKind::InputPort {
                name: "a".into(),
                width: 1,
                key: None,
            }),
            HardwareSilhouetteKind::InputSwitch
        );
        assert_eq!(
            classify_silhouette(&SchematicNodeKind::OutputPort {
                name: "y".into(),
                width: 1
            }),
            HardwareSilhouetteKind::OutputLamp
        );
        assert_eq!(
            classify_silhouette(&SchematicNodeKind::ClockSource { period_ticks: 2 }),
            HardwareSilhouetteKind::ClockOscillator
        );
        assert_eq!(
            classify_silhouette(&SchematicNodeKind::Primitive(CellKind::Const(
                LogicVec::ones(1)
            ))),
            HardwareSilhouetteKind::VoltageRail
        );
        assert_eq!(
            classify_silhouette(&SchematicNodeKind::CustomComponent(ComponentRef::new(
                "ALU8", 1
            ))),
            HardwareSilhouetteKind::DipIc
        );
    }

    #[::core::prelude::v1::test]
    fn normalized_vector_body_bounds_leave_room_for_bubbles_and_leads() {
        let kinds = [
            SchematicNodeKind::Primitive(CellKind::And),
            SchematicNodeKind::Primitive(CellKind::Nand),
            SchematicNodeKind::Primitive(CellKind::Or),
            SchematicNodeKind::Primitive(CellKind::Nor),
            SchematicNodeKind::Primitive(CellKind::Xor),
            SchematicNodeKind::Primitive(CellKind::Xnor),
            SchematicNodeKind::Primitive(CellKind::Not),
            SchematicNodeKind::Primitive(CellKind::Mux { select_bits: 1 }),
            SchematicNodeKind::Primitive(CellKind::Dff {
                async_reset: true,
                reset_value: LogicVec::zeros(1),
            }),
        ];
        for kind in &kinds {
            let (u0, v0, u1, v1) = normalized_body_bounds(kind);
            assert!(u0 > 0.0 && u0 < 0.25, "left lead inset for {kind:?}");
            assert!(u1 > u0 + 0.5 && u1 < 1.0, "right lead/bubble room for {kind:?}");
            assert!(v0 >= 0.0 && v1 <= 1.0 && v1 > v0 + 0.7);
        }
    }

    #[::core::prelude::v1::test]
    fn polyline_prefix_advances_monotonically_along_trace() {
        let poly = vec![
            point(px(0.0), px(0.0)),
            point(px(100.0), px(0.0)),
            point(px(100.0), px(100.0)),
        ];
        assert!(sample_polyline_prefix(&poly, 0.0).is_empty());
        let half = sample_polyline_prefix(&poly, 0.5);
        assert_eq!(half.len(), 2);
        assert!((half[1].x.as_f32() - 100.0).abs() < 1e-3);
        assert!((half[1].y.as_f32() - 0.0).abs() < 1e-3);
        let three_q = sample_polyline_prefix(&poly, 0.75);
        assert_eq!(three_q.len(), 3);
        assert!((three_q[2].y.as_f32() - 50.0).abs() < 1e-3);
        assert_eq!(sample_polyline_prefix(&poly, 1.0).len(), 3);

        // Pulse span 0.25..0.75 starts mid first segment and wraps the corner.
        let span = sample_polyline_span(&poly, 0.25, 0.75);
        assert_eq!(span.len(), 3);
        assert!((span[0].x.as_f32() - 50.0).abs() < 1e-3);
        assert!((span[1].x.as_f32() - 100.0).abs() < 1e-3 && span[1].y.as_f32().abs() < 1e-3);
        assert!((span[2].y.as_f32() - 50.0).abs() < 1e-3);
    }

    #[::core::prelude::v1::test]
    fn format_bus_pill_text_handles_hex_x_z_and_unknown() {
        assert_eq!(
            format_bus_pill_text(Some(&LogicVec::from_u64(0x5A, 8)), 8),
            "0x5A"
        );
        assert_eq!(
            format_bus_pill_text(Some(&LogicVec::unknown(4)), 4),
            "[4] X"
        );
        assert_eq!(
            format_bus_pill_text(Some(&LogicVec::high_z(8)), 8),
            "[8] Z"
        );
        assert_eq!(format_bus_pill_text(None, 16), "[16b]");
    }

    #[::core::prelude::v1::test]
    fn canonical_panel_prefix_and_authoritative_dip_titles() {
        use bitlevel_core::{DeviceKind, EditorLanguage};
        assert!(is_panel_kind(&SchematicNodeKind::Device(DeviceKind::MemoryBus)));
        assert!(is_panel_kind(&SchematicNodeKind::Editor {
            language: EditorLanguage::Verilog
        }));
        assert!(is_panel_kind(&SchematicNodeKind::Note {
            text: String::new()
        }));
        assert!(!is_panel_kind(&SchematicNodeKind::Primitive(CellKind::DivU)));

        assert_eq!(
            node_label_prefix(&SchematicNodeKind::Device(DeviceKind::Screen {
                base: 0,
                flip: 4
            })),
            "SCR"
        );
        assert_eq!(
            node_label_prefix(&SchematicNodeKind::Device(DeviceKind::Timer { base: 8 })),
            "TMR"
        );
        assert_eq!(
            dip_ic_authoritative_title(&SchematicNodeKind::Primitive(CellKind::DivU), "DIVU32"),
            "DIVU32"
        );
        assert_eq!(
            dip_ic_authoritative_title(&SchematicNodeKind::Primitive(CellKind::Add), "U1"),
            "ADD"
        );
    }

    #[::core::prelude::v1::test]
    fn text_shape_cache_key_quantizes_size_and_distinguishes_fonts() {
        let f_mono = theme::mono_font(FontWeight::MEDIUM);
        let f_disp = theme::display_font(FontWeight::SEMIBOLD);
        assert_ne!(font_key(&f_mono), font_key(&f_disp));
        assert_eq!(rgba_key(rgb(theme::SILK)), rgba_key(rgb(theme::SILK)));
        assert_ne!(rgba_key(rgb(theme::SILK)), rgba_key(rgb(theme::AMBER)));
        assert_eq!(shape_line_call_count(), 0);
    }

    #[::core::prelude::v1::test]
    fn zoom_text_px_is_smooth_and_monotonic_across_all_zooms() {
        let zooms = [0.15_f32, 0.25, 0.5, 0.79, 0.84, 0.86, 1.0, 1.5, 2.0, 2.75];
        let mut prev = 0.0_f32;
        for z in zooms {
            let sz = zoom_text_px(theme::T13, z).as_f32();
            assert!(
                sz >= prev,
                "zoom_text_px must be monotonically non-decreasing (zoom {z}: {sz} < {prev})"
            );
            assert!(
                (sz - (theme::T13 * z).max(1.5)).abs() < 1e-4,
                "zoom_text_px must scale linearly without threshold jumps at zoom {z}"
            );
            prev = sz;
        }
    }
}
