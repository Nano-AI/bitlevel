//! Unified right-docked Hardware State Inspector with 3 precision modes:
//! 1. **BL-16 CPU**: `r0..r7` (hex + signed dec, changed-register `Δ` glow), `PC`, `Cycle`,
//!    Single-Cycle / 3-Stage Pipelined toggle, `Z/C/N/V` LED flags, `IF/EX/WB` pipeline telemetry,
//!    Step / Run +16 / Run to Halt / Reset controls, live disassembly window, and 16-byte-per-row
//!    RAM + MMIO (`0xFF00..`) hex inspector.
//! 2. **BitPIO SM**: `PC`, `X`, `Y`, `OSR` (with shift bit-count bar), `ISR`, `Delay`,
//!    4-slot visual `TX FIFO` & `RX FIFO`, Tiny Tapeout pin monitor (`ui_in`, `uo_out`, `uio_oe`)
//!    with glowing LED dots + 4-state labels, quick TX push (`Push "AB"` / `Push 0x55`), and
//!    Step / Run +64 / Reset.
//! 3. **Netlist & Metrics**: Synthesized ports with live signal values, cell breakdown (NAND2-eq,
//!    FFs, SRAM, critical-path depth & ps delay), STA/CDC status badges, and deterministic `NetlistHash`.
//!
//! Styled per GPUI Kit Design Guides: segmented mode tabs, theme monospace font, tabular column
//! spines, restrained emphasis budget, shape+color state indicators, and clean region scrolling.
//!
//! Phase 3B UI module contract: keep `pub fn render(app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>) -> AnyElement`.

use crate::app::BitLevelApp;
use crate::controller::EditorTab;
use crate::materials::{self, Elevation};
use crate::theme;
use bitlevel_asm::{
    bitpio_firmware, disassemble_bl16_word, format_bitpio_instruction, format_bl16_instruction,
};
use bitlevel_core::{Bl16Instruction, CellKind, LogicBit, PortDir, ProtocolKind};
use bitlevel_sim::{analyze_timing, BitPioMachine, Bl16Cpu, CpuMode, PioPinBus, TimingConfig};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::RefCell;
use std::collections::BTreeMap;

/// Active inspector view mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InspectorTab {
    Bl16Cpu,
    BitPioSm,
    NetlistMetrics,
}

/// Active memory view inside the BL-16 CPU inspector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MemoryViewMode {
    Ram,
    Stack,
    Mmio,
}

#[derive(Debug, Clone)]
struct InspectorUiState {
    pinned_tab: Option<InspectorTab>,
    last_editor_tab: Option<EditorTab>,
    mem_mode: MemoryViewMode,
    ram_base_addr: u16,
    last_cpu_cycle: u64,
    last_cpu_regs: [u16; 8],
    changed_regs_mask: u8,
}

impl Default for InspectorUiState {
    fn default() -> Self {
        Self {
            pinned_tab: None,
            last_editor_tab: None,
            mem_mode: MemoryViewMode::Ram,
            ram_base_addr: 0x0000,
            last_cpu_cycle: 0,
            last_cpu_regs: [0; 8],
            changed_regs_mask: 0,
        }
    }
}

thread_local! {
    static INSPECTOR_STATE: RefCell<InspectorUiState> = RefCell::new(InspectorUiState::default());
}

fn default_tab_for_editor(editor_tab: EditorTab) -> InspectorTab {
    match editor_tab {
        EditorTab::Bl16Asm | EditorTab::TinyC | EditorTab::TinyCIr => InspectorTab::Bl16Cpu,
        EditorTab::BitPioAsm => InspectorTab::BitPioSm,
        EditorTab::Schematic | EditorTab::Verilog => InspectorTab::NetlistMetrics,
    }
}

fn sync_and_read_inspector_state(
    editor_tab: EditorTab,
    cpu: Option<&Bl16Cpu>,
) -> (InspectorTab, InspectorUiState) {
    INSPECTOR_STATE.with(|cell| {
        let mut st = cell.borrow_mut();

        if st.last_editor_tab != Some(editor_tab) {
            st.last_editor_tab = Some(editor_tab);
            st.pinned_tab = None;
        }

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

        let active = st
            .pinned_tab
            .unwrap_or_else(|| default_tab_for_editor(editor_tab));
        (active, st.clone())
    })
}

fn mutate_inspector_state(f: impl FnOnce(&mut InspectorUiState)) {
    INSPECTOR_STATE.with(|cell| f(&mut cell.borrow_mut()));
}

/// Render the pop-out Hardware State Inspector drawer (`BL-16 CPU` | `BitPIO SM` | `Netlist & Timing`).
pub fn render(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let mono: SharedString = theme::FONT_MONO.into();
    let (active_tab, ui) =
        sync_and_read_inspector_state(app.controller.active_tab, app.controller.bl16_cpu.as_ref());

    let close_btn = theme::icon_toggle_btn("insp-close-btn", "×", false)
        .size(px(24.0))
        .min_w(px(24.0))
        .on_click(cx.listener(|app, _, _, cx| {
            app.active_popout = None;
            app.show_inspector_dock = false;
            cx.notify();
        }));

    let header = div()
        .h_flex()
        .items_center()
        .justify_between()
        .h(px(36.0))
        .px_3()
        .bg(linear_gradient(
            180.0,
            linear_color_stop(rgb(theme::STEEL_700), 0.0),
            linear_color_stop(rgb(theme::STEEL_800), 1.0),
        ))
        .border_b_1()
        .border_color(rgb(theme::STEEL_500))
        .child(
            div()
                .h_flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(4.0))
                        .h(px(14.0))
                        .rounded(px(1.0))
                        .bg(rgb(theme::AMBER)),
                )
                .child(
                    div()
                        .font_family(theme::FONT_DISPLAY)
                        .text_size(px(theme::T15))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme::INK))
                        .child("HARDWARE INSPECTOR"),
                ),
        )
        .child(
            div()
                .h_flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .font_family(mono.clone())
                        .text_size(px(theme::T11))
                        .text_color(rgb(theme::INK_3))
                        .child(format!("LVL {}", app.controller.active_level_id)),
                )
                .child(close_btn),
        );

    let mode_tabs = render_mode_tabs(active_tab, cx);

    let body: Div = match active_tab {
        InspectorTab::Bl16Cpu => render_bl16_cpu_view(app, &ui, &mono, cx),
        InspectorTab::BitPioSm => render_bitpio_sm_view(app, &mono, cx),
        InspectorTab::NetlistMetrics => render_netlist_metrics_view(app, &mono),
    };

    materials::panel(Elevation::Raised)
        .v_flex()
        .size_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .child(header)
        .child(mode_tabs)
        .child(
            div()
                .id("inspector-body-scroll")
                .v_flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .overflow_y_scroll()
                .bg(rgb(theme::STEEL_900))
                .p_2()
                .gap_2()
                .child(body),
        )
        .into_any_element()
}

