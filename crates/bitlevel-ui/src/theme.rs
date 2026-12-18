//! BitLevel **"Solder-Mask Flight Bench"** visual identity, palette tokens, and GPUI styling helpers.
//!
//! Hardware-workbench aesthetic:
//! - Green-black solder-mask PCB (`#0A1310` / `#0E1A15`) with etched copper traces and silkscreen ink
//! - Gunmetal avionics test rig (`#181B1F` / `#20242A`) with directional top-left lighting & specular rims
//! - Single locked primary action accent: Signal Amber (`#F2A33A`)
//! - Phosphor Lime-Mint (`#3EE67B`) for active Logic `1`, passing checks, and lit green annunciators
//! - Vermilion (`#F25C54`) for `X`/errors, Quartz Ice (`#7EB8DA`) for `Z`, Gold (`#D4A955`) for IC leads
//! - Bundled `Barlow Condensed` display face & `JetBrains Mono` telemetry face (`>= 11px` floor).

use crate::materials::{self, Elevation};
use bitlevel_core::{LogicBit, LogicVec, Medal, Severity, TierId};
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;
use std::sync::OnceLock;
use std::time::Duration;

// ---------------------------------------------------------------------------
// Surface & Border Palette ("Anodized Silicon Bench")
// ---------------------------------------------------------------------------

pub const BG_VOID: u32 = 0x0F1012;
pub const BG_RECESSED: u32 = 0x111316;
pub const BG_CANVAS: u32 = 0x16181B;
pub const BG_SURFACE: u32 = 0x1A1D22;
pub const BG_CHROME: u32 = 0x1D2025;
pub const BG_PANEL: u32 = 0x1D2025;
pub const BG_CERAMIC: u32 = 0x242830;
pub const BG_ELEVATED: u32 = 0x262A32;
pub const BG_TOOLBAR: u32 = 0x1A1D22;
pub const BG_HOVER: u32 = 0x2B303A;
pub const BG_ACTIVE: u32 = 0x343A46;

pub const GRID_MINOR: u32 = 0x23262C;
pub const GRID_MAJOR: u32 = 0x333842;

pub const BORDER_SUBTLE: u32 = 0x282C34;
pub const BORDER_DEFAULT: u32 = 0x343944;
pub const BORDER_RIM: u32 = 0x3C424F;
pub const BORDER_STRONG: u32 = 0x4C5363;
pub const BORDER_ACCENT: u32 = 0xE89B2D;

/// Translucent anodized chrome surface (`#1D2025` @ ~92% alpha) for floating workbench overlays.
pub const CHROME_GLASS_RGBA: u32 = 0x1D2025EB;
/// Translucent modal backdrop scrim (`#0B0C0E` @ ~72% alpha).
pub const MODAL_SCRIM_RGBA: u32 = 0x0B0C0EB8;

// ---------------------------------------------------------------------------
// Typography Palette (WCAG AA ≥ 4.5:1 on graphite / anodized surfaces)
// ---------------------------------------------------------------------------

pub const TEXT_PRIMARY: u32 = 0xECEAE4; // Warm off-white silkscreen ink
pub const TEXT_SECONDARY: u32 = 0xB0B5BF; // Brushed aluminum secondary
pub const TEXT_MUTED: u32 = 0x8C939E; // Etched steel metadata
pub const TEXT_INVERSE: u32 = 0x0F1012; // Dark ink on amber/phosphor pills

// ---------------------------------------------------------------------------
// Hardware Signal & Metallic Palette
// ---------------------------------------------------------------------------

pub const SIG_ZERO: u32 = COPPER_DIM; // Logic 0 is copper, never gray
pub const SIG_LOW: u32 = SIG_ZERO;
pub const SIG_ONE: u32 = 0x3EE67B; // Luminous Phosphor Lime-Mint (logic 1)
pub const SIG_HIGH: u32 = SIG_ONE;
pub const SIG_HIGH_CORE: u32 = 0xC2FFD8; // Specular core of animated pulse beads
pub const SIG_X: u32 = 0xF25C54; // Signal Vermilion (unknown / contention X)
pub const SIG_Z: u32 = 0x7EB8DA; // Cool Quartz Ice (high-impedance Z)
pub const SIG_BUS: u32 = 0xCBD3DB; // Tinned trace (non-zero multi-bit bus)
pub const PIN_GOLD: u32 = 0xD4A955; // Gold-plated IC legs & solder pads
pub const LED_OFF_BG: u32 = 0x342429; // Matte unlit LED bezel tint
pub const LED_OFF_RIM: u32 = 0x6A3F47; // Subtle unlit LED rim

