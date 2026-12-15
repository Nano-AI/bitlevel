//! Embedded Split-Screen & Pop-Out Code Editor (`Verilog`, `BL-16`, `BitPIO`, `Tiny-C`)
//! with VIM modal keybindings (`.capture_key_down(...)`), live Verilog -> Hardware telemetry,
//! synth hazard banner, bidirectional source-line <-> gate highlighting, inline Register / BitPIO
//! rail, Tiny-C 3-Pane (`Tiny-C | IR | ASM`), and single-line status / diagnostics tray.
//!
//! Styled in BitLevel's **Solder-Mask Flight Bench** palette (`STEEL_950..STEEL_500`,
//! `AMBER`, `SIG_ONE`, `SIG_X`, bundled `Barlow Condensed` + `JetBrains Mono`, >= 11px floor).

use crate::app::{BitLevelApp, CenterViewMode, CodeSplitMode};
use crate::controller::{AppScreen, BenchMode, EditorTab};
use crate::materials::{self, LampState};
use crate::theme;
use crate::vim_editor::{self, VimCommandAction, VimMode};
use bitlevel_asm::{bitpio_firmware, MAX_BITPIO_INSTRUCTIONS};
use bitlevel_core::{Diagnostic, LevelMode, NodeId, PlayMode, ProtocolKind, Severity, TierId};
use bitlevel_sim::{BitPioMachine, Bl16Cpu};
use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::{RopeExt as _, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::RefCell;
use std::collections::BTreeMap;

/// Local UI state for the embedded code editor (kept per-thread so `BitLevelApp` stays unchanged).
#[derive(Debug, Clone)]
struct CodeEditorUiState {
    tiny_c_split_enabled: bool,
    diagnostics_expanded: bool,
    show_verilog_mirror: bool,
    show_inline_regs: bool,
    last_cpu_cycle: u64,
    last_cpu_regs: [u16; 8],
    changed_regs_mask: u8,
    last_synced_selected_node: Option<NodeId>,
}

impl Default for CodeEditorUiState {
    fn default() -> Self {
        Self {
            tiny_c_split_enabled: false,
            diagnostics_expanded: false,
            show_verilog_mirror: false,
            show_inline_regs: true,
            last_cpu_cycle: 0,
            last_cpu_regs: [0; 8],
            changed_regs_mask: 0,
            last_synced_selected_node: None,
        }
    }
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

fn mutate_ui_state(f: impl FnOnce(&mut CodeEditorUiState)) {
    EDITOR_UI_STATE.with(|s| f(&mut s.borrow_mut()));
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

/// Render the embedded syntax-highlighted code editor workspace for the active [`EditorTab`].
pub fn render(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let ui = read_and_sync_ui_state(app.controller.bl16_cpu.as_ref());
    let mono: SharedString = theme::FONT_MONO.into();
    let active_tab = app.controller.active_tab;
    let effective_tab = match active_tab {
        EditorTab::Schematic => EditorTab::Verilog,
        EditorTab::TinyCIr => EditorTab::TinyC,
        other => other,
    };

    // Live Verilog -> Hardware sync: pull edits into controller (triggers 250ms debounce)
    // and keep cursor line <-> board gate highlights synchronized in both directions.
    if effective_tab == EditorTab::Verilog {
        let current_text = app.verilog_editor.read(cx).value().to_string();
        if current_text != app.controller.verilog_source {
            app.controller
                .set_code_for_tab(EditorTab::Verilog, current_text);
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

    let header_bar = render_header_bar(app, effective_tab, &ui, &mono, cx);
    let verilog_telemetry = render_verilog_telemetry_strip(app, effective_tab, &mono, cx);
    let synth_hazard = render_verilog_hazard_banner(app, effective_tab);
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
        .child(header_bar)
        .children(verilog_telemetry)
        .children(synth_hazard)
        .children(pio_strip)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .w_full()
                .child(main_body),
        )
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

/// Verilog telemetry strip: file tab, `CELLS · DEPTH · SYNTH ms`, live source-line <-> gate
/// sync link, and 5-segment synth state bar (`Green`=ok, `Amber`=pending, `Red`=halted).
fn render_verilog_telemetry_strip(
    app: &BitLevelApp,
    effective_tab: EditorTab,
    mono: &SharedString,
    cx: &mut Context<BitLevelApp>,
) -> Option<Div> {
    if effective_tab != EditorTab::Verilog {
        return None;
    }

    let file_name = verilog_file_tab_name(app);
    let cells = app.controller.cell_metrics.standard_cells;
    let depth = app
        .controller
        .synth_layout
        .as_ref()
        .map(|l| l.depth)
        .unwrap_or(0);
    let truncated = app
        .controller
        .synth_layout
        .as_ref()
        .is_some_and(|l| l.truncated);
    let synth_ms = app.controller.last_synth_ms;

    let telemetry_text = if truncated {
        format!("WORD-LEVEL VIEW · {cells} CELLS · DEPTH {depth}")
    } else {
        format!("CELLS {cells} · DEPTH {depth} · SYNTH {synth_ms} ms")
    };

    let (bar_lit, bar_state) = if app.controller.synth_error.is_some() {
        (5usize, LampState::Red)
    } else if app.controller.verilog_dirty_at.is_some() {
        (3usize, LampState::Amber)
    } else if app.controller.synth_layout.is_some() {
        (5usize, LampState::Green)
    } else {
        (0usize, LampState::Off)
    };

    // Bidirectional Source-Line <-> Gate Highlight badge
    let selected_gate_line = app.controller.selected_node_verilog_line();
    let linked_count = app.controller.highlighted_synth_nodes.len();
    let active_line = app.controller.highlighted_verilog_line;

    let link_badge: Option<AnyElement> = if let Some(gate_ln) = selected_gate_line {
        Some(
            div()
                .id("ce-gate-line-jump")
                .h_flex()
                .items_center()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(2.0))
                .cursor(CursorStyle::Arrow)
                .bg(theme::rgba_hex(theme::AMBER, 0.18))
                .border_1()
                .border_color(rgb(theme::AMBER))
                .font_family(mono.clone())
                .text_size(px(theme::T11))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(theme::AMBER))
                .hover(|s| s.bg(theme::rgba_hex(theme::AMBER, 0.28)))
                .on_click(cx.listener(move |app, _, window, cx| {
                    jump_editor_to_line(&app.verilog_editor, gate_ln, window, cx);
                    app.controller.set_highlighted_verilog_line(Some(gate_ln));
                    cx.notify();
                }))
                .child(format!("GATE -> L{gate_ln}"))
                .into_any_element(),
        )
    } else if let Some(ln) = active_line
        && linked_count > 0
    {
        Some(
            div()
                .h_flex()
                .items_center()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(2.0))
                .bg(theme::rgba_hex(theme::SIG_ONE, 0.14))
                .border_1()
                .border_color(rgb(theme::SIG_ONE))
                .font_family(mono.clone())
                .text_size(px(theme::T11))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::SIG_ONE))
                .child(format!(
                    "L{ln} -> {linked_count} GATE{}",
                    if linked_count == 1 { "" } else { "S" }
                ))
                .into_any_element(),
        )
    } else {
        None
    };

    Some(
        div()
            .h_flex()
            .items_center()
            .justify_between()
            .h(px(28.0))
            .w_full()
            .px_2()
            .gap_2()
            .bg(rgb(theme::STEEL_800))
            .border_b_1()
            .border_color(rgb(theme::STEEL_500))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(2.0))
                            .bg(rgb(theme::STEEL_900))
                            .border_1()
                            .border_color(rgb(theme::STEEL_500))
                            .font_family(mono.clone())
                            .text_size(px(theme::T11))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::INK))
                            .whitespace_nowrap()
                            .child(file_name),
                    )
                    .child(
                        div()
                            .font_family(mono.clone())
                            .text_size(px(theme::T11))
                            .text_color(rgb(theme::INK_3))
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(telemetry_text),
                    ),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .children(link_badge)
                    .child(materials::bar_graph(5, bar_lit, bar_state)),
            ),
    )
}

