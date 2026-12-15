//! Tangible On-Board Hardware Output Peripherals ("Anodized Silicon Bench"):
//!
//! Automatically floats sleek physical hardware modules on the right / bottom-right of the
//! schematic bench whenever relevant to the active tier/level (hidden on simple Level 1.01–1.05
//! single-bit gate puzzles for strict progressive disclosure):
//!
//! 1. **7-Segment Hex LED Display** (Tier 1 Adder/ALU/Mux, Tier 2 Counters/Registers, Tier 3 Verilog):
//!    Real vector beveled 7-segment polygons (`a..g` + decimal point via GPUI `PathBuilder`) in
//!    glowing Signal Amber-Copper (`#E89B2D`) vs dark etched glass (`#25282E`) inside a matte
//!    black hardware bezel, showing 2 hex digits (`00`–`FF`) plus decimal readout.
//! 2. **16×16 Live RGB Pixel Screen** (Tier 4–5 BL-16 CPU / ASM / Tiny-C, Tier 6 SPI OLED):
//!    Recessed hardware OLED bezel painting all 256 pixels of `controller.hardware_displays.pixel_fb`
//!    via GPUI `canvas(...)` with crisp pixel gaps, phosphor bloom, live step trigger, and an
//!    interactive Tower of Hanoi / sprite demo pattern switcher.
//! 3. **Live Phosphor Serial CRT Terminal** (Tier 5–6 UART TX/RX & BL-16 MMIO stdout):
//!    Recessed miniature phosphor CRT monitor with subtle scanlines, crisp monospace output,
//!    blinking cursor block, live byte counter, and quick step trigger.

use crate::app::BitLevelApp;
use crate::controller::{AppScreen, palette_color_4bit};
use crate::theme;
use bitlevel_core::{LevelMode, PortDir, ProtocolKind, TierId};
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;

const SEG_UNLIT_HEX: u32 = 0x25282E;
const SEG_LIT_HEX: u32 = theme::ACCENT_AMBER; // #E89B2D Signal Amber-Copper
const SEG_LIT_CORE_HEX: u32 = 0xFFD588;
const CRT_BEZEL_BG: u32 = 0x0A0C0E;
const CRT_MAX_COLS: usize = 26;
const CRT_MAX_ROWS: usize = 4;

// ---------------------------------------------------------------------------
// Transient Demo Switcher State (for Interactive 16×16 OLED Preview)
// ---------------------------------------------------------------------------

#[derive(Default)]
struct HardwareDisplayUiState {
    demo_step: u8,
}

// ---------------------------------------------------------------------------
// Pure Hardware Decoding, Progressive Disclosure & CRT Formatting Helpers
// ---------------------------------------------------------------------------

/// Which physical output peripherals should appear for the active workbench context.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ActiveHardwareModules {
    pub seven_seg: bool,
    pub pixel_screen: bool,
    pub serial_crt: bool,
}

impl ActiveHardwareModules {
    pub const fn any(self) -> bool {
        self.seven_seg || self.pixel_screen || self.serial_crt
    }
}

/// Returns `true` for early onboarding single-bit gate levels (`1.01`–`1.05`) where hardware
/// peripherals stay hidden so the bench remains completely uncluttered.
pub(crate) fn is_early_single_bit_level(level_id: &str) -> bool {
    matches!(level_id, "1.01" | "1.02" | "1.03" | "1.04" | "1.05")
}

/// Determine which hardware output peripherals are relevant for the current level/tier/state.
#[allow(clippy::too_many_arguments)]
pub(crate) fn determine_active_modules(
    is_sandbox: bool,
    sandbox_idx: Option<usize>,
    level_id: Option<&str>,
    tier: Option<TierId>,
    level_mode: Option<LevelMode>,
    has_multibit_output_port: bool,
    protocol_hint: ProtocolKind,
    has_seven_seg_val: bool,
    pixel_fb_dirty: bool,
    has_crt_output: bool,
) -> ActiveHardwareModules {
    if !is_sandbox && level_id.is_some_and(is_early_single_bit_level) {
        return ActiveHardwareModules::default();
    }

    let mut mods = ActiveHardwareModules {
        seven_seg: has_seven_seg_val,
        pixel_screen: pixel_fb_dirty,
        serial_crt: has_crt_output,
    };

    if is_sandbox {
        match sandbox_idx {
            Some(1) => {
                mods.seven_seg = true;
                mods.pixel_screen = true;
                mods.serial_crt = true;
            }
            Some(2) => {
                mods.pixel_screen = true;
                mods.serial_crt = true;
            }
            _ => {
                if has_multibit_output_port {
                    mods.seven_seg = true;
                }
            }
        }
        return mods;
    }

    match tier {
        Some(TierId::Tier1Logic) => {
            // Tier 1 ALU / Adder / Mux levels (>= 1.06) with multi-bit outputs get 7-seg
            if has_multibit_output_port {
                mods.seven_seg = true;
            }
        }
        Some(TierId::Tier2Sequential) | Some(TierId::Tier3HdlBridge) => {
            if has_multibit_output_port {
                mods.seven_seg = true;
            }
        }
        Some(TierId::Tier4CpuArch) => {
            mods.seven_seg = true;
            mods.pixel_screen = true;
        }
        Some(TierId::Tier5AssemblyC) => {
            mods.pixel_screen = true;
            mods.serial_crt = true;
        }
        Some(TierId::Tier6ProtocolAsic) => {
            if protocol_hint == ProtocolKind::Spi {
                mods.pixel_screen = true;
            } else {
                mods.serial_crt = true;
            }
            if level_mode == Some(LevelMode::AsicProtocol) && protocol_hint == ProtocolKind::Spi {
                mods.serial_crt = has_crt_output;
            }
        }
        None => {}
    }

    mods
}

