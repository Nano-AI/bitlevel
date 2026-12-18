//! Real elements drawn over the board, following the node they belong to on drag, pan and zoom:
//!
//! - the **properties card** beside the clicked node (spec 8g): device base address, the
//!   cartridge's size register and Load file…, RAM's Load program…, a 1-bit input's key binding;
//! - the **Note** being edited in place (double-click a note);
//! - the **Editor** node's live Verilog editor.
//!
//! Typed keys must keep propagating (on macOS a key that stops propagating never reaches the
//! text input), so board and app shortcuts instead ignore keys while the board doesn't have
//! focus: the focus handles of these fields are published in `BitLevelApp::board_text_focus`.

use crate::app::{BitLevelApp, FullscreenTarget, file_label};
use crate::controller::EditorTab;
use crate::gate_shapes::{PANEL_TITLE_H, zoom_px, zoom_text_px};
use crate::materials::{self, PlateKind};
use crate::schematic_canvas::{SchematicUiState, format_addr};
use crate::theme::{self, FocusRing as _};
use bitlevel_core::{DeviceKind, NodeId, PinId, PortDir, SchematicNode, SchematicNodeKind, Viewport};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const CARD_W: f32 = 232.0;
const CARD_GAP: f32 = 10.0;
const CARD_EDGE_MARGIN: f32 = 8.0;
/// Bottom strip of the Editor node left to the board (holds the resize grip).
const EDITOR_FOOTER: f32 = 14.0;

/// Overlay state kept in the board's UI state.
#[derive(Default)]
pub(crate) struct OverlayState {
    card: Option<Card>,
    note_edit: Option<(NodeId, Entity<TextareaState>)>,
    verilog_subscribed: Option<EntityId>,
}

/// Fields of the open properties card, rebuilt whenever it opens on another node or undo epoch.
struct Card {
    node: NodeId,
    undo_epoch: u64,
    base: Option<Entity<InputState>>,
    /// The device's other register (size, frame flip, halt) and its label.
    register: Option<(&'static str, Entity<InputState>)>,
    /// Rename field for user-defined `CustomComponent` cards.
    component_name: Option<Entity<InputState>>,
    /// Port name field while editing a component definition's I/O ports.
    port_name: Option<Entity<InputState>>,
    bind_focus: FocusHandle,
}

/// Whether a board node displays a quick corner expand (`⤢`) overlay when hovered or selected.
pub(crate) fn is_expandable_node(kind: &SchematicNodeKind) -> bool {
    matches!(
        kind,
        SchematicNodeKind::Device(_)
            | SchematicNodeKind::Editor { .. }
            | SchematicNodeKind::Note { .. }
            | SchematicNodeKind::CustomComponent(_)
    )
}

/// Nodes whose double-click does something: edit a Note, focus the Editor, load a file.
pub(crate) fn has_main_action(kind: &SchematicNodeKind) -> bool {
    matches!(
        kind,
        SchematicNodeKind::Note { .. }
            | SchematicNodeKind::Editor { .. }
            | SchematicNodeKind::Device(DeviceKind::Cartridge { .. } | DeviceKind::Ram { .. })
    )
}

/// Double-click: the node's main action. `ui` is the board's UI state (event handlers can't
/// look it up: keyed element state is only reachable while rendering).
pub(crate) fn node_main_action(
    app: &mut BitLevelApp,
    ui: &Entity<SchematicUiState>,
    id: NodeId,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) {
    let Some(kind) = app.controller.board_graph().node(id).map(|n| n.kind.clone()) else {
        return;
    };
    match kind {
        SchematicNodeKind::Note { text } => start_note_edit(app, ui, id, text, window, cx),
        SchematicNodeKind::Editor { .. } => {
            let focus = app.verilog_editor.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
        SchematicNodeKind::Device(DeviceKind::Cartridge { .. }) => prompt_device_file(id, "Load file", window, cx),
        SchematicNodeKind::Device(DeviceKind::Ram { .. }) => prompt_device_file(id, "Load program", window, cx),
        _ => {}
    }
}

/// `0x2000_0000`, `2000_0000` or `20000000` (hex; underscores and spaces ignored).
pub(crate) fn parse_addr(text: &str) -> Option<u32> {
    let t: String = text.chars().filter(|c| *c != '_' && !c.is_whitespace()).collect();
    let digits = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).unwrap_or(&t);
    if digits.is_empty() {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

/// A usable base address: hex and word-aligned.
fn valid_addr(text: &str) -> Option<u32> {
    parse_addr(text).filter(|a| a % 4 == 0)
}

/// Overlay elements for the board root (absolute, positioned in the board's own coordinates).
pub(crate) fn render(
    app: &mut BitLevelApp,
    ui: &Entity<SchematicUiState>,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Vec<AnyElement> {
    let vp = app.controller.viewport;
    let mut out = Vec::new();

    // Editor nodes: the Verilog editor inside the first Editor node body (zero per-frame clones).
    let first_editor_rect = app
        .controller
        .board_graph()
        .nodes
        .iter()
        .find(|n| matches!(n.kind, SchematicNodeKind::Editor { .. }))
        .map(|n| node_rect(vp, n));
    if let Some((x, y, w, h)) = first_editor_rect {
        let ed_id = app.verilog_editor.entity_id();
        if ui.read(cx).overlays.verilog_subscribed != Some(ed_id) {
            ui.update(cx, |s, _| s.overlays.verilog_subscribed = Some(ed_id));
            let text = app.verilog_editor.read(cx).value().to_string();
            if text != app.controller.verilog_source {
                app.controller.set_code_for_tab(EditorTab::Verilog, text);
            }
            cx.subscribe(&app.verilog_editor, |app: &mut BitLevelApp, state, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    app.controller
                        .set_code_for_tab(EditorTab::Verilog, state.read(cx).value().to_string());
                }
            })
            .detach();
        }
        let focused = app.verilog_editor.read(cx).focus_handle(cx).is_focused(window);
        let top = PANEL_TITLE_H * vp.zoom;
        let body = crate::code_editor::render_vim_wrapped_editor_scaled(
            &app.verilog_editor,
            EditorTab::Verilog,
            Some(13.0 * vp.zoom),
            cx,
        );
        out.push(
            div()
                .id("editor-node")
                .absolute()
                .left(px(x))
                .top(px(y + top))
                .w(px(w))
                .h(px((h - top - EDITOR_FOOTER * vp.zoom).max(0.0)))
                .overflow_hidden()
                .occlude()
                .when(focused, |d| d.shadow(theme::focus_ring_shadows()))
                .child(body)
                .into_any_element(),
        );
    }

    // Note being edited.
    let note = ui.read(cx).overlays.note_edit.clone();
    if let Some((id, state)) = note {
        match app.controller.board_graph().node(id) {
            Some(n) => {
                let (x, y, w, h) = node_rect(vp, n);
                let canvas_focus = ui.read(cx).canvas_focus.clone();
                let ta = Textarea::new(&state)
                    .appearance(false)
                    .bordered(false)
                    .h_full()
                    .p_0()
                    .text_size(zoom_text_px(theme::T13, vp.zoom));
                out.push(
                    div()
                        .id("note-edit")
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(w))
                        .h(px(h))
                        .p(zoom_px(8.0, vp.zoom))
                        .rounded(zoom_px(6.0, vp.zoom))
                        .bg(rgb(theme::STEEL_700))
                        .shadow(theme::focus_ring_shadows())
                        .occlude()
                        .text_size(zoom_text_px(theme::T13, vp.zoom))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                            if ev.keystroke.key == "escape" {
                                window.focus(&canvas_focus, cx);
                                cx.stop_propagation();
                            }
                        })
                        .child(ta)
                        .into_any_element(),
                );
            }
            None => ui.update(cx, |s, _| s.overlays.note_edit = None),
        }
    }

    let hovered = ui.read(cx).hovered_node;
    let expand_nodes: Vec<(NodeId, f32, f32, f32)> = app
        .controller
        .board_graph()
        .nodes
        .iter()
        .filter(|n| {
            is_expandable_node(&n.kind)
                && (app.controller.selected.contains(&n.id) || hovered == Some(n.id))
        })
        .map(|n| {
            let (nx, ny, nw, _) = node_rect(vp, n);
            (n.id, nx, ny, nw)
        })
        .collect();
    let btn_sz = (22.0 * vp.zoom).clamp(16.0, 24.0);
    let btn_pad = (4.0 * vp.zoom).clamp(2.0, 6.0);
    for (nid, nx, ny, nw) in expand_nodes {
        if nw < btn_sz + btn_pad * 2.0 {
            continue;
        }
        out.push(
            div()
                .id(SharedString::from(format!("node-fs-btn-{}", nid.0)))
                .absolute()
                .left(px(nx + nw - btn_sz - btn_pad))
                .top(px(ny + btn_pad))
                .w(px(btn_sz))
                .h(px(btn_sz))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.0))
                .bg(rgba(0x0C1016CC))
                .cursor(CursorStyle::PointingHand)
                .text_size(px((btn_sz * 0.62).max(10.0)))
                .text_color(rgb(theme::INK_2))
                .hover(|s| s.bg(rgb(theme::STEEL_600)).text_color(rgb(theme::INK)))
                .tooltip(|w, cx| crate::mission_bar::tooltip("Fullscreen node", None, w, cx))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.enter_fullscreen_target(FullscreenTarget::Node(nid), cx);
                }))
                .child("⤢")
                .into_any_element(),
        );
    }

    let canvas_focused = ui.read(cx).canvas_focus.is_focused(window);
    out.extend(crate::system_board::overlays(app, canvas_focused, window, cx));
    out.extend(render_card(app, ui, window, cx));

    // Text fields on the board: app and board shortcuts stay quiet while one has focus.
    let overlays = &ui.read(cx).overlays;
    let mut focus: Vec<FocusHandle> = overlays
        .note_edit
        .iter()
        .map(|(_, st)| st.read(cx).focus_handle(cx))
        .collect();
    if let Some(card) = &overlays.card {
        focus.extend(
            card.base
                .iter()
                .chain(card.register.iter().map(|(_, st)| st))
                .chain(card.component_name.iter())
                .chain(card.port_name.iter())
                .map(|st| st.read(cx).focus_handle(cx)),
        );
        focus.push(card.bind_focus.clone());
    }
    app.board_text_focus = focus;
    app.board_canvas_focus = Some(ui.read(cx).canvas_focus.clone());
    out
}