/// Crisp amber hazard bar rendered above the Verilog editor when synthesis is halted.
fn render_verilog_hazard_banner(app: &BitLevelApp, effective_tab: EditorTab) -> Option<Div> {
    if effective_tab != EditorTab::Verilog {
        return None;
    }
    let err = app.controller.synth_error.as_ref()?;
    Some(materials::hazard_bar(err.clone()).w_full())
}

/// Filter visible language tabs to those relevant to the active level (or all 4 in Sandbox).
fn visible_lang_tabs(app: &BitLevelApp, effective_tab: EditorTab) -> Vec<(EditorTab, &'static str, &'static str)> {
    const ALL: [(EditorTab, &str, &str); 4] = [
        (EditorTab::Verilog, "Verilog", "ce-tab-verilog"),
        (EditorTab::Bl16Asm, "BL-16", "ce-tab-asm"),
        (EditorTab::BitPioAsm, "BitPIO", "ce-tab-pio"),
        (EditorTab::TinyC, "Tiny-C", "ce-tab-tinyc"),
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
    };

    if !chosen.contains(&effective_tab) {
        chosen.push(effective_tab);
    }

    ALL.into_iter()
        .filter(|(tab, _, _)| chosen.contains(tab))
        .collect()
}

/// Compile active buffer, advance execution when applicable, refresh live peripherals & status.
fn compile_and_run_active(app: &mut BitLevelApp, effective_tab: EditorTab, cx: &mut Context<BitLevelApp>) {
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
                "{err_count} error{} — see diagnostics below.",
                if err_count == 1 { "" } else { "s" }
            ),
            true,
            cx,
        );
    }
}