/// Standard 7-segment bitmask for a hexadecimal nibble `0x0..=0xF`.
///
/// Bit layout (LSB to MSB):
/// - bit 0 (`0x01`): `a` (top)
/// - bit 1 (`0x02`): `b` (top-right)
/// - bit 2 (`0x04`): `c` (bottom-right)
/// - bit 3 (`0x08`): `d` (bottom)
/// - bit 4 (`0x10`): `e` (bottom-left)
/// - bit 5 (`0x20`): `f` (top-left)
/// - bit 6 (`0x40`): `g` (middle)
pub(crate) const fn seven_seg_bitmask(nibble: u8) -> u8 {
    const TABLE: [u8; 16] = [
        0x3F, // 0: a b c d e f
        0x06, // 1: b c
        0x5B, // 2: a b d e g
        0x4F, // 3: a b c d g
        0x66, // 4: b c f g
        0x6D, // 5: a c d f g
        0x7D, // 6: a c d e f g
        0x07, // 7: a b c
        0x7F, // 8: a b c d e f g
        0x6F, // 9: a b c d f g
        0x77, // A: a b c e f g
        0x7C, // b: c d e f g
        0x39, // C: a d e f
        0x5E, // d: b c d e g
        0x79, // E: a d e f g
        0x71, // F: a e f g
    ];
    TABLE[(nibble & 0x0F) as usize]
}

/// Wrap raw serial CRT text into fixed-width phosphor terminal lines, keeping the bottom
/// `max_rows` visible lines scrolled into view.
pub(crate) fn format_crt_lines(raw: &str, max_cols: usize, max_rows: usize) -> Vec<String> {
    let cols = max_cols.max(1);
    let rows = max_rows.max(1);
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();

    for ch in raw.chars() {
        if ch == '\n' {
            lines.push(std::mem::take(&mut current));
            continue;
        }
        if ch == '\r' {
            continue;
        }
        let printable = if ch.is_ascii_graphic() || ch == ' ' {
            ch
        } else {
            '.'
        };
        current.push(printable);
        if current.len() >= cols {
            lines.push(std::mem::take(&mut current));
        }
    }
    lines.push(current);

    if lines.len() > rows {
        lines.split_off(lines.len() - rows)
    } else {
        lines
    }
}

/// Format a compact live CRT byte-count label (`0 B`, `14 B`, `1.2 KB`).
pub(crate) fn format_crt_byte_count(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        format!("{:.1} KB", (bytes as f32) / 1024.0)
    }
}