/// Estimated properties card height at 1.0x zoom for a given node kind.
fn card_base_height(kind: &SchematicNodeKind, is_user_custom: bool, is_editing_comp: bool) -> f32 {
    let mut h = 24.0 + 20.0; // vertical padding + title
    match kind {
        SchematicNodeKind::Device(d) => {
            if d.base().is_some() {
                h += 36.0;
            }
            if crate::controller::device_register(d).is_some() {
                h += 36.0;
            }
            match d {
                DeviceKind::Cartridge { .. } | DeviceKind::Ram { .. } => h += 56.0,
                DeviceKind::Keyboard { .. } => h += 60.0,
                _ => {}
            }
        }
        SchematicNodeKind::CustomComponent(_) => {
            h += if is_user_custom { 104.0 } else { 24.0 };
        }
        SchematicNodeKind::InputPort { width, .. } => {
            if *width == 1 && !is_editing_comp {
                h += 36.0;
            }
            if is_editing_comp {
                h += 76.0;
            }
        }
        SchematicNodeKind::OutputPort { .. } | SchematicNodeKind::InOutPort { .. }
            if is_editing_comp =>
        {
            h += 76.0;
        }
        _ => {}
    }
    h
}

fn rect_overlap_area(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> f32 {
    let ix = (a.0 + a.2).min(b.0 + b.2) - a.0.max(b.0);
    let iy = (a.1 + a.3).min(b.1 + b.3) - a.1.max(b.1);
    if ix > 0.0 && iy > 0.0 { ix * iy } else { 0.0 }
}

/// Place the properties card inside `(bw, bh)` with safe margins, avoiding the node body, its
/// pin/wire sides, and sibling nodes as much as possible.
#[allow(clippy::too_many_arguments)]
fn choose_card_origin(
    node_screen: (f32, f32, f32, f32),
    board_size: (f32, f32),
    card_size: (f32, f32),
    scale: f32,
    has_left_pins: bool,
    has_right_pins: bool,
    other_nodes: &[(f32, f32, f32, f32)],
) -> (f32, f32) {
    let (nx, ny, nw, nh) = node_screen;
    let (bw, bh) = board_size;
    let (cw, ch) = card_size;
    let gap = CARD_GAP * scale;
    let m = CARD_EDGE_MARGIN;
    let max_x = (bw - cw - m).max(m);
    let max_y = (bh - ch - m).max(m);
    let clamp_pt = |rx: f32, ry: f32| (rx.clamp(m, max_x), ry.clamp(m, max_y));

    let left = clamp_pt(nx - gap - cw, ny);
    let right = clamp_pt(nx + nw + gap, ny);
    let below = clamp_pt(nx, ny + nh + gap);
    let above = clamp_pt(nx, ny - gap - ch);

    // Order candidates to avoid the primary wire/pin side first.
    let candidates = if has_left_pins && has_right_pins {
        [below, above, left, right]
    } else if has_right_pins {
        [left, below, above, right]
    } else {
        [right, below, above, left]
    };

    let pin_zone_w = 48.0 * scale;
    let left_wire_zone = has_left_pins.then_some((nx - pin_zone_w, ny, pin_zone_w, nh));
    let right_wire_zone = has_right_pins.then_some((nx + nw, ny, pin_zone_w, nh));

    let mut best = candidates[0];
    let mut best_score = f32::INFINITY;
    for (tie, &(cx, cy)) in candidates.iter().enumerate() {
        let cr = (cx, cy, cw, ch);
        let self_overlap = rect_overlap_area(cr, node_screen);
        let wire_overlap = left_wire_zone.map_or(0.0, |z| rect_overlap_area(cr, z))
            + right_wire_zone.map_or(0.0, |z| rect_overlap_area(cr, z));
        let sibling_overlap: f32 = other_nodes.iter().map(|&on| rect_overlap_area(cr, on)).sum();
        let score = self_overlap * 100.0 + wire_overlap * 20.0 + sibling_overlap * 5.0 + (tie as f32);
        if score < best_score {
            best_score = score;
            best = (cx, cy);
        }
    }
    best
}

/// Screen rect `(x, y, w, h)` of a node, relative to the board's top-left corner.
pub(crate) fn node_rect(vp: Viewport, n: &SchematicNode) -> (f32, f32, f32, f32) {
    (
        vp.pan.x + n.position.x * vp.zoom,
        vp.pan.y + n.position.y * vp.zoom,
        n.size.x * vp.zoom,
        n.size.y * vp.zoom,
    )
}

fn start_note_edit(
    app: &mut BitLevelApp,
    ui: &Entity<SchematicUiState>,
    id: NodeId,
    text: String,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) {
    let state = cx.new(|cx| TextareaState::new(window, cx).default_value(text));
    let ui_sub = ui.clone();
    cx.subscribe(&state, move |app: &mut BitLevelApp, state, ev: &InputEvent, cx| match ev {
        InputEvent::Change => {
            app.controller.set_note_text(id, state.read(cx).value().to_string());
            cx.notify();
        }
        InputEvent::Blur => {
            ui_sub.update(cx, |s, _| s.overlays.note_edit = None);
            cx.notify();
        }
        _ => {}
    })
    .detach();
    app.controller.end_setting_edit(); // this edit gets its own undo step, on the first change
    state.update(cx, |s, cx| s.focus(window, cx));
    ui.update(cx, |s, _| s.overlays.note_edit = Some((id, state)));
}

/// Clamped floating properties card box size (keeps card typography at steady 1.0x UI scale).
fn card_box_size(avail_w: f32, avail_h: f32, base_h: f32) -> (f32, f32) {
    (CARD_W.min(avail_w), base_h.min(avail_h))
}

/// The properties card for the clicked node, if it has settings.
fn render_card(
    app: &mut BitLevelApp,
    ui: &Entity<SchematicUiState>,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Option<AnyElement> {
    let Some(id) = app.controller.properties_card() else {
        ui.update(cx, |s, _| s.overlays.card = None);
        return None;
    };
    let node = app.controller.board_graph().node(id)?.clone();
    let undo_epoch = app.controller.undo_epoch;
    let editing_comp = app.controller.editing_component().is_some();
    let is_user_custom = match &node.kind {
        SchematicNodeKind::CustomComponent(comp_ref) => app.controller.is_user_custom_component(comp_ref),
        _ => false,
    };
    let text_field_focused = ui.read(cx).overlays.card.as_ref().is_some_and(|c| {
        c.node == id
            && (c.component_name
                .as_ref()
                .is_some_and(|st| st.read(cx).focus_handle(cx).is_focused(window))
                || c.port_name
                    .as_ref()
                    .is_some_and(|st| st.read(cx).focus_handle(cx).is_focused(window)))
    });
    if ui.read(cx).overlays.card.as_ref().is_none_or(|c| {
        c.node != id || (c.undo_epoch != undo_epoch && !text_field_focused)
    }) {
        app.controller.end_setting_edit();
        let card = build_card(app, &node, undo_epoch, window, cx);
        ui.update(cx, |s, _| s.overlays.card = Some(card));
    }
    let (base, register, component_name, port_name, bind_focus) = {
        let c = ui.read(cx).overlays.card.as_ref()?;
        (
            c.base.clone(),
            c.register.clone(),
            c.component_name.clone(),
            c.port_name.clone(),
            c.bind_focus.clone(),
        )
    };

    let vp = app.controller.viewport;
    let node_screen = node_rect(vp, &node);
    let board = ui.read(cx).canvas_bounds.get().size;
    let (bw, bh) = (board.width.as_f32(), board.height.as_f32());
    let base_h = card_base_height(&node.kind, is_user_custom, editing_comp);
    let avail_w = if bw > 1.0 {
        (bw - CARD_EDGE_MARGIN * 2.0).max(24.0)
    } else {
        CARD_W
    };
    let avail_h = if bh > 1.0 {
        (bh - CARD_EDGE_MARGIN * 2.0).max(24.0)
    } else {
        base_h
    };
    // Keep floating inspector card typography at a steady 1.0x UI scale so zooming the board
    // never shrinks, blows up, or snaps card labels and input fields.
    let scale = 1.0_f32;
    let (card_w, card_h) = card_box_size(avail_w, avail_h, base_h);
    let has_left_pins = node.pins.iter().any(|p| p.offset.x <= 1.0);
    let has_right_pins = node
        .pins
        .iter()
        .any(|p| (p.offset.x - node.size.x).abs() <= 1.5);
    let other_nodes: Vec<(f32, f32, f32, f32)> = app
        .controller
        .board_graph()
        .nodes
        .iter()
        .filter(|n| n.id != id)
        .map(|n| node_rect(vp, n))
        .collect();
    let (card_x, card_y) = choose_card_origin(
        node_screen,
        (bw, bh),
        (card_w, card_h),
        scale,
        has_left_pins,
        has_right_pins,
        &other_nodes,
    );
    let canvas_focus = ui.read(cx).canvas_focus.clone();
    let mut card = div()
        .id("properties-card")
        .absolute()
        .left(px(card_x))
        .top(px(card_y))
        .w(px(card_w))
        .max_w(px(avail_w))
        .max_h(px(avail_h))
        .overflow_hidden()
        .v_flex()
        .gap(zoom_px(8.0, scale))
        .p(zoom_px(12.0, scale))
        .rounded(zoom_px(6.0, scale))
        .bg(rgb(theme::STEEL_700))
        .text_size(zoom_text_px(theme::T13, scale))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_key_down(cx.listener(move |app, ev: &KeyDownEvent, window, cx| {
            if ev.keystroke.key == "escape" {
                app.controller.clear_selection();
                window.focus(&canvas_focus, cx);
                cx.stop_propagation();
                cx.notify();
            }
        }));

    let title = match &node.kind {
        SchematicNodeKind::Device(d) => d.title().to_string(),
        SchematicNodeKind::CustomComponent(comp_ref) => app
            .controller
            .custom_component_def(comp_ref)
            .map(|d| d.display_name.clone())
            .unwrap_or_else(|| comp_ref.id.0.clone()),
        _ => app.controller.port_display_label(&node.label),
    };
    card = card.child(
        div()
            .h_flex()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(rgb(theme::INK_2))
                    .child(title),
            )
            .child(
                materials::plate_button("card-fullscreen-node", "⤢", PlateKind::Ghost, false)
                    .w(px(22.0))
                    .h(px(22.0))
                    .px_0()
                    .text_size(px(theme::T13))
                    .tooltip(|w, cx| crate::mission_bar::tooltip("Fullscreen node", None, w, cx))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.enter_fullscreen_target(FullscreenTarget::Node(id), cx);
                    })),
            ),
    );

    if let Some(state) = base {
        card = card.child(addr_row("Address", &state, scale, cx));
    }
    if let Some((label, state)) = register {
        card = card.child(addr_row(label, &state, scale, cx));
    }
    match &node.kind {
        SchematicNodeKind::Device(DeviceKind::Cartridge { .. }) => {
            card = card.child(file_row(app, id, "card-load-file", "Load file…", "Load file", scale, cx));
        }
        SchematicNodeKind::Device(DeviceKind::Ram { .. }) => {
            card = card.child(file_row(app, id, "card-load-program", "Load program…", "Load program", scale, cx));
        }
        SchematicNodeKind::Device(DeviceKind::Keyboard { .. }) => {
            // On a machine every key goes to it; on gates Delete stays with the board.
            let hint = if crate::system_board::keyboard_wired_to_bus(app.controller.board_graph(), id) {
                "Select it alone to play: keys go to the machine. ⌘Esc lets go."
            } else {
                "Select it alone and type. Delete still removes it."
            };
            card = card.child(div().text_color(rgb(theme::INK_3)).child(hint));
        }
        SchematicNodeKind::CustomComponent(comp_ref) => {
            let ins = node.pins.iter().filter(|p| p.dir != PortDir::Output).count();
            let outs = node.pins.iter().filter(|p| p.dir == PortDir::Output).count();
            let summary = format!("{ins} in · {outs} out");
            if let Some(name_state) = component_name {
                card = card.child(text_row("Rename", &name_state, scale));
                let ui_edit = ui.clone();
                let focus_edit = ui.read(cx).canvas_focus.clone();
                let edit_btn = materials::plate_button(
                    "card-edit-def",
                    "Edit Definition",
                    if editing_comp {
                        PlateKind::Secondary
                    } else {
                        PlateKind::Primary
                    },
                    false,
                )
                .h(px((28.0 * scale).max(8.0)))
                .px(zoom_px(10.0, scale))
                .rounded(zoom_px(4.0, scale))
                .text_size(zoom_text_px(theme::T13, scale));
                let edit_btn = if editing_comp {
                    edit_btn
                        .opacity(0.45)
                        .cursor(CursorStyle::Arrow)
                        .tooltip(|w, cx| {
                            crate::mission_bar::tooltip(
                                "Save or cancel the current edit first",
                                None,
                                w,
                                cx,
                            )
                        })
                } else {
                    edit_btn.focus_ring().on_click(cx.listener(move |app, _, window, cx| {
                        let live_ref = match app.controller.board_graph().node(id).map(|n| &n.kind) {
                            Some(SchematicNodeKind::CustomComponent(r)) => r.clone(),
                            _ => return,
                        };
                        ui_edit.update(cx, |s, _| s.overlays.card = None);
                        match app.controller.begin_edit_component_definition(live_ref) {
                            Ok(()) => window.focus(&focus_edit, cx),
                            Err(err) => app.set_status(err, true, cx),
                        }
                        cx.notify();
                    }))
                };
                card = card.child(edit_btn);
                card = card.child(
                    div()
                        .text_size(zoom_text_px(theme::T11, scale))
                        .text_color(rgb(theme::INK_3))
                        .child(summary),
                );
            } else {
                card = card.child(
                    div()
                        .text_size(zoom_text_px(theme::T11, scale))
                        .text_color(rgb(theme::INK_3))
                        .child(format!("Reference IC · {summary} · {}", comp_ref.display_tag())),
                );
            }
        }
        SchematicNodeKind::InputPort { width, key, .. } => {
            if let Some(name_state) = port_name {
                card = card.child(text_row("Name", &name_state, scale));
                card = card.child(port_width_row(id, *width, scale, cx));
            }
            if *width == 1 && !editing_comp {
                let board = ui.read(cx).canvas_focus.clone();
                card = card.child(key_row(id, key.clone(), &bind_focus, board, scale, window, cx));
            }
        }
        SchematicNodeKind::OutputPort { width, .. } | SchematicNodeKind::InOutPort { width, .. } => {
            if let Some(name_state) = port_name {
                card = card.child(text_row("Name", &name_state, scale));
                card = card.child(port_width_row(id, *width, scale, cx));
            }
        }
        _ => {}
    }
    Some(card.into_any_element())
}

