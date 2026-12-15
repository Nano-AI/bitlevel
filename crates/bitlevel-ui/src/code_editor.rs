//! Embedded GPUI Code Editor (`Verilog RTL`, `BL-16 ASM`, `BitPIO ASM`, `Tiny-C`, and live
//! 3-Pane Transparent Compiler Split View `Tiny-C -> IR -> BL-16 ASM`) with external Zed / VS Code
//! live-sync controls and collapsible bottom live diagnostics tray.
//!
//! Styled per GPUI Kit Design Guides: seamless dark-mode `Editor` integration (zero double-border
//! noise), segmented language switcher, restrained primary emphasis budget, theme monospace font
//! with tabular column alignment, and native desktop pointer/state conventions.
//!
//! Phase 3B UI module contract: keep `pub fn render(app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>) -> AnyElement`.

use crate::app::BitLevelApp;
use crate::controller::EditorTab;
use crate::theme;
use bitlevel_asm::{bitpio_firmware, MAX_BITPIO_INSTRUCTIONS};
use bitlevel_core::{Diagnostic, ProtocolKind, Severity};
use gpui_kit::component::input::Editor;
use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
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
}

impl Default for CodeEditorUiState {
    fn default() -> Self {
        Self {
            tiny_c_split_enabled: true,
            diagnostics_expanded: true,
            show_verilog_mirror: false,
        }
    }
}

thread_local! {
    static EDITOR_UI_STATE: RefCell<CodeEditorUiState> = RefCell::new(CodeEditorUiState::default());
}

fn read_ui_state() -> CodeEditorUiState {
    EDITOR_UI_STATE.with(|s| s.borrow().clone())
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
        label: "SPI M0",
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
        label: "Manchester",
        protocol: ProtocolKind::Mystery,
        source: bitpio_firmware::MYSTERY_MANCHESTER,
        sample_tx: &[0x5A, 0xA5],
    },
];

/// Render the embedded syntax-highlighted code editor workspace for the active [`EditorTab`].
pub fn render(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let ui = read_ui_state();
    let mono = cx.theme().mono_font_family.clone();
    let active_tab = app.controller.active_tab;
    let effective_tab = match active_tab {
        EditorTab::Schematic => EditorTab::Verilog,
        EditorTab::TinyCIr => EditorTab::TinyC,
        other => other,
    };

    let top_bar = render_action_bar(app, effective_tab, &ui, &mono, cx);
    let context_subbar = render_context_subbar(app, effective_tab, cx);
    let main_body = render_editor_body(app, effective_tab, &ui, &mono);
    let diagnostics_tray = render_diagnostics_tray(app, &ui, &mono, cx);

    div()
        .v_flex()
        .size_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .bg(rgb(theme::BG_CANVAS))
        .child(top_bar)
        .children(context_subbar)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .w_full()
                .child(main_body),
        )
        .child(diagnostics_tray)
        .into_any_element()
}

