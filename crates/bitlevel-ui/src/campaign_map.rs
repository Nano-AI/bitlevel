//! Single-Tier Constellation / Node-Path Pop-Out Campaign Map (`Esc` or backdrop click to close).
//!
//! Replaces the sprawling 86-card vertical Tech Tree wall with a tactile PCB constellation view:
//! one tier at a time, smooth cubic-Bezier copper/emerald traces between prerequisites, glowing
//! hardware level nodes, a dedicated `Fast-Track ⚡` bypass node, and a 1-line footer preview bar.

use crate::app::BitLevelApp;
use crate::theme;
use bitlevel_core::{LevelId, LevelTrack, Medal, PlayMode, TierId};
use bitlevel_curriculum::LevelSpec;
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

const NODE_W: f32 = 84.0;
const NODE_H: f32 = 46.0;

// ---------------------------------------------------------------------------
// Transient Per-Window Map State
// ---------------------------------------------------------------------------

struct MapUiState {
    hovered_level: Option<LevelId>,
    canvas_bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl Default for MapUiState {
    fn default() -> Self {
        Self {
            hovered_level: None,
            canvas_bounds: Rc::new(Cell::new(Bounds::new(
                point(px(0.0), px(0.0)),
                size(px(960.0), px(460.0)),
            ))),
        }
    }
}

// ---------------------------------------------------------------------------
// Pure Deterministic Single-Tier Constellation Layout (Unit Tested)
// ---------------------------------------------------------------------------

/// Positioned node inside the single-tier constellation graph (in canvas-local coordinates).
#[derive(Debug, Clone)]
pub(crate) struct ConstellationNode {
    pub id: LevelId,
    pub title: String,
    pub short_title: String,
    pub subtitle: String,
    pub track: LevelTrack,
    pub xp_reward: u32,
    pub prerequisites: Vec<LevelId>,
    pub center: (f32, f32),
    pub unlocked: bool,
    pub cleared: bool,
    pub is_active: bool,
    pub medal_colors: Vec<u32>,
}

/// Deterministic, non-overlapping constellation layout for one campaign tier inside `(width, height)`.
///
/// - `CoreSpine` levels flow cleanly across two serpentine horizontal PCB rows (`y = 26%` & `57%`)
/// - `SideQuest` / `StretchBoss` levels branch along a clean bottom lane (`y = 84%`)
/// - `PlacementTrial` (`Fast-Track ⚡`) anchors at top-right (`x = 90%, y = 14%`)
pub(crate) fn layout_tier_constellation(
    tier_levels: &[&LevelSpec],
    width: f32,
    height: f32,
    is_unlocked: impl Fn(&LevelId) -> bool,
    is_cleared: impl Fn(&LevelId) -> bool,
    active_id: &LevelId,
    medals_for: impl Fn(&LevelId) -> Vec<u32>,
) -> Vec<ConstellationNode> {
    let w = width.max(420.0);
    let h = height.max(300.0);

    let mut core: Vec<&LevelSpec> = Vec::new();
    let mut bonus: Vec<&LevelSpec> = Vec::new();
    let mut trials: Vec<&LevelSpec> = Vec::new();

    for &lvl in tier_levels {
        match lvl.track {
            LevelTrack::CoreSpine => core.push(lvl),
            LevelTrack::SideQuest | LevelTrack::StretchBoss => bonus.push(lvl),
            LevelTrack::PlacementTrial => trials.push(lvl),
        }
    }

    let mut out = Vec::with_capacity(tier_levels.len());
    let margin_x = 76.0_f32.min(w * 0.10);
    let usable_w = (w - margin_x * 2.0).max(200.0);

    // Split core spine cleanly into two rows (top left->right, bottom left->right or snake)
    let split = core.len().div_ceil(2).max(1);
    let top_row = &core[..split.min(core.len())];
    let bot_row = if core.len() > split {
        &core[split..]
    } else {
        &[]
    };

    let top_y = if bot_row.is_empty() {
        h * 0.42
    } else if bonus.is_empty() {
        h * 0.34
    } else {
        h * 0.27
    };
    let bot_y = if bonus.is_empty() {
        h * 0.68
    } else {
        h * 0.56
    };

    // Reserve a bit of right margin on row 1 when a Fast-Track trial sits at top-right
    let top_right_pad = if trials.is_empty() { 0.0 } else { 112.0 };
    let top_span = (usable_w - top_right_pad).max(180.0);

    for (i, lvl) in top_row.iter().enumerate() {
        let t = if top_row.len() <= 1 {
            0.5
        } else {
            i as f32 / (top_row.len() - 1) as f32
        };
        let cx = margin_x + t * top_span;
        out.push(make_node(
            lvl,
            (cx, top_y),
            &is_unlocked,
            &is_cleared,
            active_id,
            &medals_for,
        ));
    }

    for (i, lvl) in bot_row.iter().enumerate() {
        let t = if bot_row.len() <= 1 {
            0.5
        } else {
            // Serpentine right-to-left so the trace from last top node flows naturally down!
            1.0 - (i as f32 / (bot_row.len() - 1) as f32)
        };
        let cx = margin_x + t * usable_w;
        out.push(make_node(
            lvl,
            (cx, bot_y),
            &is_unlocked,
            &is_cleared,
            active_id,
            &medals_for,
        ));
    }

    // Bottom branch lane for Side-Quests / Stretch Bosses
    if !bonus.is_empty() {
        let bonus_y = h * 0.84;
        let bonus_margin = (margin_x + 48.0).min(w * 0.16);
        let bonus_span = (w - bonus_margin * 2.0).max(160.0);
        for (i, lvl) in bonus.iter().enumerate() {
            let t = if bonus.len() <= 1 {
                0.5
            } else {
                i as f32 / (bonus.len() - 1) as f32
            };
            let cx = bonus_margin + t * bonus_span;
            out.push(make_node(
                lvl,
                (cx, bonus_y),
                &is_unlocked,
                &is_cleared,
                active_id,
                &medals_for,
            ));
        }
    }

    // Top-right Fast-Track Placement Trial node
    for (i, lvl) in trials.iter().enumerate() {
        let cx = (w - margin_x * 0.85).max(margin_x + 80.0);
        let cy = (h * 0.14 + (i as f32) * 58.0).min(h - 40.0);
        out.push(make_node(
            lvl,
            (cx, cy),
            &is_unlocked,
            &is_cleared,
            active_id,
            &medals_for,
        ));
    }

    out
}

fn make_node(
    lvl: &LevelSpec,
    center: (f32, f32),
    is_unlocked: &impl Fn(&LevelId) -> bool,
    is_cleared: &impl Fn(&LevelId) -> bool,
    active_id: &LevelId,
    medals_for: &impl Fn(&LevelId) -> Vec<u32>,
) -> ConstellationNode {
    ConstellationNode {
        id: lvl.id.clone(),
        title: lvl.title.clone(),
        short_title: compact_node_title(&lvl.title),
        subtitle: lvl.subtitle.clone(),
        track: lvl.track,
        xp_reward: lvl.xp_reward,
        prerequisites: lvl.prerequisites.clone(),
        center,
        unlocked: is_unlocked(&lvl.id),
        cleared: is_cleared(&lvl.id),
        is_active: lvl.id == *active_id,
        medal_colors: medals_for(&lvl.id),
    }
}

fn compact_node_title(raw: &str) -> String {
    let trimmed = raw
        .split('(')
        .next()
        .unwrap_or(raw)
        .split(':')
        .next()
        .unwrap_or(raw)
        .trim();
    if trimmed.chars().count() <= 14 {
        trimmed.to_string()
    } else {
        let short: String = trimmed.chars().take(13).collect();
        format!("{}…", short.trim_end())
    }
}

fn hit_test_constellation_node(
    nodes: &[ConstellationNode],
    local_x: f32,
    local_y: f32,
) -> Option<LevelId> {
    let half_w = NODE_W * 0.5 + 4.0;
    let half_h = NODE_H * 0.5 + 4.0;
    for node in nodes.iter().rev() {
        if (local_x - node.center.0).abs() <= half_w && (local_y - node.center.1).abs() <= half_h {
            return Some(node.id.clone());
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Vector Constellation Painting (`PathBuilder` traces + tactile hardware nodes)
// ---------------------------------------------------------------------------

struct MapPaintSnapshot {
    nodes: Vec<ConstellationNode>,
    hovered: Option<LevelId>,
    tier_accent_hex: u32,
}

fn paint_constellation(
    bounds: Bounds<Pixels>,
    snap: &MapPaintSnapshot,
    window: &mut Window,
    cx: &mut App,
) {
    let origin = bounds.origin;
    let ox = origin.x.as_f32();
    let oy = origin.y.as_f32();

    // 1. Matte graphite PCB backdrop
    window.paint_quad(fill(bounds, rgb(theme::BG_CANVAS)));

    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        // Subtle architectural fiducial dots
        let step = 28.0_f32;
        let cols = (bounds.size.width.as_f32() / step).ceil() as i32;
        let rows = (bounds.size.height.as_f32() / step).ceil() as i32;
        for gx in 1..cols {
            for gy in 1..rows {
                let x = ox + gx as f32 * step;
                let y = oy + gy as f32 * step;
                let is_major = gx % 4 == 0 && gy % 4 == 0;
                let r = if is_major { 1.3 } else { 0.8 };
                let col = if is_major {
                    rgb(theme::GRID_MAJOR)
                } else {
                    rgb(theme::GRID_MINOR)
                };
                window.paint_quad(fill(
                    Bounds::new(point(px(x - r), px(y - r)), size(px(r * 2.0), px(r * 2.0))),
                    col,
                ));
            }
        }

        // Index nodes by LevelId for prerequisite copper traces
        let node_map: HashMap<&str, &ConstellationNode> = snap
            .nodes
            .iter()
            .map(|n| (n.id.0.as_str(), n))
            .collect();

        // 2. Smooth cubic-Bezier PCB traces connecting prerequisites -> dependents
        for node in &snap.nodes {
            let p1 = point(px(ox + node.center.0), px(oy + node.center.1));

            for prereq in &node.prerequisites {
                let Some(src) = node_map.get(prereq.0.as_str()) else {
                    continue;
                };
                let p0 = point(px(ox + src.center.0), px(oy + src.center.1));
                let dx = p1.x.as_f32() - p0.x.as_f32();
                let dy = p1.y.as_f32() - p0.y.as_f32();

                let (c1, c2) = if dy.abs() < 16.0 {
                    (
                        point(px(p0.x.as_f32() + dx * 0.5), p0.y),
                        point(px(p1.x.as_f32() - dx * 0.5), p1.y),
                    )
                } else if dx.abs() < 32.0 {
                    (
                        point(p0.x, px(p0.y.as_f32() + dy * 0.5)),
                        point(p1.x, px(p1.y.as_f32() - dy * 0.5)),
                    )
                } else {
                    (
                        point(px(p0.x.as_f32() + dx * 0.55), p0.y),
                        point(px(p1.x.as_f32() - dx * 0.15), px(p0.y.as_f32() + dy * 0.65)),
                    )
                };

                let is_lit_emerald = src.cleared && node.cleared;
                let is_frontier = src.cleared && node.unlocked && !node.cleared;
                let trace_col = if is_lit_emerald {
                    theme::SIG_HIGH
                } else if is_frontier {
                    theme::ACCENT_AMBER
                } else {
                    theme::BORDER_DEFAULT
                };
                let stroke_w = if is_lit_emerald || is_frontier {
                    2.4
                } else {
                    1.6
                };

                // Soft luminous bloom under lit traces
                if is_lit_emerald || is_frontier {
                    let mut glow = PathBuilder::stroke(px(stroke_w + 4.0));
                    glow.move_to(p0);
                    glow.cubic_bezier_to(p1, c1, c2);
                    if let Ok(path) = glow.build() {
                        window.paint_path(path, theme::rgba_hex(trace_col, 0.20));
                    }
                }

                let mut pb = PathBuilder::stroke(px(stroke_w));
                if node.track == LevelTrack::SideQuest || node.track == LevelTrack::StretchBoss {
                    pb = pb.dash_array(&[px(5.0), px(4.0)]);
                }
                pb.move_to(p0);
                pb.cubic_bezier_to(p1, c1, c2);
                if let Ok(path) = pb.build() {
                    window.paint_path(path, rgb(trace_col));
                }
            }
        }

        // Subtle dashed bypass arc from top-right Fast-Track node to last core node
        if let Some(trial) = snap
            .nodes
            .iter()
            .find(|n| n.track == LevelTrack::PlacementTrial)
            && let Some(first_core) = snap.nodes.iter().find(|n| n.track == LevelTrack::CoreSpine)
        {
            let p0 = point(px(ox + first_core.center.0), px(oy + first_core.center.1 - 22.0));
            let p1 = point(px(ox + trial.center.0 - NODE_W * 0.5), px(oy + trial.center.1));
            let mid_x = (p0.x.as_f32() + p1.x.as_f32()) * 0.5;
            let mut pb = PathBuilder::stroke(px(1.5)).dash_array(&[px(5.0), px(5.0)]);
            pb.move_to(p0);
            pb.cubic_bezier_to(p1, point(px(mid_x), px(oy + 22.0)), point(px(mid_x), p1.y));
            if let Ok(path) = pb.build() {
                window.paint_path(path, theme::rgba_hex(theme::ACCENT_AMBER, 0.45));
            }
        }

        // Lane labels (quiet etched PCB silkscreen)
        if snap.nodes.iter().any(|n| {
            matches!(n.track, LevelTrack::SideQuest | LevelTrack::StretchBoss)
        }) {
            paint_mono(
                window,
                cx,
                "OPTIONAL BRANCHES",
                point(px(ox + 20.0), px(oy + bounds.size.height.as_f32() * 0.74)),
                9.5,
                FontWeight::SEMIBOLD,
                rgb(theme::TEXT_MUTED),
            );
        }

        // 3. Hardware Level Nodes
        for node in &snap.nodes {
            let cx_px = ox + node.center.0;
            let cy_px = oy + node.center.1;
            let is_hovered = snap.hovered.as_ref() == Some(&node.id);
            let is_trial = node.track == LevelTrack::PlacementTrial;

            let rect = Bounds::new(
                point(px(cx_px - NODE_W * 0.5), px(cy_px - NODE_H * 0.5)),
                size(px(NODE_W), px(NODE_H)),
            );

            // Outer glowing ring for current active level or hover target
            if node.is_active || (is_hovered && node.unlocked) {
                let halo_col = if node.is_active {
                    theme::ACCENT_AMBER
                } else {
                    snap.tier_accent_hex
                };
                let halo = Bounds::new(
                    point(
                        px(rect.origin.x.as_f32() - 4.0),
                        px(rect.origin.y.as_f32() - 4.0),
                    ),
                    size(px(NODE_W + 8.0), px(NODE_H + 8.0)),
                );
                window.paint_quad(quad(
                    halo,
                    px(10.0),
                    theme::rgba_hex(halo_col, 0.16),
                    px(1.6),
                    rgb(halo_col),
                    BorderStyle::Solid,
                ));
            }

            let fill_col = if node.is_active {
                rgb(theme::BG_ACTIVE)
            } else if is_hovered && node.unlocked {
                rgb(theme::BG_HOVER)
            } else if node.unlocked {
                rgb(theme::BG_CERAMIC)
            } else {
                rgb(theme::BG_RECESSED)
            };

            let border_col = if node.cleared {
                rgb(theme::SIG_HIGH)
            } else if node.is_active || is_trial {
                rgb(theme::ACCENT_AMBER)
            } else if node.unlocked {
                rgb(theme::BORDER_RIM)
            } else {
                rgb(theme::BORDER_SUBTLE)
            };

            window.paint_quad(quad(
                rect,
                px(7.0),
                fill_col,
                px(if node.cleared || node.is_active { 1.6 } else { 1.2 }),
                border_col,
                BorderStyle::Solid,
            ));

            // Tiny Pin-1 hardware orientation notch dot at top-left
            let notch_col = if node.cleared {
                rgb(theme::SIG_HIGH)
            } else if node.unlocked {
                rgb(snap.tier_accent_hex)
            } else {
                rgb(theme::BORDER_DEFAULT)
            };
            window.paint_quad(quad(
                Bounds::new(
                    point(px(rect.origin.x.as_f32() + 6.0), px(rect.origin.y.as_f32() + 6.0)),
                    size(px(4.5), px(4.5)),
                ),
                px(2.5),
                notch_col,
                px(0.0),
                transparent_black(),
                BorderStyle::Solid,
            ));

            // Medal pips on top-right edge for cleared nodes
            if !node.medal_colors.is_empty() {
                for (m_idx, &m_hex) in node.medal_colors.iter().take(4).enumerate() {
                    let mx = rect.origin.x.as_f32() + NODE_W - 8.0 - (m_idx as f32) * 7.5;
                    let my = rect.origin.y.as_f32() + 6.0;
                    window.paint_quad(quad(
                        Bounds::new(point(px(mx), px(my)), size(px(5.0), px(5.0))),
                        px(2.5),
                        rgb(m_hex),
                        px(0.0),
                        transparent_black(),
                        BorderStyle::Solid,
                    ));
                }
            } else if !node.unlocked {
                paint_mono(
                    window,
                    cx,
                    "×",
                    point(
                        px(rect.origin.x.as_f32() + NODE_W - 13.0),
                        px(rect.origin.y.as_f32() + 4.0),
                    ),
                    9.5,
                    FontWeight::BOLD,
                    rgb(theme::TEXT_MUTED),
                );
            }

            // Level ID inside chip body
            let id_label = if is_trial {
                "⚡ SKIP".to_string()
            } else {
                node.id.0.clone()
            };
            let id_col = if is_trial {
                rgb(theme::ACCENT_AMBER)
            } else if node.unlocked {
                rgb(theme::TEXT_PRIMARY)
            } else {
                rgb(theme::TEXT_MUTED)
            };
            paint_centered_mono(
                window,
                cx,
                id_label,
                point(px(cx_px), px(cy_px + 2.0)),
                11.5,
                FontWeight::BOLD,
                id_col,
            );

            // Clean short title underneath chip
            paint_centered_mono(
                window,
                cx,
                node.short_title.clone(),
                point(px(cx_px), px(cy_px + NODE_H * 0.5 + 12.0)),
                9.5,
                if node.is_active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                },
                if node.unlocked {
                    rgb(theme::TEXT_SECONDARY)
                } else {
                    rgb(theme::TEXT_MUTED)
                },
            );
        }
    });
}

fn mono_font(weight: FontWeight) -> Font {
    Font {
        family: "Menlo".into(),
        features: FontFeatures::default(),
        fallbacks: None,
        weight,
        style: FontStyle::Normal,
    }
}

fn paint_mono(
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
        .shape_line(s, px(font_size), &[run], None);
    let _ = line.paint(origin, px(font_size * 1.2), TextAlign::Left, None, window, cx);
}

fn paint_centered_mono(
    window: &mut Window,
    cx: &mut App,
    text: impl Into<SharedString>,
    center: Point<Pixels>,
    font_size: f32,
    weight: FontWeight,
    color: Rgba,
) {
    let s: SharedString = text.into();
    if s.is_empty() {
        return;
    }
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
        .shape_line(s, px(font_size), &[run], None);
    let origin = point(
        px(center.x.as_f32() - line.width.as_f32() * 0.5),
        px(center.y.as_f32() - font_size * 0.6),
    );
    let _ = line.paint(origin, px(font_size * 1.2), TextAlign::Left, None, window, cx);
}

// ---------------------------------------------------------------------------
// Public Entry Point
// ---------------------------------------------------------------------------

/// Render the pop-out single-tier Constellation Node-Path Campaign Map modal.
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

