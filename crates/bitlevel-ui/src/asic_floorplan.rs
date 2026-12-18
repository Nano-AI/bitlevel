//! "Your chip on silicon": the Tiny Tapeout die view.
//!
//! Plain-language header, then the hero: the 8 × 4 tile die (≈ 1 mm², ≈ 32,000 standard cells)
//! filling with color by what your design spends cells on, a legend, and the budget bar
//! ("x of 32,000 cells"). Advanced topics (single-netlist lock, protocol checklist, export)
//! sit in collapsed sections with a one-line explanation each. Flat per DESIGN.md rule 8.

use crate::app::BitLevelApp;
use crate::theme;
use bitlevel_core::{
    CellKind, CellMetrics, LevelId, Netlist, TINY_TAPEOUT_CELL_BUDGET, TINY_TAPEOUT_COLS,
    TINY_TAPEOUT_ROWS,
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::RefCell;
use std::path::PathBuf;

const CAPSTONE_NETLIST_GROUP: &str = "asic_capstone_v1";
const TOTAL_TILES: usize = TINY_TAPEOUT_COLS * TINY_TAPEOUT_ROWS; // 32 tiles

// Category colors: the dataviz default dark categorical slots, validated for CVD separation
// on STEEL_950 in this order (yellow, aqua, blue, orange). The legend also names each one.
const CAT_COMB: u32 = 0xD28E05;
const CAT_FF: u32 = 0x00A888;
const CAT_PIO: u32 = 0x338CED;
const CAT_SRAM: u32 = 0xE76624;
const DIE_FREE: u32 = theme::STEEL_700;
const DIE_CORE: u32 = theme::STEEL_900;
const DIE_PAD: u32 = theme::PIN_GOLD;

thread_local! {
    static LAST_EXPORT_DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// Silicon macro category used to color each of the 32 Tiny Tapeout tiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MacroKind {
    Combinational,
    FlipFlops,
    BitPioControl,
    InstructionSram,
    Free,
}

impl MacroKind {
    const fn color_hex(self) -> u32 {
        match self {
            Self::Combinational => CAT_COMB,
            Self::FlipFlops => CAT_FF,
            Self::BitPioControl => CAT_PIO,
            Self::InstructionSram => CAT_SRAM,
            Self::Free => DIE_FREE,
        }
    }
}

/// Per-tile occupancy breakdown across the 4 silicon macro categories (`0.0..=1.0` fill per tile).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct TileAllocation {
    pub kind: Option<MacroKind>,
    pub fill: f32,
}

/// Estimated cell counts by macro domain for proportional floorplan placement.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct SiliconMacroBudget {
    pub comb_cells: u32,
    pub ff_cells: u32,
    pub pio_ctrl_cells: u32,
    pub sram_rom_cells: u32,
    pub total_cells: u32,
    pub budget_limit: u32,
}

