//! BitLevel **"Anodized Silicon Bench"** visual identity and compact GPUI styling helpers.
//!
//! Original hardware-workbench aesthetic:
//! - Warm-neutral matte graphite PCB (`#16181B`) and recessed gunmetal bench (`#111316`)
//! - Anodized aluminum floating chrome (`#1D2025`) with subtle 1px metallic rims
//! - Single locked primary accent: Signal Amber-Copper (`#E89B2D`)
//! - Phosphor Lime-Mint (`#3EE67B`) strictly for active Logic `1`, passing LEDs, and Verify CTA
//! - Vermilion (`#F25C54`) for `X`/errors, Quartz Ice (`#7EB8DA`) for `Z`, Gold (`#D4A955`) for IC leads
//! - Native desktop arrow cursors (`CursorStyle::Arrow`), crisp pressed states, zero nested card clutter.

use bitlevel_core::{LogicBit, LogicVec, Medal, Severity, TierId};
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;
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
// Minimal Hardware-Bench Surface & Control Constructors
// ---------------------------------------------------------------------------

/// Translucent anodized aluminum floating tray for docks, tool pills, and pop-outs.
pub fn floating_tray() -> Div {
    div()
        .bg(rgba(CHROME_GLASS_RGBA))
        .border_1()
        .border_color(rgb(BORDER_RIM))
        .rounded_md()
        .text_color(rgb(TEXT_PRIMARY))
}

/// Styled panel background container with single-owner hairline border.
pub fn panel_bg() -> Div {
    div()
        .bg(rgb(BG_PANEL))
        .border_1()
        .border_color(rgb(BORDER_SUBTLE))
        .text_color(rgb(TEXT_PRIMARY))
}

/// Elevated hardware container with crisp 1px anodized border.
pub fn card() -> Div {
    div()
        .v_flex()
        .gap_2()
        .p_3()
        .rounded_md()
        .bg(rgb(BG_SURFACE))
        .border_1()
        .border_color(rgb(BORDER_DEFAULT))
        .text_color(rgb(TEXT_PRIMARY))
}

/// Restrained status badge for short states, counts, or classifications.
pub fn badge(label: impl Into<SharedString>, accent: Rgba) -> Div {
    div()
        .h_flex()
        .items_center()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px_2()
        .py_0p5()
        .rounded_sm()
        .bg(rgb(BG_RECESSED))
        .border_1()
        .border_color(accent)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(accent)
        .child(label.into())
}

/// Compact telemetry pill with explicit background & foreground hex colors.
pub fn icon_pill(label: impl Into<SharedString>, bg_hex: u32, fg_hex: u32) -> Div {
    div()
        .h_flex()
        .items_center()
        .gap_1()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px_2()
        .py_0p5()
        .rounded_sm()
        .bg(rgb(bg_hex))
        .border_1()
        .border_color(rgb(BORDER_SUBTLE))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(fg_hex))
        .child(label.into())
}

/// Subtle monospace keyboard shortcut cap (e.g., `⌘⏎`, `Space`).
pub fn kbd_cap(shortcut: impl Into<SharedString>, on_accent: bool) -> Div {
    let (bg_col, border_col, fg_col) = if on_accent {
        (rgba_hex(BG_VOID, 0.25), rgba_hex(BG_VOID, 0.35), rgb(TEXT_INVERSE))
    } else {
        (rgb(BG_RECESSED), rgb(BORDER_SUBTLE), rgb(TEXT_MUTED))
    };

    div()
        .px_1()
        .py(px(1.0))
        .rounded(px(3.0))
        .bg(bg_col)
        .border_1()
        .border_color(border_col)
        .font_family(FONT_MONO)
        .text_size(px(10.0))
        .text_color(fg_col)
        .child(shortcut.into())
}

