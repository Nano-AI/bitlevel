//! Physical Solder-Mask Flight Bench hardware silhouettes (`PathBuilder` + `BoxShadow` +
//! `linear_gradient`), beveled rocker switches, DIP switch banks, rectangular backlit engraved
//! annunciator lamps, chamfered crystal oscillators, rail flags, chamfered Pin-1 DIP IC packages
//! with gold gull-wing leads, scalable KSP Parts Bay icons, edge-sweep prefix sampler, and
//! rectangular bus readout plates.
//!
//! Geometry rule: the ONLY circular geometry in this module is the ANSI gate inversion bubble
//! (`paint_inversion_bubble`) and the carved top half-moon notch on DIP IC packages.

use crate::materials::{self, LampState};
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

#[inline]
fn offset_bounds(b: Bounds<Pixels>, dx: f32, dy: f32) -> Bounds<Pixels> {
    Bounds::new(
        point(px(b.origin.x.as_f32() + dx), px(b.origin.y.as_f32() + dy)),
        b.size,
    )
}

/// Map a live hardware signal color + active flag to its corresponding [`LampState`].
pub fn lamp_state_for_style(style: HardwareNodeStyle) -> LampState {
    let lit = style.live_is_high
        || style.live_color_hex == theme::SIG_X
        || style.live_color_hex == theme::SIG_Z
        || style.live_color_hex == theme::AMBER
        || style.live_color_hex == theme::ACCENT_AMBER;
    if !lit {
        return LampState::Off;
    }
    if style.live_color_hex == theme::SIG_X {
        LampState::Red
    } else if style.live_color_hex == theme::SIG_Z {
        LampState::Ice
    } else if style.live_color_hex == theme::AMBER || style.live_color_hex == theme::ACCENT_AMBER {
        LampState::Amber
    } else {
        LampState::Green
    }
}