impl SiliconMacroBudget {
    /// Compute macro-category cell distribution from the active [`Netlist`] and [`CellMetrics`].
    pub fn compute(netlist: Option<&Netlist>, metrics: &CellMetrics) -> Self {
        let budget_limit = if metrics.budget_limit == 0 {
            TINY_TAPEOUT_CELL_BUDGET
        } else {
            metrics.budget_limit
        };

        let mut comb = 0u32;
        let mut ffs = 0u32;
        let mut pio = 0u32;
        let mut sram = 0u32;

        if let Some(nl) = netlist {
            for cell in &nl.cells {
                let w = cell.width.max(1) as u32;
                match &cell.kind {
                    CellKind::Dff { .. } => ffs = ffs.saturating_add(5 * w),
                    CellKind::Dlatch => ffs = ffs.saturating_add(3 * w),
                    CellKind::Sram { depth, width } => {
                        let est = (*depth as u32).saturating_mul(*width as u32) * 3;
                        sram = sram.saturating_add(est);
                    }
                    CellKind::Rom { width, data } => {
                        let est = ((data.len() as u32).saturating_mul(*width as u32) / 2).max(4);
                        sram = sram.saturating_add(est);
                    }
                    CellKind::BitPioCore {
                        sm_count,
                        fifo_depth,
                        ..
                    } => {
                        let sms = (*sm_count).max(1) as u32;
                        let fifo = (*fifo_depth).max(4) as u32;
                        let total = sms * (1_800 + fifo * 48);
                        pio = pio.saturating_add(total * 55 / 100);
                        ffs = ffs.saturating_add(total * 25 / 100);
                        sram = sram.saturating_add(total * 20 / 100);
                    }
                    CellKind::Bl16Core { pipelined } => {
                        let total = if *pipelined { 3_600 } else { 2_400 };
                        comb = comb.saturating_add(total * 55 / 100);
                        ffs = ffs.saturating_add(total * 30 / 100);
                        pio = pio.saturating_add(total * 15 / 100);
                    }
                    CellKind::Const(_) | CellKind::Split { .. } | CellKind::Concat => {}
                    _ => {
                        comb = comb.saturating_add(2 * w);
                    }
                }
            }
        }

        let raw_sum = comb
            .saturating_add(ffs)
            .saturating_add(pio)
            .saturating_add(sram);
        let target_total = metrics.standard_cells;

        if target_total > 0 && raw_sum == 0 {
            let ff_est = metrics.flip_flops.saturating_mul(5).min(target_total);
            let sram_est = metrics
                .sram_bytes
                .saturating_mul(16)
                .min(target_total.saturating_sub(ff_est));
            let rem = target_total.saturating_sub(ff_est + sram_est);
            comb = rem;
            ffs = ff_est;
            sram = sram_est;
        } else if target_total > 0 && raw_sum != target_total {
            let scale = (target_total as f64) / (raw_sum as f64);
            comb = ((comb as f64) * scale).round() as u32;
            ffs = ((ffs as f64) * scale).round() as u32;
            pio = ((pio as f64) * scale).round() as u32;
            sram = target_total.saturating_sub(comb.saturating_add(ffs).saturating_add(pio));
        }

        Self {
            comb_cells: comb,
            ff_cells: ffs,
            pio_ctrl_cells: pio,
            sram_rom_cells: sram,
            total_cells: target_total,
            budget_limit,
        }
    }

    /// Map macro cell counts sequentially into the 8×4 = 32 Tiny Tapeout tiles (1,000 cells/tile).
    pub fn build_tile_map(&self) -> [[TileAllocation; TINY_TAPEOUT_COLS]; TINY_TAPEOUT_ROWS] {
        let mut grid = [[TileAllocation {
            kind: Some(MacroKind::Free),
            fill: 0.0,
        }; TINY_TAPEOUT_COLS]; TINY_TAPEOUT_ROWS];

        let per_tile = (self.budget_limit as f32) / (TOTAL_TILES as f32);
        if per_tile <= 0.0 {
            return grid;
        }

        let zones = [
            (MacroKind::BitPioControl, self.pio_ctrl_cells as f32),
            (MacroKind::InstructionSram, self.sram_rom_cells as f32),
            (MacroKind::FlipFlops, self.ff_cells as f32),
            (MacroKind::Combinational, self.comb_cells as f32),
        ];

        let mut tile_cursor = 0usize;
        for (kind, mut remaining_cells) in zones {
            while remaining_cells > 0.5 && tile_cursor < TOTAL_TILES {
                let row = tile_cursor / TINY_TAPEOUT_COLS;
                let col = tile_cursor % TINY_TAPEOUT_COLS;
                let fill = (remaining_cells / per_tile).clamp(0.12, 1.0);
                grid[row][col] = TileAllocation {
                    kind: Some(kind),
                    fill,
                };
                remaining_cells -= per_tile;
                tile_cursor += 1;
            }
        }

        grid
    }

    pub fn used_tiles(&self) -> f32 {
        if self.budget_limit == 0 {
            return 0.0;
        }
        (self.total_cells as f32) / ((self.budget_limit as f32) / (TOTAL_TILES as f32))
    }
}

struct ProtocolBadgeSpec {
    level_id: &'static str,
    label: &'static str,
    is_core: bool,
}