/// Unified segmented mode selector (shared outer track + concentric inner active fill).
fn render_mode_tabs(active: InspectorTab, cx: &mut Context<BitLevelApp>) -> Div {
    let tabs = [
        (InspectorTab::Bl16Cpu, "BL-16 CPU", "insp-tab-cpu"),
        (InspectorTab::BitPioSm, "BitPIO SM", "insp-tab-pio"),
        (InspectorTab::NetlistMetrics, "Netlist & Timing", "insp-tab-netlist"),
    ];

    div()
        .px_2()
        .py(px(6.0))
        .bg(rgb(theme::BG_CHROME))
        .border_b_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .child(
            div()
                .h_flex()
                .items_center()
                .gap(px(2.0))
                .p(px(2.0))
                .rounded_md()
                .bg(rgb(theme::BG_VOID))
                .border_1()
                .border_color(rgb(theme::BORDER_SUBTLE))
                .children(tabs.into_iter().map(|(tab, label, id)| {
                    let is_active = tab == active;
                    let (bg, fg) = if is_active {
                        (rgb(theme::BG_ACTIVE), rgb(theme::ACCENT_AMBER))
                    } else {
                        (rgba(0x00000000), rgb(theme::TEXT_SECONDARY))
                    };

                    div()
                        .id(id)
                        .flex_1()
                        .min_w_0()
                        .h_flex()
                        .items_center()
                        .justify_center()
                        .px_1()
                        .py(px(3.0))
                        .rounded_sm()
                        .cursor(CursorStyle::Arrow)
                        .bg(bg)
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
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
                        .on_click(cx.listener(move |_app, _, _, cx| {
                            mutate_inspector_state(|s| s.pinned_tab = Some(tab));
                            cx.notify();
                        }))
                        .child(label)
                })),
        )
}

// ===========================================================================
// Mode 1: BL-16 CPU Inspector
// ===========================================================================

const BL16_REG_LABELS: [&str; 8] = [
    "r0/zero", "r1", "r2", "r3", "r4", "r5", "r6/sp", "r7/ra",
];

fn render_bl16_cpu_view(
    app: &BitLevelApp,
    ui: &InspectorUiState,
    mono: &SharedString,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let Some(cpu) = app.controller.bl16_cpu.as_ref() else {
        return theme::card()
            .p_3()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::TEXT_PRIMARY))
                    .child("BL-16 processor idle"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_SECONDARY))
                    .child("Assemble a BL-16 ASM or Tiny-C program to inspect registers, pipeline stages, disassembly, and RAM/MMIO."),
            )
            .child(
                theme::action_btn(
                    "insp-cpu-compile-init",
                    "Assemble program",
                    Some(theme::ACCENT_PRIMARY),
                )
                .on_click(cx.listener(|app, _, _, cx| {
                    app.pull_active_editor_into_controller(cx);
                    if !matches!(
                        app.controller.active_tab,
                        EditorTab::Bl16Asm | EditorTab::TinyC | EditorTab::TinyCIr
                    ) {
                        app.controller.active_tab = EditorTab::Bl16Asm;
                    }
                    app.controller.compile_code();
                    cx.notify();
                })),
            );
    };

    let mode_is_pipelined = cpu.mode == CpuMode::Pipelined3Stage;
    let status_badge = if cpu.halted {
        theme::badge("■ Halted", rgb(theme::WARNING))
    } else {
        theme::badge("▶ Running", rgb(theme::SUCCESS))
    };

    // 1. Control & Telemetry Strip
    let header_card = theme::card()
        .p_2()
        .gap(px(6.0))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_2()
                        .font_family(mono.clone())
                        .text_xs()
                        .child(
                            div()
                                .text_color(rgb(theme::ACCENT_PRIMARY))
                                .font_weight(FontWeight::BOLD)
                                .child(format!("PC 0x{:04X}", cpu.pc)),
                        )
                        .child(
                            div()
                                .text_color(rgb(theme::TEXT_SECONDARY))
                                .child(format!("Cycle {}", cpu.stats.cycles)),
                        ),
                )
                .child(status_badge),
        )
        .child(
            // Segmented Single-Cycle vs 3-Stage Pipelined selector
            div()
                .h_flex()
                .items_center()
                .gap(px(2.0))
                .p(px(2.0))
                .rounded_md()
                .bg(rgb(theme::BG_SURFACE))
                .border_1()
                .border_color(rgb(theme::BORDER_SUBTLE))
                .child(cpu_mode_segment(
                    "insp-cpu-mode-single",
                    "Single-Cycle",
                    !mode_is_pipelined,
                    CpuMode::SingleCycle,
                    cx,
                ))
                .child(cpu_mode_segment(
                    "insp-cpu-mode-pipe",
                    "3-Stage Pipelined",
                    mode_is_pipelined,
                    CpuMode::Pipelined3Stage,
                    cx,
                )),
        )
        .child(
            // Single emphasized primary action (`Step`); remaining run controls stay calm neutral.
            div()
                .h_flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .child(
                    theme::action_btn("insp-cpu-step", "Step", Some(theme::ACCENT_PRIMARY))
                        .on_click(cx.listener(|app, _, _, cx| {
                            step_bl16_cycles(app, 1);
                            cx.notify();
                        })),
                )
                .child(
                    theme::action_btn("insp-cpu-run16", "Run +16", None).on_click(cx.listener(
                        |app, _, _, cx| {
                            step_bl16_cycles(app, 16);
                            cx.notify();
                        },
                    )),
                )
                .child(
                    theme::action_btn("insp-cpu-halt", "Run to halt", None).on_click(cx.listener(
                        |app, _, _, cx| {
                            step_bl16_cycles(app, 4096);
                            cx.notify();
                        },
                    )),
                )
                .child(
                    theme::action_btn("insp-cpu-reset", "Reset", None).on_click(cx.listener(
                        |app, _, _, cx| {
                            if let Some(cpu) = &mut app.controller.bl16_cpu {
                                cpu.reset();
                            }
                            mutate_inspector_state(|s| {
                                s.changed_regs_mask = 0;
                                s.last_cpu_cycle = 0;
                            });
                            cx.notify();
                        },
                    )),
                ),
        );

    // 2. Register File (r0..r7) + Z/C/N/V Flag LEDs
    let mut reg_rows = div().v_flex().gap(px(4.0));
    for pair in 0..4 {
        let left_idx = pair * 2;
        let right_idx = pair * 2 + 1;
        reg_rows = reg_rows.child(
            div()
                .h_flex()
                .gap(px(4.0))
                .child(render_reg_tile(
                    left_idx,
                    cpu.reg(left_idx as u8),
                    (ui.changed_regs_mask & (1u8 << left_idx)) != 0,
                    mono,
                ))
                .child(render_reg_tile(
                    right_idx,
                    cpu.reg(right_idx as u8),
                    (ui.changed_regs_mask & (1u8 << right_idx)) != 0,
                    mono,
                )),
        );
    }

    let flags_row = div()
        .h_flex()
        .items_center()
        .justify_between()
        .gap_2()
        .pt(px(5.0))
        .border_t_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme::TEXT_MUTED))
                .child("ALU flags"),
        )
        .child(
            div()
                .h_flex()
                .gap_1()
                .child(flag_led("Z", cpu.flags.z, theme::ACCENT_PRIMARY, mono))
                .child(flag_led("C", cpu.flags.c, theme::SUCCESS, mono))
                .child(flag_led("N", cpu.flags.n, theme::WARNING, mono))
                .child(flag_led("V", cpu.flags.v, theme::DANGER, mono)),
        );

    let regs_card = theme::card()
        .p_2()
        .gap(px(6.0))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .child(card_title("Registers (hex / signed)"))
                .when(ui.changed_regs_mask != 0, |el| {
                    el.child(theme::badge("Δ Updated", rgb(theme::WARNING)))
                }),
        )
        .child(reg_rows)
        .child(flags_row);

    // 3. Pipeline Telemetry Card (IF / EX / WB + stalls/forwards/flushes)
    let pipeline_card = render_pipeline_telemetry_card(cpu, mono);

    // 4. Live Disassembly Window centered on PC
    let disasm_card = render_disassembly_card(app, cpu, mono);

    // 5. Compact 16-Byte-Per-Row RAM + MMIO Inspector
    let mem_card = render_memory_card(cpu, ui, mono, cx);

    div()
        .v_flex()
        .gap_2()
        .child(header_card)
        .child(regs_card)
        .child(pipeline_card)
        .child(disasm_card)
        .child(mem_card)
}