/// Single compact 32px anodized header bar (replaces v1's stacked dual toolbars).
fn render_header_bar(
    app: &BitLevelApp,
    effective_tab: EditorTab,
    ui: &CodeEditorUiState,
    mono: &SharedString,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let lang_tabs = visible_lang_tabs(app, effective_tab);
    let ext_name = app.external_editor.detected_editor().display_name();
    let is_watching = app.external_editor.is_watching()
        && app.external_editor.active_file_path().is_some();

    // Left: compact segmented language switcher
    let segmented_tabs = div()
        .h_flex()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(3.0))
        .bg(rgb(theme::STEEL_950))
        .border_1()
        .border_color(rgb(theme::STEEL_500))
        .children(lang_tabs.into_iter().map(|(tab, label, id)| {
            let is_active = tab == effective_tab;
            let (bg, fg) = if is_active {
                (rgb(theme::STEEL_600), rgb(theme::INK))
            } else {
                (rgba(0x00000000), rgb(theme::INK_2))
            };

            div()
                .id(id)
                .h_flex()
                .items_center()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px_2()
                .py(px(2.0))
                .rounded(px(2.0))
                .cursor(CursorStyle::Arrow)
                .bg(bg)
                .font_family(theme::FONT_DISPLAY)
                .text_size(px(theme::T13))
                .font_weight(if is_active {
                    FontWeight::BOLD
                } else {
                    FontWeight::SEMIBOLD
                })
                .text_color(fg)
                .hover(move |s| {
                    if is_active {
                        s
                    } else {
                        s.bg(rgb(theme::STEEL_700)).text_color(rgb(theme::INK))
                    }
                })
                .on_click(cx.listener(move |app, _, _window, cx| {
                    app.pull_active_editor_into_controller(cx);
                    app.controller.active_tab = tab;
                    app.vim_state.reset_to_normal();
                    app.controller.sync_and_simulate();
                    cx.notify();
                }))
                .child(label)
        }));

    // Optional single context toggle (3-Pane on Tiny-C, Mirror on Verilog)
    let context_toggle: Option<Stateful<Div>> = match effective_tab {
        EditorTab::TinyC => Some(compact_toggle_pill(
            "ce-toggle-tinyc-split",
            "3-Pane",
            ui.tiny_c_split_enabled,
            cx.listener(|_app, _, _, cx| {
                mutate_ui_state(|s| s.tiny_c_split_enabled = !s.tiny_c_split_enabled);
                cx.notify();
            }),
        )),
        EditorTab::Verilog => Some(compact_toggle_pill(
            "ce-verilog-mirror-toggle",
            "Mirror",
            ui.show_verilog_mirror,
            cx.listener(|_app, _, _, cx| {
                mutate_ui_state(|s| s.show_verilog_mirror = !s.show_verilog_mirror);
                cx.notify();
            }),
        )),
        _ => None,
    };

    // VIM toggle pill with live mode badge when active
    let vim_active = app.vim_enabled;
    let vim_mode = app.vim_state.mode;
    let vim_accent = match vim_mode {
        VimMode::Normal => theme::AMBER,
        VimMode::Insert => theme::SIG_ONE,
        VimMode::Visual { .. } => theme::MEDAL_GOLD,
        VimMode::Command => theme::AMBER,
    };

    let vim_pill = div()
        .id("ce-vim-toggle")
        .h_flex()
        .items_center()
        .gap_1()
        .flex_shrink_0()
        .whitespace_nowrap()
        .h(px(24.0))
        .px_2()
        .rounded(px(3.0))
        .cursor(CursorStyle::Arrow)
        .bg(if vim_active {
            theme::rgba_hex(vim_accent, 0.16)
        } else {
            rgb(theme::STEEL_700)
        })
        .border_1()
        .border_color(if vim_active {
            rgb(vim_accent)
        } else {
            rgb(theme::STEEL_500)
        })
        .font_family(mono.clone())
        .text_size(px(theme::T11))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(if vim_active {
            rgb(vim_accent)
        } else {
            rgb(theme::INK_2)
        })
        .hover(move |s| {
            if vim_active {
                s.bg(theme::rgba_hex(vim_accent, 0.24))
            } else {
                s.bg(rgb(theme::STEEL_600))
                    .border_color(rgb(theme::STEEL_RIM_HI))
                    .text_color(rgb(theme::INK))
            }
        })
        .on_click(cx.listener(move |app, _, window, cx| {
            app.vim_enabled = !app.vim_enabled;
            app.vim_state.reset_to_normal();
            let ed = app.editor_for_tab(effective_tab);
            ed.update(cx, |state, cx| state.focus(window, cx));
            cx.notify();
        }))
        .child("VIM")
        .when(vim_active, |el| {
            el.child(
                div()
                    .px(px(4.0))
                    .rounded(px(2.0))
                    .bg(rgb(vim_accent))
                    .text_color(rgb(theme::STEEL_950))
                    .text_size(px(theme::T11))
                    .font_weight(FontWeight::BOLD)
                    .child(vim_mode.badge_label()),
            )
        });

    // Split | Float | Full layout switcher
    let layout_modes: [(CodeSplitMode, CenterViewMode, &'static str, &'static str); 3] = [
        (
            CodeSplitMode::Split,
            CenterViewMode::SplitSchematicCode,
            "Split",
            "ce-layout-split",
        ),
        (
            CodeSplitMode::Float,
            CenterViewMode::SplitSchematicCode,
            "Float",
            "ce-layout-float",
        ),
        (
            CodeSplitMode::Full,
            CenterViewMode::Code,
            "Full",
            "ce-layout-full",
        ),
    ];

    let layout_switcher = div()
        .h_flex()
        .items_center()
        .gap(px(1.0))
        .p(px(2.0))
        .rounded(px(3.0))
        .bg(rgb(theme::STEEL_950))
        .border_1()
        .border_color(rgb(theme::STEEL_500))
        .children(layout_modes.into_iter().map(|(mode, legacy, label, id)| {
            let active = app.code_layout == mode;
            div()
                .id(id)
                .h_flex()
                .items_center()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(6.0))
                .py(px(1.5))
                .rounded(px(2.0))
                .cursor(CursorStyle::Arrow)
                .bg(if active {
                    rgb(theme::STEEL_600)
                } else {
                    rgba(0x00000000)
                })
                .font_family(theme::FONT_DISPLAY)
                .text_size(px(theme::T11))
                .font_weight(if active {
                    FontWeight::BOLD
                } else {
                    FontWeight::SEMIBOLD
                })
                .text_color(if active {
                    rgb(theme::AMBER)
                } else {
                    rgb(theme::INK_3)
                })
                .hover(move |s| {
                    if active {
                        s
                    } else {
                        s.bg(rgb(theme::STEEL_700)).text_color(rgb(theme::INK))
                    }
                })
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.code_layout = mode;
                    app.center_view_mode = legacy;
                    cx.notify();
                }))
                .child(label)
        }));

    // External Zed / VS Code button
    let ext_btn = div()
        .id("ce-open-external")
        .h_flex()
        .items_center()
        .gap_1()
        .flex_shrink_0()
        .whitespace_nowrap()
        .h(px(24.0))
        .px(px(7.0))
        .rounded(px(3.0))
        .cursor(CursorStyle::Arrow)
        .bg(rgb(theme::STEEL_700))
        .border_1()
        .border_color(if is_watching {
            rgb(theme::SIG_ONE)
        } else {
            rgb(theme::STEEL_500)
        })
        .font_family(theme::FONT_DISPLAY)
        .text_size(px(theme::T11))
        .font_weight(FontWeight::BOLD)
        .text_color(if is_watching {
            rgb(theme::SIG_ONE)
        } else {
            rgb(theme::INK_2)
        })
        .hover(|s| {
            s.bg(rgb(theme::STEEL_600))
                .border_color(rgb(theme::STEEL_RIM_HI))
                .text_color(rgb(theme::INK))
        })
        .on_click(cx.listener(|app, _, _, cx| {
            app.open_active_in_external_editor(cx);
        }))
        .when(is_watching, |el| {
            el.child(
                div()
                    .w(px(4.0))
                    .h(px(10.0))
                    .rounded(px(1.0))
                    .bg(rgb(theme::SIG_ONE)),
            )
        })
        .child(ext_name);

    // Primary ▶ Run CTA
    let run_btn = div()
        .id("ce-compile-sim")
        .h_flex()
        .items_center()
        .gap_1()
        .flex_shrink_0()
        .whitespace_nowrap()
        .h(px(24.0))
        .px_2()
        .rounded(px(3.0))
        .cursor(CursorStyle::Arrow)
        .bg(rgb(theme::SIG_ONE))
        .font_family(theme::FONT_DISPLAY)
        .text_size(px(theme::T13))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(theme::STEEL_950))
        .hover(|s| s.opacity(0.90))
        .active(|s| s.opacity(0.78))
        .on_click(cx.listener(move |app, _, _window, cx| {
            compile_and_run_active(app, effective_tab, cx);
        }))
        .child("▶ RUN");

    // Close × button
    let close_btn = div()
        .id("ce-close-btn")
        .h_flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .size(px(24.0))
        .rounded(px(3.0))
        .cursor(CursorStyle::Arrow)
        .text_size(px(theme::T13))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(theme::INK_3))
        .hover(|s| s.bg(rgb(theme::STEEL_600)).text_color(rgb(theme::INK)))
        .on_click(cx.listener(|app, _, window, cx| {
            app.pull_active_editor_into_controller(cx);
            app.code_layout = CodeSplitMode::Hidden;
            app.center_view_mode = CenterViewMode::Schematic;
            app.controller.active_tab = EditorTab::Schematic;
            app.vim_state.reset_to_normal();
            window.focus(&app.focus_handle, cx);
            cx.notify();
        }))
        .child("×");

    div()
        .h_flex()
        .items_center()
        .justify_between()
        .h(px(34.0))
        .w_full()
        .px_2()
        .gap_2()
        .bg(rgb(theme::STEEL_800))
        .border_b_1()
        .border_color(rgb(theme::STEEL_500))
        .child(
            div()
                .h_flex()
                .items_center()
                .gap_1p5()
                .min_w_0()
                .overflow_hidden()
                .child(segmented_tabs)
                .children(context_toggle),
        )
        .child(
            div()
                .h_flex()
                .items_center()
                .gap_1p5()
                .flex_shrink_0()
                .child(vim_pill)
                .child(layout_switcher)
                .child(ext_btn)
                .child(run_btn)
                .child(close_btn),
        )
}

