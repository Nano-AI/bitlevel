//! Campaign map pop-out (`Esc` or backdrop click closes).
//!
//! One tier at a time, drawn as a game progression path: the core missions snake across two
//! rows as medallions (done = medal disc + check, current = amber ring, available = bright,
//! locked = dim + lock), the cleared path is lit green, the next mission carries a "Next" tag,
//! and optional side missions sit small in a lane under the mission that opens them.
//! Click a medallion to preview it in the footer; double-click or `Start` to play it.

use crate::app::{BitLevelApp, FullscreenTarget};
use crate::theme::{self, FocusRing as _};
use bitlevel_core::{LevelId, LevelTrack, Medal, PlayMode, TierId};
use bitlevel_curriculum::{mission_for, LevelSpec};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{FocusTrapElement as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

/// System UI sans for map labels (DESIGN.md: body text in the default UI sans).
const UI_FONT: &str = ".SystemUIFont";
/// Core mission medallion radius.
const CORE_R: f32 = 15.0;
/// Optional (side / skip-test) medallion radius.
const SIDE_R: f32 = 10.0;
/// Widest a mission name may run on one line before it wraps to two.
const LABEL_MAX_W: f32 = 124.0;
/// Horizontal hit half-width around a medallion (covers its label).
const HIT_HALF_W: f32 = 62.0;
/// Minimum spacing between optional-lane medallions.
const SIDE_GAP: f32 = 140.0;
const MARGIN_X: f32 = 76.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Btn {
    Primary,
    Ghost,
}

/// Flat button per DESIGN.md rule 8: fill only, no border, shadow or gradient.
fn flat_btn(id: impl Into<ElementId>, label: impl Into<SharedString>, kind: Btn, on: bool) -> Stateful<Div> {
    let (bg, hover, press, fg) = match kind {
        Btn::Primary => (theme::AMBER, theme::LAMP_AMBER_TOP, theme::LAMP_AMBER_BOT, theme::STEEL_950),
        Btn::Ghost => (
            if on { theme::STEEL_600 } else { theme::STEEL_800 },
            theme::STEEL_600,
            theme::STEEL_700,
            theme::INK_2,
        ),
    };
    div()
        .id(id)
        .h_flex()
        .justify_center()
        .flex_shrink_0()
        .whitespace_nowrap()
        .h(px(30.0))
        .px_2p5()
        .rounded(px(4.0))
        .cursor_pointer()
        .bg(rgb(bg))
        .text_size(px(theme::T13))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(fg))
        .hover(move |s| s.bg(rgb(hover)))
        .active(move |s| s.bg(rgb(press)))
        .map(|el| match kind {
            Btn::Primary => el.focus_ring_on_fill(),
            Btn::Ghost => el.focus_ring(),
        })
        .child(label.into())
}

// ---------------------------------------------------------------------------
// Transient per-window map state
// ---------------------------------------------------------------------------

struct MapUiState {
    hovered_level: Option<LevelId>,
    selected_level: Option<LevelId>,
    menu_open: bool,
    canvas_bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl Default for MapUiState {
    fn default() -> Self {
        Self {
            hovered_level: None,
            selected_level: None,
            menu_open: false,
            canvas_bounds: Rc::new(Cell::new(Bounds::new(
                point(px(0.0), px(0.0)),
                size(px(1000.0), px(460.0)),
            ))),
        }
    }
}

// ---------------------------------------------------------------------------
// Pure deterministic single-tier layout (unit tested)
// ---------------------------------------------------------------------------

/// Positioned mission medallion inside the single-tier map (canvas-local coordinates).
#[derive(Debug, Clone)]
pub(crate) struct ConstellationNode {
    pub id: LevelId,
    /// Player-facing mission name in title case ("Cargo Hatch").
    pub name: String,
    /// One-line goal for the footer.
    pub summary: String,
    pub track: LevelTrack,
    pub xp_reward: u32,
    pub prerequisites: Vec<LevelId>,
    pub center: (f32, f32),
    pub unlocked: bool,
    pub cleared: bool,
    pub verilog_replay: bool,
    pub is_active: bool,
    /// First unlocked, uncleared core mission in this tier: the one the map points at.
    pub is_next: bool,
    pub best_medal: Option<Medal>,
}

impl ConstellationNode {
    fn is_optional(&self) -> bool {
        self.track != LevelTrack::CoreSpine
    }