fn cpu_mode_segment(
    id: &'static str,
    label: &'static str,
    active: bool,
    target_mode: CpuMode,
    cx: &mut Context<BitLevelApp>,
) -> Stateful<Div> {
    let (bg, fg) = if active {
        (rgb(theme::BG_ACTIVE), rgb(theme::TEXT_PRIMARY))
    } else {
        (rgba(0x00000000), rgb(theme::TEXT_SECONDARY))
    };

    div()
        .id(id)
        .flex_1()
        .h_flex()
        .items_center()
        .justify_center()
        .px_2()
        .py(px(3.0))
        .rounded_sm()
        .bg(bg)
        .whitespace_nowrap()
        .text_xs()
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(fg)
        .hover(move |s| {
            if active {
                s
            } else {
                s.bg(rgb(theme::BG_HOVER))
                    .text_color(rgb(theme::TEXT_PRIMARY))
            }
        })
        .on_click(cx.listener(move |app, _, _, cx| {
            if let Some(cpu) = &mut app.controller.bl16_cpu
                && cpu.mode != target_mode
            {
                cpu.mode = target_mode;
                cpu.reset();
                let mode_name = match target_mode {
                    CpuMode::SingleCycle => "Single-Cycle",
                    CpuMode::Pipelined3Stage => "3-Stage Pipelined (IF/EX/WB)",
                };
                app.set_status(format!("BL-16 CPU switched to {mode_name} mode."), false, cx);
            }
        }))
        .child(label)
}

fn step_bl16_cycles(app: &mut BitLevelApp, count: u64) {
    if let Some(cpu) = &mut app.controller.bl16_cpu {
        for _ in 0..count {
            if cpu.halted {
                break;
            }
            let _ = cpu.step();
            let c = cpu.stats.cycles;
            app.controller.waveform.record(
                "pc",
                c,
                bitlevel_core::LogicVec::from_u64(cpu.pc as u64, 16),
            );
            app.controller.waveform.record(
                "r1",
                c,
                bitlevel_core::LogicVec::from_u64(cpu.reg(1) as u64, 16),
            );
            app.controller.waveform.record(
                "r2",
                c,
                bitlevel_core::LogicVec::from_u64(cpu.reg(2) as u64, 16),
            );
            app.controller.waveform.record(
                "sp_r6",
                c,
                bitlevel_core::LogicVec::from_u64(cpu.reg(6) as u64, 16),
            );
        }
    }
}

fn render_reg_tile(idx: usize, val: u16, changed: bool, mono: &SharedString) -> Div {
    let signed = val as i16;
    let border_col = if changed {
        rgb(theme::WARNING)
    } else if idx == 6 || idx == 7 {
        rgb(theme::BORDER_DEFAULT)
    } else {
        rgb(theme::BORDER_SUBTLE)
    };
    let bg_col = if changed {
        theme::rgba_hex(theme::ACCENT_AMBER, 0.14)
    } else {
        rgb(theme::BG_RECESSED)
    };

    div()
        .flex_1()
        .min_w_0()
        .v_flex()
        .px_2()
        .py(px(4.0))
        .rounded_sm()
        .bg(bg_col)
        .border_1()
        .border_color(border_col)
        .font_family(mono.clone())
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if changed {
                            rgb(theme::WARNING)
                        } else if idx == 0 {
                            rgb(theme::TEXT_MUTED)
                        } else {
                            rgb(theme::ACCENT_PRIMARY)
                        })
                        .child(if changed {
                            format!("Δ {}", BL16_REG_LABELS[idx])
                        } else {
                            BL16_REG_LABELS[idx].to_string()
                        }),
                )
                .child(
                    div()
                        .text_right()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(format!("{signed}")),
                ),
        )
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(if changed || val != 0 {
                    rgb(theme::TEXT_PRIMARY)
                } else {
                    rgb(theme::TEXT_MUTED)
                })
                .child(format!("0x{val:04X}")),
        )
}

fn flag_led(label: &'static str, active: bool, active_hex: u32, mono: &SharedString) -> Div {
    let (bg, border, fg) = if active {
        (rgb(active_hex), rgb(active_hex), rgb(theme::TEXT_INVERSE))
    } else {
        (
            rgb(theme::BG_SURFACE),
            rgb(theme::BORDER_SUBTLE),
            rgb(theme::TEXT_MUTED),
        )
    };
    div()
        .h_flex()
        .items_center()
        .justify_center()
        .px(px(6.0))
        .py(px(2.0))
        .rounded_sm()
        .bg(bg)
        .border_1()
        .border_color(border)
        .font_family(mono.clone())
        .text_xs()
        .font_weight(FontWeight::BOLD)
        .text_color(fg)
        .child(format!("{label}:{}", u8::from(active)))
}

fn render_pipeline_telemetry_card(cpu: &Bl16Cpu, mono: &SharedString) -> Div {
    let if_text = cpu
        .imem
        .get(cpu.pc as usize)
        .map(|&w| format!("@{:04X} {}", cpu.pc, disassemble_bl16_word(w)))
        .unwrap_or_else(|| "idle / EOF".into());

    let ex_text = match cpu.if_ex {
        Some(latch) => format!(
            "@{:04X} {}",
            latch.pc,
            format_bl16_instruction(latch.instr, latch.pc, &BTreeMap::new(), &BTreeMap::new())
        ),
        None => "bubble".into(),
    };

    let wb_text = match cpu.ex_wb {
        Some(latch) => {
            if latch.is_halt {
                format!("@{:04X} HALT", latch.pc)
            } else if let Some(rd) = latch.rd {
                format!("@{:04X} r{rd} <- 0x{:04X}", latch.pc, latch.value)
            } else {
                format!("@{:04X} retire", latch.pc)
            }
        }
        None => "bubble".into(),
    };

    let s = &cpu.stats;

    theme::card()
        .p_2()
        .gap(px(5.0))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .child(card_title("Pipeline (IF / EX / WB)"))
                .child(
                    div()
                        .font_family(mono.clone())
                        .text_xs()
                        .text_color(rgb(theme::ACCENT_PRIMARY))
                        .child(format!("CPI {:.2}", s.cpi())),
                ),
        )
        .child(
            div()
                .v_flex()
                .gap(px(3.0))
                .font_family(mono.clone())
                .text_xs()
                .child(pipeline_stage_row("IF", if_text, theme::ACCENT_PRIMARY))
                .child(pipeline_stage_row(
                    "EX",
                    if cpu.mode == CpuMode::Pipelined3Stage {
                        ex_text
                    } else {
                        "single-cycle direct".into()
                    },
                    theme::WARNING,
                ))
                .child(pipeline_stage_row(
                    "WB",
                    if cpu.mode == CpuMode::Pipelined3Stage {
                        wb_text
                    } else {
                        format!("retired: {}", s.instructions_retired)
                    },
                    theme::SUCCESS,
                )),
        )
        .child(
            div()
                .h_flex()
                .flex_wrap()
                .gap_1()
                .pt(px(4.0))
                .border_t_1()
                .border_color(rgb(theme::BORDER_SUBTLE))
                .child(mini_stat("Stalls", s.stall_cycles, theme::WARNING, mono))
                .child(mini_stat(
                    "Fwds",
                    s.forwarding_events,
                    theme::ACCENT_PRIMARY,
                    mono,
                ))
                .child(mini_stat("Flushes", s.flush_cycles, theme::DANGER, mono))
                .child(mini_stat(
                    "Retired",
                    s.instructions_retired,
                    theme::SUCCESS,
                    mono,
                )),
        )
}

