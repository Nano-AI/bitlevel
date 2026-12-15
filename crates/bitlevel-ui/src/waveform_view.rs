//! Live 4-state Timing & Waveform Viewer with multi-bit bus diamonds, Tier 6 wire-protocol
//! packet decoder tracks (UART/SPI/I2C/CAN/Mystery), VCD export, and interactive time-travel scrubber.
//!
//! Phase 3B UI module contract: keep `pub fn render(app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>) -> AnyElement`.

use crate::app::BitLevelApp;
use crate::theme;
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;

/// Render the bottom-docked Live Timing & Waveform Viewer.
pub fn render(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let sig_count = app.controller.waveform.signals.len();
    let cycles = app.controller.waveform.total_cycles;
    let frame_count = app.controller.protocol_frames.len();

    div()
        .v_flex()
        .size_full()
        .bg(rgb(theme::BG_SURFACE))
        .border_t_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .child(
            theme::section_header(format!(
                "WAVEFORM & PROTOCOL ANALYZER — {sig_count} signals • {cycles} cycles • {frame_count} decoded frames"
            ))
            .child(
                theme::action_btn("wf-export-vcd", "Export VCD", None).on_click(cx.listener(
                    |app, _, _, cx| match app.controller.export_vcd(None) {
                        Ok(p) => app.set_status(format!("Exported VCD to {}", p.display()), false, cx),
                        Err(e) => app.set_status(e, true, cx),
                    },
                )),
            ),
        )
        .child(
            div()
                .flex_1()
                .px_3()
                .py_2()
                .text_xs()
                .text_color(rgb(theme::TEXT_MUTED))
                .child("Live 4-state digital waveforms & time-travel scrubber (Phase 3B)"),
        )
        .into_any_element()
}