fn compact_toggle_pill(
    id: &'static str,
    label: &'static str,
    active: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (bg, border, fg) = if active {
        (
            theme::rgba_hex(theme::AMBER, 0.16),
            rgb(theme::AMBER),
            rgb(theme::AMBER),
        )
    } else {
        (
            rgb(theme::STEEL_700),
            rgb(theme::STEEL_500),
            rgb(theme::INK_2),
        )
    };

    div()
        .id(id)
        .h_flex()
        .items_center()
        .flex_shrink_0()
        .whitespace_nowrap()
        .h(px(24.0))
        .px(px(7.0))
        .rounded(px(3.0))
        .cursor(CursorStyle::Arrow)
        .bg(bg)
        .border_1()
        .border_color(border)
        .font_family(theme::FONT_DISPLAY)
        .text_size(px(theme::T11))
        .font_weight(FontWeight::BOLD)
        .text_color(fg)
        .hover(|s| s.bg(rgb(theme::STEEL_600)).text_color(rgb(theme::INK)))
        .on_click(on_click)
        .child(label)
}

/// Compact BitPIO Firmware Preset strip — shown ONLY on the BitPIO tab.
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
                            .font_family(theme::FONT_DISPLAY)
                            .text_size(px(theme::T11))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme::INK_3))
                            .child("FIRMWARE"),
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
                                    format!("Loaded BitPIO {} on fixed ASIC netlist.", preset.label),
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
fn render_vim_wrapped_editor(
    editor_entity: &Entity<EditorState>,
    effective_tab: EditorTab,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let ed_for_keys = editor_entity.clone();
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
                VimCommandAction::QuitEditor => {
                    app.pull_active_editor_into_controller(cx);
                    app.code_layout = CodeSplitMode::Hidden;
                    app.center_view_mode = CenterViewMode::Schematic;
                    app.controller.active_tab = EditorTab::Schematic;
                    app.vim_state.reset_to_normal();
                    window.focus(&app.focus_handle, cx);
                }
                VimCommandAction::WriteAndQuit => {
                    compile_and_run_active(app, effective_tab, cx);
                    app.code_layout = CodeSplitMode::Hidden;
                    app.center_view_mode = CenterViewMode::Schematic;
                    app.controller.active_tab = EditorTab::Schematic;
                    app.vim_state.reset_to_normal();
                    window.focus(&app.focus_handle, cx);
                }
            }
            cx.notify();
        }))
        .child(
            Editor::new(editor_entity)
                .h_full()
                .appearance(false)
                .bordered(false)
                .px_2()
                .py_1(),
        )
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
    } else if effective_tab == EditorTab::Verilog && ui.show_verilog_mirror {
        render_verilog_with_mirror(app, &editor_entity, mono, cx).into_any_element()
    } else {
        render_vim_wrapped_editor(&editor_entity, effective_tab, cx).into_any_element()
    };

    // Optional slim 148px inline live Register / BitPIO strip docked inside the right edge
    let inline_rail = if ui.show_inline_regs {
        match effective_tab {
            EditorTab::Bl16Asm | EditorTab::TinyC => {
                Some(render_inline_bl16_rail(app, ui, mono, cx))
            }
            EditorTab::BitPioAsm => Some(render_inline_bitpio_rail(app, mono, cx)),
            _ => None,
        }
    } else {
        None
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
            .child(
                div()
                    .v_flex()
                    .gap(px(2.0))
                    .children((0..8).map(|i| {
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
                    })),
            )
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
            .child("Press ▶ RUN or :w to assemble and step registers.")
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
                .border_b_1()
                .border_color(rgb(theme::STEEL_500))
                .child(
                    div()
                        .font_family(theme::FONT_DISPLAY)
                        .text_size(px(theme::T11))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme::AMBER))
                        .child("BL-16 REGS"),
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

    let body = if let Some(sm) = sm_opt {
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
                    .child(
                        div()
                            .h_flex()
                            .justify_between()
                            .children((0..8).rev().map(|bit| {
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
                            })),
                    ),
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
            .child("Pick a firmware preset or press ▶ RUN to start BitPIO.")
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
                .border_b_1()
                .border_color(rgb(theme::STEEL_500))
                .child(
                    div()
                        .font_family(theme::FONT_DISPLAY)
                        .text_size(px(theme::T11))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme::AMBER))
                        .child("BITPIO SM0"),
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
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .w_full()
                        .child(render_vim_wrapped_editor(tiny_c_editor, EditorTab::TinyC, cx)),
                ),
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
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .w_full()
                        .child(render_vim_wrapped_editor(
                            verilog_editor,
                            EditorTab::Verilog,
                            cx,
                        )),
                ),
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

