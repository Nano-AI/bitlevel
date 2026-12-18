//! What happens after Test.
//!
//! Pass: the mission's scenario plays on the live circuit (the board and its machine react step by
//! step), then a short, flat success card: medal, one sentence on why this matters in real hardware,
//! and "Next mission →" (Enter). Fail: the first failing row is applied to the board so the machine
//! shows it, and one plain sentence says what went wrong. The player stays on the board.

use crate::app::BitLevelApp;
use crate::contraptions::sentence_case;
use crate::controller::{BenchMode, GameController};
use crate::theme::{self, FocusRing as _};
use bitlevel_core::{LevelId, LogicVec, Medal, NetlistHash, TierId, VerificationReport};
use bitlevel_curriculum::{PayoffStep, VerificationSpec};
use gpui_kit::component::{FocusTrapElement as _, StyledExt as _};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

type CircuitKey = (LevelId, Option<NetlistHash>);

/// Last circuit that completed a payoff run, so a repeat Test skips straight to the card.
static LAST_PLAYED_PAYOFF: OnceLock<Mutex<Option<CircuitKey>>> = OnceLock::new();
/// Plain-words failure for the circuit that last failed; hidden once the circuit changes.
static FAIL_NOTE: OnceLock<Mutex<Option<(CircuitKey, String)>>> = OnceLock::new();

/// Scenario steps are brief: the point is to see the machine work, not to wait.
const STEP_HOLD_MS: (u32, u32) = (350, 650);
/// Medal pop after the card lands (card itself takes `MOTION_PANEL`). Card + medal < 1.2 s.
const MEDAL_POP: Duration = Duration::from_millis(320);

fn hold_ms(step: &PayoffStep) -> u32 {
    step.hold_ms.clamp(STEP_HOLD_MS.0, STEP_HOLD_MS.1)
}

fn circuit_key(controller: &GameController) -> CircuitKey {
    (controller.active_level_id.clone(), controller.netlist_hash)
}

fn fail_note() -> std::sync::MutexGuard<'static, Option<(CircuitKey, String)>> {
    FAIL_NOTE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// A payoff script playing on the live board after a passing Test.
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
        let note = failure_sentence(&mut app.controller, report);
        *fail_note() = note.map(|n| (circuit_key(&app.controller), n));
        cx.notify();
        return;
    }

    *fail_note() = None;
    app.coachmark_dismissed = true;
    app.status_banner = None;
    app.show_victory_stamp = true;

    let key = circuit_key(&app.controller);
    let already_played = LAST_PLAYED_PAYOFF
        .get_or_init(Default::default)
        .lock()
        .map(|mut g| g.replace(key.clone()) == Some(key))
        .unwrap_or(false);

    let script = build_payoff_script(&app.controller);
    let started = Instant::now();
    if already_played || theme::reduce_motion() || script.is_empty() {
        app.payoff = Some(PayoffRun {
            step: script.len().saturating_sub(1),
            started,
            script,
            plate_visible: true,
        });
        cx.notify();
        return;
    }

    // Step 0 lands immediately so the board and machine respond on the first frame.
    apply_payoff_step(&mut app.controller, &script[0]);
    app.payoff = Some(PayoffRun {
        step: 0,
        started,
        script: script.clone(),
        plate_visible: false,
    });
    cx.notify();

    cx.spawn_in(window, async move |this, cx| {
        let mut idx = 0usize;
        while idx < script.len() {
            cx.background_executor()
                .timer(Duration::from_millis(u64::from(hold_ms(&script[idx]))))
                .await;
            let next = idx + 1;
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
                        if next < run.script.len() {
                            run.step = next;
                            let step = run.script[next].clone();
                            apply_payoff_step(&mut app.controller, &step);
                        } else {
                            run.plate_visible = true;
                        }
                        cx.notify();
                        next < run.script.len()
                    })
                    .unwrap_or(false)
                })
                .unwrap_or(false);
            if !keep_running {
                break;
            }
            idx = next;
        }
    })
    .detach();
}

