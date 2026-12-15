//! Flat material primitives for the bench chrome (DESIGN.md rule 8).
//!
//! No depth anywhere: no drop or inset shadows, gradients, rims, bloom or decorative borders.
//! Surfaces differ only by flat fill tone. The `Elevation` names survive so callers keep
//! compiling; they now pick a fill step instead of a shadow recipe.

use crate::theme::{self, FocusRing as _};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Fill step of a surface (darker = further back). No shadows are attached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Elevation {
    Recessed,
    Flush,
    Raised,
    Floating,
}

/// Lamp state for annunciators and bar graphs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LampState {
    Off,
    Amber,
    Green,
    Red,
    Ice,
}

/// Button flavor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlateKind {
    Primary,
    Secondary,
    Danger,
    Ghost,
}

/// Flat lamp fill. Returns `(fill, fill, accent)`; the first two are equal (no gradient).
pub fn lamp_palette(state: LampState) -> (u32, u32, u32) {
    let c = match state {
        LampState::Off => theme::STEEL_900,
        LampState::Amber => theme::AMBER,
        LampState::Green => theme::SIG_ONE,
        LampState::Red => theme::SIG_X,
        LampState::Ice => theme::SIG_Z,
    };
    (c, c, c)
}

/// Always empty: the bench is flat.
pub fn elevation_shadows(_elev: Elevation) -> Vec<BoxShadow> {
    Vec::new()
}

/// Flat fill for each surface step.
fn elevation_fill(elev: Elevation) -> u32 {
    match elev {
        Elevation::Recessed => theme::STEEL_900,
        Elevation::Flush => theme::STEEL_800,
        Elevation::Raised => theme::STEEL_700,
        Elevation::Floating => theme::STEEL_600,
    }
}

/// Flat steel panel: one fill, small radius, no border, no shadow.
pub fn panel(elev: Elevation) -> Div {
    div()
        .bg(rgb(elevation_fill(elev)))
        .rounded(px(4.0))
        .text_color(rgb(theme::INK))
}

/// Darker flat well (code editor, illustration areas).
pub fn well() -> Div {
    panel(Elevation::Recessed)
}

/// Small legend text; never under 11px.
pub fn engraved(text: impl Into<SharedString>, px_size: f32) -> Div {
    div()
        .text_size(px(px_size.max(theme::T11)))
        .text_color(rgb(theme::INK_3))
        .whitespace_nowrap()
        .child(text.into())
}

/// Flat button. Primary = amber fill + dark text; Secondary = fill one step lighter than the
/// steel surface; Ghost = text only with a hover fill; Danger = red fill. `pressed` (toggled on)
/// sits one step darker.
pub fn plate_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: PlateKind,
    pressed: bool,
) -> Stateful<Div> {
    let (rest, hover, down, text): (Rgba, Rgba, Rgba, Rgba) = match kind {
        PlateKind::Primary => (
            rgb(theme::AMBER),
            rgb(theme::LAMP_AMBER_TOP),
            rgb(theme::LAMP_AMBER_BOT),
            rgb(theme::STEEL_950),
        ),
        PlateKind::Danger => (
            rgb(theme::SIG_X),
            rgb(theme::LAMP_RED_TOP),
            rgb(theme::LAMP_RED_BOT),
            rgb(theme::STEEL_950),
        ),
        PlateKind::Secondary => (
            rgb(theme::STEEL_600),
            rgb(theme::STEEL_500),
            rgb(theme::STEEL_800),
            rgb(theme::INK),
        ),
        PlateKind::Ghost => (
            rgba(0x0000_0000),
            rgb(theme::STEEL_600),
            rgb(theme::STEEL_800),
            rgb(theme::INK_2),
        ),
    };
    div()
        .id(id)
        .h_flex()
        .items_center()
        .justify_center()
        .gap_1p5()
        .flex_shrink_0()
        .whitespace_nowrap()
        .h(px(32.0))
        .px_3()
        .rounded(px(4.0))
        .cursor(CursorStyle::PointingHand)
        .bg(if pressed { down } else { rest })
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(theme::T13))
        .text_color(if pressed && kind == PlateKind::Ghost {
            rgb(theme::INK)
        } else {
            text
        })
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(down))
        .map(|el| match kind {
            PlateKind::Primary | PlateKind::Danger => el.focus_ring_on_fill(),
            PlateKind::Secondary | PlateKind::Ghost => el.focus_ring(),
        })
        .child(label.into())
}

