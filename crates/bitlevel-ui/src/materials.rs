//! Solder-Mask Flight Bench material primitives.
//!
//! Lighting model: single directional overhead light from top-left at 60° elevation.
//! Four physical elevation recipes (`Recessed`, `Flush`, `Raised`, `Floating`) built on real
//! GPUI `BoxShadow`, `paint_drop_shadows`, `paint_inset_shadows`, `linear_gradient`, and
//! `pattern_slash` primitives — plus the signature rectangular backlit engraved annunciator lamp.

use crate::theme;
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;

/// Surface height above the bench; selects the shadow and rim recipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Elevation {
    Recessed,
    Flush,
    Raised,
    Floating,
}

/// Backlit lamp state for annunciators and bar graphs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LampState {
    Off,
    Amber,
    Green,
    Red,
    Ice,
}

/// Plate button flavor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlateKind {
    Primary,
    Secondary,
    Danger,
    Ghost,
}

/// Top/bottom gradient pair and bloom accent color for each [`LampState`].
pub fn lamp_palette(state: LampState) -> (u32, u32, u32) {
    match state {
        LampState::Off => (theme::LAMP_OFF, 0x13100E, theme::STEEL_500),
        LampState::Amber => (theme::LAMP_AMBER_TOP, theme::LAMP_AMBER_BOT, theme::AMBER),
        LampState::Green => (theme::LAMP_GREEN_TOP, theme::LAMP_GREEN_BOT, theme::SIG_ONE),
        LampState::Red => (theme::LAMP_RED_TOP, theme::LAMP_RED_BOT, theme::SIG_X),
        LampState::Ice => (theme::LAMP_ICE_TOP, theme::LAMP_ICE_BOT, theme::SIG_Z),
    }
}

/// Construct the GPUI [`BoxShadow`] stack for a given [`Elevation`] level.
///
/// Includes top-left 60° directional drop shadows and inset specular/recessed rims:
/// - `Recessed`: deep top-edge inset shadow + faint bottom specular catchlight
/// - `Flush`: grounded contact shadow + soft ambient silhouette + 1px top rim highlight
/// - `Raised`: crisp contact shadow + elevated cast shadow + 1px top `STEEL_RIM_HI` specular rim
/// - `Floating`: deep floating overlay drop shadow + top specular rim + bottom bevel shadow
pub fn elevation_shadows(elev: Elevation) -> Vec<BoxShadow> {
    let shadow_ink = |alpha: f32| -> Hsla { theme::rgba_hex(theme::SHADOW_INK, alpha).into() };
    let rim_hi = |alpha: f32| -> Hsla { theme::rgba_hex(theme::STEEL_RIM_HI, alpha).into() };
    let white = |alpha: f32| -> Hsla { theme::rgba_hex(0xFFFFFF, alpha).into() };

    match elev {
        Elevation::Recessed => vec![
            BoxShadow::new(px(0.0), px(2.0), shadow_ink(0.70))
                .blur_radius(px(5.0))
                .inset(),
            BoxShadow::new(px(0.0), px(-1.0), white(0.04))
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(1.0), rim_hi(0.22)).blur_radius(px(0.0)),
        ],
        Elevation::Flush => vec![
            BoxShadow::new(px(0.0), px(1.0), shadow_ink(0.90)).blur_radius(px(0.0)),
            BoxShadow::new(px(1.5), px(3.0), shadow_ink(0.55)).blur_radius(px(6.0)),
            BoxShadow::new(px(0.0), px(1.0), white(0.10))
                .blur_radius(px(0.0))
                .inset(),
        ],
        Elevation::Raised => vec![
            BoxShadow::new(px(0.0), px(1.0), shadow_ink(0.95)).blur_radius(px(0.0)),
            BoxShadow::new(px(0.0), px(6.0), shadow_ink(0.55)).blur_radius(px(16.0)),
            BoxShadow::new(px(0.0), px(1.0), rim_hi(0.55))
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(-1.0), shadow_ink(0.80))
                .blur_radius(px(0.0))
                .inset(),
        ],
        Elevation::Floating => vec![
            BoxShadow::new(px(0.0), px(1.0), shadow_ink(0.95)).blur_radius(px(0.0)),
            BoxShadow::new(px(0.0), px(14.0), shadow_ink(0.60)).blur_radius(px(36.0)),
            BoxShadow::new(px(0.0), px(1.0), rim_hi(0.60))
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(-1.0), shadow_ink(0.82))
                .blur_radius(px(0.0))
                .inset(),
        ],
    }
}