/// Slim single-line bottom Vim status / command bar + on-demand expandable diagnostics tray.
fn render_bottom_status_bar(
    app: &BitLevelApp,
    effective_tab: EditorTab,
    ui: &CodeEditorUiState,
    mono: &SharedString,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let diags = &app.controller.diagnostics;
    let errors = diags.iter().filter(|d| d.severity == Severity::Error).count();
    let warnings = diags
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .count();

    let ed_entity = app.editor_for_tab(effective_tab);
    let pos = ed_entity.read(cx).cursor_position();
    let ln = pos.line + 1;
    let col = pos.character + 1;

    let in_vim_cmd = app.vim_enabled && app.vim_state.mode == VimMode::Command;
    let top_border = if in_vim_cmd {
        theme::ACCENT_AMBER
    } else if errors > 0 {
        theme::DANGER
    } else if warnings > 0 {
        theme::WARNING
    } else {
        theme::BORDER_SUBTLE
    };

    // Left: Vim command-line OR mode badge + cursor coordinates
    let left_status = if in_vim_cmd {
        div()
            .h_flex()
            .items_center()
            .gap_1()
            .font_family(mono.clone())
            .text_xs()
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(theme::ACCENT_AMBER))
                    .child(format!(":{}█", app.vim_state.command_buf)),
            )
            .child(
                div()
                    .text_size(px(theme::T11))
                    .text_color(rgb(theme::INK_3))
                    .child("(:w compile · :q close · :wq both)"),
            )
    } else {
        let mode_badge = if app.vim_enabled {
            let (lbl, col_hex) = match app.vim_state.mode {
                VimMode::Normal => ("NORMAL", theme::AMBER),
                VimMode::Insert => ("INSERT", theme::SIG_ONE),
                VimMode::Visual { .. } => ("VISUAL", theme::MEDAL_GOLD),
                VimMode::Command => ("COMMAND", theme::AMBER),
            };
            Some(
                div()
                    .px(px(5.0))
                    .py(px(1.0))
                    .rounded(px(2.0))
                    .bg(theme::rgba_hex(col_hex, 0.18))
                    .border_1()
                    .border_color(rgb(col_hex))
                    .text_size(px(theme::T11))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(col_hex))
                    .child(lbl),
            )
        } else {
            None
        };

        let pending_badge = app.vim_state.pending_key.map(|k| {
            div()
                .text_color(rgb(theme::AMBER))
                .font_weight(FontWeight::BOLD)
                .child(format!("{k}…"))
        });

        let msg = app.vim_state.status_message.as_ref().map(|m| {
            div()
                .text_color(rgb(theme::INK_2))
                .child(m.clone())
        });

        div()
            .h_flex()
            .items_center()
            .gap_2()
            .font_family(mono.clone())
            .text_size(px(theme::T11))
            .children(mode_badge)
            .child(
                div()
                    .text_color(rgb(theme::INK_3))
                    .child(format!("Ln {ln}, Col {col}")),
            )
            .children(pending_badge)
            .children(msg)
    };

    // Right: compact single-line diagnostic summary (expands ONLY when errors/warnings exist)
    let right_diag: AnyElement = if diags.is_empty() {
        let extra = match effective_tab {
            EditorTab::Verilog => format!("{} cells", app.controller.cell_metrics.standard_cells),
            EditorTab::Bl16Asm => format!(
                "{}w",
                app.controller
                    .assembled_bl16
                    .as_ref()
                    .map(|p| p.words.len())
                    .unwrap_or(0)
            ),
            EditorTab::TinyC => format!(
                "{}w",
                app.controller
                    .compiled_tiny_c
                    .as_ref()
                    .map(|c| c.program.words.len())
                    .unwrap_or(0)
            ),
            EditorTab::BitPioAsm => format!(
                "{}/{MAX_BITPIO_INSTRUCTIONS}",
                app.controller
                    .assembled_pio
                    .as_ref()
                    .map(|a| a.program.instructions.len())
                    .unwrap_or(0)
            ),
            _ => String::new(),
        };

        div()
            .h_flex()
            .items_center()
            .gap_2()
            .font_family(mono.clone())
            .text_size(px(theme::T11))
            .when(!extra.is_empty(), |el| {
                el.child(div().text_color(rgb(theme::INK_3)).child(extra))
            })
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_1()
                    .text_color(rgb(theme::SIG_ONE))
                    .child(
                        div()
                            .w(px(6.0))
                            .h(px(10.0))
                            .rounded(px(1.0))
                            .bg(rgb(theme::SIG_ONE)),
                    )
                    .child("0 errors"),
            )
            .into_any_element()
    } else {
        let summary_col = if errors > 0 {
            theme::SIG_X
        } else {
            theme::AMBER
        };
        let summary_text = if errors > 0 && warnings > 0 {
            format!("✕ {errors} err · ▲ {warnings} warn")
        } else if errors > 0 {
            format!("✕ {errors} error{}", if errors == 1 { "" } else { "s" })
        } else {
            format!("▲ {warnings} warn{}", if warnings == 1 { "" } else { "s" })
        };

        div()
            .id("ce-diag-tray-toggle")
            .h_flex()
            .items_center()
            .gap_1()
            .px_2()
            .py(px(1.0))
            .rounded(px(2.0))
            .cursor(CursorStyle::Arrow)
            .bg(theme::rgba_hex(summary_col, 0.14))
            .border_1()
            .border_color(rgb(summary_col))
            .font_family(mono.clone())
            .text_size(px(theme::T11))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(summary_col))
            .hover(move |s| s.bg(theme::rgba_hex(summary_col, 0.22)))
            .on_click(cx.listener(|_app, _, _, cx| {
                mutate_ui_state(|s| s.diagnostics_expanded = !s.diagnostics_expanded);
                cx.notify();
            }))
            .child(format!(
                "{summary_text} {}",
                if ui.diagnostics_expanded { "▾" } else { "▸" }
            ))
            .into_any_element()
    };

    let bar = div()
        .h_flex()
        .items_center()
        .justify_between()
        .h(px(26.0))
        .px_2p5()
        .gap_2()
        .bg(rgb(theme::STEEL_800))
        .border_t_1()
        .border_color(rgb(top_border))
        .child(left_status)
        .child(right_diag);

    let mut container = div().v_flex().w_full().child(bar);

    if !diags.is_empty() && ui.diagnostics_expanded {
        let rows: Vec<Div> = diags
            .iter()
            .map(|d| render_diagnostic_row(d, mono))
            .collect();
        container = container.child(
            div()
                .id("ce-diag-scroll")
                .v_flex()
                .max_h(px(124.0))
                .overflow_y_scroll()
                .bg(rgb(theme::STEEL_900))
                .border_t_1()
                .border_color(rgb(theme::STEEL_500))
                .p_2()
                .gap(px(4.0))
                .children(rows),
        );
    }

    container
}

