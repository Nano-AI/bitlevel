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

pub const SIG_ZERO: u32 = 0x4C515C; // Quiet oxidized copper trace (logic 0)
pub const SIG_LOW: u32 = SIG_ZERO;
pub const SIG_ONE: u32 = 0x3EE67B; // Luminous Phosphor Lime-Mint (logic 1)
pub const SIG_HIGH: u32 = SIG_ONE;
pub const SIG_HIGH_CORE: u32 = 0xC2FFD8; // Specular core of animated pulse beads
pub const SIG_X: u32 = 0xF25C54; // Signal Vermilion (unknown / contention X)
pub const SIG_Z: u32 = 0x7EB8DA; // Cool Quartz Ice (high-impedance Z)
pub const SIG_BUS: u32 = 0xE89B2D; // Electroplated Copper-Amber (multi-bit bus)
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
        .font_family("Menlo")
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
