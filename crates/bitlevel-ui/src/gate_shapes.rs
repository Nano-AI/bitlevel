//! True vector ANSI hardware gate silhouettes (`PathBuilder`), tactile I/O switches & 3-layer
//! dome LEDs, crystal oscillators, voltage rail badges, Pin-1 notched DIP IC packages with gold
//! gull-wing leads, miniature vector dock icons, animated signal flow pulses, and inline
//! multi-bit bus value capsules.

use crate::theme;
use bitlevel_core::{CellKind, LogicBit, LogicVec, PortDir, SchematicNodeKind, Vec2};
use gpui_kit::*;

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
            live_color_hex: theme::SIG_LOW,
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

fn mono_font(weight: FontWeight) -> Font {
    Font {
        family: "Menlo".into(),
        features: FontFeatures::default(),
        fallbacks: None,
        weight,
        style: FontStyle::Normal,
    }
}

fn paint_silkscreen(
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
        px(center.y.as_f32() - font_size * 0.60),
    );
    let _ = line.paint(origin, px(font_size * 1.25), TextAlign::Left, None, window, cx);
}

fn paint_silkscreen_left(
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

fn paint_filled_and_stroked(
    bounds: Bounds<Pixels>,
    style: HardwareNodeStyle,
    trace: impl Fn(&mut PathBuilder, Bounds<Pixels>),
    window: &mut Window,
) {
    let stroke_w = (1.5 * style.zoom.clamp(0.65, 1.5)).max(1.1);
    let body_hex = if style.hovered {
        theme::BG_HOVER
    } else {
        theme::BG_CERAMIC
    };
    let rim_hex = if style.selected {
        theme::ACCENT_AMBER
    } else if style.live_is_high {
        style.live_color_hex
    } else if style.hovered {
        theme::BORDER_STRONG
    } else {
        theme::BORDER_RIM
    };

    // Selection or active-HIGH outer contour glow hugging the exact curved silhouette
    if style.selected {
        let mut halo = PathBuilder::stroke(px(stroke_w + 4.5));
        trace(&mut halo, bounds);
        if let Ok(path) = halo.build() {
            window.paint_path(path, scaled_rgba(theme::ACCENT_AMBER, 0.22 * style.alpha));
        }
    } else if style.live_is_high {
        let mut glow = PathBuilder::stroke(px(stroke_w + 3.0));
        trace(&mut glow, bounds);
        if let Ok(path) = glow.build() {
            window.paint_path(path, scaled_rgba(style.live_color_hex, 0.16 * style.alpha));
        }
    }

    // Matte ceramic body fill
    let mut fill_pb = PathBuilder::fill();
    trace(&mut fill_pb, bounds);
    if let Ok(path) = fill_pb.build() {
        window.paint_path(path, scaled_rgba(body_hex, style.alpha));
    }

    // Subtle upper metallic bevel sheen (inset 1px downward)
    let inner_bevel = Bounds::new(
        point(
            px(bounds.origin.x.as_f32()),
            px(bounds.origin.y.as_f32() + 1.0),
        ),
        bounds.size,
    );
    let mut bevel_pb = PathBuilder::stroke(px(0.9));
    trace(&mut bevel_pb, inner_bevel);
    if let Ok(path) = bevel_pb.build() {
        window.paint_path(path, scaled_rgba(0xFFFFFF, 0.06 * style.alpha));
    }

    // Crisp metallic perimeter stroke
    let mut rim_pb = PathBuilder::stroke(px(stroke_w));
    trace(&mut rim_pb, bounds);
    if let Ok(path) = rim_pb.build() {
        window.paint_path(path, scaled_rgba(rim_hex, style.alpha));
    }
}

fn paint_inversion_bubble(
    center: Point<Pixels>,
    radius: f32,
    style: HardwareNodeStyle,
    window: &mut Window,
) {
    let r = radius.clamp(2.2, 7.5);
    let rim_hex = if style.selected {
        theme::ACCENT_AMBER
    } else if style.live_is_high {
        style.live_color_hex
    } else {
        theme::BORDER_STRONG
    };
    window.paint_quad(quad(
        Bounds::new(
            point(px(center.x.as_f32() - r), px(center.y.as_f32() - r)),
            size(px(r * 2.0), px(r * 2.0)),
        ),
        px(r),
        scaled_rgba(theme::BG_CANVAS, style.alpha),
        px((1.5 * style.zoom.clamp(0.7, 1.4)).max(1.1)),
        scaled_rgba(rim_hex, style.alpha),
        BorderStyle::Solid,
    ));
}

fn paint_lead_segment(
    a: Point<Pixels>,
    b: Point<Pixels>,
    width: f32,
    color_hex: u32,
    alpha: f32,
    window: &mut Window,
) {
    let mut pb = PathBuilder::stroke(px(width.max(1.1)));
    pb.move_to(a);
    pb.line_to(b);
    if let Ok(path) = pb.build() {
        window.paint_path(path, scaled_rgba(color_hex, alpha));
    }
}

/// Paint metallic gold lead stubs connecting the outer edge of `bounds` to the silhouette body.
fn paint_gate_leads(
    bounds: Bounds<Pixels>,
    node_size: Vec2,
    pins: &[VectorPinStub],
    u_left_end: f32,
    u_right_start: f32,
    style: HardwareNodeStyle,
    window: &mut Window,
) {
    let lead_w = (1.8 * style.zoom.clamp(0.65, 1.4)).max(1.2);
    let w = node_size.x.max(1.0);
    let h = node_size.y.max(1.0);
    for pin in pins {
        let u = (pin.offset.x / w).clamp(0.0, 1.0);
        let v = (pin.offset.y / h).clamp(0.0, 1.0);
        let lead_col = if pin.color_hex == theme::SIG_HIGH || pin.color_hex == theme::SIG_BUS {
            pin.color_hex
        } else {
            theme::PIN_GOLD
        };
        if u <= 0.05 {
            paint_lead_segment(
                uv(bounds, 0.0, v),
                uv(bounds, u_left_end, v),
                lead_w,
                lead_col,
                style.alpha,
                window,
            );
        } else if u >= 0.95 {
            paint_lead_segment(
                uv(bounds, u_right_start, v),
                uv(bounds, 1.0, v),
                lead_w,
                lead_col,
                style.alpha,
                window,
            );
        } else if v >= 0.95 {
            // Bottom select pin (e.g. MUX `sel`)
            paint_lead_segment(
                uv(bounds, u, 0.85),
                uv(bounds, u, 1.0),
                lead_w,
                lead_col,
                style.alpha,
                window,
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Public Hardware Node Body Painters
// ---------------------------------------------------------------------------

/// Paint a scaled vector ANSI gate or hardware component silhouette inside `bounds` (body only,
/// without text labels — ideal for mini dock icons and translucent drag ghosts).
pub fn paint_hardware_node_body(
    kind: &SchematicNodeKind,
    bounds: Bounds<Pixels>,
    style: HardwareNodeStyle,
    window: &mut Window,
) {
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();
    let stroke_w = (1.5 * style.zoom.clamp(0.65, 1.4)).max(1.1);

    match classify_silhouette(kind) {
        HardwareSilhouetteKind::And { inverted } => {
            paint_filled_and_stroked(
                bounds,
                style,
                |pb, b| trace_and_contour(pb, b, inverted),
                window,
            );
            if inverted {
                let br = (w * 0.062).clamp(2.2, 6.5);
                paint_inversion_bubble(uv(bounds, 0.86, 0.50), br, style, window);
            }
        }
        HardwareSilhouetteKind::Or { inverted } => {
            paint_filled_and_stroked(
                bounds,
                style,
                |pb, b| trace_or_contour(pb, b, inverted, 0.0),
                window,
            );
            if inverted {
                let br = (w * 0.062).clamp(2.2, 6.5);
                paint_inversion_bubble(uv(bounds, 0.86, 0.50), br, style, window);
            }
        }
        HardwareSilhouetteKind::Xor { inverted } => {
            paint_filled_and_stroked(
                bounds,
                style,
                |pb, b| trace_or_contour(pb, b, inverted, 0.08),
                window,
            );
            // Detached double-curved back arc
            let arc_col = if style.selected {
                theme::ACCENT_AMBER
            } else if style.live_is_high {
                style.live_color_hex
            } else {
                theme::BORDER_STRONG
            };
            let mut arc = PathBuilder::stroke(px((1.7 * style.zoom.clamp(0.65, 1.4)).max(1.2)));
            arc.move_to(uv(bounds, 0.08, 0.10));
            arc.curve_to(uv(bounds, 0.08, 0.90), uv(bounds, 0.25, 0.50));
            if let Ok(path) = arc.build() {
                window.paint_path(path, scaled_rgba(arc_col, style.alpha));
            }
            if inverted {
                let br = (w * 0.060).clamp(2.2, 6.5);
                paint_inversion_bubble(uv(bounds, 0.87, 0.50), br, style, window);
            }
        }
        HardwareSilhouetteKind::Not {
            inverted,
            tri_state,
        } => {
            paint_filled_and_stroked(
                bounds,
                style,
                |pb, b| trace_not_contour(pb, b, inverted),
                window,
            );
            if inverted {
                let br = (w * 0.072).clamp(2.2, 6.5);
                paint_inversion_bubble(uv(bounds, 0.83, 0.50), br, style, window);
            }
            if tri_state {
                // Enable control pin stub entering bottom slant of triangle
                let lead_w = (1.6 * style.zoom.clamp(0.65, 1.4)).max(1.1);
                let mut en_pb = PathBuilder::stroke(px(lead_w));
                en_pb.move_to(uv(bounds, 0.0, 0.75));
                en_pb.line_to(uv(bounds, 0.44, 0.75));
                en_pb.line_to(uv(bounds, 0.44, 0.70));
                if let Ok(path) = en_pb.build() {
                    window.paint_path(path, scaled_rgba(theme::PIN_GOLD, style.alpha));
                }
            }
        }
        HardwareSilhouetteKind::Mux => {
            paint_filled_and_stroked(bounds, style, trace_mux_contour, window);
        }
        HardwareSilhouetteKind::InputSwitch => {
            let body = Bounds::new(
                uv(bounds, 0.02, 0.06),
                size(px(w * 0.92), px(h * 0.88)),
            );
            let r = (5.5 * style.zoom.clamp(0.65, 1.4)).max(3.0);
            if style.selected {
                window.paint_quad(quad(
                    Bounds::new(
                        point(px(body.origin.x.as_f32() - 3.0), px(body.origin.y.as_f32() - 3.0)),
                        size(
                            px(body.size.width.as_f32() + 6.0),
                            px(body.size.height.as_f32() + 6.0),
                        ),
                    ),
                    px(r + 2.0),
                    scaled_rgba(theme::ACCENT_AMBER, 0.16 * style.alpha),
                    px(1.5),
                    scaled_rgba(theme::ACCENT_AMBER, style.alpha),
                    BorderStyle::Solid,
                ));
            }
            let border_hex = if style.selected {
                theme::ACCENT_AMBER
            } else if style.live_is_high {
                style.live_color_hex
            } else if style.hovered {
                theme::BORDER_STRONG
            } else {
                theme::BORDER_RIM
            };
            window.paint_quad(quad(
                body,
                px(r),
                scaled_rgba(
                    if style.hovered {
                        theme::BG_HOVER
                    } else {
                        theme::BG_CERAMIC
                    },
                    style.alpha,
                ),
                px(stroke_w),
                scaled_rgba(border_hex, style.alpha),
                BorderStyle::Solid,
            ));

            // Recessed switch actuator well on left side
            let well_w = (body.size.width.as_f32() * 0.40).max(10.0);
            let pad = (3.0 * style.zoom.clamp(0.6, 1.3)).max(2.0);
            let well = Bounds::new(
                point(
                    px(body.origin.x.as_f32() + pad),
                    px(body.origin.y.as_f32() + pad),
                ),
                size(px(well_w), px((body.size.height.as_f32() - pad * 2.0).max(4.0))),
            );
            if style.live_is_high {
                window.paint_quad(quad(
                    Bounds::new(
                        point(px(well.origin.x.as_f32() - 2.0), px(well.origin.y.as_f32() - 2.0)),
                        size(
                            px(well.size.width.as_f32() + 4.0),
                            px(well.size.height.as_f32() + 4.0),
                        ),
                    ),
                    px(4.5),
                    scaled_rgba(style.live_color_hex, 0.24 * style.alpha),
                    px(0.0),
                    transparent_black(),
                    BorderStyle::Solid,
                ));
            }
            window.paint_quad(quad(
                well,
                px((3.5 * style.zoom.clamp(0.6, 1.3)).max(2.0)),
                scaled_rgba(
                    if style.live_is_high {
                        style.live_color_hex
                    } else {
                        theme::BG_RECESSED
                    },
                    style.alpha,
                ),
                px(1.0),
                scaled_rgba(
                    if style.live_is_high {
                        theme::SIG_HIGH_CORE
                    } else {
                        theme::BORDER_DEFAULT
                    },
                    style.alpha,
                ),
                BorderStyle::Solid,
            ));
            // Top specular highlight bar on raised active rocker
            if style.live_is_high && well.size.height.as_f32() >= 8.0 {
                window.paint_quad(fill(
                    Bounds::new(
                        point(
                            px(well.origin.x.as_f32() + 2.0),
                            px(well.origin.y.as_f32() + 1.5),
                        ),
                        size(px((well.size.width.as_f32() - 4.0).max(2.0)), px(1.5)),
                    ),
                    scaled_rgba(theme::SIG_HIGH_CORE, 0.70 * style.alpha),
                ));
            }
        }
        HardwareSilhouetteKind::OutputLamp => {
            let body = Bounds::new(
                uv(bounds, 0.06, 0.06),
                size(px(w * 0.92), px(h * 0.88)),
            );
            let r = (5.5 * style.zoom.clamp(0.65, 1.4)).max(3.0);
            if style.selected {
                window.paint_quad(quad(
                    Bounds::new(
                        point(px(body.origin.x.as_f32() - 3.0), px(body.origin.y.as_f32() - 3.0)),
                        size(
                            px(body.size.width.as_f32() + 6.0),
                            px(body.size.height.as_f32() + 6.0),
                        ),
                    ),
                    px(r + 2.0),
                    scaled_rgba(theme::ACCENT_AMBER, 0.16 * style.alpha),
                    px(1.5),
                    scaled_rgba(theme::ACCENT_AMBER, style.alpha),
                    BorderStyle::Solid,
                ));
            }
            let border_hex = if style.selected {
                theme::ACCENT_AMBER
            } else if style.live_is_high {
                style.live_color_hex
            } else if style.hovered {
                theme::BORDER_STRONG
            } else {
                theme::BORDER_RIM
            };
            window.paint_quad(quad(
                body,
                px(r),
                scaled_rgba(
                    if style.hovered {
                        theme::BG_HOVER
                    } else {
                        theme::BG_CERAMIC
                    },
                    style.alpha,
                ),
                px(stroke_w),
                scaled_rgba(border_hex, style.alpha),
                BorderStyle::Solid,
            ));

            // 3-layer physical Dome LED Lamp on the right
            let dome_d = (body.size.height.as_f32() * 0.62).clamp(8.0, 22.0);
            let dome_x = body.origin.x.as_f32() + body.size.width.as_f32() - dome_d - 4.5 * style.zoom.clamp(0.6, 1.3);
            let dome_y = body.origin.y.as_f32() + (body.size.height.as_f32() - dome_d) * 0.5;
            let lit = style.live_is_high
                || style.live_color_hex == theme::SIG_X
                || style.live_color_hex == theme::SIG_Z
                || style.live_color_hex == theme::SIG_BUS;

            // Layer 1: Outer atmospheric bloom + metallic bezel ring
            if lit {
                let bloom_pad = (dome_d * 0.30).max(2.5);
                window.paint_quad(quad(
                    Bounds::new(
                        point(px(dome_x - bloom_pad), px(dome_y - bloom_pad)),
                        size(px(dome_d + bloom_pad * 2.0), px(dome_d + bloom_pad * 2.0)),
                    ),
                    px((dome_d + bloom_pad * 2.0) * 0.5),
                    scaled_rgba(style.live_color_hex, 0.25 * style.alpha),
                    px(0.0),
                    transparent_black(),
                    BorderStyle::Solid,
                ));
            }
            let bezel_pad = 1.6;
            window.paint_quad(quad(
                Bounds::new(
                    point(px(dome_x - bezel_pad), px(dome_y - bezel_pad)),
                    size(px(dome_d + bezel_pad * 2.0), px(dome_d + bezel_pad * 2.0)),
                ),
                px((dome_d + bezel_pad * 2.0) * 0.5),
                scaled_rgba(theme::BG_VOID, style.alpha),
                px(1.2),
                scaled_rgba(theme::BORDER_STRONG, style.alpha),
                BorderStyle::Solid,
            ));

            // Layer 2: Translucent glass dome lens
            let lens_hex = if lit {
                style.live_color_hex
            } else {
                theme::LED_OFF_BG
            };
            let lens_rim = if lit {
                theme::SIG_HIGH_CORE
            } else {
                theme::LED_OFF_RIM
            };
            window.paint_quad(quad(
                Bounds::new(point(px(dome_x), px(dome_y)), size(px(dome_d), px(dome_d))),
                px(dome_d * 0.5),
                scaled_rgba(lens_hex, style.alpha),
                px(1.0),
                scaled_rgba(lens_rim, 0.55 * style.alpha),
                BorderStyle::Solid,
            ));

            // Layer 3: Bright core + offset curved-glass specular highlight dot
            if lit {
                let core_d = dome_d * 0.44;
                window.paint_quad(quad(
                    Bounds::new(
                        point(
                            px(dome_x + (dome_d - core_d) * 0.5),
                            px(dome_y + (dome_d - core_d) * 0.5),
                        ),
                        size(px(core_d), px(core_d)),
                    ),
                    px(core_d * 0.5),
                    scaled_rgba(theme::SIG_HIGH_CORE, 0.55 * style.alpha),
                    px(0.0),
                    transparent_black(),
                    BorderStyle::Solid,
                ));
            }
            let spec_d = (dome_d * 0.22).max(2.0);
            window.paint_quad(quad(
                Bounds::new(
                    point(px(dome_x + dome_d * 0.22), px(dome_y + dome_d * 0.18)),
                    size(px(spec_d), px(spec_d)),
                ),
                px(spec_d * 0.5),
                scaled_rgba(0xFFFFFF, if lit { 0.72 } else { 0.28 } * style.alpha),
                px(0.0),
                transparent_black(),
                BorderStyle::Solid,
            ));
        }
        HardwareSilhouetteKind::ClockOscillator => {
            let body = Bounds::new(
                uv(bounds, 0.04, 0.06),
                size(px(w * 0.88), px(h * 0.88)),
            );
            let r = (5.0 * style.zoom.clamp(0.65, 1.4)).max(3.0);
            if style.selected {
                window.paint_quad(quad(
                    Bounds::new(
                        point(px(body.origin.x.as_f32() - 3.0), px(body.origin.y.as_f32() - 3.0)),
                        size(
                            px(body.size.width.as_f32() + 6.0),
                            px(body.size.height.as_f32() + 6.0),
                        ),
                    ),
                    px(r + 2.0),
                    scaled_rgba(theme::ACCENT_AMBER, 0.18 * style.alpha),
                    px(1.5),
                    scaled_rgba(theme::ACCENT_AMBER, style.alpha),
                    BorderStyle::Solid,
                ));
            }
            // Brushed metal crystal oscillator package
            window.paint_quad(quad(
                body,
                px(r),
                scaled_rgba(theme::BG_CERAMIC, style.alpha),
                px(stroke_w),
                scaled_rgba(
                    if style.selected {
                        theme::ACCENT_AMBER
                    } else if style.live_is_high {
                        theme::SIG_HIGH
                    } else {
                        theme::BORDER_STRONG
                    },
                    style.alpha,
                ),
                BorderStyle::Solid,
            ));
            // Twin corner gold solder pads
            let pad_s = (3.0 * style.zoom.clamp(0.6, 1.3)).max(2.0);
            for (pu, pv) in [(0.11, 0.16), (0.11, 0.76)] {
                window.paint_quad(quad(
                    Bounds::new(uv(bounds, pu, pv), size(px(pad_s), px(pad_s))),
                    px(1.0),
                    scaled_rgba(theme::PIN_GOLD, 0.85 * style.alpha),
                    px(0.0),
                    transparent_black(),
                    BorderStyle::Solid,
                ));
            }
            // Crisp square-wave silkscreen glyph
            let wave_col = if style.live_is_high {
                theme::SIG_HIGH
            } else {
                theme::ACCENT_AMBER
            };
            let mut pb = PathBuilder::stroke(px((1.5 * style.zoom.clamp(0.65, 1.4)).max(1.1)));
            pb.move_to(uv(bounds, 0.20, 0.68));
            pb.line_to(uv(bounds, 0.30, 0.68));
            pb.line_to(uv(bounds, 0.30, 0.32));
            pb.line_to(uv(bounds, 0.44, 0.32));
            pb.line_to(uv(bounds, 0.44, 0.68));
            pb.line_to(uv(bounds, 0.56, 0.68));
            if let Ok(path) = pb.build() {
                window.paint_path(path, scaled_rgba(wave_col, style.alpha));
            }
            // Pulsing crystal LED dot top-right
            let dot = (4.2 * style.zoom.clamp(0.65, 1.3)).max(2.5);
            window.paint_quad(quad(
                Bounds::new(uv(bounds, 0.78, 0.20), size(px(dot), px(dot))),
                px(dot * 0.5),
                scaled_rgba(
                    if style.live_is_high {
                        theme::SIG_HIGH
                    } else {
                        theme::SIG_LOW
                    },
                    style.alpha,
                ),
                px(0.0),
                transparent_black(),
                BorderStyle::Solid,
            ));
        }
        HardwareSilhouetteKind::VoltageRail => {
            let is_high = match kind {
                SchematicNodeKind::Primitive(CellKind::Const(v)) => v.to_u128() != Some(0),
                SchematicNodeKind::Primitive(CellKind::PullUp) => true,
                _ => false,
            };
            let accent = if is_high {
                theme::SIG_HIGH
            } else {
                theme::TEXT_MUTED
            };
            let body = Bounds::new(
                uv(bounds, 0.06, 0.10),
                size(px(w * 0.84), px(h * 0.80)),
            );
            let r = (4.0 * style.zoom.clamp(0.65, 1.4)).max(2.5);
            window.paint_quad(quad(
                body,
                px(r),
                scaled_rgba(theme::BG_RECESSED, style.alpha),
                px(stroke_w),
                scaled_rgba(
                    if style.selected {
                        theme::ACCENT_AMBER
                    } else {
                        accent
                    },
                    style.alpha,
                ),
                BorderStyle::Solid,
            ));
            // Left power rail symbol (T-bar for +5V, stepped bars for GND)
            let mut rail = PathBuilder::stroke(px((1.4 * style.zoom.clamp(0.65, 1.4)).max(1.1)));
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
                window.paint_path(path, scaled_rgba(accent, style.alpha));
            }
        }
        HardwareSilhouetteKind::DipIc => {
            let inset_x = (w * 0.09).clamp(3.0, 9.0);
            let inset_y = (h * 0.04).clamp(1.5, 4.0);
            let body = Bounds::new(
                point(
                    px(bounds.origin.x.as_f32() + inset_x),
                    px(bounds.origin.y.as_f32() + inset_y),
                ),
                size(px((w - inset_x * 2.0).max(8.0)), px((h - inset_y * 2.0).max(8.0))),
            );
            let r = (3.5 * style.zoom.clamp(0.65, 1.4)).max(2.0);
            if style.selected {
                window.paint_quad(quad(
                    Bounds::new(
                        point(px(body.origin.x.as_f32() - 3.0), px(body.origin.y.as_f32() - 3.0)),
                        size(
                            px(body.size.width.as_f32() + 6.0),
                            px(body.size.height.as_f32() + 6.0),
                        ),
                    ),
                    px(r + 2.0),
                    scaled_rgba(theme::ACCENT_AMBER, 0.16 * style.alpha),
                    px(1.5),
                    scaled_rgba(theme::ACCENT_AMBER, style.alpha),
                    BorderStyle::Solid,
                ));
            }
            // Matte epoxy DIP ceramic body
            let border_hex = if style.selected {
                theme::ACCENT_AMBER
            } else if style.hovered {
                theme::BORDER_STRONG
            } else {
                theme::BORDER_RIM
            };
            window.paint_quad(quad(
                body,
                px(r),
                scaled_rgba(
                    if style.hovered {
                        theme::BG_HOVER
                    } else {
                        0x1E222A
                    },
                    style.alpha,
                ),
                px(stroke_w),
                scaled_rgba(border_hex, style.alpha),
                BorderStyle::Solid,
            ));

            // Half-circle Pin-1 orientation notch carved into top-center edge
            let notch_r = (body.size.width.as_f32() * 0.09).clamp(2.5, 6.5);
            let nx = body.origin.x.as_f32() + body.size.width.as_f32() * 0.5;
            let ny = body.origin.y.as_f32();
            let mut notch_fill = PathBuilder::fill();
            notch_fill.move_to(point(px(nx - notch_r), px(ny)));
            notch_fill.cubic_bezier_to(
                point(px(nx), px(ny + notch_r)),
                point(px(nx - notch_r), px(ny + notch_r * KAPPA)),
                point(px(nx - notch_r * KAPPA), px(ny + notch_r)),
            );
            notch_fill.cubic_bezier_to(
                point(px(nx + notch_r), px(ny)),
                point(px(nx + notch_r * KAPPA), px(ny + notch_r)),
                point(px(nx + notch_r), px(ny + notch_r * KAPPA)),
            );
            notch_fill.close();
            if let Ok(path) = notch_fill.build() {
                window.paint_path(path, scaled_rgba(theme::BG_CANVAS, style.alpha));
            }
            let mut notch_rim = PathBuilder::stroke(px(1.1));
            notch_rim.move_to(point(px(nx - notch_r), px(ny)));
            notch_rim.cubic_bezier_to(
                point(px(nx), px(ny + notch_r)),
                point(px(nx - notch_r), px(ny + notch_r * KAPPA)),
                point(px(nx - notch_r * KAPPA), px(ny + notch_r)),
            );
            notch_rim.cubic_bezier_to(
                point(px(nx + notch_r), px(ny)),
                point(px(nx + notch_r * KAPPA), px(ny + notch_r)),
                point(px(nx + notch_r), px(ny + notch_r * KAPPA)),
            );
            if let Ok(path) = notch_rim.build() {
                window.paint_path(path, scaled_rgba(border_hex, style.alpha));
            }

            // Pin-1 amber orientation dot at top-left
            let p1_d = (3.6 * style.zoom.clamp(0.6, 1.3)).max(2.0);
            window.paint_quad(quad(
                Bounds::new(
                    point(
                        px(body.origin.x.as_f32() + 4.5 * style.zoom.clamp(0.6, 1.3)),
                        px(body.origin.y.as_f32() + 4.5 * style.zoom.clamp(0.6, 1.3)),
                    ),
                    size(px(p1_d), px(p1_d)),
                ),
                px(p1_d * 0.5),
                scaled_rgba(theme::ACCENT_AMBER, 0.85 * style.alpha),
                px(0.0),
                transparent_black(),
                BorderStyle::Solid,
            ));

            // Tiny live activity LED at top-right of DIP package
            if body.size.width.as_f32() >= 28.0 {
                let led_d = (3.8 * style.zoom.clamp(0.6, 1.3)).max(2.0);
                window.paint_quad(quad(
                    Bounds::new(
                        point(
                            px(body.origin.x.as_f32() + body.size.width.as_f32() - led_d - 4.5 * style.zoom.clamp(0.6, 1.3)),
                            px(body.origin.y.as_f32() + 4.5 * style.zoom.clamp(0.6, 1.3)),
                        ),
                        size(px(led_d), px(led_d)),
                    ),
                    px(led_d * 0.5),
                    scaled_rgba(
                        if style.live_is_high {
                            style.live_color_hex
                        } else {
                            theme::SIG_LOW
                        },
                        style.alpha,
                    ),
                    px(0.0),
                    transparent_black(),
                    BorderStyle::Solid,
                ));
            }
        }
    }
}

/// Paint a full vector hardware node on the schematic canvas — gold IC legs/pin stubs,
/// curved ANSI silhouette or DIP IC body, tactile switches/lamps, clock chevron, and crisp
/// laser-etched silkscreen labels.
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
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    // 1. Paint metallic gold IC leads / pin stubs underneath the body
    match silhouette {
        HardwareSilhouetteKind::And { inverted } => {
            paint_gate_leads(
                bounds,
                node_size,
                pins,
                0.14,
                if inverted { 0.91 } else { 0.89 },
                style,
                window,
            );
        }
        HardwareSilhouetteKind::Or { inverted } => {
            paint_gate_leads(
                bounds,
                node_size,
                pins,
                0.19,
                if inverted { 0.91 } else { 0.90 },
                style,
                window,
            );
        }
        HardwareSilhouetteKind::Xor { inverted } => {
            paint_gate_leads(
                bounds,
                node_size,
                pins,
                0.16,
                if inverted { 0.92 } else { 0.90 },
                style,
                window,
            );
        }
        HardwareSilhouetteKind::Not { inverted, .. } => {
            paint_gate_leads(
                bounds,
                node_size,
                pins,
                0.14,
                if inverted { 0.89 } else { 0.86 },
                style,
                window,
            );
        }
        HardwareSilhouetteKind::Mux => {
            paint_gate_leads(bounds, node_size, pins, 0.14, 0.87, style, window);
        }
        HardwareSilhouetteKind::InputSwitch
        | HardwareSilhouetteKind::ClockOscillator
        | HardwareSilhouetteKind::VoltageRail => {
            paint_gate_leads(bounds, node_size, pins, 0.08, 0.90, style, window);
        }
        HardwareSilhouetteKind::OutputLamp => {
            paint_gate_leads(bounds, node_size, pins, 0.09, 0.94, style, window);
        }
        HardwareSilhouetteKind::DipIc => {
            // Gull-wing gold IC leads protruding left & right from the ceramic package
            let lead_w = (2.1 * style.zoom.clamp(0.65, 1.4)).max(1.3);
            let nw = node_size.x.max(1.0);
            let nh = node_size.y.max(1.0);
            for pin in pins {
                let u = (pin.offset.x / nw).clamp(0.0, 1.0);
                let v = (pin.offset.y / nh).clamp(0.0, 1.0);
                let col = if pin.color_hex == theme::SIG_HIGH || pin.color_hex == theme::SIG_BUS {
                    pin.color_hex
                } else {
                    theme::PIN_GOLD
                };
                if u <= 0.05 {
                    paint_lead_segment(
                        uv(bounds, 0.0, v),
                        uv(bounds, 0.10, v),
                        lead_w,
                        col,
                        style.alpha,
                        window,
                    );
                } else if u >= 0.95 {
                    paint_lead_segment(
                        uv(bounds, 0.90, v),
                        uv(bounds, 1.0, v),
                        lead_w,
                        col,
                        style.alpha,
                        window,
                    );
                }
            }
        }
    }

    // 2. Paint the main physical vector body
    paint_hardware_node_body(kind, bounds, style, window);

    // 3. Paint silkscreen markings, live readouts, and hardware sub-icons
    match silhouette {
        HardwareSilhouetteKind::And { .. }
        | HardwareSilhouetteKind::Or { .. }
        | HardwareSilhouetteKind::Xor { .. } => {
            let tag = short_dock_glyph(kind);
            let u_center = match silhouette {
                HardwareSilhouetteKind::Xor { .. } => 0.50,
                HardwareSilhouetteKind::Or { .. } => 0.46,
                _ => 0.44,
            };
            paint_silkscreen(
                window,
                cx,
                tag,
                uv(bounds, u_center, 0.46),
                9.5 * style.zoom,
                FontWeight::BOLD,
                scaled_rgba(theme::TEXT_PRIMARY, style.alpha),
            );
            if !label.is_empty() && style.zoom >= 0.72 {
                paint_silkscreen(
                    window,
                    cx,
                    label.to_string(),
                    uv(bounds, u_center, 0.74),
                    7.2 * style.zoom,
                    FontWeight::MEDIUM,
                    scaled_rgba(theme::TEXT_MUTED, style.alpha),
                );
            }
        }
        HardwareSilhouetteKind::Not { tri_state, .. } => {
            let tag = short_dock_glyph(kind);
            paint_silkscreen(
                window,
                cx,
                tag,
                uv(bounds, 0.36, 0.50),
                8.2 * style.zoom,
                FontWeight::BOLD,
                scaled_rgba(theme::TEXT_PRIMARY, style.alpha),
            );
            if tri_state && style.zoom >= 0.7 {
                paint_silkscreen(
                    window,
                    cx,
                    "EN",
                    uv(bounds, 0.24, 0.76),
                    6.8 * style.zoom,
                    FontWeight::SEMIBOLD,
                    scaled_rgba(theme::PIN_GOLD, style.alpha),
                );
            }
        }
        HardwareSilhouetteKind::Mux => {
            paint_silkscreen(
                window,
                cx,
                "MUX",
                uv(bounds, 0.52, 0.44),
                9.0 * style.zoom,
                FontWeight::BOLD,
                scaled_rgba(theme::TEXT_PRIMARY, style.alpha),
            );
            if style.zoom >= 0.65 {
                paint_silkscreen(
                    window,
                    cx,
                    "0",
                    uv(bounds, 0.24, 0.24),
                    7.6 * style.zoom,
                    FontWeight::SEMIBOLD,
                    scaled_rgba(theme::TEXT_SECONDARY, style.alpha),
                );
                paint_silkscreen(
                    window,
                    cx,
                    "1",
                    uv(bounds, 0.24, 0.64),
                    7.6 * style.zoom,
                    FontWeight::SEMIBOLD,
                    scaled_rgba(theme::TEXT_SECONDARY, style.alpha),
                );
                paint_silkscreen(
                    window,
                    cx,
                    "S",
                    uv(bounds, 0.50, 0.80),
                    7.6 * style.zoom,
                    FontWeight::BOLD,
                    scaled_rgba(theme::ACCENT_AMBER, style.alpha),
                );
            }
        }
        HardwareSilhouetteKind::InputSwitch => {
            let (name, width) = match kind {
                SchematicNodeKind::InputPort { name, width }
                | SchematicNodeKind::InOutPort { name, width, .. } => (name.as_str(), *width),
                _ => (label, 1),
            };
            // Value inside the rocker switch actuator on the left
            paint_silkscreen(
                window,
                cx,
                live_display_val.to_string(),
                uv(bounds, 0.23, 0.50),
                (if width > 1 { 7.6 } else { 10.5 }) * style.zoom,
                FontWeight::BOLD,
                scaled_rgba(
                    if style.live_is_high {
                        theme::TEXT_INVERSE
                    } else {
                        theme::TEXT_SECONDARY
                    },
                    style.alpha,
                ),
            );
            // Port name silkscreen on the right half
            paint_silkscreen(
                window,
                cx,
                name.to_string(),
                uv(bounds, 0.68, 0.50),
                9.5 * style.zoom,
                FontWeight::SEMIBOLD,
                scaled_rgba(theme::TEXT_PRIMARY, style.alpha),
            );
        }
        HardwareSilhouetteKind::OutputLamp => {
            let name = match kind {
                SchematicNodeKind::OutputPort { name, .. }
                | SchematicNodeKind::Probe { label: name } => name.as_str(),
                _ => label,
            };
            paint_silkscreen_left(
                window,
                cx,
                name.to_string(),
                point(
                    px(bounds.origin.x.as_f32() + w * 0.14),
                    px(bounds.origin.y.as_f32() + h * 0.14),
                ),
                9.0 * style.zoom,
                FontWeight::SEMIBOLD,
                scaled_rgba(theme::TEXT_PRIMARY, style.alpha),
            );
            paint_silkscreen_left(
                window,
                cx,
                live_display_val.to_string(),
                point(
                    px(bounds.origin.x.as_f32() + w * 0.14),
                    px(bounds.origin.y.as_f32() + h * 0.52),
                ),
                8.2 * style.zoom,
                FontWeight::BOLD,
                scaled_rgba(style.live_color_hex, style.alpha),
            );
        }
        HardwareSilhouetteKind::ClockOscillator => {
            paint_silkscreen(
                window,
                cx,
                "CLK",
                uv(bounds, 0.72, 0.54),
                9.0 * style.zoom,
                FontWeight::BOLD,
                scaled_rgba(theme::TEXT_PRIMARY, style.alpha),
            );
        }
        HardwareSilhouetteKind::VoltageRail => {
            let (rail_text, col) = match kind {
                SchematicNodeKind::Primitive(CellKind::Const(v)) => {
                    if v.width() == 1 {
                        if v.get(0) == LogicBit::One {
                            ("+5V", theme::SIG_HIGH)
                        } else {
                            ("GND", theme::TEXT_SECONDARY)
                        }
                    } else {
                        ("CONST", theme::ACCENT_AMBER)
                    }
                }
                SchematicNodeKind::Primitive(CellKind::PullUp) => ("+5V", theme::SIG_HIGH),
                _ => ("GND", theme::TEXT_SECONDARY),
            };
            paint_silkscreen(
                window,
                cx,
                rail_text,
                uv(bounds, 0.62, 0.50),
                8.8 * style.zoom,
                FontWeight::BOLD,
                scaled_rgba(col, style.alpha),
            );
        }
        HardwareSilhouetteKind::DipIc => {
            let title = dip_ic_title(kind);
            paint_silkscreen(
                window,
                cx,
                title,
                uv(bounds, 0.50, 0.44),
                9.6 * style.zoom,
                FontWeight::BOLD,
                scaled_rgba(theme::TEXT_PRIMARY, style.alpha),
            );
            if !label.is_empty() && h >= 36.0 * style.zoom.min(1.0) && style.zoom >= 0.68 {
                paint_silkscreen(
                    window,
                    cx,
                    label.to_string(),
                    uv(bounds, 0.50, 0.74),
                    7.4 * style.zoom,
                    FontWeight::MEDIUM,
                    scaled_rgba(theme::TEXT_MUTED, style.alpha),
                );
            }
            // Clock chevron `▷` on any `clk` input pin (e.g., DFF, REG8, SRAM)
            let nh = node_size.y.max(1.0);
            for pin in pins {
                if pin.dir == PortDir::Input && pin.name.eq_ignore_ascii_case("clk") {
                    let v = (pin.offset.y / nh).clamp(0.1, 0.9);
                    let mut chev = PathBuilder::stroke(px((1.3 * style.zoom.clamp(0.65, 1.4)).max(1.0)));
                    chev.move_to(uv(bounds, 0.10, v - 0.08));
                    chev.line_to(uv(bounds, 0.18, v));
                    chev.line_to(uv(bounds, 0.10, v + 0.08));
                    if let Ok(path) = chev.build() {
                        window.paint_path(path, scaled_rgba(theme::ACCENT_AMBER, style.alpha));
                    }
                }
            }
        }
    }
}

/// Paint a snapping translucent vector ghost silhouette directly on the canvas during
/// Dock-to-Canvas drag-and-drop.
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
        selected: true,
        hovered: false,
        live_color_hex: theme::ACCENT_AMBER,
        live_is_high: false,
        alpha: 0.72,
    };
    paint_hardware_node_body(kind, bounds, style, window);
    paint_silkscreen(
        window,
        cx,
        label.to_string(),
        uv(bounds, 0.50, 0.50),
        9.0 * zoom.clamp(0.75, 1.3),
        FontWeight::BOLD,
        scaled_rgba(theme::TEXT_PRIMARY, 0.85),
    );
}

/// Render a crisp miniature vector silhouette of any gate/IC right inside the floating
/// component dock tiles (`canvas(...)` backed by the exact same `PathBuilder` geometry!).
pub fn dock_gate_icon(kind: &SchematicNodeKind, icon_size: Size<Pixels>) -> AnyElement {
    let kind_owned = kind.clone();
    let accent_hex = dock_accent_hex(kind);

    canvas(
        |_, _, _| {},
        move |bounds, _, window, _cx| {
            let pad_x = 2.0;
            let pad_y = 2.0;
            let inner = Bounds::new(
                point(
                    px(bounds.origin.x.as_f32() + pad_x),
                    px(bounds.origin.y.as_f32() + pad_y),
                ),
                size(
                    px((bounds.size.width.as_f32() - pad_x * 2.0).max(8.0)),
                    px((bounds.size.height.as_f32() - pad_y * 2.0).max(8.0)),
                ),
            );
            // Tiny gold input/output pin stubs for immediate hardware readability
            let lead_w = 1.2;
            match classify_silhouette(&kind_owned) {
                HardwareSilhouetteKind::And { .. }
                | HardwareSilhouetteKind::Or { .. }
                | HardwareSilhouetteKind::Xor { .. } => {
                    paint_lead_segment(uv(inner, 0.0, 0.30), uv(inner, 0.16, 0.30), lead_w, theme::PIN_GOLD, 0.9, window);
                    paint_lead_segment(uv(inner, 0.0, 0.70), uv(inner, 0.16, 0.70), lead_w, theme::PIN_GOLD, 0.9, window);
                    paint_lead_segment(uv(inner, 0.88, 0.50), uv(inner, 1.0, 0.50), lead_w, theme::PIN_GOLD, 0.9, window);
                }
                HardwareSilhouetteKind::Not { .. } => {
                    paint_lead_segment(uv(inner, 0.0, 0.50), uv(inner, 0.14, 0.50), lead_w, theme::PIN_GOLD, 0.9, window);
                    paint_lead_segment(uv(inner, 0.86, 0.50), uv(inner, 1.0, 0.50), lead_w, theme::PIN_GOLD, 0.9, window);
                }
                HardwareSilhouetteKind::Mux => {
                    paint_lead_segment(uv(inner, 0.0, 0.30), uv(inner, 0.14, 0.30), lead_w, theme::PIN_GOLD, 0.9, window);
                    paint_lead_segment(uv(inner, 0.0, 0.70), uv(inner, 0.14, 0.70), lead_w, theme::PIN_GOLD, 0.9, window);
                    paint_lead_segment(uv(inner, 0.88, 0.50), uv(inner, 1.0, 0.50), lead_w, theme::PIN_GOLD, 0.9, window);
                    paint_lead_segment(uv(inner, 0.50, 0.86), uv(inner, 0.50, 1.0), lead_w, theme::ACCENT_AMBER, 0.9, window);
                }
                HardwareSilhouetteKind::DipIc => {
                    for v in [0.28, 0.50, 0.72] {
                        paint_lead_segment(uv(inner, 0.0, v), uv(inner, 0.11, v), lead_w, theme::PIN_GOLD, 0.9, window);
                        paint_lead_segment(uv(inner, 0.89, v), uv(inner, 1.0, v), lead_w, theme::PIN_GOLD, 0.9, window);
                    }
                }
                _ => {}
            }

            let style = HardwareNodeStyle {
                zoom: 0.72,
                selected: false,
                hovered: false,
                live_color_hex: accent_hex,
                live_is_high: matches!(
                    kind_owned,
                    SchematicNodeKind::Primitive(CellKind::Const(ref v)) if v.to_u128() != Some(0)
                ) || matches!(
                    kind_owned,
                    SchematicNodeKind::InputPort { .. } | SchematicNodeKind::OutputPort { .. } | SchematicNodeKind::ClockSource { .. }
                ),
                alpha: 1.0,
            };
            paint_hardware_node_body(&kind_owned, inner, style, window);
        },
    )
    .w(icon_size.width)
    .h(icon_size.height)
    .flex_shrink_0()
    .into_any_element()
}

// ---------------------------------------------------------------------------
// Animated Signal Flow Energy Pulses & Live Inline Multi-Bit Bus Readout Pills
// ---------------------------------------------------------------------------

/// Sample evenly-spaced traveling pulse positions & unit tangent vectors along a polyline
/// (`from -> to`), driven by `phase in [0, 1)`. Pure function for deterministic unit testing.
pub fn sample_polyline_pulses(points: &[Vec2], phase: f32, spacing: f32) -> Vec<(Vec2, Vec2)> {
    if points.len() < 2 || spacing <= 1.0 {
        return Vec::new();
    }
    let mut segs: Vec<(Vec2, Vec2, f32)> = Vec::with_capacity(points.len() - 1);
    let mut total_len = 0.0_f32;
    for pair in points.windows(2) {
        let dx = pair[1].x - pair[0].x;
        let dy = pair[1].y - pair[0].y;
        let len = (dx * dx + dy * dy).sqrt();
        if len > 0.5 {
            segs.push((pair[0], Vec2::new(dx / len, dy / len), len));
            total_len += len;
        }
    }
    if total_len < 12.0 {
        return Vec::new();
    }

    let p = phase.rem_euclid(1.0);
    let mut dist = p * spacing;
    let mut out = Vec::new();
    let mut seg_idx = 0usize;
    let mut seg_start = 0.0_f32;

    while dist < total_len && out.len() < 32 {
        while seg_idx + 1 < segs.len() && dist > seg_start + segs[seg_idx].2 {
            seg_start += segs[seg_idx].2;
            seg_idx += 1;
        }
        let (a, dir, _) = segs[seg_idx];
        let local = dist - seg_start;
        out.push((Vec2::new(a.x + dir.x * local, a.y + dir.y * local), dir));
        dist += spacing;
    }
    out
}

/// Paint luminous animated signal-energy capsules traveling along an active wire polyline (`from -> to`).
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
    let vec_pts: Vec<Vec2> = points
        .iter()
        .map(|p| Vec2::new(p.x.as_f32(), p.y.as_f32()))
        .collect();
    let spacing = (48.0 * zoom.clamp(0.7, 1.4)).max(28.0);
    let samples = sample_polyline_pulses(&vec_pts, phase, spacing);
    if samples.is_empty() {
        return;
    }

    let (glow_hex, core_hex) = if is_bus {
        (theme::ACCENT_AMBER, 0xFFE6B3)
    } else {
        (theme::SIG_HIGH, theme::SIG_HIGH_CORE)
    };
    let half_len = (4.2 * zoom.clamp(0.7, 1.4)).max(2.5);
    let stroke_core = (2.6 * zoom.clamp(0.7, 1.35)).max(1.8);
    let stroke_glow = stroke_core + 3.5;

    for (pos, dir) in samples {
        let p0 = point(px(pos.x - dir.x * half_len), px(pos.y - dir.y * half_len));
        let p1 = point(px(pos.x + dir.x * half_len), px(pos.y + dir.y * half_len));

        let mut glow_pb = PathBuilder::stroke(px(stroke_glow));
        glow_pb.move_to(p0);
        glow_pb.line_to(p1);
        if let Ok(path) = glow_pb.build() {
            window.paint_path(path, theme::rgba_hex(glow_hex, 0.32));
        }

        let mut core_pb = PathBuilder::stroke(px(stroke_core));
        core_pb.move_to(p0);
        core_pb.line_to(p1);
        if let Ok(path) = core_pb.build() {
            window.paint_path(path, rgb(core_hex));
        }
    }
}

