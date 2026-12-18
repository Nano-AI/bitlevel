//! Embedded code editor (`Verilog`, `BL-16`, `BitPIO`, `Tiny-C`): one quiet toolbar, the editor
//! body (optional Vim keys), and a one-line status bar whose problem count expands into a list of
//! clickable diagnostics. [`render_stage`] lays the editor out beside the board (split, resizable),
//! over it (float, draggable and resizable) or instead of it (full).

use crate::app::{BitLevelApp, CenterViewMode, CodeSplitMode, FullscreenTarget};
use crate::controller::{AppScreen, BenchMode, EditorTab};
use crate::theme::{self, FocusRing as _};
use crate::vim_editor::{self, VimCommandAction, VimMode};
use bitlevel_asm::{MAX_BITPIO_INSTRUCTIONS, bitpio_firmware};
use bitlevel_core::{Diagnostic, LevelMode, NodeId, PlayMode, ProtocolKind, Severity, TierId};
use bitlevel_sim::{BitPioMachine, Bl16Cpu};
use gpui_kit::base::{ResizeHandleContext, ResizeHandleRenderer, ResizeHandleState};
use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, IconName, RopeExt as _, Sizable as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// Toolbar and status bar heights (DESIGN: one quiet row each).
const TOOLBAR_H: f32 = 32.0;
const STATUS_H: f32 = 24.0;
/// Floating editor limits and margin from the board edge.
const FLOAT_MIN_W: f32 = 360.0;
const FLOAT_MIN_H: f32 = 220.0;
const FLOAT_MARGIN: f32 = 16.0;

/// Floating editor geometry in px, relative to the board area's top-left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
struct FloatRect {
    left: f32,
    top: f32,
    w: f32,
    h: f32,
}

impl FloatRect {
    /// Default pop-out: 58% x 76% of the board, pinned to the top-right corner.
    fn default_in(cw: f32, ch: f32) -> Self {
        let w = (cw * 0.58).max(FLOAT_MIN_W).min(cw);
        let h = (ch * 0.76).max(FLOAT_MIN_H).min(ch);
        Self {
            left: (cw - w - FLOAT_MARGIN).max(0.0),
            top: FLOAT_MARGIN.min((ch - h).max(0.0)),
            w,
            h,
        }
    }

    /// Apply a drag delta to `self` (the rect at drag start), kept inside a `cw` x `ch` board.
    fn dragged(self, kind: FloatDrag, dx: f32, dy: f32, cw: f32, ch: f32) -> Self {
        match kind {
            FloatDrag::Move => Self {
                left: (self.left + dx).clamp(0.0, (cw - self.w).max(0.0)),
                top: (self.top + dy).clamp(0.0, (ch - self.h).max(0.0)),
                ..self
            },
            FloatDrag::Resize => Self {
                w: (self.w + dx).clamp(
                    FLOAT_MIN_W.min(cw),
                    (cw - self.left).max(FLOAT_MIN_W.min(cw)),
                ),
                h: (self.h + dy).clamp(
                    FLOAT_MIN_H.min(ch),
                    (ch - self.top).max(FLOAT_MIN_H.min(ch)),
                ),
                ..self
            },
        }
    }
}

/// What a drag on the floating editor does: its title row moves it, the corner grip resizes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FloatDrag {
    Move,
    Resize,
}

/// Invisible drag preview (the panel itself follows the pointer).
struct NoDragPreview;
impl Render for NoDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// Local UI state for the embedded code editor (kept per-thread so `BitLevelApp` stays unchanged).
#[derive(Debug, Clone, Default)]
struct CodeEditorUiState {
    /// Persisted settings and the editor syntax theme are applied on first render.
    initialized: bool,
    tiny_c_split_enabled: bool,
    diagnostics_expanded: bool,
    show_verilog_mirror: bool,
    last_cpu_cycle: u64,
    last_cpu_regs: [u16; 8],
    changed_regs_mask: u8,
    last_synced_selected_node: Option<NodeId>,
    subscribed_verilog: Option<EntityId>,
    /// `None` until the player first moves or resizes the floating editor.
    float_rect: Option<FloatRect>,
    /// Pointer position (window coords) where the current float drag was pressed.
    float_press: Option<Point<Pixels>>,
    /// Float geometry when the current drag started.
    float_drag_origin: Option<FloatRect>,
}

thread_local! {
    static EDITOR_UI_STATE: RefCell<CodeEditorUiState> = RefCell::new(CodeEditorUiState::default());
}

fn read_and_sync_ui_state(cpu: Option<&Bl16Cpu>) -> CodeEditorUiState {
    EDITOR_UI_STATE.with(|s| {
        let mut st = s.borrow_mut();
        if let Some(cpu) = cpu {
            if cpu.stats.cycles == 0 {
                st.last_cpu_cycle = 0;
                st.last_cpu_regs = cpu.regs;
                st.changed_regs_mask = 0;
            } else if cpu.stats.cycles != st.last_cpu_cycle {
                let mut mask = 0u8;
                for i in 0..8 {
                    if cpu.regs[i] != st.last_cpu_regs[i] {
                        mask |= 1u8 << i;
                    }
                }
                st.changed_regs_mask = mask;
                st.last_cpu_regs = cpu.regs;
                st.last_cpu_cycle = cpu.stats.cycles;
            }
        } else {
            st.changed_regs_mask = 0;
            st.last_cpu_cycle = 0;
        }
        st.clone()
    })
}

fn mutate_ui_state<R>(f: impl FnOnce(&mut CodeEditorUiState) -> R) -> R {
    EDITOR_UI_STATE.with(|s| f(&mut s.borrow_mut()))
}

/// Quick firmware swap preset for the BitPIO tab (runs on the exact same fixed ASIC netlist).
#[derive(Debug, Clone, Copy)]
struct PioFirmwarePreset {
    id: &'static str,
    label: &'static str,
    protocol: ProtocolKind,
    source: &'static str,
    sample_tx: &'static [u8],
}

const PIO_PRESETS: &[PioFirmwarePreset] = &[
    PioFirmwarePreset {
        id: "pio-preset-uart-tx",
        label: "UART TX",
        protocol: ProtocolKind::Uart,
        source: bitpio_firmware::UART_TX,
        sample_tx: &[0x48, 0x69], // "Hi"
    },
    PioFirmwarePreset {
        id: "pio-preset-uart-rx",
        label: "UART RX",
        protocol: ProtocolKind::Uart,
        source: bitpio_firmware::UART_RX,
        sample_tx: &[0x41, 0x42],
    },
    PioFirmwarePreset {
        id: "pio-preset-spi",
        label: "SPI",
        protocol: ProtocolKind::Spi,
        source: bitpio_firmware::SPI_MODE0,
        sample_tx: &[0xA5, 0x3C],
    },
    PioFirmwarePreset {
        id: "pio-preset-i2c",
        label: "I2C",
        protocol: ProtocolKind::I2c,
        source: bitpio_firmware::I2C_MASTER,
        sample_tx: &[0xA0, 0x55],
    },
    PioFirmwarePreset {
        id: "pio-preset-pwm",
        label: "PWM",
        protocol: ProtocolKind::Pwm,
        source: bitpio_firmware::PWM,
        sample_tx: &[0x04],
    },
    PioFirmwarePreset {
        id: "pio-preset-manchester",
        label: "Manch",
        protocol: ProtocolKind::Mystery,
        source: bitpio_firmware::MYSTERY_MANCHESTER,
        sample_tx: &[0x5A, 0xA5],
    },
];