const PROTOCOL_SPECS: &[ProtocolBadgeSpec] = &[
    // Required Core Protocols (must share the SAME hardware NetlistHash)
    ProtocolBadgeSpec {
        level_id: "6.07",
        label: "UART TX/RX",
        is_core: true,
    },
    ProtocolBadgeSpec {
        level_id: "6.08",
        label: "SPI Mode 0-3",
        is_core: true,
    },
    ProtocolBadgeSpec {
        level_id: "6.09",
        label: "I2C Open-Drain",
        is_core: true,
    },
    ProtocolBadgeSpec {
        level_id: "6.10",
        label: "Mystery Proto",
        is_core: true,
    },
    // Stretch Boss Protocols
    ProtocolBadgeSpec {
        level_id: "6.S1",
        label: "PS/2",
        is_core: false,
    },
    ProtocolBadgeSpec {
        level_id: "6.S2",
        label: "JTAG",
        is_core: false,
    },
    ProtocolBadgeSpec {
        level_id: "6.S3",
        label: "CAN",
        is_core: false,
    },
    ProtocolBadgeSpec {
        level_id: "6.S4",
        label: "USB-LS",
        is_core: false,
    },
    ProtocolBadgeSpec {
        level_id: "6.S5",
        label: "10M Eth",
        is_core: false,
    },
];

/// Which advanced sections are expanded (all collapsed on open).
#[derive(Default)]
struct AsicUiState {
    open: [bool; 3],
}

const SECTION_LOCK: usize = 0;
const SECTION_PROTOCOLS: usize = 1;
const SECTION_EXPORT: usize = 2;

/// `32000` → `"32,000"`.
fn thousands(n: u32) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Flat status chip: tinted fill + text, symbol first so state is never color-only.
fn chip(label: impl Into<SharedString>, color: u32) -> Div {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(8.0))
        .py(px(3.0))
        .rounded(px(4.0))
        .bg(theme::rgba_hex(color, 0.16))
        .text_size(px(theme::T11))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(color))
        .child(label.into())
}

/// Render the chip-on-silicon modal body (the modal frame itself lives in `app.rs`).
pub fn render(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let ui = window.use_keyed_state("bitlevel-asic-die", cx, |_, _| AsicUiState::default());
    let open = ui.read(cx).open;

    let metrics = &app.controller.cell_metrics;
    let budget = SiliconMacroBudget::compute(app.controller.netlist.as_ref(), metrics);
    let tile_map = budget.build_tile_map();
    let over_budget = !metrics.fits_budget();

    let close_btn = div()
        .id("asic-close-btn")
        .flex()
        .items_center()
        .justify_center()
        .size(px(30.0))
        .rounded(px(4.0))
        .cursor_pointer()
        .text_size(px(theme::T15))
        .text_color(rgb(theme::INK_2))
        .hover(|s| s.bg(rgb(theme::STEEL_600)))
        .active(|s| s.bg(rgb(theme::STEEL_700)))
        .tooltip(|window, cx| {
            gpui_kit::component::tooltip::Tooltip::new("Close (Esc)").build(window, cx)
        })
        .child("×")
        .on_click(cx.listener(|app, _, _, cx| {
            app.active_popout = None;
            app.show_asic_floorplan = false;
            cx.notify();
        }));

    let header = div()
        .h_flex()
        .justify_between()
        .flex_shrink_0()
        .h(px(52.0))
        .pl_5()
        .pr_3()
        .child(
            div()
                .h_flex()
                .gap_3()
                .child(
                    div()
                        .text_size(px(theme::T15))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::INK))
                        .child("Your chip on silicon"),
                )
                .child(if over_budget {
                    chip("× Too big to fit", theme::DANGER)
                } else {
                    chip("✓ Fits", theme::SIG_ONE)
                }),
        )
        .child(close_btn);

    let intro = div()
        .text_size(px(theme::T13))
        .line_height(px(19.0))
        .text_color(rgb(theme::INK_2))
        .child(
            "This is the real silicon your design gets on a Tiny Tapeout chip: 8 × 4 tiles, \
             about 1 mm², room for about 32,000 standard cells. Every gate you build uses cells, \
             so your design has to fit.",
        );

    let mut body = div()
        .id("asic-floorplan-scroll")
        .v_flex()
        .flex_1()
        .min_h_0()
        .gap_4()
        .px_5()
        .pt_1()
        .pb_5()
        .overflow_y_scroll()
        .child(intro)
        .child(render_die(&budget, tile_map, over_budget))
        .child(render_budget(metrics, &budget, over_budget));

    let sections: [(usize, &str, &str, Option<Div>, Div); 3] = [
        (
            SECTION_LOCK,
            "One design, every protocol",
            "Your final chip speaks UART, SPI and I2C on the same hardware; only the firmware changes.",
            Some(lock_chip(app)),
            render_lock_body(app),
        ),
        (
            SECTION_PROTOCOLS,
            "Protocol checklist",
            "Clear each protocol mission on that one locked design.",
            Some(protocols_chip(app)),
            render_protocols_body(app),
        ),
        (
            SECTION_EXPORT,
            "Export for Tiny Tapeout",
            "Save the Verilog, test and config files a real shuttle needs to make your chip.",
            None,
            render_export_body(cx),
        ),
    ];
    for (idx, title, line, status, content) in sections {
        let ui_toggle = ui.clone();
        let is_open = open[idx];
        body = body.child(
            div()
                .v_flex()
                .rounded(px(6.0))
                .bg(rgb(theme::STEEL_700))
                .child(
                    div()
                        .id(SharedString::from(format!("asic-section-{idx}")))
                        .h_flex()
                        .gap_3()
                        .px_4()
                        .py_3()
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(theme::STEEL_600)))
                        .child(
                            div()
                                .w(px(12.0))
                                .flex_shrink_0()
                                .text_size(px(theme::T11))
                                .text_color(rgb(theme::INK_3))
                                .child(if is_open { "▾" } else { "▸" }),
                        )
                        .child(
                            div()
                                .v_flex()
                                .gap(px(2.0))
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(px(theme::T13))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme::INK))
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .text_size(px(theme::T13))
                                        .text_color(rgb(theme::INK_3))
                                        .child(line),
                                ),
                        )
                        .children(status)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            ui_toggle.update(cx, |st, _| st.open[idx] = !st.open[idx]);
                            cx.notify();
                        })),
                )
                .when(is_open, |d| d.child(content.px_4().pb_4().pl(px(44.0)))),
        );
    }

    div()
        .v_flex()
        .size_full()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .bg(rgb(theme::STEEL_800))
        .child(header)
        .child(body.overflow_y_scrollbar())
        .into_any_element()
}