    fn radius(&self) -> f32 {
        if self.is_optional() {
            SIDE_R
        } else {
            CORE_R
        }
    }
}

/// Deterministic, non-overlapping layout for one campaign tier inside `(width, height)`.
///
/// - `CoreSpine` missions snake across two rows (left→right at 22%, right→left at 54%).
/// - `SideQuest` / `StretchBoss` / `PlacementTrial` sit in an optional lane at 84%, each under
///   the mission that opens it (skip tests at the far right), spread so labels never collide.
pub(crate) fn layout_tier_constellation(
    tier_levels: &[&LevelSpec],
    width: f32,
    height: f32,
    is_unlocked: impl Fn(&LevelId) -> bool,
    is_cleared: impl Fn(&LevelId) -> bool,
    active_id: &LevelId,
    best_medal_for: impl Fn(&LevelId) -> Option<Medal>,
) -> Vec<ConstellationNode> {
    let w = width.max(480.0);
    let h = height.max(320.0);

    let (core, optional): (Vec<&LevelSpec>, Vec<&LevelSpec>) = tier_levels
        .iter()
        .copied()
        .partition(|l| l.track == LevelTrack::CoreSpine);

    let mut out: Vec<ConstellationNode> = Vec::with_capacity(tier_levels.len());
    let usable_w = (w - MARGIN_X * 2.0).max(200.0);

    let split = core.len().div_ceil(2).max(1);
    let (top_row, bot_row) = core.split_at(split.min(core.len()));

    // Optional missions hang in a lane next to the row of the mission that opens them:
    // above the top row, or below the bottom row (skip tests always below, far right).
    let opens_from_top = |lvl: &LevelSpec| {
        lvl.track != LevelTrack::PlacementTrial
            && !bot_row.is_empty()
            && lvl.prerequisites.iter().any(|p| top_row.iter().any(|t| t.id == *p))
    };
    let (upper, lower): (Vec<&LevelSpec>, Vec<&LevelSpec>) =
        optional.iter().copied().partition(|l| opens_from_top(l));

    let (upper_y, top_y, bot_y, lower_y) = match (upper.is_empty(), lower.is_empty()) {
        _ if bot_row.is_empty() => (h * 0.12, h * 0.34, h * 0.34, h * 0.74),
        (false, _) => (h * 0.12, h * 0.36, h * 0.62, h * 0.87),
        (true, false) => (h * 0.12, h * 0.22, h * 0.54, h * 0.84),
        (true, true) => (h * 0.12, h * 0.28, h * 0.64, h * 0.84),
    };
    // Both rows share one column grid so the serpentine turn lines up vertically.
    let cols = top_row.len().max(bot_row.len()).max(1);
    let col_x = |i: usize| {
        if cols <= 1 {
            w * 0.5
        } else {
            MARGIN_X + usable_w * (i as f32 / (cols - 1) as f32)
        }
    };

    let mk = |lvl: &LevelSpec, center: (f32, f32)| {
        let cleared = is_cleared(&lvl.id);
        let brief = mission_for(&lvl.id);
        ConstellationNode {
            id: lvl.id.clone(),
            name: title_case(
                &brief
                    .as_ref()
                    .map(|m| m.codename.clone())
                    .unwrap_or_else(|| lvl.title.clone()),
            ),
            summary: brief
                .map(|m| m.goal)
                .unwrap_or_else(|| lvl.summary.clone()),
            track: lvl.track,
            xp_reward: lvl.xp_reward,
            prerequisites: lvl.prerequisites.clone(),
            center,
            unlocked: is_unlocked(&lvl.id),
            cleared,
            verilog_replay: lvl.tier == TierId::Tier1Logic && cleared,
            is_active: lvl.id == *active_id,
            is_next: false,
            best_medal: if cleared { best_medal_for(&lvl.id) } else { None },
        }
    };

    for (i, lvl) in top_row.iter().enumerate() {
        out.push(mk(lvl, (col_x(i), top_y)));
    }
    for (i, lvl) in bot_row.iter().enumerate() {
        out.push(mk(lvl, (col_x(cols - 1 - i), bot_y)));
    }

    if let Some(next) = out.iter_mut().find(|n| n.unlocked && !n.cleared) {
        next.is_next = true;
    }

    for (lane, lane_y) in [(upper, upper_y), (lower, lower_y)] {
        let placed = spread_lane(&lane, &out, w);
        for (lvl, x) in placed {
            out.push(mk(lvl, (x, lane_y)));
        }
    }

    out
}

/// Place one optional lane: each mission under/over its opener, skip tests at the far right,
/// then pushed apart so labels never touch and pulled back inside the right margin.
fn spread_lane<'a>(lane: &[&'a LevelSpec], placed: &[ConstellationNode], w: f32) -> Vec<(&'a LevelSpec, f32)> {
    let right = w - MARGIN_X;
    let mut wanted: Vec<(&LevelSpec, f32)> = lane
        .iter()
        .map(|lvl| {
            let xs: Vec<f32> = lvl
                .prerequisites
                .iter()
                .filter_map(|p| placed.iter().find(|n| n.id == *p).map(|n| n.center.0))
                .collect();
            let x = if lvl.track == LevelTrack::PlacementTrial || xs.is_empty() {
                right
            } else {
                xs.iter().sum::<f32>() / xs.len() as f32
            };
            (*lvl, x)
        })
        .collect();
    wanted.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut prev: Option<f32> = None;
    for (_, x) in &mut wanted {
        *x = x.max(prev.map_or(MARGIN_X, |p| p + SIDE_GAP));
        prev = Some(*x);
    }
    let mut next: Option<f32> = None;
    for (_, x) in wanted.iter_mut().rev() {
        *x = x.min(next.map_or(right, |n| n - SIDE_GAP));
        next = Some(*x);
    }
    wanted
}