/// Directional gunmetal steel surface fill for a given [`Elevation`].
fn elevation_background(elev: Elevation) -> Background {
    match elev {
        Elevation::Recessed => linear_gradient(
            180.0,
            linear_color_stop(rgb(theme::STEEL_950), 0.0),
            linear_color_stop(rgb(theme::STEEL_900), 1.0),
        ),
        Elevation::Flush => linear_gradient(
            180.0,
            linear_color_stop(rgb(theme::STEEL_800), 0.0),
            linear_color_stop(rgb(0x15181C), 1.0),
        ),
        Elevation::Raised => linear_gradient(
            180.0,
            linear_color_stop(rgb(theme::STEEL_700), 0.0),
            linear_color_stop(rgb(theme::STEEL_800), 1.0),
        ),
        Elevation::Floating => linear_gradient(
            180.0,
            linear_color_stop(rgb(theme::STEEL_600), 0.0),
            linear_color_stop(rgb(theme::STEEL_800), 1.0),
        ),
    }
}

/// Gunmetal steel panel at the given elevation with directional top-left lighting,
/// top specular catchlight rim, and cast [`BoxShadow`].
pub fn panel(elev: Elevation) -> Div {
    let border_col = match elev {
        Elevation::Recessed => theme::STEEL_500,
        Elevation::Flush => theme::STEEL_500,
        Elevation::Raised => theme::STEEL_500,
        Elevation::Floating => theme::STEEL_RIM_HI,
    };
    div()
        .bg(elevation_background(elev))
        .border_1()
        .border_color(rgb(border_col))
        .rounded(px(3.0))
        .shadow(elevation_shadows(elev))
        .text_color(rgb(theme::INK))
}

/// Recessed steel well (code editor, illustration bay, test-panel cells).
pub fn well() -> Div {
    panel(Elevation::Recessed)
}

/// Engraved uppercase display-face legend; text never renders under 11px.
pub fn engraved(text: impl Into<SharedString>, px_size: f32) -> Div {
    div()
        .font_family(theme::FONT_DISPLAY)
        .font_weight(FontWeight::BOLD)
        .text_size(px(px_size.max(theme::T11)))
        .text_color(rgb(theme::INK_3))
        .whitespace_nowrap()
        .child(text.into())
}