/// Paint engraved silkscreen text (1px recessed shadow in `SHADOW_INK@0.80` beneath `color`).
/// Enforces the `>= 11px` floor (`theme::T11`); hides text when `zoom < 0.6` instead of shrinking.
#[allow(clippy::too_many_arguments)]
fn paint_engraved_text(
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
    if s.is_empty() || zoom < 0.60 {
        return;
    }
    let font_size = (base_px * zoom).max(theme::T11);
    let shadow_col = theme::rgba_hex(theme::SHADOW_INK, 0.80 * color.a);

    let shadow_run = TextRun {
        len: s.len(),
        font: font.clone(),
        color: shadow_col.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let main_run = TextRun {
        len: s.len(),
        font,
        color: color.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };

    let shaped_shadow =
        window
            .text_system()
            .shape_line(s.clone(), px(font_size), &[shadow_run], None);
    let shaped_main = window
        .text_system()
        .shape_line(s, px(font_size), &[main_run], None);

    let origin = point(
        px(center.x.as_f32() - shaped_main.width.as_f32() * 0.5),
        px(center.y.as_f32() - font_size * 0.58),
    );
    let shadow_origin = point(origin.x, px(origin.y.as_f32() + 1.0));
    let line_h = px(font_size * 1.25);

    let mask = clip.map(|bounds| ContentMask { bounds });
    if mask.is_some() {
        window.with_content_mask(mask, |window| {
            let _ = shaped_shadow.paint(shadow_origin, line_h, TextAlign::Left, None, window, cx);
            let _ = shaped_main.paint(origin, line_h, TextAlign::Left, None, window, cx);
        });
    } else {
        let _ = shaped_shadow.paint(shadow_origin, line_h, TextAlign::Left, None, window, cx);
        let _ = shaped_main.paint(origin, line_h, TextAlign::Left, None, window, cx);
    }
}

/// Paint grounded Flush drop shadows under a rectangular/chamfered part chassis.
fn paint_flush_shadow(
    window: &mut Window,
    body: Bounds<Pixels>,
    radius: f32,
    style: HardwareNodeStyle,
) {
    let z = style.zoom.clamp(0.5, 2.0);
    let mut shadows = vec![
        BoxShadow::new(
            px(0.0),
            px(1.0 * z),
            scaled_rgba(theme::SHADOW_INK, 0.90 * style.alpha).into(),
        )
        .blur_radius(px(0.0)),
        BoxShadow::new(
            px(1.5 * z),
            px(3.0 * z),
            scaled_rgba(theme::SHADOW_INK, 0.55 * style.alpha).into(),
        )
        .blur_radius(px(6.0 * z)),
    ];
    if style.selected {
        shadows.push(
            BoxShadow::new(
                px(0.0),
                px(0.0),
                scaled_rgba(theme::AMBER, 0.40 * style.alpha).into(),
            )
            .blur_radius(px(8.0 * z)),
        );
    } else if style.live_is_high {
        shadows.push(
            BoxShadow::new(
                px(0.0),
                px(0.0),
                scaled_rgba(style.live_color_hex, 0.32 * style.alpha).into(),
            )
            .blur_radius(px(6.0 * z)),
        );
    }
    window.paint_drop_shadows(body, Corners::all(px(radius)), &shadows);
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

/// Paint a curved ceramic ANSI gate body with grounded offset drop silhouette, vertical
/// molded linear gradient, clipped top-45% specular catchlight rim, live/selection glow, and
/// metallic perimeter stroke.
fn paint_filled_and_stroked(
    bounds: Bounds<Pixels>,
    style: HardwareNodeStyle,
    trace: impl Fn(&mut PathBuilder, Bounds<Pixels>),
    window: &mut Window,
) {
    let z = style.zoom.clamp(0.55, 1.8);
    let stroke_w = (1.5 * z).max(1.1);
    let (top_hex, bot_hex) = if style.hovered {
        (0x323842, 0x22262E)
    } else {
        (0x2A2F37, 0x1C2026)
    };
    let rim_hex = if style.selected {
        theme::AMBER
    } else if style.live_is_high {
        style.live_color_hex
    } else if style.hovered {
        theme::STEEL_RIM_HI
    } else {
        theme::STEEL_500
    };

    // 1. Grounded drop silhouette offset by (1.5, 3.0) * zoom
    let shadow_bounds = offset_bounds(bounds, 1.5 * z, 3.0 * z);
    let mut shadow_pb = PathBuilder::fill();
    trace(&mut shadow_pb, shadow_bounds);
    if let Ok(path) = shadow_pb.build() {
        window.paint_path(path, scaled_rgba(theme::SHADOW_INK, 0.48 * style.alpha));
    }

    // 2. Selection or live-HIGH soft contour aura (hugging the curved silhouette — no circles!)
    if style.selected {
        let mut halo = PathBuilder::stroke(px(stroke_w + 4.5));
        trace(&mut halo, bounds);
        if let Ok(path) = halo.build() {
            window.paint_path(path, scaled_rgba(theme::AMBER, 0.28 * style.alpha));
        }
    } else if style.live_is_high {
        let mut glow = PathBuilder::stroke(px(stroke_w + 4.0));
        trace(&mut glow, bounds);
        if let Ok(path) = glow.build() {
            window.paint_path(path, scaled_rgba(style.live_color_hex, 0.30 * style.alpha));
        }
    }

    // 3. Molded ceramic body with top-to-bottom linear gradient
    let mut fill_pb = PathBuilder::fill();
    trace(&mut fill_pb, bounds);
    if let Ok(path) = fill_pb.build() {
        window.paint_path(
            path,
            linear_gradient(
                180.0,
                linear_color_stop(scaled_rgba(top_hex, style.alpha), 0.0),
                linear_color_stop(scaled_rgba(bot_hex, style.alpha), 1.0),
            ),
        );
    }

    // 4. Perimeter metallic stroke
    let mut rim_pb = PathBuilder::stroke(px(stroke_w));
    trace(&mut rim_pb, bounds);
    if let Ok(path) = rim_pb.build() {
        window.paint_path(path, scaled_rgba(rim_hex, style.alpha));
    }

    // 5. Clipped top-45% specular bevel catchlight along upper contour edge
    let top_clip = Bounds::new(
        bounds.origin,
        size(bounds.size.width, px(bounds.size.height.as_f32() * 0.45)),
    );
    let inset_b = offset_bounds(bounds, 0.0, 1.0);
    window.with_content_mask(Some(ContentMask { bounds: top_clip }), |window| {
        let mut bevel_pb = PathBuilder::stroke(px(1.0));
        trace(&mut bevel_pb, inset_b);
        if let Ok(path) = bevel_pb.build() {
            window.paint_path(path, scaled_rgba(0xFFFFFF, 0.12 * style.alpha));
        }
    });
}

/// ANSI gate inversion bubble — the sole circular notation permitted on the board.
fn paint_inversion_bubble(
    center: Point<Pixels>,
    radius: f32,
    style: HardwareNodeStyle,
    window: &mut Window,
) {
    let r = radius.clamp(2.2, 7.5);
    let rim_hex = if style.selected {
        theme::AMBER
    } else if style.live_is_high {
        style.live_color_hex
    } else {
        theme::STEEL_RIM_HI
    };
    let bubble_bounds = Bounds::new(
        point(px(center.x.as_f32() - r), px(center.y.as_f32() - r)),
        size(px(r * 2.0), px(r * 2.0)),
    );
    // Subtle drop shadow under inversion bubble
    window.paint_quad(quad(
        offset_bounds(bubble_bounds, 1.0, 2.0),
        px(r),
        scaled_rgba(theme::SHADOW_INK, 0.40 * style.alpha),
        px(0.0),
        transparent_black(),
        BorderStyle::Solid,
    ));
    window.paint_quad(quad(
        bubble_bounds,
        px(r),
        scaled_rgba(theme::MASK_DEEP, style.alpha),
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
    let mut pb = PathBuilder::stroke(px(width.max(1.2)));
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
    let lead_w = (2.0 * style.zoom.clamp(0.65, 1.4)).max(1.3);
    let w = node_size.x.max(1.0);
    let h = node_size.y.max(1.0);
    for pin in pins {
        let u = (pin.offset.x / w).clamp(0.0, 1.0);
        let v = (pin.offset.y / h).clamp(0.0, 1.0);
        let lead_col = if pin.color_hex == theme::SIG_ONE || pin.color_hex == theme::SIG_BUS {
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

/// Build an 8-point polygon for a DIP IC with a 45° chamfer ONLY at the Pin-1 top-left corner.
fn dip_pin1_chamfer_polygon(b: Bounds<Pixels>, chamfer: f32) -> [Point<Pixels>; 5] {
    let x0 = b.origin.x.as_f32();
    let y0 = b.origin.y.as_f32();
    let x1 = x0 + b.size.width.as_f32();
    let y1 = y0 + b.size.height.as_f32();
    let c = chamfer.clamp(2.0, (b.size.width.as_f32() * 0.25).min(b.size.height.as_f32() * 0.25));
    [
        point(px(x0 + c), px(y0)),
        point(px(x1), px(y0)),
        point(px(x1), px(y1)),
        point(px(x0), px(y1)),
        point(px(x0), px(y0 + c)),
    ]
}

// ---------------------------------------------------------------------------
// Public Hardware Node Body Painters
// ---------------------------------------------------------------------------

/// Paint a scaled physical vector ANSI gate or hardware component silhouette inside `bounds`
/// (body only, without text labels — used for KSP Parts Bay cards and snapping drag ghosts).
pub fn paint_hardware_node_body(
    kind: &SchematicNodeKind,
    bounds: Bounds<Pixels>,
    style: HardwareNodeStyle,
    window: &mut Window,
) {
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();
    let z = style.zoom.clamp(0.55, 1.8);
    let stroke_w = (1.5 * z).max(1.1);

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
            let arc_col = if style.selected {
                theme::AMBER
            } else if style.live_is_high {
                style.live_color_hex
            } else {
                theme::STEEL_RIM_HI
            };
            let mut arc = PathBuilder::stroke(px((1.7 * z).max(1.2)));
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
                let lead_w = (1.6 * z).max(1.1);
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
            let width_bits = match kind {
                SchematicNodeKind::InputPort { width, .. }
                | SchematicNodeKind::InOutPort { width, .. } => *width,
                _ => 1,
            };
            let body = Bounds::new(uv(bounds, 0.02, 0.06), size(px(w * 0.92), px(h * 0.88)));
            let r = (3.0 * z).max(2.0);
            paint_flush_shadow(window, body, r, style);

            let border_hex = if style.selected {
                theme::AMBER
            } else if style.live_is_high {
                theme::SIG_ONE
            } else if style.hovered {
                theme::STEEL_RIM_HI
            } else {
                theme::STEEL_500
            };

            // Raised gunmetal switch housing
            window.paint_quad(quad(
                body,
                px(r),
                linear_gradient(
                    180.0,
                    linear_color_stop(
                        scaled_rgba(if style.hovered { theme::STEEL_600 } else { theme::STEEL_700 }, style.alpha),
                        0.0,
                    ),
                    linear_color_stop(scaled_rgba(theme::STEEL_800, style.alpha), 1.0),
                ),
                px(stroke_w),
                scaled_rgba(border_hex, style.alpha),
                BorderStyle::Solid,
            ));

            // 1px top specular catchlight on steel housing
            if body.size.width.as_f32() > 8.0 {
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(body.origin.x.as_f32() + 2.0), px(body.origin.y.as_f32() + 1.0)),
                        size(px(body.size.width.as_f32() - 4.0), px(1.0)),
                    ),
                    scaled_rgba(theme::STEEL_RIM_HI, 0.55 * style.alpha),
                ));
            }

            let pad = (3.0 * z).max(2.0);
            if width_bits <= 1 {
                // 1-bit physical beveled rocker paddle occupying the left 46%
                let paddle_w = (body.size.width.as_f32() * 0.44).max(12.0);
                let well = Bounds::new(
                    point(px(body.origin.x.as_f32() + pad), px(body.origin.y.as_f32() + pad)),
                    size(px(paddle_w), px((body.size.height.as_f32() - pad * 2.0).max(6.0))),
                );
                // Recessed bezel well
                window.paint_quad(quad(
                    well,
                    px(2.0),
                    scaled_rgba(theme::STEEL_950, style.alpha),
                    px(1.0),
                    scaled_rgba(theme::STEEL_500, style.alpha),
                    BorderStyle::Solid,
                ));

                // Sculpted two-tone rocker paddle (tilted gradient swaps on/off!)
                let inner = Bounds::new(
                    point(px(well.origin.x.as_f32() + 1.5), px(well.origin.y.as_f32() + 1.5)),
                    size(
                        px((well.size.width.as_f32() - 3.0).max(4.0)),
                        px((well.size.height.as_f32() - 3.0).max(4.0)),
                    ),
                );
                let (top_c, bot_c) = if style.live_is_high {
                    (0x1C3A29, 0x264A36)
                } else {
                    (theme::STEEL_600, theme::STEEL_900)
                };
                window.paint_quad(quad(
                    inner,
                    px(1.5),
                    linear_gradient(
                        180.0,
                        linear_color_stop(scaled_rgba(top_c, style.alpha), 0.0),
                        linear_color_stop(scaled_rgba(bot_c, style.alpha), 1.0),
                    ),
                    px(1.0),
                    scaled_rgba(
                        if style.live_is_high {
                            theme::SIG_ONE
                        } else {
                            theme::STEEL_500
                        },
                        style.alpha,
                    ),
                    BorderStyle::Solid,
                ));

                // Horizontal tactile fulcrum ridge across the center of the rocker
                let mid_y = inner.origin.y.as_f32() + inner.size.height.as_f32() * 0.5;
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(inner.origin.x.as_f32() + 2.0), px(mid_y)),
                        size(px((inner.size.width.as_f32() - 4.0).max(2.0)), px(1.0)),
                    ),
                    scaled_rgba(theme::SHADOW_INK, 0.55 * style.alpha),
                ));

                // ON state: 3px luminous SIG_ONE bar along the paddle's inner right edge
                let bar_w = (3.0 * z).clamp(2.0, 4.0);
                let bar_bounds = Bounds::new(
                    point(
                        px(inner.origin.x.as_f32() + inner.size.width.as_f32() - bar_w - 1.0),
                        px(inner.origin.y.as_f32() + 2.0),
                    ),
                    size(px(bar_w), px((inner.size.height.as_f32() - 4.0).max(2.0))),
                );
                window.paint_quad(quad(
                    bar_bounds,
                    px(1.0),
                    scaled_rgba(
                        if style.live_is_high {
                            theme::SIG_ONE
                        } else {
                            theme::LAMP_OFF
                        },
                        style.alpha,
                    ),
                    px(0.0),
                    transparent_black(),
                    BorderStyle::Solid,
                ));
            } else {
                // Multi-bit DIP switch well / thumbwheel recessed plate
                let well = Bounds::new(
                    point(px(body.origin.x.as_f32() + pad), px(body.origin.y.as_f32() + pad)),
                    size(
                        px((body.size.width.as_f32() * 0.52).max(14.0)),
                        px((body.size.height.as_f32() - pad * 2.0).max(6.0)),
                    ),
                );
                window.paint_quad(quad(
                    well,
                    px(2.0),
                    scaled_rgba(theme::STEEL_950, style.alpha),
                    px(1.0),
                    scaled_rgba(theme::STEEL_500, style.alpha),
                    BorderStyle::Solid,
                ));
            }
        }
        HardwareSilhouetteKind::OutputLamp => {
            let body = Bounds::new(uv(bounds, 0.06, 0.06), size(px(w * 0.92), px(h * 0.88)));
            let r = (3.0 * z).max(2.0);
            paint_flush_shadow(window, body, r, style);

            let border_hex = if style.selected {
                theme::AMBER
            } else if style.live_is_high {
                style.live_color_hex
            } else if style.hovered {
                theme::STEEL_RIM_HI
            } else {
                theme::STEEL_500
            };

            // Beveled gunmetal annunciator housing
            window.paint_quad(quad(
                body,
                px(r),
                linear_gradient(
                    180.0,
                    linear_color_stop(
                        scaled_rgba(if style.hovered { theme::STEEL_600 } else { theme::STEEL_700 }, style.alpha),
                        0.0,
                    ),
                    linear_color_stop(scaled_rgba(theme::STEEL_800, style.alpha), 1.0),
                ),
                px(stroke_w),
                scaled_rgba(border_hex, style.alpha),
                BorderStyle::Solid,
            ));

            // 1px top specular catchlight
            if body.size.width.as_f32() > 8.0 {
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(body.origin.x.as_f32() + 2.0), px(body.origin.y.as_f32() + 1.0)),
                        size(px(body.size.width.as_f32() - 4.0), px(1.0)),
                    ),
                    scaled_rgba(theme::STEEL_RIM_HI, 0.55 * style.alpha),
                ));
            }

            // Rectangular backlit annunciator lens inside housing (NO circular dome LEDs!)
            let pad = (3.5 * z).clamp(2.0, 5.0);
            let lens = Bounds::new(
                point(px(body.origin.x.as_f32() + pad), px(body.origin.y.as_f32() + pad)),
                size(
                    px((body.size.width.as_f32() - pad * 2.0).max(6.0)),
                    px((body.size.height.as_f32() - pad * 2.0).max(6.0)),
                ),
            );
            let lamp_state = lamp_state_for_style(style);
            let (top_hex, bot_hex, glow_hex) = materials::lamp_palette(lamp_state);
            let lit = lamp_state != LampState::Off;
            if lit {
                let bloom = [BoxShadow::new(
                    px(0.0),
                    px(0.0),
                    scaled_rgba(glow_hex, 0.42 * style.alpha).into(),
                )
                .blur_radius(px(12.0 * z))];
                window.paint_drop_shadows(lens, Corners::all(px(2.0)), &bloom);
            }
            window.paint_quad(quad(
                lens,
                px(2.0),
                linear_gradient(
                    180.0,
                    linear_color_stop(scaled_rgba(top_hex, style.alpha), 0.0),
                    linear_color_stop(scaled_rgba(bot_hex, style.alpha), 1.0),
                ),
                px(1.0),
                scaled_rgba(if lit { top_hex } else { theme::STEEL_500 }, style.alpha),
                BorderStyle::Solid,
            ));
            if lit && lens.size.width.as_f32() > 6.0 {
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(lens.origin.x.as_f32() + 2.0), px(lens.origin.y.as_f32() + 1.5)),
                        size(px((lens.size.width.as_f32() - 4.0).max(2.0)), px(1.0)),
                    ),
                    scaled_rgba(0xFFFFFF, 0.45 * style.alpha),
                ));
            }
        }
        HardwareSilhouetteKind::ClockOscillator => {
            let body = Bounds::new(uv(bounds, 0.04, 0.06), size(px(w * 0.88), px(h * 0.88)));
            let chamfer = (5.0 * z).clamp(2.5, 7.0);
            paint_flush_shadow(window, body, 2.0, style);

            let border_hex = if style.selected {
                theme::AMBER
            } else if style.live_is_high {
                theme::SIG_ONE
            } else {
                theme::STEEL_RIM_HI
            };

            // Chamfered brushed-metal crystal oscillator can
            materials::paint_chamfer_rect(
                window,
                body,
                chamfer,
                linear_gradient(
                    180.0,
                    linear_color_stop(scaled_rgba(0x313740, style.alpha), 0.0),
                    linear_color_stop(scaled_rgba(0x1E2228, style.alpha), 1.0),
                ),
                Some((stroke_w, scaled_rgba(border_hex, style.alpha))),
            );

            // Top brushed specular streak
            if body.size.width.as_f32() > chamfer * 2.5 {
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(body.origin.x.as_f32() + chamfer), px(body.origin.y.as_f32() + 1.5)),
                        size(px(body.size.width.as_f32() - chamfer * 2.0), px(1.0)),
                    ),
                    scaled_rgba(0xFFFFFF, 0.22 * style.alpha),
                ));
            }

            // Twin rectangular gold solder anchor tabs
            let tab_w = (4.0 * z).max(2.0);
            let tab_h = (2.5 * z).max(1.5);
            for (pu, pv) in [(0.11, 0.16), (0.11, 0.74)] {
                window.paint_quad(quad(
                    Bounds::new(uv(bounds, pu, pv), size(px(tab_w), px(tab_h))),
                    px(0.5),
                    scaled_rgba(theme::PIN_GOLD, 0.90 * style.alpha),
                    px(0.0),
                    transparent_black(),
                    BorderStyle::Solid,
                ));
            }

            // Crisp square-wave silkscreen glyph
            let wave_col = if style.live_is_high {
                theme::SIG_ONE
            } else {
                theme::AMBER
            };
            let mut pb = PathBuilder::stroke(px((1.5 * z).max(1.1)));
            pb.move_to(uv(bounds, 0.20, 0.68));
            pb.line_to(uv(bounds, 0.30, 0.68));
            pb.line_to(uv(bounds, 0.30, 0.32));
            pb.line_to(uv(bounds, 0.44, 0.32));
            pb.line_to(uv(bounds, 0.44, 0.68));
            pb.line_to(uv(bounds, 0.56, 0.68));
            if let Ok(path) = pb.build() {
                window.paint_path(path, scaled_rgba(wave_col, style.alpha));
            }

            // Rectangular 6x3 SMD edge-indicator bar (NOT a circular dot!)
            let bar_w = (6.0 * z).clamp(4.0, 9.0);
            let bar_h = (3.0 * z).clamp(2.0, 4.5);
            let led_bounds = Bounds::new(
                point(
                    px(body.origin.x.as_f32() + body.size.width.as_f32() - bar_w - 5.0 * z),
                    px(body.origin.y.as_f32() + 4.0 * z),
                ),
                size(px(bar_w), px(bar_h)),
            );
            window.paint_quad(quad(
                led_bounds,
                px(1.0),
                scaled_rgba(
                    if style.live_is_high {
                        theme::SIG_ONE
                    } else {
                        theme::LAMP_OFF
                    },
                    style.alpha,
                ),
                px(0.8),
                scaled_rgba(
                    if style.live_is_high {
                        theme::SIG_ONE_CORE
                    } else {
                        theme::STEEL_500
                    },
                    style.alpha,
                ),
                BorderStyle::Solid,
            ));
        }
        HardwareSilhouetteKind::VoltageRail => {
            let is_high = match kind {
                SchematicNodeKind::Primitive(CellKind::Const(v)) => v.to_u128() != Some(0),
                SchematicNodeKind::Primitive(CellKind::PullUp) => true,
                _ => false,
            };
            let accent = if is_high { theme::SIG_ONE } else { theme::COPPER };
            let body = Bounds::new(uv(bounds, 0.06, 0.10), size(px(w * 0.84), px(h * 0.80)));
            let chamfer = (4.5 * z).clamp(2.0, 6.0);
            paint_flush_shadow(window, body, 2.0, style);

            materials::paint_chamfer_rect(
                window,
                body,
                chamfer,
                linear_gradient(
                    180.0,
                    linear_color_stop(scaled_rgba(theme::STEEL_700, style.alpha), 0.0),
                    linear_color_stop(scaled_rgba(theme::STEEL_900, style.alpha), 1.0),
                ),
                Some((
                    stroke_w,
                    scaled_rgba(if style.selected { theme::AMBER } else { accent }, style.alpha),
                )),
            );

            // Power rail symbol (T-bar for VCC, stepped bars for GND)
            let mut rail = PathBuilder::stroke(px((1.4 * z).max(1.1)));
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
            let chamfer = (6.0 * z).clamp(3.0, 9.0);
            paint_flush_shadow(window, body, 2.0, style);

            let border_hex = if style.selected {
                theme::AMBER
            } else if style.live_is_high {
                theme::SIG_ONE
            } else if style.hovered {
                theme::STEEL_RIM_HI
            } else {
                theme::STEEL_500
            };

            // Matte ceramic DIP body with 45°-chamfered Pin-1 corner (replaces circular Pin-1 dot!)
            let poly = dip_pin1_chamfer_polygon(body, chamfer);
            let mut fill_pb = PathBuilder::fill();
            fill_pb.add_polygon(&poly, true);
            if let Ok(path) = fill_pb.build() {
                window.paint_path(
                    path,
                    linear_gradient(
                        180.0,
                        linear_color_stop(
                            scaled_rgba(if style.hovered { 0x2B303A } else { 0x232831 }, style.alpha),
                            0.0,
                        ),
                        linear_color_stop(scaled_rgba(0x16191F, style.alpha), 1.0),
                    ),
                );
            }
            let mut rim_pb = PathBuilder::stroke(px(stroke_w));
            rim_pb.add_polygon(&poly, true);
            if let Ok(path) = rim_pb.build() {
                window.paint_path(path, scaled_rgba(border_hex, style.alpha));
            }

            // Pin-1 amber chamfer edge highlight
            let mut p1_edge = PathBuilder::stroke(px((1.8 * z).max(1.2)));
            p1_edge.move_to(poly[4]);
            p1_edge.line_to(poly[0]);
            if let Ok(path) = p1_edge.build() {
                window.paint_path(path, scaled_rgba(theme::AMBER, 0.90 * style.alpha));
            }

            // Top specular highlight inside ceramic edge
            if body.size.width.as_f32() > chamfer + 8.0 {
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(body.origin.x.as_f32() + chamfer + 2.0), px(body.origin.y.as_f32() + 1.5)),
                        size(px(body.size.width.as_f32() - chamfer - 4.0), px(1.0)),
                    ),
                    scaled_rgba(0xFFFFFF, 0.12 * style.alpha),
                ));
            }

            // Carved half-moon DIP orientation notch at top-center edge (physically accurate)
            let notch_r = (body.size.width.as_f32() * 0.085).clamp(2.5, 6.0);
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
                window.paint_path(path, scaled_rgba(theme::MASK_DEEP, style.alpha));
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

            // Rectangular 6x3 SMD activity status slit at top-right (replaces circular activity dot!)
            if body.size.width.as_f32() >= 26.0 {
                let slit_w = (6.0 * z).clamp(4.0, 9.0);
                let slit_h = (3.0 * z).clamp(2.0, 4.0);
                let slit_b = Bounds::new(
                    point(
                        px(body.origin.x.as_f32() + body.size.width.as_f32() - slit_w - 4.5 * z),
                        px(body.origin.y.as_f32() + 4.5 * z),
                    ),
                    size(px(slit_w), px(slit_h)),
                );
                window.paint_quad(quad(
                    slit_b,
                    px(1.0),
                    scaled_rgba(
                        if style.live_is_high {
                            style.live_color_hex
                        } else {
                            theme::LAMP_OFF
                        },
                        style.alpha,
                    ),
                    px(0.8),
                    scaled_rgba(
                        if style.live_is_high {
                            theme::SIG_ONE_CORE
                        } else {
                            theme::STEEL_500
                        },
                        style.alpha,
                    ),
                    BorderStyle::Solid,
                ));
            }
        }
    }
}

