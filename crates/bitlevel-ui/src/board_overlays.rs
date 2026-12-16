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

use crate::app::{BitLevelApp, file_label};
use crate::controller::EditorTab;
use crate::gate_shapes::PANEL_TITLE_H;
use crate::materials::{self, PlateKind};
use crate::schematic_canvas::{SchematicUiState, format_addr};
use crate::theme::{self, FocusRing as _};
use bitlevel_core::{DeviceKind, NodeId, SchematicNode, SchematicNodeKind, Viewport};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const CARD_W: f32 = 232.0;
const CARD_GAP: f32 = 10.0;
/// Below this zoom the Editor node shows only its panel (an editor that small is unusable).
const EDITOR_MIN_ZOOM: f32 = 0.5;
/// Bottom strip of the Editor node left to the board (holds the resize grip).
const EDITOR_FOOTER: f32 = 14.0;

/// Overlay state kept in the board's UI state.
#[derive(Default)]
pub(crate) struct OverlayState {
    card: Option<Card>,
    note_edit: Option<(NodeId, Entity<TextareaState>)>,
}

/// Fields of the open properties card, rebuilt whenever it opens on another node.
struct Card {
    node: NodeId,
    base: Option<Entity<InputState>>,
    /// The device's other register (size, frame flip, halt) and its label.
    register: Option<(&'static str, Entity<InputState>)>,
    bind_focus: FocusHandle,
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

    // Editor nodes: the Verilog editor inside the node body.
    let editors: Vec<SchematicNode> = app
        .controller
        .board_graph()
        .nodes
        .iter()
        .filter(|n| matches!(n.kind, SchematicNodeKind::Editor { .. }))
        .cloned()
        .collect();
    if !editors.is_empty() && vp.zoom >= EDITOR_MIN_ZOOM {
        let text = app.verilog_editor.read(cx).value().to_string();
        if text != app.controller.verilog_source {
            app.controller.set_code_for_tab(EditorTab::Verilog, text);
        }
        let focused = app.verilog_editor.read(cx).focus_handle(cx).is_focused(window);
        // One editor buffer: it lives in the first Editor node; others show their panel only.
        let n = &editors[0];
        let (x, y, w, h) = node_rect(vp, n);
        let top = PANEL_TITLE_H * vp.zoom;
        let body = crate::code_editor::render_vim_wrapped_editor(&app.verilog_editor, EditorTab::Verilog, cx);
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
                out.push(
                    div()
                        .id("note-edit")
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(w))
                        .h(px(h))
                        .p_2()
                        .rounded(px(6.0))
                        .bg(rgb(theme::STEEL_700))
                        .shadow(theme::focus_ring_shadows())
                        .occlude()
                        .text_size(px(theme::T13))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                            if ev.keystroke.key == "escape" {
                                window.focus(&canvas_focus, cx);
                                cx.stop_propagation();
                            }
                        })
                        .child(Textarea::new(&state).appearance(false).bordered(false).h_full())
                        .into_any_element(),
                );
            }
            None => ui.update(cx, |s, _| s.overlays.note_edit = None),
        }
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
                .map(|st| st.read(cx).focus_handle(cx)),
        );
        focus.push(card.bind_focus.clone());
    }
    app.board_text_focus = focus;
    out
}

/// Room kept for the card's height when clamping it inside the board.
const CARD_H_ESTIMATE: f32 = 180.0;

