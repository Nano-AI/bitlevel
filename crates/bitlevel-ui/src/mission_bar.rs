//! Avionics Mission Bar (72px) and Bench-Mode Selector (40px) for BitLevel's Flight Bench.
//!
//! - Top bar: chamfered tier mission patch, prev/next mission plates, `MISSION X.YY` + bold
//!   uppercase codename in Barlow Condensed, full wrapping 1-sentence goal (or live payoff
//!   caption), `BRIEF` toggle, cached rectangular checks bar-graph, and primary amber
//!   `TEST CIRCUIT` plate button.
//! - Mode selector: 40px docked strip above the board column exposing `BUILD`,
//!   `VERILOG -> HARDWARE`, and `FIRMWARE` with path-drawn padlock glyphs and lock tooltips,
//!   plus compact utility toggles (`CODE`, `WAVE`, `DIE`, `INSPECT`, `MAP`).

use crate::app::{BitLevelApp, CodeSplitMode, PopoutPanel};
use crate::controller::{AppScreen, BenchMode};
use crate::materials::{self, Elevation, LampState, PlateKind};
use crate::payoff;
use crate::theme;
use bitlevel_core::TierId;
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::time::Duration;

/// Fixed height of the avionics mission bar.
pub const HEIGHT: f32 = 72.0;

/// Fixed height of the bench-mode selector docked above the board column.
pub const MODE_STRIP_HEIGHT: f32 = 40.0;

/// Maximum number of rectangular check segments shown in the mission bar bar-graph.
const MAX_CHECK_SEGMENTS: usize = 12;

/// Return `true` when reduced-motion mode is enabled via environment variable.
fn reduce_motion_enabled() -> bool {
    std::env::var("BITLEVEL_REDUCE_MOTION")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

/// Evaluate and cache `(passing, total)` truth-table checks on `app.checks_cache`,
/// keyed by `(netlist_hash, input_generation)`.
pub fn cached_truth_checks(app: &mut BitLevelApp) -> (usize, usize) {
    let vectors = app.controller.active_truth_table_vectors();
    if vectors.is_empty() {
        return app
            .controller
            .last_verification
            .as_ref()
            .map(|r| (r.passed_tests, r.total_tests))
            .unwrap_or((0, 0));
    }

    let hash_key = app.controller.netlist_hash.map(|h| h.0).unwrap_or(0);
    let gen_key = app.controller.input_generation;
    if let Some((cached_hash, cached_gen, passed, total)) = app.checks_cache
        && cached_hash == hash_key
        && cached_gen == gen_key
    {
        return (passed, total);
    }

    let rows = app.controller.evaluate_truth_table_live();
    let total = rows.len();
    let passed = rows.iter().filter(|r| r.matched).count();
    app.checks_cache = Some((hash_key, gen_key, passed, total));
    (passed, total)
}

/// Pure helper returning `(level_badge, mission_kicker, codename, goal_sentence, tier_hex)`
/// for the active campaign level or sandbox preset. Never truncates the goal sentence.
pub(crate) fn mission_header_copy(app: &BitLevelApp) -> (String, String, String, String, u32) {
    let mission = app.controller.active_mission.as_ref();
    match app.controller.active_level() {
        Some(level) if app.controller.screen != AppScreen::Sandbox => {
            let tier_hex = tier_accent_hex(level.tier);
            let badge = level.id.0.clone();
            let kicker = format!("MISSION {}", level.id.0);
            let codename = mission
                .map(|m| m.codename.clone())
                .unwrap_or_else(|| level.title.to_ascii_uppercase());
            let goal = mission
                .map(|m| m.goal.clone())
                .filter(|g| !g.trim().is_empty())
                .unwrap_or_else(|| {
                    if !level.summary.trim().is_empty() {
                        level.summary.trim().to_string()
                    } else {
                        level.subtitle.trim().to_string()
                    }
                });
            (badge, kicker, codename, goal, tier_hex)
        }
        _ => {
            let preset_title = app
                .controller
                .active_sandbox_idx
                .and_then(|i| app.controller.sandbox_presets.get(i))
                .map(|p| p.title.clone())
                .unwrap_or_else(|| "SANDBOX".into());
            let codename = mission
                .map(|m| m.codename.clone())
                .unwrap_or_else(|| preset_title.to_ascii_uppercase());
            let goal = mission
                .map(|m| m.goal.clone())
                .filter(|g| !g.trim().is_empty())
                .unwrap_or_else(|| "Free hardware and Verilog bench with live instruments.".into());
            (
                "SBX".into(),
                "SANDBOX BENCH".into(),
                codename,
                goal,
                theme::AMBER,
            )
        }
    }
}

/// Hex accent color per campaign tier for the chamfered mission patch.
fn tier_accent_hex(tier: TierId) -> u32 {
    match tier {
        TierId::Tier1Logic => 0x3EE67B,
        TierId::Tier2Sequential => 0xF2A33A,
        TierId::Tier3HdlBridge => 0x7EB8DA,
        TierId::Tier4CpuArch => 0xD4A955,
        TierId::Tier5AssemblyC => 0xE07A5F,
        TierId::Tier6ProtocolAsic => 0x52D1B8,
    }
}

/// Paint a 48x48 chamfered mission patch behind the level identifier.
fn render_mission_patch(badge: String, tier_hex: u32, map_open: bool) -> AnyElement {
    let border_col = if map_open {
        theme::rgba_hex(theme::AMBER, 0.95)
    } else {
        theme::rgba_hex(theme::STEEL_RIM_HI, 0.65)
    };
    let fill_bg: Background = rgb(tier_hex).into();

    div()
        .relative()
        .w(px(48.0))
        .h(px(48.0))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    materials::paint_chamfer_rect(
                        window,
                        bounds,
                        7.0,
                        fill_bg,
                        Some((1.5, border_col)),
                    );
                },
            )
            .absolute()
            .inset_0(),
        )
        .child(
            div()
                .relative()
                .font_family(theme::FONT_DISPLAY)
                .font_weight(FontWeight::BOLD)
                .text_size(px(if badge.len() <= 4 {
                    theme::T20
                } else {
                    theme::T15
                }))
                .text_color(rgb(theme::STEEL_950))
                .whitespace_nowrap()
                .child(badge),
        )
        .into_any_element()
}