/// Lay out the board and the code editor for the current [`CodeSplitMode`]:
/// board only, split (resizable divider), float (editor over the board), or full (editor only).
pub fn render_stage(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    // An Editor node on the board is the Verilog editor: no separate Verilog panel then (spec 8d).
    // Assembly / Tiny-C / PIO buffers keep their panel.
    if app.controller.editor_node_hosts_code() {
        return board(app, window, cx);
    }
    match app.code_layout {
        CodeSplitMode::Hidden => board(app, window, cx),
        CodeSplitMode::Full => render(app, false, window, cx),
        CodeSplitMode::Split => {
            // Verilog -> hardware reads left to right: the code drives the board.
            let code_first = app.controller.bench_mode == BenchMode::VerilogHw;
            let code = render(app, false, window, cx);
            let board = board(app, window, cx);
            let (id, first, second) = if code_first {
                ("vhw-code-board", code, board)
            } else {
                ("split-schematic-code", board, code)
            };
            gpui_kit::component::resizable::h_resizable(id)
                .with_handle_appearance(split_handle_appearance())
                .child(gpui_kit::component::resizable::resizable_panel().child(first))
                .child(gpui_kit::component::resizable::resizable_panel().child(second))
                .into_any_element()
        }
        CodeSplitMode::Float => {
            let rect = mutate_ui_state(|s| s.float_rect);
            let board = board(app, window, cx);
            let code = render(app, true, window, cx);
            let panel = div()
                .id("floating-code-editor")
                .absolute()
                .overflow_hidden()
                .rounded(px(6.0))
                .bg(rgb(theme::STEEL_700))
                .map(|el| match rect {
                    Some(r) => el.left(px(r.left)).top(px(r.top)).w(px(r.w)).h(px(r.h)),
                    None => el
                        .top(px(FLOAT_MARGIN))
                        .right(px(FLOAT_MARGIN))
                        .w(relative(0.58))
                        .h(relative(0.76)),
                })
                .max_w_full()
                .max_h_full()
                .child(code)
                .child(
                    div()
                        .id("ce-float-resize")
                        .absolute()
                        .right_0()
                        .bottom_0()
                        .size(px(16.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor(CursorStyle::ResizeUpLeftDownRight)
                        .text_color(rgb(theme::INK_3))
                        .hover(|s| s.text_color(rgb(theme::INK)))
                        .on_mouse_down(MouseButton::Left, |ev, _, _| begin_float_drag(ev.position))
                        .on_drag(FloatDrag::Resize, |_, _, _, cx| cx.new(|_| NoDragPreview))
                        .child(Icon::new(IconName::ResizeCorner).with_size(px(12.0))),
                );
            div()
                .id("code-float-stage")
                .relative()
                .size_full()
                .min_w_0()
                .min_h_0()
                .on_drag_move::<FloatDrag>(cx.listener(
                    |_app, ev: &DragMoveEvent<FloatDrag>, _, cx| {
                        let kind = *ev.drag(cx);
                        let cw = ev.bounds.size.width.as_f32();
                        let ch = ev.bounds.size.height.as_f32();
                        let pos = ev.event.position;
                        mutate_ui_state(|s| {
                            let Some(press) = s.float_press else { return };
                            let start = *s.float_drag_origin.get_or_insert_with(|| {
                                s.float_rect
                                    .unwrap_or_else(|| FloatRect::default_in(cw, ch))
                            });
                            let dx = (pos.x - press.x).as_f32();
                            let dy = (pos.y - press.y).as_f32();
                            s.float_rect = Some(start.dragged(kind, dx, dy, cw, ch));
                        });
                        cx.notify();
                    },
                ))
                .child(board)
                .child(panel)
                .into_any_element()
        }
    }
}

/// The board (a machine built from nodes draws its live parts over it: `system_board`).
fn board(app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>) -> AnyElement {
    crate::schematic_canvas::render(app, window, cx)
}

fn begin_float_drag(position: Point<Pixels>) {
    mutate_ui_state(|s| {
        s.float_press = Some(position);
        s.float_drag_origin = None;
    });
}

/// Split divider: a 1px line with an always-visible grip that turns amber while held.
fn split_handle_appearance() -> ResizeHandleRenderer {
    Rc::new(|handle: &ResizeHandleContext, _, _| {
        let (grip_h, grip_col) = match handle.state() {
            ResizeHandleState::Idle => (28.0, theme::STEEL_RIM_HI),
            ResizeHandleState::Hovered => (36.0, theme::INK_3),
            ResizeHandleState::Pressed | ResizeHandleState::Dragging => (44.0, theme::AMBER),
        };
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .w(px(1.0))
                .h_full()
                .bg(rgb(theme::STEEL_500))
                .child(
                    div()
                        .flex_none()
                        .w(px(4.0))
                        .h(px(grip_h))
                        .ml(px(-1.5))
                        .rounded(px(2.0))
                        .bg(rgb(grip_col)),
                )
                .into_any_element(),
        )
    })
}

/// Apply the persisted Vim setting and the calm editor syntax theme (once per process).
fn ensure_initialized(app: &mut BitLevelApp, cx: &mut Context<BitLevelApp>) {
    if mutate_ui_state(|s| std::mem::replace(&mut s.initialized, true)) {
        return;
    }
    app.vim_enabled = vim_editor::load_vim_enabled();
    crate::syntax::apply_editor_theme(cx);
}

/// Render the code editor at 100% of the window (`FullscreenTarget::CodeEditor`).
pub fn render_fullscreen(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    div()
        .size_full()
        .min_w_0()
        .min_h_0()
        .bg(rgb(theme::STEEL_900))
        .child(render(app, false, window, cx))
        .into_any_element()
}

/// Render the editor panel (toolbar, body, status bar) for the active [`EditorTab`].
/// `floating` turns the toolbar into the drag handle of the pop-out panel.
fn render(
    app: &mut BitLevelApp,
    floating: bool,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    ensure_initialized(app, cx);
    let ui = read_and_sync_ui_state(app.controller.bl16_cpu.as_ref());
    let mono: SharedString = theme::FONT_MONO.into();
    let active_tab = app.controller.active_tab;
    let effective_tab = match active_tab {
        EditorTab::Schematic => EditorTab::Verilog,
        EditorTab::TinyCIr => EditorTab::TinyC,
        other => other,
    };

    // Live Verilog -> Hardware sync via InputEvent::Change (zero per-frame 25 KB copies)
    // and keep cursor line <-> board gate highlights synchronized in both directions.
    if effective_tab == EditorTab::Verilog {
        let ed_id = app.verilog_editor.entity_id();
        if ui.subscribed_verilog != Some(ed_id) {
            mutate_ui_state(|s| s.subscribed_verilog = Some(ed_id));
            let current_text = app.verilog_editor.read(cx).value().to_string();
            if current_text != app.controller.verilog_source {
                app.controller
                    .set_code_for_tab(EditorTab::Verilog, current_text);
            }
            cx.subscribe(
                &app.verilog_editor,
                |app: &mut BitLevelApp,
                 state,
                 ev: &gpui_kit::component::input::InputEvent,
                 cx| {
                    if matches!(ev, gpui_kit::component::input::InputEvent::Change) {
                        app.controller.set_code_for_tab(
                            EditorTab::Verilog,
                            state.read(cx).value().to_string(),
                        );
                    }
                },
            )
            .detach();
        }

        // Gate -> Line: if player selected a new synthesized gate on the board, jump editor cursor there
        let sel_node = app.controller.selected_node;
        if app.controller.bench_mode == BenchMode::VerilogHw
            && sel_node != ui.last_synced_selected_node
        {
            mutate_ui_state(|s| s.last_synced_selected_node = sel_node);
            if let Some(target_line) = app.controller.selected_node_verilog_line() {
                jump_editor_to_line(&app.verilog_editor, target_line, window, cx);
                app.controller
                    .set_highlighted_verilog_line(Some(target_line));
            }
        } else {
            // Line -> Gate: reflect active cursor line onto synthesized nodes
            let cursor_line = (app.verilog_editor.read(cx).cursor_position().line + 1) as usize;
            if app.controller.highlighted_verilog_line != Some(cursor_line) {
                app.controller
                    .set_highlighted_verilog_line(Some(cursor_line));
            }
        }
    }

    let toolbar = render_toolbar(app, effective_tab, &ui, floating, cx);
    let pio_strip = render_pio_preset_strip(app, effective_tab, &mono, cx);
    let main_body = render_editor_body(app, effective_tab, &ui, &mono, cx);
    let status_bar = render_bottom_status_bar(app, effective_tab, &ui, &mono, cx);

    div()
        .v_flex()
        .size_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .bg(rgb(theme::STEEL_900))
        .child(toolbar)
        .children(pio_strip)
        .child(div().flex_1().min_w_0().min_h_0().w_full().child(main_body))
        .child(status_bar)
        .into_any_element()
}

/// Move the embedded [`EditorState`] cursor to the start of 1-based `line`.
fn jump_editor_to_line(
    editor: &Entity<EditorState>,
    line_1based: usize,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) {
    editor.update(cx, |ed, cx| {
        let text = ed.value().to_string();
        let target_0based = line_1based.saturating_sub(1);
        let mut offset = 0usize;
        for (idx, seg) in text.split_inclusive('\n').enumerate() {
            if idx == target_0based {
                break;
            }
            offset += seg.len();
        }
        let pos = ed.text().offset_to_position(offset.min(text.len()));
        ed.set_cursor_position(pos, window, cx);
    });
}

/// Derive a clean `.v` file tab stem from the active mission, sandbox, or level ID.
fn verilog_file_tab_name(app: &BitLevelApp) -> String {
    if let Some(m) = &app.controller.active_mission {
        let stem: String = m
            .codename
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect();
        let clean = stem.trim_matches('_');
        if !clean.is_empty() {
            return format!("{clean}.v");
        }
    }
    if app.controller.screen == AppScreen::Sandbox
        && let Some(idx) = app.controller.active_sandbox_idx
        && let Some(preset) = app.controller.sandbox_presets.get(idx)
    {
        return format!("{}.v", preset.id.trim_start_matches("sandbox_"));
    }
    format!(
        "mission_{}.v",
        app.controller.active_level_id.0.replace('.', "_")
    )
}

/// Source files relevant to the active level (all four in Sandbox).
fn visible_lang_tabs(app: &BitLevelApp, effective_tab: EditorTab) -> Vec<EditorTab> {
    const ALL: [EditorTab; 4] = [
        EditorTab::Verilog,
        EditorTab::Bl16Asm,
        EditorTab::BitPioAsm,
        EditorTab::TinyC,
    ];

    let is_sandbox = app.controller.screen == AppScreen::Sandbox
        || app.controller.save_bundle.progress.play_mode == PlayMode::Sandbox;
    let Some(level) = app.controller.active_level() else {
        return ALL.to_vec();
    };
    if is_sandbox {
        return ALL.to_vec();
    }

    let mut chosen: Vec<EditorTab> = match level.tier {
        TierId::Tier1Logic | TierId::Tier2Sequential | TierId::Tier3HdlBridge => {
            vec![EditorTab::Verilog]
        }
        TierId::Tier4CpuArch => vec![EditorTab::Verilog, EditorTab::Bl16Asm],
        TierId::Tier5AssemblyC => match level.mode {
            LevelMode::TinyC => vec![EditorTab::TinyC, EditorTab::Bl16Asm],
            _ => vec![EditorTab::Bl16Asm, EditorTab::TinyC],
        },
        TierId::Tier6ProtocolAsic => vec![EditorTab::BitPioAsm, EditorTab::Verilog],
        TierId::Tier7Machine32 => vec![EditorTab::Verilog],
    };

    if !chosen.contains(&effective_tab) {
        chosen.push(effective_tab);
    }

    ALL.into_iter().filter(|tab| chosen.contains(tab)).collect()
}

/// File name shown in the editor tab for a source buffer.
fn file_name_for_tab(app: &BitLevelApp, tab: EditorTab) -> String {
    match tab {
        EditorTab::Bl16Asm => "program.asm".into(),
        EditorTab::BitPioAsm => "firmware.pio".into(),
        EditorTab::TinyC | EditorTab::TinyCIr => "main.c".into(),
        EditorTab::Verilog | EditorTab::Schematic => verilog_file_tab_name(app),
    }
}

/// Compile active buffer, advance execution when applicable, refresh live peripherals & status.
fn compile_and_run_active(
    app: &mut BitLevelApp,
    effective_tab: EditorTab,
    cx: &mut Context<BitLevelApp>,
) {
    app.pull_active_editor_into_controller(cx);
    app.controller.compile_code();

    let err_count = app
        .controller
        .diagnostics
        .iter()
        .filter(|d| d.is_error())
        .count();
    let warn_count = app
        .controller
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .count();

    if err_count == 0 {
        match effective_tab {
            EditorTab::BitPioAsm => app.controller.run_cycles(64),
            EditorTab::Bl16Asm | EditorTab::TinyC => app.controller.run_cycles(256),
            _ => {}
        }
        app.controller.refresh_hardware_displays();
        mutate_ui_state(|s| s.diagnostics_expanded = false);
        app.set_status(
            format!(
                "Ran {} ({warn_count} warn).",
                app.controller.active_tab.label(),
            ),
            false,
            cx,
        );
    } else {
        mutate_ui_state(|s| s.diagnostics_expanded = true);
        app.set_status(
            format!(
                "{err_count} error{}: see diagnostics below.",
                if err_count == 1 { "" } else { "s" }
            ),
            true,
            cx,
        );
    }
}

/// Hide the editor and hand focus back to the board.
fn close_editor(app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>) {
    app.pull_active_editor_into_controller(cx);
    app.code_layout = CodeSplitMode::Hidden;
    app.center_view_mode = CenterViewMode::Schematic;
    app.controller.active_tab = EditorTab::Schematic;
    app.vim_state.reset_to_normal();
    window.focus(&app.focus_handle, cx);
}

fn tooltip_text(text: SharedString) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

/// Ghost icon button: icon only, fill on hover, flat amber-tinted fill when `active`.
fn icon_btn(
    id: &'static str,
    icon: IconName,
    active: bool,
    tooltip: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let tooltip: SharedString = tooltip.into();
    div()
        .id(id)
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(px(24.0))
        .rounded(px(4.0))
        .cursor_pointer()
        .text_color(rgb(if active { theme::AMBER } else { theme::INK_3 }))
        .when(active, |el| el.bg(theme::rgba_hex(theme::AMBER, 0.14)))
        .hover(move |s| {
            if active {
                s.bg(theme::rgba_hex(theme::AMBER, 0.22))
            } else {
                s.bg(rgb(theme::STEEL_700)).text_color(rgb(theme::INK))
            }
        })
        .active(|s| s.bg(rgb(theme::STEEL_600)))
        .focus_ring()
        .tooltip(tooltip_text(tooltip))
        .on_click(on_click)
        .child(Icon::new(icon).with_size(px(14.0)))
}

/// Ghost text button (same states as [`icon_btn`]).
fn text_btn(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .h_flex()
        .flex_shrink_0()
        .whitespace_nowrap()
        .h(px(24.0))
        .px(px(8.0))
        .gap(px(6.0))
        .rounded(px(4.0))
        .cursor_pointer()
        .text_size(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(if active { theme::AMBER } else { theme::INK_3 }))
        .when(active, |el| el.bg(theme::rgba_hex(theme::AMBER, 0.14)))
        .hover(move |s| {
            if active {
                s.bg(theme::rgba_hex(theme::AMBER, 0.22))
            } else {
                s.bg(rgb(theme::STEEL_700)).text_color(rgb(theme::INK))
            }
        })
        .active(|s| s.bg(rgb(theme::STEEL_600)))
        .focus_ring()
        .on_click(on_click)
        .child(label.into())
}

fn apply_layout(app: &mut BitLevelApp, mode: CodeSplitMode, cx: &mut Context<BitLevelApp>) {
    app.code_layout = mode;
    app.center_view_mode = if mode == CodeSplitMode::Full {
        CenterViewMode::Code
    } else {
        CenterViewMode::SplitSchematicCode
    };
    cx.notify();
}

/// The editor's single toolbar row: file tab(s) and context toggles on the left, then
/// layout (split / pop out / full), Vim, open in external editor and close on the right.
fn render_toolbar(
    app: &BitLevelApp,
    effective_tab: EditorTab,
    ui: &CodeEditorUiState,
    floating: bool,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let tabs = visible_lang_tabs(app, effective_tab);
    let multi = tabs.len() > 1;

    // File tab(s): a plain name when there is one source, a switch when there are several.
    let file_tabs = div()
        .h_flex()
        .gap(px(2.0))
        .flex_shrink_0()
        .children(tabs.into_iter().map(|tab| {
            let is_active = tab == effective_tab;
            div()
                .id(SharedString::from(format!("ce-file-{}", tab.label())))
                .h_flex()
                .h(px(24.0))
                .px(px(8.0))
                .rounded(px(4.0))
                .whitespace_nowrap()
                .font_family(theme::FONT_MONO)
                .text_size(px(12.0))
                .text_color(rgb(if is_active { theme::INK } else { theme::INK_3 }))
                .when(is_active && multi, |el| el.bg(rgb(theme::STEEL_700)))
                .when(!is_active, |el| {
                    el.cursor_pointer()
                        .hover(|s| s.bg(rgb(theme::STEEL_800)).text_color(rgb(theme::INK_2)))
                        .focus_ring()
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.pull_active_editor_into_controller(cx);
                            app.controller.active_tab = tab;
                            app.vim_state.reset_to_normal();
                            app.controller.sync_and_simulate();
                            cx.notify();
                        }))
                })
                .child(file_name_for_tab(app, tab))
        }));

    // Context toggles that do something the rest of the screen does not.
    let context_toggle: Option<Stateful<Div>> = match effective_tab {
        EditorTab::TinyC => Some(
            text_btn(
                "ce-toggle-tinyc-split",
                "IR + ASM",
                ui.tiny_c_split_enabled,
                cx.listener(|_, _, _, cx| {
                    mutate_ui_state(|s| s.tiny_c_split_enabled = !s.tiny_c_split_enabled);
                    cx.notify();
                }),
            )
            .tooltip(tooltip_text(SharedString::new_static(
                "Show the compiler's IR and assembly beside your C",
            ))),
        ),
        // The board mirror only means something when the board is hand-built.
        EditorTab::Verilog
            if app.controller.bench_mode == BenchMode::Build
                && !app.controller.live_verilog_mirror.trim().is_empty() =>
        {
            Some(
                text_btn(
                    "ce-verilog-mirror-toggle",
                    "Board as Verilog",
                    ui.show_verilog_mirror,
                    cx.listener(|_, _, _, cx| {
                        mutate_ui_state(|s| s.show_verilog_mirror = !s.show_verilog_mirror);
                        cx.notify();
                    }),
                )
                .tooltip(tooltip_text(SharedString::new_static(
                    "Show the circuit on the board written as Verilog",
                ))),
            )
        }
        _ => None,
    };

    // Run only where it does something live synthesis doesn't: executing firmware.
    let run_btn = matches!(
        effective_tab,
        EditorTab::Bl16Asm | EditorTab::BitPioAsm | EditorTab::TinyC
    )
    .then(|| {
        text_btn(
            "ce-run",
            "Run",
            false,
            cx.listener(move |app, _, _, cx| {
                compile_and_run_active(app, effective_tab, cx);
            }),
        )
        .text_color(rgb(theme::INK_2))
        .child(Icon::new(IconName::Play).with_size(px(12.0)))
        .tooltip(tooltip_text(SharedString::new_static(
            "Assemble and run the program (:w)",
        )))
    });

    let layout = app.code_layout;
    let code_left = app.controller.bench_mode == BenchMode::VerilogHw;
    macro_rules! set_layout {
        ($mode:expr) => {
            cx.listener(|app, _, _, cx| apply_layout(app, $mode, cx))
        };
    }
    let split_btn = icon_btn(
        "ce-layout-split",
        if code_left {
            IconName::PanelLeft
        } else {
            IconName::PanelRight
        },
        layout == CodeSplitMode::Split,
        "Split: editor beside the board",
        set_layout!(CodeSplitMode::Split),
    );
    let float_btn = icon_btn(
        "ce-layout-float",
        IconName::WindowRestore,
        layout == CodeSplitMode::Float,
        "Pop out: float the editor over the board",
        set_layout!(CodeSplitMode::Float),
    );
    let full_btn = if layout == CodeSplitMode::Full {
        icon_btn(
            "ce-layout-full",
            IconName::Minimize,
            true,
            "Exit full view (back to split)",
            set_layout!(CodeSplitMode::Split),
        )
    } else {
        icon_btn(
            "ce-layout-full",
            IconName::Maximize,
            false,
            "Full view: editor fills the board area",
            set_layout!(CodeSplitMode::Full),
        )
    };
    let is_win_fs = app.is_fullscreen_target(&FullscreenTarget::CodeEditor);
    let win_fs_btn = if is_win_fs {
        icon_btn(
            "ce-fullscreen-btn",
            IconName::Minimize,
            true,
            "Exit window fullscreen (Esc / ⌘⇧F)",
            cx.listener(|app, _, _, cx| app.exit_fullscreen(cx)),
        )
    } else {
        icon_btn(
            "ce-fullscreen-btn",
            IconName::Maximize,
            false,
            "Fullscreen code editor (⌘⇧F)",
            cx.listener(|app, _, _, cx| {
                app.toggle_fullscreen_target(FullscreenTarget::CodeEditor, cx);
            }),
        )
    };

    let vim_on = app.vim_enabled;
    let vim_btn = text_btn(
        "ce-vim-toggle",
        "Vim",
        vim_on,
        cx.listener(move |app, _, window, cx| {
            app.vim_enabled = !app.vim_enabled;
            app.vim_state.reset_to_normal();
            vim_editor::save_vim_enabled(app.vim_enabled);
            let ed = app.editor_for_tab(effective_tab);
            ed.update(cx, |state, cx| state.focus(window, cx));
            cx.notify();
        }),
    )
    .font_family(theme::FONT_MONO)
    .tooltip(tooltip_text(SharedString::new_static(if vim_on {
        "Vim keys are on (remembered). Click to turn off"
    } else {
        "Turn on Vim keys (remembered)"
    })));

    let ext_name = app.external_editor.detected_editor().display_name();
    let is_watching =
        app.external_editor.is_watching() && app.external_editor.active_file_path().is_some();
    let ext_btn = icon_btn(
        "ce-open-external",
        IconName::ExternalLink,
        false,
        format!(
            "Open in {ext_name} (⌘E): saves this file to disk and reloads it here when you save{}",
            if is_watching { ". Live sync is on" } else { "" }
        ),
        cx.listener(|app, _, _, cx| app.open_active_in_external_editor(cx)),
    )
    .relative()
    .when(is_watching, |el| {
        el.child(
            div()
                .absolute()
                .top(px(3.0))
                .right(px(3.0))
                .size(px(5.0))
                .rounded_full()
                .bg(rgb(theme::SIG_ONE)),
        )
    });

    let close_btn = icon_btn(
        "ce-close-btn",
        IconName::Close,
        false,
        "Close editor (⌘B)",
        cx.listener(|app, _, window, cx| {
            close_editor(app, window, cx);
            cx.notify();
        }),
    );

    // Empty space doubles as the floating panel's drag handle.
    let spacer = div()
        .id("ce-toolbar-drag")
        .flex_1()
        .min_w(px(8.0))
        .h_full()
        .when(floating, |el| {
            el.cursor(CursorStyle::OpenHand)
                .on_mouse_down(MouseButton::Left, |ev, _, _| begin_float_drag(ev.position))
                .on_drag(FloatDrag::Move, |_, _, _, cx| cx.new(|_| NoDragPreview))
        });

    let divider = || {
        div()
            .w(px(1.0))
            .h(px(14.0))
            .mx(px(2.0))
            .bg(rgb(theme::STEEL_600))
    };

    div()
        .h_flex()
        .flex_shrink_0()
        .h(px(TOOLBAR_H))
        .w_full()
        .pl(px(6.0))
        .pr(px(if is_win_fs { 284.0 } else { 4.0 }))
        .gap(px(2.0))
        .bg(rgb(if floating {
            theme::STEEL_700
        } else {
            theme::STEEL_800
        }))
        .child(file_tabs)
        .children(context_toggle)
        .child(spacer)
        .children(run_btn)
        .when(!is_win_fs, |bar| {
            bar.child(split_btn).child(float_btn).child(full_btn)
        })
        .child(win_fs_btn)
        .child(divider())
        .child(vim_btn)
        .child(ext_btn)
        .when(!is_win_fs, |bar| bar.child(close_btn))
}