fn render_action_bar(
    app: &BitLevelApp,
    effective_tab: EditorTab,
    ui: &CodeEditorUiState,
    mono: &SharedString,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let ext_name = app.external_editor.detected_editor().display_name();
    let watching_file = app
        .external_editor
        .active_file_path()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .map(str::to_string);
    let is_watching = app.external_editor.is_watching() && watching_file.is_some();

    let lang_tabs: [(EditorTab, &'static str, &'static str); 4] = [
        (EditorTab::Verilog, "Verilog RTL (.v)", "ce-tab-verilog"),
        (EditorTab::Bl16Asm, "BL-16 ASM (.asm)", "ce-tab-asm"),
        (EditorTab::BitPioAsm, "BitPIO (.pio)", "ce-tab-pio"),
        (EditorTab::TinyC, "Tiny-C (.c)", "ce-tab-tinyc"),
    ];

    // Unified segmented control: shared outer silhouette + concentric inner active fill.
    let segmented_tabs = div()
        .h_flex()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded_md()
        .bg(rgb(theme::BG_VOID))
        .border_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .children(lang_tabs.into_iter().map(|(tab, label, id)| {
            let is_active = tab == effective_tab;
            let (bg, fg) = if is_active {
                (rgb(theme::BG_ACTIVE), rgb(theme::TEXT_PRIMARY))
            } else {
                (rgba(0x00000000), rgb(theme::TEXT_SECONDARY))
            };

            div()
                .id(id)
                .h_flex()
                .items_center()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px_2()
                .py(px(3.0))
                .rounded_sm()
                .bg(bg)
                .text_xs()
                .font_weight(if is_active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(fg)
                .hover(move |s| {
                    if is_active {
                        s
                    } else {
                        s.bg(rgb(theme::BG_HOVER))
                            .text_color(rgb(theme::TEXT_PRIMARY))
                    }
                })
                .active(|s| s.bg(rgb(theme::BG_ACTIVE)))
                .on_click(cx.listener(move |app, _, _window, cx| {
                    app.pull_active_editor_into_controller(cx);
                    app.controller.active_tab = tab;
                    app.controller.sync_and_simulate();
                    cx.notify();
                }))
                .child(label)
        }));

    // Single primary CTA (`Compile & Sim`); secondary commands remain restrained and scannable.
    let actions_row = div()
        .h_flex()
        .items_center()
        .gap_2()
        .child(
            theme::action_btn("ce-compile-sim", "Compile & Sim", Some(theme::SUCCESS)).on_click(
                cx.listener(|app, _, _window, cx| {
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
                        app.set_status(
                            format!(
                                "Compiled {} ({warn_count} warning{}). Simulator updated.",
                                app.controller.active_tab.label(),
                                if warn_count == 1 { "" } else { "s" }
                            ),
                            false,
                            cx,
                        );
                    } else {
                        app.set_status(
                            format!(
                                "Compilation failed with {err_count} error{}. Review diagnostics below.",
                                if err_count == 1 { "" } else { "s" }
                            ),
                            true,
                            cx,
                        );
                    }
                }),
            ),
        )
        .child(
            div()
                .h_flex()
                .items_center()
                .gap_1()
                .child(
                    theme::action_btn("ce-load-starter", "Load starter", None).on_click(
                        cx.listener(|app, _, window, cx| {
                            app.controller.load_starter_for_level();
                            app.controller.sync_and_simulate();
                            app.sync_editors_from_controller(window, cx);
                            app.set_status("Restored starter code and reset simulator.", false, cx);
                        }),
                    ),
                )
                .child(
                    theme::action_btn("ce-load-ref", "Load reference", None).on_click(cx.listener(
                        |app, _, window, cx| {
                            app.controller.load_reference_solution();
                            app.sync_editors_from_controller(window, cx);
                            app.set_status("Loaded worked reference implementation.", false, cx);
                        },
                    )),
                )
                .when(effective_tab == EditorTab::TinyC, |row| {
                    let split_label = if ui.tiny_c_split_enabled {
                        "3-pane IR/ASM: On"
                    } else {
                        "3-pane IR/ASM: Off"
                    };
                    row.child(toggle_pill(
                        "ce-toggle-tinyc-split",
                        split_label,
                        ui.tiny_c_split_enabled,
                        cx.listener(|_app, _, _, cx| {
                            mutate_ui_state(|s| s.tiny_c_split_enabled = !s.tiny_c_split_enabled);
                            cx.notify();
                        }),
                    ))
                }),
        );

    let external_sync_group = div()
        .h_flex()
        .items_center()
        .gap_2()
        .when_some(
            if is_watching { watching_file } else { None },
            |row, fname| {
                row.child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_1()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px_2()
                        .py(px(3.0))
                        .rounded_sm()
                        .bg(rgb(theme::BG_SURFACE))
                        .border_1()
                        .border_color(rgb(theme::BORDER_DEFAULT))
                        .font_family(mono.clone())
                        .text_xs()
                        .text_color(rgb(theme::SUCCESS))
                        .child(div().size(px(6.0)).rounded_full().bg(rgb(theme::SUCCESS)))
                        .child(format!("Watching live/{fname}")),
                )
            },
        )
        .child(
            theme::action_btn("ce-open-external", format!("Open in {ext_name}"), None).on_click(
                cx.listener(|app, _, _, cx| {
                    app.open_active_in_external_editor(cx);
                }),
            ),
        );

    div()
        .v_flex()
        .w_full()
        .bg(rgb(theme::BG_TOOLBAR))
        .border_b_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .child(
            div()
                .h_flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .px_3()
                .py(px(6.0))
                .child(segmented_tabs)
                .child(external_sync_group),
        )
        .child(
            div()
                .h_flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .px_3()
                .py(px(5.0))
                .bg(rgb(theme::BG_SURFACE))
                .border_t_1()
                .border_color(rgb(theme::BORDER_SUBTLE))
                .child(actions_row)
                .children(render_header_metrics_strip(app, effective_tab, ui, mono, cx)),
        )
}

