//! Parts bay: the left-hand category rail and part cards (Phase 6 shell slot).
//!
//! Contract stub: the progressive floating dock and the custom IC popover moved here verbatim
//! from `schematic_canvas.rs`, hosted in a fixed-width column that `app.rs` mounts left of the
//! board. The shell worktree replaces [`render`] with the 56px rail and 240px bay of 104×116
//! part cards drawn by the real part renderer.

use crate::app::{BitLevelApp, DockDragState};
use crate::gate_shapes;
use crate::schematic_canvas::{self, SchematicUiState};
use crate::theme;
use bitlevel_core::{ComponentRef, SchematicNodeKind};
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;
use std::collections::BTreeSet;

/// Part families shown on the category rail (`Snippets` replaces `Chips` in Verilog mode).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PartCategory {
    Io,
    #[default]
    Gates,
    Chips,
    Memory,
    Displays,
    Custom,
    Snippets,
}

/// Width of the category rail.
pub const RAIL_W: f32 = 56.0;
/// Width of the bay panel next to the rail.
pub const BAY_W: f32 = 240.0;

/// Render the parts bay column. Stub: the old dock and IC popover in a `BAY_W` steel column.
pub fn render(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let ui_state = schematic_canvas::ui_state(window, cx);
    div()
        .id("parts-bay")
        .relative()
        .v_flex()
        .flex_shrink_0()
        .w(px(BAY_W))
        .h_full()
        .p_2()
        .bg(rgb(theme::STEEL_800))
        .border_r_1()
        .border_color(rgb(theme::STEEL_500))
        .child(render_dock(app, ui_state.clone(), cx))
        .children(render_custom_ic_popover(app, ui_state, cx))
        .into_any_element()
}