/// Beveled steel plate button; `pressed` flips the lighting gradient, swaps drop shadow for
/// the `Recessed` inset shadow pair, and shifts content 1px downward.
pub fn plate_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: PlateKind,
    pressed: bool,
) -> Stateful<Div> {
    let (bg_rest, bg_hover, border_col, text_col, font_fam) = match (kind, pressed) {
        (PlateKind::Primary, false) => (
            linear_gradient(
                180.0,
                linear_color_stop(rgb(theme::LAMP_AMBER_TOP), 0.0),
                linear_color_stop(rgb(theme::LAMP_AMBER_BOT), 1.0),
            ),
            linear_gradient(
                180.0,
                linear_color_stop(rgb(0xFFD588), 0.0),
                linear_color_stop(rgb(theme::AMBER), 1.0),
            ),
            rgb(theme::AMBER),
            rgb(theme::STEEL_950),
            theme::FONT_DISPLAY,
        ),
        (PlateKind::Primary, true) => (
            linear_gradient(
                180.0,
                linear_color_stop(rgb(theme::LAMP_AMBER_BOT), 0.0),
                linear_color_stop(rgb(theme::LAMP_AMBER_TOP), 1.0),
            ),
            linear_gradient(
                180.0,
                linear_color_stop(rgb(theme::LAMP_AMBER_BOT), 0.0),
                linear_color_stop(rgb(theme::LAMP_AMBER_TOP), 1.0),
            ),
            rgb(theme::AMBER),
            rgb(theme::STEEL_950),
            theme::FONT_DISPLAY,
        ),
        (PlateKind::Danger, false) => (
            linear_gradient(
                180.0,
                linear_color_stop(rgb(theme::LAMP_RED_TOP), 0.0),
                linear_color_stop(rgb(theme::LAMP_RED_BOT), 1.0),
            ),
            linear_gradient(
                180.0,
                linear_color_stop(rgb(0xFFA89F), 0.0),
                linear_color_stop(rgb(theme::SIG_X), 1.0),
            ),
            rgb(theme::SIG_X),
            rgb(theme::STEEL_950),
            theme::FONT_DISPLAY,
        ),
        (PlateKind::Danger, true) => (
            linear_gradient(
                180.0,
                linear_color_stop(rgb(theme::LAMP_RED_BOT), 0.0),
                linear_color_stop(rgb(theme::LAMP_RED_TOP), 1.0),
            ),
            linear_gradient(
                180.0,
                linear_color_stop(rgb(theme::LAMP_RED_BOT), 0.0),
                linear_color_stop(rgb(theme::LAMP_RED_TOP), 1.0),
            ),
            rgb(theme::SIG_X),
            rgb(theme::STEEL_950),
            theme::FONT_DISPLAY,
        ),
        (PlateKind::Secondary, false) => (
            linear_gradient(
                180.0,
                linear_color_stop(rgb(theme::STEEL_700), 0.0),
                linear_color_stop(rgb(theme::STEEL_800), 1.0),
            ),
            linear_gradient(
                180.0,
                linear_color_stop(rgb(theme::STEEL_600), 0.0),
                linear_color_stop(rgb(theme::STEEL_700), 1.0),
            ),
            rgb(theme::STEEL_500),
            rgb(theme::INK),
            theme::FONT_MONO,
        ),
        (PlateKind::Secondary, true) => (
            linear_gradient(
                180.0,
                linear_color_stop(rgb(theme::STEEL_950), 0.0),
                linear_color_stop(rgb(theme::STEEL_900), 1.0),
            ),
            linear_gradient(
                180.0,
                linear_color_stop(rgb(theme::STEEL_950), 0.0),
                linear_color_stop(rgb(theme::STEEL_900), 1.0),
            ),
            rgb(theme::AMBER),
            rgb(theme::INK),
            theme::FONT_MONO,
        ),
        (PlateKind::Ghost, false) => (
            linear_gradient(
                180.0,
                linear_color_stop(rgb(theme::STEEL_800), 0.0),
                linear_color_stop(rgb(theme::STEEL_900), 1.0),
            ),
            linear_gradient(
                180.0,
                linear_color_stop(rgb(theme::STEEL_700), 0.0),
                linear_color_stop(rgb(theme::STEEL_800), 1.0),
            ),
            rgb(theme::STEEL_500),
            rgb(theme::INK_2),
            theme::FONT_MONO,
        ),
        (PlateKind::Ghost, true) => (
            linear_gradient(
                180.0,
                linear_color_stop(rgb(theme::STEEL_950), 0.0),
                linear_color_stop(rgb(theme::STEEL_900), 1.0),
            ),
            linear_gradient(
                180.0,
                linear_color_stop(rgb(theme::STEEL_950), 0.0),
                linear_color_stop(rgb(theme::STEEL_900), 1.0),
            ),
            rgb(theme::STEEL_RIM_HI),
            rgb(theme::INK),
            theme::FONT_MONO,
        ),
    };

    let shadows = if pressed {
        elevation_shadows(Elevation::Recessed)
    } else if matches!(kind, PlateKind::Primary | PlateKind::Danger) {
        elevation_shadows(Elevation::Raised)
    } else {
        elevation_shadows(Elevation::Flush)
    };

    let mut btn = div()
        .id(id)
        .h_flex()
        .items_center()
        .justify_center()
        .gap_1p5()
        .flex_shrink_0()
        .whitespace_nowrap()
        .h(px(32.0))
        .px_3()
        .rounded(px(3.0))
        .cursor(CursorStyle::Arrow)
        .bg(bg_rest)
        .border_1()
        .border_color(border_col)
        .shadow(shadows)
        .font_family(font_fam)
        .font_weight(FontWeight::BOLD)
        .text_size(px(if matches!(kind, PlateKind::Primary | PlateKind::Danger) {
            theme::T15
        } else {
            theme::T13
        }))
        .text_color(text_col)
        .hover(move |s| s.bg(bg_hover).border_color(rgb(theme::STEEL_RIM_HI)))
        .active(|s| {
            s.bg(linear_gradient(
                180.0,
                linear_color_stop(rgb(theme::STEEL_950), 0.0),
                linear_color_stop(rgb(theme::STEEL_900), 1.0),
            ))
            .shadow(elevation_shadows(Elevation::Recessed))
            .pt(px(1.0))
        });

    if pressed {
        btn = btn.pt(px(1.0));
    }

    btn.child(label.into())
}

