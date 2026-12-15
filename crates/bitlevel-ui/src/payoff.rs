//! Payoff run and mission plate (Phase 6 missions slot).
//!
//! Contract stub: the centered victory stamp moved here verbatim so `app.rs` no longer owns it.
//! `on_verify_result` still just raises the stamp. The missions worktree replaces these bodies
//! with the scripted run on the player's circuit and the mission plate.

use crate::app::BitLevelApp;
use crate::theme;
use bitlevel_core::{Medal, VerificationReport};
use bitlevel_curriculum::PayoffStep;
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::time::Instant;

/// A payoff script playing on the live board after a passing TEST.
#[derive(Debug, Clone)]
pub struct PayoffRun {
    pub step: usize,
    pub started: Instant,
    pub script: Vec<PayoffStep>,
    pub plate_visible: bool,
}

/// Called by `BitLevelApp::run_verify` with every verification result.
/// Stub: raise the victory stamp on a pass, as the app did before the contract commit.
pub fn on_verify_result(
    app: &mut BitLevelApp,
    report: &VerificationReport,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) {
    if report.passed {
        app.show_victory_stamp = true;
        app.coachmark_dismissed = true;
        app.status_banner = None;
    } else {
        app.show_victory_stamp = false;
    }
    cx.notify();
}

/// Overlay for the payoff run and mission plate; `None` when nothing is showing.
pub fn render(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Option<AnyElement> {
    if !app.show_victory_stamp {
        return None;
    }
    let app: &BitLevelApp = app;
    app.controller
        .last_verification
        .as_ref()
        .filter(|r| r.passed)
        .map(|report| render_victory_stamp(app, report, cx))
}

/// Skip or dismiss the payoff on `Esc`. Returns `true` when the key was consumed.
pub fn handle_escape(app: &mut BitLevelApp, cx: &mut Context<BitLevelApp>) -> bool {
    if app.show_victory_stamp {
        app.show_victory_stamp = false;
        cx.notify();
        return true;
    }
    false
}

/// Live caption for the mission bar goal slot while a payoff run plays.
pub fn caption(app: &BitLevelApp) -> Option<SharedString> {
    let _ = app;
    None
}

/// Celebratory floating hardware stamp overlay shown when `verify_current_level()` passes.
fn render_victory_stamp(
    app: &BitLevelApp,
    report: &VerificationReport,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let has_next = app.next_level_id().is_some();
    let xp = app
        .controller
        .active_level()
        .map(|l| l.xp_reward)
        .unwrap_or(0);
    let m = &report.metrics;

    div()
        .id("victory-stamp-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(0x0B0C0E78))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|app, _, _, cx| {
                app.show_victory_stamp = false;
                cx.notify();
            }),
        )
        .child(
            div()
                .id("victory-stamp-card")
                .v_flex()
                .w(px(360.0))
                .p_5()
                .gap_4()
                .rounded_lg()
                .bg(rgb(theme::BG_CHROME))
                .border_2()
                .border_color(rgb(theme::SIG_HIGH))
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap_2()
                                .child(div().size(px(10.0)).rounded_full().bg(rgb(theme::SIG_HIGH)))
                                .child(
                                    div()
                                        .font_family("Menlo")
                                        .text_sm()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(theme::SIG_HIGH))
                                        .child("CIRCUIT VERIFIED"),
                                ),
                        )
                        .child(
                            div()
                                .font_family("Menlo")
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::ACCENT_AMBER))
                                .child(format!("+{xp} XP")),
                        ),
                )
                .child(div().h_flex().flex_wrap().gap_1p5().children(
                    report.earned_medals.iter().map(|medal| {
                        theme::badge(medal_stamp_label(*medal), theme::medal_color(*medal))
                    }),
                ))
                .child(
                    div()
                        .h_flex()
                        .justify_between()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(rgb(theme::BG_RECESSED))
                        .border_1()
                        .border_color(rgb(theme::BORDER_SUBTLE))
                        .font_family("Menlo")
                        .text_xs()
                        .child(stat_cell("GATES", format!("{}", m.gate_count)))
                        .child(stat_cell(
                            "DELAY",
                            format!("{}ps", m.propagation_delay.saturating_mul(18)),
                        ))
                        .child(stat_cell(
                            "CHECKS",
                            format!("{}/{}", report.passed_tests, report.total_tests),
                        )),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(
                            theme::top_bar_btn("victory-keep-tweaking", "Keep Tweaking", false)
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.show_victory_stamp = false;
                                    cx.notify();
                                })),
                        )
                        .when(has_next, |row| {
                            row.child(
                                theme::action_btn(
                                    "victory-next-level",
                                    "Next Level →",
                                    Some(theme::ACCENT_AMBER),
                                )
                                .font_weight(FontWeight::SEMIBOLD)
                                .on_click(cx.listener(
                                    |app, _, window, cx| {
                                        app.show_victory_stamp = false;
                                        app.navigate_next_level(window, cx);
                                    },
                                )),
                            )
                        }),
                ),
        )
        .into_any_element()
}

fn stat_cell(label: &'static str, value: String) -> Div {
    div()
        .v_flex()
        .items_center()
        .gap_0p5()
        .child(
            div()
                .text_size(px(9.5))
                .text_color(rgb(theme::TEXT_MUTED))
                .child(label),
        )
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(theme::TEXT_PRIMARY))
                .child(value),
        )
}

fn medal_stamp_label(medal: Medal) -> &'static str {
    match medal {
        Medal::Cleared => "Cleared",
        Medal::EfficiencyStar => "Efficiency",
        Medal::SpeedStar => "Speed",
        Medal::ArchitectCrown => "Architect",
    }
}