/// Paint an interactive hardware demo frame into the 16×16 RGB framebuffer so players can
/// preview live graphics (Tower of Hanoi pegs/disks, bouncing sprite, or OLED color bars).
pub(crate) fn render_oled_demo_frame(fb: &mut [u32; 256], step: u8) {
    fb.fill(theme::BG_RECESSED);
    let mode = (step / 4) % 3;
    let phase = (step % 4) as usize;

    let set_px = |buf: &mut [u32; 256], x: usize, y: usize, pal: u8| {
        if x < 16 && y < 16 {
            buf[y * 16 + x] = palette_color_4bit(pal);
        }
    };

    match mode {
        // Mode 0: Tower of Hanoi 3-peg live disk animation
        0 => {
            // Base bench rail
            for x in 1..15 {
                set_px(fb, x, 14, 13);
            }
            // Three brass pegs at x = 3, 8, 13
            for peg_x in [3usize, 8, 13] {
                for y in 4..14 {
                    set_px(fb, peg_x, y, 14);
                }
            }
            // Disks shift across pegs with each step
            let (d0_peg, d1_peg, d2_peg) = match phase {
                0 => (3, 3, 3),
                1 => (13, 3, 3),
                2 => (13, 8, 3),
                _ => (8, 8, 13),
            };
            let draw_disk = |buf: &mut [u32; 256], cx: usize, y: usize, half_w: usize, pal: u8| {
                for dx in 0..=half_w {
                    if cx >= dx {
                        set_px(buf, cx - dx, y, pal);
                    }
                    set_px(buf, cx + dx, y, pal);
                }
            };
            draw_disk(fb, d2_peg, 13, 2, 2); // Largest disk (Amber)
            draw_disk(fb, d1_peg, if d1_peg == d2_peg { 11 } else { 13 }, 1, 1); // Mid disk (Emerald)
            let top_y = if d0_peg == d1_peg && d1_peg == d2_peg {
                9
            } else if d0_peg == d1_peg || d0_peg == d2_peg {
                11
            } else {
                13
            };
            draw_disk(fb, d0_peg, top_y, 0, 4); // Top disk (Quartz Ice)
        }
        // Mode 1: Bouncing phosphor sprite with corner trails
        1 => {
            let positions = [(3usize, 4usize), (9, 6), (11, 11), (5, 9)];
            let (cx, cy) = positions[phase];
            // Frame corners
            for &(x, y) in &[(0, 0), (15, 0), (0, 15), (15, 15)] {
                set_px(fb, x, y, 6);
            }
            // Soft trail
            let (px_prev, py_prev) = positions[(phase + 3) % 4];
            set_px(fb, px_prev, py_prev, 10);
            // 3x3 glowing sprite diamond
            set_px(fb, cx, cy, 15);
            for &(dx, dy) in &[(-1isize, 0isize), (1, 0), (0, -1), (0, 1)] {
                let nx = (cx as isize + dx).clamp(0, 15) as usize;
                let ny = (cy as isize + dy).clamp(0, 15) as usize;
                set_px(fb, nx, ny, 1);
            }
        }
        // Mode 2: Hardware OLED calibration color bars
        _ => {
            let cols = [1u8, 2, 3, 4, 6, 7, 8, 5];
            for y in 1..15 {
                for x in 0..16 {
                    let bar = ((x / 2) + phase) % cols.len();
                    set_px(fb, x, y, cols[bar]);
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Vector 7-Segment LED Painter (`PathBuilder` Beveled Polygons)
// ---------------------------------------------------------------------------

/// Paint a single hexagonal beveled horizontal segment centered along `(x0..x1, y)` with italic slant.
#[allow(clippy::too_many_arguments)]
fn paint_h_segment(
    window: &mut Window,
    x0: f32,
    x1: f32,
    y: f32,
    thickness: f32,
    slant: f32,
    y_ref: f32,
    lit: bool,
) {
    let half = thickness * 0.5;
    let tip = half * 0.95;
    let sx = |px_x: f32, px_y: f32| -> Point<Pixels> {
        point(px(px_x + (y_ref - px_y) * slant), px(px_y))
    };

    let poly = [
        sx(x0, y),
        sx(x0 + tip, y - half),
        sx(x1 - tip, y - half),
        sx(x1, y),
        sx(x1 - tip, y + half),
        sx(x0 + tip, y + half),
    ];

    if lit {
        // Warm outer phosphor bloom
        let mut glow_pb = PathBuilder::stroke(px(2.4));
        glow_pb.add_polygon(&poly, true);
        if let Ok(path) = glow_pb.build() {
            window.paint_path(path, theme::rgba_hex(SEG_LIT_HEX, 0.26));
        }
    }

    let mut pb = PathBuilder::fill();
    pb.add_polygon(&poly, true);
    if let Ok(path) = pb.build() {
        window.paint_path(
            path,
            rgb(if lit { SEG_LIT_HEX } else { SEG_UNLIT_HEX }),
        );
    }

    if lit {
        // Subtle hot core ridge
        let mut core = PathBuilder::stroke(px(0.9));
        core.move_to(sx(x0 + tip + 1.0, y));
        core.line_to(sx(x1 - tip - 1.0, y));
        if let Ok(path) = core.build() {
            window.paint_path(path, theme::rgba_hex(SEG_LIT_CORE_HEX, 0.70));
        }
    }
}

/// Paint a single hexagonal beveled vertical segment along `(x, y0..y1)` with italic slant.
#[allow(clippy::too_many_arguments)]
fn paint_v_segment(
    window: &mut Window,
    x: f32,
    y0: f32,
    y1: f32,
    thickness: f32,
    slant: f32,
    y_ref: f32,
    lit: bool,
) {
    let half = thickness * 0.5;
    let tip = half * 0.95;
    let sx = |px_x: f32, px_y: f32| -> Point<Pixels> {
        point(px(px_x + (y_ref - px_y) * slant), px(px_y))
    };

    let poly = [
        sx(x, y0),
        sx(x + half, y0 + tip),
        sx(x + half, y1 - tip),
        sx(x, y1),
        sx(x - half, y1 - tip),
        sx(x - half, y0 + tip),
    ];

    if lit {
        let mut glow_pb = PathBuilder::stroke(px(2.4));
        glow_pb.add_polygon(&poly, true);
        if let Ok(path) = glow_pb.build() {
            window.paint_path(path, theme::rgba_hex(SEG_LIT_HEX, 0.26));
        }
    }

    let mut pb = PathBuilder::fill();
    pb.add_polygon(&poly, true);
    if let Ok(path) = pb.build() {
        window.paint_path(
            path,
            rgb(if lit { SEG_LIT_HEX } else { SEG_UNLIT_HEX }),
        );
    }

    if lit {
        let mut core = PathBuilder::stroke(px(0.9));
        core.move_to(sx(x, y0 + tip + 1.0));
        core.line_to(sx(x, y1 - tip - 1.0));
        if let Ok(path) = core.build() {
            window.paint_path(path, theme::rgba_hex(SEG_LIT_CORE_HEX, 0.70));
        }
    }
}

/// Paint one complete vector 7-segment digit (`a..g` + optional decimal point) inside `rect`.
fn paint_seven_seg_digit(
    window: &mut Window,
    origin_x: f32,
    origin_y: f32,
    digit_w: f32,
    digit_h: f32,
    nibble: u8,
    dp_lit: bool,
) {
    let mask = seven_seg_bitmask(nibble);
    let t = (digit_w * 0.165).clamp(3.2, 5.2);
    let gap = 1.6;
    let slant = 0.095; // Classic subtle 5.4° LED display slant
    let y_ref = origin_y + digit_h * 0.5;

    let x_left = origin_x + t * 0.75;
    let x_right = origin_x + digit_w - t * 0.75;
    let y_top = origin_y + t * 0.65;
    let y_mid = origin_y + digit_h * 0.5;
    let y_bot = origin_y + digit_h - t * 0.65;

    // a (top)
    paint_h_segment(window, x_left + gap, x_right - gap, y_top, t, slant, y_ref, (mask & 0x01) != 0);
    // b (top-right)
    paint_v_segment(window, x_right, y_top + gap, y_mid - gap, t, slant, y_ref, (mask & 0x02) != 0);
    // c (bottom-right)
    paint_v_segment(window, x_right, y_mid + gap, y_bot - gap, t, slant, y_ref, (mask & 0x04) != 0);
    // d (bottom)
    paint_h_segment(window, x_left + gap, x_right - gap, y_bot, t, slant, y_ref, (mask & 0x08) != 0);
    // e (bottom-left)
    paint_v_segment(window, x_left, y_mid + gap, y_bot - gap, t, slant, y_ref, (mask & 0x10) != 0);
    // f (top-left)
    paint_v_segment(window, x_left, y_top + gap, y_mid - gap, t, slant, y_ref, (mask & 0x20) != 0);
    // g (middle)
    paint_h_segment(window, x_left + gap, x_right - gap, y_mid, t, slant, y_ref, (mask & 0x40) != 0);

    // Decimal point dot at bottom-right
    let dp_r = (t * 0.48).max(1.8);
    let dp_cx = x_right + t * 1.15;
    let dp_cy = y_bot;
    window.paint_quad(quad(
        Bounds::new(
            point(px(dp_cx - dp_r), px(dp_cy - dp_r)),
            size(px(dp_r * 2.0), px(dp_r * 2.0)),
        ),
        px(dp_r),
        rgb(if dp_lit { SEG_LIT_HEX } else { SEG_UNLIT_HEX }),
        px(0.0),
        transparent_black(),
        BorderStyle::Solid,
    ));
}

fn render_seven_seg_module(value: u8) -> Div {
    let hi = (value >> 4) & 0x0F;
    let lo = value & 0x0F;

    let display_canvas = canvas(
        |_, _, _| {},
        move |bounds, _, window, _cx| {
            // Matte black recessed glass bezel
            window.paint_quad(quad(
                bounds,
                px(4.0),
                rgb(theme::BG_VOID),
                px(1.0),
                rgb(theme::BORDER_SUBTLE),
                BorderStyle::Solid,
            ));

            let ox = bounds.origin.x.as_f32();
            let oy = bounds.origin.y.as_f32();
            let w = bounds.size.width.as_f32();
            let h = bounds.size.height.as_f32();

            let pad_x = 12.0;
            let pad_y = 7.0;
            let digit_h = (h - pad_y * 2.0).max(20.0);
            let digit_w = ((w - pad_x * 2.0 - 18.0) * 0.5).clamp(18.0, 32.0);
            let left_x = ox + (w - (digit_w * 2.0 + 18.0)) * 0.5;

            paint_seven_seg_digit(window, left_x, oy + pad_y, digit_w, digit_h, hi, false);
            paint_seven_seg_digit(
                window,
                left_x + digit_w + 14.0,
                oy + pad_y,
                digit_w,
                digit_h,
                lo,
                value != 0,
            );
        },
    )
    .w(px(116.0))
    .h(px(58.0));

    div()
        .v_flex()
        .gap_1()
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .font_family("Menlo")
                        .text_size(px(9.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child("7-SEG HEX"),
                )
                .child(
                    div()
                        .font_family("Menlo")
                        .text_size(px(9.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme::ACCENT_AMBER))
                        .child(format!("0x{value:02X} · {value}")),
                ),
        )
        .child(display_canvas)
}

// ---------------------------------------------------------------------------
// 16×16 Live RGB Pixel Screen Module (`canvas(...)` with Pixel Gap & Bloom)
// ---------------------------------------------------------------------------

fn render_pixel_screen_module(
    fb: [u32; 256],
    ui_state: Entity<HardwareDisplayUiState>,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let lit_count = fb
        .iter()
        .filter(|&&c| c != theme::BG_RECESSED && c != theme::BG_VOID && c != 0)
        .count();

    let oled_canvas = canvas(
        |_, _, _| {},
        move |bounds, _, window, _cx| {
            // Recessed matte OLED glass bezel
            window.paint_quad(quad(
                bounds,
                px(5.0),
                rgb(CRT_BEZEL_BG),
                px(1.0),
                rgb(theme::BORDER_DEFAULT),
                BorderStyle::Solid,
            ));

            let pad = 4.0;
            let inner_w = (bounds.size.width.as_f32() - pad * 2.0).max(16.0);
            let inner_h = (bounds.size.height.as_f32() - pad * 2.0).max(16.0);
            let cell_w = inner_w / 16.0;
            let cell_h = inner_h / 16.0;
            let gap = 1.2;
            let ox = bounds.origin.x.as_f32() + pad;
            let oy = bounds.origin.y.as_f32() + pad;

            for row in 0..16usize {
                for col_idx in 0..16usize {
                    let color_hex = fb[row * 16 + col_idx];
                    let is_lit =
                        color_hex != theme::BG_RECESSED && color_hex != theme::BG_VOID && color_hex != 0;

                    let x = ox + (col_idx as f32) * cell_w + gap * 0.5;
                    let y = oy + (row as f32) * cell_h + gap * 0.5;
                    let pw = (cell_w - gap).max(1.0);
                    let ph = (cell_h - gap).max(1.0);

                    if is_lit {
                        // Subtle phosphor bloom halo
                        window.paint_quad(quad(
                            Bounds::new(point(px(x - 0.8), px(y - 0.8)), size(px(pw + 1.6), px(ph + 1.6))),
                            px(2.0),
                            theme::rgba_hex(color_hex, 0.24),
                            px(0.0),
                            transparent_black(),
                            BorderStyle::Solid,
                        ));
                    }

                    // Core OLED sub-pixel
                    let fill_col = if is_lit { rgb(color_hex) } else { rgb(0x14171C) };
                    window.paint_quad(quad(
                        Bounds::new(point(px(x), px(y)), size(px(pw), px(ph))),
                        px(1.2),
                        fill_col,
                        px(0.0),
                        transparent_black(),
                        BorderStyle::Solid,
                    ));

                    if is_lit && ph >= 4.0 {
                        // Micro specular top glint
                        window.paint_quad(fill(
                            Bounds::new(
                                point(px(x + 0.8), px(y + 0.6)),
                                size(px((pw - 1.6).max(1.0)), px(1.2)),
                            ),
                            theme::rgba_hex(0xFFFFFF, 0.20),
                        ));
                    }
                }
            }
        },
    )
    .w(px(152.0))
    .h(px(152.0));

    let ui_demo = ui_state.clone();

    div()
        .v_flex()
        .gap_1()
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap_1()
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .font_family("Menlo")
                                .text_size(px(9.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child("16×16 OLED"),
                        )
                        .child(
                            div()
                                .font_family("Menlo")
                                .text_size(px(9.0))
                                .text_color(if lit_count > 0 {
                                    rgb(theme::SIG_HIGH)
                                } else {
                                    rgb(theme::TEXT_MUTED)
                                })
                                .child(format!("{lit_count}px")),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(3.0))
                        .child(
                            div()
                                .id("hw-oled-step")
                                .px(px(4.0))
                                .py(px(1.0))
                                .rounded(px(3.0))
                                .cursor(CursorStyle::Arrow)
                                .bg(rgb(theme::BG_SURFACE))
                                .border_1()
                                .border_color(rgb(theme::BORDER_DEFAULT))
                                .font_family("Menlo")
                                .text_size(px(9.0))
                                .text_color(rgb(theme::SIG_HIGH))
                                .hover(|s| s.bg(rgb(theme::BG_HOVER)))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.controller.run_cycles(32);
                                    cx.notify();
                                }))
                                .child("▶"),
                        )
                        .child(
                            div()
                                .id("hw-oled-demo")
                                .px(px(4.0))
                                .py(px(1.0))
                                .rounded(px(3.0))
                                .cursor(CursorStyle::Arrow)
                                .bg(rgb(theme::BG_SURFACE))
                                .border_1()
                                .border_color(rgb(theme::BORDER_DEFAULT))
                                .font_family("Menlo")
                                .text_size(px(9.0))
                                .text_color(rgb(theme::ACCENT_AMBER))
                                .hover(|s| s.bg(rgb(theme::BG_HOVER)))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    let step = ui_demo.update(cx, |s, _| {
                                        let cur = s.demo_step;
                                        s.demo_step = s.demo_step.wrapping_add(1);
                                        cur
                                    });
                                    render_oled_demo_frame(
                                        &mut app.controller.hardware_displays.pixel_fb,
                                        step,
                                    );
                                    app.controller.hardware_displays.pixel_fb_dirty = true;
                                    cx.notify();
                                }))
                                .child("◈"),
                        ),
                ),
        )
        .child(oled_canvas)
}