fn pipeline_stage_row(stage: &'static str, detail: String, accent: u32) -> Div {
    div()
        .h_flex()
        .items_center()
        .gap_2()
        .px_2()
        .py(px(3.0))
        .rounded_sm()
        .bg(rgb(theme::BG_SURFACE))
        .child(
            div()
                .w_6()
                .flex_shrink_0()
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(accent))
                .child(stage),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(rgb(theme::TEXT_PRIMARY))
                .child(detail),
        )
}

fn mini_stat(label: &'static str, value: u64, accent: u32, mono: &SharedString) -> Div {
    div()
        .h_flex()
        .items_center()
        .gap_1()
        .px(px(6.0))
        .py(px(2.0))
        .rounded_sm()
        .bg(rgb(theme::BG_SURFACE))
        .border_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .font_family(mono.clone())
        .text_xs()
        .child(div().text_color(rgb(theme::TEXT_MUTED)).child(label))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if value > 0 {
                    rgb(accent)
                } else {
                    rgb(theme::TEXT_SECONDARY)
                })
                .child(format!("{value}")),
        )
}

fn render_disassembly_card(app: &BitLevelApp, cpu: &Bl16Cpu, mono: &SharedString) -> Div {
    let mut pc_to_label: BTreeMap<u16, String> = BTreeMap::new();
    if let Some(assembled) = &app.controller.assembled_bl16 {
        for (name, &pc) in &assembled.symbols {
            pc_to_label.entry(pc).or_insert_with(|| name.clone());
        }
    }

    let custom_by_slot: BTreeMap<u8, &bitlevel_core::CustomIsaEntry> = app
        .controller
        .custom_isa
        .entries
        .iter()
        .map(|e| (e.opcode_slot, e))
        .collect();

    let total = cpu.imem.len();
    let window_size = 8usize;
    let pc_idx = cpu.pc as usize;
    let start = pc_idx.saturating_sub(2);
    let end = (start + window_size).min(total);

    let rows: Vec<Div> = (start..end)
        .map(|i| {
            let word = cpu.imem[i];
            let pc = i as u16;
            let is_cur = pc == cpu.pc;
            let text = match Bl16Instruction::decode(word) {
                Some(instr) => format_bl16_instruction(instr, pc, &pc_to_label, &custom_by_slot),
                None => format!(".word 0x{word:04X}"),
            };
            let label_prefix = pc_to_label
                .get(&pc)
                .map(|l| format!("{l}: "))
                .unwrap_or_default();

            div()
                .h_flex()
                .items_center()
                .gap(px(6.0))
                .px(px(5.0))
                .py(px(2.0))
                .rounded_sm()
                .font_family(mono.clone())
                .text_xs()
                .when(is_cur, |el| {
                    el.bg(rgb(theme::BG_ACTIVE))
                        .border_1()
                        .border_color(rgb(theme::SUCCESS))
                })
                .child(
                    div()
                        .w_3()
                        .flex_shrink_0()
                        .text_color(rgb(theme::SUCCESS))
                        .child(if is_cur { "▶" } else { " " }),
                )
                .child(
                    div()
                        .w_9()
                        .flex_shrink_0()
                        .text_color(if is_cur {
                            rgb(theme::SUCCESS)
                        } else {
                            rgb(theme::TEXT_MUTED)
                        })
                        .child(format!("{pc:04X}")),
                )
                .child(
                    div()
                        .w_9()
                        .flex_shrink_0()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(format!("{word:04X}")),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(if is_cur {
                            rgb(theme::TEXT_PRIMARY)
                        } else {
                            rgb(theme::TEXT_SECONDARY)
                        })
                        .child(format!("{label_prefix}{text}")),
                )
        })
        .collect();

    theme::card()
        .p_2()
        .gap(px(4.0))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .child(card_title("Live disassembly"))
                .child(
                    div()
                        .font_family(mono.clone())
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(format!("{total} words")),
                ),
        )
        .when(rows.is_empty(), |card| {
            card.child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("No instructions loaded in IMEM."),
            )
        })
        .children(rows)
}

fn render_memory_card(
    cpu: &Bl16Cpu,
    ui: &InspectorUiState,
    mono: &SharedString,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let tabs = [
        (MemoryViewMode::Ram, "RAM", "insp-mem-ram"),
        (MemoryViewMode::Stack, "Stack", "insp-mem-stack"),
        (MemoryViewMode::Mmio, "MMIO 0xFF00", "insp-mem-mmio"),
    ];

    let tab_bar = div()
        .h_flex()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded_md()
        .bg(rgb(theme::BG_SURFACE))
        .border_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .children(tabs.into_iter().map(|(mode, label, id)| {
            let active = ui.mem_mode == mode;
            div()
                .id(id)
                .flex_1()
                .h_flex()
                .items_center()
                .justify_center()
                .px_1()
                .py(px(3.0))
                .rounded_sm()
                .bg(if active {
                    rgb(theme::BG_ACTIVE)
                } else {
                    rgba(0x00000000)
                })
                .whitespace_nowrap()
                .text_xs()
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if active {
                    rgb(theme::TEXT_PRIMARY)
                } else {
                    rgb(theme::TEXT_SECONDARY)
                })
                .hover(move |s| {
                    if active {
                        s
                    } else {
                        s.bg(rgb(theme::BG_HOVER))
                    }
                })
                .on_click(cx.listener(move |_, _, _, cx| {
                    mutate_inspector_state(|s| s.mem_mode = mode);
                    cx.notify();
                }))
                .child(label)
        }));

    let content = match ui.mem_mode {
        MemoryViewMode::Mmio => render_mmio_dump(cpu, mono),
        MemoryViewMode::Stack => {
            let sp = cpu.reg(6);
            let base = sp.saturating_sub(16) & !0x0F;
            render_ram_hex_rows(&cpu.ram, base, 4, mono)
        }
        MemoryViewMode::Ram => div()
            .v_flex()
            .gap(px(4.0))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_family(mono.clone())
                            .text_xs()
                            .text_color(rgb(theme::TEXT_MUTED))
                            .child(format!("0x{:04X} (16B/row)", ui.ram_base_addr)),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_1()
                            .child(
                                theme::action_btn("insp-ram-prev", "-64B", None).on_click(
                                    cx.listener(|_, _, _, cx| {
                                        mutate_inspector_state(|s| {
                                            s.ram_base_addr = s.ram_base_addr.saturating_sub(64);
                                        });
                                        cx.notify();
                                    }),
                                ),
                            )
                            .child(
                                theme::action_btn("insp-ram-next", "+64B", None).on_click(
                                    cx.listener(|_, _, _, cx| {
                                        mutate_inspector_state(|s| {
                                            s.ram_base_addr =
                                                s.ram_base_addr.saturating_add(64).min(0xFFC0);
                                        });
                                        cx.notify();
                                    }),
                                ),
                            ),
                    ),
            )
            .child(render_ram_hex_rows(&cpu.ram, ui.ram_base_addr, 4, mono)),
    };

    theme::card()
        .p_2()
        .gap(px(5.0))
        .child(card_title("RAM & MMIO"))
        .child(tab_bar)
        .child(content)
}

/// Format 16-byte-per-row compact RAM hex rows (`ADDR: XX XX ...`).
pub(crate) fn format_ram_hex_row(ram: &[u8], base_addr: u16) -> (String, Vec<(u8, bool)>) {
    let mut bytes = Vec::with_capacity(16);
    for offset in 0..16usize {
        let addr = (base_addr as usize).wrapping_add(offset) & 0xFFFF;
        let b = ram.get(addr).copied().unwrap_or(0);
        bytes.push((b, b != 0));
    }
    (format!("{base_addr:04X}"), bytes)
}