/// "DOCKING LATCH" → "Docking Latch", keeping hardware acronyms ("UART", "BitPIO") intact.
fn title_case(raw: &str) -> String {
    const ACRONYMS: &[&str] = &[
        "ALU", "ASIC", "CAN", "CPU", "CRC", "DSP", "FIFO", "GPIO", "I2C", "IRQ", "JTAG", "LED",
        "MMIO", "PHY", "PS2", "PWM", "RAM", "ROM", "SPI", "SRAM", "UART", "USB", "VGA",
    ];
    raw.split_whitespace()
        .map(|word| {
            if word.eq_ignore_ascii_case("BITPIO") {
                "BitPIO".to_string()
            } else if ACRONYMS.iter().any(|a| a.eq_ignore_ascii_case(word))
                || word.chars().any(|c| c.is_ascii_digit())
            {
                word.to_ascii_uppercase()
            } else {
                let lower = word.to_lowercase();
                let mut chars = lower.chars();
                chars
                    .next()
                    .map(|first| first.to_uppercase().chain(chars).collect())
                    .unwrap_or_default()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn hit_test_constellation_node(
    nodes: &[ConstellationNode],
    local_x: f32,
    local_y: f32,
) -> Option<LevelId> {
    nodes
        .iter()
        .rev()
        .find(|n| {
            let r = n.radius();
            (local_x - n.center.0).abs() <= HIT_HALF_W
                && local_y >= n.center.1 - r - 4.0
                && local_y <= n.center.1 + r + 40.0
        })
        .map(|n| n.id.clone())
}

// ---------------------------------------------------------------------------
// Painting
// ---------------------------------------------------------------------------

struct MapPaintSnapshot {
    nodes: Vec<ConstellationNode>,
    hovered: Option<LevelId>,
    selected: Option<LevelId>,
}

fn circle(window: &mut Window, c: Point<Pixels>, r: f32, bg: Rgba, border_w: f32, border: Rgba) {
    window.paint_quad(quad(
        Bounds::new(point(c.x - px(r), c.y - px(r)), size(px(r * 2.0), px(r * 2.0))),
        px(r),
        bg,
        px(border_w),
        border,
        BorderStyle::Solid,
    ));
}

fn paint_path(window: &mut Window, pb: PathBuilder, color: Rgba) {
    if let Ok(path) = pb.build() {
        window.paint_path(path, color);
    }
}

fn glyph_check(window: &mut Window, x: f32, y: f32, color: Rgba) {
    let mut pb = PathBuilder::stroke(px(2.2));
    pb.move_to(point(px(x - 5.0), px(y + 0.2)));
    pb.line_to(point(px(x - 1.6), px(y + 3.6)));
    pb.line_to(point(px(x + 5.0), px(y - 3.6)));
    paint_path(window, pb, color);
}

fn glyph_lock(window: &mut Window, x: f32, y: f32, color: Rgba) {
    window.paint_quad(quad(
        Bounds::new(point(px(x - 4.5), px(y - 1.0)), size(px(9.0), px(7.0))),
        px(1.5),
        color,
        px(0.0),
        transparent_black(),
        BorderStyle::Solid,
    ));
    let mut pb = PathBuilder::stroke(px(1.5));
    pb.move_to(point(px(x - 2.8), px(y - 0.5)));
    pb.line_to(point(px(x - 2.8), px(y - 3.0)));
    pb.curve_to(point(px(x + 2.8), px(y - 3.0)), point(px(x), px(y - 7.0)));
    pb.line_to(point(px(x + 2.8), px(y - 0.5)));
    paint_path(window, pb, color);
}

fn glyph_play(window: &mut Window, x: f32, y: f32, s: f32, color: Rgba) {
    let mut pb = PathBuilder::fill();
    pb.add_polygon(
        &[
            point(px(x - s * 0.55), px(y - s * 0.75)),
            point(px(x + s * 0.85), px(y)),
            point(px(x - s * 0.55), px(y + s * 0.75)),
        ],
        true,
    );
    paint_path(window, pb, color);
}

fn glyph_skip(window: &mut Window, x: f32, y: f32, color: Rgba) {
    glyph_play(window, x - 2.6, y, 4.0, color);
    glyph_play(window, x + 2.6, y, 4.0, color);
}

fn medal_hex(medal: Medal) -> u32 {
    match medal {
        Medal::Cleared => theme::MEDAL_BRONZE,
        Medal::EfficiencyStar => theme::MEDAL_SILVER,
        Medal::SpeedStar => theme::MEDAL_GOLD,
        Medal::ArchitectCrown => theme::MEDAL_SILICON,
    }
}

fn medal_name(medal: Medal) -> &'static str {
    match medal {
        Medal::Cleared => "Bronze",
        Medal::EfficiencyStar => "Silver",
        Medal::SpeedStar => "Gold",
        Medal::ArchitectCrown => "Crown",
    }
}

fn paint_constellation(
    bounds: Bounds<Pixels>,
    snap: &MapPaintSnapshot,
    window: &mut Window,
    cx: &mut App,
) {
    let ox = bounds.origin.x.as_f32();
    let oy = bounds.origin.y.as_f32();
    let bw = bounds.size.width.as_f32();
    let at = |n: &ConstellationNode| point(px(ox + n.center.0), px(oy + n.center.1));

    window.paint_quad(fill(bounds, rgb(theme::MASK_DEEP)));

    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        let by_id: HashMap<&str, &ConstellationNode> =
            snap.nodes.iter().map(|n| (n.id.0.as_str(), n)).collect();

        // Lane caption, only where the lane's first medallion leaves room for it.
        let mut captioned: Vec<f32> = Vec::new();
        for n in snap.nodes.iter().filter(|n| n.is_optional()) {
            let lane_min = snap
                .nodes
                .iter()
                .filter(|m| m.is_optional() && m.center.1 == n.center.1)
                .map(|m| m.center.0)
                .fold(f32::MAX, f32::min);
            if lane_min > 160.0 && !captioned.contains(&n.center.1) {
                captioned.push(n.center.1);
                paint_text(
                    window,
                    cx,
                    "Optional",
                    point(px(ox + 20.0), px(oy + n.center.1 - 8.0)),
                    UI_FONT,
                    theme::T11,
                    FontWeight::MEDIUM,
                    rgb(theme::INK_3),
                );
            }
        }

        // Traces: dim first, then lit on top so the taken path reads continuous.
        for pass in 0..2 {
            for node in &snap.nodes {
                for prereq in &node.prerequisites {
                    let Some(src) = by_id.get(prereq.0.as_str()) else {
                        continue;
                    };
                    let lit = src.cleared && node.cleared;
                    if (pass == 1) != lit {
                        continue;
                    }
                    let frontier = src.cleared && node.unlocked && !node.cleared;
                    let p0 = at(src);
                    let p1 = at(node);

                    if node.is_optional() {
                        // Short dotted drop from the opener's label to the optional medallion.
                        // Orthogonal dotted branch: siblings share one bus, nothing fans out.
                        let mut pb = PathBuilder::stroke(px(1.2)).dash_array(&[px(2.0), px(4.0)]);
                        if p1.y < p0.y {
                            // Lane above: caption bottom → bus → opener top.
                            let bus = p1.y + px(SIDE_R + 46.0);
                            pb.move_to(point(p1.x, p1.y + px(SIDE_R + 38.0)));
                            pb.line_to(point(p1.x, bus));
                            pb.line_to(point(p0.x, bus));
                            pb.line_to(point(p0.x, p0.y - px(src.radius() + 6.0)));
                        } else {
                            // Lane below: opener caption → bus → optional top.
                            let bus = p1.y - px(SIDE_R + 14.0);
                            pb.move_to(point(p0.x, p0.y + px(src.radius() + 44.0)));
                            pb.line_to(point(p0.x, bus));
                            pb.line_to(point(p1.x, bus));
                            pb.line_to(point(p1.x, p1.y - px(SIDE_R + 3.0)));
                        }
                        let col = if lit { theme::SIG_ONE } else { theme::STEEL_RIM_HI };
                        paint_path(window, pb, theme::rgba_hex(col, 0.55));
                        continue;
                    }

                    let (col, width) = if lit {
                        (rgb(theme::SIG_ONE), 3.0)
                    } else if frontier {
                        (theme::rgba_hex(theme::AMBER, 0.85), 2.0)
                    } else {
                        (rgb(theme::STEEL_500), 2.0)
                    };
                    let mut pb = PathBuilder::stroke(px(width));
                    pb.move_to(p0);
                    if (p0.y - p1.y).abs() < px(2.0) {
                        pb.line_to(p1);
                    } else {
                        // Serpentine turn bulges outward past the row end.
                        let dir = if p0.x.as_f32() > ox + bw * 0.5 { 1.0 } else { -1.0 };
                        let bulge = px(dir * 56.0);
                        pb.cubic_bezier_to(
                            p1,
                            point(p0.x + bulge, p0.y),
                            point(p1.x + bulge, p1.y),
                        );
                    }
                    paint_path(window, pb, col);
                }
            }
        }

        // Medallions + labels.
        for node in &snap.nodes {
            let c = at(node);
            let (x, y) = (c.x.as_f32(), c.y.as_f32());
            let r = node.radius();
            let hovered = snap.hovered.as_ref() == Some(&node.id);
            let selected = snap.selected.as_ref() == Some(&node.id);
            let is_trial = node.track == LevelTrack::PlacementTrial;

            // Focus rings: current = amber, selected/hovered = light steel.
            // Rings carry meaning only: amber = current mission, light = selected.
            if node.is_active {
                circle(window, c, r + 5.0, transparent_black().into(), 2.0, rgb(theme::AMBER));
            } else if selected {
                circle(window, c, r + 5.0, transparent_black().into(), 1.5, rgb(theme::INK_3));
            }

            if node.cleared {
                let medal = node.best_medal.map_or(theme::SIG_ONE, medal_hex);
                circle(window, c, r, rgb(medal), 0.0, transparent_black().into());
                glyph_check(window, x, y, rgb(theme::STEEL_950));
            } else if !node.unlocked {
                let bg = if hovered { theme::STEEL_600 } else { theme::STEEL_700 };
                circle(window, c, r, rgb(bg), 0.0, transparent_black().into());
                glyph_lock(window, x, y, rgb(theme::INK_3));
            } else if node.is_active {
                circle(window, c, r, rgb(theme::AMBER), 0.0, transparent_black().into());
                glyph_play(window, x + 0.5, y, if node.is_optional() { 4.0 } else { 6.0 }, rgb(theme::STEEL_950));
            } else {
                let bg = if hovered { theme::INK_3 } else { theme::STEEL_RIM_HI };
                circle(window, c, r, rgb(bg), 0.0, transparent_black().into());
                if is_trial {
                    glyph_skip(window, x, y, rgb(theme::INK));
                } else {
                    glyph_play(window, x + 0.5, y, if node.is_optional() { 4.0 } else { 5.5 }, rgb(theme::INK));
                }
            }

            // "Next" tag above the mission the map points at.
            if node.is_next {
                let (tw, th) = (40.0, 18.0);
                let tag = Bounds::new(
                    point(px(x - tw * 0.5), px(y - r - 9.0 - th)),
                    size(px(tw), px(th)),
                );
                window.paint_quad(quad(
                    tag,
                    px(4.0),
                    rgb(theme::AMBER),
                    px(0.0),
                    transparent_black(),
                    BorderStyle::Solid,
                ));
                paint_centered(
                    window,
                    cx,
                    "Next",
                    point(px(x), px(y - r - 9.0 - th * 0.5)),
                    UI_FONT,
                    theme::T11,
                    FontWeight::BOLD,
                    rgb(theme::STEEL_950),
                );
            }

            // Name (wraps to two lines if long), then id / caption underneath.
            let (name_size, name_col) = if node.is_optional() {
                (12.0, if node.unlocked { rgb(theme::INK_2) } else { rgb(theme::INK_3) })
            } else {
                (theme::T13, if node.unlocked || node.cleared { rgb(theme::INK) } else { rgb(theme::INK_3) })
            };
            let weight = if node.is_active || node.is_next {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            };
            let lines = wrap_label(window, &node.name, name_size, weight);
            let mut ly = y + r + 13.0;
            for line in &lines {
                paint_centered(window, cx, line, point(px(x), px(ly)), UI_FONT, name_size, weight, name_col);
                ly += name_size + 3.0;
            }
            let caption = if is_trial {
                "Skip test".to_string()
            } else {
                node.id.0.clone()
            };
            paint_centered(
                window,
                cx,
                &caption,
                point(px(x), px(ly + 1.0)),
                if is_trial { UI_FONT } else { theme::FONT_MONO },
                theme::T11,
                FontWeight::NORMAL,
                rgb(theme::INK_3),
            );
        }
    });
}

fn font(family: &str, weight: FontWeight) -> Font {
    Font {
        family: family.to_string().into(),
        features: FontFeatures::default(),
        fallbacks: None,
        weight,
        style: FontStyle::Normal,
    }
}

fn shape(window: &mut Window, text: &str, family: &str, size_px: f32, weight: FontWeight, color: Rgba) -> ShapedLine {
    let s: SharedString = text.to_string().into();
    let run = TextRun {
        len: s.len(),
        font: font(family, weight),
        color: color.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window.text_system().shape_line(s, px(size_px), &[run], None)
}

/// Split a name into at most two lines so each fits [`LABEL_MAX_W`].
fn wrap_label(window: &mut Window, text: &str, size_px: f32, weight: FontWeight) -> Vec<String> {
    let width = |w: &mut Window, s: &str| shape(w, s, UI_FONT, size_px, weight, rgb(theme::INK)).width.as_f32();
    if width(window, text) <= LABEL_MAX_W || !text.contains(' ') {
        return vec![text.to_string()];
    }
    // Break at the space that best balances the two lines.
    let mid = text.len() / 2;
    let split = text
        .match_indices(' ')
        .map(|(i, _)| i)
        .min_by_key(|i| i.abs_diff(mid))
        .unwrap_or(mid);
    vec![text[..split].to_string(), text[split + 1..].to_string()]
}

#[allow(clippy::too_many_arguments)]
fn paint_text(
    window: &mut Window,
    cx: &mut App,
    text: &str,
    origin: Point<Pixels>,
    family: &str,
    font_size: f32,
    weight: FontWeight,
    color: Rgba,
) {
    let size_px = font_size.max(theme::T11);
    let line = shape(window, text, family, size_px, weight, color);
    let _ = line.paint(origin, px(size_px * 1.2), TextAlign::Left, None, window, cx);
}

#[allow(clippy::too_many_arguments)]
fn paint_centered(
    window: &mut Window,
    cx: &mut App,
    text: &str,
    center: Point<Pixels>,
    family: &str,
    font_size: f32,
    weight: FontWeight,
    color: Rgba,
) {
    let size_px = font_size.max(theme::T11);
    let line = shape(window, text, family, size_px, weight, color);
    let origin = point(
        center.x - line.width * 0.5,
        px(center.y.as_f32() - size_px * 0.6),
    );
    let _ = line.paint(origin, px(size_px * 1.2), TextAlign::Left, None, window, cx);
}

// ---------------------------------------------------------------------------
// Public entry point
// ---------------------------------------------------------------------------

/// Render the pop-out single-tier campaign map modal.
pub fn render(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let ui_state = window.use_keyed_state("bitlevel-constellation-map", cx, |_, _| {
        MapUiState::default()
    });

    let active_tier = app
        .selected_tier_filter
        .or_else(|| app.controller.active_level().map(|l| l.tier))
        .unwrap_or(TierId::Tier1Logic);
    let free_explore = app.controller.save_bundle.progress.play_mode == PlayMode::Sandbox;
    let summary = app.controller.campaign_summary();

    let verilog_studio_idx = app.controller.sandbox_presets.iter().position(|p| {
        p.id.contains("verilog_studio") || p.title.to_ascii_lowercase().contains("verilog studio")
    });

    let (bounds_cell, hovered_level, selected_level, menu_open) = {
        let st = ui_state.read(cx);
        (
            st.canvas_bounds.clone(),
            st.hovered_level.clone(),
            st.selected_level.clone(),
            st.menu_open,
        )
    };
    let cur_bounds = bounds_cell.get();

    let tier_levels: Vec<&LevelSpec> = app
        .controller
        .catalog
        .iter()
        .filter(|l| l.tier == active_tier)
        .collect();

    let completions = &app.controller.save_bundle.progress.completions;
    let nodes = layout_tier_constellation(
        &tier_levels,
        cur_bounds.size.width.as_f32(),
        cur_bounds.size.height.as_f32(),
        |id| app.controller.is_level_unlocked(id),
        |id| completions.get(id).is_some_and(|c| c.cleared),
        &app.controller.active_level_id,
        |id| completions.get(id).and_then(|c| c.medals.iter().max().copied()),
    );

    // Footer shows the clicked mission, else the next one, else the current one.
    let preview_node = selected_level
        .as_ref()
        .and_then(|sid| nodes.iter().find(|n| n.id == *sid))
        .or_else(|| nodes.iter().find(|n| n.is_next))
        .or_else(|| nodes.iter().find(|n| n.is_active))
        .or_else(|| nodes.first())
        .cloned();

    let snapshot = MapPaintSnapshot {
        nodes: nodes.clone(),
        hovered: hovered_level.clone(),
        selected: preview_node.as_ref().map(|n| n.id.clone()),
    };

    // ---- Header: tier tabs + quiet actions --------------------------------
    let tier_tabs = div()
        .h_flex()
        .gap_1()
        .children(TierId::ALL.into_iter().map(|tier| {
            let is_sel = tier == active_tier;
            let (cleared, total) = summary
                .tiers
                .iter()
                .find(|t| t.tier == tier)
                .map(|m| (m.cleared_levels, m.total_levels))
                .unwrap_or((0, 0));
            let frac = if total == 0 { 0.0 } else { cleared as f32 / total as f32 };
            let tip: SharedString = format!("{cleared} of {total} missions cleared").into();
            div()
                .id(SharedString::from(format!("map-tier-tab-{}", tier as u8)))
                .v_flex()
                .gap(px(6.0))
                .px_3()
                .pt(px(7.0))
                .pb(px(7.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .when(is_sel, |d| d.bg(rgb(theme::STEEL_700)))
                .hover(|d| d.bg(rgb(theme::STEEL_600)))
                .focus_ring()
                .child(
                    div()
                        .text_size(px(theme::T13))
                        .font_weight(if is_sel { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                        .text_color(if is_sel { rgb(theme::INK) } else { rgb(theme::INK_2) })
                        .child(tier_label(tier)),
                )
                .child(
                    div()
                        .w(px(52.0))
                        .h(px(3.0))
                        .rounded(px(2.0))
                        .bg(rgb(theme::STEEL_500))
                        .child(div().h_full().w(relative(frac)).rounded(px(2.0)).bg(rgb(theme::SIG_ONE))),
                )
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.selected_tier_filter = Some(tier);
                    cx.notify();
                }))
        }));

    let ui_menu = ui_state.clone();
    let overflow_btn = flat_btn("map-more", "⋯", Btn::Ghost, menu_open)
        .h(px(30.0))
        .w(px(34.0))
        .px_0()
        .tooltip(|window, cx| Tooltip::new("More options").build(window, cx))
        .on_click(cx.listener(move |_, _, _, cx| {
            ui_menu.update(cx, |st, _| st.menu_open = !st.menu_open);
            cx.notify();
        }));

    let ui_unlock = ui_state.clone();
    let overflow_menu = menu_open.then(|| {
        deferred(
            div()
                .absolute()
                .top(px(50.0))
                .right(px(52.0))
                .w(px(270.0))
                .p_1()
                .rounded(px(6.0))
                .bg(rgb(theme::STEEL_600))
                .child(
                    div()
                        .id("map-unlock-all")
                        .h_flex()
                        .gap_2p5()
                        .px_2p5()
                        .py_2()
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .hover(|d| d.bg(rgb(theme::STEEL_500)))
                        .focus_ring()
                        .child(
                            div()
                                .size(px(16.0))
                                .flex_shrink_0()
                                .rounded(px(3.0))
                                .bg(rgb(if free_explore { theme::AMBER } else { theme::STEEL_800 }))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(theme::T11))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme::STEEL_950))
                                .when(free_explore, |d| d.child("✓")),
                        )
                        .child(
                            div()
                                .v_flex()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(px(theme::T13))
                                        .text_color(rgb(theme::INK))
                                        .child("Unlock all missions"),
                                )
                                .child(
                                    div()
                                        .text_size(px(theme::T11))
                                        .text_color(rgb(theme::INK_3))
                                        .child("Play any mission, skipping prerequisites"),
                                ),
                        )
                        .on_click(cx.listener(move |app, _, _, cx| {
                            let next = if app.controller.save_bundle.progress.play_mode == PlayMode::Sandbox {
                                PlayMode::Guided
                            } else {
                                PlayMode::Sandbox
                            };
                            app.controller.set_play_mode(next);
                            ui_unlock.update(cx, |st, _| st.menu_open = false);
                            cx.notify();
                        })),
                ),
        )
        .with_priority(1)
    });

    let quiet_btn = |id: &'static str, label: &'static str| {
        flat_btn(id, label, Btn::Ghost, false)
    };

    let header_bar = div()
        .relative()
        .h_flex()
        .justify_between()
        .gap_3()
        .h(px(56.0))
        .px_3()
        .when(app.is_fullscreen_target(&FullscreenTarget::CampaignMap), |h| {
            h.pr(px(284.0))
        })
        .bg(rgb(theme::STEEL_800))
        .child(tier_tabs)
        .child(
            div()
                .h_flex()
                .gap_1p5()
                .flex_shrink_0()
                .when(free_explore, |row| {
                    row.child(
                        div()
                            .text_size(px(theme::T11))
                            .text_color(rgb(theme::INK_3))
                            .mr_1()
                            .child("All missions unlocked"),
                    )
                })
                .when_some(verilog_studio_idx, |row, idx| {
                    row.child(quiet_btn("map-verilog-studio", "Verilog studio").on_click(
                        cx.listener(move |app, _, window, cx| {
                            app.select_sandbox(idx, window, cx);
                            app.active_popout = None;
                        }),
                    ))
                })
                .child(quiet_btn("map-sandbox-0", "Sandbox").on_click(cx.listener(
                    |app, _, window, cx| {
                        app.select_sandbox(0, window, cx);
                    },
                )))
                .child(overflow_btn)
                .child({
                    let map_fs = app.is_fullscreen_target(&FullscreenTarget::CampaignMap);
                    flat_btn(
                        "map-fullscreen-btn",
                        if map_fs { "⤡" } else { "⤢" },
                        Btn::Ghost,
                        map_fs,
                    )
                    .h(px(30.0))
                    .w(px(34.0))
                    .px_0()
                    .text_size(px(theme::T15))
                    .tooltip(move |window, cx| {
                        Tooltip::new(if map_fs {
                            "Exit fullscreen map (Esc)"
                        } else {
                            "Fullscreen map"
                        })
                        .build(window, cx)
                    })
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.toggle_fullscreen_target(FullscreenTarget::CampaignMap, cx);
                    }))
                })
                .child(
                    flat_btn("map-close-btn", "×", Btn::Ghost, false)
                        .h(px(30.0))
                        .w(px(34.0))
                        .px_0()
                        .text_size(px(theme::T15))
                        .tooltip(|window, cx| Tooltip::new("Close map (Esc)").build(window, cx))
                        .on_click(cx.listener(|app, _, _, cx| {
                            if app.is_fullscreen_target(&FullscreenTarget::CampaignMap) {
                                app.exit_fullscreen(cx);
                            }
                            app.active_popout = None;
                            cx.notify();
                        })),
                ),
        )
        .children(overflow_menu);

    // ---- Map canvas ---------------------------------------------------------
    let nodes_for_move = nodes.clone();
    let nodes_for_click = nodes;
    let ui_move = ui_state.clone();
    let ui_click = ui_state.clone();
    let bounds_for_canvas = bounds_cell;

    let map_canvas = div()
        .id("constellation-map-surface")
        .relative()
        .flex_1()
        .size_full()
        .min_h_0()
        .overflow_hidden()
        .cursor(if hovered_level.is_some() {
            CursorStyle::PointingHand
        } else {
            CursorStyle::Arrow
        })
        .on_mouse_move(cx.listener(move |_app, ev: &MouseMoveEvent, _window, cx| {
            let b = ui_move.read(cx).canvas_bounds.get();
            let hit = hit_test_constellation_node(
                &nodes_for_move,
                ev.position.x.as_f32() - b.origin.x.as_f32(),
                ev.position.y.as_f32() - b.origin.y.as_f32(),
            );
            let changed = ui_move.update(cx, |st, _| {
                let c = st.hovered_level != hit;
                st.hovered_level = hit;
                c
            });
            if changed {
                cx.notify();
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                let b = ui_click.read(cx).canvas_bounds.get();
                let hit = hit_test_constellation_node(
                    &nodes_for_click,
                    ev.position.x.as_f32() - b.origin.x.as_f32(),
                    ev.position.y.as_f32() - b.origin.y.as_f32(),
                );
                ui_click.update(cx, |st, _| {
                    st.menu_open = false;
                    if hit.is_some() {
                        st.selected_level = hit.clone();
                    }
                });
                if let Some(id) = hit
                    && ev.click_count >= 2
                    && app.controller.is_level_unlocked(&id)
                {
                    app.select_level(id, window, cx);
                }
                cx.notify();
            }),
        )
        .child(
            canvas(
                move |bounds, _window, _cx| bounds_for_canvas.set(bounds),
                move |bounds, _prepaint, window, cx| paint_constellation(bounds, &snapshot, window, cx),
            )
            .size_full(),
        );

    // ---- Modal focus: Tab stays in the map; it opens on the play button when there is one ----
    let (trap, play_focus) = theme::modal_focus_handles("campaign-map", window, cx);
    let has_play = preview_node.as_ref().is_some_and(|n| n.unlocked);
    theme::hold_modal_focus(&trap, has_play.then_some(&play_focus), window, cx);

    // ---- Footer: selected mission detail -----------------------------------
    let footer_bar = div()
        .h_flex()
        .justify_between()
        .gap_4()
        .h(px(68.0))
        .px_4()
        .bg(rgb(theme::STEEL_800))
        .when_some(preview_node, |bar, node| {
            let launch_id = node.id.clone();
            let is_current = node.is_active;
            let blocker = node
                .prerequisites
                .iter()
                .find(|p| !app.controller.save_bundle.progress.completions.get(*p).is_some_and(|c| c.cleared))
                .map(|p| p.0.clone());
            let action: AnyElement = if !node.unlocked {
                div()
                    .text_size(px(theme::T13))
                    .text_color(rgb(theme::INK_3))
                    .child(match blocker {
                        Some(p) => format!("Locked: finish {p} first"),
                        None => "Locked".to_string(),
                    })
                    .into_any_element()
            } else {
                let label = if is_current {
                    "Continue"
                } else if node.cleared {
                    "Replay"
                } else {
                    "Start"
                };
                flat_btn("map-play-selected", label, Btn::Primary, false)
                    .track_focus(&play_focus)
                    .h(px(36.0))
                    .px_5()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(theme::T15))
                    .on_click(cx.listener(move |app, _, window, cx| {
                        if is_current {
                            app.active_popout = None;
                            cx.notify();
                        } else {
                            app.select_level(launch_id.clone(), window, cx);
                        }
                    }))
                    .into_any_element()
            };

            let mut meta: Vec<String> = vec![node.id.0.clone()];
            if node.is_optional() {
                meta.push(if node.track == LevelTrack::PlacementTrial {
                    "Optional skip test".into()
                } else {
                    "Optional".into()
                });
            }
            if let Some(m) = node.best_medal {
                meta.push(format!("{} medal", medal_name(m)));
            }
            if node.verilog_replay {
                meta.push("Replay in Verilog unlocked".into());
            }

            bar.child(
                div()
                    .v_flex()
                    .gap(px(3.0))
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .min_w_0()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(theme::T15))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::INK))
                                    .child(node.name.clone()),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .font_family(theme::FONT_MONO)
                                    .text_size(px(theme::T11))
                                    .text_color(rgb(theme::INK_3))
                                    .child(meta.join(" · ")),
                            ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(theme::T13))
                            .text_color(rgb(theme::INK_2))
                            .child(node.summary.clone()),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .gap_4()
                    .flex_shrink_0()
                    .child(
                        div()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(theme::T13))
                            .text_color(if node.cleared { rgb(theme::INK_3) } else { rgb(theme::INK_2) })
                            .child(format!("+{} XP", node.xp_reward)),
                    )
                    .child(action),
            )
        });

    let card = div()
        .id("campaign-map-modal")
        .bg(rgb(theme::STEEL_800))
        .v_flex()
        .size_full()
        .overflow_hidden()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .child(header_bar)
        .child(map_canvas)
        .child(footer_bar)
        .focus_trap("campaign-map-trap", &trap);

    if app.is_fullscreen_target(&FullscreenTarget::CampaignMap) {
        return card.into_any_element();
    }

    div()
        .id("campaign-map-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .p_6()
        .bg(rgba(theme::MODAL_SCRIM_RGBA))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|app, _, _, cx| {
                app.active_popout = None;
                cx.notify();
            }),
        )
        .child(
            card.rounded(px(6.0))
                .max_w(px(1120.0))
                .max_h(px(660.0)),
        )
        .into_any_element()
}