/// Paint a full physical vector hardware node on the schematic canvas — gold IC legs/pin stubs,
/// molded ANSI silhouette or DIP IC body with shadows & bevels, beveled rocker switches or DIP
/// switch banks, rectangular backlit engraved annunciator lamps, and engraved silkscreen labels.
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
    let z = style.zoom.clamp(0.55, 1.8);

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
            let lead_w = (2.2 * z).max(1.4);
            let nw = node_size.x.max(1.0);
            let nh = node_size.y.max(1.0);
            for pin in pins {
                let u = (pin.offset.x / nw).clamp(0.0, 1.0);
                let v = (pin.offset.y / nh).clamp(0.0, 1.0);
                let col = if pin.color_hex == theme::SIG_ONE || pin.color_hex == theme::SIG_BUS {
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

    // 3. Paint engraved silkscreen markings, DIP sliders, bar-graph LEDs & backlit legends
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
            paint_engraved_text(
                window,
                cx,
                tag,
                uv(bounds, u_center, 0.50),
                12.5,
                style.zoom,
                theme::display_font(FontWeight::BOLD),
                scaled_rgba(theme::SILK, style.alpha),
                Some(bounds),
            );
        }
        HardwareSilhouetteKind::Not { tri_state, .. } => {
            let tag = short_dock_glyph(kind);
            paint_engraved_text(
                window,
                cx,
                tag,
                uv(bounds, 0.36, 0.50),
                11.5,
                style.zoom,
                theme::display_font(FontWeight::BOLD),
                scaled_rgba(theme::SILK, style.alpha),
                Some(bounds),
            );
            if tri_state && style.zoom >= 0.80 {
                paint_engraved_text(
                    window,
                    cx,
                    "EN",
                    uv(bounds, 0.25, 0.78),
                    11.0,
                    style.zoom,
                    theme::mono_font(FontWeight::SEMIBOLD),
                    scaled_rgba(theme::PIN_GOLD, style.alpha),
                    Some(bounds),
                );
            }
        }
        HardwareSilhouetteKind::Mux => {
            paint_engraved_text(
                window,
                cx,
                "MUX",
                uv(bounds, 0.52, 0.48),
                12.5,
                style.zoom,
                theme::display_font(FontWeight::BOLD),
                scaled_rgba(theme::SILK, style.alpha),
                Some(bounds),
            );
            if style.zoom >= 0.80 {
                for (txt, u, v, col) in [
                    ("0", 0.23, 0.25, theme::SILK_DIM),
                    ("1", 0.23, 0.68, theme::SILK_DIM),
                    ("S", 0.50, 0.80, theme::AMBER),
                ] {
                    paint_engraved_text(
                        window,
                        cx,
                        txt,
                        uv(bounds, u, v),
                        11.0,
                        style.zoom,
                        theme::mono_font(FontWeight::BOLD),
                        scaled_rgba(col, style.alpha),
                        Some(bounds),
                    );
                }
            }
        }
        HardwareSilhouetteKind::InputSwitch => {
            let (port_name, width) = match kind {
                SchematicNodeKind::InputPort { name, width }
                | SchematicNodeKind::InOutPort { name, width, .. } => (name.as_str(), *width),
                _ => (label, 1),
            };
            let display_name = if !label.is_empty() { label } else { port_name };
            let body = Bounds::new(uv(bounds, 0.02, 0.06), size(px(w * 0.92), px(h * 0.88)));

            if width <= 1 {
                // Engraved `I` / `O` state glyph on the rocker paddle
                let paddle_text = if style.live_is_high { "I" } else { "O" };
                paint_engraved_text(
                    window,
                    cx,
                    paddle_text,
                    uv(bounds, 0.22, 0.50),
                    12.5,
                    style.zoom,
                    theme::mono_font(FontWeight::BOLD),
                    scaled_rgba(
                        if style.live_is_high {
                            theme::SIG_ONE_CORE
                        } else {
                            theme::INK_2
                        },
                        style.alpha,
                    ),
                    Some(body),
                );
                // Mission/port label in bold Barlow Condensed display face on the right
                paint_engraved_text(
                    window,
                    cx,
                    display_name.to_uppercase(),
                    uv(bounds, 0.70, 0.50),
                    12.5,
                    style.zoom,
                    theme::display_font(FontWeight::BOLD),
                    scaled_rgba(theme::SILK, style.alpha),
                    Some(body),
                );
            } else if width <= 8 {
                // Multi-bit DIP switch bank: individual rectangular sliders inside the recessed well
                let pad = (3.0 * z).max(2.0);
                let well = Bounds::new(
                    point(px(body.origin.x.as_f32() + pad), px(body.origin.y.as_f32() + pad)),
                    size(
                        px((body.size.width.as_f32() * 0.52).max(14.0)),
                        px((body.size.height.as_f32() - pad * 2.0).max(6.0)),
                    ),
                );
                let bits = parse_live_bits(live_display_val);
                let count = width.min(8);
                let gap = 1.5;
                let inner_w = (well.size.width.as_f32() - 4.0).max(4.0);
                let seg_w = ((inner_w - gap * (count.saturating_sub(1) as f32)) / count as f32).max(2.0);
                let seg_h = (well.size.height.as_f32() - 4.0).max(4.0);
                for i in 0..count {
                    let bit_idx = count - 1 - i;
                    let on = ((bits >> bit_idx) & 1) == 1;
                    let sx = well.origin.x.as_f32() + 2.0 + (i as f32) * (seg_w + gap);
                    let sy = well.origin.y.as_f32() + 2.0;
                    // Track slot
                    window.paint_quad(fill(
                        Bounds::new(point(px(sx), px(sy)), size(px(seg_w), px(seg_h))),
                        scaled_rgba(theme::STEEL_900, style.alpha),
                    ));
                    // Slider nub (top half when ON, bottom half when OFF)
                    let nub_h = (seg_h * 0.52).max(2.0);
                    let nub_y = if on { sy } else { sy + seg_h - nub_h };
                    window.paint_quad(quad(
                        Bounds::new(point(px(sx), px(nub_y)), size(px(seg_w), px(nub_h))),
                        px(1.0),
                        scaled_rgba(if on { theme::SIG_ONE } else { theme::STEEL_500 }, style.alpha),
                        px(0.0),
                        transparent_black(),
                        BorderStyle::Solid,
                    ));
                }
                // Hex readout on the right side
                paint_engraved_text(
                    window,
                    cx,
                    live_display_val.to_string(),
                    uv(bounds, 0.74, 0.50),
                    11.5,
                    style.zoom,
                    theme::mono_font(FontWeight::BOLD),
                    scaled_rgba(
                        if style.live_is_high {
                            theme::SIG_BUS
                        } else {
                            theme::INK_2
                        },
                        style.alpha,
                    ),
                    Some(body),
                );
            } else {
                // >8-bit hex thumbwheel readout plate
                paint_engraved_text(
                    window,
                    cx,
                    live_display_val.to_string(),
                    uv(bounds, 0.30, 0.50),
                    11.5,
                    style.zoom,
                    theme::mono_font(FontWeight::BOLD),
                    scaled_rgba(theme::SIG_BUS, style.alpha),
                    Some(body),
                );
                paint_engraved_text(
                    window,
                    cx,
                    display_name.to_uppercase(),
                    uv(bounds, 0.76, 0.50),
                    12.0,
                    style.zoom,
                    theme::display_font(FontWeight::BOLD),
                    scaled_rgba(theme::SILK, style.alpha),
                    Some(body),
                );
            }
        }
        HardwareSilhouetteKind::OutputLamp => {
            let (port_name, width) = match kind {
                SchematicNodeKind::OutputPort { name, width } => (name.as_str(), *width),
                SchematicNodeKind::Probe { label: name } => (name.as_str(), 1),
                _ => (label, 1),
            };
            let display_name = if !label.is_empty() { label } else { port_name };
            let body = Bounds::new(uv(bounds, 0.06, 0.06), size(px(w * 0.92), px(h * 0.88)));
            let pad = (3.5 * z).clamp(2.0, 5.0);
            let lens = Bounds::new(
                point(px(body.origin.x.as_f32() + pad), px(body.origin.y.as_f32() + pad)),
                size(
                    px((body.size.width.as_f32() - pad * 2.0).max(6.0)),
                    px((body.size.height.as_f32() - pad * 2.0).max(6.0)),
                ),
            );

            if width <= 1 {
                // 1-bit rectangular backlit annunciator lamp with engraved mission legend
                let lamp_state = lamp_state_for_style(style);
                materials::paint_lamp(
                    window,
                    cx,
                    lens,
                    &display_name.to_uppercase(),
                    lamp_state,
                    style.zoom,
                );
            } else {
                // Multi-bit bar-graph LED row over recessed mono hex readout
                window.paint_quad(quad(
                    lens,
                    px(2.0),
                    scaled_rgba(theme::STEEL_950, style.alpha),
                    px(1.0),
                    scaled_rgba(theme::STEEL_500, style.alpha),
                    BorderStyle::Solid,
                ));
                let bits = parse_live_bits(live_display_val);
                let count = width.min(8);
                let gap = 1.5;
                let bar_area_w = (lens.size.width.as_f32() - 6.0).max(6.0);
                let seg_w = ((bar_area_w - gap * (count.saturating_sub(1) as f32)) / count as f32).max(2.0);
                let seg_h = (lens.size.height.as_f32() * 0.34).clamp(3.0, 8.0);
                for i in 0..count {
                    let bit_idx = count - 1 - i;
                    let on = ((bits >> bit_idx) & 1) == 1;
                    let sx = lens.origin.x.as_f32() + 3.0 + (i as f32) * (seg_w + gap);
                    let sy = lens.origin.y.as_f32() + 2.5;
                    window.paint_quad(quad(
                        Bounds::new(point(px(sx), px(sy)), size(px(seg_w), px(seg_h))),
                        px(1.0),
                        scaled_rgba(
                            if on {
                                style.live_color_hex
                            } else {
                                theme::LAMP_OFF
                            },
                            style.alpha,
                        ),
                        px(0.0),
                        transparent_black(),
                        BorderStyle::Solid,
                    ));
                }
                paint_engraved_text(
                    window,
                    cx,
                    live_display_val.to_string(),
                    point(
                        px(lens.origin.x.as_f32() + lens.size.width.as_f32() * 0.5),
                        px(lens.origin.y.as_f32() + lens.size.height.as_f32() * 0.72),
                    ),
                    11.5,
                    style.zoom,
                    theme::mono_font(FontWeight::BOLD),
                    scaled_rgba(
                        if style.live_is_high {
                            theme::SIG_BUS
                        } else {
                            theme::SILK
                        },
                        style.alpha,
                    ),
                    Some(lens),
                );
            }
        }
        HardwareSilhouetteKind::ClockOscillator => {
            paint_engraved_text(
                window,
                cx,
                "CLK",
                uv(bounds, 0.72, 0.56),
                12.0,
                style.zoom,
                theme::display_font(FontWeight::BOLD),
                scaled_rgba(theme::SILK, style.alpha),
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
            paint_engraved_text(
                window,
                cx,
                rail_text,
                uv(bounds, 0.62, 0.50),
                12.0,
                style.zoom,
                theme::display_font(FontWeight::BOLD),
                scaled_rgba(col, style.alpha),
                Some(bounds),
            );
        }
        HardwareSilhouetteKind::DipIc => {
            let title = dip_ic_title(kind);
            paint_engraved_text(
                window,
                cx,
                title,
                uv(bounds, 0.50, 0.44),
                13.0,
                style.zoom,
                theme::display_font(FontWeight::BOLD),
                scaled_rgba(theme::SILK, style.alpha),
                Some(bounds),
            );
            if !label.is_empty() && h >= 44.0 * style.zoom.min(1.0) && style.zoom >= 0.80 {
                paint_engraved_text(
                    window,
                    cx,
                    label.to_string(),
                    uv(bounds, 0.50, 0.74),
                    11.0,
                    style.zoom,
                    theme::mono_font(FontWeight::MEDIUM),
                    scaled_rgba(theme::SILK_DIM, style.alpha),
                    Some(bounds),
                );
            }
            // Clock chevron `▷` on any `clk` input pin
            let nh = node_size.y.max(1.0);
            for pin in pins {
                if pin.dir == PortDir::Input && pin.name.eq_ignore_ascii_case("clk") {
                    let v = (pin.offset.y / nh).clamp(0.1, 0.9);
                    let mut chev = PathBuilder::stroke(px((1.4 * z).max(1.0)));
                    chev.move_to(uv(bounds, 0.10, v - 0.08));
                    chev.line_to(uv(bounds, 0.18, v));
                    chev.line_to(uv(bounds, 0.10, v + 0.08));
                    if let Ok(path) = chev.build() {
                        window.paint_path(path, scaled_rgba(theme::AMBER, style.alpha));
                    }
                }
            }
        }
    }
}