/// Overlay for the scenario run, the success card, or the failure note; `None` when nothing shows.
pub fn render(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Option<AnyElement> {
    if !app.show_victory_stamp {
        app.payoff = None;
        return render_failure_note(app, cx);
    }

    let report = app
        .controller
        .last_verification
        .as_ref()
        .filter(|r| r.passed)?
        .clone();

    let run = app.payoff.clone().unwrap_or(PayoffRun {
        step: 0,
        started: Instant::now(),
        script: Vec::new(),
        plate_visible: true,
    });

    if !run.plate_visible {
        return Some(render_run_strip(&run, cx));
    }

    let script_ms: u32 = run.script.iter().map(hold_ms).sum();
    let age = run
        .started
        .elapsed()
        .saturating_sub(Duration::from_millis(u64::from(script_ms)));
    let progress = |d: Duration| {
        if theme::reduce_motion() {
            1.0
        } else {
            theme::ease_out_cubic((age.as_secs_f32() / d.as_secs_f32()).clamp(0.0, 1.0))
        }
    };
    let card_t = progress(theme::MOTION_PANEL);
    let medal_t = progress(theme::MOTION_PANEL + MEDAL_POP);
    if medal_t < 1.0 {
        window.request_animation_frame();
    }

    Some(render_success_card(app, &report, card_t, medal_t, window, cx))
}

/// Esc skips the scenario, closes the card, or dismisses the failure note. `true` when consumed.
pub fn handle_escape(app: &mut BitLevelApp, cx: &mut Context<BitLevelApp>) -> bool {
    if !app.show_victory_stamp {
        app.payoff = None;
        if visible_fail_note(app).is_none() {
            return false;
        }
        *fail_note() = None;
        cx.notify();
        return true;
    }
    if let Some(run) = app.payoff.as_mut()
        && !run.plate_visible
    {
        run.plate_visible = true;
        cx.notify();
        return true;
    }
    close_card(app, cx);
    true
}

/// Live caption for the mission bar goal slot while the scenario plays.
pub fn caption(app: &BitLevelApp) -> Option<SharedString> {
    if !app.show_victory_stamp {
        return None;
    }
    let run = app.payoff.as_ref().filter(|r| !r.plate_visible)?;
    run.script
        .get(run.step)
        .map(|s| SharedString::from(s.caption.clone()))
}

fn close_card(app: &mut BitLevelApp, cx: &mut Context<BitLevelApp>) {
    app.payoff = None;
    app.show_victory_stamp = false;
    cx.notify();
}

// ---------------------------------------------------------------------------
// Scenario script
// ---------------------------------------------------------------------------

/// The mission's authored scenario, else up to six of the level's test vectors.
pub(crate) fn build_payoff_script(controller: &GameController) -> Vec<PayoffStep> {
    if let Some(mission) = &controller.active_mission
        && !mission.payoff.is_empty()
    {
        return mission.payoff.clone();
    }
    let Some(level) = controller.active_level() else {
        return Vec::new();
    };
    let (vectors, edges) = match &level.verification_spec {
        VerificationSpec::TruthTable { vectors, .. } => (vectors.as_slice(), 0u32),
        VerificationSpec::Sequential { vectors, .. } => (vectors.as_slice(), 1u32),
        VerificationSpec::VerilogRtl { vectors, .. } => (
            vectors.as_slice(),
            u32::from(level.ports.iter().any(|p| p.name == "clk")),
        ),
        VerificationSpec::Bl16Program { .. }
        | VerificationSpec::ProtocolAsic { .. }
        | VerificationSpec::Rv32Core { .. } => {
            return Vec::new();
        }
    };
    vectors
        .iter()
        .take(6)
        .map(|v| PayoffStep {
            inputs: v
                .inputs
                .iter()
                .map(|(k, lv)| (k.clone(), lv.to_u128().unwrap_or(0) as u64))
                .collect(),
            clock_edges: edges,
            hold_ms: STEP_HOLD_MS.1,
            caption: format!("Check {}", v.label).chars().take(48).collect(),
        })
        .collect()
}

fn apply_payoff_step(controller: &mut GameController, step: &PayoffStep) {
    for (port, val) in &step.inputs {
        let width = controller
            .active_level()
            .and_then(|l| l.ports.iter().find(|p| &p.name == port).map(|p| p.width))
            .unwrap_or(1)
            .max(1);
        controller.set_input_value(port, LogicVec::from_u64(*val, width));
    }
    for _ in 0..step.clock_edges {
        controller.step_clock();
    }
}

// ---------------------------------------------------------------------------
// Failure: first failing row, in plain words, shown live on the board
// ---------------------------------------------------------------------------

/// "When Hatch shut is 0, Ajar should be 1, but it's 0." Also drives that row's inputs into the
/// live circuit so the board and its machine show the failing case. Combinational tests only.
fn failure_sentence(controller: &mut GameController, report: &VerificationReport) -> Option<String> {
    let vectors = match &controller.active_level()?.verification_spec {
        VerificationSpec::TruthTable { vectors, .. } | VerificationSpec::VerilogRtl { vectors, .. } => {
            vectors.clone()
        }
        _ => return None,
    };
    if vectors.iter().any(|v| v.cycle > 0) {
        return None;
    }
    let row = report
        .results
        .iter()
        .find(|r| !r.passed)
        .and_then(|r| r.failing_cycle)?;
    let v = vectors.get(row as usize)?;

    for (port, val) in &v.inputs {
        controller.set_input_value(port, val.clone());
    }
    let label = |c: &GameController, p: &str| sentence_case(&c.port_display_label(p));
    let when = v
        .inputs
        .iter()
        .map(|(p, val)| format!("{} is {}", label(controller, p), plain_value(val)))
        .collect::<Vec<_>>()
        .join(" and ");

    let (port, expected) = v
        .expected_outputs
        .iter()
        .find(|(p, exp)| controller.output_value(p).as_ref() != Some(*exp))
        .or_else(|| v.expected_outputs.iter().next())?;
    let got = match controller.output_value(port) {
        Some(lv) if lv.to_u128().is_some() && lv != *expected => {
            format!(", but it's {}", plain_value(&lv))
        }
        Some(lv) if lv.to_u128().is_none() => ", but nothing drives it yet".to_string(),
        _ => String::new(),
    };
    Some(format!(
        "When {when}, {} should be {}{got}.",
        label(controller, port),
        plain_value(expected)
    ))
}

fn plain_value(lv: &LogicVec) -> String {
    lv.to_u128()
        .map(|v| v.to_string())
        .unwrap_or_else(|| "undefined".into())
}

/// The failure sentence, while the failed circuit is still the one on the board.
fn visible_fail_note(app: &BitLevelApp) -> Option<String> {
    let failed = app
        .controller
        .last_verification
        .as_ref()
        .is_some_and(|r| !r.passed);
    let key = circuit_key(&app.controller);
    fail_note()
        .as_ref()
        .filter(|(k, _)| failed && *k == key)
        .map(|(_, text)| text.clone())
}

/// Left offset that keeps board overlays clear of the step card.
const STEP_CARD_CLEARANCE: f32 = 12.0 + 360.0 + 12.0;

fn render_failure_note(app: &BitLevelApp, cx: &mut Context<BitLevelApp>) -> Option<AnyElement> {
    let text = visible_fail_note(app)?;
    Some(
        div()
            .absolute()
            .top(px(12.0))
            // Clear of the guide's step card (top-left, 360px wide at a 12px inset).
            .left(px(STEP_CARD_CLEARANCE))
            .right(px(12.0))
            .h_flex()
            .justify_start()
            .child(
                div()
                    .id("fail-note")
                    .h_flex()
                    .items_start()
                    .gap_3()
                    .max_w(px(560.0))
                    .pl_4()
                    .pr_2()
                    .py_2p5()
                    .rounded(px(6.0))
                    .bg(rgb(theme::STEEL_700))
                    .occlude()
                    .child(div().mt(px(5.0)).size(px(8.0)).rounded_full().bg(rgb(theme::SIG_X)))
                    .child(
                        div()
                            .v_flex()
                            .gap_0p5()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(theme::T13))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::INK))
                                    .child("Not yet"),
                            )
                            .child(
                                div()
                                    .text_size(px(theme::T13))
                                    .text_color(rgb(theme::INK_2))
                                    .child(text),
                            ),
                    )
                    .child(
                        flat_button("fail-note-close", "Dismiss", ButtonKind::Ghost)
                            .tooltip(|window, cx| Tooltip::new("Dismiss (Esc)").build(window, cx))
                            .on_click(cx.listener(|_, _, _, cx| {
                                *fail_note() = None;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element(),
    )
}

// ---------------------------------------------------------------------------
// Scenario strip and success card (flat: fills only, no borders, shadows or glow)
// ---------------------------------------------------------------------------

fn render_run_strip(run: &PayoffRun, cx: &mut Context<BitLevelApp>) -> AnyElement {
    let total = run.script.len().max(1);
    div()
        .absolute()
        .top(px(12.0))
        .left_0()
        .right_0()
        .h_flex()
        .justify_center()
        .child(
            div()
                .id("payoff-run-strip")
                .h_flex()
                .items_center()
                .gap_3()
                .pl_4()
                .pr_1()
                .py_1()
                .rounded(px(6.0))
                .bg(rgb(theme::STEEL_700))
                .occlude()
                .child(
                    div()
                        .text_size(px(theme::T13))
                        .text_color(rgb(theme::INK_2))
                        .child("Running the machine"),
                )
                .child(div().h_flex().gap_1().children((0..total).map(|k| {
                    let hue = if k <= run.step { theme::SIG_ONE } else { theme::STEEL_500 };
                    div().size(px(6.0)).rounded_full().bg(rgb(hue))
                })))
                .child(
                    flat_button("payoff-skip", "Skip", ButtonKind::Ghost)
                        .tooltip(|window, cx| Tooltip::new("Skip (Esc)").build(window, cx))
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

fn render_success_card(
    app: &BitLevelApp,
    report: &VerificationReport,
    card_t: f32,
    medal_t: f32,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let level = app.controller.active_level();
    let level_id = app.controller.active_level_id.0.clone();
    let has_next = app.next_level_id().is_some();
    let name = app
        .controller
        .active_mission
        .as_ref()
        .map(|m| sentence_case(&m.codename))
        .or_else(|| level.map(|l| l.title.clone()))
        .unwrap_or_else(|| "Circuit".into());
    let medal = report
        .earned_medals
        .iter()
        .copied()
        .max_by_key(|m| medal_rank(*m))
        .unwrap_or(Medal::Cleared);
    let gates = report.metrics.gate_count;
    let meta = format!(
        "{} · +{} XP · {gates} gate{} · {}/{} checks",
        medal_name(medal),
        level.map(|l| l.xp_reward).unwrap_or(0),
        if gates == 1 { "" } else { "s" },
        report.passed_tests,
        report.total_tests,
    );
    let unlocks = level
        .map(|l| l.unlocks_components.join(", ").to_uppercase())
        .filter(|u| !u.is_empty());
    let replay_verilog = level.is_some_and(|l| {
        l.tier == TierId::Tier1Logic || matches!(l.verification_spec, VerificationSpec::TruthTable { .. })
    }) && app.controller.bench_mode != BenchMode::VerilogHw;

    // Tab cycles inside the card; it opens on its primary button so Enter takes the next step.
    let (trap, primary_focus) = theme::modal_focus_handles("success-card", window, cx);
    theme::hold_modal_focus(&trap, Some(&primary_focus), window, cx);

    let medal_hex = medal_hex(medal);
    let medal_art = canvas(
        |_, _, _| {},
        move |b, _, window, _| paint_medal(window, b, medal_hex, medal_t),
    )
    .size(px(64.0));

    div()
        .id("success-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(theme::rgba_hex(theme::STEEL_950, 0.55 * card_t))
        .on_mouse_down(MouseButton::Left, cx.listener(|app, _, _, cx| close_card(app, cx)))
        .child(
            div()
                .id("success-card")
                .on_key_down(cx.listener(|app, ev: &KeyDownEvent, window, cx| {
                    let m = &ev.keystroke.modifiers;
                    if ev.keystroke.key == "enter" && !(m.platform || m.control || m.alt || m.shift) {
                        cx.stop_propagation();
                        go_next(app, window, cx);
                    }
                }))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .v_flex()
                .items_center()
                .gap_3()
                .w(px(440.0))
                .mt(px(12.0 * (1.0 - card_t)))
                .opacity(card_t)
                .px_6()
                .pt_6()
                .pb_5()
                .rounded(px(6.0))
                .bg(rgb(theme::STEEL_700))
                .child(medal_art)
                .child(
                    div()
                        .text_size(px(theme::T20))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::INK))
                        .child(format!("{name} works")),
                )
                .child(
                    div()
                        .text_center()
                        .text_size(px(theme::T15))
                        .text_color(rgb(theme::INK_2))
                        .child(why_it_matters(&level_id)),
                )
                .child(
                    div()
                        .text_size(px(theme::T13))
                        .text_color(rgb(theme::INK_3))
                        .child(meta),
                )
                .when_some(unlocks, |col, parts| {
                    col.child(
                        div()
                            .text_size(px(theme::T13))
                            .text_color(rgb(theme::AMBER))
                            .child(format!("New part: {parts}")),
                    )
                })
                .child(
                    div()
                        .h_flex()
                        .w_full()
                        .justify_between()
                        .pt_2()
                        .child(
                            flat_button("card-keep-building", "Keep building", ButtonKind::Ghost)
                                .when(!has_next, |b| b.track_focus(&primary_focus))
                                .tooltip(|window, cx| Tooltip::new("Back to the board (Esc)").build(window, cx))
                                .on_click(cx.listener(|app, _, window, cx| {
                                    close_card(app, cx);
                                    window.focus(&app.focus_handle, cx);
                                })),
                        )
                        .child(
                            div()
                                .h_flex()
                                .gap_2()
                                .when(replay_verilog, |row| {
                                    row.child(
                                        flat_button("card-replay-verilog", "Replay in Verilog", ButtonKind::Secondary)
                                            .on_click(cx.listener(|app, _, window, cx| {
                                                close_card(app, cx);
                                                window.focus(&app.focus_handle, cx);
                                                app.switch_bench_mode(BenchMode::VerilogHw, window, cx);
                                            })),
                                    )
                                })
                                .when(has_next, |row| {
                                    row.child(
                                        flat_button("card-next", "Next mission →  ↵", ButtonKind::Primary)
                                            .track_focus(&primary_focus)
                                            .on_click(cx.listener(|app, _, window, cx| go_next(app, window, cx))),
                                    )
                                }),
                        ),
                )
                .focus_trap("success-card-trap", &trap),
        )
        .into_any_element()
}

fn go_next(app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>) {
    close_card(app, cx);
    window.focus(&app.focus_handle, cx);
    if app.next_level_id().is_some() {
        app.navigate_next_level(window, cx);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum ButtonKind {
    Primary,
    Secondary,
    Ghost,
}

/// Flat button per DESIGN.md: primary amber, secondary one steel step up, ghost fills on hover;
/// pressed is one step darker.
fn flat_button(id: &'static str, label: &'static str, kind: ButtonKind) -> Stateful<Div> {
    let (bg, hover, press, fg) = match kind {
        ButtonKind::Primary => (Some(theme::AMBER), theme::LAMP_AMBER_TOP, theme::LAMP_AMBER_BOT, theme::STEEL_950),
        ButtonKind::Secondary => (Some(theme::STEEL_600), theme::STEEL_500, theme::STEEL_800, theme::INK),
        ButtonKind::Ghost => (None, theme::STEEL_600, theme::STEEL_800, theme::INK_2),
    };
    div()
        .id(id)
        .h_flex()
        .h(px(32.0))
        .px_3()
        .rounded(px(6.0))
        .cursor_pointer()
        .text_size(px(theme::T13))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(fg))
        .when_some(bg, |el, bg| el.bg(rgb(bg)))
        .hover(move |s| s.bg(rgb(hover)))
        .active(move |s| s.bg(rgb(press)))
        .map(|el| match kind {
            ButtonKind::Primary => el.focus_ring_on_fill(),
            ButtonKind::Secondary | ButtonKind::Ghost => el.focus_ring(),
        })
        .child(label)
}

// ---------------------------------------------------------------------------
// Medal and copy
// ---------------------------------------------------------------------------

/// Flat medal: ribbon, disc, star. Pops in (scale 0.85 → 1, fades up) as `t` goes 0 → 1.
fn paint_medal(window: &mut Window, b: Bounds<Pixels>, hex: u32, t: f32) {
    let scale = 0.85 + 0.15 * t;
    let (cx, cy) = (
        b.origin.x.as_f32() + b.size.width.as_f32() * 0.5,
        b.origin.y.as_f32() + b.size.height.as_f32() * 0.58,
    );
    let r = b.size.width.as_f32() * 0.32 * scale;
    let pt = |dx: f32, dy: f32| point(px(cx + dx * scale), px(cy + dy * scale));
    let poly = |window: &mut Window, pts: &[Point<Pixels>], color: Rgba| {
        let mut pb = PathBuilder::fill();
        pb.add_polygon(pts, true);
        if let Ok(path) = pb.build() {
            window.paint_path(path, color);
        }
    };
    let ribbon = theme::rgba_hex(theme::STEEL_500, t);
    poly(window, &[pt(-14.0, -34.0), pt(-4.0, -34.0), pt(4.0, -14.0), pt(-6.0, -14.0)], ribbon);
    poly(window, &[pt(14.0, -34.0), pt(4.0, -34.0), pt(-4.0, -14.0), pt(6.0, -14.0)], ribbon);
    window.paint_quad(quad(
        Bounds::new(point(px(cx - r), px(cy - r)), size(px(r * 2.0), px(r * 2.0))),
        px(r),
        theme::rgba_hex(hex, t),
        px(0.0),
        transparent_black(),
        BorderStyle::Solid,
    ));
    let star: Vec<Point<Pixels>> = (0..10)
        .map(|k| {
            let a = (-90.0 + 36.0 * k as f32).to_radians();
            let rr = if k % 2 == 0 { 10.0 } else { 4.2 };
            pt(a.cos() * rr, a.sin() * rr)
        })
        .collect();
    poly(window, &star, theme::rgba_hex(theme::STEEL_950, 0.55 * t));
}

fn medal_rank(m: Medal) -> u8 {
    match m {
        Medal::Cleared => 0,
        Medal::EfficiencyStar => 1,
        Medal::SpeedStar => 2,
        Medal::ArchitectCrown => 3,
    }
}

fn medal_hex(m: Medal) -> u32 {
    match m {
        Medal::Cleared => theme::MEDAL_BRONZE,
        Medal::EfficiencyStar => theme::MEDAL_SILVER,
        Medal::SpeedStar => theme::MEDAL_GOLD,
        Medal::ArchitectCrown => theme::MEDAL_SILICON,
    }
}

fn medal_name(m: Medal) -> &'static str {
    match m {
        Medal::Cleared => "Cleared",
        Medal::EfficiencyStar => "Efficiency star",
        Medal::SpeedStar => "Speed star",
        Medal::ArchitectCrown => "Architect crown",
    }
}

/// One sentence on where this circuit lives in real hardware.
fn why_it_matters(level: &str) -> &'static str {
    match level {
        "1.01" => "Real launch consoles use this two-key rule: one key alone can never fire.",
        "1.02" => "Every CPU is full of inverters like this one: it's how a 0 becomes a 1.",
        "1.02a" => "Flipping both inputs of a NAND gives OR: one gate type can build everything.",
        "1.05a" => "This chooser is the basic part of every multiplexer inside a CPU.",
        "1.03" => "AND and OR are how chips combine conditions; every safety interlock works this way.",
        "1.04" => "XOR is how hardware compares bits: it sits inside every equality check and adder.",
        "1.05" => "Real alarm logic is minimized like this: fewer gates make a cheaper, faster chip.",
        "1.06" => "Multiplexers are how a CPU picks which register feeds its math, billions of times a second.",
        "1.07" => "Decoders are how a memory chip picks one row out of millions from an address.",
        "1.08" => "This full adder is the building block of all computer arithmetic.",
        "1.09" => "Chain enough full adders and you have the adder inside every processor.",
        "1.10" => "Two's complement lets one adder also subtract, so CPUs never need a separate subtractor.",
        "1.11" => "Barrel shifters like this multiply and divide by powers of two in a single clock tick.",
        "1.12" => "You built an ALU: the calculating heart of every CPU.",
        "1.S1" => "Carry lookahead is why real adders don't wait for carries to ripple bit by bit.",
        "1.S2" => "Shift-and-add multipliers like this sit inside every DSP and graphics chip.",
        "1.S3" => "Every digital clock and microwave display runs a decoder like this one.",
        _ => "Real chips are built from small, tested pieces exactly like this one.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitlevel_curriculum::ProgressStore;

    fn controller() -> GameController {
        let tmp = std::env::temp_dir().join("bitlevel_payoff_test.json");
        GameController::with_progress_store(ProgressStore::at_path(tmp))
    }

    #[::core::prelude::v1::test]
    fn scenario_steps_are_brief() {
        let steps = build_payoff_script(&controller());
        assert!(!steps.is_empty(), "1.01 should always yield payoff steps");
        let total: u32 = steps.iter().map(hold_ms).sum();
        assert!(total <= 4 * STEP_HOLD_MS.1, "scenario runs {total} ms");
        for step in &steps {
            assert!(step.caption.chars().count() <= 48);
        }
    }

    #[::core::prelude::v1::test]
    fn failing_row_reads_as_one_plain_sentence() {
        let mut ctrl = controller();
        let report = ctrl.verify_current_level();
        assert!(!report.passed, "an empty 1.01 board must fail");
        let text = failure_sentence(&mut ctrl, &report).expect("truth-table failure sentence");
        assert!(text.starts_with("When Key 1 is "), "{text}");
        assert!(text.contains(" should be "), "{text}");
        assert!(text.ends_with('.'));
        assert!(!text.contains("KEY"), "no shouting: {text}");
    }

    #[::core::prelude::v1::test]
    fn every_tier1_mission_has_its_own_why_line() {
        let generic = why_it_matters("9.99");
        for id in [
            "1.01", "1.02", "1.03", "1.04", "1.05", "1.06", "1.07", "1.08", "1.09", "1.10", "1.11",
            "1.12", "1.S1", "1.S2", "1.S3",
        ] {
            assert_ne!(why_it_matters(id), generic, "{id}");
        }
    }
}
