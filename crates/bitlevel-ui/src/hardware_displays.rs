//! Tangible on-board Hardware Output Devices driven live by `controller.hardware_displays`:
//! - 7-Segment LED Display (Tier 1–3 adders, counters, ALU, decoders)
//! - 16×16 Live RGB Pixel Screen (Tier 4–5 BL-16 MMIO / Tower of Hanoi + Tier 6 SPI OLED)
//! - Live Phosphor Serial CRT Terminal (Tier 5–6 UART TX/RX & BL-16 MMIO stdout)
//!
//! Phase 5A foundation stub — implemented in full during Phase 5B (Visual Payoffs worktree).

use crate::app::BitLevelApp;
use crate::theme;
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;

/// Render the contextual on-board hardware peripheral cluster when active for the current level.
pub fn render(
    app: &mut BitLevelApp,
    _window: &mut Window,
    _cx: &mut Context<BitLevelApp>,
) -> Option<AnyElement> {
    if !app.show_displays {
        return None;
    }

    let hw = &app.controller.hardware_displays;
    let has_seg = hw.seven_seg_value.is_some();
    let has_crt = !hw.serial_crt.is_empty();
    let has_pixels = hw.pixel_fb_dirty;

    if !has_seg && !has_crt && !has_pixels {
        return None;
    }

    let mut stack = theme::floating_tray()
        .v_flex()
        .gap_1p5()
        .p_2()
        .min_w(px(140.0));

    if let Some(val) = hw.seven_seg_value {
        stack = stack.child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap_3()
                .font_family("Menlo")
                .text_xs()
                .child(div().text_color(rgb(theme::TEXT_MUTED)).child("7-SEG"))
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme::ACCENT_AMBER))
                        .child(format!("{val:3} (0x{val:02X})")),
                ),
        );
    }

    if has_crt {
        let preview: String = hw
            .serial_crt
            .chars()
            .rev()
            .take(24)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        stack = stack.child(
            div()
                .px_2()
                .py_1()
                .rounded_sm()
                .bg(rgb(theme::BG_VOID))
                .border_1()
                .border_color(rgb(theme::BORDER_SUBTLE))
                .font_family("Menlo")
                .text_size(px(10.5))
                .text_color(rgb(theme::SIG_HIGH))
                .child(format!("{preview}_")),
        );
    }

    Some(stack.into_any_element())
}