/// Quiet toggle chip (flat; amber-tinted fill when active).
fn compact_toggle_pill(
    id: &'static str,
    label: &'static str,
    active: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    text_btn(id, label, active, on_click)
}

/// Compact BitPIO Firmware Preset strip: shown ONLY on the BitPIO tab.
fn render_pio_preset_strip(
    app: &BitLevelApp,
    effective_tab: EditorTab,
    mono: &SharedString,
    cx: &mut Context<BitLevelApp>,
) -> Option<Div> {
    if effective_tab != EditorTab::BitPioAsm {
        return None;
    }

    let current_protocol = app.controller.active_protocol_hint;
    let words = app
        .controller
        .assembled_pio
        .as_ref()
        .map(|a| a.program.instructions.len())
        .unwrap_or(0);
    let words_col = if words <= MAX_BITPIO_INSTRUCTIONS {
        theme::SIG_HIGH
    } else {
        theme::DANGER
    };

    Some(
        div()
            .h_flex()
            .items_center()
            .justify_between()
            .h(px(30.0))
            .px_2()
            .gap_2()
            .bg(rgb(theme::STEEL_800))
            .border_b_1()
            .border_color(rgb(theme::STEEL_500))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_color(rgb(theme::INK_2))
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .child("Examples"),
                    )
                    .children(PIO_PRESETS.iter().copied().map(|preset| {
                        let is_active = current_protocol == preset.protocol
                            && app.controller.pio_source.trim() == preset.source.trim();
                        compact_toggle_pill(
                            preset.id,
                            preset.label,
                            is_active,
                            cx.listener(move |app, _, window, cx| {
                                app.controller.active_tab = EditorTab::BitPioAsm;
                                app.controller.active_protocol_hint = preset.protocol;
                                app.controller.pio_source = preset.source.to_string();
                                app.controller.pio_tx_bytes = preset.sample_tx.to_vec();
                                app.pio_editor.update(cx, |ed, cx| {
                                    ed.set_value(preset.source.to_string(), window, cx);
                                });
                                app.controller.compile_code();
                                app.controller.run_cycles(128);
                                app.controller.refresh_hardware_displays();
                                app.vim_state.reset_to_normal();
                                app.set_status(
                                    format!(
                                        "Loaded BitPIO {} on fixed ASIC netlist.",
                                        preset.label
                                    ),
                                    false,
                                    cx,
                                );
                            }),
                        )
                    })),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .font_family(mono.clone())
                    .text_size(px(theme::T11))
                    .text_color(rgb(words_col))
                    .child(format!("IRAM {words}/{MAX_BITPIO_INSTRUCTIONS}")),
            ),
    )
}