    let (bounds_cell, hovered_level) = {
        let st = ui_state.read(cx);
        (st.canvas_bounds.clone(), st.hovered_level.clone())
    };
    let cur_bounds = bounds_cell.get();

    let tier_levels: Vec<&LevelSpec> = app
        .controller
        .catalog
        .iter()
        .filter(|l| l.tier == active_tier)
        .collect();

    let nodes = layout_tier_constellation(
        &tier_levels,
        cur_bounds.size.width.as_f32(),
        cur_bounds.size.height.as_f32(),
        |id| app.controller.is_level_unlocked(id),
        |id| {
            app.controller
                .save_bundle
                .progress
                .completions
                .get(id)
                .is_some_and(|c| c.cleared)
        },
        &app.controller.active_level_id,
        |id| {
            app.controller
                .save_bundle
                .progress
                .completions
                .get(id)
                .map(|c| {
                    c.medals
                        .iter()
                        .map(|m| medal_hex(*m))
                        .collect()
                })
                .unwrap_or_default()
        },
    );

    // Choose footer preview node: hovered node -> current active node in tier -> first node
    let preview_node = hovered_level
        .as_ref()
        .and_then(|hid| nodes.iter().find(|n| n.id == *hid))
        .or_else(|| nodes.iter().find(|n| n.is_active))
        .or_else(|| nodes.first())
        .cloned();