/// Rectangular backlit engraved annunciator lamp — signature Flight Bench element.
///
/// Off: smoked recessed glass lens (`LAMP_OFF`) with faintly etched silkscreen legend.
/// Lit (`Amber` / `Green` / `Red` / `Ice`): backlit top-to-bottom lens gradient, crisp inner
/// specular rim, subtle colored outer bloom `BoxShadow`, and dark engraved ink legend (`STEEL_950`).
/// Zero circular geometry (`rounded(px(2.0))` strictly).
pub fn annunciator(legend: impl Into<SharedString>, state: LampState, w: f32, h: f32) -> Div {
    let lit = state != LampState::Off;
    let (top_hex, bot_hex, glow_hex) = lamp_palette(state);

    let bg = linear_gradient(
        180.0,
        linear_color_stop(rgb(top_hex), 0.0),
        linear_color_stop(rgb(bot_hex), 1.0),
    );

    let shadows = if lit {
        vec![
            BoxShadow::new(px(0.0), px(0.0), theme::rgba_hex(glow_hex, 0.42).into())
                .blur_radius(px(10.0)),
            BoxShadow::new(px(0.0), px(1.0), theme::rgba_hex(0xFFFFFF, 0.45).into())
                .blur_radius(px(0.0))
                .inset(),
            BoxShadow::new(px(0.0), px(-1.0), theme::rgba_hex(theme::SHADOW_INK, 0.35).into())
                .blur_radius(px(0.0))
                .inset(),
        ]
    } else {
        vec![
            BoxShadow::new(px(0.0), px(2.0), theme::rgba_hex(theme::SHADOW_INK, 0.78).into())
                .blur_radius(px(4.0))
                .inset(),
            BoxShadow::new(px(0.0), px(-1.0), theme::rgba_hex(0xFFFFFF, 0.05).into())
                .blur_radius(px(0.0))
                .inset(),
        ]
    };

    let font_px = if h >= 28.0 { theme::T13 } else { theme::T11 };

    div()
        .h_flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .w(px(w))
        .h(px(h))
        .rounded(px(2.0))
        .bg(bg)
        .border_1()
        .border_color(if lit {
            rgb(top_hex)
        } else {
            rgb(theme::STEEL_500)
        })
        .shadow(shadows)
        .font_family(if w >= 48.0 {
            theme::FONT_DISPLAY
        } else {
            theme::FONT_MONO
        })
        .font_weight(FontWeight::BOLD)
        .text_size(px(font_px))
        .text_color(if lit {
            rgb(theme::STEEL_950)
        } else {
            theme::rgba_hex(theme::SILK, 0.30)
        })
        .child(legend.into())
}

/// Alias for [`annunciator`] matching the Flight Bench annunciator lamp naming.
pub fn annunciator_lamp(legend: impl Into<SharedString>, state: LampState, w: f32, h: f32) -> Div {
    annunciator(legend, state, w, h)
}

/// Row of rectangular backlit segments (10×18, 3px gap); the first `lit` segments glow in `state`.
pub fn bar_graph(segments: usize, lit: usize, state: LampState) -> Div {
    let (top_hex, bot_hex, glow_hex) = lamp_palette(state);
    let mut row = div().h_flex().items_center().gap(px(3.0));
    for i in 0..segments {
        let on = i < lit && state != LampState::Off;
        let seg = if on {
            div()
                .w(px(10.0))
                .h(px(18.0))
                .rounded(px(2.0))
                .bg(linear_gradient(
                    180.0,
                    linear_color_stop(rgb(top_hex), 0.0),
                    linear_color_stop(rgb(bot_hex), 1.0),
                ))
                .border_1()
                .border_color(rgb(top_hex))
                .shadow(vec![
                    BoxShadow::new(px(0.0), px(0.0), theme::rgba_hex(glow_hex, 0.45).into())
                        .blur_radius(px(6.0)),
                ])
        } else {
            div()
                .w(px(10.0))
                .h(px(18.0))
                .rounded(px(2.0))
                .bg(rgb(theme::LAMP_OFF))
                .border_1()
                .border_color(rgb(theme::STEEL_500))
                .shadow(vec![
                    BoxShadow::new(px(0.0), px(1.5), theme::rgba_hex(theme::SHADOW_INK, 0.7).into())
                        .blur_radius(px(3.0))
                        .inset(),
                ])
        };
        row = row.child(seg);
    }
    row
}