/// Wrap the GPUI Tree-sitter [`Editor`] with `.capture_key_down(...)` so Vim keys never leak.
pub(crate) fn render_vim_wrapped_editor(
    editor_entity: &Entity<EditorState>,
    effective_tab: EditorTab,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    render_vim_wrapped_editor_scaled(editor_entity, effective_tab, None, cx)
}

/// The editor library's fixed (unscaled) gap after the line numbers.
const GUTTER_FIXED_MARGIN: f32 = 6.0;

/// Proportional `(left, right, vertical)` padding for board-embedded editors. The library adds a
/// fixed 6 px after the line numbers; the left padding absorbs it so the code column keeps the
/// same place in the node at every zoom.
/// ponytail: below zoom ~0.43 the fixed 6 px exceeds the scaled gap, so the code sits slightly right.
fn scaled_editor_padding(sz: f32) -> (f32, f32, f32) {
    let scale = sz / theme::T13;
    let left = ((8.0 + GUTTER_FIXED_MARGIN) * scale - GUTTER_FIXED_MARGIN).max(0.0);
    (left, 8.0 * scale, 4.0 * scale)
}

/// Scaled variant of [`render_vim_wrapped_editor`] for board-embedded editor nodes whose text
/// and padding scale proportionally with canvas zoom.
pub(crate) fn render_vim_wrapped_editor_scaled(
    editor_entity: &Entity<EditorState>,
    effective_tab: EditorTab,
    font_px: Option<f32>,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let ed_for_keys = editor_entity.clone();
    let editor = Editor::new(editor_entity)
        .h_full()
        .appearance(false)
        .bordered(false)
        .font_family(theme::FONT_MONO);
    let editor = if let Some(sz) = font_px {
        let (pl, pr, pv) = scaled_editor_padding(sz);
        editor.text_size(px(sz.max(1.5))).pl(px(pl)).pr(px(pr)).py(px(pv))
    } else {
        editor.text_size(px(theme::T13)).px_2().py_1()
    };
    div()
        .size_full()
        .min_w_0()
        .min_h_0()
        .bg(rgb(theme::STEEL_900))
        .capture_key_down(cx.listener(move |app, ev: &KeyDownEvent, window, cx| {
            let (consumed, action) = vim_editor::handle_editor_key_down(
                &mut app.vim_state,
                app.vim_enabled,
                &ed_for_keys,
                ev,
                window,
                cx,
            );
            if !consumed {
                if effective_tab == EditorTab::Verilog
                    && app.controller.bench_mode == BenchMode::VerilogHw
                {
                    app.controller.mark_verilog_dirty();
                }
                return;
            }
            cx.stop_propagation();
            window.prevent_default();

            if effective_tab == EditorTab::Verilog {
                let updated = ed_for_keys.read(cx).value().to_string();
                app.controller.set_code_for_tab(EditorTab::Verilog, updated);
            }

            match action {
                VimCommandAction::None => {}
                VimCommandAction::WriteAndCompile => {
                    compile_and_run_active(app, effective_tab, cx);
                }
                VimCommandAction::QuitEditor => close_editor(app, window, cx),
                VimCommandAction::WriteAndQuit => {
                    compile_and_run_active(app, effective_tab, cx);
                    close_editor(app, window, cx);
                }
            }
            cx.notify();
        }))
        .child(editor)
}

