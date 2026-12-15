//! Live payoff sequence and avionics Mission Plate (Phase 6 missions slot).
//!
//! When a player passes verification, `on_verify_result` plays the mission's scripted test
//! sequence directly on the live circuit so the player watches traces sweep and the machine
//! react in real time, then drops the chamfered metallic Mission Plate.

use crate::app::{BitLevelApp, CodeSplitMode};
use crate::controller::{BenchMode, EditorTab, GameController};
use crate::materials::{self, Elevation, LampState, PlateKind};
use crate::theme;
use bitlevel_core::{LevelId, LogicVec, Medal, NetlistHash, TierId, VerificationReport};
use bitlevel_curriculum::{PayoffStep, VerificationSpec};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

type LastPayoffKey = Option<(LevelId, Option<NetlistHash>)>;

/// Tracks the last circuit that completed a payoff run so a repeat TEST skips straight to the plate.
static LAST_PLAYED_PAYOFF: OnceLock<Mutex<LastPayoffKey>> = OnceLock::new();

fn last_played_store() -> &'static Mutex<LastPayoffKey> {
    LAST_PLAYED_PAYOFF.get_or_init(|| Mutex::new(None))
}

fn reduce_motion_enabled() -> bool {
    std::env::var("BITLEVEL_REDUCE_MOTION")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

/// A payoff script playing on the live board after a passing TEST.
#[derive(Debug, Clone)]
pub struct PayoffRun {
    pub step: usize,
    pub started: Instant,
    pub script: Vec<PayoffStep>,
    pub plate_visible: bool,
}

/// Called by `BitLevelApp::run_verify` with every verification result.
pub fn on_verify_result(
    app: &mut BitLevelApp,
    report: &VerificationReport,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) {
    if !report.passed {
        app.payoff = None;
        app.show_victory_stamp = false;
        cx.notify();
        return;
    }

    app.coachmark_dismissed = true;
    app.status_banner = None;
    app.show_victory_stamp = true;

    let level_id = app.controller.active_level_id.clone();
    let net_hash = app.controller.netlist_hash;
    let already_played = last_played_store()
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .is_some_and(|(id, h)| id == level_id && h == net_hash);

    let script = build_payoff_script(&app.controller);
    let skip_to_plate = already_played || reduce_motion_enabled() || script.is_empty();

    if let Ok(mut guard) = last_played_store().lock() {
        *guard = Some((level_id, net_hash));
    }

    let started = Instant::now();
    if skip_to_plate {
        app.payoff = Some(PayoffRun {
            step: script.len().saturating_sub(1),
            started,
            script,
            plate_visible: true,
        });
        cx.notify();
        return;
    }

    // Apply step 0 immediately so the board and machine respond on the first frame.
    if let Some(first) = script.first() {
        apply_payoff_step(&mut app.controller, first);
    }

    app.payoff = Some(PayoffRun {
        step: 0,
        started,
        script: script.clone(),
        plate_visible: false,
    });
    cx.notify();

    // Advance the live payoff steps on a timer without requiring idle polling.
    cx.spawn_in(window, async move |this, cx| {
        let mut idx = 0usize;
        while idx < script.len() {
            let hold_ms = u64::from(script[idx].hold_ms.clamp(350, 1600));
            cx.background_executor()
                .timer(Duration::from_millis(hold_ms))
                .await;

            let next_idx = idx + 1;
            let keep_running = cx
                .update(|_window, cx| {
                    this.update(cx, |app, cx| {
                        if !app.show_victory_stamp {
                            app.payoff = None;
                            return false;
                        }
                        let Some(run) = app.payoff.as_mut() else {
                            return false;
                        };
                        if run.started != started || run.plate_visible {
                            return false;
                        }

                        if next_idx < run.script.len() {
                            run.step = next_idx;
                            let step_copy = run.script[next_idx].clone();
                            apply_payoff_step(&mut app.controller, &step_copy);
                            cx.notify();
                            true
                        } else {
                            run.plate_visible = true;
                            cx.notify();
                            false
                        }
                    })
                    .unwrap_or(false)
                })
                .unwrap_or(false);

            if !keep_running {
                break;
            }
            idx = next_idx;
        }
    })
    .detach();
}

/// Overlay for the payoff run and mission plate; `None` when nothing is showing.
pub fn render(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Option<AnyElement> {
    if !app.show_victory_stamp {
        if app.payoff.is_some() {
            app.payoff = None;
        }
        return None;
    }

    let report = app
        .controller
        .last_verification
        .as_ref()
        .filter(|r| r.passed)?
        .clone();

    let run = match app.payoff.as_ref() {
        Some(r) => r.clone(),
        None => PayoffRun {
            step: 0,
            started: Instant::now(),
            script: Vec::new(),
            plate_visible: true,
        },
    };

    if !run.plate_visible {
        return Some(render_payoff_banner(&run, cx));
    }

    // Slide-down animation over MOTION_PANEL when the plate first appears.
    let elapsed_ms = run.started.elapsed().as_secs_f32() * 1000.0;
    let total_script_ms: f32 = run
        .script
        .iter()
        .map(|s| s.hold_ms.clamp(350, 1600) as f32)
        .sum();
    let plate_age_ms = (elapsed_ms - total_script_ms).max(0.0);
    let anim_ms = theme::MOTION_PANEL.as_secs_f32() * 1000.0;
    let t = if reduce_motion_enabled() || anim_ms <= 0.0 {
        1.0
    } else {
        let raw = (plate_age_ms / anim_ms).clamp(0.0, 1.0);
        if raw < 1.0 {
            window.request_animation_frame();
        }
        theme::ease_out_cubic(raw)
    };

    Some(render_mission_plate(app, &report, t, cx))
}

/// Skip or dismiss the payoff on `Esc`. Returns `true` when the key was consumed.
pub fn handle_escape(app: &mut BitLevelApp, cx: &mut Context<BitLevelApp>) -> bool {
    if !app.show_victory_stamp {
        app.payoff = None;
        return false;
    }

    if let Some(run) = app.payoff.as_mut()
        && !run.plate_visible
    {
        run.plate_visible = true;
        cx.notify();
        return true;
    }

    app.payoff = None;
    app.show_victory_stamp = false;
    cx.notify();
    true
}

/// Live caption for the mission bar goal slot while a payoff run plays.
pub fn caption(app: &BitLevelApp) -> Option<SharedString> {
    if !app.show_victory_stamp {
        return None;
    }
    let run = app.payoff.as_ref()?;
    if run.plate_visible {
        return None;
    }
    run.script
        .get(run.step)
        .map(|s| SharedString::from(s.caption.clone()))
}

// ---------------------------------------------------------------------------
// Script construction & circuit execution
// ---------------------------------------------------------------------------

/// Build the payoff steps using the active mission or the level verification vectors.
pub(crate) fn build_payoff_script(controller: &GameController) -> Vec<PayoffStep> {
    if let Some(mission) = &controller.active_mission
        && !mission.payoff.is_empty()
    {
        return mission.payoff.clone();
    }

    let Some(level) = controller.active_level() else {
        return Vec::new();
    };

    let (vectors, default_edges) = match &level.verification_spec {
        VerificationSpec::TruthTable { vectors, .. } => (vectors.as_slice(), 0u32),
        VerificationSpec::Sequential { vectors, .. } => (vectors.as_slice(), 1u32),
        VerificationSpec::VerilogRtl { vectors, .. } => {
            let has_clk = level.ports.iter().any(|p| p.name == "clk");
            (vectors.as_slice(), u32::from(has_clk))
        }
        VerificationSpec::Bl16Program { .. } | VerificationSpec::ProtocolAsic { .. } => {
            return Vec::new();
        }
    };

    vectors
        .iter()
        .take(6)
        .map(|v| {
            let inputs = v
                .inputs
                .iter()
                .map(|(k, lv)| (k.clone(), lv.to_u128().unwrap_or(0) as u64))
                .collect();
            let raw_caption = format!("Check {}", v.label);
            let caption: String = raw_caption.chars().take(48).collect();
            PayoffStep {
                inputs,
                clock_edges: default_edges,
                hold_ms: 850,
                caption,
            }
        })
        .collect()
}

/// Drive a single payoff step into the player's live circuit and advance any requested clock edges.
fn apply_payoff_step(controller: &mut GameController, step: &PayoffStep) {
    let port_widths: Vec<(String, usize)> = controller
        .active_level()
        .map(|l| l.ports.iter().map(|p| (p.name.clone(), p.width)).collect())
        .unwrap_or_default();

    for (port, val) in &step.inputs {
        let width = port_widths
            .iter()
            .find(|(name, _)| name == port)
            .map(|(_, w)| *w)
            .unwrap_or(1)
            .max(1);
        controller.set_input_value(port, LogicVec::from_u64(*val, width));
    }

    for _ in 0..step.clock_edges {
        controller.step_clock();
    }
}

// ---------------------------------------------------------------------------
// Live Payoff Run Strip (transparent click-to-skip over active bench)
// ---------------------------------------------------------------------------

fn render_payoff_banner(run: &PayoffRun, cx: &mut Context<BitLevelApp>) -> AnyElement {
    let total = run.script.len().max(1);
    let current = (run.step + 1).min(total);
    let step_caption = run
        .script
        .get(run.step)
        .map(|s| s.caption.clone())
        .unwrap_or_else(|| "Running live bench drill.".to_string());

    div()
        .id("payoff-run-catcher")
        .absolute()
        .inset_0()
        .flex()
        .items_start()
        .justify_center()
        .pt(px(10.0))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|app, _, _, cx| {
                if let Some(r) = app.payoff.as_mut() {
                    r.plate_visible = true;
                    cx.notify();
                }
            }),
        )
        .child(
            materials::panel(Elevation::Floating)
                .id("payoff-run-banner")
                .h_flex()
                .items_center()
                .gap_3()
                .px_4()
                .py_2()
                .bg(linear_gradient(
                    180.0,
                    linear_color_stop(rgb(theme::STEEL_700), 0.0),
                    linear_color_stop(rgb(theme::STEEL_800), 1.0),
                ))
                .border_1()
                .border_color(rgb(theme::AMBER))
                .shadow(vec![
                    BoxShadow {
                        color: theme::rgba_hex(theme::SHADOW_INK, 0.85).into(),
                        offset: point(px(0.0), px(2.0)),
                        blur_radius: px(0.0),
                        spread_radius: px(0.0),
                        inset: false,
                    },
                    BoxShadow {
                        color: theme::rgba_hex(theme::SHADOW_INK, 0.60).into(),
                        offset: point(px(0.0), px(12.0)),
                        blur_radius: px(28.0),
                        spread_radius: px(0.0),
                        inset: false,
                    },
                ])
                .child(materials::annunciator(
                    format!("LIVE {current}/{total}"),
                    LampState::Amber,
                    80.0,
                    24.0,
                ))
                .child(
                    div()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(theme::T13))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme::INK))
                        .child(step_caption),
                )
                .child(materials::bar_graph(total, current, LampState::Green))
                .child(
                    materials::plate_button("payoff-skip-btn", "SKIP", PlateKind::Ghost, false)
                        .on_click(cx.listener(|app, _, _, cx| {
                            if let Some(r) = app.payoff.as_mut() {
                                r.plate_visible = true;
                                cx.notify();
                            }
                        })),
                ),
        )
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Chamfered Metallic Avionics Mission Plate
// ---------------------------------------------------------------------------