// ---------------------------------------------------------------------------
// Live Phosphor Serial CRT Terminal Module
// ---------------------------------------------------------------------------

fn render_serial_crt_module(
    serial_crt: &str,
    cursor_visible: bool,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let byte_count = serial_crt.len();
    let lines = format_crt_lines(serial_crt, CRT_MAX_COLS, CRT_MAX_ROWS);
    let is_empty = serial_crt.is_empty();

    let scanlines = canvas(
        |_, _, _| {},
        move |bounds, _, window, _cx| {
            let ox = bounds.origin.x.as_f32();
            let oy = bounds.origin.y.as_f32();
            let w = bounds.size.width.as_f32();
            let h = bounds.size.height.as_f32();
            let mut y = oy + 2.0;
            while y < oy + h {
                window.paint_quad(fill(
                    Bounds::new(point(px(ox), px(y)), size(px(w), px(1.0))),
                    theme::rgba_hex(0x000000, 0.24),
                ));
                y += 3.0;
            }
        },
    )
    .absolute()
    .inset_0();

    let mut text_col = div().v_flex().gap(px(1.0)).w_full();
    if is_empty {
        text_col = text_col.child(
            div()
                .font_family("Menlo")
                .text_size(px(10.0))
                .text_color(theme::rgba_hex(theme::SIG_HIGH, 0.55))
                .whitespace_nowrap()
                .child(if cursor_visible { "READY ▌" } else { "READY" }),
        );
    } else {
        let last_idx = lines.len().saturating_sub(1);
        for (idx, line) in lines.iter().enumerate() {
            let rendered = if idx == last_idx && cursor_visible {
                format!("{line}█")
            } else if line.is_empty() {
                " ".into()
            } else {
                line.clone()
            };
            text_col = text_col.child(
                div()
                    .font_family("Menlo")
                    .text_size(px(10.0))
                    .line_height(px(13.5))
                    .text_color(rgb(theme::SIG_HIGH))
                    .whitespace_nowrap()
                    .child(rendered),
            );
        }
    }

    div()
        .v_flex()
        .gap_1()
        .w(px(214.0))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap_1()
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .size(px(5.5))
                                .rounded_full()
                                .bg(if is_empty {
                                    rgb(theme::SIG_LOW)
                                } else {
                                    rgb(theme::SIG_HIGH)
                                }),
                        )
                        .child(
                            div()
                                .font_family("Menlo")
                                .text_size(px(9.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child("SERIAL CRT"),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            div()
                                .font_family("Menlo")
                                .text_size(px(9.0))
                                .text_color(if is_empty {
                                    rgb(theme::TEXT_MUTED)
                                } else {
                                    rgb(theme::ACCENT_AMBER)
                                })
                                .child(format_crt_byte_count(byte_count)),
                        )
                        .child(
                            div()
                                .id("hw-crt-run")
                                .px(px(4.0))
                                .py(px(1.0))
                                .rounded(px(3.0))
                                .cursor(CursorStyle::Arrow)
                                .bg(rgb(theme::BG_SURFACE))
                                .border_1()
                                .border_color(rgb(theme::BORDER_DEFAULT))
                                .font_family("Menlo")
                                .text_size(px(9.0))
                                .text_color(rgb(theme::SIG_HIGH))
                                .hover(|s| s.bg(rgb(theme::BG_HOVER)))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.controller.run_cycles(64);
                                    cx.notify();
                                }))
                                .child("▶"),
                        ),
                ),
        )
        .child(
            div()
                .relative()
                .w_full()
                .min_h(px(66.0))
                .px_2()
                .py_1p5()
                .rounded(px(5.0))
                .overflow_hidden()
                .bg(rgb(CRT_BEZEL_BG))
                .border_1()
                .border_color(if is_empty {
                    rgb(theme::BORDER_SUBTLE)
                } else {
                    theme::rgba_hex(theme::SIG_HIGH, 0.42)
                })
                .child(scanlines)
                .child(text_col),
        )
}