/// Paint a crisp path-drawn padlock glyph (rectangular body + U-shackle, zero circles).
fn render_padlock_glyph(color_hex: u32) -> AnyElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let x = bounds.origin.x.as_f32();
            let y = bounds.origin.y.as_f32();
            let w = bounds.size.width.as_f32();
            let h = bounds.size.height.as_f32();
            let stroke = rgb(color_hex);

            // Shackle (squared U-arch on top half)
            let mut shackle = PathBuilder::stroke(px(1.5));
            shackle.move_to(point(px(x + w * 0.28), px(y + h * 0.48)));
            shackle.line_to(point(px(x + w * 0.28), px(y + h * 0.16)));
            shackle.line_to(point(px(x + w * 0.72), px(y + h * 0.16)));
            shackle.line_to(point(px(x + w * 0.72), px(y + h * 0.48)));
            if let Ok(path) = shackle.build() {
                window.paint_path(path, stroke);
            }

            // Lock body (beveled rectangle on bottom half)
            let body = Bounds::new(
                point(px(x + w * 0.16), px(y + h * 0.45)),
                size(px(w * 0.68), px(h * 0.48)),
            );
            window.paint_quad(quad(
                body,
                px(1.5),
                rgb(theme::STEEL_900),
                px(1.5),
                stroke,
                BorderStyle::Solid,
            ));

            // Keyhole vertical slit
            let slit = Bounds::new(
                point(px(x + w * 0.45), px(y + h * 0.58)),
                size(px(w * 0.10), px(h * 0.22)),
            );
            window.paint_quad(fill(slit, stroke));
        },
    )
    .w(px(13.0))
    .h(px(14.0))
    .flex_shrink_0()
    .into_any_element()
}