/// Restrained toggle pill with persistent selected surface (no competing neon fill).
fn toggle_pill(
    id: &'static str,
    label: &'static str,
    active: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (bg, border, fg) = if active {
        (
            rgb(theme::BG_ACTIVE),
            rgb(theme::ACCENT_PRIMARY),
            rgb(theme::TEXT_PRIMARY),
        )
    } else {
        (
            rgb(theme::BG_ELEVATED),
            rgb(theme::BORDER_DEFAULT),
            rgb(theme::TEXT_SECONDARY),
        )
    };

    div()
        .id(id)
        .h_flex()
        .items_center()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px_2()
        .py(px(4.0))
        .rounded_sm()
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .hover(|s| s.bg(rgb(theme::BG_HOVER)))
        .active(|s| s.bg(rgb(theme::BG_ACTIVE)))
        .on_click(on_click)
        .child(label)
}

/// Render restrained contextual telemetry pills beside editor actions (Verilog synthesis metrics,
/// BitPIO 32-word IRAM budget, or Tiny-C lowering counts).
fn render_header_metrics_strip(
    app: &BitLevelApp,
    effective_tab: EditorTab,
    ui: &CodeEditorUiState,
    mono: &SharedString,
    cx: &mut Context<BitLevelApp>,
) -> Option<Div> {
    match effective_tab {
        EditorTab::Verilog => {
            let m = &app.controller.cell_metrics;
            let short_hash = app
                .controller
                .netlist_hash
                .map(|h| short_hex_hash(&h.to_hex()))
                .unwrap_or_else(|| "uncompiled".into());
            let cells_color = if m.fits_budget() {
                theme::TEXT_PRIMARY
            } else {
                theme::DANGER
            };

            Some(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(metric_chip(
                        "Cells",
                        format!("{}", m.standard_cells),
                        cells_color,
                        mono,
                    ))
                    .child(metric_chip(
                        "FFs",
                        format!("{}", m.flip_flops),
                        theme::TEXT_PRIMARY,
                        mono,
                    ))
                    .child(metric_chip(
                        "Hash",
                        short_hash,
                        theme::ACCENT_PRIMARY,
                        mono,
                    ))
                    .child(toggle_pill(
                        "ce-verilog-mirror-toggle",
                        if ui.show_verilog_mirror {
                            "Mirror: On"
                        } else {
                            "Schematic mirror"
                        },
                        ui.show_verilog_mirror,
                        cx.listener(|_app, _, _, cx| {
                            mutate_ui_state(|s| s.show_verilog_mirror = !s.show_verilog_mirror);
                            cx.notify();
                        }),
                    )),
            )
        }
        EditorTab::BitPioAsm => {
            let words = app
                .controller
                .assembled_pio
                .as_ref()
                .map(|a| a.program.instructions.len())
                .unwrap_or(0);
            let words_color = if words <= MAX_BITPIO_INSTRUCTIONS {
                theme::SUCCESS
            } else {
                theme::DANGER
            };
            Some(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(metric_chip(
                        "IRAM",
                        format!("{words}/{MAX_BITPIO_INSTRUCTIONS}"),
                        words_color,
                        mono,
                    ))
                    .child(metric_chip(
                        "Protocol",
                        format!("{:?}", app.controller.active_protocol_hint),
                        theme::ACCENT_PRIMARY,
                        mono,
                    )),
            )
        }
        EditorTab::Bl16Asm => {
            let words = app
                .controller
                .assembled_bl16
                .as_ref()
                .map(|p| p.words.len())
                .unwrap_or(0);
            let syms = app
                .controller
                .assembled_bl16
                .as_ref()
                .map(|p| p.symbols.len())
                .unwrap_or(0);
            Some(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(metric_chip(
                        "Words",
                        format!("{words}"),
                        theme::TEXT_PRIMARY,
                        mono,
                    ))
                    .child(metric_chip(
                        "Labels",
                        format!("{syms}"),
                        theme::TEXT_SECONDARY,
                        mono,
                    )),
            )
        }
        EditorTab::TinyC => {
            let (ir_lines, asm_words) = app
                .controller
                .compiled_tiny_c
                .as_ref()
                .map(|c| (c.ir_listing.lines().count(), c.program.words.len()))
                .unwrap_or((0, 0));
            Some(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(metric_chip(
                        "IR ops",
                        format!("{ir_lines}"),
                        theme::TEXT_PRIMARY,
                        mono,
                    ))
                    .child(metric_chip(
                        "BL-16 words",
                        format!("{asm_words}"),
                        theme::ACCENT_PRIMARY,
                        mono,
                    )),
            )
        }
        _ => None,
    }
}