// ---------------------------------------------------------------------------
// Public Entry Point
// ---------------------------------------------------------------------------

/// Render the contextual on-board hardware peripheral cluster when active for the current level.
pub fn render(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Option<AnyElement> {
    if !app.show_displays {
        return None;
    }

    let is_sandbox = app.controller.screen == AppScreen::Sandbox;
    let level_spec = app.controller.active_level();
    let has_multibit_output_port = level_spec.is_some_and(|l| {
        l.ports
            .iter()
            .any(|p| p.dir == PortDir::Output && p.width >= 4)
    });

    let active_mods = determine_active_modules(
        is_sandbox,
        app.controller.active_sandbox_idx,
        level_spec.map(|l| l.id.0.as_str()),
        level_spec.map(|l| l.tier),
        level_spec.map(|l| l.mode),
        has_multibit_output_port,
        app.controller.active_protocol_hint,
        app.controller.hardware_displays.seven_seg_value.is_some(),
        app.controller.hardware_displays.pixel_fb_dirty,
        !app.controller.hardware_displays.serial_crt.is_empty(),
    );

    if !active_mods.any() {
        return None;
    }

    let ui_state = window.use_keyed_state("bitlevel-hw-displays-ui", cx, |_, _| {
        HardwareDisplayUiState::default()
    });

    let seven_seg_val = app.controller.hardware_displays.seven_seg_value.unwrap_or(0);
    let pixel_fb = app.controller.hardware_displays.pixel_fb;
    let serial_crt = app.controller.hardware_displays.serial_crt.clone();
    let cursor_visible = app.pulse_phase < 0.55;

    let mut stack = theme::floating_tray()
        .id("hardware-displays-rack")
        .v_flex()
        .gap_2()
        .p_2()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap_3()
                .pb_1()
                .border_b_1()
                .border_color(rgb(theme::BORDER_SUBTLE))
                .child(
                    div()
                        .font_family("Menlo")
                        .text_size(px(9.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child("BENCH I/O"),
                )
                .child(
                    div()
                        .id("hw-displays-hide")
                        .px_1()
                        .rounded(px(3.0))
                        .cursor(CursorStyle::Arrow)
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .hover(|s| s.bg(rgb(theme::BG_HOVER)).text_color(rgb(theme::TEXT_PRIMARY)))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.show_displays = false;
                            cx.notify();
                        }))
                        .child("×"),
                ),
        );

    if active_mods.seven_seg {
        stack = stack.child(render_seven_seg_module(seven_seg_val));
    }

    if active_mods.pixel_screen {
        stack = stack.child(render_pixel_screen_module(pixel_fb, ui_state, cx));
    }

    if active_mods.serial_crt {
        stack = stack.child(render_serial_crt_module(&serial_crt, cursor_visible, cx));
    }

    Some(stack.into_any_element())
}