// ---------------------------------------------------------------------------
// Semantic, Accent & Medal Tokens (Single Locked Amber Accent)
// ---------------------------------------------------------------------------

pub const ACCENT_AMBER: u32 = 0xE89B2D;
pub const ACCENT_PRIMARY: u32 = ACCENT_AMBER;
pub const ACCENT_SECONDARY: u32 = 0xD4A955; // Warm brass secondary
pub const SUCCESS: u32 = 0x3EE67B; // Phosphor pass / logic HIGH
pub const WARNING: u32 = 0xE89B2D; // Signal amber caution
pub const DANGER: u32 = 0xF25C54; // Signal vermilion error
pub const INFO: u32 = 0x7EB8DA; // Quartz telemetry info

pub const MEDAL_BRONZE: u32 = 0xC97A40;
pub const MEDAL_SILVER: u32 = 0xC8CDD6;
pub const MEDAL_GOLD: u32 = 0xF0B840;
pub const MEDAL_SILICON: u32 = 0x3EE67B;

// ---------------------------------------------------------------------------
// Phase 6 · Solder-Mask Flight Bench tokens (names are contract, values are tunable by W1)
// ---------------------------------------------------------------------------

// Board (solder mask)
pub const MASK_DEEP: u32 = 0x0A1310; // board base fill
pub const MASK: u32 = 0x0E1A15; // board mid tone, ruler gutter
pub const MASK_HAIR: u32 = 0x162720; // minor grid hairline
pub const MASK_HAIR_MAJOR: u32 = 0x1E3529; // major grid hairline
pub const COPPER: u32 = 0xB87333; // ruler ticks, idle-pad edges, title block rules
pub const COPPER_DIM: u32 = 0x6E4A2F; // logic-0 trace
pub const COPPER_HI: u32 = 0xD9925A; // logic-0 trace center highlight
pub const SILK: u32 = 0xE9E4D4; // silkscreen ink, primary text on board
pub const SILK_DIM: u32 = 0x9AA49A; // secondary silkscreen

// Bench (gunmetal steel)
pub const STEEL_950: u32 = 0x0C0E10; // window void, behind panels
pub const STEEL_900: u32 = 0x121417; // recessed wells
pub const STEEL_800: u32 = 0x181B1F; // panel base
pub const STEEL_700: u32 = 0x20242A; // raised plate
pub const STEEL_600: u32 = 0x2A2F37; // hover plate
pub const STEEL_500: u32 = 0x363C46; // pressed edge / dividers
pub const STEEL_RIM_HI: u32 = 0x58606D; // 1px top specular rim
pub const SHADOW_INK: u32 = 0x040506; // drop silhouettes (never pure black)
pub const INK: u32 = 0xEDEAE2; // primary text on steel
pub const INK_2: u32 = 0xB4B9C2; // secondary text
pub const INK_3: u32 = 0x8B929D; // metadata (>= 4.5:1 on STEEL_800)

// Signals and lamps (SIG_ZERO, SIG_ONE, SIG_X, SIG_Z, SIG_BUS live in the signal palette above)
pub const SIG_ONE_CORE: u32 = 0xC2FFD8; // glow core
pub const AMBER: u32 = 0xF2A33A; // single action accent: TEST, selection, amber lamps
pub const LAMP_OFF: u32 = 0x1B1613; // smoked lens
pub const LAMP_AMBER_TOP: u32 = 0xFFC86E;
pub const LAMP_AMBER_BOT: u32 = 0xE0861C;
pub const LAMP_GREEN_TOP: u32 = 0x9CFFC0;
pub const LAMP_GREEN_BOT: u32 = 0x2DBE62;
pub const LAMP_RED_TOP: u32 = 0xFF948A;
pub const LAMP_RED_BOT: u32 = 0xCF3E35;
pub const LAMP_ICE_TOP: u32 = 0xBFE6F7; // contract addition: `LampState::Ice` lens
pub const LAMP_ICE_BOT: u32 = 0x4F9CC4;