fn render_ram_hex_rows(
    ram: &[u8],
    base_addr: u16,
    row_count: usize,
    mono: &SharedString,
) -> Div {
    div()
        .v_flex()
        .gap(px(2.0))
        .p(px(5.0))
        .rounded_sm()
        .bg(rgb(theme::BG_RECESSED))
        .font_family(mono.clone())
        .text_xs()
        .children((0..row_count).map(|r| {
            let row_addr = base_addr.wrapping_add((r * 16) as u16);
            let (addr_str, bytes) = format_ram_hex_row(ram, row_addr);
            div()
                .h_flex()
                .flex_wrap()
                .items_center()
                .gap(px(3.0))
                .child(
                    div()
                        .w_10()
                        .flex_shrink_0()
                        .text_color(rgb(theme::ACCENT_PRIMARY))
                        .child(format!("{addr_str}:")),
                )
                .children(bytes.into_iter().enumerate().map(|(idx, (b, nonzero))| {
                    div()
                        .when(idx == 8, |el| el.ml_1())
                        .text_color(if nonzero {
                            rgb(theme::SUCCESS)
                        } else {
                            rgb(theme::TEXT_MUTED)
                        })
                        .child(format!("{b:02X}"))
                }))
        }))
}

fn render_mmio_dump(cpu: &Bl16Cpu, mono: &SharedString) -> Div {
    let regs: Vec<(u16, u16)> = cpu
        .mmio
        .registers
        .iter()
        .map(|(&addr, &val)| (addr, val))
        .collect();
    let recent_writes: Vec<(u64, u16, u16)> = cpu
        .mmio
        .write_log
        .iter()
        .rev()
        .take(5)
        .copied()
        .collect();

    div()
        .v_flex()
        .gap(px(4.0))
        .p(px(6.0))
        .rounded_sm()
        .bg(rgb(theme::BG_SURFACE))
        .font_family(mono.clone())
        .text_xs()
        .child(
            div()
                .text_color(rgb(theme::TEXT_MUTED))
                .child(format!("Window 0x{:04X}..0xFFFF", cpu.mmio_base)),
        )
        .when(regs.is_empty(), |el| {
            el.child(
                div()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("No active MMIO registers written yet."),
            )
        })
        .children(regs.into_iter().take(8).map(|(addr, val)| {
            div()
                .h_flex()
                .justify_between()
                .child(
                    div()
                        .text_color(rgb(theme::ACCENT_PRIMARY))
                        .child(format!("0x{addr:04X}")),
                )
                .child(
                    div()
                        .text_right()
                        .text_color(rgb(theme::SUCCESS))
                        .child(format!("0x{val:04X} ({val})")),
                )
        }))
        .when(!recent_writes.is_empty(), |el| {
            el.child(
                div()
                    .pt(px(4.0))
                    .border_t_1()
                    .border_color(rgb(theme::BORDER_SUBTLE))
                    .text_color(rgb(theme::TEXT_MUTED))
                    .child("Recent MMIO writes"),
            )
            .children(recent_writes.into_iter().map(|(cyc, addr, val)| {
                div()
                    .h_flex()
                    .justify_between()
                    .text_color(rgb(theme::TEXT_SECONDARY))
                    .child(format!("@{cyc} [0x{addr:04X}]"))
                    .child(format!("<= 0x{val:04X}"))
            }))
        })
}

// ===========================================================================
// Mode 2: BitPIO State Machine Inspector
// ===========================================================================

fn render_bitpio_sm_view(
    app: &BitLevelApp,
    mono: &SharedString,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let Some(sm) = app.controller.bitpio_machine.as_ref() else {
        return theme::card()
            .p_3()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::TEXT_PRIMARY))
                    .child("BitPIO state machine idle"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::TEXT_SECONDARY))
                    .child("Compile BitPIO firmware or load the UART TX reference to inspect OSR/ISR shift counts, FIFOs, and Tiny Tapeout pins."),
            )
            .child(
                theme::action_btn(
                    "insp-pio-init-uart",
                    "Load UART TX firmware",
                    Some(theme::ACCENT_PRIMARY),
                )
                .on_click(cx.listener(|app, _, window, cx| {
                    app.controller.active_tab = EditorTab::BitPioAsm;
                    app.controller.active_protocol_hint = ProtocolKind::Uart;
                    if app.controller.pio_source.trim().is_empty() {
                        app.controller.pio_source = bitpio_firmware::UART_TX.to_string();
                        app.pio_editor.update(cx, |ed, cx| {
                            ed.set_value(app.controller.pio_source.clone(), window, cx);
                        });
                    }
                    app.controller.compile_code();
                    cx.notify();
                })),
            );
    };

    let bus = app
        .controller
        .bitpio_block
        .as_ref()
        .map(|b| b.bus)
        .unwrap_or_default();

    let current_instr_str = sm
        .program
        .instructions
        .get(sm.pc as usize)
        .map(|instr| format_bitpio_instruction(instr, &BTreeMap::new()))
        .unwrap_or_else(|| "nop".into());

    // 1. SM Header & Step / Push Controls
    let ctrl_card = theme::card()
        .p_2()
        .gap(px(6.0))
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
                        .font_family(mono.clone())
                        .text_xs()
                        .child(
                            div()
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme::ACCENT_PRIMARY))
                                .child(format!("SM{} PC:{:02}", sm.sm_index, sm.pc)),
                        )
                        .child(
                            div()
                                .text_color(rgb(theme::TEXT_SECONDARY))
                                .child(format!("Cycle {}", sm.cycle)),
                        ),
                )
                .child(if sm.delay_remaining > 0 {
                    theme::badge(
                        format!("◷ Delay [{}]", sm.delay_remaining),
                        rgb(theme::WARNING),
                    )
                } else if sm.stalled {
                    theme::badge("■ Stalled", rgb(theme::DANGER))
                } else {
                    theme::badge("▶ Active", rgb(theme::SUCCESS))
                }),
        )
        .child(
            div()
                .px_2()
                .py(px(4.0))
                .rounded_sm()
                .bg(rgb(theme::BG_RECESSED))
                .border_1()
                .border_color(rgb(theme::BORDER_SUBTLE))
                .font_family(mono.clone())
                .text_xs()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(rgb(theme::ACCENT_AMBER))
                .child(format!("▶ {current_instr_str}")),
        )
        .child(
            div()
                .h_flex()
                .flex_wrap()
                .gap_1()
                .child(
                    theme::action_btn("insp-pio-step", "Step", Some(theme::ACCENT_PRIMARY))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.controller.active_tab = EditorTab::BitPioAsm;
                            app.controller.step_clock();
                            cx.notify();
                        })),
                )
                .child(
                    theme::action_btn("insp-pio-run64", "Run +64", None).on_click(cx.listener(
                        |app, _, _, cx| {
                            app.controller.active_tab = EditorTab::BitPioAsm;
                            app.controller.run_cycles(64);
                            cx.notify();
                        },
                    )),
                )
                .child(
                    theme::action_btn("insp-pio-reset", "Reset", None).on_click(cx.listener(
                        |app, _, _, cx| {
                            app.controller.active_tab = EditorTab::BitPioAsm;
                            app.controller.reset_sim();
                            cx.notify();
                        },
                    )),
                ),
        )
        .child(
            div()
                .h_flex()
                .items_center()
                .gap_1()
                .child(
                    theme::action_btn("insp-pio-push-ab", "Push \"AB\"", None).on_click(
                        cx.listener(|app, _, _, cx| {
                            push_pio_tx_bytes(app, &[0x41, 0x42]);
                            app.set_status("Pushed \"AB\" (0x41, 0x42) to TX FIFO.", false, cx);
                        }),
                    ),
                )
                .child(
                    theme::action_btn("insp-pio-push-55", "Push 0x55", None).on_click(
                        cx.listener(|app, _, _, cx| {
                            push_pio_tx_bytes(app, &[0x55]);
                            app.set_status("Pushed 0x55 to TX FIFO.", false, cx);
                        }),
                    ),
                ),
        );

    // 2. Registers (X, Y, Delay) + OSR / ISR with shift bit-count progress bars
    let regs_card = render_pio_registers_card(sm, mono);

    // 3. Visual 4-Slot TX FIFO & RX FIFO Queue Blocks
    let fifo_card = render_pio_fifos_card(sm, mono);

    // 4. Tiny Tapeout Pin Monitor (ui_in[7:0], uo_out[7:0], uio_oe[7:0])
    let pins_card = render_tiny_tapeout_pins_card(&bus, mono, cx);

    div()
        .v_flex()
        .gap_2()
        .child(ctrl_card)
        .child(regs_card)
        .child(fifo_card)
        .child(pins_card)
}

