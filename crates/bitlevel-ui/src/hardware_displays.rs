//! Reusable Hardware Output Peripheral Painters and Modules ("Solder-Mask Flight Bench").
//!
//! Provides canvas painters (`paint_seven_seg_digit`, `paint_seven_seg_display`,
//! `paint_seven_seg_digits`, `paint_pixel_screen`, `paint_crt_console`, `paint_bar_meter`,
//! `paint_text_line`) and restyled bench modules for the machine bay (`contraptions.rs`).
//!
//! The legacy floating top-right board overlay is retired; [`render`] remains as a compiling
//! no-op returning `None`.

use crate::app::BitLevelApp;
use crate::controller::palette_color_4bit;
use crate::materials::{self, Elevation, LampState, PlateKind};
use crate::theme;
use bitlevel_core::{LevelMode, ProtocolKind, TierId};
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;

const SEG_UNLIT_HEX: u32 = 0x22262C;
const SEG_LIT_HEX: u32 = theme::AMBER;
const SEG_LIT_CORE_HEX: u32 = theme::LAMP_AMBER_TOP;
const BEZEL_GLASS_HEX: u32 = theme::STEEL_950;
const CRT_MAX_COLS: usize = 26;
const CRT_MAX_ROWS: usize = 4;

// ---------------------------------------------------------------------------
// Transient Demo Switcher State (for Interactive 16x16 OLED Preview)
// ---------------------------------------------------------------------------

#[derive(Default)]
struct HardwareDisplayUiState {
    demo_step: u8,
}

// ---------------------------------------------------------------------------
// Pure Hardware Decoding & CRT Formatting Helpers
// ---------------------------------------------------------------------------

/// Which physical output peripherals should appear for the active workbench context.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ActiveHardwareModules {
    pub seven_seg: bool,
    pub pixel_screen: bool,
    pub serial_crt: bool,
}

impl ActiveHardwareModules {
    /// Returns `true` when at least one hardware peripheral is active.
    pub const fn any(self) -> bool {
        self.seven_seg || self.pixel_screen || self.serial_crt
    }
}