fn render_editor_body(
    app: &BitLevelApp,
    effective_tab: EditorTab,
    ui: &CodeEditorUiState,
    mono: &SharedString,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let editor_entity = app.editor_for_tab(effective_tab);

    let main_editor: AnyElement = if effective_tab == EditorTab::TinyC && ui.tiny_c_split_enabled {
        render_tiny_c_three_pane_split(app, &editor_entity, mono, cx).into_any_element()
    } else if effective_tab == EditorTab::Verilog
        && ui.show_verilog_mirror
        && app.controller.bench_mode == BenchMode::Build
    {
        render_verilog_with_mirror(app, &editor_entity, mono, cx).into_any_element()
    } else {
        render_vim_wrapped_editor(&editor_entity, effective_tab, cx).into_any_element()
    };

    // Optional slim 148px inline live Register / BitPIO strip docked inside the right edge
    let inline_rail = match effective_tab {
        EditorTab::Bl16Asm | EditorTab::TinyC => Some(render_inline_bl16_rail(app, ui, mono, cx)),
        EditorTab::BitPioAsm => Some(render_inline_bitpio_rail(app, mono, cx)),
        _ => None,
    };

    div()
        .h_flex()
        .size_full()
        .min_w_0()
        .min_h_0()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .child(main_editor),
        )
        .children(inline_rail)
        .into_any_element()
}

/// Slim 148px right rail displaying live BL-16 `r0..r7`, `PC`, `SP`, `ZCNV`, and step controls.
fn render_inline_bl16_rail(
    app: &BitLevelApp,
    ui: &CodeEditorUiState,
    mono: &SharedString,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let cpu_opt = app.controller.bl16_cpu.as_ref();
    let reg_names = ["r0", "r1", "r2", "r3", "r4", "r5", "SP", "RA"];

    let controls = div()
        .h_flex()
        .items_center()
        .gap(px(3.0))
        .child(rail_micro_btn(
            "ce-rail-cpu-step",
            "Step",
            Some(theme::ACCENT_AMBER),
            cx.listener(|app, _, _, cx| {
                if app.controller.bl16_cpu.is_none() {
                    app.pull_active_editor_into_controller(cx);
                    app.controller.compile_code();
                }
                app.controller.step_clock();
                app.controller.refresh_hardware_displays();
                cx.notify();
            }),
        ))
        .child(rail_micro_btn(
            "ce-rail-cpu-run",
            "Run",
            None,
            cx.listener(|app, _, _, cx| {
                if app.controller.bl16_cpu.is_none() {
                    app.pull_active_editor_into_controller(cx);
                    app.controller.compile_code();
                }
                app.controller.run_cycles(64);
                app.controller.refresh_hardware_displays();
                cx.notify();
            }),
        ))
        .child(rail_micro_btn(
            "ce-rail-cpu-rst",
            "↺",
            None,
            cx.listener(|app, _, _, cx| {
                if let Some(cpu) = &mut app.controller.bl16_cpu {
                    cpu.reset();
                }
                app.controller.refresh_hardware_displays();
                mutate_ui_state(|s| {
                    s.changed_regs_mask = 0;
                    s.last_cpu_cycle = 0;
                });
                cx.notify();
            }),
        ));

    let body = if let Some(cpu) = cpu_opt {
        div()
            .v_flex()
            .gap(px(4.0))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .px(px(6.0))
                    .py(px(3.0))
                    .rounded(px(2.0))
                    .bg(rgb(theme::STEEL_900))
                    .border_1()
                    .border_color(rgb(theme::STEEL_500))
                    .font_family(mono.clone())
                    .text_size(px(theme::T11))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme::AMBER))
                            .child(format!("PC {:04X}", cpu.pc)),
                    )
                    .child(
                        div()
                            .text_color(if cpu.halted {
                                rgb(theme::WARNING)
                            } else {
                                rgb(theme::TEXT_MUTED)
                            })
                            .child(if cpu.halted {
                                "HALT".to_string()
                            } else {
                                format!("c{}", cpu.stats.cycles)
                            }),
                    ),
            )
            .child(div().v_flex().gap(px(2.0)).children((0..8).map(|i| {
                let val = cpu.reg(i as u8);
                let changed = (ui.changed_regs_mask & (1u8 << i)) != 0;
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(2.0))
                    .bg(if changed {
                        theme::rgba_hex(theme::AMBER, 0.16)
                    } else {
                        rgb(theme::STEEL_900)
                    })
                    .border_1()
                    .border_color(if changed {
                        rgb(theme::AMBER)
                    } else {
                        rgb(theme::STEEL_500)
                    })
                    .font_family(mono.clone())
                    .text_size(px(theme::T11))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if changed {
                                rgb(theme::ACCENT_AMBER)
                            } else if i == 0 {
                                rgb(theme::TEXT_MUTED)
                            } else {
                                rgb(theme::TEXT_SECONDARY)
                            })
                            .child(reg_names[i]),
                    )
                    .child(
                        div()
                            .font_weight(if changed || val != 0 {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if changed {
                                rgb(theme::TEXT_PRIMARY)
                            } else if val != 0 {
                                rgb(theme::SIG_HIGH)
                            } else {
                                rgb(theme::TEXT_MUTED)
                            })
                            .child(format!("0x{val:04X}")),
                    )
            })))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(3.0))
                    .pt(px(3.0))
                    .border_t_1()
                    .border_color(rgb(theme::BORDER_SUBTLE))
                    .child(mini_flag_pip("Z", cpu.flags.z, theme::ACCENT_AMBER, mono))
                    .child(mini_flag_pip("C", cpu.flags.c, theme::SIG_HIGH, mono))
                    .child(mini_flag_pip("N", cpu.flags.n, theme::WARNING, mono))
                    .child(mini_flag_pip("V", cpu.flags.v, theme::DANGER, mono)),
            )
    } else {
        div()
            .p_2()
            .rounded(px(2.0))
            .bg(rgb(theme::STEEL_900))
            .border_1()
            .border_color(rgb(theme::STEEL_500))
            .text_size(px(theme::T11))
            .text_color(rgb(theme::INK_3))
            .child("Press Run (or :w) to assemble, then Step.")
    };

    div()
        .v_flex()
        .w(px(148.0))
        .flex_shrink_0()
        .h_full()
        .bg(rgb(theme::STEEL_800))
        .border_l_1()
        .border_color(rgb(theme::STEEL_500))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .h(px(26.0))
                .px_2()
                .bg(rgb(theme::STEEL_700))
                .child(
                    div()
                        .text_color(rgb(theme::INK_2))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .child("Registers"),
                ),
        )
        .child(
            div()
                .id("ce-bl16-rail-scroll")
                .v_flex()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(6.0))
                .gap(px(6.0))
                .child(controls)
                .child(body),
        )
}