fn render_dock(
    app: &mut BitLevelApp,
    ui_state: Entity<SchematicUiState>,
    cx: &mut Context<BitLevelApp>,
) -> impl IntoElement {
    let dock_kinds = app.controller.unlocked_dock_kinds();
    let horizontal = dock_kinds.len() <= 4;
    let show_ic_trigger = app.controller.is_code_unlocked();
    let ic_open = ui_state.read(cx).show_ic_popover;
    let dock_bounds_cell = ui_state.read(cx).dock_bounds.clone();
    let canvas_focus = ui_state.read(cx).canvas_focus.clone();

    let mut tiles = if horizontal {
        div()
            .id("floating-dock-horiz")
            .h_flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
    } else {
        div()
            .id("floating-dock-scroll")
            .v_flex()
            .items_center()
            .gap_1()
            .max_h(px(440.0))
            .overflow_y_scroll()
    };

    for (idx, kind) in dock_kinds.into_iter().enumerate() {
        let label = gate_shapes::dock_tile_label(&kind);
        let tile_id: SharedString = format!("dock-tile-{idx}-{label}").into();
        let kind_drag = kind.clone();
        let label_drag: SharedString = label.clone().into();
        let focus_clone = canvas_focus.clone();
        let is_active_drag = app
            .dock_drag
            .as_ref()
            .is_some_and(|d| d.kind == kind && d.is_dragging);

        tiles = tiles.child(
            div()
                .id(tile_id)
                .v_flex()
                .items_center()
                .justify_center()
                .gap(px(2.0))
                .w(px(56.0))
                .h(px(48.0))
                .flex_shrink_0()
                .rounded_sm()
                .cursor(CursorStyle::Arrow)
                .bg(if is_active_drag {
                    rgb(theme::BG_ACTIVE)
                } else {
                    rgb(theme::BG_SURFACE)
                })
                .border_1()
                .border_color(if is_active_drag {
                    rgb(theme::ACCENT_AMBER)
                } else {
                    rgb(theme::BORDER_SUBTLE)
                })
                .hover(|s| {
                    s.bg(rgb(theme::BG_HOVER))
                        .border_color(rgb(theme::ACCENT_AMBER))
                })
                .active(|s| s.bg(rgb(theme::BG_ACTIVE)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        window.focus(&focus_clone, cx);
                        app.dock_drag = Some(DockDragState {
                            kind: kind_drag.clone(),
                            label: label_drag.clone(),
                            screen_pos: ev.position,
                            start_pos: ev.position,
                            is_dragging: false,
                        });
                        cx.notify();
                    }),
                )
                .child(gate_shapes::dock_gate_icon(&kind, size(px(40.0), px(24.0))))
                .child(
                    div()
                        .font_family("Menlo")
                        .text_size(px(9.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .whitespace_nowrap()
                        .child(label),
                ),
        );
    }

    if show_ic_trigger {
        let ui_ic = ui_state.clone();
        tiles = tiles.child(
            div()
                .id("dock-ics-toggle")
                .v_flex()
                .items_center()
                .justify_center()
                .w(px(56.0))
                .h(px(30.0))
                .flex_shrink_0()
                .rounded_sm()
                .cursor(CursorStyle::Arrow)
                .bg(if ic_open {
                    rgb(theme::BG_ACTIVE)
                } else {
                    rgb(theme::BG_RECESSED)
                })
                .border_1()
                .border_color(if ic_open {
                    rgb(theme::ACCENT_AMBER)
                } else {
                    rgb(theme::BORDER_SUBTLE)
                })
                .hover(|s| {
                    s.bg(rgb(theme::BG_HOVER))
                        .border_color(rgb(theme::BORDER_RIM))
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |_app, _, _, cx| {
                    ui_ic.update(cx, |s, _| s.show_ic_popover = !s.show_ic_popover);
                    cx.notify();
                }))
                .child(
                    div()
                        .font_family("Menlo")
                        .text_size(px(9.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(if ic_open {
                            rgb(theme::ACCENT_AMBER)
                        } else {
                            rgb(theme::PIN_GOLD)
                        })
                        .child("ICs ▸"),
                ),
        );
    }

    // Track dock screen bounds so dropping a dragged tile back onto the dock cancels cleanly
    let bounds_tracker = canvas(
        move |bounds, _, _| {
            dock_bounds_cell.set(bounds);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0();

    theme::floating_tray()
        .relative()
        .p_1p5()
        .child(bounds_tracker)
        .child(tiles)
}

fn render_custom_ic_popover(
    app: &mut BitLevelApp,
    ui_state: Entity<SchematicUiState>,
    cx: &mut Context<BitLevelApp>,
) -> Option<impl IntoElement> {
    if !ui_state.read(cx).show_ic_popover || !app.controller.is_code_unlocked() {
        return None;
    }

    let mut custom_ics: Vec<(ComponentRef, String)> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for versions in app.controller.save_bundle.user_components.versions.values() {
        for def in versions {
            if seen.insert(def.component_ref.display_tag()) {
                custom_ics.push((def.component_ref.clone(), def.display_name.clone()));
            }
        }
    }
    for def in app.controller.available_components() {
        if seen.insert(def.component_ref.display_tag()) {
            custom_ics.push((def.component_ref.clone(), def.display_name.clone()));
        }
    }
    for entry in &app.controller.reference_library {
        if seen.insert(entry.component.component_ref.display_tag()) {
            custom_ics.push((
                entry.component.component_ref.clone(),
                entry.component.display_name.clone(),
            ));
        }
    }

    let canvas_focus = ui_state.read(cx).canvas_focus.clone();
    let ui_close = ui_state.clone();

    let mut list = div()
        .id("dock-ic-popover-list")
        .v_flex()
        .gap_1()
        .max_h(px(300.0))
        .overflow_y_scroll();

    for (idx, (comp_ref, display_name)) in custom_ics.into_iter().enumerate() {
        let kind = SchematicNodeKind::CustomComponent(comp_ref.clone());
        let tag = comp_ref.id.0.clone();
        let row_id: SharedString = format!("ic-pop-{idx}-{tag}").into();
        let label_drag: SharedString = tag.clone().into();
        let focus_clone = canvas_focus.clone();
        let ui_hide = ui_state.clone();

        list = list.child(
            div()
                .id(row_id)
                .h_flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .rounded_sm()
                .cursor(CursorStyle::Arrow)
                .bg(rgb(theme::BG_SURFACE))
                .border_1()
                .border_color(rgb(theme::BORDER_SUBTLE))
                .hover(|s| {
                    s.bg(rgb(theme::BG_HOVER))
                        .border_color(rgb(theme::ACCENT_AMBER))
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |app, ev: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        window.focus(&focus_clone, cx);
                        ui_hide.update(cx, |s, _| s.show_ic_popover = false);
                        app.dock_drag = Some(DockDragState {
                            kind: kind.clone(),
                            label: label_drag.clone(),
                            screen_pos: ev.position,
                            start_pos: ev.position,
                            is_dragging: false,
                        });
                        cx.notify();
                    }),
                )
                .child(gate_shapes::dock_gate_icon(
                    &SchematicNodeKind::CustomComponent(comp_ref),
                    size(px(28.0), px(18.0)),
                ))
                .child(
                    div()
                        .v_flex()
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            div()
                                .font_family("Menlo")
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::PIN_GOLD))
                                .child(tag),
                        )
                        .child(
                            div()
                                .text_size(px(9.5))
                                .text_color(rgb(theme::TEXT_MUTED))
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(display_name),
                        ),
                ),
        );
    }

    Some(
        theme::floating_tray()
            .absolute()
            .left(px(BAY_W + 8.0))
            .bottom(px(14.0))
            .w(px(210.0))
            .v_flex()
            .gap_1p5()
            .p_2()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_family("Menlo")
                            .text_size(px(10.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child("IC LIBRARY · DRAG TO BOARD"),
                    )
                    .child(
                        theme::icon_toggle_btn("ic-pop-close", "×", false)
                            .h(px(20.0))
                            .min_w(px(20.0))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                ui_close.update(cx, |s, _| s.show_ic_popover = false);
                                cx.notify();
                            })),
                    ),
            )
            .child(list),
    )
}