// Type: bundled OFL faces (see `fonts.rs`) with system fallbacks named only here.
pub const FONT_DISPLAY: &str = "Barlow Condensed";
pub const FONT_MONO: &str = "JetBrains Mono";
pub const FONT_DISPLAY_FALLBACK: &str = "DIN Condensed";
pub const FONT_MONO_FALLBACK: &str = "Menlo";

// Type scale (ratio ~1.33, base 13). No text under 11px anywhere.
pub const T11: f32 = 11.0; // mono legends only
pub const T13: f32 = 13.0; // body
pub const T15: f32 = 15.0; // goal sentence, card titles
pub const T20: f32 = 20.0; // section heads
pub const T28: f32 = 28.0; // mission title
pub const T40: f32 = 40.0; // big readouts

// Motion (all ease-out cubic, no bounce).
pub const MOTION_PRESS: Duration = Duration::from_millis(90);
pub const MOTION_SWEEP: Duration = Duration::from_millis(180);
pub const MOTION_PANEL: Duration = Duration::from_millis(220);
pub const MOTION_MECH: Duration = Duration::from_millis(320);

/// Ease-out cubic on `t` in `0.0..=1.0` (clamped).
pub fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

/// Register the bundled Barlow Condensed and JetBrains Mono faces with the GPUI text system.
/// Call once at startup, right after `gpui_kit::init(cx)`.
pub fn register_fonts(cx: &mut App) {
    let _ = crate::fonts::register(cx);
}

/// True when `BITLEVEL_REDUCE_MOTION=1` is set in the environment; animations snap immediately.
pub fn reduce_motion() -> bool {
    static REDUCE: OnceLock<bool> = OnceLock::new();
    *REDUCE.get_or_init(|| {
        std::env::var("BITLEVEL_REDUCE_MOTION")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
    })
}

/// Construct a GPUI [`Font`] using the bundled `Barlow Condensed` display face with macOS fallback.
pub fn display_font(weight: FontWeight) -> Font {
    Font {
        family: FONT_DISPLAY.into(),
        features: FontFeatures::default(),
        fallbacks: Some(FontFallbacks::from_fonts(vec![
            FONT_DISPLAY_FALLBACK.to_string(),
        ])),
        weight,
        style: FontStyle::Normal,
    }
}

/// Construct a GPUI [`Font`] using the bundled `JetBrains Mono` face with fallback.
pub fn mono_font(weight: FontWeight) -> Font {
    Font {
        family: FONT_MONO.into(),
        features: FontFeatures::default(),
        fallbacks: Some(FontFallbacks::from_fonts(vec![
            FONT_MONO_FALLBACK.to_string(),
        ])),
        weight,
        style: FontStyle::Normal,
    }
}

// ---------------------------------------------------------------------------
// Domain Color Mappers
// ---------------------------------------------------------------------------

/// Map a 4-state [`LogicBit`] to its hardware signal color.
pub fn signal_color(bit: LogicBit) -> Rgba {
    match bit {
        LogicBit::Zero => rgb(SIG_ZERO),
        LogicBit::One => rgb(SIG_ONE),
        LogicBit::X => rgb(SIG_X),
        LogicBit::Z => rgb(SIG_Z),
    }
}

/// Map a multi-bit [`LogicVec`] to its signal color (1-bit uses bit color; buses use amber-copper).
pub fn logic_vec_color(vec: &LogicVec) -> Rgba {
    if vec.width() == 1 {
        return signal_color(vec.get(0));
    }
    if vec.has_unknown() {
        rgb(SIG_X)
    } else if vec.has_high_z() {
        rgb(SIG_Z)
    } else if vec.to_u128() == Some(0) {
        rgb(SIG_ZERO)
    } else {
        rgb(SIG_BUS)
    }
}