fn render_die(
    budget: &SiliconMacroBudget,
    tile_map: [[TileAllocation; TINY_TAPEOUT_COLS]; TINY_TAPEOUT_ROWS],
    over_budget: bool,
) -> Div {
    let die_canvas = canvas(
        move |_bounds, _window, _cx| {},
        move |bounds, _prepaint, window, _cx| {
            paint_silicon_die(bounds, &tile_map, over_budget, window);
        },
    )
    .w_full()
    .h(px(250.0));

    let free = budget.budget_limit.saturating_sub(budget.total_cells);
    let legend = div()
        .h_flex()
        .flex_wrap()
        .gap_x_5()
        .gap_y_1()
        .child(legend_item("Logic gates", budget.comb_cells, CAT_COMB))
        .child(legend_item("Flip-flops", budget.ff_cells, CAT_FF))
        .child(legend_item("BitPIO", budget.pio_ctrl_cells, CAT_PIO))
        .child(legend_item("Memory", budget.sram_rom_cells, CAT_SRAM))
        .child(legend_item("Free", free, DIE_FREE));

    div()
        .v_flex()
        .gap_2()
        .child(div().w_full().rounded(px(6.0)).overflow_hidden().child(die_canvas))
        .child(legend)
        .child(
            div()
                .text_size(px(theme::T11))
                .text_color(rgb(theme::INK_3))
                .child(
                    "Gold pads are the pins: 8 in (top), 8 out (bottom), 8 two-way (right), \
                     clock / reset / enable (left).",
                ),
        )
}