/// Render a custom tooltip plate styled in the Flight Bench `Floating` elevation.
fn build_plate_tooltip(text: SharedString, window: &mut Window, cx: &mut App) -> AnyView {
    struct TextPlateTooltip(SharedString);
    impl Render for TextPlateTooltip {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            materials::panel(Elevation::Floating)
                .px_2p5()
                .py_1p5()
                .max_w(px(280.0))
                .border_color(rgb(theme::STEEL_RIM_HI))
                .font_family(theme::FONT_MONO)
                .text_size(px(theme::T11))
                .text_color(rgb(theme::INK))
                .child(self.0.clone())
        }
    }
    let _ = window;
    cx.new(|_| TextPlateTooltip(text)).into()
}

/// Render the rectangular checks bar-graph (`10x18`, `3px` gap) with optional failed hazard state.
fn render_checks_bar(passed: usize, total: usize, last_failed: bool) -> Div {
    let seg_count = total.clamp(1, MAX_CHECK_SEGMENTS);
    let lit_count = if total == 0 {
        0
    } else if total <= MAX_CHECK_SEGMENTS {
        passed.min(seg_count)
    } else {
        (passed * seg_count) / total
    };

    if !last_failed {
        return materials::bar_graph(seg_count, lit_count, LampState::Green);
    }

    // After a failed TEST, failing segments glow red with diagonal hazard stripes.
    let mut row = div().h_flex().gap(px(3.0));
    for i in 0..seg_count {
        let on = i < lit_count;
        if on {
            row = row.child(
                div()
                    .w(px(10.0))
                    .h(px(18.0))
                    .rounded(px(2.0))
                    .bg(rgb(theme::LAMP_GREEN_TOP))
                    .border_1()
                    .border_color(rgb(theme::LAMP_GREEN_BOT)),
            );
        } else {
            row = row.child(
                div()
                    .relative()
                    .w(px(10.0))
                    .h(px(18.0))
                    .rounded(px(2.0))
                    .overflow_hidden()
                    .bg(rgb(theme::LAMP_RED_BOT))
                    .border_1()
                    .border_color(rgb(theme::SIG_X))
                    .child(
                        canvas(
                            |_, _, _| {},
                            |bounds, _, window, _| {
                                materials::paint_hazard_stripes(
                                    window,
                                    bounds,
                                    theme::rgba_hex(theme::STEEL_950, 0.45),
                                );
                            },
                        )
                        .absolute()
                        .inset_0(),
                    ),
            );
        }
    }
    row
}