/// Tactile minimal 28px top-bar / workbench button (native arrow cursor, crisp active press).
pub fn top_bar_btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
) -> Stateful<Div> {
    let (bg_col, border_col, text_col, weight) = if active {
        (
            rgb(BG_ACTIVE),
            rgb(ACCENT_AMBER),
            rgb(TEXT_PRIMARY),
            FontWeight::SEMIBOLD,
        )
    } else {
        (
            rgba(0x00000000),
            rgba(0x00000000),
            rgb(TEXT_SECONDARY),
            FontWeight::MEDIUM,
        )
    };

    div()
        .id(id)
        .h_flex()
        .items_center()
        .justify_center()
        .gap_1()
        .flex_shrink_0()
        .whitespace_nowrap()
        .h(px(26.0))
        .px_2()
        .rounded_sm()
        .cursor(CursorStyle::Arrow)
        .bg(bg_col)
        .border_1()
        .border_color(border_col)
        .text_xs()
        .font_weight(weight)
        .text_color(text_col)
        .hover(move |s| {
            if active {
                s.bg(rgb(BG_ACTIVE))
            } else {
                s.bg(rgb(BG_HOVER))
                    .border_color(rgb(BORDER_DEFAULT))
                    .text_color(rgb(TEXT_PRIMARY))
            }
        })
        .active(|s| s.bg(rgb(BG_ACTIVE)).border_color(rgb(BORDER_STRONG)))
        .child(label.into())
}

/// Compact square/pill icon toggle button (`26px` height) for pop-out triggers and transport icons.
pub fn icon_toggle_btn(
    id: impl Into<ElementId>,
    glyph: impl Into<SharedString>,
    selected: bool,
) -> Stateful<Div> {
    let (bg_col, border_col, text_col) = if selected {
        (rgb(BG_ACTIVE), rgb(ACCENT_AMBER), rgb(ACCENT_AMBER))
    } else {
        (rgb(BG_SURFACE), rgb(BORDER_SUBTLE), rgb(TEXT_SECONDARY))
    };

    div()
        .id(id)
        .h_flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .whitespace_nowrap()
        .min_w(px(26.0))
        .h(px(26.0))
        .px_1p5()
        .rounded_sm()
        .cursor(CursorStyle::Arrow)
        .bg(bg_col)
        .border_1()
        .border_color(border_col)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(text_col)
        .hover(move |s| {
            if selected {
                s.bg(rgb(BG_ACTIVE))
            } else {
                s.bg(rgb(BG_HOVER))
                    .border_color(rgb(BORDER_RIM))
                    .text_color(rgb(TEXT_PRIMARY))
            }
        })
        .active(|s| s.bg(rgb(BG_ACTIVE)).border_color(rgb(BORDER_STRONG)))
        .child(glyph.into())
}

/// Interactive native-desktop action button (primary accent fill or restrained anodized fill).
pub fn action_btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    accent: Option<u32>,
) -> Stateful<Div> {
    let (bg_col, border_col, text_col) = match accent {
        Some(col) => (rgb(col), rgb(col), rgb(TEXT_INVERSE)),
        None => (rgb(BG_ELEVATED), rgb(BORDER_DEFAULT), rgb(TEXT_PRIMARY)),
    };

    div()
        .id(id)
        .h_flex()
        .items_center()
        .justify_center()
        .gap_1p5()
        .flex_shrink_0()
        .whitespace_nowrap()
        .h(px(26.0))
        .px_2p5()
        .rounded_sm()
        .cursor(CursorStyle::Arrow)
        .bg(bg_col)
        .border_1()
        .border_color(border_col)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(text_col)
        .hover(move |s| {
            if accent.is_some() {
                s.opacity(0.92)
            } else {
                s.bg(rgb(BG_HOVER)).border_color(rgb(BORDER_STRONG))
            }
        })
        .active(move |s| {
            if accent.is_some() {
                s.opacity(0.80)
            } else {
                s.bg(rgb(BG_ACTIVE)).border_color(rgb(BORDER_STRONG))
            }
        })
        .child(label.into())
}

/// Quiet ghost-style toolbar button for secondary commands and dock toggles.
pub fn ghost_btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
) -> Stateful<Div> {
    top_bar_btn(id, label, selected)
}

/// Consistent hairline section header bar for drawers and pop-out sheets.
pub fn section_header(title: impl Into<SharedString>) -> Div {
    div()
        .h_flex()
        .items_center()
        .justify_between()
        .h(px(32.0))
        .px_3()
        .bg(rgb(BG_TOOLBAR))
        .border_b_1()
        .border_color(rgb(BORDER_SUBTLE))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(TEXT_SECONDARY))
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