fn build_card(
    app: &BitLevelApp,
    node: &SchematicNode,
    undo_epoch: u64,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Card {
    let id = node.id;
    let mut field = |value: u32, register: bool| {
        let state = cx.new(|cx| InputState::new(window, cx).default_value(format_addr(value)));
        cx.subscribe(&state, move |app: &mut BitLevelApp, state, ev: &InputEvent, cx| {
            if !matches!(ev, InputEvent::Change) {
                return;
            }
            if let Some(addr) = valid_addr(&state.read(cx).value()) {
                if register {
                    app.controller.set_device_register(id, addr);
                } else {
                    app.controller.set_device_base(id, addr);
                }
            }
            cx.notify();
        })
        .detach();
        state
    };
    let (base, register) = match &node.kind {
        SchematicNodeKind::Device(d) => (
            d.base().map(|b| field(b, false)),
            crate::controller::device_register(d).map(|(label, r)| (label, field(r, true))),
        ),
        _ => (None, None),
    };
    let component_name = match &node.kind {
        SchematicNodeKind::CustomComponent(comp_ref)
            if app.controller.is_user_custom_component(comp_ref) =>
        {
            let initial = app
                .controller
                .custom_component_def(comp_ref)
                .map(|d| d.display_name.clone())
                .unwrap_or_else(|| comp_ref.id.0.clone());
            let state = cx.new(|cx| InputState::new(window, cx).default_value(initial));
            cx.subscribe(&state, move |app: &mut BitLevelApp, state, ev: &InputEvent, cx| {
                if !matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    return;
                }
                let live_ref = match app.controller.board_graph().node(id).map(|n| &n.kind) {
                    Some(SchematicNodeKind::CustomComponent(r)) => r.clone(),
                    _ => return,
                };
                let value = state.read(cx).value().to_string();
                let trimmed = value.trim();
                if trimmed.is_empty() {
                    return;
                }
                match app.controller.rename_custom_component(&live_ref, trimmed) {
                    Ok(()) => cx.notify(),
                    Err(err) => app.set_status(err, true, cx),
                }
            })
            .detach();
            Some(state)
        }
        _ => None,
    };
    let port_name = if app.controller.editing_component().is_some() {
        match &node.kind {
            SchematicNodeKind::InputPort { name, .. }
            | SchematicNodeKind::OutputPort { name, .. }
            | SchematicNodeKind::InOutPort { name, .. } => {
                let initial = name.clone();
                let state = cx.new(|cx| InputState::new(window, cx).default_value(initial));
                cx.subscribe(&state, move |app: &mut BitLevelApp, state, ev: &InputEvent, cx| {
                    if !matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        return;
                    }
                    let current = match app.controller.board_graph().node(id).map(|n| &n.kind) {
                        Some(
                            SchematicNodeKind::InputPort { name, .. }
                            | SchematicNodeKind::OutputPort { name, .. }
                            | SchematicNodeKind::InOutPort { name, .. },
                        ) => name.clone(),
                        _ => return,
                    };
                    let value = state.read(cx).value().to_string();
                    let trimmed = value.trim();
                    if trimmed.is_empty() || trimmed == current {
                        return;
                    }
                    match app.controller.rename_component_port(id, trimmed) {
                        Ok(()) => cx.notify(),
                        Err(err) => app.set_status(err, true, cx),
                    }
                })
                .detach();
                Some(state)
            }
            _ => None,
        }
    } else {
        None
    };
    Card {
        node: id,
        undo_epoch,
        base,
        register,
        component_name,
        port_name,
        bind_focus: cx.focus_handle(),
    }
}