/// Amber diagonal hazard-striped banner (used for `SYNTH HALTED`, read-only structure notices).
pub fn hazard_bar(text: impl Into<SharedString>) -> Div {
    div()
        .h_flex()
        .items_center()
        .px_2p5()
        .h(px(30.0))
        .rounded(px(2.0))
        .bg(rgb(theme::STEEL_900))
        .border_1()
        .border_color(rgb(theme::AMBER))
        .shadow(elevation_shadows(Elevation::Raised))
        .child(
            div()
                .h_flex()
                .items_center()
                .w_full()
                .h(px(22.0))
                .px_2()
                .bg(pattern_slash(
                    theme::rgba_hex(theme::AMBER, 0.24),
                    4.0,
                    12.0,
                ))
                .child(
                    div()
                        .px_2()
                        .py(px(1.0))
                        .rounded(px(2.0))
                        .bg(rgb(theme::STEEL_900))
                        .font_family(theme::FONT_MONO)
                        .font_weight(FontWeight::BOLD)
                        .text_size(px(theme::T11))
                        .text_color(rgb(theme::AMBER))
                        .child(text.into()),
                ),
        )
}

// ---------------------------------------------------------------------------
// Canvas Material Painters (GPUI Window Direct Drawing)
// ---------------------------------------------------------------------------

/// Paint a raised gunmetal steel plate with directional drop shadow, surface gradient,
/// crisp perimeter stroke, and 1px top specular rim highlight.
pub fn paint_raised_rect(window: &mut Window, b: Bounds<Pixels>, radius: f32, zoom: f32) {
    let z = zoom.clamp(0.5, 2.0);
    let r = px((radius * z).max(1.5));
    let shadows = [
        BoxShadow::new(px(0.0), px(1.0 * z), theme::rgba_hex(theme::SHADOW_INK, 0.90).into())
            .blur_radius(px(0.0)),
        BoxShadow::new(px(1.5 * z), px(3.0 * z), theme::rgba_hex(theme::SHADOW_INK, 0.55).into())
            .blur_radius(px(6.0 * z)),
    ];
    window.paint_drop_shadows(b, Corners::all(r), &shadows);

    let bg = linear_gradient(
        180.0,
        linear_color_stop(rgb(theme::STEEL_700), 0.0),
        linear_color_stop(rgb(theme::STEEL_800), 1.0),
    );
    window.paint_quad(quad(
        b,
        r,
        bg,
        px(1.0),
        rgb(theme::STEEL_500),
        BorderStyle::Solid,
    ));

    // Top specular rim catchlight inside the top edge
    if b.size.width.as_f32() > 6.0 && b.size.height.as_f32() > 4.0 {
        let rim = Bounds::new(
            point(px(b.origin.x.as_f32() + 2.0), px(b.origin.y.as_f32() + 1.0)),
            size(px((b.size.width.as_f32() - 4.0).max(1.0)), px(1.0)),
        );
        window.paint_quad(fill(rim, theme::rgba_hex(theme::STEEL_RIM_HI, 0.55)));
    }
}