fn push_pio_tx_bytes(app: &mut BitLevelApp, bytes: &[u8]) {
    for &b in bytes {
        app.controller.pio_tx_bytes.push(b);
        if let Some(block) = &mut app.controller.bitpio_block
            && let Some(sm) = block.sms.first_mut()
        {
            sm.push_tx(b as u32);
        }
        if let Some(sm) = &mut app.controller.bitpio_machine {
            sm.push_tx(b as u32);
        }
    }
}

fn render_pio_registers_card(sm: &BitPioMachine, mono: &SharedString) -> Div {
    let osr_remaining = 32u8.saturating_sub(sm.osr_shift_count.min(32));
    let osr_frac = (osr_remaining as f32) / 32.0;
    let isr_filled = sm.isr_shift_count.min(32);
    let isr_frac = (isr_filled as f32) / 32.0;

    theme::card()
        .p_2()
        .gap(px(6.0))
        .child(card_title("Scratch & shift registers"))
        .child(
            div()
                .h_flex()
                .gap(px(4.0))
                .child(pio_reg_pill(
                    "X",
                    format!("0x{:08X}", sm.x),
                    theme::ACCENT_PRIMARY,
                    mono,
                ))
                .child(pio_reg_pill(
                    "Y",
                    format!("0x{:08X}", sm.y),
                    theme::ACCENT_SECONDARY,
                    mono,
                )),
        )
        .child(pio_shift_reg_row(
            "OSR",
            sm.osr,
            format!("{osr_remaining:>2}/32 bits"),
            osr_frac,
            theme::ACCENT_PRIMARY,
            mono,
        ))
        .child(pio_shift_reg_row(
            "ISR",
            sm.isr,
            format!("{isr_filled:>2}/32 bits"),
            isr_frac,
            theme::SUCCESS,
            mono,
        ))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .font_family(mono.clone())
                .text_xs()
                .child(
                    div()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child("Inline delay"),
                )
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if sm.delay_remaining > 0 {
                            rgb(theme::WARNING)
                        } else {
                            rgb(theme::TEXT_SECONDARY)
                        })
                        .child(format!("{} cycle(s)", sm.delay_remaining)),
                ),
        )
}

fn pio_reg_pill(name: &'static str, value: String, accent: u32, mono: &SharedString) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .v_flex()
        .px_2()
        .py(px(4.0))
        .rounded_sm()
        .bg(rgb(theme::BG_SURFACE))
        .border_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .font_family(mono.clone())
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(accent))
                .child(name),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::TEXT_PRIMARY))
                .child(value),
        )
}

fn pio_shift_reg_row(
    label: &'static str,
    val: u32,
    count_label: String,
    fill_frac: f32,
    accent: u32,
    mono: &SharedString,
) -> Div {
    let clamped = fill_frac.clamp(0.0, 1.0);
    div()
        .v_flex()
        .gap(px(4.0))
        .p(px(6.0))
        .rounded_sm()
        .bg(rgb(theme::BG_SURFACE))
        .border_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .font_family(mono.clone())
                .text_xs()
                .child(
                    div()
                        .h_flex()
                        .gap_2()
                        .child(
                            div()
                                .w_7()
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(accent))
                                .child(label),
                        )
                        .child(
                            div()
                                .text_color(rgb(theme::TEXT_PRIMARY))
                                .child(format!("0x{val:08X}")),
                        ),
                )
                .child(
                    div()
                        .text_right()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(count_label),
                ),
        )
        .child(
            div()
                .w_full()
                .h(px(6.0))
                .rounded(px(2.0))
                .bg(rgb(theme::STEEL_950))
                .border_1()
                .border_color(rgb(theme::STEEL_500))
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(relative(clamped))
                        .rounded(px(1.0))
                        .bg(rgb(accent)),
                ),
        )
}

fn render_pio_fifos_card(sm: &BitPioMachine, mono: &SharedString) -> Div {
    let tx_items: Vec<u32> = sm.tx_fifo.iter().copied().collect();
    let rx_items: Vec<u32> = sm.rx_fifo.iter().copied().collect();

    theme::card()
        .p_2()
        .gap(px(6.0))
        .child(card_title("FIFO queues (4-slot window)"))
        .child(render_fifo_strip("TX FIFO", &tx_items, theme::ACCENT_PRIMARY, mono))
        .child(render_fifo_strip("RX FIFO", &rx_items, theme::SUCCESS, mono))
}