fn row(label: &'static str, scale: f32, field: impl IntoElement) -> Div {
    div()
        .h_flex()
        .items_center()
        .justify_between()
        .gap(zoom_px(8.0, scale))
        .child(div().flex_shrink_0().text_color(rgb(theme::INK_3)).child(label))
        .child(field)
}

/// Plain text field row (e.g., component Rename or port name).
fn text_row(label: &'static str, state: &Entity<InputState>, scale: f32) -> Div {
    let input = Input::new(state)
        .appearance(false)
        .bordered(false)
        .h_full()
        .p_0()
        .font_family(theme::FONT_MONO)
        .text_size(zoom_text_px(theme::T13, scale));
    row(
        label,
        scale,
        div()
            .w(zoom_px(120.0, scale))
            .h(px((28.0 * scale).max(8.0)))
            .px(zoom_px(4.0, scale))
            .rounded(zoom_px(4.0, scale))
            .bg(rgb(theme::STEEL_800))
            .font_family(theme::FONT_MONO)
            .text_size(zoom_text_px(theme::T13, scale))
            .text_color(rgb(theme::INK))
            .child(input),
    )
}

/// Port bit-width selector pills (`1b`, `4b`, `8b`, `16b`, `32b`) when editing a component pin.
fn port_width_row(id: NodeId, current: usize, scale: f32, cx: &mut Context<BitLevelApp>) -> Div {
    const WIDTHS: [usize; 5] = [1, 4, 8, 16, 32];
    let mut pills = div().h_flex().gap(zoom_px(3.0, scale));
    for w in WIDTHS {
        let active = current == w;
        pills = pills.child(
            materials::plate_button(
                SharedString::from(format!("port-w-{w}")),
                format!("{w}"),
                if active {
                    PlateKind::Primary
                } else {
                    PlateKind::Secondary
                },
                false,
            )
            .h(px((22.0 * scale).max(8.0)))
            .px(zoom_px(5.0, scale))
            .rounded(zoom_px(3.0, scale))
            .text_size(zoom_text_px(theme::T11, scale))
            .on_click(cx.listener(move |app, _, _, cx| {
                if let Err(err) = app.controller.set_component_port_width(id, w) {
                    app.set_status(err, true, cx);
                }
                cx.notify();
            })),
        );
    }
    row("Bits", scale, pills)
}

