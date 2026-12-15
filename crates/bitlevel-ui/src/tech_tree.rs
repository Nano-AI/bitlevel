//! Interactive 6-Tier Campaign Tech-Tree Map, Play Mode selector (`Guided` / `Fast-Track` /
//! `Sandbox` / `ASIC Focus`), and Sandbox launcher.
//!
//! Phase 3B UI module contract: keep `pub fn render(app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>) -> AnyElement`.

use crate::app::BitLevelApp;
use crate::theme;
use bitlevel_core::TierId;
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;

/// Render the full-screen interactive Tech-Tree campaign & sandbox browser.
pub fn render(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let summary = app.controller.campaign_summary();

    div()
        .v_flex()
        .size_full()
        .bg(rgb(theme::BG_CANVAS))
        .p_6()
        .gap_4()
        .child(
            div()
                .h_flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_xl()
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme::TEXT_PRIMARY))
                                .child("BitLevel Campaign Tech Tree"),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(theme::TEXT_SECONDARY))
                                .child(format!(
                                    "{}/{} levels cleared • {} medals • {} XP",
                                    summary.cleared_levels,
                                    summary.total_levels,
                                    summary.total_medals,
                                    summary.total_xp
                                )),
                        ),
                )
                .child(
                    div().h_flex().gap_2().child(
                        theme::action_btn("open-sandbox-0", "Open Logic Sandbox", None).on_click(
                            cx.listener(|app, _, window, cx| {
                                app.select_sandbox(0, window, cx);
                            }),
                        ),
                    ),
                ),
        )
        .child(
            div()
                .h_flex()
                .gap_3()
                .children(TierId::ALL.into_iter().map(|tier| {
                    let accent = theme::tier_color(tier);
                    let first_lvl = app
                        .controller
                        .catalog
                        .iter()
                        .find(|l| l.tier == tier)
                        .map(|l| (l.id.clone(), l.title.clone()));

                    let mut card = theme::card()
                        .w(px(210.0))
                        .border_t_2()
                        .border_color(accent)
                        .child(theme::badge(format!("Tier {}", tier as u8), accent))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(tier.title()),
                        );

                    if let Some((lvl_id, lvl_title)) = first_lvl {
                        let btn_id: SharedString = format!("enter-tier-{}", tier as u8).into();
                        card = card.child(
                            theme::action_btn(btn_id, format!("Play {}", lvl_title), None)
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    app.select_level(lvl_id.clone(), window, cx);
                                })),
                        );
                    }
                    card
                })),
        )
        .into_any_element()
}