fn render_fifo_strip(
    label: &'static str,
    items: &[u32],
    accent: u32,
    mono: &SharedString,
) -> Div {
    let overflow = items.len().saturating_sub(4);
    div()
        .v_flex()
        .gap(px(3.0))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .text_xs()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(accent))
                        .child(label),
                )
                .child(
                    div()
                        .font_family(mono.clone())
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(if overflow > 0 {
                            format!("{} queued (+{overflow})", items.len())
                        } else {
                            format!("{}/4 slots", items.len())
                        }),
                ),
        )
        .child(div().h_flex().gap(px(4.0)).children((0..4).map(|slot| {
            let val = items.get(slot).copied();
            let (bg, border, fg, text) = match val {
                Some(v) => (
                    rgb(theme::BG_ACTIVE),
                    rgb(accent),
                    rgb(theme::TEXT_PRIMARY),
                    if v <= 0xFF {
                        format!("0x{v:02X}")
                    } else {
                        format!("{v:04X}")
                    },
                ),
                None => (
                    rgb(theme::BG_SURFACE),
                    rgb(theme::BORDER_SUBTLE),
                    rgb(theme::TEXT_MUTED),
                    format!("[{slot}]"),
                ),
            };
            div()
                .flex_1()
                .min_w_0()
                .h_flex()
                .items_center()
                .justify_center()
                .py(px(4.0))
                .rounded_sm()
                .bg(bg)
                .border_1()
                .border_color(border)
                .font_family(mono.clone())
                .text_xs()
                .font_weight(if val.is_some() {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(fg)
                .child(text)
        })))
}

fn render_tiny_tapeout_pins_card(
    bus: &PioPinBus,
    mono: &SharedString,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let ui_in_row = div()
        .v_flex()
        .gap(px(3.0))
        .child(
            div()
                .h_flex()
                .justify_between()
                .font_family(mono.clone())
                .text_xs()
                .child(
                    div()
                        .text_color(rgb(theme::ACCENT_PRIMARY))
                        .child("ui_in[7:0] (toggle)"),
                )
                .child(
                    div()
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(format!("0x{:02X}", bus.ui_in)),
                ),
        )
        .child(div().h_flex().gap(px(3.0)).children((0..8).rev().map(|bit| {
            let high = ((bus.ui_in >> bit) & 1) != 0;
            let id: SharedString = format!("insp-ui-in-bit-{bit}").into();
            led_dot_interactive(id, bit, high, theme::ACCENT_PRIMARY, mono, cx)
        })));

    let uo_out_row = pin_led_row("uo_out[7:0]", bus.uo_out, theme::SUCCESS, None, mono);
    let uio_oe_row = pin_led_row(
        "uio_oe[7:0]",
        bus.uio_oe,
        theme::SIG_Z,
        Some(&bus.uio_resolved),
        mono,
    );

    theme::card()
        .p_2()
        .gap(px(6.0))
        .child(card_title("Tiny Tapeout pin monitor"))
        .child(ui_in_row)
        .child(uo_out_row)
        .child(uio_oe_row)
}

fn led_dot_interactive(
    id: SharedString,
    bit: usize,
    high: bool,
    active_hex: u32,
    mono: &SharedString,
    cx: &mut Context<BitLevelApp>,
) -> Stateful<Div> {
    let dot_col = if high {
        rgb(active_hex)
    } else {
        rgb(theme::SIG_ZERO)
    };
    let border_col = if high {
        rgb(active_hex)
    } else {
        rgb(theme::BORDER_SUBTLE)
    };

    div()
        .id(id)
        .flex_1()
        .v_flex()
        .items_center()
        .gap(px(2.0))
        .py(px(3.0))
        .rounded_sm()
        .bg(rgb(theme::BG_SURFACE))
        .border_1()
        .border_color(border_col)
        .hover(|s| s.bg(rgb(theme::BG_HOVER)))
        .active(|s| s.bg(rgb(theme::BG_ACTIVE)))
        .on_click(cx.listener(move |app, _, _, cx| {
            if let Some(block) = &mut app.controller.bitpio_block {
                let next = block.bus.ui_in ^ (1u8 << bit);
                block.set_ui_in(next);
            }
            cx.notify();
        }))
        .child(
            div()
                .w(px(14.0))
                .h(px(6.0))
                .rounded(px(1.5))
                .bg(dot_col)
                .when(high, |d| d.border_1().border_color(rgb(theme::SILK))),
        )
        .child(
            div()
                .font_family(mono.clone())
                .text_size(px(theme::T11))
                .text_color(if high {
                    rgb(theme::INK)
                } else {
                    rgb(theme::INK_3)
                })
                .child(format!("{bit}")),
        )
}

fn pin_led_row(
    label: &'static str,
    byte_val: u8,
    active_hex: u32,
    four_state: Option<&[LogicBit; 8]>,
    mono: &SharedString,
) -> Div {
    div()
        .v_flex()
        .gap(px(3.0))
        .child(
            div()
                .h_flex()
                .justify_between()
                .font_family(mono.clone())
                .text_xs()
                .child(div().text_color(rgb(active_hex)).child(label))
                .child(
                    div()
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child(format!("0x{byte_val:02X}")),
                ),
        )
        .child(div().h_flex().gap(px(3.0)).children((0..8).rev().map(|bit| {
            let high = ((byte_val >> bit) & 1) != 0;
            let (dot_col, state_char) = if let Some(bits) = four_state {
                let b = bits[bit];
                (theme::signal_color(b), b.to_char().to_string())
            } else if high {
                (rgb(active_hex), "1".into())
            } else {
                (rgb(theme::SIG_ZERO), "0".into())
            };

            div()
                .flex_1()
                .v_flex()
                .items_center()
                .gap(px(2.0))
                .py(px(3.0))
                .rounded_sm()
                .bg(rgb(theme::BG_SURFACE))
                .border_1()
                .border_color(if high {
                    dot_col
                } else {
                    rgb(theme::BORDER_SUBTLE)
                })
                .child(
                    div()
                        .w(px(14.0))
                        .h(px(6.0))
                        .rounded(px(1.5))
                        .bg(dot_col)
                        .when(high, |d| d.border_1().border_color(rgb(theme::SILK))),
                )
                .child(
                    div()
                        .font_family(mono.clone())
                        .text_size(px(theme::T11))
                        .text_color(if high {
                            rgb(theme::INK)
                        } else {
                            rgb(theme::INK_3)
                        })
                        .child(state_char),
                )
        })))
}

// ===========================================================================
// Mode 3: Netlist & Timing Metrics Inspector
// ===========================================================================

/// Categorized cell counts for netlist metrics summary.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NetlistBreakdown {
    pub comb_cells: usize,
    pub seq_cells: usize,
    pub mem_cells: usize,
    pub macro_cells: usize,
}

pub(crate) fn summarize_netlist_cells(netlist: &bitlevel_core::Netlist) -> NetlistBreakdown {
    let mut b = NetlistBreakdown::default();
    for c in &netlist.cells {
        match &c.kind {
            CellKind::Dff { .. } | CellKind::Dlatch => b.seq_cells += 1,
            CellKind::Sram { .. } | CellKind::Rom { .. } => b.mem_cells += 1,
            CellKind::Bl16Core { .. } | CellKind::BitPioCore { .. } | CellKind::CustomInst { .. } => {
                b.macro_cells += 1;
            }
            _ => b.comb_cells += 1,
        }
    }
    b
}

