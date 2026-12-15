//! Mission bar and bench-mode selector (Phase 6 shell slot).
//!
//! Contract stub: [`render`] is the previous 38px unified top HUD moved here verbatim so
//! `app.rs` no longer owns it. The shell worktree replaces it with the 72px mission bar
//! (patch, codename, goal, checks bar-graph, TEST CIRCUIT) and fills in the mode selector.

use crate::app::{BitLevelApp, CodeSplitMode, PopoutPanel};
use crate::controller::AppScreen;
use crate::theme;
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Final height of the mission bar once the shell worktree lands (the stub HUD is shorter).
pub const HEIGHT: f32 = 72.0;

/// Render the top bar: level title, objective hint, pop-out toggles and the Verify button.
pub fn render(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let map_open = app.active_popout == Some(PopoutPanel::Map);
    let guide_open = app.active_popout == Some(PopoutPanel::Guide);
    let wave_open = app.active_popout == Some(PopoutPanel::Waveform);
    let die_open = app.active_popout == Some(PopoutPanel::AsicDie);
    let insp_open = app.active_popout == Some(PopoutPanel::Inspector);
    let code_open = app.code_layout != CodeSplitMode::Hidden;

    let code_unlocked = app.controller.is_code_unlocked();
    let show_wave_btn = app.controller.is_waveform_unlocked() || wave_open;
    let show_die_btn = app.controller.is_asic_unlocked() || die_open;
    let show_insp_btn = app.controller.is_inspector_unlocked() || insp_open;

    let (tier_accent, level_title, micro_objective) = match app.controller.active_level() {
        Some(l) if app.controller.screen != AppScreen::Sandbox => (
            theme::tier_color(l.tier),
            format!("{} · {}", l.id, l.title),
            concise_objective(&l.summary, &l.subtitle),
        ),
        _ => {
            let title = app
                .controller
                .active_sandbox_idx
                .and_then(|i| app.controller.sandbox_presets.get(i))
                .map(|p| p.title.clone())
                .unwrap_or_else(|| "Sandbox".into());
            (
                rgb(theme::ACCENT_AMBER),
                title,
                "Free hardware & RTL bench".into(),
            )
        }
    };

    let has_prev = app.prev_level_id().is_some();
    let has_next = app.next_level_id().is_some();

    div()
        .h_flex()
        .justify_between()
        .items_center()
        .h(px(38.0))
        .px_3()
        .gap_3()
        .bg(rgb(theme::BG_CHROME))
        .border_b_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        // Left: Map pill + Prev/Next arrows + Clean Level Title
        .child(
            div()
                .h_flex()
                .items_center()
                .gap_1p5()
                .flex_shrink_0()
                .child(
                    theme::top_bar_btn("hud-map-btn", "⬡ Map", map_open).on_click(cx.listener(
                        |app, _, _, cx| {
                            app.toggle_popout(PopoutPanel::Map, cx);
                        },
                    )),
                )
                .child(div().w(px(1.0)).h_4().bg(rgb(theme::BORDER_SUBTLE)))
                .child(
                    theme::icon_toggle_btn("hud-prev-lvl", "←", false)
                        .opacity(if has_prev { 1.0 } else { 0.32 })
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.navigate_prev_level(window, cx);
                        })),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_1p5()
                        .px_1p5()
                        .child(
                            div()
                                .size(px(7.0))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(tier_accent),
                        )
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::TEXT_PRIMARY))
                                .child(level_title),
                        ),
                )
                .child(
                    theme::icon_toggle_btn("hud-next-lvl", "→", false)
                        .opacity(if has_next { 1.0 } else { 0.32 })
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.navigate_next_level(window, cx);
                        })),
                ),
        )
        // Center: Subtle single-line objective micro-hint (zero badge soup)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_flex()
                .justify_center()
                .overflow_hidden()
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(micro_objective),
                ),
        )
        // Right: Progressively Disclosed Pop-Out Toggles + Single Signal Amber Verify CTA
        .child(
            div()
                .h_flex()
                .items_center()
                .gap_1()
                .flex_shrink_0()
                .child(
                    theme::icon_toggle_btn("hud-guide-btn", "?", guide_open).on_click(cx.listener(
                        |app, _, _, cx| {
                            app.toggle_popout(PopoutPanel::Guide, cx);
                        },
                    )),
                )
                .child(
                    theme::top_bar_btn(
                        "hud-code-btn",
                        if code_unlocked || code_open {
                            "Code"
                        } else {
                            "</>"
                        },
                        code_open,
                    )
                    .opacity(if code_unlocked || code_open {
                        1.0
                    } else {
                        0.55
                    })
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.toggle_code_split(cx);
                    })),
                )
                .when(show_wave_btn, |bar| {
                    bar.child(
                        theme::top_bar_btn("hud-wave-btn", "Wave", wave_open).on_click(
                            cx.listener(|app, _, _, cx| {
                                app.toggle_popout(PopoutPanel::Waveform, cx);
                            }),
                        ),
                    )
                })
                .when(show_die_btn, |bar| {
                    bar.child(theme::top_bar_btn("hud-die-btn", "Die", die_open).on_click(
                        cx.listener(|app, _, _, cx| {
                            app.toggle_popout(PopoutPanel::AsicDie, cx);
                        }),
                    ))
                })
                .when(show_insp_btn, |bar| {
                    bar.child(
                        theme::top_bar_btn("hud-insp-btn", "Inspect", insp_open).on_click(
                            cx.listener(|app, _, _, cx| {
                                app.toggle_popout(PopoutPanel::Inspector, cx);
                            }),
                        ),
                    )
                })
                .child(
                    div()
                        .w(px(1.0))
                        .h_4()
                        .mx_0p5()
                        .bg(rgb(theme::BORDER_SUBTLE)),
                )
                .child(
                    theme::action_btn("hud-verify-btn", "Verify", Some(theme::ACCENT_AMBER))
                        .font_weight(FontWeight::SEMIBOLD)
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.run_verify(window, cx);
                        })),
                ),
        )
        .into_any_element()
}

/// Bench-mode selector (`BUILD` · `VERILOG → HARDWARE` · `FIRMWARE`). Empty until the shell
/// worktree implements it; `app.rs` already mounts it above the board.
pub fn render_mode_selector(
    _app: &mut BitLevelApp,
    _window: &mut Window,
    _cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    div().into_any_element()
}

fn concise_objective(summary: &str, subtitle: &str) -> String {
    let raw = if !summary.trim().is_empty() {
        summary.trim()
    } else {
        subtitle.trim()
    };
    let first = raw.split(". ").next().unwrap_or(raw).trim();
    if first.chars().count() <= 64 {
        first.to_string()
    } else {
        let cut: String = first.chars().take(63).collect();
        format!("{}…", cut.trim_end())
    }
}
