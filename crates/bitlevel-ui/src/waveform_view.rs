//! Live 4-state Timing & Waveform Oscilloscope with multi-bit bus diamonds, Tier 6
//! wire-protocol packet decoder lane (UART/SPI/I2C/PWM/CAN/Mystery), VCD export, and
//! interactive time-travel scrubber.
//!
//! Phase 3B UI module contract: keep
//! `pub fn render(app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>) -> AnyElement`.

use crate::app::{BitLevelApp, FullscreenTarget};
use crate::theme;
use bitlevel_core::{
    LogicBit, LogicVec, ProtocolFrame, ProtocolKind, SignalRadix, WaveformSignal, WaveformTrace,
};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::rc::Rc;

// ---------------------------------------------------------------------------
// Oscilloscope Visual Constants & Layout Metrics ("Solder-Mask Flight Bench")
// ---------------------------------------------------------------------------

const SCOPE_BG: u32 = theme::MASK_DEEP;
const SCOPE_ROW_ALT: u32 = theme::MASK;
const RULER_BG: u32 = theme::STEEL_950;
const GRID_MINOR: u32 = theme::MASK_HAIR;
const GRID_MAJOR: u32 = theme::MASK_HAIR_MAJOR;
const PROTO_LANE_BG: u32 = 0x101C17;
const ROW_DIVIDER: u32 = theme::STEEL_500;
const GUTTER_ROW_ALT: u32 = theme::STEEL_900;

const SIG_ZERO_HEX: u32 = theme::SIG_ZERO;
const SIG_ONE_HEX: u32 = theme::SIG_ONE;
const SIG_X_HEX: u32 = theme::SIG_X;
const SIG_Z_HEX: u32 = theme::SIG_Z;
const SIG_BUS_HEX: u32 = theme::SIG_BUS;
const SCRUB_CURSOR_HEX: u32 = theme::AMBER;
const PROTO_COPPER_HEX: u32 = theme::COPPER;
const PROTO_MINT_HEX: u32 = 0x52D1B8;

const TOOLBAR_H: f32 = 30.0;
const RULER_H: f32 = 22.0;
const PROTO_LANE_H: f32 = 26.0;
const SIGNAL_ROW_H: f32 = 28.0;
const GUTTER_W: f32 = 188.0;
const MIN_PX_PER_CYCLE: f32 = 8.0;
const MAX_PX_PER_CYCLE: f32 = 112.0;

// ---------------------------------------------------------------------------
// Transient Per-Window Oscilloscope State
// ---------------------------------------------------------------------------

struct WaveformUiState {
    px_per_cycle: f32,
    scroll_px: f32,
    canvas_bounds: Rc<Cell<Bounds<Pixels>>>,
    scrubbing: bool,
    hovered_cycle: Option<u64>,
}

impl Default for WaveformUiState {
    fn default() -> Self {
        Self {
            px_per_cycle: 28.0,
            scroll_px: 0.0,
            canvas_bounds: Rc::new(Cell::new(Bounds::new(
                point(px(0.0), px(0.0)),
                size(px(720.0), px(180.0)),
            ))),
            scrubbing: false,
            hovered_cycle: None,
        }
    }
}

// ---------------------------------------------------------------------------
// Pure Coordinate, Formatting & Tick Helpers (Unit Tested)
// ---------------------------------------------------------------------------

/// Convert a simulation cycle to a canvas-local X offset (in px relative to `origin.x`).
pub(crate) fn cycle_to_x(cycle: u64, px_per_cycle: f32, scroll_px: f32) -> f32 {
    (cycle as f32) * px_per_cycle - scroll_px
}

/// Convert a window-space screen X coordinate to a clamped simulation cycle index.
pub(crate) fn screen_x_to_cycle(
    screen_x: f32,
    origin_x: f32,
    px_per_cycle: f32,
    scroll_px: f32,
    total_cycles: u64,
) -> u64 {
    if total_cycles == 0 || px_per_cycle <= 0.0 {
        return 0;
    }
    let local_x = (screen_x - origin_x + scroll_px).max(0.0);
    let cycle = (local_x / px_per_cycle).floor() as u64;
    cycle.min(total_cycles.saturating_sub(1))
}

/// Choose a clean cycle ruler tick interval so cycle labels stay legible at any zoom level.
pub(crate) fn choose_tick_step(px_per_cycle: f32) -> u64 {
    let min_label_px = 44.0;
    for &step in &[1u64, 2, 5, 10, 20, 50, 100, 200, 500, 1000] {
        if (step as f32) * px_per_cycle >= min_label_px {
            return step;
        }
    }
    2000
}

/// Format a [`LogicVec`] cleanly for oscilloscope display using the signal's preferred radix.
pub(crate) fn format_signal_value(val: &LogicVec, radix: SignalRadix) -> String {
    if val.width() == 1 {
        return match val.get(0) {
            LogicBit::Zero => "0".into(),
            LogicBit::One => "1".into(),
            LogicBit::X => "X".into(),
            LogicBit::Z => "Z".into(),
        };
    }

    match radix {
        SignalRadix::Bin => format!("0b{}", val.to_bin_string()),
        SignalRadix::Dec => match val.to_u64() {
            Some(n) => format!("{n}"),
            None => format!("0x{}", val.to_hex_string()),
        },
        SignalRadix::Ascii => match val.to_u64() {
            Some(b) if (0x20..=0x7E).contains(&b) => format!("'{}' 0x{:02X}", b as u8 as char, b),
            _ => format!("0x{}", val.to_hex_string()),
        },
        SignalRadix::Hex => format!("0x{}", val.to_hex_string()),
    }
}