    let snapshot = MapPaintSnapshot {
        nodes: nodes.clone(),
        hovered: hovered_level.clone(),
        tier_accent_hex: tier_accent_hex(active_tier),
    };

    let nodes_for_move = nodes.clone();
    let nodes_for_click = nodes;
    let ui_move = ui_state.clone();
    let ui_click = ui_state;
    let bounds_for_canvas = bounds_cell;

    let tier_tabs = div()
        .h_flex()
        .items_center()
        .gap_1()
        .children(TierId::ALL.into_iter().map(|tier| {
            let is_sel = tier == active_tier;
            let (cleared, total) = summary
                .tiers
                .iter()
                .find(|t| t.tier == tier)
                .map(|m| (m.cleared_levels, m.total_levels))
                .unwrap_or((0, 0));
            let id: SharedString = format!("map-tier-tab-{}", tier as u8).into();
            let label = format!("{} · {cleared}/{total}", tier_pill_label(tier));
            theme::top_bar_btn(id, label, is_sel).on_click(cx.listener(move |app, _, _, cx| {
                app.selected_tier_filter = Some(tier);
                cx.notify();
            }))
        }));

    let header_bar = div()
        .h_flex()
        .items_center()
        .justify_between()
        .gap_3()
        .h(px(44.0))
        .px_3()
        .bg(rgb(theme::BG_TOOLBAR))
        .border_b_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .child(tier_tabs)
        .child(
            div()
                .h_flex()
                .items_center()
                .gap_1p5()
                .flex_shrink_0()
                .child(
                    theme::top_bar_btn("map-sandbox-0", "Sandbox", false).on_click(cx.listener(
                        |app, _, window, cx| {
                            app.select_sandbox(0, window, cx);
                        },
                    )),
                )
                .child(
                    theme::top_bar_btn(
                        "map-unlock-all",
                        if free_explore {
                            "Unlocked: All"
                        } else {
                            "Unlock All"
                        },
                        free_explore,
                    )
                    .on_click(cx.listener(|app, _, _, cx| {
                        let next =
                            if app.controller.save_bundle.progress.play_mode == PlayMode::Sandbox {
                                PlayMode::Guided
                            } else {
                                PlayMode::Sandbox
                            };
                        app.controller.set_play_mode(next);
                        cx.notify();
                    })),
                )
                .child(theme::icon_toggle_btn("map-close-btn", "×", false).on_click(
                    cx.listener(|app, _, _, cx| {
                        app.active_popout = None;
                        cx.notify();
                    }),
                )),
        );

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
            let lx = ev.position.x.as_f32() - b.origin.x.as_f32();
            let ly = ev.position.y.as_f32() - b.origin.y.as_f32();
            let hit = hit_test_constellation_node(&nodes_for_move, lx, ly);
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
                let lx = ev.position.x.as_f32() - b.origin.x.as_f32();
                let ly = ev.position.y.as_f32() - b.origin.y.as_f32();
                if let Some(hit_id) = hit_test_constellation_node(&nodes_for_click, lx, ly) {
                    if app.controller.is_level_unlocked(&hit_id) {
                        app.select_level(hit_id, window, cx);
                    } else {
                        app.set_status(
                            format!(
                                "Level {} is locked — clear its prerequisite or toggle Unlock All.",
                                hit_id
                            ),
                            true,
                            cx,
                        );
                    }
                }
            }),
        )
        .child(
            canvas(
                move |bounds, _window, _cx| {
                    bounds_for_canvas.set(bounds);
                },
                move |bounds, _prepaint, window, cx| {
                    paint_constellation(bounds, &snapshot, window, cx);
                },
            )
            .size_full(),
        );

    let footer_bar = div()
        .h_flex()
        .items_center()
        .justify_between()
        .gap_3()
        .h(px(44.0))
        .px_4()
        .bg(rgb(theme::BG_TOOLBAR))
        .border_t_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .when_some(preview_node, |bar, node| {
            let launch_id = node.id.clone();
            bar.child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .bg(rgb(theme::BG_RECESSED))
                            .border_1()
                            .border_color(if node.cleared {
                                rgb(theme::SIG_HIGH)
                            } else {
                                rgb(theme::ACCENT_AMBER)
                            })
                            .font_family("Menlo")
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(if node.cleared {
                                rgb(theme::SIG_HIGH)
                            } else {
                                rgb(theme::ACCENT_AMBER)
                            })
                            .child(node.id.0.clone()),
                    )
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .child(node.title.clone()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(format!("— {}", node.subtitle)),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .child(
                        div()
                            .font_family("Menlo")
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(format!("+{} XP", node.xp_reward)),
                    )
                    .when(node.unlocked, |row| {
                        row.child(
                            theme::action_btn("map-play-selected", "Play →", Some(theme::ACCENT_AMBER))
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    app.select_level(launch_id.clone(), window, cx);
                                })),
                        )
                    }),
            )
        });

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
            div()
                .id("campaign-map-modal")
                .v_flex()
                .w_full()
                .max_w(px(1080.0))
                .h_full()
                .max_h(px(640.0))
                .rounded_lg()
                .overflow_hidden()
                .bg(rgb(theme::BG_CHROME))
                .border_1()
                .border_color(rgb(theme::BORDER_RIM))
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(header_bar)
                .child(map_canvas)
                .child(footer_bar),
        )
        .into_any_element()
}