/// Hex address field; the text turns red while it isn't a word-aligned hex address.
fn addr_row(label: &'static str, state: &Entity<InputState>, scale: f32, cx: &App) -> Div {
    let ok = valid_addr(&state.read(cx).value()).is_some();
    let input = Input::new(state)
        .appearance(false)
        .bordered(false)
        .h_full()
        .p_0()
        .font_family(theme::FONT_MONO)
        .text_size(zoom_text_px(theme::T13, scale));
    row(
        label,
        scale,
        div()
            .w(zoom_px(120.0, scale))
            .h(px((28.0 * scale).max(8.0)))
            .px(zoom_px(4.0, scale))
            .rounded(zoom_px(4.0, scale))
            .bg(rgb(theme::STEEL_800))
            .font_family(theme::FONT_MONO)
            .text_size(zoom_text_px(theme::T13, scale))
            .text_color(rgb(if ok { theme::INK } else { theme::SIG_X }))
            .child(input),
    )
}

/// `Load file…` button plus the loaded file's name.
fn file_row(
    app: &BitLevelApp,
    id: NodeId,
    button_id: &'static str,
    label: &'static str,
    prompt: &'static str,
    scale: f32,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let name = app.controller.device_file(id).map(|p| file_label(p));
    div()
        .v_flex()
        .gap(zoom_px(4.0, scale))
        .child(
            materials::plate_button(button_id, label, PlateKind::Secondary, false)
                .h(px((28.0 * scale).max(8.0)))
                .px(zoom_px(10.0, scale))
                .rounded(zoom_px(4.0, scale))
                .text_size(zoom_text_px(theme::T13, scale))
                .focus_ring()
                .on_click(cx.listener(move |_, _, window, cx| prompt_device_file(id, prompt, window, cx))),
        )
        .children(name.map(|n| {
            div()
                .text_size(zoom_text_px(theme::T11, scale))
                .text_color(rgb(theme::INK_3))
                .text_ellipsis()
                .whitespace_nowrap()
                .overflow_hidden()
                .child(n)
        }))
}

/// Key binding of a 1-bit input: click the field, press a key.
fn key_row(
    id: NodeId,
    key: Option<String>,
    focus: &FocusHandle,
    board: FocusHandle,
    scale: f32,
    window: &Window,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let listening = focus.is_focused(window);
    let text = match (&key, listening) {
        (_, true) => "Press a key".to_string(),
        (Some(k), false) => k.clone(),
        (None, false) => "None".to_string(),
    };
    let field_focus = focus.clone();
    let field = div()
        .id("card-bind-key")
        .track_focus(focus)
        .h(px((28.0 * scale).max(8.0)))
        .min_w(zoom_px(72.0, scale))
        .px(zoom_px(8.0, scale))
        .flex()
        .items_center()
        .justify_center()
        .rounded(zoom_px(4.0, scale))
        .bg(rgb(theme::STEEL_800))
        .cursor(CursorStyle::PointingHand)
        .font_family(theme::FONT_MONO)
        .text_size(zoom_text_px(theme::T13, scale))
        .text_color(rgb(if key.is_some() || listening { theme::INK } else { theme::INK_3 }))
        .when(listening, |d| d.shadow(theme::focus_ring_shadows()))
        .on_click(move |_, window, cx| window.focus(&field_focus, cx))
        .on_key_down(cx.listener(move |app, ev: &KeyDownEvent, window, cx| {
            let k = ev.keystroke.key.as_str();
            if k != "escape" && !matches!(k, "shift" | "control" | "alt" | "platform" | "function") {
                app.controller.set_input_key(id, Some(k.to_string()));
            }
            window.focus(&board, cx);
            cx.stop_propagation();
            cx.notify();
        }))
        .child(text);
    let clear = key.is_some().then(|| {
        materials::plate_button("card-unbind-key", "×", PlateKind::Ghost, false)
            .w(px((28.0 * scale).max(8.0)))
            .h(px((28.0 * scale).max(8.0)))
            .px_0()
            .text_size(zoom_text_px(theme::T13, scale))
            .focus_ring()
            .on_click(cx.listener(move |app, _, _, cx| {
                app.controller.set_input_key(id, None);
                cx.notify();
            }))
    });
    row("Key", scale, div().h_flex().gap(zoom_px(4.0, scale)).child(field).children(clear))
}