/// Paint the die: flat substrate, gold pin pads, and 8 × 4 tiles filled by category.
fn paint_silicon_die(
    bounds: Bounds<Pixels>,
    tile_map: &[[TileAllocation; TINY_TAPEOUT_COLS]; TINY_TAPEOUT_ROWS],
    over_budget: bool,
    window: &mut Window,
) {
    let x0 = f32::from(bounds.origin.x);
    let y0 = f32::from(bounds.origin.y);
    let w = f32::from(bounds.size.width).max(40.0);
    let h = f32::from(bounds.size.height).max(40.0);

    window.paint_quad(fill(bounds, rgb(theme::STEEL_950)));

    let pad_x = 22.0f32;
    let pad_y = 18.0f32;
    let core = Bounds {
        origin: point(px(x0 + pad_x), px(y0 + pad_y)),
        size: size(px(w - pad_x * 2.0), px(h - pad_y * 2.0)),
    };
    let (core_x, core_y) = (x0 + pad_x, y0 + pad_y);
    let (core_w, core_h) = (w - pad_x * 2.0, h - pad_y * 2.0);
    window.paint_quad(fill(core, rgb(DIE_CORE)));
    if over_budget {
        // The one meaningful outline: the die edge turns red when the design overflows it.
        window.paint_quad(outline(core, rgb(theme::DANGER), BorderStyle::Solid));
    }

    let pad = |window: &mut Window, cx: f32, cy: f32, pw: f32, ph: f32| {
        window.paint_quad(fill(
            Bounds::new(point(px(cx - pw * 0.5), px(cy - ph * 0.5)), size(px(pw), px(ph))),
            theme::rgba_hex(DIE_PAD, 0.85),
        ));
    };
    for i in 0..8 {
        let px_c = core_x + core_w / 8.0 * (i as f32 + 0.5);
        pad(window, px_c, y0 + pad_y * 0.5, 12.0, 6.0);
        pad(window, px_c, y0 + h - pad_y * 0.5, 12.0, 6.0);
        let py_c = core_y + core_h / 8.0 * (i as f32 + 0.5);
        pad(window, x0 + w - pad_x * 0.5, py_c, 6.0, 10.0);
    }
    for i in 0..3 {
        let py_c = core_y + core_h / 3.0 * (i as f32 + 0.5);
        pad(window, x0 + pad_x * 0.5, py_c, 6.0, 10.0);
    }

    let inset = 8.0f32;
    let gap = 4.0f32;
    let gx = core_x + inset;
    let gy = core_y + inset;
    let tile_w = (core_w - inset * 2.0 - gap * (TINY_TAPEOUT_COLS as f32 - 1.0))
        / TINY_TAPEOUT_COLS as f32;
    let tile_h = (core_h - inset * 2.0 - gap * (TINY_TAPEOUT_ROWS as f32 - 1.0))
        / TINY_TAPEOUT_ROWS as f32;

    for (row, tile_row) in tile_map.iter().enumerate() {
        for (col, alloc) in tile_row.iter().enumerate() {
            let tx = gx + col as f32 * (tile_w + gap);
            let ty = gy + row as f32 * (tile_h + gap);
            let tile = Bounds::new(point(px(tx), px(ty)), size(px(tile_w), px(tile_h)));
            window.paint_quad(quad(
                tile,
                px(3.0),
                rgb(DIE_FREE),
                px(0.0),
                transparent_black(),
                BorderStyle::Solid,
            ));

            if alloc.fill > 0.01
                && let Some(kind) = alloc.kind
                && kind != MacroKind::Free
            {
                // Tiles fill bottom-up with the share of their 1,000 cells in use.
                let fill_h = (tile_h * alloc.fill.clamp(0.1, 1.0)).max(3.0);
                let color = if over_budget {
                    theme::DANGER
                } else {
                    kind.color_hex()
                };
                window.paint_quad(quad(
                    Bounds::new(point(px(tx), px(ty + tile_h - fill_h)), size(px(tile_w), px(fill_h))),
                    px(3.0),
                    rgb(color),
                    px(0.0),
                    transparent_black(),
                    BorderStyle::Solid,
                ));
            }
        }
    }
}

fn legend_item(label: &'static str, cells: u32, color_hex: u32) -> Div {
    div()
        .h_flex()
        .gap(px(6.0))
        .child(div().size(px(10.0)).rounded(px(2.0)).bg(rgb(color_hex)))
        .child(
            div()
                .text_size(px(theme::T13))
                .text_color(rgb(if cells == 0 { theme::INK_3 } else { theme::INK_2 }))
                .child(label),
        )
        .child(
            div()
                .font_family(theme::FONT_MONO)
                .text_size(px(theme::T11))
                .text_color(rgb(theme::INK_3))
                .child(thousands(cells)),
        )
}