/// Card position for a node at `(x, y)` with width `w` on a `(bw, bh)` board: right of the node,
/// or left of it when that would run off the board; always inside the board.
fn card_origin((x, y, w): (f32, f32, f32), (bw, bh): (f32, f32)) -> (f32, f32) {
    let right = x + w + CARD_GAP;
    let cx = if right + CARD_W <= bw { right } else { x - CARD_GAP - CARD_W };
    (
        cx.clamp(0.0, (bw - CARD_W).max(0.0)),
        y.clamp(0.0, (bh - CARD_H_ESTIMATE).max(0.0)),
    )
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
    if ui.read(cx).overlays.card.as_ref().is_none_or(|c| c.node != id) {
        app.controller.end_setting_edit();
        let card = build_card(&node, window, cx);
        ui.update(cx, |s, _| s.overlays.card = Some(card));
    }
    let (base, register, bind_focus) = {
        let c = ui.read(cx).overlays.card.as_ref()?;
        (c.base.clone(), c.register.clone(), c.bind_focus.clone())
    };

    let vp = app.controller.viewport;
    let (x, y, w, _) = node_rect(vp, &node);
    let board = ui.read(cx).canvas_bounds.get().size;
    let (card_x, card_y) = card_origin((x, y, w), (board.width.as_f32(), board.height.as_f32()));
    let canvas_focus = ui.read(cx).canvas_focus.clone();
    let mut card = div()
        .id("properties-card")
        .absolute()
        .left(px(card_x))
        .top(px(card_y))
        .w(px(CARD_W))
        .v_flex()
        .gap_2()
        .p_3()
        .rounded(px(6.0))
        .bg(rgb(theme::STEEL_700))
        .text_size(px(theme::T13))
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
        _ => app.controller.port_display_label(&node.label),
    };
    card = card.child(div().text_color(rgb(theme::INK_2)).child(title));

    if let Some(state) = base {
        card = card.child(addr_row("Address", &state, cx));
    }
    if let Some((label, state)) = register {
        card = card.child(addr_row(label, &state, cx));
    }
    match &node.kind {
        SchematicNodeKind::Device(DeviceKind::Cartridge { .. }) => {
            card = card.child(file_row(app, id, "card-load-file", "Load file…", "Load file", cx));
        }
        SchematicNodeKind::Device(DeviceKind::Ram { .. }) => {
            card = card.child(file_row(app, id, "card-load-program", "Load program…", "Load program", cx));
        }
        SchematicNodeKind::Device(DeviceKind::Keyboard { .. }) => {
            // On a machine every key goes to it; on gates Delete stays with the board.
            let hint = if app.system.is_some() {
                "Select it alone to play: keys go to the machine. ⌘Esc lets go."
            } else {
                "Select it alone and type. Delete still removes it."
            };
            card = card.child(div().text_color(rgb(theme::INK_3)).child(hint));
        }
        SchematicNodeKind::InputPort { key, .. } => {
            let board = ui.read(cx).canvas_focus.clone();
            card = card.child(key_row(id, key.clone(), &bind_focus, board, window, cx));
        }
        _ => {}
    }
    Some(card.into_any_element())
}

fn build_card(node: &SchematicNode, window: &mut Window, cx: &mut Context<BitLevelApp>) -> Card {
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
    Card {
        node: id,
        base,
        register,
        bind_focus: cx.focus_handle(),
    }
}

fn row(label: &'static str, field: impl IntoElement) -> Div {
    div()
        .h_flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(div().flex_shrink_0().text_color(rgb(theme::INK_3)).child(label))
        .child(field)
}

/// Hex address field; the text turns red while it isn't a word-aligned hex address.
fn addr_row(label: &'static str, state: &Entity<InputState>, cx: &App) -> Div {
    let ok = valid_addr(&state.read(cx).value()).is_some();
    row(
        label,
        div()
            .w(px(120.0))
            .h(px(28.0))
            .px_1()
            .rounded(px(4.0))
            .bg(rgb(theme::STEEL_800))
            .font_family(theme::FONT_MONO)
            .text_color(rgb(if ok { theme::INK } else { theme::SIG_X }))
            .child(Input::new(state).appearance(false).bordered(false)),
    )
}

/// `Load file…` button plus the loaded file's name.
fn file_row(
    app: &BitLevelApp,
    id: NodeId,
    button_id: &'static str,
    label: &'static str,
    prompt: &'static str,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let name = app.controller.device_file(id).map(|p| file_label(p));
    div()
        .v_flex()
        .gap_1()
        .child(
            materials::plate_button(button_id, label, PlateKind::Secondary, false)
                .h(px(28.0))
                .focus_ring()
                .on_click(cx.listener(move |_, _, window, cx| prompt_device_file(id, prompt, window, cx))),
        )
        .children(name.map(|n| {
            div()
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
        .h(px(28.0))
        .min_w(px(72.0))
        .px_2()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .bg(rgb(theme::STEEL_800))
        .cursor(CursorStyle::PointingHand)
        .font_family(theme::FONT_MONO)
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
            .w(px(28.0))
            .h(px(28.0))
            .px_0()
            .focus_ring()
            .on_click(cx.listener(move |app, _, _, cx| {
                app.controller.set_input_key(id, None);
                cx.notify();
            }))
    });
    row("Key", div().h_flex().gap_1().child(field).children(clear))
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
    app.controller.device_files.insert(key, path.to_path_buf());
    save_device_files(&app.controller.device_files);
    app.set_status(format!("Loaded {name}."), false, cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn card_stays_inside_the_board() {
        // Room on the right: beside the node.
        assert_eq!(card_origin((100.0, 50.0, 80.0), (1000.0, 700.0)), (190.0, 50.0));
        // Node at the right edge: card flips to its left.
        assert_eq!(card_origin((900.0, 50.0, 80.0), (1000.0, 700.0)), (900.0 - CARD_GAP - CARD_W, 50.0));
        // Off the top / bottom: clamped.
        assert_eq!(card_origin((100.0, -40.0, 80.0), (1000.0, 700.0)).1, 0.0);
        assert_eq!(card_origin((100.0, 690.0, 80.0), (1000.0, 700.0)).1, 700.0 - CARD_H_ESTIMATE);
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
}