/// Paint a snapping translucent vector ghost silhouette directly on the canvas during
/// Parts-Bay-to-Canvas drag-and-drop.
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
        live_color_hex: theme::AMBER,
        live_is_high: false,
        alpha: 0.76,
    };
    paint_hardware_node_body(kind, bounds, style, window);
    paint_engraved_text(
        window,
        cx,
        label.to_uppercase(),
        uv(bounds, 0.50, 0.50),
        12.0,
        zoom.max(0.75),
        theme::display_font(FontWeight::BOLD),
        scaled_rgba(theme::SILK, 0.90),
        Some(bounds),
    );
}

/// Render a crisp scalable physical vector preview of any gate/IC — works cleanly at both
/// compact toolbar icon sizes (`40×24`) and large KSP Parts Bay card wells (`104×64` / `104×116`).
pub fn dock_gate_icon(kind: &SchematicNodeKind, icon_size: Size<Pixels>) -> AnyElement {
    let kind_owned = kind.clone();
    let accent_hex = dock_accent_hex(kind);

    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            let bw = bounds.size.width.as_f32();
            let bh = bounds.size.height.as_f32();
            let scale_z = (bw / 76.0).clamp(0.62, 1.30);
            let pad_x = (bw * 0.06).clamp(2.0, 8.0);
            let pad_y = (bh * 0.08).clamp(2.0, 8.0);
            let inner = Bounds::new(
                point(
                    px(bounds.origin.x.as_f32() + pad_x),
                    px(bounds.origin.y.as_f32() + pad_y),
                ),
                size(
                    px((bw - pad_x * 2.0).max(8.0)),
                    px((bh - pad_y * 2.0).max(8.0)),
                ),
            );

            // Gold input/output pin stubs for immediate physical hardware readability
            let lead_w = (1.8 * scale_z).max(1.2);
            match classify_silhouette(&kind_owned) {
                HardwareSilhouetteKind::And { .. }
                | HardwareSilhouetteKind::Or { .. }
                | HardwareSilhouetteKind::Xor { .. } => {
                    paint_lead_segment(uv(inner, 0.0, 0.30), uv(inner, 0.16, 0.30), lead_w, theme::PIN_GOLD, 0.95, window);
                    paint_lead_segment(uv(inner, 0.0, 0.70), uv(inner, 0.16, 0.70), lead_w, theme::PIN_GOLD, 0.95, window);
                    paint_lead_segment(uv(inner, 0.88, 0.50), uv(inner, 1.0, 0.50), lead_w, theme::PIN_GOLD, 0.95, window);
                }
                HardwareSilhouetteKind::Not { .. } => {
                    paint_lead_segment(uv(inner, 0.0, 0.50), uv(inner, 0.14, 0.50), lead_w, theme::PIN_GOLD, 0.95, window);
                    paint_lead_segment(uv(inner, 0.86, 0.50), uv(inner, 1.0, 0.50), lead_w, theme::PIN_GOLD, 0.95, window);
                }
                HardwareSilhouetteKind::Mux => {
                    paint_lead_segment(uv(inner, 0.0, 0.30), uv(inner, 0.14, 0.30), lead_w, theme::PIN_GOLD, 0.95, window);
                    paint_lead_segment(uv(inner, 0.0, 0.70), uv(inner, 0.14, 0.70), lead_w, theme::PIN_GOLD, 0.95, window);
                    paint_lead_segment(uv(inner, 0.88, 0.50), uv(inner, 1.0, 0.50), lead_w, theme::PIN_GOLD, 0.95, window);
                    paint_lead_segment(uv(inner, 0.50, 0.86), uv(inner, 0.50, 1.0), lead_w, theme::AMBER, 0.95, window);
                }
                HardwareSilhouetteKind::DipIc => {
                    for v in [0.24, 0.50, 0.76] {
                        paint_lead_segment(uv(inner, 0.0, v), uv(inner, 0.11, v), lead_w, theme::PIN_GOLD, 0.95, window);
                        paint_lead_segment(uv(inner, 0.89, v), uv(inner, 1.0, v), lead_w, theme::PIN_GOLD, 0.95, window);
                    }
                }
                HardwareSilhouetteKind::InputSwitch
                | HardwareSilhouetteKind::ClockOscillator
                | HardwareSilhouetteKind::VoltageRail => {
                    paint_lead_segment(uv(inner, 0.90, 0.50), uv(inner, 1.0, 0.50), lead_w, theme::PIN_GOLD, 0.95, window);
                }
                HardwareSilhouetteKind::OutputLamp => {
                    paint_lead_segment(uv(inner, 0.0, 0.50), uv(inner, 0.10, 0.50), lead_w, theme::PIN_GOLD, 0.95, window);
                }
            }

            let is_high = matches!(
                kind_owned,
                SchematicNodeKind::Primitive(CellKind::Const(ref v)) if v.to_u128() != Some(0)
            ) || matches!(
                kind_owned,
                SchematicNodeKind::InputPort { .. }
                    | SchematicNodeKind::OutputPort { .. }
                    | SchematicNodeKind::ClockSource { .. }
            );
            let style = HardwareNodeStyle {
                zoom: scale_z,
                selected: false,
                hovered: false,
                live_color_hex: accent_hex,
                live_is_high: is_high,
                alpha: 1.0,
            };
            paint_hardware_node_body(&kind_owned, inner, style, window);

            // At KSP Parts Bay card scale (>= 72px wide), engrave crisp component silkscreen too
            if bw >= 72.0 && bh >= 40.0 {
                let tag = dock_tile_label(&kind_owned);
                let center_u = match classify_silhouette(&kind_owned) {
                    HardwareSilhouetteKind::InputSwitch => 0.70,
                    HardwareSilhouetteKind::ClockOscillator => 0.72,
                    HardwareSilhouetteKind::VoltageRail => 0.62,
                    HardwareSilhouetteKind::Not { .. } => 0.36,
                    _ => 0.48,
                };
                let text_col = if matches!(classify_silhouette(&kind_owned), HardwareSilhouetteKind::OutputLamp)
                    && is_high
                {
                    rgb(theme::STEEL_950)
                } else {
                    rgb(theme::SILK)
                };
                paint_engraved_text(
                    window,
                    cx,
                    tag,
                    uv(inner, center_u, 0.50),
                    11.5,
                    1.0,
                    theme::display_font(FontWeight::BOLD),
                    text_col,
                    Some(inner),
                );
            }
        },
    )
    .w(icon_size.width)
    .h(icon_size.height)
    .flex_shrink_0()
    .into_any_element()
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