/// Format a concise protocol frame label including printable ASCII/hex payload summary when helpful.
pub(crate) fn format_protocol_frame_label(frame: &ProtocolFrame) -> String {
    let base = if !frame.label.trim().is_empty() {
        frame.label.clone()
    } else {
        let proto_tag = match frame.protocol {
            ProtocolKind::Uart => "UART",
            ProtocolKind::Spi => "SPI",
            ProtocolKind::I2c => "I2C",
            ProtocolKind::Pwm => "PWM",
            ProtocolKind::Ws2812b => "WS2812",
            ProtocolKind::Ps2 => "PS/2",
            ProtocolKind::Jtag => "JTAG",
            ProtocolKind::Swd => "SWD",
            ProtocolKind::Can => "CAN",
            ProtocolKind::UsbLs => "USB",
            ProtocolKind::Ethernet10M => "ETH",
            ProtocolKind::Mystery => "PROTO",
        };

        if let Some(&b) = frame.payload_bytes.first() {
            if (0x20..=0x7E).contains(&b) {
                format!("{proto_tag} '{}' 0x{:02X}", b as char, b)
            } else {
                format!("{proto_tag} 0x{:02X}", b)
            }
        } else {
            proto_tag.into()
        }
    };

    if frame.is_error && !base.starts_with("ERR") {
        format!("ERR: {base}")
    } else {
        base
    }
}

fn protocol_accent(frame: &ProtocolFrame) -> u32 {
    if frame.is_error {
        return theme::DANGER;
    }
    match frame.protocol {
        ProtocolKind::Uart => SIG_ONE_HEX,
        ProtocolKind::Spi => SIG_BUS_HEX,
        ProtocolKind::I2c => theme::PIN_GOLD,
        ProtocolKind::Pwm | ProtocolKind::Ws2812b => SIG_Z_HEX,
        ProtocolKind::Can | ProtocolKind::Ps2 | ProtocolKind::Jtag | ProtocolKind::Swd => {
            PROTO_COPPER_HEX
        }
        ProtocolKind::UsbLs | ProtocolKind::Ethernet10M | ProtocolKind::Mystery => PROTO_MINT_HEX,
    }
}

fn value_color_hex(val: &LogicVec) -> u32 {
    if val.width() == 1 {
        return match val.get(0) {
            LogicBit::Zero => SIG_ZERO_HEX,
            LogicBit::One => SIG_ONE_HEX,
            LogicBit::X => SIG_X_HEX,
            LogicBit::Z => SIG_Z_HEX,
        };
    }
    if val.has_unknown() {
        SIG_X_HEX
    } else if val.has_high_z() {
        SIG_Z_HEX
    } else if val.to_u128() == Some(0) {
        SIG_ZERO_HEX
    } else {
        SIG_BUS_HEX
    }
}

fn rgba_with_alpha(hex: u32, alpha: f32) -> Rgba {
    let mut c = rgb(hex);
    c.a = alpha;
    c
}

fn mono_font(weight: FontWeight) -> Font {
    theme::mono_font(weight)
}