/// Map a campaign [`TierId`] to its restrained hardware-bench accent color.
pub fn tier_color(tier: TierId) -> Rgba {
    match tier {
        TierId::Tier1Logic => rgb(0x3EE67B), // Phosphor Emerald
        TierId::Tier2Sequential => rgb(0xE89B2D), // Signal Amber
        TierId::Tier3HdlBridge => rgb(0x7EB8DA), // Quartz Ice
        TierId::Tier4CpuArch => rgb(0xD4A955), // Anodized Brass
        TierId::Tier5AssemblyC => rgb(0xE07A5F), // Copper Oxide
        TierId::Tier6ProtocolAsic => rgb(0x52D1B8), // Silicon Mint
        TierId::Tier7Machine32 => rgb(0xFF7B54), // Doom Vermilion
    }
}

/// Map an earned [`Medal`] to its display color.
pub fn medal_color(medal: Medal) -> Rgba {
    match medal {
        Medal::Cleared => rgb(MEDAL_BRONZE),
        Medal::EfficiencyStar => rgb(MEDAL_SILVER),
        Medal::SpeedStar => rgb(MEDAL_GOLD),
        Medal::ArchitectCrown => rgb(MEDAL_SILICON),
    }
}

/// Map a [`Severity`] to its diagnostic accent color.
pub fn severity_color(sev: Severity) -> Rgba {
    match sev {
        Severity::Error => rgb(DANGER),
        Severity::Warning => rgb(WARNING),
        Severity::Info => rgb(INFO),
        Severity::Hint => rgb(TEXT_SECONDARY),
    }
}

/// Build an [`Rgba`] color from a 24-bit RGB hex value and explicit alpha (`0.0..=1.0`).
pub fn rgba_hex(hex: u32, alpha: f32) -> Rgba {
    let mut c = rgb(hex);
    c.a = alpha;
    c
}

// ---------------------------------------------------------------------------
// Flight Bench Surface & Control Constructors (delegating to `materials.rs`)
// ---------------------------------------------------------------------------

/// Elevated floating gunmetal chassis for pop-outs, readouts, and tool palettes.
pub fn floating_tray() -> Div {
    materials::panel(Elevation::Floating)
}

/// Styled steel panel background container with hairline border.
pub fn panel_bg() -> Div {
    materials::panel(Elevation::Flush)
}

/// Raised steel hardware card with directional top specular rim and drop shadow.
pub fn card() -> Div {
    materials::panel(Elevation::Raised).v_flex().gap_2().p_3()
}

/// Flat status badge: tinted fill + accent text, no outline.
pub fn badge(label: impl Into<SharedString>, accent: Rgba) -> Div {
    let mut tint = accent;
    tint.a = 0.16;
    div()
        .h_flex()
        .items_center()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px_2()
        .py_0p5()
        .rounded(px(3.0))
        .bg(tint)
        .text_size(px(T11))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(accent)
        .child(label.into())
}

/// Flat pill with explicit background & foreground hex colors.
pub fn icon_pill(label: impl Into<SharedString>, bg_hex: u32, fg_hex: u32) -> Div {
    div()
        .h_flex()
        .items_center()
        .gap_1()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px_2()
        .py_0p5()
        .rounded(px(3.0))
        .bg(rgb(bg_hex))
        .text_size(px(T11))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(fg_hex))
        .child(label.into())
}

/// Quiet monospace keyboard shortcut cap (e.g., `⌘⏎`).
pub fn kbd_cap(shortcut: impl Into<SharedString>, on_accent: bool) -> Div {
    let (bg_col, fg_col) = if on_accent {
        (rgba_hex(STEEL_950, 0.18), rgb(STEEL_950))
    } else {
        (rgb(STEEL_900), rgb(INK_3))
    };
    div()
        .px_1()
        .py(px(1.0))
        .rounded(px(3.0))
        .bg(bg_col)
        .font_family(FONT_MONO)
        .text_size(px(T11))
        .text_color(fg_col)
        .child(shortcut.into())
}

// ---------------------------------------------------------------------------
// Keyboard focus (DESIGN.md: "Focus = 2 px amber ring")
// ---------------------------------------------------------------------------

/// Width of the keyboard focus ring.
pub const FOCUS_RING_W: f32 = 2.0;