fn metric_chip(label: &'static str, value: String, value_hex: u32, mono: &SharedString) -> Div {
    div()
        .h_flex()
        .items_center()
        .gap_1()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px_2()
        .py(px(3.0))
        .rounded_sm()
        .bg(rgb(theme::BG_PANEL))
        .border_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .font_family(mono.clone())
        .text_xs()
        .child(div().text_color(rgb(theme::TEXT_MUTED)).child(label))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(value_hex))
                .child(value),
        )
}

/// Optional sub-bar for BitPIO protocol firmware preset pills (swap protocols on fixed ASIC netlist).
fn render_context_subbar(
    app: &BitLevelApp,
    effective_tab: EditorTab,
    cx: &mut Context<BitLevelApp>,
) -> Option<Div> {
    if effective_tab != EditorTab::BitPioAsm {
        return None;
    }

    let current_protocol = app.controller.active_protocol_hint;

    Some(
        div()
            .h_flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_3()
            .py(px(5.0))
            .bg(rgb(theme::BG_PANEL))
            .border_b_1()
            .border_color(rgb(theme::BORDER_SUBTLE))
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("Firmware presets (fixed ASIC netlist):"),
            )
            .children(PIO_PRESETS.iter().copied().map(|preset| {
                let is_active = current_protocol == preset.protocol
                    && app.controller.pio_source.trim() == preset.source.trim();
                toggle_pill(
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
                        app.set_status(
                            format!(
                                "Loaded BitPIO {} firmware on fixed ASIC netlist (128 cycles simulated).",
                                preset.label
                            ),
                            false,
                            cx,
                        );
                    }),
                )
            })),
    )
}

fn render_editor_body(
    app: &BitLevelApp,
    effective_tab: EditorTab,
    ui: &CodeEditorUiState,
    mono: &SharedString,
) -> AnyElement {
    let editor_entity = app.editor_for_tab(effective_tab);

    if effective_tab == EditorTab::TinyC && ui.tiny_c_split_enabled {
        return render_tiny_c_three_pane_split(app, &editor_entity, mono).into_any_element();
    }

    if effective_tab == EditorTab::Verilog && ui.show_verilog_mirror {
        return render_verilog_with_mirror(app, &editor_entity, mono).into_any_element();
    }

    // Seamless dark-mode Editor: `appearance(false).bordered(false)` removes the outer
    // input box chrome so syntax-highlighted code sits directly on BitLevel's obsidian canvas.
    div()
        .size_full()
        .min_w_0()
        .min_h_0()
        .bg(rgb(theme::BG_CANVAS))
        .child(
            Editor::new(&editor_entity)
                .h_full()
                .appearance(false)
                .bordered(false)
                .px_2()
                .py_1(),
        )
        .into_any_element()
}