/// Determine which hardware output peripherals apply for the active level and tier.
#[allow(clippy::too_many_arguments)]
pub fn determine_active_modules(
    is_sandbox: bool,
    sandbox_idx: Option<usize>,
    _level_id: Option<&str>,
    tier: Option<TierId>,
    level_mode: Option<LevelMode>,
    has_multibit_output_port: bool,
    protocol_hint: ProtocolKind,
    has_seven_seg_val: bool,
    pixel_fb_dirty: bool,
    has_crt_output: bool,
) -> ActiveHardwareModules {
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
        Some(TierId::Tier1Logic)
        | Some(TierId::Tier2Sequential)
        | Some(TierId::Tier3HdlBridge) => {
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
        Some(TierId::Tier7Machine32) => {
            mods.pixel_screen = true;
            mods.serial_crt = true;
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
pub const fn seven_seg_bitmask(nibble: u8) -> u8 {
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

/// Wrap raw serial CRT text into fixed-width lines, keeping the bottom `max_rows` visible.
pub fn format_crt_lines(raw: &str, max_cols: usize, max_rows: usize) -> Vec<String> {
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
pub fn format_crt_byte_count(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        format!("{:.1} KB", (bytes as f32) / 1024.0)
    }
}

/// Fill a 16x16 RGB framebuffer with a demo frame (Tower of Hanoi, sprite, or calibration bars).
pub fn render_oled_demo_frame(fb: &mut [u32; 256], step: u8) {
    fb.fill(theme::STEEL_900);
    let mode = (step / 4) % 3;
    let phase = (step % 4) as usize;

    let set_px = |buf: &mut [u32; 256], x: usize, y: usize, pal: u8| {
        if x < 16 && y < 16 {
            buf[y * 16 + x] = palette_color_4bit(pal);
        }
    };

    match mode {
        0 => {
            for x in 1..15 {
                set_px(fb, x, 14, 13);
            }
            for peg_x in [3usize, 8, 13] {
                for y in 4..14 {
                    set_px(fb, peg_x, y, 14);
                }
            }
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
            draw_disk(fb, d2_peg, 13, 2, 2);
            draw_disk(fb, d1_peg, if d1_peg == d2_peg { 11 } else { 13 }, 1, 1);
            let top_y = if d0_peg == d1_peg && d1_peg == d2_peg {
                9
            } else if d0_peg == d1_peg || d0_peg == d2_peg {
                11
            } else {
                13
            };
            draw_disk(fb, d0_peg, top_y, 0, 4);
        }
        1 => {
            let positions = [(3usize, 4usize), (9, 6), (11, 11), (5, 9)];
            let (cx, cy) = positions[phase];
            for &(x, y) in &[(0, 0), (15, 0), (0, 15), (15, 15)] {
                set_px(fb, x, y, 6);
            }
            let (px_prev, py_prev) = positions[(phase + 3) % 4];
            set_px(fb, px_prev, py_prev, 10);
            set_px(fb, cx, cy, 15);
            for &(dx, dy) in &[(-1isize, 0isize), (1, 0), (0, -1), (0, 1)] {
                let nx = (cx as isize + dx).clamp(0, 15) as usize;
                let ny = (cy as isize + dy).clamp(0, 15) as usize;
                set_px(fb, nx, ny, 1);
            }
        }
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
// Canvas Text & Bezel Primitives
// ---------------------------------------------------------------------------

/// Paint a single line of text on a canvas at `origin`, clamping size to at least `theme::T11`.
#[allow(clippy::too_many_arguments)]
pub fn paint_text_line(
    window: &mut Window,
    cx: &mut App,
    text: &str,
    origin: Point<Pixels>,
    font_family: &str,
    font_size: f32,
    weight: FontWeight,
    color: Rgba,
) {
    if text.is_empty() {
        return;
    }
    let clamped_size = font_size.max(theme::T11);
    let s: SharedString = text.to_string().into();
    let run = TextRun {
        len: s.len(),
        font: Font {
            family: font_family.to_string().into(),
            features: FontFeatures::default(),
            fallbacks: None,
            weight,
            style: FontStyle::Normal,
        },
        color: color.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window
        .text_system()
        .shape_line(s, px(clamped_size), &[run], None);
    let _ = line.paint(
        origin,
        px(clamped_size * 1.2),
        TextAlign::Left,
        None,
        window,
        cx,
    );
}

/// Paint a recessed steel instrument bezel with a dark inner glass well and 1px bottom specular rim.
fn paint_steel_bezel(window: &mut Window, bounds: Bounds<Pixels>, border_color: Rgba) {
    materials::paint_recessed_rect(window, bounds, 3.0);
    window.paint_quad(quad(
        bounds,
        px(3.0),
        rgb(BEZEL_GLASS_HEX),
        px(1.0),
        border_color,
        BorderStyle::Solid,
    ));

    let ox = bounds.origin.x.as_f32();
    let oy = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    // Inner top shadow lip and bottom rim reflection for recessed depth.
    if w > 4.0 && h > 4.0 {
        window.paint_quad(fill(
            Bounds::new(point(px(ox + 1.0), px(oy + 1.0)), size(px(w - 2.0), px(1.0))),
            theme::rgba_hex(theme::SHADOW_INK, 0.85),
        ));
        window.paint_quad(fill(
            Bounds::new(
                point(px(ox + 1.0), px(oy + h - 1.0)),
                size(px(w - 2.0), px(1.0)),
            ),
            theme::rgba_hex(theme::STEEL_RIM_HI, 0.25),
        ));
    }
}

// ---------------------------------------------------------------------------
// Vector 7-Segment LED Painters (`PathBuilder` Beveled Polygons)
// ---------------------------------------------------------------------------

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
        core.move_to(sx(x0 + tip + 1.0, y));
        core.line_to(sx(x1 - tip - 1.0, y));
        if let Ok(path) = core.build() {
            window.paint_path(path, theme::rgba_hex(SEG_LIT_CORE_HEX, 0.70));
        }
    }
}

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

/// Paint one beveled vector 7-segment hex digit (`a..g`) with a square decimal point indicator.
pub fn paint_seven_seg_digit(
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
    let slant = 0.095;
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

    // Square decimal point at bottom-right (no circular dot).
    let dp_half = (t * 0.46).max(1.8);
    let dp_side = dp_half * 2.0;
    let dp_cx = x_right + t * 1.15;
    let dp_cy = y_bot;
    if dp_lit {
        window.paint_quad(quad(
            Bounds::new(
                point(px(dp_cx - dp_half - 1.2), px(dp_cy - dp_half - 1.2)),
                size(px(dp_side + 2.4), px(dp_side + 2.4)),
            ),
            px(1.0),
            theme::rgba_hex(SEG_LIT_HEX, 0.28),
            px(0.0),
            transparent_black(),
            BorderStyle::Solid,
        ));
    }
    window.paint_quad(quad(
        Bounds::new(
            point(px(dp_cx - dp_half), px(dp_cy - dp_half)),
            size(px(dp_side), px(dp_side)),
        ),
        px(0.5),
        rgb(if dp_lit { SEG_LIT_HEX } else { SEG_UNLIT_HEX }),
        px(0.0),
        transparent_black(),
        BorderStyle::Solid,
    ));
}

/// Paint an arbitrary row of 7-segment hex digits inside a recessed beveled steel bezel.
pub fn paint_seven_seg_digits(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    digits: &[u8],
    dp_mask: u32,
) {
    paint_steel_bezel(window, bounds, rgb(theme::STEEL_500));
    if digits.is_empty() {
        return;
    }

    let ox = bounds.origin.x.as_f32();
    let oy = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    let count = digits.len() as f32;
    let pad_x = 10.0;
    let pad_y = 7.0;
    let digit_gap = 12.0;
    let digit_h = (h - pad_y * 2.0).max(18.0);
    let avail_w = (w - pad_x * 2.0 - digit_gap * (count - 1.0)).max(14.0 * count);
    let digit_w = (avail_w / count).clamp(14.0, 32.0);
    let total_w = digit_w * count + digit_gap * (count - 1.0);
    let start_x = ox + (w - total_w) * 0.5;

    for (idx, &nibble) in digits.iter().enumerate() {
        let dx = start_x + (idx as f32) * (digit_w + digit_gap);
        let dp_lit = idx < 32 && ((dp_mask >> idx) & 1) != 0;
        paint_seven_seg_digit(window, dx, oy + pad_y, digit_w, digit_h, nibble, dp_lit);
    }
}

/// Paint a 2-digit hexadecimal 7-segment readout (`00`..`FF`) inside a beveled steel bezel.
pub fn paint_seven_seg_display(window: &mut Window, bounds: Bounds<Pixels>, value: u8) {
    let digits = [(value >> 4) & 0x0F, value & 0x0F];
    let dp_mask = if value != 0 { 0b10 } else { 0 };
    paint_seven_seg_digits(window, bounds, &digits, dp_mask);
}

// ---------------------------------------------------------------------------
// 16x16 RGB Pixel Screen Painter
// ---------------------------------------------------------------------------

fn is_pixel_lit(color_hex: u32) -> bool {
    color_hex != theme::STEEL_900
        && color_hex != theme::STEEL_950
        && color_hex != theme::BG_RECESSED
        && color_hex != theme::BG_VOID
        && color_hex != 0
}

/// Paint a 16x16 RGB pixel framebuffer inside a recessed beveled steel OLED bezel.
pub fn paint_pixel_screen(window: &mut Window, bounds: Bounds<Pixels>, fb: &[u32; 256]) {
    paint_steel_bezel(window, bounds, rgb(theme::STEEL_500));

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
            let lit = is_pixel_lit(color_hex);

            let x = ox + (col_idx as f32) * cell_w + gap * 0.5;
            let y = oy + (row as f32) * cell_h + gap * 0.5;
            let pw = (cell_w - gap).max(1.0);
            let ph = (cell_h - gap).max(1.0);

            if lit {
                window.paint_quad(quad(
                    Bounds::new(
                        point(px(x - 0.8), px(y - 0.8)),
                        size(px(pw + 1.6), px(ph + 1.6)),
                    ),
                    px(1.5),
                    theme::rgba_hex(color_hex, 0.24),
                    px(0.0),
                    transparent_black(),
                    BorderStyle::Solid,
                ));
            }

            let fill_col = if lit {
                rgb(color_hex)
            } else {
                rgb(theme::STEEL_900)
            };
            window.paint_quad(quad(
                Bounds::new(point(px(x), px(y)), size(px(pw), px(ph))),
                px(1.0),
                fill_col,
                px(0.0),
                transparent_black(),
                BorderStyle::Solid,
            ));

            if lit && ph >= 4.0 {
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(x + 0.8), px(y + 0.6)),
                        size(px((pw - 1.6).max(1.0)), px(1.0)),
                    ),
                    theme::rgba_hex(0xFFFFFF, 0.20),
                ));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Phosphor Serial CRT Console Painter
// ---------------------------------------------------------------------------

/// Paint a recessed phosphor serial CRT console with scanlines, a rectangular lamp, and mono text.
pub fn paint_crt_console(
    window: &mut Window,
    cx: &mut App,
    bounds: Bounds<Pixels>,
    serial_crt: &str,
    cursor_visible: bool,
) {
    let is_empty = serial_crt.is_empty();
    let border_col = if is_empty {
        rgb(theme::STEEL_500)
    } else {
        theme::rgba_hex(theme::SIG_ONE, 0.50)
    };
    paint_steel_bezel(window, bounds, border_col);

    let ox = bounds.origin.x.as_f32();
    let oy = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();

    // Subtle CRT horizontal scanlines.
    let mut scan_y = oy + 2.0;
    while scan_y < oy + h - 1.0 {
        window.paint_quad(fill(
            Bounds::new(point(px(ox + 1.0), px(scan_y)), size(px((w - 2.0).max(0.0)), px(1.0))),
            theme::rgba_hex(theme::SHADOW_INK, 0.28),
        ));
        scan_y += 3.0;
    }

    // Rectangular RX status lamp at top-right inside the CRT bezel (no circular dot).
    let lamp_w = 10.0;
    let lamp_h = 5.0;
    let lamp_bounds = Bounds::new(
        point(px(ox + w - lamp_w - 6.0), px(oy + 5.0)),
        size(px(lamp_w), px(lamp_h)),
    );
    window.paint_quad(quad(
        lamp_bounds,
        px(1.0),
        rgb(if is_empty {
            theme::LAMP_OFF
        } else {
            theme::SIG_ONE
        }),
        px(1.0),
        rgb(theme::STEEL_500),
        BorderStyle::Solid,
    ));

    let pad_x = 8.0;
    let pad_y = 6.0;
    let line_h = 14.0;
    let max_cols = (((w - pad_x * 2.0) / 7.0).floor() as usize).clamp(8, CRT_MAX_COLS);
    let max_rows = (((h - pad_y * 2.0) / line_h).floor() as usize).clamp(1, CRT_MAX_ROWS);

    if is_empty {
        let ready = if cursor_visible { "READY ▌" } else { "READY" };
        paint_text_line(
            window,
            cx,
            ready,
            point(px(ox + pad_x), px(oy + pad_y)),
            theme::FONT_MONO,
            theme::T11,
            FontWeight::NORMAL,
            theme::rgba_hex(theme::SIG_ONE, 0.60),
        );
    } else {
        let lines = format_crt_lines(serial_crt, max_cols, max_rows);
        let last_idx = lines.len().saturating_sub(1);
        for (idx, line) in lines.iter().enumerate() {
            let rendered = if idx == last_idx && cursor_visible {
                format!("{line}█")
            } else {
                line.clone()
            };
            paint_text_line(
                window,
                cx,
                &rendered,
                point(px(ox + pad_x), px(oy + pad_y + (idx as f32) * line_h)),
                theme::FONT_MONO,
                theme::T11,
                FontWeight::NORMAL,
                rgb(theme::SIG_ONE),
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Rectangular Bar-Graph Segment Meter Painter
// ---------------------------------------------------------------------------

/// Paint a rectangular segment bar meter inside `bounds`.
///
/// Lit segments fill from the start edge: left-to-right when `vertical` is `false`, or
/// bottom-to-top when `vertical` is `true`.
pub fn paint_bar_meter(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    segments: usize,
    lit: usize,
    color: Rgba,
    vertical: bool,
) {
    paint_steel_bezel(window, bounds, rgb(theme::STEEL_500));
    if segments == 0 {
        return;
    }

    let lit_clamped = lit.min(segments);
    let pad = 3.0;
    let gap = 2.0;
    let ox = bounds.origin.x.as_f32() + pad;
    let oy = bounds.origin.y.as_f32() + pad;
    let inner_w = (bounds.size.width.as_f32() - pad * 2.0).max(2.0);
    let inner_h = (bounds.size.height.as_f32() - pad * 2.0).max(2.0);
    let total_gap = gap * (segments.saturating_sub(1) as f32);

    for idx in 0..segments {
        let is_lit = idx < lit_clamped;
        let seg_bounds = if vertical {
            let seg_h = ((inner_h - total_gap) / segments as f32).max(2.0);
            let y = oy + inner_h - ((idx + 1) as f32) * seg_h - (idx as f32) * gap;
            Bounds::new(point(px(ox), px(y)), size(px(inner_w), px(seg_h)))
        } else {
            let seg_w = ((inner_w - total_gap) / segments as f32).max(2.0);
            let x = ox + (idx as f32) * (seg_w + gap);
            Bounds::new(point(px(x), px(oy)), size(px(seg_w), px(inner_h)))
        };

        let seg_fill = if is_lit { color } else { rgb(theme::LAMP_OFF) };
        window.paint_quad(quad(
            seg_bounds,
            px(1.5),
            seg_fill,
            px(0.0),
            transparent_black(),
            BorderStyle::Solid,
        ));

        if is_lit && seg_bounds.size.height.as_f32() >= 4.0 {
            window.paint_quad(fill(
                Bounds::new(
                    point(
                        px(seg_bounds.origin.x.as_f32() + 1.0),
                        px(seg_bounds.origin.y.as_f32() + 1.0),
                    ),
                    size(px((seg_bounds.size.width.as_f32() - 2.0).max(1.0)), px(1.0)),
                ),
                theme::rgba_hex(0xFFFFFF, 0.24),
            ));
        }
    }
}

// ---------------------------------------------------------------------------
// Restyled Bench Peripheral Modules (for Machine Bay Embedding)
// ---------------------------------------------------------------------------

/// Render a restyled 7-segment hex display module for embedding inside the machine bay.
pub fn render_seven_seg_module(value: u8) -> Div {
    let display_canvas = canvas(
        |_, _, _| {},
        move |bounds, _, window, _cx| {
            paint_seven_seg_display(window, bounds, value);
        },
    )
    .w_full()
    .h(px(60.0));

    materials::panel(Elevation::Raised)
        .v_flex()
        .gap_1p5()
        .p_2()
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .child(materials::engraved("7-SEG HEX", theme::T11))
                .child(
                    div()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(theme::T11))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme::AMBER))
                        .child(format!("0x{value:02X} · {value}")),
                ),
        )
        .child(display_canvas)
}

/// Render a restyled 16x16 OLED pixel screen module with step and demo controls.
pub fn render_pixel_screen_module(
    fb: [u32; 256],
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let ui_state = window.use_keyed_state("bitlevel-hw-displays-ui", cx, |_, _| {
        HardwareDisplayUiState::default()
    });
    let lit_count = fb.iter().filter(|&&c| is_pixel_lit(c)).count();

    let oled_canvas = canvas(
        |_, _, _| {},
        move |bounds, _, window, _cx| {
            paint_pixel_screen(window, bounds, &fb);
        },
    )
    .w(px(164.0))
    .h(px(164.0));

    let ui_demo = ui_state;

    materials::panel(Elevation::Raised)
        .v_flex()
        .gap_1p5()
        .p_2()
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
                        .gap_1p5()
                        .child(materials::engraved("16x16 OLED", theme::T11))
                        .child(
                            div()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(theme::T11))
                                .text_color(if lit_count > 0 {
                                    rgb(theme::SIG_ONE)
                                } else {
                                    rgb(theme::INK_3)
                                })
                                .child(format!("{lit_count}px")),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_1()
                        .child(
                            materials::plate_button("hw-oled-step", "STEP", PlateKind::Secondary, false)
                                .h(px(22.0))
                                .px_1p5()
                                .text_size(px(theme::T11))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.controller.run_cycles(32);
                                    cx.notify();
                                })),
                        )
                        .child(
                            materials::plate_button("hw-oled-demo", "DEMO", PlateKind::Ghost, false)
                                .h(px(22.0))
                                .px_1p5()
                                .text_size(px(theme::T11))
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
                                })),
                        ),
                ),
        )
        .child(div().h_flex().justify_center().child(oled_canvas))
}