// ---------------------------------------------------------------------------------------------
// Files for Cartridge / RAM nodes: the path is remembered on this machine (device_files.json
// next to progress.json), keyed by project and node; the bytes are never stored anywhere.
// ---------------------------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Default)]
struct DeviceFilePrefs {
    files: BTreeMap<String, PathBuf>,
}

fn prefs_path() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("BitLevel").join("device_files.json"))
}

/// Remembered device files (empty if none or unreadable).
pub(crate) fn load_device_files() -> BTreeMap<String, PathBuf> {
    prefs_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|json| serde_json::from_str::<DeviceFilePrefs>(&json).ok())
        .map(|p| p.files)
        .unwrap_or_default()
}

fn save_device_files(files: &BTreeMap<String, PathBuf>) {
    let Some(file) = prefs_path() else { return };
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let prefs = DeviceFilePrefs { files: files.clone() };
    if let Ok(json) = serde_json::to_string(&prefs) {
        let _ = std::fs::write(file, json);
    }
}

pub(crate) fn prompt_device_file(id: NodeId, prompt: &'static str, window: &mut Window, cx: &mut Context<BitLevelApp>) {
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(prompt.into()),
    });
    cx.spawn_in(window, async move |this, cx| {
        let Ok(Ok(Some(paths))) = picked.await else {
            return;
        };
        let Some(path) = paths.into_iter().next() else {
            return;
        };
        let _ = this.update(cx, |app, cx| set_device_file(app, id, &path, cx));
    })
    .detach();
}

/// Remember `path` for a Cartridge / RAM node (any readable file).
pub(crate) fn set_device_file(app: &mut BitLevelApp, id: NodeId, path: &Path, cx: &mut Context<BitLevelApp>) {
    let name = file_label(path);
    if std::fs::metadata(path).is_err() {
        app.set_status(format!("Couldn't read {name}."), true, cx);
        return;
    }
    let Some(key) = app.controller.device_file_key(id) else { return };
    app.controller.set_device_file(key, path.to_path_buf());
    save_device_files(&app.controller.device_files);
    app.set_status(format!("Loaded {name}."), false, cx);
}