fn render_mission_plate(
    app: &BitLevelApp,
    report: &VerificationReport,
    slide_t: f32,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let has_next = app.next_level_id().is_some();
    let level = app.controller.active_level();
    let level_id_str = app.controller.active_level_id.0.clone();
    let codename = app
        .controller
        .active_mission
        .as_ref()
        .map(|m| m.codename.clone())
        .or_else(|| level.map(|l| l.title.to_uppercase()))
        .unwrap_or_else(|| "BENCH SANDBOX".to_string());
    let next_hook = app
        .controller
        .active_mission
        .as_ref()
        .and_then(|m| m.next_hook.clone());
    let xp = level.map(|l| l.xp_reward).unwrap_or(0);
    let par_gates = level.and_then(|l| l.medals.par_gates.or(l.medals.par_cells));
    let unlocks: Vec<String> = level
        .map(|l| l.unlocks_components.clone())
        .unwrap_or_default();

    let is_tier1_verilog_eligible = level.is_some_and(|l| {
        l.tier == TierId::Tier1Logic
            || matches!(l.verification_spec, VerificationSpec::TruthTable { .. })
    }) && app.controller.bench_mode != BenchMode::VerilogHw;

    let m = &report.metrics;
    let delay_ps = m.propagation_delay.saturating_mul(18);
    let top_offset = -24.0 + 36.0 * slide_t;

    let gates_value = match par_gates {
        Some(par) => format!("{} / PAR {}", m.gate_count, par),
        None => format!("{}", m.gate_count),
    };

    // Decorative corner screw + chamfer accent header bar painted in canvas.
    let screw_overlay = canvas(
        |_, _, _| {},
        move |bounds, _, window, _cx| {
            let x0 = bounds.origin.x.as_f32();
            let y0 = bounds.origin.y.as_f32();
            let w = bounds.size.width.as_f32();
            let h = bounds.size.height.as_f32();
            let inset = 9.0;
            materials::paint_hex_screw(window, point(px(x0 + inset), px(y0 + inset)), 7.0);
            materials::paint_hex_screw(window, point(px(x0 + w - inset), px(y0 + inset)), 7.0);
            materials::paint_hex_screw(window, point(px(x0 + inset), px(y0 + h - inset)), 7.0);
            materials::paint_hex_screw(
                window,
                point(px(x0 + w - inset), px(y0 + h - inset)),
                7.0,
            );
        },
    )
    .absolute()
    .inset_0();

    div()
        .id("mission-plate-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_start()
        .justify_center()
        .bg(theme::rgba_hex(theme::STEEL_950, 0.42))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|app, _, _, cx| {
                app.payoff = None;
                app.show_victory_stamp = false;
                cx.notify();
            }),
        )
        .child(
            materials::panel(Elevation::Floating)
                .id("mission-plate-chassis")
                .relative()
                .v_flex()
                .mt(px(top_offset))
                .w(px(520.0))
                .overflow_hidden()
                .bg(linear_gradient(
                    180.0,
                    linear_color_stop(rgb(theme::STEEL_700), 0.0),
                    linear_color_stop(rgb(theme::STEEL_800), 1.0),
                ))
                .border_1()
                .border_color(rgb(theme::STEEL_RIM_HI))
                .shadow(vec![
                    BoxShadow {
                        color: theme::rgba_hex(theme::SHADOW_INK, 0.95).into(),
                        offset: point(px(0.0), px(2.0)),
                        blur_radius: px(0.0),
                        spread_radius: px(0.0),
                        inset: false,
                    },
                    BoxShadow {
                        color: theme::rgba_hex(theme::SHADOW_INK, 0.65).into(),
                        offset: point(px(0.0), px(16.0)),
                        blur_radius: px(36.0),
                        spread_radius: px(0.0),
                        inset: false,
                    },
                ])
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                // 3px top phosphor pass rail
                .child(
                    div()
                        .w_full()
                        .h(px(3.0))
                        .bg(linear_gradient(
                            90.0,
                            linear_color_stop(rgb(theme::LAMP_GREEN_BOT), 0.0),
                            linear_color_stop(rgb(theme::LAMP_GREEN_TOP), 1.0),
                        )),
                )
                .child(screw_overlay)
                .child(
                    div()
                        .v_flex()
                        .p_5()
                        .gap_4()
                        // Header: mission patch + title + XP plate
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .v_flex()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .font_family(theme::FONT_MONO)
                                                .text_size(px(theme::T11))
                                                .text_color(rgb(theme::INK_3))
                                                .child(format!(
                                                    "MISSION {level_id_str} · {codename}"
                                                )),
                                        )
                                        .child(
                                            div()
                                                .font_family(theme::FONT_DISPLAY)
                                                .text_size(px(theme::T28))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(theme::SIG_ONE))
                                                .child("MISSION COMPLETE"),
                                        ),
                                )
                                .child(materials::annunciator(
                                    format!("+{xp} XP"),
                                    LampState::Amber,
                                    82.0,
                                    28.0,
                                )),
                        )
                        // Stamped metallic medal plates
                        .when(!report.earned_medals.is_empty(), |col| {
                            col.child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .children(report.earned_medals.iter().map(|medal| {
                                        render_medal_plate(*medal)
                                    })),
                            )
                        })
                        // Telemetry readout bay
                        .child(
                            materials::well()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .px_4()
                                .py_3()
                                .child(telemetry_cell("GATES", gates_value, theme::INK))
                                .child(vertical_rule())
                                .child(telemetry_cell(
                                    "DELAY",
                                    format!("{delay_ps} ps"),
                                    theme::INK,
                                ))
                                .child(vertical_rule())
                                .child(telemetry_cell(
                                    "CELLS",
                                    format!("{}", m.standard_cells),
                                    theme::INK,
                                ))
                                .child(vertical_rule())
                                .child(telemetry_cell(
                                    "CHECKS",
                                    format!("{}/{}", report.passed_tests, report.total_tests),
                                    theme::SIG_ONE,
                                )),
                        )
                        // Unlock card + next mission hook
                        .when(!unlocks.is_empty() || next_hook.is_some(), |col| {
                            let unlock_label = unlocks
                                .iter()
                                .map(|u| u.to_uppercase())
                                .collect::<Vec<_>>()
                                .join(" · ");
                            col.child(
                                materials::well()
                                    .v_flex()
                                    .gap_1p5()
                                    .px_3()
                                    .py_2p5()
                                    .when(!unlocks.is_empty(), |box_el| {
                                        box_el.child(
                                            div()
                                                .h_flex()
                                                .items_center()
                                                .gap_2()
                                                .child(materials::annunciator(
                                                    "PARTS BAY",
                                                    LampState::Green,
                                                    82.0,
                                                    20.0,
                                                ))
                                                .child(
                                                    div()
                                                        .font_family(theme::FONT_DISPLAY)
                                                        .text_size(px(theme::T15))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(rgb(theme::INK))
                                                        .child(format!(
                                                            "{unlock_label} added to inventory."
                                                        )),
                                                ),
                                        )
                                    })
                                    .when_some(next_hook, |box_el, hook| {
                                        box_el.child(
                                            div()
                                                .text_size(px(theme::T13))
                                                .text_color(rgb(theme::INK_2))
                                                .child(hook),
                                        )
                                    }),
                            )
                        })
                        // Action plates
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .pt_1()
                                .child(
                                    materials::plate_button(
                                        "plate-keep-building",
                                        "KEEP BUILDING",
                                        PlateKind::Secondary,
                                        false,
                                    )
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.payoff = None;
                                        app.show_victory_stamp = false;
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap_2()
                                        .when(is_tier1_verilog_eligible, |row| {
                                            row.child(
                                                materials::plate_button(
                                                    "plate-replay-verilog",
                                                    "REPLAY IN VERILOG",
                                                    PlateKind::Secondary,
                                                    false,
                                                )
                                                .on_click(cx.listener(|app, _, _, cx| {
                                                    app.payoff = None;
                                                    app.show_victory_stamp = false;
                                                    app.controller
                                                        .set_bench_mode(BenchMode::VerilogHw);
                                                    app.controller.active_tab = EditorTab::Verilog;
                                                    if app.code_layout == CodeSplitMode::Hidden {
                                                        app.code_layout = CodeSplitMode::Split;
                                                    }
                                                    cx.notify();
                                                })),
                                            )
                                        })
                                        .when(has_next, |row| {
                                            row.child(
                                                materials::plate_button(
                                                    "plate-next-mission",
                                                    "NEXT MISSION",
                                                    PlateKind::Primary,
                                                    false,
                                                )
                                                .on_click(cx.listener(|app, _, window, cx| {
                                                    app.payoff = None;
                                                    app.show_victory_stamp = false;
                                                    app.navigate_next_level(window, cx);
                                                })),
                                            )
                                        }),
                                ),
                        ),
                ),
        )
        .into_any_element()
}