/// Flat lamp cell: lit = solid signal color with dark legend; off = dark fill, dim legend.
pub fn annunciator(legend: impl Into<SharedString>, state: LampState, w: f32, h: f32) -> Div {
    let lit = state != LampState::Off;
    let (fill_hex, _, _) = lamp_palette(state);
    div()
        .h_flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .w(px(w))
        .h(px(h))
        .rounded(px(3.0))
        .bg(rgb(fill_hex))
        .font_family(theme::FONT_MONO)
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(if h >= 28.0 { theme::T13 } else { theme::T11 }))
        .text_color(if lit {
            rgb(theme::STEEL_950)
        } else {
            rgb(theme::INK_3)
        })
        .child(legend.into())
}

/// Alias for [`annunciator`].
pub fn annunciator_lamp(legend: impl Into<SharedString>, state: LampState, w: f32, h: f32) -> Div {
    annunciator(legend, state, w, h)
}

/// Row of flat segments (8×14, 3px gap); the first `lit` segments fill with `state`'s color.
pub fn bar_graph(segments: usize, lit: usize, state: LampState) -> Div {
    let (on_hex, _, _) = lamp_palette(state);
    let mut row = div().h_flex().items_center().gap(px(3.0));
    for i in 0..segments {
        let on = i < lit && state != LampState::Off;
        row = row.child(div().w(px(8.0)).h(px(14.0)).rounded(px(2.0)).bg(if on {
            rgb(on_hex)
        } else {
            rgb(theme::STEEL_600)
        }));
    }
    row
}

/// Flat notice strip (amber text on a dark fill) for halted synthesis or read-only notices.
pub fn hazard_bar(text: impl Into<SharedString>) -> Div {
    div()
        .h_flex()
        .items_center()
        .px_2p5()
        .min_h(px(28.0))
        .rounded(px(4.0))
        .bg(theme::rgba_hex(theme::AMBER, 0.14))
        .text_size(px(theme::T13))
        .text_color(rgb(theme::AMBER))
        .child(text.into())
}

// ---------------------------------------------------------------------------
// Canvas painters (flat)
// ---------------------------------------------------------------------------

/// Paint a flat steel plate (no shadow, gradient or rim).
pub fn paint_raised_rect(window: &mut Window, b: Bounds<Pixels>, radius: f32, zoom: f32) {
    let r = px((radius * zoom.clamp(0.5, 2.0)).max(1.5));
    window.paint_quad(fill(b, rgb(theme::STEEL_700)).corner_radii(r));
}

/// Paint a flat dark well.
pub fn paint_recessed_rect(window: &mut Window, b: Bounds<Pixels>, radius: f32) {
    window.paint_quad(fill(b, rgb(theme::STEEL_900)).corner_radii(px(radius.max(1.0))));
}

/// Build the 8 vertices of a 45°-chamfered rectangle inside `b`.
pub fn chamfer_rect_vertices(b: Bounds<Pixels>, chamfer: f32) -> [Point<Pixels>; 8] {
    let x0 = b.origin.x.as_f32();
    let y0 = b.origin.y.as_f32();
    let w = b.size.width.as_f32().max(0.0);
    let h = b.size.height.as_f32().max(0.0);
    let x1 = x0 + w;
    let y1 = y0 + h;
    let c = chamfer.clamp(0.0, (w * 0.45).min(h * 0.45));
    [
        point(px(x0 + c), px(y0)),
        point(px(x1 - c), px(y0)),
        point(px(x1), px(y0 + c)),
        point(px(x1), px(y1 - c)),
        point(px(x1 - c), px(y1)),
        point(px(x0 + c), px(y1)),
        point(px(x0), px(y1 - c)),
        point(px(x0), px(y0 + c)),
    ]
}

/// Paint a true 45°-chamfered octagonal plate with optional perimeter stroke.
pub fn paint_chamfer_rect(
    window: &mut Window,
    b: Bounds<Pixels>,
    chamfer: f32,
    fill_bg: Background,
    stroke: Option<(f32, Rgba)>,
) {
    let verts = chamfer_rect_vertices(b, chamfer);
    let mut fill_pb = PathBuilder::fill();
    fill_pb.add_polygon(&verts, true);
    if let Ok(path) = fill_pb.build() {
        window.paint_path(path, fill_bg);
    }
    if let Some((width, color)) = stroke
        && width > 0.0
    {
        let mut stroke_pb = PathBuilder::stroke(px(width));
        stroke_pb.add_polygon(&verts, true);
        if let Ok(path) = stroke_pb.build() {
            window.paint_path(path, color);
        }
    }
}