/// Budget readout directly under the die: "x of 32,000 cells (y%)" + a stacked bar by category.
fn render_budget(metrics: &CellMetrics, budget: &SiliconMacroBudget, over_budget: bool) -> Div {
    let pct = metrics.budget_percent();
    let limit = budget.budget_limit.max(1) as f32;
    let used_tiles = budget.used_tiles();
    let area_mm2 = (used_tiles / TOTAL_TILES as f32).min(2.0);

    let segments: Vec<(u32, u32)> = if over_budget {
        vec![(budget.budget_limit, theme::DANGER)]
    } else {
        [
            (budget.comb_cells, CAT_COMB),
            (budget.ff_cells, CAT_FF),
            (budget.pio_ctrl_cells, CAT_PIO),
            (budget.sram_rom_cells, CAT_SRAM),
        ]
        .into_iter()
        .filter(|(c, _)| *c > 0)
        .collect()
    };

    div()
        .v_flex()
        .gap_2()
        .child(
            div()
                .h_flex()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .h_flex()
                        .gap_2()
                        .child(
                            div()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(theme::T15))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(if over_budget { theme::DANGER } else { theme::INK }))
                                .child(format!(
                                    "{} of {} cells",
                                    thousands(metrics.standard_cells),
                                    thousands(budget.budget_limit)
                                )),
                        )
                        .child(
                            div()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(theme::T13))
                                .text_color(rgb(theme::INK_3))
                                .child(format!("({pct:.1}%)")),
                        ),
                )
                .child(
                    div()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(theme::T11))
                        .text_color(rgb(theme::INK_3))
                        .child(format!("{used_tiles:.1} of {TOTAL_TILES} tiles · ≈ {area_mm2:.2} mm²")),
                ),
        )
        .child(
            div()
                .h_flex()
                .gap(px(2.0))
                .w_full()
                .h(px(10.0))
                .rounded(px(3.0))
                .bg(rgb(theme::STEEL_700))
                .overflow_hidden()
                .children(segments.into_iter().map(|(cells, color)| {
                    div()
                        .h_full()
                        .w(relative((cells as f32 / limit).clamp(0.004, 1.0)))
                        .bg(rgb(color))
                })),
        )
}

fn lock_chip(app: &BitLevelApp) -> Div {
    let locked = app
        .controller
        .save_bundle
        .progress
        .netlist_group_hashes
        .get(CAPSTONE_NETLIST_GROUP)
        .copied();
    match (locked, app.controller.netlist_hash) {
        (Some(l), Some(live)) if l == live => chip("✓ Locked, matches", theme::SIG_ONE),
        (Some(_), Some(_)) => chip("× Design changed", theme::DANGER),
        (Some(_), None) => chip("● Locked", theme::AMBER),
        (None, Some(_)) => chip("○ Not locked yet", theme::INK_2),
        (None, None) => chip("○ Nothing built yet", theme::INK_3),
    }
}

fn render_lock_body(app: &BitLevelApp) -> Div {
    let locked = app
        .controller
        .save_bundle
        .progress
        .netlist_group_hashes
        .get(CAPSTONE_NETLIST_GROUP)
        .copied();
    let live = app.controller.netlist_hash;
    let row = |label: &'static str, value: String| {
        div()
            .h_flex()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .text_size(px(theme::T13))
                    .text_color(rgb(theme::INK_3))
                    .child(label),
            )
            .child(
                div()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(theme::T13))
                    .text_color(rgb(theme::INK))
                    .child(value),
            )
    };
    let fmt = |h: Option<_>| -> String {
        h.map_or_else(
            || "–".to_string(),
            |h: bitlevel_core::NetlistHash| format!("0x{}", &h.to_hex()[..12]),
        )
    };
    div()
        .v_flex()
        .gap_1p5()
        .child(row("Locked design fingerprint", fmt(locked)))
        .child(row("Current design fingerprint", fmt(live)))
        .child(
            div()
                .text_size(px(theme::T11))
                .text_color(rgb(theme::INK_3))
                .child("The first protocol you clear locks the fingerprint; later ones must match it."),
        )
}

fn cleared(app: &BitLevelApp, id: &str) -> bool {
    app.controller
        .save_bundle
        .progress
        .completions
        .get(&LevelId::new(id))
        .is_some_and(|c| c.cleared)
}

fn protocols_chip(app: &BitLevelApp) -> Div {
    let done = PROTOCOL_SPECS
        .iter()
        .filter(|s| s.is_core && cleared(app, s.level_id))
        .count();
    chip(
        format!("{done} of 4"),
        if done == 4 { theme::SIG_ONE } else { theme::INK_2 },
    )
}