/// Slim 148px right rail displaying live BitPIO `PC`, `X`, `Y`, `OSR`, `ISR`, TX/RX FIFOs, and `uo_out` LEDs.
fn render_inline_bitpio_rail(
    app: &BitLevelApp,
    mono: &SharedString,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let sm_opt: Option<&BitPioMachine> = app.controller.bitpio_machine.as_ref();
    let uo_out = app
        .controller
        .bitpio_block
        .as_ref()
        .map(|b| b.bus.uo_out)
        .unwrap_or(0);

    let controls = div()
        .h_flex()
        .items_center()
        .gap(px(3.0))
        .child(rail_micro_btn(
            "ce-rail-pio-step",
            "Step",
            Some(theme::ACCENT_AMBER),
            cx.listener(|app, _, _, cx| {
                app.controller.active_tab = EditorTab::BitPioAsm;
                if app.controller.bitpio_machine.is_none() {
                    app.pull_active_editor_into_controller(cx);
                    app.controller.compile_code();
                }
                app.controller.step_clock();
                app.controller.refresh_hardware_displays();
                cx.notify();
            }),
        ))
        .child(rail_micro_btn(
            "ce-rail-pio-run",
            "+64",
            None,
            cx.listener(|app, _, _, cx| {
                app.controller.active_tab = EditorTab::BitPioAsm;
                if app.controller.bitpio_machine.is_none() {
                    app.pull_active_editor_into_controller(cx);
                    app.controller.compile_code();
                }
                app.controller.run_cycles(64);
                app.controller.refresh_hardware_displays();
                cx.notify();
            }),
        ))
        .child(rail_micro_btn(
            "ce-rail-pio-rst",
            "↺",
            None,
            cx.listener(|app, _, _, cx| {
                app.controller.active_tab = EditorTab::BitPioAsm;
                app.controller.reset_sim();
                app.controller.refresh_hardware_displays();
                cx.notify();
            }),
        ));

    let body =
        if let Some(sm) = sm_opt {
            let osr_rem = 32u8.saturating_sub(sm.osr_shift_count.min(32));
            let isr_fill = sm.isr_shift_count.min(32);
            let tx_len = sm.tx_fifo.len();
            let rx_len = sm.rx_fifo.len();

            div()
                .v_flex()
                .gap(px(4.0))
                .font_family(mono.clone())
                .text_size(px(theme::T11))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .px(px(6.0))
                        .py(px(3.0))
                        .rounded(px(2.0))
                        .bg(rgb(theme::STEEL_900))
                        .border_1()
                        .border_color(rgb(theme::STEEL_500))
                        .child(
                            div()
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme::AMBER))
                                .child(format!("PC {:02}", sm.pc)),
                        )
                        .child(
                            div()
                                .text_color(rgb(theme::INK_3))
                                .child(format!("c{}", sm.cycle)),
                        ),
                )
                .child(rail_kv("X", format!("{:08X}", sm.x), theme::AMBER))
                .child(rail_kv("Y", format!("{:08X}", sm.y), theme::PIN_GOLD))
                .child(rail_shift_bar("OSR", sm.osr, osr_rem, theme::AMBER))
                .child(rail_shift_bar("ISR", sm.isr, isr_fill, theme::SIG_ONE))
                .child(rail_fifo_slots("TX FIFO", tx_len, theme::AMBER))
                .child(rail_fifo_slots("RX FIFO", rx_len, theme::SIG_ONE))
                .child(
                    div()
                        .v_flex()
                        .gap(px(3.0))
                        .pt(px(3.0))
                        .border_t_1()
                        .border_color(rgb(theme::STEEL_500))
                        .child(
                            div()
                                .h_flex()
                                .justify_between()
                                .text_size(px(theme::T11))
                                .child(div().text_color(rgb(theme::INK_3)).child("uo_out"))
                                .child(
                                    div()
                                        .text_color(rgb(theme::SIG_ONE))
                                        .child(format!("0x{uo_out:02X}")),
                                ),
                        )
                        .child(div().h_flex().justify_between().children((0..8).rev().map(
                            |bit| {
                                let high = ((uo_out >> bit) & 1) != 0;
                                div()
                                    .w(px(11.0))
                                    .h(px(14.0))
                                    .rounded(px(2.0))
                                    .bg(if high {
                                        rgb(theme::SIG_ONE)
                                    } else {
                                        rgb(theme::LAMP_OFF)
                                    })
                                    .border_1()
                                    .border_color(if high {
                                        rgb(theme::SIG_ONE_CORE)
                                    } else {
                                        rgb(theme::STEEL_500)
                                    })
                            },
                        ))),
                )
        } else {
            div()
                .p_2()
                .rounded(px(2.0))
                .bg(rgb(theme::STEEL_900))
                .border_1()
                .border_color(rgb(theme::STEEL_500))
                .text_size(px(theme::T11))
                .text_color(rgb(theme::INK_3))
                .child("Pick an example or press Run to start.")
        };

    div()
        .v_flex()
        .w(px(148.0))
        .flex_shrink_0()
        .h_full()
        .bg(rgb(theme::STEEL_800))
        .border_l_1()
        .border_color(rgb(theme::STEEL_500))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .h(px(26.0))
                .px_2()
                .bg(rgb(theme::STEEL_700))
                .child(
                    div()
                        .text_color(rgb(theme::INK_2))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .child("State machine"),
                ),
        )
        .child(
            div()
                .id("ce-pio-rail-scroll")
                .v_flex()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(6.0))
                .gap(px(6.0))
                .child(controls)
                .child(body),
        )
}

fn rail_micro_btn(
    id: &'static str,
    label: &'static str,
    accent: Option<u32>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (bg, border, fg) = match accent {
        Some(col) => (rgb(col), rgb(col), rgb(theme::STEEL_950)),
        None => (
            rgb(theme::STEEL_700),
            rgb(theme::STEEL_500),
            rgb(theme::INK_2),
        ),
    };
    div()
        .id(id)
        .flex_1()
        .h_flex()
        .items_center()
        .justify_center()
        .h(px(22.0))
        .rounded(px(3.0))
        .cursor(CursorStyle::Arrow)
        .bg(bg)
        .border_1()
        .border_color(border)
        .font_family(theme::FONT_DISPLAY)
        .text_size(px(theme::T11))
        .font_weight(FontWeight::BOLD)
        .text_color(fg)
        .hover(move |s| {
            if accent.is_some() {
                s.opacity(0.90)
            } else {
                s.bg(rgb(theme::STEEL_600)).text_color(rgb(theme::INK))
            }
        })
        .map(|el| if accent.is_some() { el.focus_ring_on_fill() } else { el.focus_ring() })
        .on_click(on_click)
        .child(label)
}

fn mini_flag_pip(label: &'static str, active: bool, active_hex: u32, mono: &SharedString) -> Div {
    div()
        .flex_1()
        .h_flex()
        .items_center()
        .justify_center()
        .py(px(2.0))
        .rounded(px(2.0))
        .bg(if active {
            rgb(active_hex)
        } else {
            rgb(theme::LAMP_OFF)
        })
        .border_1()
        .border_color(if active {
            rgb(active_hex)
        } else {
            rgb(theme::STEEL_500)
        })
        .font_family(mono.clone())
        .text_size(px(theme::T11))
        .font_weight(FontWeight::BOLD)
        .text_color(if active {
            rgb(theme::STEEL_950)
        } else {
            rgb(theme::INK_3)
        })
        .child(label)
}

fn rail_kv(label: &'static str, value: String, accent: u32) -> Div {
    div()
        .h_flex()
        .items_center()
        .justify_between()
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(2.0))
        .bg(rgb(theme::STEEL_900))
        .border_1()
        .border_color(rgb(theme::STEEL_500))
        .child(
            div()
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(accent))
                .child(label),
        )
        .child(div().text_color(rgb(theme::INK)).child(value))
}

fn rail_shift_bar(label: &'static str, val: u32, bits: u8, accent: u32) -> Div {
    let frac = (bits as f32 / 32.0).clamp(0.0, 1.0);
    div()
        .v_flex()
        .gap(px(2.0))
        .px(px(6.0))
        .py(px(3.0))
        .rounded(px(2.0))
        .bg(rgb(theme::STEEL_900))
        .border_1()
        .border_color(rgb(theme::STEEL_500))
        .child(
            div()
                .h_flex()
                .justify_between()
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(accent))
                        .child(label),
                )
                .child(
                    div()
                        .text_color(rgb(theme::INK_2))
                        .child(format!("{:04X} ({bits}b)", val & 0xFFFF)),
                ),
        )
        .child(
            div()
                .w_full()
                .h(px(4.0))
                .rounded(px(2.0))
                .bg(rgb(theme::STEEL_950))
                .overflow_hidden()
                .child(div().h_full().w(relative(frac)).bg(rgb(accent))),
        )
}

fn rail_fifo_slots(label: &'static str, count: usize, accent: u32) -> Div {
    div()
        .h_flex()
        .items_center()
        .justify_between()
        .px(px(6.0))
        .py(px(3.0))
        .rounded(px(2.0))
        .bg(rgb(theme::STEEL_900))
        .border_1()
        .border_color(rgb(theme::STEEL_500))
        .child(
            div()
                .text_size(px(theme::T11))
                .text_color(rgb(theme::INK_3))
                .child(label),
        )
        .child(div().h_flex().gap(px(3.0)).children((0..4).map(|slot| {
            let filled = slot < count;
            div()
                .size(px(8.0))
                .rounded(px(2.0))
                .bg(if filled {
                    rgb(accent)
                } else {
                    rgb(theme::LAMP_OFF)
                })
                .border_1()
                .border_color(if filled {
                    rgb(accent)
                } else {
                    rgb(theme::STEEL_500)
                })
        })))
}