fn paint_text(
    window: &mut Window,
    cx: &mut App,
    text: impl Into<SharedString>,
    origin: Point<Pixels>,
    font_size: f32,
    weight: FontWeight,
    color: Rgba,
) {
    let s: SharedString = text.into();
    if s.is_empty() {
        return;
    }
    let clamped = font_size.max(theme::T11);
    let run = TextRun {
        len: s.len(),
        font: mono_font(weight),
        color: color.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(s, px(clamped), &[run], None);
    let _ = line.paint(origin, px(clamped * 1.25), TextAlign::Left, None, window, cx);
}

#[allow(clippy::too_many_arguments)]
fn paint_centered_clipped_text(
    window: &mut Window,
    cx: &mut App,
    text: impl Into<SharedString>,
    center: Point<Pixels>,
    max_width: f32,
    font_size: f32,
    weight: FontWeight,
    color: Rgba,
) {
    let raw: String = text.into().to_string();
    if raw.is_empty() || max_width < 14.0 {
        return;
    }
    let font_size = font_size.max(theme::T11);
    // Truncate neatly if text exceeds segment width
    let char_w = font_size * 0.62;
    let max_chars = ((max_width - 6.0) / char_w).floor().max(0.0) as usize;
    if max_chars == 0 {
        return;
    }
    let display: SharedString = if raw.len() > max_chars {
        if max_chars >= 3 {
            format!("{}…", &raw[..max_chars - 1]).into()
        } else {
            raw[..max_chars].to_string().into()
        }
    } else {
        raw.into()
    };

    let run = TextRun {
        len: display.len(),
        font: mono_font(weight),
        color: color.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(display, px(font_size), &[run], None);
    let origin = point(
        px(center.x.as_f32() - line.width.as_f32() * 0.5),
        px(center.y.as_f32() - font_size * 0.62),
    );
    let _ = line.paint(origin, px(font_size * 1.25), TextAlign::Left, None, window, cx);
}

// ---------------------------------------------------------------------------
// Waveform Paint Snapshot
// ---------------------------------------------------------------------------

struct WaveformPaintSnapshot {
    trace: WaveformTrace,
    frames: Vec<ProtocolFrame>,
    px_per_cycle: f32,
    scroll_px: f32,
    scrub_cycle: Option<u64>,
    hovered_cycle: Option<u64>,
}

// ---------------------------------------------------------------------------
// Oscilloscope Canvas Paint Routine
// ---------------------------------------------------------------------------

fn paint_waveform_canvas(
    bounds: Bounds<Pixels>,
    snap: &WaveformPaintSnapshot,
    window: &mut Window,
    cx: &mut App,
) {
    let origin = bounds.origin;
    let width = bounds.size.width.as_f32();
    let height = bounds.size.height.as_f32();
    let total_cycles = snap.trace.total_cycles.max(1);
    let px_c = snap.px_per_cycle;
    let scroll = snap.scroll_px;
    let has_proto = !snap.frames.is_empty();
    let proto_offset = if has_proto { PROTO_LANE_H } else { 0.0 };

    window.paint_quad(fill(bounds, rgb(SCOPE_BG)));

    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        // 1. Alternating signal row backgrounds
        for (idx, _) in snap.trace.signals.iter().enumerate() {
            let row_y = origin.y.as_f32() + RULER_H + proto_offset + (idx as f32) * SIGNAL_ROW_H;
            if idx % 2 == 1 {
                window.paint_quad(fill(
                    Bounds::new(point(origin.x, px(row_y)), size(px(width), px(SIGNAL_ROW_H))),
                    rgb(SCOPE_ROW_ALT),
                ));
            }
            // Subtle bottom row divider
            window.paint_quad(fill(
                Bounds::new(
                    point(origin.x, px(row_y + SIGNAL_ROW_H - 1.0)),
                    size(px(width), px(1.0)),
                ),
                rgb(ROW_DIVIDER),
            ));
        }

        // 2. Top Cycle Ruler background & vertical cycle gridlines
        window.paint_quad(fill(
            Bounds::new(origin, size(px(width), px(RULER_H))),
            rgb(RULER_BG),
        ));
        window.paint_quad(fill(
            Bounds::new(
                point(origin.x, px(origin.y.as_f32() + RULER_H - 1.0)),
                size(px(width), px(1.0)),
            ),
            rgb(theme::BORDER_SUBTLE),
        ));

        let tick_step = choose_tick_step(px_c);
        let first_vis_cycle = (scroll / px_c).floor().max(0.0) as u64;
        let last_vis_cycle = (((scroll + width) / px_c).ceil().max(0.0) as u64).min(total_cycles);

        for c in first_vis_cycle..=last_vis_cycle {
            let x = origin.x.as_f32() + cycle_to_x(c, px_c, scroll);
            if x < origin.x.as_f32() - 2.0 || x > origin.x.as_f32() + width + 2.0 {
                continue;
            }
            let is_major = c % tick_step == 0;
            if is_major || px_c >= 16.0 {
                let grid_col = if is_major { GRID_MAJOR } else { GRID_MINOR };
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(x), px(origin.y.as_f32() + RULER_H)),
                        size(px(1.0), px((height - RULER_H).max(0.0))),
                    ),
                    rgb(grid_col),
                ));
            }
            if is_major {
                // Ruler tick notch + cycle number
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(x), px(origin.y.as_f32() + RULER_H - 6.0)),
                        size(px(1.0), px(6.0)),
                    ),
                    rgb(theme::BORDER_STRONG),
                ));
                paint_text(
                    window,
                    cx,
                    format!("{c}"),
                    point(px(x + 4.0), px(origin.y.as_f32() + 5.0)),
                    9.5,
                    FontWeight::MEDIUM,
                    rgb(theme::TEXT_MUTED),
                );
            }
        }

        // 3. Decoded Protocol Frame Lane (when protocol frames are present)
        if has_proto {
            let lane_y = origin.y.as_f32() + RULER_H;
            window.paint_quad(fill(
                Bounds::new(
                    point(origin.x, px(lane_y)),
                    size(px(width), px(PROTO_LANE_H)),
                ),
                rgb(PROTO_LANE_BG),
            ));
            window.paint_quad(fill(
                Bounds::new(
                    point(origin.x, px(lane_y + PROTO_LANE_H - 1.0)),
                    size(px(width), px(1.0)),
                ),
                rgb(theme::BORDER_SUBTLE),
            ));

            for frame in &snap.frames {
                let x0 = origin.x.as_f32() + cycle_to_x(frame.start_cycle, px_c, scroll);
                let end_c = frame.end_cycle.max(frame.start_cycle + 1);
                let x1 = origin.x.as_f32() + cycle_to_x(end_c, px_c, scroll);
                if x1 < origin.x.as_f32() || x0 > origin.x.as_f32() + width {
                    continue;
                }
                let clipped_x0 = x0.max(origin.x.as_f32() + 1.0);
                let clipped_x1 = x1.min(origin.x.as_f32() + width - 1.0);
                let pill_w = (clipped_x1 - clipped_x0).max(6.0);
                let accent = protocol_accent(frame);

                let pill_bounds = Bounds::new(
                    point(px(clipped_x0 + 1.0), px(lane_y + 4.0)),
                    size(px((pill_w - 2.0).max(4.0)), px(PROTO_LANE_H - 8.0)),
                );
                window.paint_quad(quad(
                    pill_bounds,
                    px(4.0),
                    rgba_with_alpha(accent, 0.20),
                    px(1.2),
                    rgb(accent),
                    BorderStyle::Solid,
                ));

                let label = format_protocol_frame_label(frame);
                paint_centered_clipped_text(
                    window,
                    cx,
                    label,
                    point(
                        px(clipped_x0 + pill_w * 0.5),
                        px(lane_y + PROTO_LANE_H * 0.5),
                    ),
                    pill_w - 6.0,
                    9.5,
                    FontWeight::BOLD,
                    rgb(theme::TEXT_PRIMARY),
                );
            }
        }

        // 4. Multi-Channel Digital Signal Traces
        for (idx, sig) in snap.trace.signals.iter().enumerate() {
            let row_top = origin.y.as_f32() + RULER_H + proto_offset + (idx as f32) * SIGNAL_ROW_H;
            if sig.width == 1 {
                paint_single_bit_trace(sig, total_cycles, origin.x.as_f32(), width, row_top, px_c, scroll, window);
            } else {
                paint_bus_trace(
                    sig,
                    total_cycles,
                    origin.x.as_f32(),
                    width,
                    row_top,
                    px_c,
                    scroll,
                    window,
                    cx,
                );
            }
        }

        // 5. Hover Hairline
        if let Some(hc) = snap.hovered_cycle {
            let hx = origin.x.as_f32() + cycle_to_x(hc, px_c, scroll) + px_c * 0.5;
            if hx >= origin.x.as_f32() && hx <= origin.x.as_f32() + width {
                let mut pb = PathBuilder::stroke(px(1.0)).dash_array(&[px(4.0), px(4.0)]);
                pb.move_to(point(px(hx), px(origin.y.as_f32() + RULER_H)));
                pb.line_to(point(px(hx), px(origin.y.as_f32() + height)));
                if let Ok(path) = pb.build() {
                    window.paint_path(path, rgba_with_alpha(theme::TEXT_SECONDARY, 0.45));
                }
            }
        }

        // 6. Active Time-Travel Scrub Cursor
        if let Some(sc) = snap.scrub_cycle {
            let sx = origin.x.as_f32() + cycle_to_x(sc, px_c, scroll) + px_c * 0.5;
            if sx >= origin.x.as_f32() - 2.0 && sx <= origin.x.as_f32() + width + 2.0 {
                // Highlight active cycle column subtly
                let col_x = origin.x.as_f32() + cycle_to_x(sc, px_c, scroll);
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(col_x), px(origin.y.as_f32() + RULER_H)),
                        size(px(px_c), px((height - RULER_H).max(0.0))),
                    ),
                    rgba_with_alpha(SCRUB_CURSOR_HEX, 0.08),
                ));

                // Vertical needle
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(sx - 0.75), px(origin.y.as_f32() + RULER_H - 2.0)),
                        size(px(1.5), px((height - RULER_H + 2.0).max(0.0))),
                    ),
                    rgb(SCRUB_CURSOR_HEX),
                ));

                // Top ruler pill handle showing `@cycle`
                let tag = format!("@{sc}");
                let tag_w = ((tag.len() as f32) * 6.5 + 10.0).max(26.0);
                let handle = Bounds::new(
                    point(px(sx - tag_w * 0.5), px(origin.y.as_f32() + 3.0)),
                    size(px(tag_w), px(RULER_H - 6.0)),
                );
                window.paint_quad(quad(
                    handle,
                    px(3.0),
                    rgb(SCRUB_CURSOR_HEX),
                    px(0.0),
                    transparent_black(),
                    BorderStyle::Solid,
                ));
                paint_centered_clipped_text(
                    window,
                    cx,
                    tag,
                    point(px(sx), px(origin.y.as_f32() + RULER_H * 0.5)),
                    tag_w,
                    9.0,
                    FontWeight::BOLD,
                    rgb(theme::TEXT_INVERSE),
                );
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn paint_single_bit_trace(
    sig: &WaveformSignal,
    total_cycles: u64,
    origin_x: f32,
    view_w: f32,
    row_top: f32,
    px_c: f32,
    scroll: f32,
    window: &mut Window,
) {
    if sig.transitions.is_empty() {
        return;
    }

    let y_hi = row_top + 6.0;
    let y_mid = row_top + SIGNAL_ROW_H * 0.5;
    let y_lo = row_top + SIGNAL_ROW_H - 6.0;

    let mut prev_y: Option<f32> = None;

    for (i, tr) in sig.transitions.iter().enumerate() {
        let start_c = tr.cycle;
        let end_c = sig
            .transitions
            .get(i + 1)
            .map(|n| n.cycle)
            .unwrap_or(total_cycles)
            .max(start_c + 1);

        let x0 = origin_x + cycle_to_x(start_c, px_c, scroll);
        let x1 = origin_x + cycle_to_x(end_c, px_c, scroll);

        let bit = tr.value.get(0);
        let seg_y = match bit {
            LogicBit::One => y_hi,
            LogicBit::Zero => y_lo,
            LogicBit::X | LogicBit::Z => y_mid,
        };

        if x1 < origin_x - 2.0 {
            prev_y = Some(seg_y);
            continue;
        }
        if x0 > origin_x + view_w + 2.0 {
            break;
        }

        let cx0 = x0.max(origin_x);
        let cx1 = x1.min(origin_x + view_w);
        let seg_w = (cx1 - cx0).max(0.5);

        match bit {
            LogicBit::One => {
                // Subtle translucent emerald glow fill beneath HIGH segment
                window.paint_quad(fill(
                    Bounds::new(point(px(cx0), px(y_hi)), size(px(seg_w), px(y_lo - y_hi))),
                    rgba_with_alpha(SIG_ONE_HEX, 0.14),
                ));
                let mut pb = PathBuilder::stroke(px(1.8));
                if let Some(py) = prev_y
                    && (py - y_hi).abs() > 0.5
                    && x0 >= origin_x - 1.0
                {
                    pb.move_to(point(px(x0), px(py)));
                    pb.line_to(point(px(x0), px(y_hi)));
                } else {
                    pb.move_to(point(px(cx0), px(y_hi)));
                }
                pb.line_to(point(px(cx1), px(y_hi)));
                if let Ok(path) = pb.build() {
                    window.paint_path(path, rgb(SIG_ONE_HEX));
                }
            }
            LogicBit::Zero => {
                let mut pb = PathBuilder::stroke(px(1.6));
                if let Some(py) = prev_y
                    && (py - y_lo).abs() > 0.5
                    && x0 >= origin_x - 1.0
                {
                    pb.move_to(point(px(x0), px(py)));
                    pb.line_to(point(px(x0), px(y_lo)));
                } else {
                    pb.move_to(point(px(cx0), px(y_lo)));
                }
                pb.line_to(point(px(cx1), px(y_lo)));
                if let Ok(path) = pb.build() {
                    window.paint_path(path, rgb(SIG_ZERO_HEX));
                }
            }
            LogicBit::X => {
                // Vermilion unknown band with top/bottom borders
                window.paint_quad(quad(
                    Bounds::new(
                        point(px(cx0), px(y_hi + 1.0)),
                        size(px(seg_w), px(y_lo - y_hi - 2.0)),
                    ),
                    px(0.0),
                    rgba_with_alpha(SIG_X_HEX, 0.24),
                    px(1.0),
                    rgb(SIG_X_HEX),
                    BorderStyle::Solid,
                ));
            }
            LogicBit::Z => {
                // Quartz Ice dashed mid-level high-impedance centerline
                let mut pb = PathBuilder::stroke(px(1.6)).dash_array(&[px(4.0), px(3.0)]);
                pb.move_to(point(px(cx0), px(y_mid)));
                pb.line_to(point(px(cx1), px(y_mid)));
                if let Ok(path) = pb.build() {
                    window.paint_path(path, rgb(SIG_Z_HEX));
                }
            }
        }

        prev_y = Some(seg_y);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_bus_trace(
    sig: &WaveformSignal,
    total_cycles: u64,
    origin_x: f32,
    view_w: f32,
    row_top: f32,
    px_c: f32,
    scroll: f32,
    window: &mut Window,
    cx: &mut App,
) {
    if sig.transitions.is_empty() {
        return;
    }

    let y_top = row_top + 5.0;
    let y_mid = row_top + SIGNAL_ROW_H * 0.5;
    let y_bot = row_top + SIGNAL_ROW_H - 5.0;

    for (i, tr) in sig.transitions.iter().enumerate() {
        let start_c = tr.cycle;
        let end_c = sig
            .transitions
            .get(i + 1)
            .map(|n| n.cycle)
            .unwrap_or(total_cycles)
            .max(start_c + 1);

        let x0 = origin_x + cycle_to_x(start_c, px_c, scroll);
        let x1 = origin_x + cycle_to_x(end_c, px_c, scroll);
        if x1 < origin_x - 2.0 {
            continue;
        }
        if x0 > origin_x + view_w + 2.0 {
            break;
        }

        let cx0 = x0.max(origin_x);
        let cx1 = x1.min(origin_x + view_w);
        let seg_w = (cx1 - cx0).max(2.0);
        let bevel = (seg_w * 0.22).min(5.0);
        let col_hex = value_color_hex(&tr.value);

        // Classic hardware hexagonal / diamond bus band
        let poly = [
            point(px(cx0), px(y_mid)),
            point(px(cx0 + bevel), px(y_top)),
            point(px(cx1 - bevel), px(y_top)),
            point(px(cx1), px(y_mid)),
            point(px(cx1 - bevel), px(y_bot)),
            point(px(cx0 + bevel), px(y_bot)),
        ];

        let mut fill_pb = PathBuilder::fill();
        fill_pb.add_polygon(&poly, true);
        if let Ok(path) = fill_pb.build() {
            window.paint_path(path, rgba_with_alpha(col_hex, 0.16));
        }

        let mut stroke_pb = PathBuilder::stroke(px(1.3));
        stroke_pb.add_polygon(&poly, true);
        if let Ok(path) = stroke_pb.build() {
            window.paint_path(path, rgb(col_hex));
        }

        // Paint hex/bus label centered inside sufficiently wide segments
        if seg_w >= 26.0 {
            let label = format_signal_value(&tr.value, sig.radix);
            paint_centered_clipped_text(
                window,
                cx,
                label,
                point(px((cx0 + cx1) * 0.5), px(y_mid)),
                seg_w - bevel * 2.0 - 2.0,
                9.5,
                FontWeight::SEMIBOLD,
                rgb(theme::TEXT_PRIMARY),
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Sub-Views: Top Control Bar, Sticky Signal Gutter, Empty State
// ---------------------------------------------------------------------------

fn render_oscilloscope_toolbar(
    app: &mut BitLevelApp,
    ui_state: Entity<WaveformUiState>,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let total_cycles = app.controller.waveform.total_cycles;
    let sig_count = app.controller.waveform.signals.len();
    let frame_count = app.controller.protocol_frames.len();
    let scrub_cycle = app.controller.scrub_cycle;
    let hovered_cycle = ui_state.read(cx).hovered_cycle;
    let display_cycle = scrub_cycle.unwrap_or_else(|| total_cycles.saturating_sub(1));

    let is_fs = app.is_fullscreen_target(&FullscreenTarget::Waveform);
    let ui_zoom_out = ui_state.clone();
    let ui_zoom_in = ui_state.clone();
    let ui_fit = ui_state.clone();

    div()
        .h_flex()
        .items_center()
        .justify_between()
        .gap_2()
        .h(px(TOOLBAR_H + 4.0))
        .pl_2p5()
        .pr(px(if is_fs { 284.0 } else { 10.0 }))
        .min_w_0()
        .overflow_hidden()
        .bg(rgb(theme::STEEL_800))
        .child(
            // Left: Title + Cycle Counter + Scrub / Hover indicator
            div()
                .h_flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(theme::T13))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::INK))
                        .whitespace_nowrap()
                        .child("Waveform"),
                )
                .child(
                    div()
                        .px_1p5()
                        .py(px(1.5))
                        .rounded(px(2.0))
                        .bg(rgb(theme::STEEL_900))
                        .text_size(px(theme::T11))
                        .font_family(theme::FONT_MONO)
                        .font_weight(FontWeight::SEMIBOLD)
                        .whitespace_nowrap()
                        .text_color(rgb(if scrub_cycle.is_some() {
                            SCRUB_CURSOR_HEX
                        } else {
                            theme::INK
                        }))
                        .child(format!("Cycle {display_cycle} of {total_cycles}")),
                )
                .children(scrub_cycle.map(|_| {
                    theme::action_btn("wf-live-head", "Live", Some(SCRUB_CURSOR_HEX))
                        .h(px(22.0))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.controller.scrub_to_cycle(None);
                            cx.notify();
                        }))
                }))
                .children(
                    hovered_cycle
                        .filter(|&hc| Some(hc) != scrub_cycle && total_cycles > 0)
                        .map(|hc| {
                            div()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(2.0))
                                .bg(rgb(theme::STEEL_900))
                                .text_size(px(theme::T11))
                                .font_family(theme::FONT_MONO)
                                .whitespace_nowrap()
                                .text_color(rgb(theme::INK_3))
                                .child(format!("@{hc}"))
                        }),
                )
                .child(
                    div()
                        .text_size(px(theme::T11))
                        .font_family(theme::FONT_MONO)
                        .whitespace_nowrap()
                        .text_color(rgb(theme::INK_3))
                        .child(format!(
                            "{sig_count} {}",
                            if sig_count == 1 { "signal" } else { "signals" }
                        )),
                )
                .children((frame_count > 0).then(|| {
                    theme::badge(
                        format!(
                            "{frame_count} {}",
                            if frame_count == 1 { "frame" } else { "frames" }
                        ),
                        rgb(PROTO_MINT_HEX),
                    )
                })),
        )
        .child(
            // Center: Compact Stepping Transport Controls
            div()
                .h_flex()
                .items_center()
                .gap_1()
                .flex_shrink_0()
                .child(
                    theme::action_btn("wf-step-1", "+1", None)
                        .h(px(22.0))
                        .px_2()
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.controller.step_clock();
                            cx.notify();
                        })),
                )
                .child(
                    theme::action_btn("wf-run-16", "+16", None)
                        .h(px(22.0))
                        .px_2()
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.controller.run_cycles(16);
                            cx.notify();
                        })),
                )
                .child(
                    theme::action_btn("wf-run-64", "+64", None)
                        .h(px(22.0))
                        .px_2()
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.controller.run_cycles(64);
                            cx.notify();
                        })),
                )
                .child(
                    theme::action_btn("wf-reset", "Reset", None)
                        .h(px(22.0))
                        .px_2()
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.controller.reset_sim();
                            cx.notify();
                        })),
                ),
        )
        .child(
            // Right: Zoom Controls + VCD Export + Pop-Out Close (`×`)
            div()
                .h_flex()
                .items_center()
                .gap_1()
                .flex_shrink_0()
                .child(
                    theme::action_btn("wf-zoom-out", "−", None)
                        .h(px(22.0))
                        .px_1p5()
                        .on_click(cx.listener(move |_app, _, _, cx| {
                            ui_zoom_out.update(cx, |s, _| {
                                s.px_per_cycle = (s.px_per_cycle * 0.78)
                                    .clamp(MIN_PX_PER_CYCLE, MAX_PX_PER_CYCLE);
                            });
                            cx.notify();
                        })),
                )
                .child(
                    theme::action_btn("wf-zoom-in", "+", None)
                        .h(px(22.0))
                        .px_1p5()
                        .on_click(cx.listener(move |_app, _, _, cx| {
                            ui_zoom_in.update(cx, |s, _| {
                                s.px_per_cycle = (s.px_per_cycle * 1.28)
                                    .clamp(MIN_PX_PER_CYCLE, MAX_PX_PER_CYCLE);
                            });
                            cx.notify();
                        })),
                )
                .child(
                    theme::action_btn("wf-zoom-fit", "Fit", None)
                        .h(px(22.0))
                        .px_2()
                        .on_click(cx.listener(move |app, _, _, cx| {
                            let cycles = app.controller.waveform.total_cycles.max(1) as f32;
                            ui_fit.update(cx, |s, _| {
                                let w =
                                    (s.canvas_bounds.get().size.width.as_f32() - 24.0).max(120.0);
                                s.px_per_cycle =
                                    (w / cycles).clamp(MIN_PX_PER_CYCLE, MAX_PX_PER_CYCLE);
                                s.scroll_px = 0.0;
                            });
                            cx.notify();
                        })),
                )
                .child(div().w(px(1.0)).h_3p5().mx_1().bg(rgb(theme::BORDER_SUBTLE)))
                .child(
                    theme::action_btn("wf-export-vcd", "Export VCD", None)
                        .h(px(22.0))
                        .px_2()
                        .on_click(cx.listener(|app, _, _, cx| {
                            match app.controller.export_vcd(None) {
                                Ok(path) => app.set_status(
                                    format!("Exported IEEE VCD waveform to {}.", path.display()),
                                    false,
                                    cx,
                                ),
                                Err(err) => app.set_status(err, true, cx),
                            }
                        })),
                )
                .child(div().w(px(1.0)).h_3p5().mx_0p5().bg(rgb(theme::BORDER_SUBTLE)))
                .child(
                    theme::icon_toggle_btn(
                        "wf-fullscreen",
                        if is_fs { "⤡" } else { "⤢" },
                        is_fs,
                    )
                    .h(px(22.0))
                    .min_w(px(22.0))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.toggle_fullscreen_target(FullscreenTarget::Waveform, cx);
                    })),
                )
                .when(!is_fs, |bar| {
                    bar.child(
                        theme::icon_toggle_btn("wf-close-popout", "×", false)
                            .h(px(22.0))
                            .min_w(px(22.0))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.active_popout = None;
                                cx.notify();
                            })),
                    )
                }),
        )
}