/// Render the 72px Avionics Mission Bar across the top of the window.
pub fn render(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let map_open = app.active_popout == Some(PopoutPanel::Map);
    let brief_open = app.brief_open;
    let has_prev = app.prev_level_id().is_some();
    let has_next = app.next_level_id().is_some();

    let (badge, kicker, codename, goal, tier_hex) = mission_header_copy(app);
    let payoff_caption = payoff::caption(app);

    let (passed, total) = cached_truth_checks(app);
    let all_checks_pass = total > 0 && passed == total;
    let last_failed = app
        .controller
        .last_verification
        .as_ref()
        .is_some_and(|r| !r.passed);

    let checks_label = if total > 0 {
        format!("{passed}/{total} CHECKS")
    } else {
        "READY TO TEST".to_string()
    };

    let codename_size = if codename.chars().count() > 16 {
        theme::T20
    } else {
        theme::T28
    };

    let test_btn_base = div()
        .id("hud-verify-btn")
        .h_flex()
        .items_center()
        .justify_center()
        .gap_2()
        .flex_shrink_0()
        .w(px(148.0))
        .h(px(44.0))
        .px_3()
        .rounded(px(3.0))
        .cursor(CursorStyle::Arrow)
        .bg(linear_gradient(
            180.0,
            linear_color_stop(rgb(theme::LAMP_AMBER_TOP), 0.0),
            linear_color_stop(rgb(theme::LAMP_AMBER_BOT), 1.0),
        ))
        .border_1()
        .border_color(if all_checks_pass {
            rgb(theme::SILK)
        } else {
            rgb(theme::AMBER)
        })
        .shadow(vec![BoxShadow {
            inset: false,
            color: theme::rgba_hex(
                if all_checks_pass {
                    theme::AMBER
                } else {
                    theme::SHADOW_INK
                },
                if all_checks_pass { 0.45 } else { 0.65 },
            )
            .into(),
            offset: point(px(0.0), px(2.0)),
            blur_radius: px(if all_checks_pass { 12.0 } else { 6.0 }),
            spread_radius: px(0.0),
        }])
        .hover(|s| s.opacity(0.94))
        .active(|s| s.pt(px(1.0)).opacity(0.86))
        .on_click(cx.listener(|app, _, window, cx| {
            app.run_verify(window, cx);
        }))
        .child(
            div()
                .font_family(theme::FONT_DISPLAY)
                .font_weight(FontWeight::BOLD)
                .text_size(px(theme::T15))
                .text_color(rgb(theme::STEEL_950))
                .whitespace_nowrap()
                .child("TEST CIRCUIT"),
        )
        .child(
            div()
                .px_1p5()
                .py(px(1.0))
                .rounded(px(2.0))
                .bg(theme::rgba_hex(theme::STEEL_950, 0.22))
                .border_1()
                .border_color(theme::rgba_hex(theme::STEEL_950, 0.35))
                .font_family(theme::FONT_MONO)
                .font_weight(FontWeight::BOLD)
                .text_size(px(theme::T11))
                .text_color(rgb(theme::STEEL_950))
                .whitespace_nowrap()
                .child("⌘⏎"),
        );

    let test_btn: AnyElement = if all_checks_pass && !reduce_motion_enabled() {
        test_btn_base
            .with_animation(
                "test-circuit-ready-pulse",
                Animation::new(Duration::from_millis(1200)).repeat(),
                |el, delta| {
                    let glow = 0.86 + 0.14 * (0.5 + 0.5 * (delta * std::f32::consts::TAU).cos());
                    el.opacity(glow)
                },
            )
            .into_any_element()
    } else {
        test_btn_base.into_any_element()
    };

    materials::panel(Elevation::Raised)
        .h_flex()
        .items_center()
        .justify_between()
        .w_full()
        .h(px(HEIGHT))
        .px_3()
        .gap_4()
        .rounded(px(0.0))
        .border_0()
        .border_b_1()
        .border_color(rgb(theme::STEEL_500))
        .bg(linear_gradient(
            180.0,
            linear_color_stop(rgb(theme::STEEL_700), 0.0),
            linear_color_stop(rgb(theme::STEEL_800), 1.0),
        ))
        // Left block: prev/next + 48x48 chamfered mission patch + stacked mission kicker & codename
        .child(
            div()
                .h_flex()
                .items_center()
                .gap_2()
                .min_w(px(268.0))
                .flex_shrink_0()
                .child(
                    materials::plate_button("hud-prev-lvl", "◀", PlateKind::Secondary, false)
                        .w(px(24.0))
                        .h(px(32.0))
                        .px_0()
                        .text_size(px(theme::T11))
                        .opacity(if has_prev { 1.0 } else { 0.32 })
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.navigate_prev_level(window, cx);
                        })),
                )
                .child(
                    div()
                        .id("hud-mission-patch")
                        .cursor(CursorStyle::Arrow)
                        .tooltip(|window, cx| {
                            build_plate_tooltip("Open campaign map (Cmd+M)".into(), window, cx)
                        })
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.toggle_popout(PopoutPanel::Map, cx);
                        }))
                        .child(render_mission_patch(badge, tier_hex, map_open)),
                )
                .child(
                    materials::plate_button("hud-next-lvl", "▶", PlateKind::Secondary, false)
                        .w(px(24.0))
                        .h(px(32.0))
                        .px_0()
                        .text_size(px(theme::T11))
                        .opacity(if has_next { 1.0 } else { 0.32 })
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.navigate_next_level(window, cx);
                        })),
                )
                .child(
                    div()
                        .v_flex()
                        .justify_center()
                        .gap(px(1.0))
                        .pl_1()
                        .child(
                            div()
                                .font_family(theme::FONT_MONO)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(theme::T11))
                                .text_color(rgb(theme::INK_3))
                                .whitespace_nowrap()
                                .child(kicker),
                        )
                        .child(
                            div()
                                .font_family(theme::FONT_DISPLAY)
                                .font_weight(FontWeight::BOLD)
                                .text_size(px(codename_size))
                                .line_height(px(codename_size + 2.0))
                                .text_color(rgb(theme::INK))
                                .whitespace_nowrap()
                                .child(codename),
                        ),
                ),
        )
        // Center block: full wrapping 1-sentence goal (or live payoff caption) + BRIEF button
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_flex()
                .items_center()
                .gap_3()
                .px_3()
                .border_l_1()
                .border_r_1()
                .border_color(rgb(theme::STEEL_500))
                .h(px(52.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(theme::T15))
                        .line_height(px(20.0))
                        .font_weight(if payoff_caption.is_some() {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if payoff_caption.is_some() {
                            rgb(theme::AMBER)
                        } else {
                            rgb(theme::INK)
                        })
                        .child(payoff_caption.unwrap_or_else(|| goal.into())),
                )
                .child(
                    materials::plate_button(
                        "hud-brief-btn",
                        "BRIEF",
                        PlateKind::Secondary,
                        brief_open,
                    )
                    .h(px(28.0))
                    .px_2p5()
                    .text_size(px(theme::T13))
                    .border_color(if brief_open {
                        rgb(theme::AMBER)
                    } else {
                        rgb(theme::STEEL_500)
                    })
                    .tooltip(|window, cx| {
                        build_plate_tooltip("Mission brief and hints (?)".into(), window, cx)
                    })
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.toggle_brief(cx);
                    })),
                ),
        )
        // Right block: live checks bar-graph + TEST CIRCUIT primary button
        .child(
            div()
                .h_flex()
                .items_center()
                .gap_3()
                .flex_shrink_0()
                .child(
                    div()
                        .v_flex()
                        .items_end()
                        .justify_center()
                        .gap(px(4.0))
                        .child(render_checks_bar(passed, total, last_failed))
                        .child(
                            div()
                                .font_family(theme::FONT_MONO)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(theme::T11))
                                .text_color(if all_checks_pass {
                                    rgb(theme::SIG_ONE)
                                } else if last_failed {
                                    rgb(theme::SIG_X)
                                } else {
                                    rgb(theme::INK_3)
                                })
                                .whitespace_nowrap()
                                .child(checks_label),
                        ),
                )
                .child(test_btn),
        )
        .into_any_element()
}

