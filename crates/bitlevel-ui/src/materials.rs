//! Solder-Mask Flight Bench material primitives (Phase 6 contract surface).
//!
//! Every signature here is shared by all four worktrees. The bodies are deliberately flat
//! (plain styled divs, single quads); the materials worktree replaces them with the lit
//! elevation recipes from the spec without changing a signature.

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

/// Lit lens color (top of the gradient) for a lamp state.
fn lamp_hex(state: LampState) -> u32 {
    match state {
        LampState::Off => theme::LAMP_OFF,
        LampState::Amber => theme::LAMP_AMBER_TOP,
        LampState::Green => theme::LAMP_GREEN_TOP,
        LampState::Red => theme::LAMP_RED_TOP,
        LampState::Ice => theme::LAMP_ICE_TOP,
    }
}

/// Steel panel at the given elevation.
pub fn panel(elev: Elevation) -> Div {
    let fill = match elev {
        Elevation::Recessed => theme::STEEL_900,
        Elevation::Flush => theme::STEEL_800,
        Elevation::Raised => theme::STEEL_700,
        Elevation::Floating => theme::STEEL_600,
    };
    div()
        .bg(rgb(fill))
        .border_1()
        .border_color(rgb(theme::STEEL_500))
        .rounded(px(3.0))
        .text_color(rgb(theme::INK))
}

/// Recessed well (code editor, illustration bay, test cells).
pub fn well() -> Div {
    panel(Elevation::Recessed)
}

/// Engraved display-face legend; text never renders under 11px.
pub fn engraved(text: impl Into<SharedString>, px_size: f32) -> Div {
    div()
        .font_family(theme::FONT_DISPLAY)
        .font_weight(FontWeight::BOLD)
        .text_size(px(px_size.max(theme::T11)))
        .text_color(rgb(theme::INK_3))
        .whitespace_nowrap()
        .child(text.into())
}

/// Steel plate button; `pressed` renders the recessed state.
pub fn plate_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: PlateKind,
    pressed: bool,
) -> Stateful<Div> {
    let (fill, text) = match (kind, pressed) {
        (PlateKind::Primary, _) => (theme::AMBER, theme::STEEL_950),
        (PlateKind::Danger, _) => (theme::SIG_X, theme::STEEL_950),
        (PlateKind::Secondary, true) | (PlateKind::Ghost, true) => (theme::STEEL_900, theme::INK),
        (PlateKind::Secondary, false) => (theme::STEEL_700, theme::INK),
        (PlateKind::Ghost, false) => (theme::STEEL_800, theme::INK_2),
    };
    div()
        .id(id)
        .h_flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .whitespace_nowrap()
        .h(px(32.0))
        .px_3()
        .rounded(px(3.0))
        .cursor(CursorStyle::Arrow)
        .bg(rgb(fill))
        .border_1()
        .border_color(rgb(theme::STEEL_500))
        .font_family(theme::FONT_DISPLAY)
        .font_weight(FontWeight::BOLD)
        .text_size(px(theme::T13))
        .text_color(rgb(text))
        .hover(|s| s.opacity(0.92))
        .child(label.into())
}

/// Rectangular backlit lamp with an engraved legend.
pub fn annunciator(legend: impl Into<SharedString>, state: LampState, w: f32, h: f32) -> Div {
    let lit = state != LampState::Off;
    div()
        .h_flex()
        .items_center()
        .justify_center()
        .w(px(w))
        .h(px(h))
        .rounded(px(2.0))
        .bg(rgb(lamp_hex(state)))
        .border_1()
        .border_color(rgb(theme::STEEL_500))
        .font_family(theme::FONT_MONO)
        .text_size(px(theme::T11))
        .text_color(if lit {
            rgb(theme::STEEL_950)
        } else {
            rgba_silk_dim()
        })
        .child(legend.into())
}

/// `silk` legend ink at 30% alpha for unlit lamps.
fn rgba_silk_dim() -> Rgba {
    theme::rgba_hex(theme::SILK, 0.30)
}

/// Row of rectangular segments (10×18, 3px gap); the first `lit` segments glow in `state`.
pub fn bar_graph(segments: usize, lit: usize, state: LampState) -> Div {
    let mut row = div().h_flex().gap(px(3.0));
    for i in 0..segments {
        let on = i < lit;
        row = row.child(
            div()
                .w(px(10.0))
                .h(px(18.0))
                .rounded(px(2.0))
                .bg(rgb(if on { lamp_hex(state) } else { theme::LAMP_OFF })),
        );
    }
    row
}

/// Amber hazard-bar with message text (synth halted, structure locked).
pub fn hazard_bar(text: impl Into<SharedString>) -> Div {
    div()
        .h_flex()
        .items_center()
        .px_3()
        .h(px(28.0))
        .bg(rgb(theme::STEEL_900))
        .border_1()
        .border_color(rgb(theme::AMBER))
        .font_family(theme::FONT_MONO)
        .text_size(px(theme::T11))
        .text_color(rgb(theme::AMBER))
        .child(text.into())
}

/// Paint a raised steel plate (canvas parts, ghosts). Flat in the contract stub.
pub fn paint_raised_rect(window: &mut Window, b: Bounds<Pixels>, radius: f32, zoom: f32) {
    window.paint_quad(quad(
        b,
        px(radius * zoom),
        rgb(theme::STEEL_700),
        px(1.0),
        rgb(theme::STEEL_500),
        BorderStyle::Solid,
    ));
}

/// Paint a recessed well. Flat in the contract stub.
pub fn paint_recessed_rect(window: &mut Window, b: Bounds<Pixels>, radius: f32) {
    window.paint_quad(quad(
        b,
        px(radius),
        rgb(theme::STEEL_900),
        px(1.0),
        rgb(theme::STEEL_500),
        BorderStyle::Solid,
    ));
}

/// Paint a 45°-chamfered rectangle. The stub paints a plain rect with the same fill and stroke.
pub fn paint_chamfer_rect(
    window: &mut Window,
    b: Bounds<Pixels>,
    chamfer: f32,
    fill: Background,
    stroke: Option<(f32, Rgba)>,
) {
    let _ = chamfer;
    let (width, color) = stroke.unwrap_or((0.0, rgba(0x0000_0000)));
    window.paint_quad(quad(b, px(0.0), fill, px(width), color, BorderStyle::Solid));
}

/// Paint a rectangular annunciator lamp. The stub paints the lens only (no legend text).
pub fn paint_lamp(
    window: &mut Window,
    _cx: &mut App,
    b: Bounds<Pixels>,
    legend: &str,
    state: LampState,
    zoom: f32,
) {
    let _ = legend;
    window.paint_quad(quad(
        b,
        px(2.0 * zoom),
        rgb(lamp_hex(state)),
        px(1.0),
        rgb(theme::STEEL_500),
        BorderStyle::Solid,
    ));
}

/// Paint a hex-socket screw head. The stub paints a square of `across` px.
pub fn paint_hex_screw(window: &mut Window, center: Point<Pixels>, across: f32) {
    let half = across * 0.5;
    window.paint_quad(fill(
        Bounds::new(
            point(px(center.x.as_f32() - half), px(center.y.as_f32() - half)),
            size(px(across), px(across)),
        ),
        rgb(theme::STEEL_500),
    ));
}

/// Paint diagonal hazard stripes over `b`. The stub paints a flat translucent wash.
pub fn paint_hazard_stripes(window: &mut Window, b: Bounds<Pixels>, color: Rgba) {
    window.paint_quad(fill(b, color));
}