fn tier_label(tier: TierId) -> &'static str {
    match tier {
        TierId::Tier1Logic => "Logic",
        TierId::Tier2Sequential => "Timing",
        TierId::Tier3HdlBridge => "Verilog",
        TierId::Tier4CpuArch => "CPU",
        TierId::Tier5AssemblyC => "Code",
        TierId::Tier6ProtocolAsic => "ASIC",
        TierId::Tier7Machine32 => "32-bit",
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use bitlevel_curriculum::default_campaign_levels;

    #[::core::prelude::v1::test]
    fn single_tier_constellation_places_all_nodes_inside_bounds_without_overlap() {
        let catalog = default_campaign_levels();
        let active = LevelId::new("1.01");

        for (w, h) in [(1070.0, 520.0), (1030.0, 400.0)] {
            for tier in TierId::ALL {
                let tier_levels: Vec<&LevelSpec> =
                    catalog.iter().filter(|l| l.tier == tier).collect();
                let nodes = layout_tier_constellation(
                    &tier_levels,
                    w,
                    h,
                    |_| true,
                    |_| false,
                    &active,
                    |_| None,
                );
                assert_eq!(nodes.len(), tier_levels.len());
                assert_eq!(nodes.iter().filter(|n| n.is_next).count(), 1);

                for i in 0..nodes.len() {
                    let (x, y) = nodes[i].center;
                    assert!(
                        (HIT_HALF_W..=w - HIT_HALF_W).contains(&x) && (40.0..=h - 44.0).contains(&y),
                        "Tier {tier:?} node {} out of bounds: ({x}, {y})",
                        nodes[i].id
                    );
                    for j in (i + 1)..nodes.len() {
                        let dx = (nodes[i].center.0 - nodes[j].center.0).abs();
                        let dy = (nodes[i].center.1 - nodes[j].center.1).abs();
                        // Labels are up to LABEL_MAX_W wide and ~44px tall under each medallion.
                        assert!(
                            dx >= LABEL_MAX_W + 6.0 || dy >= 80.0,
                            "Tier {tier:?} overlap between {} and {} (dx={dx:.1}, dy={dy:.1})",
                            nodes[i].id,
                            nodes[j].id
                        );
                    }
                }
            }
        }
    }

    #[::core::prelude::v1::test]
    fn title_case_keeps_acronyms() {
        assert_eq!(title_case("DOCKING LATCH"), "Docking Latch");
        assert_eq!(title_case("UART CONSOLE"), "UART Console");
        assert_eq!(title_case("BITPIO CORE"), "BitPIO Core");
        assert_eq!(title_case("PS2 KEYBOARD"), "PS2 Keyboard");
    }
}