/// Paint a recessed steel well with inner shadow depth and subtle bottom specular rim.
pub fn paint_recessed_rect(window: &mut Window, b: Bounds<Pixels>, radius: f32) {
    let r = px(radius.max(1.0));
    let bg = linear_gradient(
        180.0,
        linear_color_stop(rgb(theme::STEEL_950), 0.0),
        linear_color_stop(rgb(theme::STEEL_900), 1.0),
    );
    window.paint_quad(quad(
        b,
        r,
        bg,
        px(1.0),
        rgb(theme::STEEL_500),
        BorderStyle::Solid,
    ));

    let inset_shadows = [
        BoxShadow::new(px(0.0), px(2.0), theme::rgba_hex(theme::SHADOW_INK, 0.72).into())
            .blur_radius(px(5.0))
            .inset(),
        BoxShadow::new(px(0.0), px(-1.0), theme::rgba_hex(0xFFFFFF, 0.05).into())
            .blur_radius(px(0.0))
            .inset(),
    ];
    window.paint_inset_shadows(b, Corners::all(r), &inset_shadows);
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

/// Paint a rectangular backlit engraved annunciator lamp directly onto a canvas.
///
/// Renders outer bloom shadow when lit, smoked recessed glass when off, vertical backlit gradient
/// lens, top specular catchlight, and centered engraved `Barlow Condensed` legend (`>= 11px` floor).
pub fn paint_lamp(
    window: &mut Window,
    cx: &mut App,
    b: Bounds<Pixels>,
    legend: &str,
    state: LampState,
    zoom: f32,
) {
    let z = zoom.clamp(0.5, 2.0);
    let r = px((2.0 * z).max(1.5));
    let lit = state != LampState::Off;
    let (top_hex, bot_hex, glow_hex) = lamp_palette(state);

    // Outer colored bloom on lit lamps
    if lit {
        let bloom = [BoxShadow::new(
            px(0.0),
            px(0.0),
            theme::rgba_hex(glow_hex, 0.45).into(),
        )
        .blur_radius(px(14.0 * z))];
        window.paint_drop_shadows(b, Corners::all(r), &bloom);
    }

    // Lens fill gradient
    let bg = linear_gradient(
        180.0,
        linear_color_stop(rgb(top_hex), 0.0),
        linear_color_stop(rgb(bot_hex), 1.0),
    );
    window.paint_quad(quad(
        b,
        r,
        bg,
        px(1.0),
        if lit {
            rgb(top_hex)
        } else {
            rgb(theme::STEEL_500)
        },
        BorderStyle::Solid,
    ));

    // Inset depth shadow (unlit) or subtle inner rim (lit)
    if lit {
        let top_highlight = Bounds::new(
            point(px(b.origin.x.as_f32() + 2.0), px(b.origin.y.as_f32() + 1.5)),
            size(px((b.size.width.as_f32() - 4.0).max(1.0)), px(1.0)),
        );
        window.paint_quad(fill(top_highlight, theme::rgba_hex(0xFFFFFF, 0.45)));
    } else {
        let inset = [BoxShadow::new(
            px(0.0),
            px(2.0 * z),
            theme::rgba_hex(theme::SHADOW_INK, 0.75).into(),
        )
        .blur_radius(px(4.0 * z))
        .inset()];
        window.paint_inset_shadows(b, Corners::all(r), &inset);
    }

    // Engraved legend text (>= 11px floor; hidden if lens is tiny at extreme zoom-out)
    if !legend.is_empty() && b.size.height.as_f32() >= 12.0 && zoom >= 0.6 {
        let font_px = (12.0 * z).max(theme::T11);
        let text_col: Rgba = if lit {
            rgb(theme::STEEL_950)
        } else {
            theme::rgba_hex(theme::SILK, 0.30)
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

/// Paint a machined hex-socket mounting screw (6-sided hexagon — never a circle).
pub fn paint_hex_screw(window: &mut Window, center: Point<Pixels>, across: f32) {
    let outer = hex_vertices(center, across);
    let mut head_pb = PathBuilder::fill();
    head_pb.add_polygon(&outer, true);
    if let Ok(path) = head_pb.build() {
        window.paint_path(
            path,
            linear_gradient(
                180.0,
                linear_color_stop(rgb(theme::STEEL_500), 0.0),
                linear_color_stop(rgb(theme::STEEL_700), 1.0),
            ),
        );
    }

    // 1px top specular bevel edge across the top flats
    let mut top_rim = PathBuilder::stroke(px(1.0));
    top_rim.move_to(outer[3]);
    top_rim.line_to(outer[4]);
    top_rim.line_to(outer[5]);
    if let Ok(path) = top_rim.build() {
        window.paint_path(path, theme::rgba_hex(theme::STEEL_RIM_HI, 0.70));
    }

    // Dark recessed inner hex socket
    let inner = hex_vertices(center, across * 0.48);
    let mut sock_pb = PathBuilder::fill();
    sock_pb.add_polygon(&inner, true);
    if let Ok(path) = sock_pb.build() {
        window.paint_path(path, rgb(theme::STEEL_950));
    }
}

/// Paint diagonal hazard stripes across `b` using GPUI's native `pattern_slash` fill.
pub fn paint_hazard_stripes(window: &mut Window, b: Bounds<Pixels>, color: Rgba) {
    window.paint_quad(fill(b, pattern_slash(color, 2.5, 8.0)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn elevation_recipes_produce_non_empty_box_shadows() {
        for elev in [
            Elevation::Recessed,
            Elevation::Flush,
            Elevation::Raised,
            Elevation::Floating,
        ] {
            let shadows = elevation_shadows(elev);
            assert!(!shadows.is_empty(), "expected BoxShadow stack for {elev:?}");
        }
        assert!(elevation_shadows(Elevation::Recessed)
            .iter()
            .any(|s| s.inset));
        assert!(elevation_shadows(Elevation::Floating)
            .iter()
            .any(|s| !s.inset && s.blur_radius.as_f32() >= 30.0));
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