/// 3-Pane Transparent Compiler Split View:
/// - Left (50%): Editable Tiny-C GPUI `Editor`
/// - Middle (25%): Read-only Three-Address IR (`compiled_tiny_c.ir_listing`) with numbered lines
/// - Right (25%): Read-only Generated BL-16 ASM (`compiled_tiny_c.asm_listing`) with PC addresses
fn render_tiny_c_three_pane_split(
    app: &BitLevelApp,
    tiny_c_editor: &Entity<gpui_kit::component::input::EditorState>,
    mono: &SharedString,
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
        .bg(rgb(theme::BG_SURFACE))
        .border_l_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .child(pane_mini_header(
            "Three-address IR",
            format!("{} lines", ir_lines.len()),
            theme::ACCENT_PRIMARY,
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
                            .p_2()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child("Compile Tiny-C to inspect lowered Three-Address IR."),
                    )
                })
                .children(ir_lines.into_iter().enumerate().map(|(idx, line)| {
                    let trimmed = line.trim();
                    let line_color = if trimmed.starts_with("func ") || trimmed.ends_with(':') {
                        rgb(theme::ACCENT_PRIMARY)
                    } else if trimmed.starts_with(';') || trimmed.starts_with("//") {
                        rgb(theme::TEXT_MUTED)
                    } else if trimmed.starts_with("ret")
                        || trimmed.starts_with("br")
                        || trimmed.starts_with("jmp")
                        || trimmed.starts_with("call")
                    {
                        rgb(theme::WARNING)
                    } else {
                        rgb(theme::TEXT_PRIMARY)
                    };

                    div()
                        .h_flex()
                        .items_start()
                        .gap_2()
                        .px_1()
                        .py(px(1.0))
                        .rounded_sm()
                        .hover(|s| s.bg(rgb(theme::BG_HOVER)))
                        .child(
                            div()
                                .w_8()
                                .flex_shrink_0()
                                .text_right()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child(format!("{:>3}", idx + 1)),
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
        .bg(rgb(theme::BG_SURFACE))
        .border_l_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .child(pane_mini_header(
            "BL-16 ASM output",
            compiled
                .map(|c| format!("{} words", c.program.words.len()))
                .unwrap_or_else(|| "0 words".into()),
            theme::ACCENT_SECONDARY,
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
                            .p_2()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child("Generated BL-16 assembly with PC addresses appears here."),
                    )
                })
                .children(asm_rows.into_iter().map(|(pc_opt, line)| {
                    let is_current_pc = pc_opt.is_some() && pc_opt == active_pc;
                    let trimmed = line.trim();
                    let text_col = if is_current_pc {
                        rgb(theme::TEXT_PRIMARY)
                    } else if trimmed.ends_with(':') {
                        rgb(theme::ACCENT_PRIMARY)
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
                        .rounded_sm()
                        .when(is_current_pc, |el| {
                            el.bg(rgb(theme::BG_ACTIVE))
                                .border_1()
                                .border_color(rgb(theme::SUCCESS))
                        })
                        .hover(|s| s.bg(rgb(theme::BG_HOVER)))
                        .child(
                            div()
                                .w_3()
                                .flex_shrink_0()
                                .text_color(rgb(theme::SUCCESS))
                                .child(if is_current_pc { "▶" } else { " " }),
                        )
                        .child(
                            div()
                                .w_10()
                                .flex_shrink_0()
                                .text_color(if is_current_pc {
                                    rgb(theme::SUCCESS)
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
                .bg(rgb(theme::BG_CANVAS))
                .child(pane_mini_header(
                    "Tiny-C source (.c)",
                    "Editable",
                    theme::SUCCESS,
                    mono,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .w_full()
                        .child(
                            Editor::new(tiny_c_editor)
                                .h_full()
                                .appearance(false)
                                .bordered(false)
                                .px_2()
                                .py_1(),
                        ),
                ),
        )
        .child(ir_pane)
        .child(asm_pane)
}

/// Optional side-by-side Schematic -> Verilog read-only mirror alongside the editable Verilog buffer.
fn render_verilog_with_mirror(
    app: &BitLevelApp,
    verilog_editor: &Entity<gpui_kit::component::input::EditorState>,
    mono: &SharedString,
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
                .bg(rgb(theme::BG_CANVAS))
                .child(pane_mini_header(
                    "Verilog RTL (.v)",
                    "Editable",
                    theme::ACCENT_PRIMARY,
                    mono,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .w_full()
                        .child(
                            Editor::new(verilog_editor)
                                .h_full()
                                .appearance(false)
                                .bordered(false)
                                .px_2()
                                .py_1(),
                        ),
                ),
        )
        .child(
            div()
                .v_flex()
                .w_1_3()
                .min_w_0()
                .h_full()
                .bg(rgb(theme::BG_SURFACE))
                .border_l_1()
                .border_color(rgb(theme::BORDER_SUBTLE))
                .child(pane_mini_header(
                    "Schematic -> Verilog mirror",
                    format!("{} lines", mirror_lines.len()),
                    theme::ACCENT_SECONDARY,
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
                                .gap_2()
                                .child(
                                    div()
                                        .w_8()
                                        .flex_shrink_0()
                                        .text_right()
                                        .text_color(rgb(theme::TEXT_MUTED))
                                        .child(format!("{:>3}", i + 1)),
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
        .gap_2()
        .px_2()
        .py(px(5.0))
        .bg(rgb(theme::BG_TOOLBAR))
        .border_b_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .child(
            div()
                .h_flex()
                .items_center()
                .gap(px(6.0))
                .min_w_0()
                .child(
                    div()
                        .size(px(6.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(rgb(accent)),
                )
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(title),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .font_family(mono.clone())
                .text_xs()
                .text_color(rgb(theme::TEXT_MUTED))
                .child(right.into()),
        )
}

/// Bottom collapsible Live Diagnostics Tray showing severity icon, code, Line:Col, message, and Hint.
fn render_diagnostics_tray(
    app: &BitLevelApp,
    ui: &CodeEditorUiState,
    mono: &SharedString,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let diags = &app.controller.diagnostics;
    if diags.is_empty() {
        return div()
            .h_flex()
            .items_center()
            .justify_between()
            .px_3()
            .py(px(5.0))
            .bg(rgb(theme::BG_TOOLBAR))
            .border_t_1()
            .border_color(rgb(theme::BORDER_SUBTLE))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme::SUCCESS))
                    .child(div().size(px(6.0)).rounded_full().bg(rgb(theme::SUCCESS)))
                    .child("✓ 0 diagnostics — ready to simulate"),
            )
            .child(
                div()
                    .font_family(mono.clone())
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child(format!("Level {}", app.controller.active_level_id)),
            );
    }

    let errors = diags.iter().filter(|d| d.severity == Severity::Error).count();
    let warnings = diags
        .iter()
        .filter(|d| d.severity == Severity::Warning)
        .count();
    let infos = diags.len().saturating_sub(errors + warnings);

    let header = div()
        .id("ce-diag-tray-toggle")
        .h_flex()
        .items_center()
        .justify_between()
        .px_3()
        .py(px(5.0))
        .bg(rgb(theme::BG_TOOLBAR))
        .border_t_1()
        .border_color(rgb(if errors > 0 {
            theme::DANGER
        } else {
            theme::WARNING
        }))
        .hover(|s| s.bg(rgb(theme::BG_HOVER)))
        .active(|s| s.bg(rgb(theme::BG_ACTIVE)))
        .on_click(cx.listener(|_app, _, _, cx| {
            mutate_ui_state(|s| s.diagnostics_expanded = !s.diagnostics_expanded);
            cx.notify();
        }))
        .child(
            div()
                .h_flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_PRIMARY))
                        .child(format!(
                            "{} Diagnostics ({})",
                            if ui.diagnostics_expanded { "▾" } else { "▸" },
                            diags.len()
                        )),
                )
                .when(errors > 0, |row| {
                    row.child(theme::badge(
                        format!("✕ {errors} error{}", if errors == 1 { "" } else { "s" }),
                        rgb(theme::DANGER),
                    ))
                })
                .when(warnings > 0, |row| {
                    row.child(theme::badge(
                        format!("▲ {warnings} warning{}", if warnings == 1 { "" } else { "s" }),
                        rgb(theme::WARNING),
                    ))
                })
                .when(infos > 0, |row| {
                    row.child(theme::badge(format!("ℹ {infos} info"), rgb(theme::INFO)))
                }),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::TEXT_MUTED))
                .child(if ui.diagnostics_expanded {
                    "Collapse"
                } else {
                    "Expand"
                }),
        );

    let mut container = div().v_flex().w_full().child(header);

    if ui.diagnostics_expanded {
        let rows: Vec<Div> = diags
            .iter()
            .map(|d| render_diagnostic_row(d, mono))
            .collect();
        container = container.child(
            div()
                .id("ce-diag-scroll")
                .v_flex()
                .max_h(px(148.0))
                .overflow_y_scroll()
                .bg(rgb(theme::BG_PANEL))
                .border_t_1()
                .border_color(rgb(theme::BORDER_SUBTLE))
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
        .gap(px(3.0))
        .px_2()
        .py(px(5.0))
        .rounded_sm()
        .bg(rgb(theme::BG_SURFACE))
        .border_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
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
                        .flex_shrink_0()
                        .font_family(mono.clone())
                        .child(theme::badge(diag.code.clone(), sev_col)),
                )
                .child(
                    div()
                        .w_16()
                        .flex_shrink_0()
                        .text_right()
                        .px_1()
                        .py(px(1.0))
                        .rounded_sm()
                        .bg(rgb(theme::BG_ELEVATED))
                        .font_family(mono.clone())
                        .text_xs()
                        .text_color(rgb(theme::TEXT_SECONDARY))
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
                    .pl_4()
                    .text_xs()
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::ACCENT_PRIMARY))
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