fn telemetry_cell(label: &'static str, value: String, value_hex: u32) -> Div {
    div()
        .v_flex()
        .items_center()
        .gap_0p5()
        .child(
            div()
                .font_family(theme::FONT_MONO)
                .text_size(px(theme::T11))
                .text_color(rgb(theme::INK_3))
                .child(label),
        )
        .child(
            div()
                .font_family(theme::FONT_MONO)
                .text_size(px(theme::T15))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(value_hex))
                .child(value),
        )
}

fn vertical_rule() -> Div {
    div().w(px(1.0)).h(px(28.0)).bg(rgb(theme::STEEL_500))
}

fn render_medal_plate(medal: Medal) -> Div {
    let (label, top_hex, bot_hex) = match medal {
        Medal::Cleared => ("CLEARED", 0xDF945A, theme::MEDAL_BRONZE),
        Medal::EfficiencyStar => ("EFFICIENCY", 0xE2E6EE, theme::MEDAL_SILVER),
        Medal::SpeedStar => ("SPEED", 0xFFD46A, theme::MEDAL_GOLD),
        Medal::ArchitectCrown => ("ARCHITECT", theme::LAMP_GREEN_TOP, theme::LAMP_GREEN_BOT),
    };

    div()
        .h_flex()
        .items_center()
        .justify_center()
        .h(px(24.0))
        .px_2p5()
        .rounded(px(2.0))
        .bg(linear_gradient(
            180.0,
            linear_color_stop(rgb(top_hex), 0.0),
            linear_color_stop(rgb(bot_hex), 1.0),
        ))
        .border_1()
        .border_color(rgb(top_hex))
        .font_family(theme::FONT_DISPLAY)
        .font_weight(FontWeight::BOLD)
        .text_size(px(theme::T11))
        .text_color(rgb(theme::STEEL_950))
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitlevel_curriculum::ProgressStore;

    #[::core::prelude::v1::test]
    fn fallback_payoff_script_builds_from_level_vectors() {
        let tmp = std::env::temp_dir().join("bitlevel_payoff_test.json");
        let ctrl = GameController::with_progress_store(ProgressStore::at_path(tmp));
        let steps = build_payoff_script(&ctrl);
        assert!(!steps.is_empty(), "1.01 should always yield payoff steps");
        for step in &steps {
            assert!(step.caption.chars().count() <= 48);
            assert!(step.hold_ms >= 350);
        }
    }
}