fn render_protocols_body(app: &BitLevelApp) -> Div {
    let active = app.controller.active_level_id.0.clone();
    let pill = |spec: &ProtocolBadgeSpec| {
        let done = cleared(app, spec.level_id);
        let here = active == spec.level_id;
        let (prefix, bg, fg) = if done {
            ("✓ ", theme::rgba_hex(theme::SIG_ONE, 0.16), theme::SIG_ONE)
        } else if here {
            ("▶ ", theme::rgba_hex(theme::AMBER, 0.18), theme::AMBER)
        } else {
            ("○ ", rgb(theme::STEEL_600), theme::INK_2)
        };
        div()
            .flex_shrink_0()
            .whitespace_nowrap()
            .px_2()
            .py(px(3.0))
            .rounded(px(4.0))
            .bg(bg)
            .text_size(px(theme::T13))
            .text_color(rgb(fg))
            .child(format!("{prefix}{}", spec.label))
    };
    let group = |title: &'static str, core: bool| {
        div()
            .v_flex()
            .gap_1p5()
            .child(
                div()
                    .text_size(px(theme::T11))
                    .text_color(rgb(theme::INK_3))
                    .child(title),
            )
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .gap_1p5()
                    .children(PROTOCOL_SPECS.iter().filter(|s| s.is_core == core).map(pill)),
            )
    };
    div()
        .v_flex()
        .gap_3()
        .child(group("Required", true))
        .child(group("Bonus", false))
}

fn render_export_body(cx: &mut Context<BitLevelApp>) -> Div {
    let last_dir = LAST_EXPORT_DIR.with(|c| c.borrow().clone());
    div()
        .v_flex()
        .gap_2()
        .child(
            div()
                .h_flex()
                .gap_3()
                .child(
                    div()
                        .id("asic-export-tt-bundle")
                        .flex_shrink_0()
                        .px_3()
                        .py(px(6.0))
                        .rounded(px(4.0))
                        .cursor_pointer()
                        .bg(rgb(theme::STEEL_500))
                        .hover(|s| s.bg(rgb(theme::STEEL_RIM_HI)))
                        .active(|s| s.bg(rgb(theme::STEEL_600)))
                        .text_size(px(theme::T13))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme::INK))
                        .child("Export bundle")
                        .on_click(cx.listener(|app, _, _, cx| {
                            match app.controller.export_tiny_tapeout(None) {
                                Ok(path) => {
                                    LAST_EXPORT_DIR.with(|c| *c.borrow_mut() = Some(path.clone()));
                                    app.set_status(
                                        format!("Exported Tiny Tapeout bundle to {}", path.display()),
                                        false,
                                        cx,
                                    );
                                }
                                Err(err) => app.set_status(err, true, cx),
                            }
                        })),
                )
                .child(
                    div()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(theme::T11))
                        .text_color(rgb(theme::INK_3))
                        .child("tt_um_bitlevel_asic.v · test.py · info.yaml"),
                ),
        )
        .when_some(last_dir, |d, dir| {
            d.child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(theme::T11))
                    .text_color(rgb(theme::SIG_ONE))
                    .child(format!("✓ Saved to {}", dir.display())),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitlevel_core::PortDef;
    use std::collections::BTreeMap;

    #[::core::prelude::v1::test]
    fn floorplan_budget_distributes_across_32_tiles() {
        let mut nl = Netlist::new("tt_um_bitlevel_asic");
        nl.add_port(PortDef::input("clk", 1));
        nl.add_cell(
            "u_pio",
            CellKind::BitPioCore {
                core_index: 0,
                sm_count: 2,
                fifo_depth: 8,
            },
            16,
            BTreeMap::new(),
            BTreeMap::new(),
        );
        let metrics = CellMetrics::estimate_from_netlist(&nl);
        let budget = SiliconMacroBudget::compute(Some(&nl), &metrics);

        assert_eq!(budget.total_cells, metrics.standard_cells);
        assert!(budget.pio_ctrl_cells > 0);
        assert!(budget.ff_cells > 0);
        assert!(budget.sram_rom_cells > 0);
        assert!(budget.used_tiles() > 0.0 && budget.used_tiles() < 32.0);

        let map = budget.build_tile_map();
        let non_free = map
            .iter()
            .flatten()
            .filter(|t| t.kind != Some(MacroKind::Free) && t.fill > 0.0)
            .count();
        assert!(non_free >= 3);
    }

    #[::core::prelude::v1::test]
    fn protocol_checklist_covers_core_and_stretch() {
        let core_count = PROTOCOL_SPECS.iter().filter(|p| p.is_core).count();
        let stretch_count = PROTOCOL_SPECS.iter().filter(|p| !p.is_core).count();
        assert_eq!(core_count, 4);
        assert_eq!(stretch_count, 5);
    }
}