fn render_signal_gutter(
    trace: &WaveformTrace,
    has_proto: bool,
    frame_count: usize,
    active_cycle: u64,
) -> impl IntoElement {
    let mut gutter = div()
        .v_flex()
        .w(px(GUTTER_W))
        .flex_shrink_0()
        .bg(rgb(theme::STEEL_800))
        .border_r_1()
        .border_color(rgb(theme::STEEL_500))
        .child(
            // Ruler header cell
            div()
                .h(px(RULER_H))
                .h_flex()
                .items_center()
                .justify_between()
                .px_2()
                .bg(rgb(RULER_BG))
                .border_b_1()
                .border_color(rgb(theme::STEEL_500))
                .font_family(theme::FONT_MONO)
                .text_size(px(theme::T11))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(theme::INK_3))
                .child(div().font_family(".SystemUIFont").font_weight(FontWeight::MEDIUM).child("Signal"))
                .child(format!("@{active_cycle}")),
        );

    if has_proto {
        gutter = gutter.child(
            div()
                .h(px(PROTO_LANE_H))
                .h_flex()
                .items_center()
                .justify_between()
                .px_2()
                .bg(rgb(PROTO_LANE_BG))
                .border_b_1()
                .border_color(rgb(theme::STEEL_500))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(5.0))
                        .child(
                            div()
                                .w(px(4.0))
                                .h(px(12.0))
                                .rounded(px(1.0))
                                .bg(rgb(PROTO_MINT_HEX)),
                        )
                        .child(
                            div()
                                .text_size(px(theme::T13))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(PROTO_MINT_HEX))
                                .child("Protocol"),
                        ),
                )
                .child(
                    div()
                        .text_size(px(theme::T11))
                        .font_family(theme::FONT_MONO)
                        .text_color(rgb(theme::INK_2))
                        .child(format!("{frame_count} frames")),
                ),
        );
    }

    for (idx, sig) in trace.signals.iter().enumerate() {
        let val_opt = sig.value_at(active_cycle);
        let (val_text, val_col) = match val_opt {
            Some(v) => (format_signal_value(v, sig.radix), value_color_hex(v)),
            None => ("-".into(), theme::INK_3),
        };
        let row_bg = if idx % 2 == 1 {
            GUTTER_ROW_ALT
        } else {
            theme::STEEL_800
        };

        gutter = gutter.child(
            div()
                .h(px(SIGNAL_ROW_H))
                .h_flex()
                .items_center()
                .justify_between()
                .gap_1()
                .px_2()
                .bg(rgb(row_bg))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_1()
                        .min_w_0()
                        .flex_1()
                        .overflow_hidden()
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(theme::T11))
                                .font_family(theme::FONT_MONO)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme::INK))
                                .child(sig.name.clone()),
                        )
                        .children((sig.width > 1).then(|| {
                            div()
                                .flex_shrink_0()
                                .px_1()
                                .rounded(px(2.0))
                                .bg(rgb(theme::STEEL_950))
                                .text_size(px(theme::T11))
                                .font_family(theme::FONT_MONO)
                                .text_color(rgb(theme::INK_3))
                                .child(format!("[{}]", sig.width))
                        })),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(2.0))
                        .bg(theme::rgba_hex(val_col, 0.16))
                        .text_size(px(theme::T11))
                        .font_family(theme::FONT_MONO)
                        .font_weight(FontWeight::BOLD)
                        .whitespace_nowrap()
                        .text_color(rgb(val_col))
                        .child(val_text),
                ),
        );
    }

    gutter
}