/// Full-window focus view for any board node (`FullscreenTarget::Node(id)`), keeping all UI
/// typography at steady 13px/11px sizes independent of canvas zoom.
pub fn render_fullscreen_node(
    app: &mut BitLevelApp,
    id: NodeId,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    if let Some(device_view) = crate::system_board::render_fullscreen_device(app, id, window, cx) {
        return device_view;
    }

    let Some(node) = app.controller.board_graph().node(id).cloned() else {
        return fullscreen_shell(
            "Node Unavailable",
            "Missing",
            None,
            div()
                .p_8()
                .text_size(px(theme::T13))
                .text_color(rgb(theme::INK_3))
                .child("This node is no longer on the board."),
        );
    };

    match &node.kind {
        SchematicNodeKind::Editor { .. } => {
            let body = crate::code_editor::render_vim_wrapped_editor_scaled(
                &app.verilog_editor,
                EditorTab::Verilog,
                None,
                cx,
            );
            let badge = match &app.controller.synth_error {
                Some(err) => Some((format!("Synthesis error: {err}"), theme::SIG_X)),
                None => Some(("Synthesizing live".to_string(), theme::SIG_ONE)),
            };
            fullscreen_shell(
                format!("{} · Verilog Editor", node.label),
                "Verilog",
                badge,
                div().flex_1().min_w_0().min_h_0().size_full().child(body),
            )
        }
        SchematicNodeKind::Note { text } => {
            #[derive(Default)]
            struct FullscreenNoteState {
                entry: Option<(NodeId, Entity<TextareaState>)>,
            }
            let holder = window.use_keyed_state("bitlevel-fullscreen-note", cx, |_, _| {
                FullscreenNoteState::default()
            });
            let state_entity = {
                let existing = holder.read(cx).entry.clone();
                if let Some((eid, st)) = existing
                    && eid == id
                {
                    st
                } else {
                    let st = cx.new(|cx| TextareaState::new(window, cx).default_value(text.clone()));
                    cx.subscribe(&st, move |app: &mut BitLevelApp, state, ev: &InputEvent, cx| {
                        if matches!(ev, InputEvent::Change) {
                            app.controller
                                .set_note_text(id, state.read(cx).value().to_string());
                            cx.notify();
                        }
                    })
                    .detach();
                    holder.update(cx, |h, _| h.entry = Some((id, st.clone())));
                    st
                }
            };
            let focused = state_entity.read(cx).focus_handle(cx).is_focused(window);
            if !focused && state_entity.read(cx).value().as_ref() != text.as_str() {
                let updated = text.clone();
                state_entity.update(cx, |s, cx| s.set_value(updated, window, cx));
            }
            app.board_text_focus = vec![state_entity.read(cx).focus_handle(cx)];

            let ta = Textarea::new(&state_entity)
                .appearance(false)
                .bordered(false)
                .h_full()
                .text_size(px(theme::T15));
            let app_focus = app.focus_handle.clone();

            fullscreen_shell(
                format!("{} · Note", node.label),
                "Note",
                None,
                div()
                    .flex_1()
                    .min_h_0()
                    .p_8()
                    .child(
                        div()
                            .size_full()
                            .max_w(px(760.0))
                            .mx_auto()
                            .p_5()
                            .rounded(px(6.0))
                            .bg(rgb(theme::STEEL_900))
                            .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                                if ev.keystroke.key == "escape" {
                                    window.focus(&app_focus, cx);
                                    cx.stop_propagation();
                                }
                            })
                            .child(ta),
                    ),
            )
        }
        SchematicNodeKind::Device(DeviceKind::Keyboard { base }) => {
            let readout = crate::system_board::keyboard_readout(app, id);
            let bus_wired = crate::system_board::keyboard_wired_to_bus(app.controller.board_graph(), id);
            let primary = readout
                .as_ref()
                .map(|k| format!("{} · 0x{:02X}", k.label, k.ascii_or_code))
                .unwrap_or_else(|| "– (no key pressed)".to_string());
            let secondary = readout.as_ref().and_then(|k| {
                k.doom_key_code.map(|dk| {
                    if let Some(dn) = k.doom_name {
                        format!("Doom 0x{dk:02X} · {dn}")
                    } else {
                        format!("Doom 0x{dk:02X}")
                    }
                })
            });
            fullscreen_shell(
                format!("Keyboard · {}", format_addr(*base)),
                "MMIO",
                Some((
                    if bus_wired {
                        "Wired to Memory Bus".to_string()
                    } else {
                        "Gate-level / Standalone".to_string()
                    },
                    if bus_wired { theme::SIG_ONE } else { theme::INK_3 },
                )),
                div()
                    .flex_1()
                    .min_h_0()
                    .p_8()
                    .child(
                        div()
                            .v_flex()
                            .max_w(px(640.0))
                            .mx_auto()
                            .gap_4()
                            .p_6()
                            .rounded(px(6.0))
                            .bg(rgb(theme::STEEL_900))
                            .child(
                                div()
                                    .font_family(theme::FONT_MONO)
                                    .text_size(px(theme::T20))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(if readout.is_some() {
                                        theme::SIG_ONE
                                    } else {
                                        theme::INK_3
                                    }))
                                    .child(primary),
                            )
                            .when_some(secondary, |c, s| {
                                c.child(
                                    div()
                                        .font_family(theme::FONT_MONO)
                                        .text_size(px(theme::T15))
                                        .text_color(rgb(theme::AMBER))
                                        .child(s),
                                )
                            })
                            .child(fullscreen_pin_table(app, &node)),
                    ),
            )
        }
        SchematicNodeKind::Device(DeviceKind::MemoryBus) => {
            let devices: Vec<(String, String)> = app
                .controller
                .board_graph()
                .nodes
                .iter()
                .filter_map(|n| match &n.kind {
                    SchematicNodeKind::Device(d) => d.base().map(|b| (d.title().to_string(), format_addr(b))),
                    _ => None,
                })
                .collect();
            fullscreen_shell(
                "Memory Bus · 32-bit Address Space",
                "Backplane",
                None,
                div()
                    .id("fs-membus-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_8()
                    .child(
                        div()
                            .v_flex()
                            .max_w(px(720.0))
                            .mx_auto()
                            .gap_4()
                            .child(
                                div()
                                    .v_flex()
                                    .gap_2()
                                    .p_4()
                                    .rounded(px(6.0))
                                    .bg(rgb(theme::STEEL_900))
                                    .child(
                                        div()
                                            .text_size(px(theme::T13))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme::INK))
                                            .child("Mapped Devices on Board"),
                                    )
                                    .children(devices.into_iter().map(|(title, addr)| {
                                        div()
                                            .h_flex()
                                            .justify_between()
                                            .py_1()
                                            .text_size(px(theme::T13))
                                            .child(div().text_color(rgb(theme::INK_2)).child(title))
                                            .child(
                                                div()
                                                    .font_family(theme::FONT_MONO)
                                                    .text_color(rgb(theme::SIG_BUS))
                                                    .child(addr),
                                            )
                                    })),
                            )
                            .child(fullscreen_pin_table(app, &node)),
                    ),
            )
        }
        SchematicNodeKind::Device(DeviceKind::Ram { base }) => {
            let loaded = app.controller.device_file(id).map(|p| file_label(p));
            fullscreen_shell(
                format!("RAM · {}", format_addr(*base)),
                "Memory",
                loaded.as_ref().map(|n| (format!("Program: {n}"), theme::SIG_ONE)),
                div()
                    .id("fs-ram-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_8()
                    .child(
                        div()
                            .v_flex()
                            .max_w(px(720.0))
                            .mx_auto()
                            .gap_4()
                            .child(
                                div()
                                    .h_flex()
                                    .items_center()
                                    .justify_between()
                                    .p_4()
                                    .rounded(px(6.0))
                                    .bg(rgb(theme::STEEL_900))
                                    .child(
                                        div()
                                            .text_size(px(theme::T13))
                                            .text_color(rgb(theme::INK_2))
                                            .child(
                                                loaded
                                                    .map(|n| format!("Loaded image: {n}"))
                                                    .unwrap_or_else(|| "No program file loaded.".to_string()),
                                            ),
                                    )
                                    .child(
                                        materials::plate_button(
                                            "fs-ram-load",
                                            "Load program…",
                                            PlateKind::Secondary,
                                            false,
                                        )
                                        .h(px(28.0))
                                        .on_click(cx.listener(move |_, _, window, cx| {
                                            prompt_device_file(id, "Load program", window, cx);
                                        })),
                                    ),
                            )
                            .child(fullscreen_pin_table(app, &node)),
                    ),
            )
        }
        SchematicNodeKind::Device(DeviceKind::Timer { base }) => fullscreen_shell(
            format!("Timer · {}", format_addr(*base)),
            "MMIO",
            Some((
                format!("Cycles {}", app.controller.waveform.total_cycles),
                theme::SIG_BUS,
            )),
            div()
                .id("fs-timer-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p_8()
                .child(div().max_w(px(720.0)).mx_auto().child(fullscreen_pin_table(app, &node))),
        ),
        SchematicNodeKind::CustomComponent(comp_ref) => {
            let def_name = app
                .controller
                .custom_component_def(comp_ref)
                .map(|d| d.display_name.clone())
                .unwrap_or_else(|| comp_ref.id.0.clone());
            let is_user = app.controller.is_user_custom_component(comp_ref);
            let comp_clone = comp_ref.clone();
            fullscreen_shell(
                format!("{def_name} · {}", comp_ref.display_tag()),
                "Component",
                None,
                div()
                    .id("fs-custom-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_8()
                    .child(
                        div()
                            .v_flex()
                            .max_w(px(720.0))
                            .mx_auto()
                            .gap_4()
                            .when(is_user && app.controller.editing_component().is_none(), |col| {
                                col.child(
                                    div().h_flex().justify_end().child(
                                        materials::plate_button(
                                            "fs-comp-edit-def",
                                            "Edit Definition on Board",
                                            PlateKind::Primary,
                                            false,
                                        )
                                        .on_click(cx.listener(move |app, _, _, cx| {
                                            match app
                                                .controller
                                                .begin_edit_component_definition(comp_clone.clone())
                                            {
                                                Ok(()) => {
                                                    app.enter_fullscreen_target(FullscreenTarget::Board, cx);
                                                }
                                                Err(err) => app.set_status(err, true, cx),
                                            }
                                        })),
                                    ),
                                )
                            })
                            .child(fullscreen_pin_table(app, &node)),
                    ),
            )
        }
        _ => fullscreen_shell(
            node.label.clone(),
            "Node",
            None,
            div()
                .id("fs-generic-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p_8()
                .child(div().max_w(px(720.0)).mx_auto().child(fullscreen_pin_table(app, &node))),
        ),
    }
}

fn fullscreen_shell(
    title: impl Into<SharedString>,
    kind_tag: &'static str,
    badge: Option<(String, u32)>,
    body: impl IntoElement,
) -> AnyElement {
    div()
        .v_flex()
        .size_full()
        .min_w_0()
        .min_h_0()
        .bg(rgb(theme::STEEL_950))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .flex_shrink_0()
                .h(px(48.0))
                .pl_6()
                .pr(px(284.0))
                .bg(rgb(theme::STEEL_900))
                .border_b_1()
                .border_color(rgb(theme::STEEL_700))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .px_2()
                                .py(px(2.0))
                                .rounded(px(3.0))
                                .bg(rgb(theme::STEEL_800))
                                .font_family(theme::FONT_MONO)
                                .text_size(px(theme::T11))
                                .text_color(rgb(theme::AMBER))
                                .child(kind_tag),
                        )
                        .child(
                            div()
                                .text_size(px(15.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::INK))
                                .child(title.into()),
                        ),
                )
                .when_some(badge, |hdr, (txt, col)| {
                    hdr.child(
                        div()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(theme::T11))
                            .text_color(rgb(col))
                            .child(txt),
                    )
                }),
        )
        .child(body)
        .into_any_element()
}