/// Paint a crisp 2px-radius rectangular bus value plate (`STEEL_900` fill, 1px `accent_hex` border,
/// `T11` mono) directly onto the longest straight segment of a multi-bit trace (`width > 1`).
pub fn paint_bus_value_pill(
    points: &[Point<Pixels>],
    label: &str,
    accent_hex: u32,
    zoom: f32,
    window: &mut Window,
    cx: &mut App,
) {
    if zoom < 0.60 {
        return;
    }
    let Some(mid) = longest_segment_midpoint(points) else {
        return;
    };
    let font_sz = (11.0 * zoom.clamp(0.85, 1.25)).max(theme::T11);
    let pill_w = ((label.len() as f32) * font_sz * 0.64 + 10.0).max(34.0);
    let pill_h = (font_sz + 6.0).max(17.0);
    let rect = Bounds::new(
        point(
            px(mid.x.as_f32() - pill_w * 0.5),
            px(mid.y.as_f32() - pill_h * 0.5),
        ),
        size(px(pill_w), px(pill_h)),
    );
    window.paint_drop_shadows(
        rect,
        Corners::all(px(2.0)),
        &[BoxShadow::new(
            px(0.0),
            px(2.0),
            theme::rgba_hex(theme::SHADOW_INK, 0.70).into(),
        )
        .blur_radius(px(4.0))],
    );
    window.paint_quad(quad(
        rect,
        px(2.0),
        rgb(theme::STEEL_900),
        px(1.0),
        rgb(accent_hex),
        BorderStyle::Solid,
    ));
    paint_engraved_text(
        window,
        cx,
        label.to_string(),
        mid,
        font_sz,
        1.0,
        theme::mono_font(FontWeight::BOLD),
        rgb(accent_hex),
        Some(rect),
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
        | SchematicNodeKind::Probe { .. } => theme::SIG_ONE,
        SchematicNodeKind::ClockSource { .. } => theme::AMBER,
        SchematicNodeKind::CustomComponent(_) => theme::PIN_GOLD,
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

/// Short human-readable silkscreen label for parts bay cards and ghost previews.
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
}