fn render_diagnostic_row(diag: &Diagnostic, mono: &SharedString) -> Div {
    let sev_col = theme::severity_color(diag.severity);
    let (sev_icon, sev_label) = match diag.severity {
        Severity::Error => ("✕", "ERR"),
        Severity::Warning => ("▲", "WARN"),
        Severity::Info => ("ℹ", "INFO"),
        Severity::Hint => ("◆", "HINT"),
    };
    let loc_label = diag
        .span
        .map(|s| format!("L{}:C{}", s.line, s.col))
        .unwrap_or_else(|| "global".into());

    div()
        .v_flex()
        .gap(px(2.0))
        .px_2()
        .py(px(4.0))
        .rounded(px(2.0))
        .bg(rgb(theme::STEEL_950))
        .border_1()
        .border_color(rgb(theme::STEEL_500))
        .child(
            div()
                .h_flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w_12()
                        .flex_shrink_0()
                        .font_family(mono.clone())
                        .text_xs()
                        .font_weight(FontWeight::BOLD)
                        .text_color(sev_col)
                        .child(format!("{sev_icon} {sev_label}")),
                )
                .child(
                    div()
                        .w(px(56.0))
                        .flex_shrink_0()
                        .text_right()
                        .font_family(mono.clone())
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(loc_label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_PRIMARY))
                        .child(diag.message.clone()),
                ),
        )
        .when_some(diag.hint.as_ref(), |row, hint| {
            row.child(
                div()
                    .h_flex()
                    .items_start()
                    .gap_1()
                    .pl_3()
                    .text_xs()
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::ACCENT_AMBER))
                            .child("Hint:"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child(hint.clone()),
                    ),
            )
        })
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
}
