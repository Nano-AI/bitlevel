//! BitLevel Precision-Hardware dark theme palette (Zed + Silicon EDA inspired) and compact
//! GPUI styling helpers shared across all view modules.

use bitlevel_core::{LogicBit, LogicVec, Medal, Severity, TierId};
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;

// ---------------------------------------------------------------------------
// Surface & Border Palette (Obsidian / Slate Precision EDA)
// ---------------------------------------------------------------------------

pub const BG_VOID: u32 = 0x090B10;
pub const BG_CANVAS: u32 = 0x0D1017;
pub const BG_SURFACE: u32 = 0x11151E;
pub const BG_PANEL: u32 = 0x151A25;
pub const BG_ELEVATED: u32 = 0x1B2230;
pub const BG_TOOLBAR: u32 = 0x131822;
pub const BG_HOVER: u32 = 0x222B3C;
pub const BG_ACTIVE: u32 = 0x2A364B;

pub const BORDER_SUBTLE: u32 = 0x1E2534;
pub const BORDER_DEFAULT: u32 = 0x2B3548;
pub const BORDER_STRONG: u32 = 0x3D4C66;
pub const BORDER_ACCENT: u32 = 0x38BDF8;

// ---------------------------------------------------------------------------
// Typography Palette
// ---------------------------------------------------------------------------

pub const TEXT_PRIMARY: u32 = 0xE6EDF6;
pub const TEXT_SECONDARY: u32 = 0x9AA8BE;
pub const TEXT_MUTED: u32 = 0x64748B;
pub const TEXT_INVERSE: u32 = 0x090B10;

// ---------------------------------------------------------------------------
// Four-State Digital Signal Palette (IEEE 1364)
// ---------------------------------------------------------------------------

pub const SIG_ZERO: u32 = 0x475569; // Slate (logic 0)
pub const SIG_ONE: u32 = 0x22C55E;  // Vivid Emerald (logic 1)
pub const SIG_X: u32 = 0xF59E0B;    // Amber (unknown / contention X)
pub const SIG_Z: u32 = 0xA855F7;    // Violet (high-impedance Z)
pub const SIG_BUS: u32 = 0x38BDF8;  // Cyan (multi-bit known bus)

// ---------------------------------------------------------------------------
// Semantic & Medal Accents
// ---------------------------------------------------------------------------

pub const ACCENT_PRIMARY: u32 = 0x38BDF8;
pub const ACCENT_SECONDARY: u32 = 0x818CF8;
pub const SUCCESS: u32 = 0x22C55E;
pub const WARNING: u32 = 0xF59E0B;
pub const DANGER: u32 = 0xEF4444;
pub const INFO: u32 = 0x60A5FA;

pub const MEDAL_BRONZE: u32 = 0xCD7F32;
pub const MEDAL_SILVER: u32 = 0xCBD5E1;
pub const MEDAL_GOLD: u32 = 0xFACC15;
pub const MEDAL_SILICON: u32 = 0x38BDF8;

// ---------------------------------------------------------------------------
// Domain Color Mappers
// ---------------------------------------------------------------------------

/// Map a 4-state [`LogicBit`] to its precision EDA signal color.
pub fn signal_color(bit: LogicBit) -> Rgba {
    match bit {
        LogicBit::Zero => rgb(SIG_ZERO),
        LogicBit::One => rgb(SIG_ONE),
        LogicBit::X => rgb(SIG_X),
        LogicBit::Z => rgb(SIG_Z),
    }
}

/// Map a multi-bit [`LogicVec`] to its signal color (1-bit uses bit color; buses use cyan/amber/violet).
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

/// Map a campaign [`TierId`] to its distinct neon/silicon accent color.
pub fn tier_color(tier: TierId) -> Rgba {
    match tier {
        TierId::Tier1Logic => rgb(0x38BDF8),      // Sky Cyan
        TierId::Tier2Sequential => rgb(0x34D399), // Emerald
        TierId::Tier3HdlBridge => rgb(0xA78BFA),  // Violet
        TierId::Tier4CpuArch => rgb(0xF59E0B),    // Amber
        TierId::Tier5AssemblyC => rgb(0xFB7185),  // Rose
        TierId::Tier6ProtocolAsic => rgb(0x2DD4BF), // Silicon Teal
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

// ---------------------------------------------------------------------------
// Compact GPUI Surface & Control Constructors
// ---------------------------------------------------------------------------

/// Styled panel background container with hairline border.
pub fn panel_bg() -> Div {
    div()
        .bg(rgb(BG_PANEL))
        .border_1()
        .border_color(rgb(BORDER_SUBTLE))
        .text_color(rgb(TEXT_PRIMARY))
}

/// Elevated hardware card container with crisp border and rounded corners.
pub fn card() -> Div {
    div()
        .v_flex()
        .gap_2()
        .p_3()
        .rounded_md()
        .bg(rgb(BG_ELEVATED))
        .border_1()
        .border_color(rgb(BORDER_DEFAULT))
        .text_color(rgb(TEXT_PRIMARY))
}

/// Compact monochrome/tinted pill badge.
pub fn badge(label: impl Into<SharedString>, accent: Rgba) -> Div {
    div()
        .px_2()
        .py(px(2.0))
        .rounded_sm()
        .bg(rgb(BG_SURFACE))
        .border_1()
        .border_color(accent)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(accent)
        .child(label.into())
}

/// Compact pill with explicit background & foreground hex colors.
pub fn icon_pill(label: impl Into<SharedString>, bg_hex: u32, fg_hex: u32) -> Div {
    div()
        .h_flex()
        .items_center()
        .gap_1()
        .px_2()
        .py(px(3.0))
        .rounded_sm()
        .bg(rgb(bg_hex))
        .border_1()
        .border_color(rgb(BORDER_DEFAULT))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(fg_hex))
        .child(label.into())
}

/// Interactive toolbar / workbench action button with hover highlight.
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
        .gap_1()
        .px_2()
        .py(px(4.0))
        .rounded_sm()
        .bg(bg_col)
        .border_1()
        .border_color(border_col)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(text_col)
        .cursor_pointer()
        .hover(move |s| {
            if accent.is_some() {
                s.opacity(0.9)
            } else {
                s.bg(rgb(BG_HOVER)).border_color(rgb(BORDER_STRONG))
            }
        })
        .child(label.into())
}

/// Consistent uppercase section header bar for sidebars and docks.
pub fn section_header(title: impl Into<SharedString>) -> Div {
    div()
        .h_flex()
        .items_center()
        .justify_between()
        .px_3()
        .py(px(6.0))
        .bg(rgb(BG_TOOLBAR))
        .border_b_1()
        .border_color(rgb(BORDER_SUBTLE))
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(TEXT_SECONDARY))
        .child(title.into())
}