fn tier_pill_label(tier: TierId) -> &'static str {
    match tier {
        TierId::Tier1Logic => "1 Logic",
        TierId::Tier2Sequential => "2 Timing",
        TierId::Tier3HdlBridge => "3 Verilog",
        TierId::Tier4CpuArch => "4 CPU",
        TierId::Tier5AssemblyC => "5 Code",
        TierId::Tier6ProtocolAsic => "6 ASIC",
    }
}

fn tier_accent_hex(tier: TierId) -> u32 {
    match tier {
        TierId::Tier1Logic => theme::SIG_HIGH,
        TierId::Tier2Sequential => theme::ACCENT_AMBER,
        TierId::Tier3HdlBridge => theme::SIG_Z,
        TierId::Tier4CpuArch => theme::PIN_GOLD,
        TierId::Tier5AssemblyC => 0xE07A5F,
        TierId::Tier6ProtocolAsic => 0x52D1B8,
    }
}

fn medal_hex(medal: Medal) -> u32 {
    match medal {
        Medal::Cleared => theme::MEDAL_BRONZE,
        Medal::EfficiencyStar => theme::MEDAL_SILVER,
        Medal::SpeedStar => theme::MEDAL_GOLD,
        Medal::ArchitectCrown => theme::MEDAL_SILICON,
    }
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use bitlevel_curriculum::default_campaign_levels;

    #[::core::prelude::v1::test]
    fn single_tier_constellation_places_all_nodes_inside_bounds_without_overlap() {
        let catalog = default_campaign_levels();
        let active = LevelId::new("1.01");

        for tier in TierId::ALL {
            let tier_levels: Vec<&LevelSpec> =
                catalog.iter().filter(|l| l.tier == tier).collect();
            let nodes = layout_tier_constellation(
                &tier_levels,
                1040.0,
                520.0,
                |_| true,
                |_| false,
                &active,
                |_| Vec::new(),
            );
            assert_eq!(nodes.len(), tier_levels.len());

            for i in 0..nodes.len() {
                let (x, y) = nodes[i].center;
                assert!(
                    (20.0..=1020.0).contains(&x) && (20.0..=500.0).contains(&y),
                    "Tier {:?} node {} out of bounds: ({x}, {y})",
                    tier,
                    nodes[i].id
                );
                for j in (i + 1)..nodes.len() {
                    let dx = (nodes[i].center.0 - nodes[j].center.0).abs();
                    let dy = (nodes[i].center.1 - nodes[j].center.1).abs();
                    assert!(
                        dx >= NODE_W * 0.75 || dy >= NODE_H * 0.9,
                        "Tier {:?} overlap between {} and {} (dx={dx:.1}, dy={dy:.1})",
                        tier,
                        nodes[i].id,
                        nodes[j].id
                    );
                }
            }
        }
    }
}