/// Crisp (unblurred) ring band; `inset` draws it just inside the edge, else just outside.
fn ring_band(color: u32, inset: bool) -> BoxShadow {
    let band = BoxShadow::new(px(0.0), px(0.0), rgb(color).into())
        .blur_radius(px(0.0))
        .spread_radius(px(FOCUS_RING_W));
    if inset { band.inset() } else { band }
}

/// Ring for controls on steel or transparent fills: 2 px amber just inside the edge. It never
/// shifts layout and a clipping parent cannot cut it off.
pub fn focus_ring_shadows() -> Vec<BoxShadow> {
    vec![ring_band(AMBER, true)]
}

/// Ring for amber (accent) filled controls, where an amber band inside would vanish: 2 px amber
/// just outside the edge, separated from the fill by a 2 px dark band inside it.
pub fn focus_ring_on_fill_shadows() -> Vec<BoxShadow> {
    vec![ring_band(AMBER, false), ring_band(STEEL_950, true)]
}

/// Enter or Space with no modifiers: the keys that click a focused control.
pub fn is_activation_key(keystroke: &Keystroke) -> bool {
    matches!(keystroke.key.as_str(), "enter" | "space") && !keystroke.modifiers.modified()
}

/// Keyboard access for a clickable `div().id(..)`.
///
/// Makes the element a Tab stop and draws the 2 px amber ring only while it holds keyboard focus
/// (`focus_visible`: never after a mouse click). Enter/Space fire its `on_click` (GPUI sends a
/// `ClickEvent::Keyboard` on key-up) and stop there, so the board does not also step the clock.
/// A mouse click acts without taking focus, so the board or code editor keeps the keyboard.
pub trait FocusRing: StatefulInteractiveElement + Styled {
    /// Focus ring for a control on a steel or transparent fill.
    fn focus_ring(self) -> Self {
        keyboard_focusable(self, focus_ring_shadows())
    }

    /// Focus ring for an amber (accent) filled control.
    fn focus_ring_on_fill(self) -> Self {
        keyboard_focusable(self, focus_ring_on_fill_shadows())
    }
}

impl<E: StatefulInteractiveElement + Styled> FocusRing for E {}

fn keyboard_focusable<E: StatefulInteractiveElement + Styled>(el: E, ring: Vec<BoxShadow>) -> E {
    el.focusable()
        .tab_stop(true)
        .focus_visible(move |s| s.shadow(ring))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_key_down(|ev: &KeyDownEvent, _, cx| {
            if is_activation_key(&ev.keystroke) {
                cx.stop_propagation();
            }
        })
}

/// Modal focus: Tab stays inside `trap` (Base `Root` cycles Tab within a focus trap), and
/// whenever focus is outside it (on open, or after its target disappeared) focus moves to
/// `initial`, the modal's primary button, or to the trap itself when there is none.
pub fn hold_modal_focus(
    trap: &FocusHandle,
    initial: Option<&FocusHandle>,
    window: &mut Window,
    cx: &mut App,
) {
    if !trap.contains_focused(window, cx) {
        window.focus(initial.unwrap_or(trap), cx);
    }
}

/// Per-modal focus handles kept in element state: `(trap, primary)`. They live while the modal is
/// rendered, so each reopen starts fresh and lands on the primary button again.
pub fn modal_focus_handles(key: &str, window: &mut Window, cx: &mut App) -> (FocusHandle, FocusHandle) {
    let trap = window
        .use_keyed_state(SharedString::from(format!("{key}-trap")), cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone();
    let primary = window
        .use_keyed_state(SharedString::from(format!("{key}-primary")), cx, |_, cx| {
            cx.focus_handle().tab_stop(true)
        })
        .read(cx)
        .clone();
    (trap, primary)
}

/// Shared flat button body (DESIGN.md: flat fills, no borders/shadows/gradients).
fn flat_btn(id: impl Into<ElementId>, bg: Rgba, hover: Rgba, pressed: Rgba, fg: Rgba) -> Stateful<Div> {
    div()
        .id(id)
        .h_flex()
        .items_center()
        .justify_center()
        .gap_1p5()
        .flex_shrink_0()
        .whitespace_nowrap()
        .h(px(28.0))
        .px_2()
        .rounded(px(4.0))
        .cursor(CursorStyle::Arrow)
        .bg(bg)
        .text_size(px(T13))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(pressed))
        .focus_ring()
}