fn render_empty_state(cx: &mut Context<BitLevelApp>) -> impl IntoElement {
    div()
        .flex_1()
        .size_full()
        .v_flex()
        .items_center()
        .justify_center()
        .gap_2()
        .bg(rgb(SCOPE_BG))
        .px_4()
        .child(
            div()
                .text_size(px(theme::T13))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::TEXT_PRIMARY))
                .child("No cycles recorded yet"),
        )
        .child(
            div()
                .text_size(px(theme::T13))
                .text_color(rgb(theme::TEXT_MUTED))
                .child("Step the clock to record how each signal changes over time."),
        )
        .child(
            div()
                .h_flex()
                .items_center()
                .gap_2()
                .pt_1()
                .child(
                    theme::action_btn("wf-empty-run-16", "Run 16 cycles", Some(SIG_ONE_HEX))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.controller.run_cycles(16);
                            cx.notify();
                        })),
                )
                .child(
                    theme::action_btn("wf-empty-step-1", "Step +1", None).on_click(
                        cx.listener(|app, _, _, cx| {
                            app.controller.step_clock();
                            cx.notify();
                        }),
                    ),
                ),
        )
}

// ---------------------------------------------------------------------------
// Public Entry Point
// ---------------------------------------------------------------------------

/// Render the bottom-docked Live Timing & Waveform Oscilloscope.
pub fn render(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let ui_state = window.use_keyed_state("bitlevel-waveform-ui", cx, |_, _| {
        WaveformUiState::default()
    });

    let total_cycles = app.controller.waveform.total_cycles;
    let is_empty = app.controller.waveform.signals.is_empty() || total_cycles == 0;

    let toolbar = render_oscilloscope_toolbar(app, ui_state.clone(), cx);

    let body: AnyElement = if is_empty {
        render_empty_state(cx).into_any_element()
    } else {
        let frames = if !app.controller.protocol_frames.is_empty() {
            app.controller.protocol_frames.clone()
        } else {
            app.controller.waveform.protocol_frames.clone()
        };
        let has_proto = !frames.is_empty();
        let frame_count = frames.len();
        let active_cycle = app
            .controller
            .scrub_cycle
            .unwrap_or_else(|| total_cycles.saturating_sub(1));

        let content_h = RULER_H
            + if has_proto { PROTO_LANE_H } else { 0.0 }
            + (app.controller.waveform.signals.len() as f32) * SIGNAL_ROW_H;

        let (px_per_cycle, scroll_px, hovered_cycle, bounds_cell) = {
            let ui = ui_state.read(cx);
            (
                ui.px_per_cycle,
                ui.scroll_px,
                ui.hovered_cycle,
                ui.canvas_bounds.clone(),
            )
        };

        let snapshot = WaveformPaintSnapshot {
            trace: app.controller.waveform.clone(),
            frames,
            px_per_cycle,
            scroll_px,
            scrub_cycle: app.controller.scrub_cycle,
            hovered_cycle,
        };

        let gutter = render_signal_gutter(
            &app.controller.waveform,
            has_proto,
            frame_count,
            active_cycle,
        );

        let ui_down = ui_state.clone();
        let ui_move = ui_state.clone();
        let ui_up = ui_state.clone();
        let ui_up_out = ui_state.clone();
        let ui_scroll = ui_state.clone();

        let trace_canvas = div()
            .id("waveform-trace-canvas")
            .flex_1()
            .min_w_0()
            .h(px(content_h.max(120.0)))
            .bg(rgb(SCOPE_BG))
            .cursor(CursorStyle::ResizeLeftRight)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, ev: &MouseDownEvent, _window, cx| {
                    let (bounds, px_c, scroll) = {
                        let s = ui_down.read(cx);
                        (s.canvas_bounds.get(), s.px_per_cycle, s.scroll_px)
                    };
                    let cycle = screen_x_to_cycle(
                        ev.position.x.as_f32(),
                        bounds.origin.x.as_f32(),
                        px_c,
                        scroll,
                        app.controller.waveform.total_cycles,
                    );
                    app.controller.scrub_to_cycle(Some(cycle));
                    ui_down.update(cx, |s, _| {
                        s.scrubbing = true;
                        s.hovered_cycle = Some(cycle);
                    });
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |app, ev: &MouseMoveEvent, _window, cx| {
                let (bounds, px_c, scroll, scrubbing) = {
                    let s = ui_move.read(cx);
                    (
                        s.canvas_bounds.get(),
                        s.px_per_cycle,
                        s.scroll_px,
                        s.scrubbing,
                    )
                };
                let cycle = screen_x_to_cycle(
                    ev.position.x.as_f32(),
                    bounds.origin.x.as_f32(),
                    px_c,
                    scroll,
                    app.controller.waveform.total_cycles,
                );
                let mut changed = false;
                if scrubbing && ev.pressed_button == Some(MouseButton::Left) {
                    if app.controller.scrub_cycle != Some(cycle) {
                        app.controller.scrub_to_cycle(Some(cycle));
                        changed = true;
                    }
                } else if scrubbing {
                    ui_move.update(cx, |s, _| s.scrubbing = false);
                }

                let hover_changed = ui_move.update(cx, |s, _| {
                    let diff = s.hovered_cycle != Some(cycle);
                    s.hovered_cycle = Some(cycle);
                    diff
                });

                if changed || hover_changed {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |_app, _ev: &MouseUpEvent, _window, cx| {
                    ui_up.update(cx, |s, _| s.scrubbing = false);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |_app, _ev: &MouseUpEvent, _window, cx| {
                    ui_up_out.update(cx, |s, _| s.scrubbing = false);
                }),
            )
            .on_scroll(cx.listener(move |app, ev: &ScrollEvent, _window, cx| {
                let total_c = app.controller.waveform.total_cycles.max(1) as f32;
                ui_scroll.update(cx, |s, _| {
                    if ev.modifiers.control || ev.modifiers.platform || ev.modifiers.shift {
                        let factor = match ev.delta {
                            ScrollDelta::Pixels(p) => (p.y.as_f32() * 0.006).exp().clamp(0.84, 1.18),
                            ScrollDelta::Lines(l) => 1.12_f32.powf(l.y.clamp(-4.0, 4.0)),
                        };
                        s.px_per_cycle =
                            (s.px_per_cycle * factor).clamp(MIN_PX_PER_CYCLE, MAX_PX_PER_CYCLE);
                    } else {
                        let (dx, dy) = match ev.delta {
                            ScrollDelta::Pixels(p) => (p.x.as_f32(), p.y.as_f32()),
                            ScrollDelta::Lines(l) => (l.x * 28.0, l.y * 28.0),
                        };
                        let pan_delta = if dx.abs() > 0.1 { -dx } else { -dy };
                        let view_w = s.canvas_bounds.get().size.width.as_f32().max(120.0);
                        let max_scroll = (total_c * s.px_per_cycle - view_w + 48.0).max(0.0);
                        s.scroll_px = (s.scroll_px + pan_delta).clamp(0.0, max_scroll);
                    }
                });
                cx.notify();
            }))
            .child(
                canvas(
                    move |bounds, _window, _cx| {
                        bounds_cell.set(bounds);
                    },
                    move |bounds, _prepaint, window, cx| {
                        paint_waveform_canvas(bounds, &snapshot, window, cx);
                    },
                )
                .size_full(),
            );

        div()
            .id("waveform-scroll-body")
            .flex_1()
            .min_w_0()
            .min_h_0()
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .min_w_0()
                    .min_h(px(content_h.max(120.0)))
                    .child(gutter)
                    .child(trace_canvas),
            )
            .into_any_element()
    };

    div()
        .bg(rgb(theme::STEEL_800))
        .v_flex()
        .size_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .child(toolbar)
        .child(body)
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Unit Tests (Note: `use gpui_kit::*;` shadows `#[test]`, use full attribute path)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn waveform_cycle_coordinate_and_scrub_mapping() {
        let px_per_cycle = 24.0;
        let scroll_px = 48.0; // scrolled 2 cycles right
        let origin_x = 200.0;

        // Cycle 5 starts at local x = 5*24 - 48 = 72 -> screen x = 272
        assert!((cycle_to_x(5, px_per_cycle, scroll_px) - 72.0).abs() < 1e-3);
        assert_eq!(
            screen_x_to_cycle(280.0, origin_x, px_per_cycle, scroll_px, 20),
            5
        );
        // Past the right end clamps cleanly to total_cycles - 1
        assert_eq!(
            screen_x_to_cycle(5000.0, origin_x, px_per_cycle, scroll_px, 20),
            19
        );
    }

    #[::core::prelude::v1::test]
    fn waveform_formatting_and_protocol_labels() {
        assert_eq!(
            format_signal_value(&LogicVec::from_bit(LogicBit::One), SignalRadix::Bin),
            "1"
        );
        assert_eq!(
            format_signal_value(&LogicVec::from_bit(LogicBit::X), SignalRadix::Hex),
            "X"
        );
        assert_eq!(
            format_signal_value(&LogicVec::from_u64(0x5A, 8), SignalRadix::Hex),
            "0x5A"
        );
        assert_eq!(
            format_signal_value(&LogicVec::from_u64(0x41, 8), SignalRadix::Ascii),
            "'A' 0x41"
        );

        let frame = ProtocolFrame {
            protocol: ProtocolKind::Uart,
            start_cycle: 8,
            end_cycle: 88,
            label: String::new(),
            payload_bytes: vec![0x41],
            is_error: false,
            error_reason: None,
        };
        assert_eq!(format_protocol_frame_label(&frame), "UART 'A' 0x41");
        let err_frame = ProtocolFrame {
            is_error: true,
            ..frame
        };
        assert_eq!(format_protocol_frame_label(&err_frame), "ERR: UART 'A' 0x41");
        assert!(choose_tick_step(10.0) >= 5);
        assert_eq!(choose_tick_step(50.0), 1);
    }
}