/// Render a restyled serial CRT terminal module with a rectangular status lamp and run plate.
pub fn render_serial_crt_module(
    serial_crt: &str,
    cursor_visible: bool,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let byte_count = serial_crt.len();
    let is_empty = serial_crt.is_empty();
    let crt_text = serial_crt.to_string();

    let crt_canvas = canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            paint_crt_console(window, cx, bounds, &crt_text, cursor_visible);
        },
    )
    .w_full()
    .h(px(74.0));

    let lamp_state = if is_empty {
        LampState::Off
    } else {
        LampState::Green
    };

    materials::panel(Elevation::Raised)
        .v_flex()
        .gap_1p5()
        .p_2()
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
                        .gap_1p5()
                        .child(materials::annunciator("RX", lamp_state, 26.0, 16.0))
                        .child(materials::engraved("SERIAL CRT", theme::T11)),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(theme::T11))
                                .text_color(if is_empty {
                                    rgb(theme::INK_3)
                                } else {
                                    rgb(theme::AMBER)
                                })
                                .child(format_crt_byte_count(byte_count)),
                        )
                        .child(
                            materials::plate_button("hw-crt-run", "RUN", PlateKind::Secondary, false)
                                .h(px(22.0))
                                .px_1p5()
                                .text_size(px(theme::T11))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.controller.run_cycles(64);
                                    cx.notify();
                                })),
                        ),
                ),
        )
        .child(crt_canvas)
}