// ---------------------------------------------------------------------------
// Unit Tests (`use gpui_kit::*;` shadows `#[test]`, use full attribute path)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn seven_seg_bitmasks_cover_all_hex_digits_accurately() {
        let expected: [(u8, u8); 16] = [
            (0x0, 0b011_1111), // 0: a b c d e f
            (0x1, 0b000_0110), // 1: b c
            (0x2, 0b101_1011), // 2: a b d e g
            (0x3, 0b100_1111), // 3: a b c d g
            (0x4, 0b110_0110), // 4: b c f g
            (0x5, 0b110_1101), // 5: a c d f g
            (0x6, 0b111_1101), // 6: a c d e f g
            (0x7, 0b000_0111), // 7: a b c
            (0x8, 0b111_1111), // 8: all 7 segments
            (0x9, 0b110_1111), // 9: a b c d f g
            (0xA, 0b111_0111), // A: a b c e f g
            (0xB, 0b111_1100), // b: c d e f g
            (0xC, 0b011_1001), // C: a d e f
            (0xD, 0b101_1110), // d: b c d e g
            (0xE, 0b111_1001), // E: a d e f g
            (0xF, 0b111_0001), // F: a e f g
        ];
        for (nibble, mask) in expected {
            assert_eq!(
                seven_seg_bitmask(nibble),
                mask,
                "7-segment mask mismatch for hex digit 0x{nibble:X}"
            );
        }
        // Upper bits are masked safely
        assert_eq!(seven_seg_bitmask(0xFF), seven_seg_bitmask(0x0F));
    }

    #[::core::prelude::v1::test]
    fn progressive_disclosure_hides_on_early_levels_and_routes_by_tier() {
        // Level 1.01..1.05 stay completely clean (zero peripherals)
        for early in ["1.01", "1.02", "1.03", "1.04", "1.05"] {
            let mods = determine_active_modules(
                false,
                None,
                Some(early),
                Some(TierId::Tier1Logic),
                Some(LevelMode::Schematic),
                false,
                ProtocolKind::Uart,
                true,
                true,
                true,
            );
            assert!(
                !mods.any(),
                "Early level {early} must hide hardware peripherals"
            );
        }

        // Tier 1 Adder (e.g. 1.09) shows 7-seg only
        let adder = determine_active_modules(
            false,
            None,
            Some("1.09"),
            Some(TierId::Tier1Logic),
            Some(LevelMode::Schematic),
            true,
            ProtocolKind::Uart,
            false,
            false,
            false,
        );
        assert!(adder.seven_seg && !adder.pixel_screen && !adder.serial_crt);

        // Tier 5 Tiny-C shows Pixel Screen + Serial CRT
        let tiny_c = determine_active_modules(
            false,
            None,
            Some("5.03"),
            Some(TierId::Tier5AssemblyC),
            Some(LevelMode::TinyC),
            false,
            ProtocolKind::Uart,
            false,
            false,
            false,
        );
        assert!(tiny_c.pixel_screen && tiny_c.serial_crt);

        // Tier 6 UART shows CRT; Tier 6 SPI shows Pixel Screen
        let uart = determine_active_modules(
            false,
            None,
            Some("6.06"),
            Some(TierId::Tier6ProtocolAsic),
            Some(LevelMode::AsicProtocol),
            false,
            ProtocolKind::Uart,
            false,
            false,
            false,
        );
        assert!(uart.serial_crt && !uart.pixel_screen);

        let spi = determine_active_modules(
            false,
            None,
            Some("6.08"),
            Some(TierId::Tier6ProtocolAsic),
            Some(LevelMode::AsicProtocol),
            false,
            ProtocolKind::Spi,
            false,
            false,
            false,
        );
        assert!(spi.pixel_screen && !spi.serial_crt);
    }

    #[::core::prelude::v1::test]
    fn crt_display_wrapping_scrolling_and_byte_counts() {
        assert_eq!(format_crt_lines("", 26, 4), vec![""]);
        assert_eq!(
            format_crt_lines("AB\nHELLO", 26, 4),
            vec!["AB", "HELLO"]
        );
        // Wraps long lines and scrolls to latest max_rows
        assert_eq!(
            format_crt_lines("1234567890", 4, 2),
            vec!["5678", "90"]
        );
        // Strips CR and sanitizes non-printable control chars
        assert_eq!(format_crt_lines("HI\r\n\x07OK", 16, 4), vec!["HI", ".OK"]);

        assert_eq!(format_crt_byte_count(0), "0 B");
        assert_eq!(format_crt_byte_count(42), "42 B");
        assert_eq!(format_crt_byte_count(2048), "2.0 KB");
    }

    #[::core::prelude::v1::test]
    fn oled_demo_frames_render_visible_pixels() {
        let mut fb = [theme::BG_RECESSED; 256];
        for step in [0u8, 4, 8] {
            render_oled_demo_frame(&mut fb, step);
            let lit = fb.iter().filter(|&&c| c != theme::BG_RECESSED).count();
            assert!(lit > 0, "demo step {step} should illuminate OLED pixels");
        }
    }
}