/// 3-Pane Transparent Compiler Split View (`Tiny-C | IR | BL-16 ASM`).
fn render_tiny_c_three_pane_split(
    app: &BitLevelApp,
    tiny_c_editor: &Entity<EditorState>,
    mono: &SharedString,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let compiled = app.controller.compiled_tiny_c.as_ref();
    let active_pc = app.controller.bl16_cpu.as_ref().map(|c| c.pc);

    let ir_lines: Vec<String> = compiled
        .map(|c| c.ir_listing.lines().map(str::to_string).collect())
        .unwrap_or_default();

    let asm_rows: Vec<(Option<u16>, String)> = compiled
        .map(|c| build_asm_pc_rows(&c.asm_listing, &c.program.source_map))
        .unwrap_or_default();

    let ir_pane = div()
        .v_flex()
        .w_1_4()
        .min_w_0()
        .h_full()
        .bg(rgb(theme::STEEL_800))
        .border_l_1()
        .border_color(rgb(theme::STEEL_500))
        .child(pane_mini_header(
            "IR",
            format!("{} ln", ir_lines.len()),
            theme::AMBER,
            mono,
        ))
        .child(
            div()
                .id("tinyc-ir-scroll")
                .v_flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .overflow_y_scroll()
                .p_2()
                .gap(px(1.0))
                .font_family(mono.clone())
                .text_xs()
                .when(ir_lines.is_empty(), |el| {
                    el.child(
                        div()
                            .p_1()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child("Run Tiny-C to inspect lowered IR."),
                    )
                })
                .children(ir_lines.into_iter().enumerate().map(|(idx, line)| {
                    let trimmed = line.trim();
                    let line_color = if trimmed.starts_with("func ") || trimmed.ends_with(':') {
                        rgb(theme::ACCENT_AMBER)
                    } else if trimmed.starts_with(';') || trimmed.starts_with("//") {
                        rgb(theme::TEXT_MUTED)
                    } else if trimmed.starts_with("ret")
                        || trimmed.starts_with("br")
                        || trimmed.starts_with("jmp")
                        || trimmed.starts_with("call")
                    {
                        rgb(theme::PIN_GOLD)
                    } else {
                        rgb(theme::TEXT_PRIMARY)
                    };

                    div()
                        .h_flex()
                        .items_start()
                        .gap_1p5()
                        .px_1()
                        .py(px(1.0))
                        .rounded(px(2.0))
                        .child(
                            div()
                                .w_6()
                                .flex_shrink_0()
                                .text_right()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child(format!("{:>2}", idx + 1)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_color(line_color)
                                .child(line),
                        )
                })),
        );

    let asm_pane = div()
        .v_flex()
        .w_1_4()
        .min_w_0()
        .h_full()
        .bg(rgb(theme::STEEL_800))
        .border_l_1()
        .border_color(rgb(theme::STEEL_500))
        .child(pane_mini_header(
            "ASM",
            compiled
                .map(|c| format!("{}w", c.program.words.len()))
                .unwrap_or_else(|| "0w".into()),
            theme::SIG_ONE,
            mono,
        ))
        .child(
            div()
                .id("tinyc-asm-scroll")
                .v_flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .overflow_y_scroll()
                .p_2()
                .gap(px(1.0))
                .font_family(mono.clone())
                .text_xs()
                .when(asm_rows.is_empty(), |el| {
                    el.child(
                        div()
                            .p_1()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child("Generated BL-16 assembly appears here."),
                    )
                })
                .children(asm_rows.into_iter().map(|(pc_opt, line)| {
                    let is_current_pc = pc_opt.is_some() && pc_opt == active_pc;
                    let trimmed = line.trim();
                    let text_col = if is_current_pc {
                        rgb(theme::TEXT_PRIMARY)
                    } else if trimmed.ends_with(':') {
                        rgb(theme::ACCENT_AMBER)
                    } else if trimmed.starts_with(';') {
                        rgb(theme::TEXT_MUTED)
                    } else {
                        rgb(theme::TEXT_SECONDARY)
                    };
                    let pc_str = pc_opt
                        .map(|pc| format!("{pc:04X}"))
                        .unwrap_or_else(|| "    ".into());

                    div()
                        .h_flex()
                        .items_center()
                        .gap_1()
                        .px_1()
                        .py(px(1.0))
                        .rounded(px(2.0))
                        .when(is_current_pc, |el| {
                            el.bg(rgb(theme::BG_ACTIVE))
                                .border_1()
                                .border_color(rgb(theme::SIG_HIGH))
                        })
                        .child(
                            div()
                                .w_9()
                                .flex_shrink_0()
                                .text_color(if is_current_pc {
                                    rgb(theme::SIG_HIGH)
                                } else {
                                    rgb(theme::TEXT_MUTED)
                                })
                                .child(pc_str),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_color(text_col)
                                .child(line),
                        )
                })),
        );

    div()
        .h_flex()
        .size_full()
        .min_w_0()
        .min_h_0()
        .child(
            div()
                .v_flex()
                .w_1_2()
                .min_w_0()
                .h_full()
                .bg(rgb(theme::STEEL_900))
                .child(pane_mini_header("Tiny-C", ".c", theme::SIG_ONE, mono))
                .child(div().flex_1().min_w_0().min_h_0().w_full().child(
                    render_vim_wrapped_editor(tiny_c_editor, EditorTab::TinyC, cx),
                )),
        )
        .child(ir_pane)
        .child(asm_pane)
}

/// Optional side-by-side Schematic -> Verilog read-only mirror alongside the editable Verilog buffer.
fn render_verilog_with_mirror(
    app: &BitLevelApp,
    verilog_editor: &Entity<EditorState>,
    mono: &SharedString,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let mirror_lines: Vec<String> = app
        .controller
        .live_verilog_mirror
        .lines()
        .map(str::to_string)
        .collect();

    div()
        .h_flex()
        .size_full()
        .min_w_0()
        .min_h_0()
        .child(
            div()
                .v_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .bg(rgb(theme::STEEL_900))
                .child(pane_mini_header(
                    "Verilog RTL",
                    "Editable",
                    theme::AMBER,
                    mono,
                ))
                .child(div().flex_1().min_w_0().min_h_0().w_full().child(
                    render_vim_wrapped_editor(verilog_editor, EditorTab::Verilog, cx),
                )),
        )
        .child(
            div()
                .v_flex()
                .w_1_3()
                .min_w_0()
                .h_full()
                .bg(rgb(theme::STEEL_800))
                .border_l_1()
                .border_color(rgb(theme::STEEL_500))
                .child(pane_mini_header(
                    "Board Mirror",
                    format!("{} ln", mirror_lines.len()),
                    theme::PIN_GOLD,
                    mono,
                ))
                .child(
                    div()
                        .id("verilog-mirror-scroll")
                        .v_flex()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p_2()
                        .gap(px(1.0))
                        .font_family(mono.clone())
                        .text_xs()
                        .children(mirror_lines.into_iter().enumerate().map(|(i, line)| {
                            div()
                                .h_flex()
                                .gap_1p5()
                                .child(
                                    div()
                                        .w_6()
                                        .flex_shrink_0()
                                        .text_right()
                                        .text_color(rgb(theme::TEXT_MUTED))
                                        .child(format!("{:>2}", i + 1)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_color(rgb(theme::TEXT_SECONDARY))
                                        .child(line),
                                )
                        })),
                ),
        )
}

fn pane_mini_header(
    title: &'static str,
    right: impl Into<SharedString>,
    accent: u32,
    mono: &SharedString,
) -> Div {
    div()
        .h_flex()
        .items_center()
        .justify_between()
        .h(px(26.0))
        .px_2()
        .bg(rgb(theme::STEEL_800))
        .border_b_1()
        .border_color(rgb(theme::STEEL_500))
        .child(
            div()
                .h_flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .w(px(3.0))
                        .h(px(12.0))
                        .rounded(px(1.0))
                        .bg(rgb(accent)),
                )
                .child(
                    div()
                        .font_family(theme::FONT_DISPLAY)
                        .text_size(px(theme::T11))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme::INK_2))
                        .child(title),
                ),
        )
        .child(
            div()
                .font_family(mono.clone())
                .text_size(px(theme::T11))
                .text_color(rgb(theme::INK_3))
                .child(right.into()),
        )
}

/// Quiet mono summary of what the buffer compiled to ("12 cells · depth 3", "18 words").
fn build_stats(app: &BitLevelApp, tab: EditorTab) -> Option<String> {
    let c = &app.controller;
    match tab {
        EditorTab::Verilog => {
            if c.bench_mode == BenchMode::VerilogHw && c.verilog_dirty_at.is_some() {
                return Some("updating…".into());
            }
            let depth = c.synth_layout.as_ref().map(|l| l.depth).unwrap_or(0);
            Some(format!(
                "{} cells · depth {depth}",
                c.cell_metrics.standard_cells
            ))
        }
        EditorTab::Bl16Asm => c
            .assembled_bl16
            .as_ref()
            .map(|p| format!("{} words", p.words.len())),
        EditorTab::TinyC | EditorTab::TinyCIr => c
            .compiled_tiny_c
            .as_ref()
            .map(|t| format!("{} words", t.program.words.len())),
        EditorTab::BitPioAsm => c.assembled_pio.as_ref().map(|a| {
            format!(
                "{}/{MAX_BITPIO_INSTRUCTIONS} instructions",
                a.program.instructions.len()
            )
        }),
        EditorTab::Schematic => None,
    }
}

/// Vim mode pill (or the `:command` being typed).
fn render_vim_pill(app: &BitLevelApp, mono: &SharedString) -> Div {
    let vim = &app.vim_state;
    let (label, col): (SharedString, u32) = match vim.mode {
        VimMode::Normal => ("NORMAL".into(), theme::AMBER),
        VimMode::Insert => ("INSERT".into(), theme::SIG_Z),
        VimMode::Visual { .. } => ("VISUAL".into(), theme::MEDAL_GOLD),
        VimMode::Command => (format!(":{}▏", vim.command_buf).into(), theme::AMBER),
    };
    div()
        .h_flex()
        .gap(px(8.0))
        .child(
            div()
                .px(px(6.0))
                .rounded(px(3.0))
                .bg(theme::rgba_hex(col, 0.16))
                .text_color(rgb(col))
                .font_weight(FontWeight::SEMIBOLD)
                .font_family(mono.clone())
                .child(label),
        )
        .when_some(vim.pending_key, |el, k| {
            el.child(div().text_color(rgb(theme::INK_2)).child(format!("{k}…")))
        })
        .when(vim.mode == VimMode::Command, |el| {
            el.child(
                div()
                    .text_color(rgb(theme::INK_3))
                    .child(":w run · :q close · :wq both"),
            )
        })
        .when_some(vim.status_message.clone(), |el, msg| {
            el.child(div().text_color(rgb(theme::INK_2)).child(msg))
        })
}