// ---------------------------------------------------------------------------
// Retired Floating Overlay Mount (No-op)
// ---------------------------------------------------------------------------

/// Legacy floating top-right mount point, retired in Phase 6 (displays live in the machine bay).
pub fn render(
    _app: &mut BitLevelApp,
    _window: &mut Window,
    _cx: &mut Context<BitLevelApp>,
) -> Option<AnyElement> {
    None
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
        assert_eq!(seven_seg_bitmask(0xFF), seven_seg_bitmask(0x0F));
    }

    #[::core::prelude::v1::test]
    fn tier_routing_activates_peripherals_without_hiding_early_levels() {
        // Early levels no longer suppress active peripherals.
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
                false,
                false,
            );
            assert!(
                mods.seven_seg,
                "Early level {early} should not hide active peripheral state"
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
        assert_eq!(
            format_crt_lines("1234567890", 4, 2),
            vec!["5678", "90"]
        );
        assert_eq!(format_crt_lines("HI\r\n\x07OK", 16, 4), vec!["HI", ".OK"]);

        assert_eq!(format_crt_byte_count(0), "0 B");
        assert_eq!(format_crt_byte_count(42), "42 B");
        assert_eq!(format_crt_byte_count(2048), "2.0 KB");
    }

    #[::core::prelude::v1::test]
    fn oled_demo_frames_render_visible_pixels() {
        let mut fb = [theme::STEEL_900; 256];
        for step in [0u8, 4, 8] {
            render_oled_demo_frame(&mut fb, step);
            let lit = fb.iter().filter(|&&c| is_pixel_lit(c)).count();
            assert!(lit > 0, "demo step {step} should illuminate OLED pixels");
        }
    }
}