fn render_netlist_metrics_view(app: &BitLevelApp, mono: &SharedString) -> Div {
    let m = &app.controller.cell_metrics;
    let hash_hex = app
        .controller
        .netlist_hash
        .map(|h| h.to_hex())
        .unwrap_or_else(|| "uncompiled".into());
    let short_hash = if hash_hex.len() >= 16 {
        format!("0x{}…{}", &hash_hex[..8], &hash_hex[hash_hex.len() - 4..])
    } else {
        hash_hex
    };

    let timing_report = app
        .controller
        .netlist
        .as_ref()
        .map(|nl| analyze_timing(nl, TimingConfig::default()));

    // 1. STA & CDC Status Card
    let sta_card = match &timing_report {
        Some(rep) => {
            let sta_ok = !rep.has_timing_violations();
            let cdc_unsafe = rep.has_unsafe_cdc();
            let sta_badge = if sta_ok {
                theme::badge(
                    format!(
                        "✓ STA pass (+{:.1} ns)",
                        rep.worst_setup_slack_ps as f64 / 1000.0
                    ),
                    rgb(theme::SUCCESS),
                )
            } else {
                theme::badge(
                    format!("✕ STA fail ({})", rep.violations.len()),
                    rgb(theme::DANGER),
                )
            };
            let cdc_badge = if cdc_unsafe {
                theme::badge("✕ CDC unsafe", rgb(theme::DANGER))
            } else if !rep.cdc_findings.is_empty() {
                theme::badge(
                    format!("✓ CDC 2-FF ({})", rep.cdc_findings.len()),
                    rgb(theme::ACCENT_PRIMARY),
                )
            } else {
                theme::badge("✓ CDC clean", rgb(theme::SUCCESS))
            };

            theme::card()
                .p_2()
                .gap(px(5.0))
                .child(card_title("Static timing (STA) & CDC"))
                .child(
                    div()
                        .h_flex()
                        .flex_wrap()
                        .gap_1()
                        .child(sta_badge)
                        .child(cdc_badge),
                )
                .child(metric_kv(
                    "Critical path",
                    format!("{} lvls • {} ps", rep.critical_depth, rep.critical_delay_ps),
                    theme::TEXT_PRIMARY,
                    mono,
                ))
                .child(metric_kv(
                    "Est. Fmax",
                    if rep.max_freq_mhz.is_finite() && rep.max_freq_mhz > 0.0 {
                        format!("{:.1} MHz (50 MHz tgt)", rep.max_freq_mhz)
                    } else {
                        "> 500 MHz (comb)".into()
                    },
                    theme::ACCENT_PRIMARY,
                    mono,
                ))
        }
        None => theme::card().p_2().child(
            div()
                .text_xs()
                .text_color(rgb(theme::TEXT_MUTED))
                .child("Synthesize a schematic or Verilog module to run STA/CDC analysis."),
        ),
    };

    // 2. Cell Metrics & NetlistHash Card
    let breakdown = app
        .controller
        .netlist
        .as_ref()
        .map(summarize_netlist_cells)
        .unwrap_or_default();

    let metrics_card = theme::card()
        .p_2()
        .gap(px(4.0))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .child(card_title("Synthesis & area"))
                .child(theme::badge(
                    if m.fits_budget() {
                        "✓ ≤ 32K"
                    } else {
                        "✕ Over 32K"
                    },
                    if m.fits_budget() {
                        rgb(theme::SUCCESS)
                    } else {
                        rgb(theme::DANGER)
                    },
                )),
        )
        .child(metric_kv(
            "NAND2-eq gates",
            format!("{}", m.gate_count),
            theme::TEXT_PRIMARY,
            mono,
        ))
        .child(metric_kv(
            "Standard cells",
            format!("{} ({:.1}%)", m.standard_cells, m.budget_percent()),
            theme::TEXT_PRIMARY,
            mono,
        ))
        .child(metric_kv(
            "Flip-flops (FFs)",
            format!("{}", m.flip_flops),
            theme::SUCCESS,
            mono,
        ))
        .child(metric_kv(
            "SRAM / ROM",
            format!("{} bytes", m.sram_bytes),
            theme::SIG_Z,
            mono,
        ))
        .child(metric_kv(
            "Prop. depth",
            format!("{} levels", m.propagation_delay),
            theme::WARNING,
            mono,
        ))
        .child(metric_kv(
            "NetlistHash",
            short_hash,
            theme::ACCENT_PRIMARY,
            mono,
        ))
        .child(
            div()
                .h_flex()
                .flex_wrap()
                .gap_1()
                .pt(px(4.0))
                .border_t_1()
                .border_color(rgb(theme::BORDER_SUBTLE))
                .child(mini_stat(
                    "Comb",
                    breakdown.comb_cells as u64,
                    theme::ACCENT_PRIMARY,
                    mono,
                ))
                .child(mini_stat(
                    "Seq",
                    breakdown.seq_cells as u64,
                    theme::SUCCESS,
                    mono,
                ))
                .child(mini_stat(
                    "Mem",
                    breakdown.mem_cells as u64,
                    theme::SIG_Z,
                    mono,
                ))
                .child(mini_stat(
                    "Macro",
                    breakdown.macro_cells as u64,
                    theme::WARNING,
                    mono,
                )),
        );

    // 3. Synthesized Ports Table (with live values when SimEngine is active)
    let ports_card = match &app.controller.netlist {
        Some(nl) => {
            let port_rows: Vec<Div> = nl
                .ports
                .iter()
                .map(|port| {
                    let (dir_lbl, dir_col) = match port.dir {
                        PortDir::Input => ("IN", theme::ACCENT_PRIMARY),
                        PortDir::Output => ("OUT", theme::SUCCESS),
                        PortDir::InOut => ("IO", theme::SIG_Z),
                    };
                    let live_val = nl
                        .port_nets
                        .get(&port.name)
                        .and_then(|&nid| app.controller.sim_engine.as_ref()?.get_net(nid))
                        .map(|v| {
                            if v.width() <= 4 {
                                v.to_bin_string()
                            } else {
                                v.to_hex_string()
                            }
                        })
                        .unwrap_or_else(|| "—".into());

                    let mut flags = String::new();
                    if port.pullup {
                        flags.push_str(" PU");
                    }
                    if port.open_drain {
                        flags.push_str(" OD");
                    }

                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px(px(6.0))
                        .py(px(3.0))
                        .rounded_sm()
                        .bg(rgb(theme::BG_SURFACE))
                        .font_family(mono.clone())
                        .text_xs()
                        .child(
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(6.0))
                                .min_w_0()
                                .child(
                                    div()
                                        .w_7()
                                        .flex_shrink_0()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(dir_col))
                                        .child(dir_lbl),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_color(rgb(theme::TEXT_PRIMARY))
                                        .child(format!("{}[{}]{flags}", port.name, port.width)),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_right()
                                .text_color(rgb(theme::ACCENT_PRIMARY))
                                .child(live_val),
                        )
                })
                .collect();

            theme::card()
                .p_2()
                .gap(px(4.0))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(card_title(format!("Ports — {}", nl.module_name)))
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_family(mono.clone())
                                .text_xs()
                                .text_color(rgb(theme::TEXT_MUTED))
                                .child(format!("{}p • {}n", nl.ports.len(), nl.nets.len())),
                        ),
                )
                .children(port_rows)
        }
        None => theme::card().p_2().child(
            div()
                .text_xs()
                .text_color(rgb(theme::TEXT_MUTED))
                .child("Compile a schematic or Verilog RTL module to inspect ports."),
        ),
    };

    div()
        .v_flex()
        .gap_2()
        .child(sta_card)
        .child(metrics_card)
        .child(ports_card)
}

fn card_title(title: impl Into<SharedString>) -> Div {
    div()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme::TEXT_SECONDARY))
        .child(title.into())
}

fn metric_kv(label: &'static str, val: String, val_hex: u32, mono: &SharedString) -> Div {
    div()
        .h_flex()
        .items_center()
        .justify_between()
        .gap_2()
        .text_xs()
        .child(div().text_color(rgb(theme::TEXT_MUTED)).child(label))
        .child(
            div()
                .font_family(mono.clone())
                .text_right()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(val_hex))
                .child(val),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitlevel_core::{Netlist, PortDef};

    #[::core::prelude::v1::test]
    fn ram_hex_row_formats_16_bytes() {
        let mut ram = vec![0u8; 64];
        ram[16] = 0xDE;
        ram[17] = 0xAD;
        ram[31] = 0x42;

        let (addr, bytes) = format_ram_hex_row(&ram, 0x0010);
        assert_eq!(addr, "0010");
        assert_eq!(bytes.len(), 16);
        assert_eq!(bytes[0], (0xDE, true));
        assert_eq!(bytes[1], (0xAD, true));
        assert_eq!(bytes[2], (0x00, false));
        assert_eq!(bytes[15], (0x42, true));
    }

    #[::core::prelude::v1::test]
    fn netlist_breakdown_categorizes_cells() {
        let mut nl = Netlist::new("test_mod");
        let clk = nl.add_port(PortDef::input("clk", 1));
        let y = nl.add_port(PortDef::output("y", 1));
        let mut ins = BTreeMap::new();
        ins.insert("a".into(), clk);
        let mut outs = BTreeMap::new();
        outs.insert("y".into(), y);

        nl.add_cell("u_nand", CellKind::Nand, 1, ins.clone(), outs.clone());
        nl.add_cell(
            "u_dff",
            CellKind::Dff {
                async_reset: false,
                reset_value: bitlevel_core::LogicVec::zeros(1),
            },
            1,
            ins.clone(),
            outs.clone(),
        );
        nl.add_cell(
            "u_rom",
            CellKind::Rom {
                width: 16,
                data: vec![0x1234],
            },
            16,
            ins.clone(),
            outs.clone(),
        );
        nl.add_cell(
            "u_pio",
            CellKind::BitPioCore {
                core_index: 0,
                sm_count: 1,
                fifo_depth: 4,
            },
            16,
            ins,
            outs,
        );

        let b = summarize_netlist_cells(&nl);
        assert_eq!(b.comb_cells, 1);
        assert_eq!(b.seq_cells, 1);
        assert_eq!(b.mem_cells, 1);
        assert_eq!(b.macro_cells, 1);
    }
}