/// Secondary toolbar button; `active` = toggled on (amber-tinted fill).
pub fn top_bar_btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
) -> Stateful<Div> {
    let (bg, hover, fg) = if active {
        (rgba_hex(AMBER, 0.16), rgba_hex(AMBER, 0.22), rgb(AMBER))
    } else {
        (rgba_hex(STEEL_700, 0.0), rgb(STEEL_700), rgb(INK_2))
    };
    flat_btn(id, bg, hover, rgb(STEEL_900), fg).child(label.into())
}

/// Square icon toggle (28px); `selected` = amber-tinted fill.
pub fn icon_toggle_btn(
    id: impl Into<ElementId>,
    glyph: impl Into<SharedString>,
    selected: bool,
) -> Stateful<Div> {
    top_bar_btn(id, glyph, selected).min_w(px(28.0)).px_1p5()
}

/// Action button: `Some(color)` = flat filled primary with dark text, `None` = flat secondary.
pub fn action_btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    accent: Option<u32>,
) -> Stateful<Div> {
    let btn = match accent {
        Some(col) => flat_btn(id, rgb(col), rgba_hex(col, 0.9), rgba_hex(col, 0.8), rgb(STEEL_950))
            .focus_visible(|s| s.shadow(focus_ring_on_fill_shadows())),
        None => flat_btn(id, rgb(STEEL_700), rgb(STEEL_600), rgb(STEEL_900), rgb(INK)),
    };
    btn.px_2p5().child(label.into())
}

/// Ghost button: text only, fill on hover.
pub fn ghost_btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
) -> Stateful<Div> {
    top_bar_btn(id, label, selected)
}

/// Flat section header for drawers and pop-out sheets.
pub fn section_header(title: impl Into<SharedString>) -> Div {
    div()
        .h_flex()
        .items_center()
        .justify_between()
        .h(px(34.0))
        .px_3()
        .text_size(px(T13))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(INK_2))
        .child(title.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn ease_out_cubic_is_clamped_and_monotonic() {
        assert_eq!(ease_out_cubic(-1.0), 0.0);
        assert_eq!(ease_out_cubic(2.0), 1.0);
        assert!(ease_out_cubic(0.25) < ease_out_cubic(0.5));
        assert!(ease_out_cubic(0.5) > 0.5);
    }

    #[::core::prelude::v1::test]
    fn logic_zero_is_copper() {
        assert_eq!(SIG_ZERO, COPPER_DIM);
    }
}

#[cfg(test)]
mod focus_tests {
    use super::{AMBER, FOCUS_RING_W, STEEL_950};
    use super::{focus_ring_on_fill_shadows, focus_ring_shadows, is_activation_key};
    use gpui_kit::{Keystroke, px, rgb};

    #[::core::prelude::v1::test]
    fn ring_is_a_crisp_two_px_amber_band() {
        let [ring] = focus_ring_shadows().try_into().unwrap();
        assert!(ring.inset, "inside the edge: no layout shift, no clipping");
        assert_eq!(ring.spread_radius, px(FOCUS_RING_W));
        assert_eq!(ring.blur_radius, px(0.0));
        assert_eq!(ring.color, rgb(AMBER).into());

        let [outer, gap] = focus_ring_on_fill_shadows().try_into().unwrap();
        assert!(!outer.inset && gap.inset, "amber outside, dark gap inside the fill");
        assert_eq!(outer.color, rgb(AMBER).into());
        assert_eq!(gap.color, rgb(STEEL_950).into());
        assert_eq!(outer.spread_radius, px(FOCUS_RING_W));
        assert_eq!(outer.blur_radius, px(0.0));
    }

    #[::core::prelude::v1::test]
    fn only_bare_enter_and_space_activate() {
        let key = |s: &'static str| Keystroke::parse(s).unwrap();
        assert!(is_activation_key(&key("enter")));
        assert!(is_activation_key(&key("space")));
        // Cmd-Enter (Test) and Shift-Space stay app shortcuts.
        assert!(!is_activation_key(&key("cmd-enter")));
        assert!(!is_activation_key(&key("shift-space")));
        assert!(!is_activation_key(&key("tab")));
    }
}