/// Human label and shortcut keycap for each bench mode position.
fn bench_mode_meta(mode: BenchMode) -> (&'static str, &'static str, &'static str) {
    match mode {
        BenchMode::Build => ("mode-btn-build", "BUILD", "⌘1"),
        BenchMode::VerilogHw => ("mode-btn-vhw", "VERILOG -> HARDWARE", "⌘2"),
        BenchMode::Firmware => ("mode-btn-fw", "FIRMWARE", "⌘3"),
    }
}

/// Render the 40px Bench-Mode Selector strip docked above the board column.
pub fn render_mode_selector(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let active_mode = app.controller.bench_mode;
    let modes = app.controller.allowed_bench_modes();

    let code_open = app.code_layout != CodeSplitMode::Hidden;
    let code_unlocked = app.controller.is_code_unlocked();
    let wave_open = app.active_popout == Some(PopoutPanel::Waveform);
    let die_open = app.active_popout == Some(PopoutPanel::AsicDie);
    let insp_open = app.active_popout == Some(PopoutPanel::Inspector);
    let map_open = app.active_popout == Some(PopoutPanel::Map);
    let show_wave = app.controller.is_waveform_unlocked() || wave_open;
    let show_die = app.controller.is_asic_unlocked() || die_open;
    let show_insp = app.controller.is_inspector_unlocked() || insp_open;

    let mut mode_row = div().h_flex().items_center().gap_1p5();

    for (mode, lock_reason) in modes {
        let (id, label, shortcut) = bench_mode_meta(mode);
        let selected = active_mode == mode;
        let locked = lock_reason.is_some();

        let btn = div()
            .id(id)
            .relative()
            .h_flex()
            .items_center()
            .justify_center()
            .gap_1p5()
            .h(px(32.0))
            .px_3()
            .rounded(px(3.0))
            .cursor(CursorStyle::Arrow)
            .bg(if selected {
                rgb(theme::STEEL_950)
            } else if locked {
                rgb(theme::STEEL_900)
            } else {
                rgb(theme::STEEL_700)
            })
            .border_1()
            .border_color(if selected {
                rgb(theme::STEEL_500)
            } else {
                rgb(theme::STEEL_600)
            })
            .opacity(if locked { 0.55 } else { 1.0 })
            .when(!selected && !locked, |el| {
                el.hover(|s| {
                    s.bg(rgb(theme::STEEL_600))
                        .border_color(rgb(theme::STEEL_RIM_HI))
                })
            })
            .when(selected, |el| {
                // 3px amber light bar along the top edge of the selected plate
                el.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(3.0))
                        .bg(rgb(theme::AMBER)),
                )
            })
            .when(locked, |el| el.child(render_padlock_glyph(theme::INK_3)))
            .child(
                div()
                    .font_family(theme::FONT_DISPLAY)
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(theme::T13))
                    .text_color(if selected {
                        rgb(theme::INK)
                    } else if locked {
                        rgb(theme::INK_3)
                    } else {
                        rgb(theme::INK_2)
                    })
                    .whitespace_nowrap()
                    .child(label),
            )
            .child(
                div()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(theme::T11))
                    .text_color(rgb(theme::INK_3))
                    .whitespace_nowrap()
                    .child(shortcut),
            )
            .when_some(lock_reason, |el, reason| {
                el.tooltip(move |window, cx| build_plate_tooltip(reason.into(), window, cx))
            })
            .on_click(cx.listener(move |app, _, window, cx| {
                app.switch_bench_mode(mode, window, cx);
            }));

        mode_row = mode_row.child(btn);
    }

    let util_btn = |id: &'static str, label: &'static str, active: bool| {
        materials::plate_button(id, label, PlateKind::Ghost, active)
            .h(px(26.0))
            .px_2()
            .text_size(px(theme::T11))
            .border_color(if active {
                rgb(theme::AMBER)
            } else {
                rgb(theme::STEEL_500)
            })
    };

    div()
        .h_flex()
        .items_center()
        .justify_between()
        .w_full()
        .h(px(MODE_STRIP_HEIGHT))
        .px_3()
        .gap_2()
        .bg(rgb(theme::STEEL_900))
        .border_b_1()
        .border_color(rgb(theme::STEEL_500))
        .child(mode_row)
        .child(
            div()
                .h_flex()
                .items_center()
                .gap_1()
                .flex_shrink_0()
                .child(
                    util_btn(
                        "mode-util-code",
                        if code_unlocked || code_open {
                            "CODE"
                        } else {
                            "</>"
                        },
                        code_open,
                    )
                    .opacity(if code_unlocked || code_open { 1.0 } else { 0.6 })
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.toggle_code_split(cx);
                    })),
                )
                .when(show_wave, |row| {
                    row.child(
                        util_btn("mode-util-wave", "WAVE", wave_open).on_click(cx.listener(
                            |app, _, _, cx| {
                                app.toggle_popout(PopoutPanel::Waveform, cx);
                            },
                        )),
                    )
                })
                .when(show_die, |row| {
                    row.child(
                        util_btn("mode-util-die", "DIE", die_open).on_click(cx.listener(
                            |app, _, _, cx| {
                                app.toggle_popout(PopoutPanel::AsicDie, cx);
                            },
                        )),
                    )
                })
                .when(show_insp, |row| {
                    row.child(util_btn("mode-util-insp", "INSPECT", insp_open).on_click(
                        cx.listener(|app, _, _, cx| {
                            app.toggle_popout(PopoutPanel::Inspector, cx);
                        }),
                    ))
                })
                .child(
                    util_btn("mode-util-map", "MAP", map_open).on_click(cx.listener(
                        |app, _, _, cx| {
                            app.toggle_popout(PopoutPanel::Map, cx);
                        },
                    )),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn bench_mode_meta_covers_all_positions() {
        assert_eq!(bench_mode_meta(BenchMode::Build).1, "BUILD");
        assert_eq!(
            bench_mode_meta(BenchMode::VerilogHw).1,
            "VERILOG -> HARDWARE"
        );
        assert_eq!(bench_mode_meta(BenchMode::Firmware).1, "FIRMWARE");
    }

    #[::core::prelude::v1::test]
    fn mission_bar_height_matches_contract() {
        assert_eq!(HEIGHT, 72.0);
        assert_eq!(MODE_STRIP_HEIGHT, 40.0);
    }
}