/// Find the midpoint of the longest straight segment of a wire polyline (ideal anchor for inline
/// bus value pills).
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

/// Format a crisp numeric readout pill label for a multi-bit bus wire (e.g. `0x5A`, `42`, `0x0F`).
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

/// Paint a crisp live numeric bus readout pill directly onto the longest straight segment of a
/// multi-bit trace (`width > 1`).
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
    let z = zoom.clamp(0.75, 1.25);
    let font_sz = 8.4 * z;
    let pill_w = ((label.len() as f32) * font_sz * 0.64 + 10.0 * z).max(26.0 * z);
    let pill_h = 14.5 * z;
    let rect = Bounds::new(
        point(
            px(mid.x.as_f32() - pill_w * 0.5),
            px(mid.y.as_f32() - pill_h * 0.5),
        ),
        size(px(pill_w), px(pill_h)),
    );
    window.paint_quad(quad(
        rect,
        px(4.0 * z),
        rgb(theme::BG_RECESSED),
        px(1.0),
        rgb(accent_hex),
        BorderStyle::Solid,
    ));
    paint_silkscreen(
        window,
        cx,
        label.to_string(),
        mid,
        font_sz,
        FontWeight::BOLD,
        rgb(accent_hex),
    );
}

// ---------------------------------------------------------------------------
// Labels & Accent Helpers
// ---------------------------------------------------------------------------