/// Paint a flat lamp onto a canvas: solid fill when lit, dark when off, no bloom or highlight.
pub fn paint_lamp(
    window: &mut Window,
    cx: &mut App,
    b: Bounds<Pixels>,
    legend: &str,
    state: LampState,
    zoom: f32,
) {
    let z = zoom.clamp(0.5, 2.0);
    let lit = state != LampState::Off;
    let (fill_hex, _, _) = lamp_palette(state);
    window.paint_quad(fill(b, rgb(fill_hex)).corner_radii(px((2.0 * z).max(1.5))));

    if !legend.is_empty() && b.size.height.as_f32() >= 12.0 && zoom >= 0.6 {
        let font_px = (12.0 * z).max(theme::T11);
        let text_col: Rgba = if lit {
            rgb(theme::STEEL_950)
        } else {
            rgb(theme::INK_3)
        };
        let label: SharedString = legend.to_string().into();
        let run = TextRun {
            len: label.len(),
            font: theme::display_font(FontWeight::BOLD),
            color: text_col.into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window
            .text_system()
            .shape_line(label, px(font_px), &[run], None);
        let text_origin = point(
            px(b.origin.x.as_f32() + (b.size.width.as_f32() - shaped.width.as_f32()) * 0.5),
            px(b.origin.y.as_f32() + (b.size.height.as_f32() - font_px * 1.15) * 0.5),
        );
        window.with_content_mask(Some(ContentMask { bounds: b }), |window| {
            let _ = shaped.paint(
                text_origin,
                px(font_px * 1.2),
                TextAlign::Left,
                None,
                window,
                cx,
            );
        });
    }
}

/// Compute the 6 vertices of a regular flat-top hexagon centered at `center` with flat-to-flat
/// diameter `across`.
pub fn hex_vertices(center: Point<Pixels>, across: f32) -> [Point<Pixels>; 6] {
    let r = across * 0.5;
    let cx = center.x.as_f32();
    let cy = center.y.as_f32();
    let mut pts = [point(px(0.0), px(0.0)); 6];
    for (i, slot) in pts.iter_mut().enumerate() {
        let angle = (i as f32) * std::f32::consts::FRAC_PI_3;
        *slot = point(px(cx + r * angle.cos()), px(cy + r * angle.sin()));
    }
    pts
}

/// Decorative screws are gone (rule 8); kept as a no-op so existing callers compile.
pub fn paint_hex_screw(_window: &mut Window, _center: Point<Pixels>, _across: f32) {}

/// Hazard stripes are gone (rule 8): paints a flat translucent tint of `color` instead.
pub fn paint_hazard_stripes(window: &mut Window, b: Bounds<Pixels>, color: Rgba) {
    window.paint_quad(fill(b, color));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn surfaces_are_flat() {
        for elev in [
            Elevation::Recessed,
            Elevation::Flush,
            Elevation::Raised,
            Elevation::Floating,
        ] {
            assert!(
                elevation_shadows(elev).is_empty(),
                "{elev:?} must cast no shadow"
            );
        }
    }

    #[::core::prelude::v1::test]
    fn hex_screw_has_six_distinct_vertices_at_expected_radius() {
        let c = point(px(10.0), px(20.0));
        let verts = hex_vertices(c, 8.0);
        assert_eq!(verts.len(), 6);
        for v in verts {
            let dx = v.x.as_f32() - 10.0;
            let dy = v.y.as_f32() - 20.0;
            let dist = (dx * dx + dy * dy).sqrt();
            assert!((dist - 4.0).abs() < 1e-3);
        }
    }

    #[::core::prelude::v1::test]
    fn chamfer_rect_clamps_chamfer_to_bounds() {
        let b = Bounds::new(point(px(0.0), px(0.0)), size(px(40.0), px(20.0)));
        let verts = chamfer_rect_vertices(b, 5.0);
        assert_eq!(verts[0], point(px(5.0), px(0.0)));
        assert_eq!(verts[1], point(px(35.0), px(0.0)));
        assert_eq!(verts[2], point(px(40.0), px(5.0)));
        assert_eq!(verts[5], point(px(5.0), px(20.0)));
    }
}