fn fullscreen_pin_table(app: &BitLevelApp, node: &SchematicNode) -> Div {
    div()
        .v_flex()
        .gap_2()
        .p_4()
        .rounded(px(6.0))
        .bg(rgb(theme::STEEL_900))
        .child(
            div()
                .text_size(px(theme::T13))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::INK))
                .child("Pins & Live Signals"),
        )
        .when(node.pins.is_empty(), |d| {
            d.child(
                div()
                    .text_size(px(theme::T13))
                    .text_color(rgb(theme::INK_3))
                    .child("This node has no pins."),
            )
        })
        .children(node.pins.iter().enumerate().map(|(idx, pin)| {
            let pid = PinId {
                node: node.id,
                index: idx as u16,
            };
            let val = app
                .controller
                .live_pin_value(pid)
                .map(|v| crate::gate_shapes::format_bus_pill_text(Some(&v), pin.width))
                .unwrap_or_else(|| format!("[{}b] –", pin.width));
            let dir_label = match pin.dir {
                PortDir::Input => "IN",
                PortDir::Output => "OUT",
                PortDir::InOut => "IO",
            };
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .py_1()
                .text_size(px(theme::T13))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .w(px(36.0))
                                .font_family(theme::FONT_MONO)
                                .text_size(px(theme::T11))
                                .text_color(rgb(theme::INK_3))
                                .child(dir_label),
                        )
                        .child(
                            div()
                                .font_family(theme::FONT_MONO)
                                .text_color(rgb(theme::INK))
                                .child(format!("{}[{}]", pin.name, pin.width)),
                        ),
                )
                .child(
                    div()
                        .font_family(theme::FONT_MONO)
                        .text_color(rgb(theme::SIG_BUS))
                        .child(val),
                )
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn card_stays_inside_the_board_and_avoids_wire_edges() {
        let card = (CARD_W, 180.0);
        // Right-pinned device: prefers left of node when room exists.
        let (lx, ly) = choose_card_origin((400.0, 100.0, 200.0, 80.0), (1000.0, 700.0), card, 1.0, false, true, &[]);
        assert_eq!((lx, ly), (400.0 - CARD_GAP - CARD_W, 100.0));
        // Both-sides-pinned device (e.g. Terminal): prefers below node so pins stay clear.
        let (bx, by) = choose_card_origin((200.0, 100.0, 352.0, 176.0), (1000.0, 700.0), card, 1.0, true, true, &[]);
        assert_eq!((bx, by), (200.0, 100.0 + 176.0 + CARD_GAP));
        // Zoomed-in node extending past window edges: card stays strictly clamped inside margins.
        let (cx, cy) = choose_card_origin((-120.0, -80.0, 1300.0, 900.0), (1000.0, 700.0), card, 1.0, false, true, &[]);
        assert!(cx >= CARD_EDGE_MARGIN && cx + card.0 <= 1000.0 - CARD_EDGE_MARGIN);
        assert!(cy >= CARD_EDGE_MARGIN && cy + card.1 <= 700.0 - CARD_EDGE_MARGIN);
    }

    #[::core::prelude::v1::test]
    fn addresses_parse_as_hex_and_must_be_word_aligned() {
        assert_eq!(parse_addr("0x2000_0000"), Some(0x2000_0000));
        assert_eq!(parse_addr("3000_0004"), Some(0x3000_0004));
        assert_eq!(parse_addr(" 0X10 "), Some(0x10));
        assert_eq!(parse_addr("0x"), None);
        assert_eq!(parse_addr("0x1_0000_0000"), None);
        assert_eq!(parse_addr("zz"), None);
        assert_eq!(valid_addr("0x2000_0002"), None);
        assert_eq!(valid_addr(&format_addr(0x2000_0000)), Some(0x2000_0000));
    }

    #[::core::prelude::v1::test]
    fn custom_component_and_edit_port_card_heights_reserve_controls() {
        let custom = SchematicNodeKind::CustomComponent(bitlevel_core::ComponentRef::new("Fn1", 1));
        assert_eq!(card_base_height(&custom, true, false), 148.0);
        assert!(card_base_height(&custom, true, false) > card_base_height(&custom, false, false));
        let in_port_8 = SchematicNodeKind::InputPort {
            name: "a".into(),
            width: 8,
            key: None,
        };
        assert!(card_base_height(&in_port_8, false, true) > card_base_height(&in_port_8, false, false));
        let in_port_1 = SchematicNodeKind::InputPort {
            name: "x".into(),
            width: 1,
            key: None,
        };
        // In Edit Definition mode, key binding is suppressed so height adds 76.0 (not 36 + 76).
        assert_eq!(card_base_height(&in_port_1, false, true), 120.0);
    }

    #[::core::prelude::v1::test]
    fn card_box_size_stays_steady_and_clamps_only_tiny_viewports() {
        assert_eq!(card_box_size(1200.0, 800.0, 180.0), (CARD_W, 180.0));
        assert_eq!(card_box_size(180.0, 120.0, 180.0), (180.0, 120.0));
    }

    #[::core::prelude::v1::test]
    fn expandable_nodes_cover_all_major_board_items() {
        use bitlevel_core::{CellKind, ComponentRef, EditorLanguage};
        for kind in [
            SchematicNodeKind::Device(DeviceKind::Screen { base: 0x2000_0000, flip: 0x2000_0004 }),
            SchematicNodeKind::Device(DeviceKind::Terminal { base: 0x3000_0008 }),
            SchematicNodeKind::Device(DeviceKind::Control { halt: 0x3000_0014 }),
            SchematicNodeKind::Device(DeviceKind::Cartridge { base: 0x1000_0000, size_reg: 0x1000_0004 }),
            SchematicNodeKind::Device(DeviceKind::Ram { base: 0 }),
            SchematicNodeKind::Device(DeviceKind::Timer { base: 0x3000_0000 }),
            SchematicNodeKind::Device(DeviceKind::Keyboard { base: 0x3000_0004 }),
            SchematicNodeKind::Device(DeviceKind::MemoryBus),
            SchematicNodeKind::Editor { language: EditorLanguage::Verilog },
            SchematicNodeKind::Note { text: "hello".into() },
            SchematicNodeKind::CustomComponent(ComponentRef::new("ALU", 1)),
        ] {
            assert!(is_expandable_node(&kind), "expected expandable: {kind:?}");
        }
        assert!(!is_expandable_node(&SchematicNodeKind::Primitive(CellKind::And)));
        assert!(!is_expandable_node(&SchematicNodeKind::InputPort {
            name: "a".into(),
            width: 1,
            key: None,
        }));
    }
}