pub fn dock_accent_hex(kind: &SchematicNodeKind) -> u32 {
    match kind {
        SchematicNodeKind::InputPort { .. }
        | SchematicNodeKind::OutputPort { .. }
        | SchematicNodeKind::InOutPort { .. }
        | SchematicNodeKind::Probe { .. } => theme::SIG_HIGH,
        SchematicNodeKind::ClockSource { .. } => theme::ACCENT_AMBER,
        SchematicNodeKind::CustomComponent(_) => theme::PIN_GOLD,
        SchematicNodeKind::Primitive(ck) => match ck {
            CellKind::Dff { .. } | CellKind::Dlatch | CellKind::Sram { .. } | CellKind::Rom { .. } => {
                theme::ACCENT_AMBER
            }
            CellKind::Mux { .. } | CellKind::Add | CellKind::Sub => theme::PIN_GOLD,
            CellKind::Const(v) if v.to_u128() != Some(0) => theme::SIG_HIGH,
            CellKind::Const(_) => theme::TEXT_SECONDARY,
            _ => theme::BORDER_STRONG,
        },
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
            CellKind::Shl => "SHL".into(),
            CellKind::Shr => "SHR".into(),
            CellKind::Sar => "SAR".into(),
            CellKind::Eq => "EQ".into(),
            CellKind::Lt => "LT".into(),
            CellKind::Ltu => "LTU".into(),
            CellKind::Split { .. } => "SPLIT".into(),
            CellKind::Concat => "CAT".into(),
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

/// Short human-readable silkscreen label for dock tiles and ghost previews.
pub fn short_dock_glyph(kind: &SchematicNodeKind) -> &'static str {
    match kind {
        SchematicNodeKind::InputPort { .. } => "IN",
        SchematicNodeKind::OutputPort { .. } => "OUT",
        SchematicNodeKind::InOutPort { .. } => "IO",
        SchematicNodeKind::ClockSource { .. } => "CLK",
        SchematicNodeKind::Probe { .. } => "PROBE",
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
            CellKind::Const(v) => {
                if v.to_u128() != Some(0) {
                    "+5V"
                } else {
                    "GND"
                }
            }
            CellKind::PullUp => "+5V",
            CellKind::PullDown => "GND",
            CellKind::Bl16Core { .. } => "BL16",
            CellKind::BitPioCore { .. } => "PIO",
            _ => "IC",
        },
    }
}