/// One-line status bar (`Ln, Col` · Vim mode · build stats · problems) with the problems list
/// expanding above it.
fn render_bottom_status_bar(
    app: &BitLevelApp,
    effective_tab: EditorTab,
    ui: &CodeEditorUiState,
    mono: &SharedString,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let diags = &app.controller.diagnostics;
    let errors = diags.iter().filter(|d| d.is_error()).count();
    let total = diags.len();

    let pos = app.editor_for_tab(effective_tab).read(cx).cursor_position();
    let cursor = format!("Ln {}, Col {}", pos.line + 1, pos.character + 1);

    let (icon, col, label) = if total == 0 {
        (IconName::Check, theme::INK_3, "No problems".to_string())
    } else {
        (
            if errors > 0 {
                IconName::CircleX
            } else {
                IconName::TriangleAlert
            },
            if errors > 0 {
                theme::DANGER
            } else {
                theme::AMBER
            },
            format!("{total} problem{}", if total == 1 { "" } else { "s" }),
        )
    };
    let expanded = ui.diagnostics_expanded && total > 0;
    let problems = div()
        .id("ce-diag-tray-toggle")
        .h_flex()
        .flex_shrink_0()
        .h(px(20.0))
        .px(px(6.0))
        .gap(px(5.0))
        .rounded(px(4.0))
        .text_color(rgb(col))
        .child(Icon::new(icon).with_size(px(12.0)))
        .child(label)
        .when(total > 0, |el| {
            el.cursor_pointer()
                .when(expanded, |el| el.bg(rgb(theme::STEEL_700)))
                .hover(|s| s.bg(rgb(theme::STEEL_700)))
                .focus_ring()
                .on_click(cx.listener(|_, _, _, cx| {
                    mutate_ui_state(|s| s.diagnostics_expanded = !s.diagnostics_expanded);
                    cx.notify();
                }))
                .child(
                    Icon::new(if expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronUp
                    })
                    .with_size(px(12.0))
                    .text_color(rgb(theme::INK_3)),
                )
        });

    let bar = div()
        .h_flex()
        .flex_shrink_0()
        .h(px(STATUS_H))
        .px(px(10.0))
        .gap(px(12.0))
        .bg(rgb(theme::STEEL_800))
        .text_size(px(theme::T11))
        .child(
            div()
                .font_family(mono.clone())
                .text_color(rgb(theme::INK_3))
                .whitespace_nowrap()
                .child(cursor),
        )
        .when(app.vim_enabled, |el| el.child(render_vim_pill(app, mono)))
        .child(div().flex_1().min_w_0())
        .children(build_stats(app, effective_tab).map(|stats| {
            div()
                .font_family(mono.clone())
                .text_color(rgb(theme::INK_3))
                .whitespace_nowrap()
                .child(stats)
        }))
        .child(problems);

    div()
        .v_flex()
        .flex_shrink_0()
        .w_full()
        .when(expanded, |el| {
            el.child(
                div()
                    .id("ce-diag-scroll")
                    .v_flex()
                    .max_h(px(160.0))
                    .overflow_y_scroll()
                    .py(px(4.0))
                    .bg(rgb(theme::STEEL_800))
                    .children(
                        diags
                            .iter()
                            .enumerate()
                            .map(|(i, d)| render_diagnostic_row(i, d, effective_tab, mono, cx)),
                    ),
            )
        })
        .child(bar)
}

/// One clickable problem: severity icon · line · message (and hint). Click jumps to the line.
fn render_diagnostic_row(
    ix: usize,
    diag: &Diagnostic,
    tab: EditorTab,
    mono: &SharedString,
    cx: &mut Context<BitLevelApp>,
) -> Stateful<Div> {
    let (icon, col) = match diag.severity {
        Severity::Error => (IconName::CircleX, theme::DANGER),
        Severity::Warning => (IconName::TriangleAlert, theme::AMBER),
        Severity::Info | Severity::Hint => (IconName::Info, theme::SIG_Z),
    };
    let line = diag.span.map(|s| s.line);
    div()
        .id(("ce-diag", ix))
        .h_flex()
        .items_start()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(4.0))
        .text_size(px(12.0))
        .when_some(line, |el, ln| {
            el.cursor_pointer()
                .hover(|s| s.bg(rgb(theme::STEEL_700)))
                .focus_ring()
                .on_click(cx.listener(move |app, _, window, cx| {
                    let ed = app.editor_for_tab(tab);
                    jump_editor_to_line(&ed, ln, window, cx);
                    ed.update(cx, |ed, cx| ed.focus(window, cx));
                    if tab == EditorTab::Verilog {
                        app.controller.set_highlighted_verilog_line(Some(ln));
                    }
                    cx.notify();
                }))
        })
        .child(
            div()
                .pt(px(2.0))
                .text_color(rgb(col))
                .child(Icon::new(icon).with_size(px(12.0))),
        )
        .child(
            div()
                .w(px(44.0))
                .flex_shrink_0()
                .font_family(mono.clone())
                .text_color(rgb(theme::INK_3))
                .child(line.map(|l| format!("Ln {l}")).unwrap_or_default()),
        )
        .child(
            div()
                .v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    div()
                        .text_color(rgb(theme::INK))
                        .child(diag.message.clone()),
                )
                .when_some(diag.hint.clone(), |el, hint| {
                    el.child(div().text_color(rgb(theme::INK_3)).child(hint))
                }),
        )
}

/// Format a deterministic short hex prefix (`0xABCD1234`) from a 32-char `NetlistHash` hex string.
#[allow(dead_code)]
pub(crate) fn short_hex_hash(full_hex: &str) -> String {
    let prefix: String = full_hex.chars().take(8).collect();
    if prefix.is_empty() {
        "none".into()
    } else {
        format!("0x{prefix}")
    }
}

/// Pair each line of a generated BL-16 ASM listing with its assembled PC address (if that line
/// emitted an instruction word in `source_map`).
pub(crate) fn build_asm_pc_rows(
    asm_listing: &str,
    source_map: &[bitlevel_core::SourceMapEntry],
) -> Vec<(Option<u16>, String)> {
    let mut line_to_pc: BTreeMap<usize, u16> = BTreeMap::new();
    for entry in source_map {
        line_to_pc.entry(entry.line).or_insert(entry.pc);
    }

    asm_listing
        .lines()
        .enumerate()
        .map(|(idx, line)| {
            let line_no = idx + 1;
            let pc = line_to_pc.get(&line_no).copied();
            (pc, line.to_string())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitlevel_asm::compile_tiny_c;

    #[::core::prelude::v1::test]
    fn float_panel_moves_and_resizes_inside_the_board() {
        let start = FloatRect::default_in(1000.0, 600.0);
        assert_eq!(start.left + start.w + FLOAT_MARGIN, 1000.0);
        assert_eq!(start.top, FLOAT_MARGIN);

        // Dragging far past the edge pins the panel to the board corner.
        let moved = start.dragged(FloatDrag::Move, -5000.0, 5000.0, 1000.0, 600.0);
        assert_eq!((moved.left, moved.top), (0.0, 600.0 - start.h));
        assert_eq!((moved.w, moved.h), (start.w, start.h));

        // Resizing respects the minimum and never grows past the board edge.
        let tiny = start.dragged(FloatDrag::Resize, -5000.0, -5000.0, 1000.0, 600.0);
        assert_eq!((tiny.w, tiny.h), (FLOAT_MIN_W, FLOAT_MIN_H));
        let huge = start.dragged(FloatDrag::Resize, 5000.0, 5000.0, 1000.0, 600.0);
        assert_eq!(huge.left + huge.w, 1000.0);
        assert_eq!(huge.top + huge.h, 600.0);
    }

    #[::core::prelude::v1::test]
    fn short_hex_hash_truncates_cleanly() {
        assert_eq!(
            short_hex_hash("deadbeef1234567890abcdef01234567"),
            "0xdeadbeef"
        );
        assert_eq!(short_hex_hash(""), "none");
    }

    #[::core::prelude::v1::test]
    fn tiny_c_asm_pc_rows_align_with_source_map() {
        let compiled = compile_tiny_c("int main() { int a = 3; int b = 4; return a + b; }\n");
        assert!(!compiled.has_errors());
        let rows = build_asm_pc_rows(&compiled.asm_listing, &compiled.program.source_map);
        assert!(!rows.is_empty());
        assert!(rows.iter().any(|(pc, _)| pc.is_some()));
    }

    #[::core::prelude::v1::test]
    fn all_pio_presets_assemble_without_errors() {
        for preset in PIO_PRESETS {
            let asm = bitlevel_asm::assemble_bitpio_detailed(preset.source);
            assert!(
                !asm.has_errors(),
                "BitPIO preset {} failed to assemble: {:?}",
                preset.label,
                asm.assembled.diagnostics
            );
            assert!(asm.program.instructions.len() <= MAX_BITPIO_INSTRUCTIONS);
        }
    }

    #[::core::prelude::v1::test]
    fn code_column_offset_scales_exactly_with_zoom() {
        // Left padding + the library's fixed gutter margin == 14 px × zoom, once zoom ≥ ~0.43.
        for zoom in [0.5_f32, 1.0, 1.5, 2.75] {
            let (left, right, v) = scaled_editor_padding(theme::T13 * zoom);
            assert!((left + GUTTER_FIXED_MARGIN - 14.0 * zoom).abs() < 1e-4, "zoom {zoom}");
            assert!((right - 8.0 * zoom).abs() < 1e-4 && (v - 4.0 * zoom).abs() < 1e-4);
        }
        // Too small to absorb the margin: never negative.
        assert_eq!(scaled_editor_padding(theme::T13 * 0.2).0, 0.0);
    }
}