/// Owned display label for dock tiles (preserves custom IC IDs like `ADD8`, `ALU8`, `REG8`, etc.).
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
                width: 1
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
        // Inverted gates reserve extra right margin for the circular inversion bubble
        let (_, _, and_u1, _) =
            normalized_body_bounds(&SchematicNodeKind::Primitive(CellKind::And));
        let (_, _, nand_u1, _) =
            normalized_body_bounds(&SchematicNodeKind::Primitive(CellKind::Nand));
        assert!(nand_u1 < and_u1);
    }

    #[::core::prelude::v1::test]
    fn wire_energy_pulses_travel_forward_along_manhattan_polyline() {
        let poly = vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(100.0, 0.0),
            Vec2::new(100.0, 100.0),
        ];
        let p0 = sample_polyline_pulses(&poly, 0.1, 50.0);
        let p1 = sample_polyline_pulses(&poly, 0.3, 50.0);
        assert_eq!(p0.len(), 4);
        assert_eq!(p1.len(), 4);
        // First pulse moves monotonically along +X on the first horizontal segment
        assert!(p1[0].0.x > p0[0].0.x);
        assert!((p0[0].1.x - 1.0).abs() < 1e-4);
        // Later pulse travels downward along +Y on the second vertical segment
        assert!((p0[2].1.y - 1.0).abs() < 1e-4);
    }

    #[::core::prelude::v1::test]
    fn bus_pill_formats_live_hex_and_unknown_states() {
        let val = LogicVec::from_u64(0x5A, 8);
        assert_eq!(format_bus_pill_text(Some(&val), 8), "0x5A");
        assert_eq!(format_bus_pill_text(None, 8), "[8b]");
        let unk = LogicVec::unknown(4);
        assert_eq!(format_bus_pill_text(Some(&unk), 4), "[4] X");
    }
}
