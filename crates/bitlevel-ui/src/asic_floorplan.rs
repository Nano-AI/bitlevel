//! Tiny Tapeout IHP 130nm 8×4 Silicon Die Floorplan Visualizer (`canvas(...)`),
//! 32,000 Standard-Cell Budget Gauge, Single-Netlist Multi-Protocol Lock Card
//! (Jane Street ASIC rule), and One-Click Tiny Tapeout Bundle Exporter.
//!
//! Phase 3B UI module contract: keep `pub fn render(app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>) -> AnyElement`.

use crate::app::BitLevelApp;
use crate::theme;
use bitlevel_core::{
    CellKind, CellMetrics, LevelId, Netlist, TINY_TAPEOUT_CELL_BUDGET, TINY_TAPEOUT_COLS,
    TINY_TAPEOUT_ROWS,
};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::cell::RefCell;
use std::path::PathBuf;

const CAPSTONE_NETLIST_GROUP: &str = "asic_capstone_v1";
const TOTAL_TILES: usize = TINY_TAPEOUT_COLS * TINY_TAPEOUT_ROWS; // 32 tiles

// Silicon die palette (IHP 130nm EDA aesthetic)
const DIE_COMB_CYAN: u32 = 0x38BDF8;
const DIE_FF_EMERALD: u32 = 0x22C55E;
const DIE_PIO_AMBER: u32 = 0xF59E0B;
const DIE_SRAM_VIOLET: u32 = 0xA855F7;
const DIE_FREE_SILICON: u32 = 0x101520;
const DIE_SUBSTRATE: u32 = 0x0A0E17;
const DIE_PAD_GOLD: u32 = 0xEAB308;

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
            Self::Combinational => DIE_COMB_CYAN,
            Self::FlipFlops => DIE_FF_EMERALD,
            Self::BitPioControl => DIE_PIO_AMBER,
            Self::InstructionSram => DIE_SRAM_VIOLET,
            Self::Free => DIE_FREE_SILICON,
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
                        // Split BitPIO macro realistically across control/FIFOs, FFs, and IRAM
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

        // Reconcile against canonical `metrics.standard_cells` so the floorplan always matches
        // the exact cell gauge (even when only metrics are populated).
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

        // Lay out deterministic silicon macro zones across the 32 tiles:
        // BitPIO Control -> Instruction SRAM -> Flip-Flops -> Combinational Logic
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

/// Render the Tiny Tapeout 8×4 Silicon Die Floorplan, 32K Budget Gauge,
/// Single-Netlist Multi-Protocol Lock Card, and One-Click Bundle Exporter.
pub fn render(
    app: &mut BitLevelApp,
    _window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let metrics = &app.controller.cell_metrics;
    let budget = SiliconMacroBudget::compute(app.controller.netlist.as_ref(), metrics);
    let tile_map = budget.build_tile_map();
    let over_budget = !metrics.fits_budget();

    let header = theme::section_header("TINY TAPEOUT ASIC — IHP 130nm (8×4 DIE)").child(
        theme::badge(
            if over_budget {
                "OVER BUDGET"
            } else {
                "SILICON-READY"
            },
            if over_budget {
                rgb(theme::DANGER)
            } else {
                rgb(theme::SUCCESS)
            },
        ),
    );

    let die_card = render_die_floorplan_card(&budget, tile_map, over_budget);
    let budget_card = render_cell_budget_gauge(metrics, &budget);
    let lock_card = render_single_netlist_lock_card(app);
    let export_card = render_export_card(cx);

    div()
        .v_flex()
        .size_full()
        .overflow_hidden()
        .bg(rgb(theme::BG_PANEL))
        .border_t_1()
        .border_color(rgb(theme::BORDER_SUBTLE))
        .child(header)
        .child(
            div()
                .id("asic-floorplan-scroll")
                .v_flex()
                .flex_1()
                .min_h(px(0.0))
                .gap_2()
                .p_2()
                .overflow_y_scroll()
                .child(die_card)
                .child(budget_card)
                .child(lock_card)
                .child(export_card),
        )
        .into_any_element()
}

fn render_die_floorplan_card(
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
    .h(px(172.0));

    let legend = div()
        .h_flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_1()
        .child(legend_chip("Comb", budget.comb_cells, DIE_COMB_CYAN))
        .child(legend_chip("FFs", budget.ff_cells, DIE_FF_EMERALD))
        .child(legend_chip("BitPIO", budget.pio_ctrl_cells, DIE_PIO_AMBER))
        .child(legend_chip("SRAM", budget.sram_rom_cells, DIE_SRAM_VIOLET))
        .child(legend_chip(
            "Free",
            budget.budget_limit.saturating_sub(budget.total_cells),
            DIE_FREE_SILICON,
        ));

    theme::card()
        .p_2()
        .gap(px(5.0))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .font_family("Menlo")
                .text_xs()
                .child(
                    div()
                        .text_color(rgb(DIE_COMB_CYAN))
                        .child("▲ ui_in[0..7]"),
                )
                .child(
                    div()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child("1.0 mm² • 32 tiles"),
                )
                .child(
                    div()
                        .text_color(rgb(DIE_SRAM_VIOLET))
                        .child("uio[0..7] ▶"),
                ),
        )
        .child(
            div()
                .w_full()
                .rounded_sm()
                .overflow_hidden()
                .border_1()
                .border_color(if over_budget {
                    rgb(theme::DANGER)
                } else {
                    rgb(theme::BORDER_DEFAULT)
                })
                .child(die_canvas),
        )
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .font_family("Menlo")
                .text_xs()
                .child(
                    div()
                        .text_color(rgb(DIE_PAD_GOLD))
                        .child("◀ clk / rst_n / ena"),
                )
                .child(
                    div()
                        .text_color(rgb(DIE_FF_EMERALD))
                        .child("▼ uo_out[0..7]"),
                ),
        )
        .child(legend)
}

/// Low-level GPUI vector painter for the 8×4 Tiny Tapeout silicon die and bond-pad ring.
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

    // 1. Dark silicon wafer substrate
    window.paint_quad(fill(bounds, rgb(DIE_SUBSTRATE)));

    // 2. Pad-ring geometry margins
    let pad_margin_x = 18.0f32;
    let pad_margin_y = 16.0f32;
    let core_x = x0 + pad_margin_x;
    let core_y = y0 + pad_margin_y;
    let core_w = (w - pad_margin_x * 2.0).max(24.0);
    let core_h = (h - pad_margin_y * 2.0).max(24.0);

    let core_bounds = Bounds {
        origin: point(px(core_x), px(core_y)),
        size: size(px(core_w), px(core_h)),
    };

    // Power / seal ring around the 8×4 macro core
    window.paint_quad(fill(core_bounds, rgb(0x0D131F)));
    window.paint_quad(outline(
        core_bounds,
        if over_budget {
            rgb(theme::DANGER)
        } else {
            rgb(0x2A3B55)
        },
        BorderStyle::Solid,
    ));

    // 3. Bond-pad pin headers on all 4 sides
    // Top edge: ui_in[0..7] (8 cyan/gold bond pads)
    let top_step = core_w / 8.0;
    for i in 0..8 {
        let px_center = core_x + top_step * (i as f32 + 0.5);
        let pad = Bounds {
            origin: point(px(px_center - 5.0), px(y0 + 3.0)),
            size: size(px(10.0), px(7.0)),
        };
        let trace = Bounds {
            origin: point(px(px_center - 1.0), px(y0 + 10.0)),
            size: size(px(2.0), px(6.0)),
        };
        window.paint_quad(fill(pad, rgb(DIE_COMB_CYAN)));
        window.paint_quad(outline(pad, rgb(DIE_PAD_GOLD), BorderStyle::Solid));
        window.paint_quad(fill(trace, rgb(0x334155)));
    }

    // Bottom edge: uo_out[0..7] (8 emerald/gold bond pads)
    for i in 0..8 {
        let px_center = core_x + top_step * (i as f32 + 0.5);
        let pad = Bounds {
            origin: point(px(px_center - 5.0), px(y0 + h - 10.0)),
            size: size(px(10.0), px(7.0)),
        };
        let trace = Bounds {
            origin: point(px(px_center - 1.0), px(core_y + core_h)),
            size: size(px(2.0), px(6.0)),
        };
        window.paint_quad(fill(pad, rgb(DIE_FF_EMERALD)));
        window.paint_quad(outline(pad, rgb(DIE_PAD_GOLD), BorderStyle::Solid));
        window.paint_quad(fill(trace, rgb(0x334155)));
    }

    // Right edge: uio[0..7] (8 violet bidirectional bond pads)
    let side_step = core_h / 8.0;
    for i in 0..8 {
        let py_center = core_y + side_step * (i as f32 + 0.5);
        let pad = Bounds {
            origin: point(px(x0 + w - 11.0), px(py_center - 3.5)),
            size: size(px(8.0), px(7.0)),
        };
        let trace = Bounds {
            origin: point(px(core_x + core_w), px(py_center - 1.0)),
            size: size(px(7.0), px(2.0)),
        };
        window.paint_quad(fill(pad, rgb(DIE_SRAM_VIOLET)));
        window.paint_quad(outline(pad, rgb(DIE_PAD_GOLD), BorderStyle::Solid));
        window.paint_quad(fill(trace, rgb(0x334155)));
    }

    // Left edge: clk, rst_n, ena, VDD, GND (5 control/power pads)
    let left_colors = [
        DIE_PAD_GOLD,   // clk
        theme::DANGER,  // rst_n
        DIE_COMB_CYAN,  // ena
        DIE_FF_EMERALD, // VDD
        0x64748B,       // GND
    ];
    let left_step = core_h / (left_colors.len() as f32);
    for (i, &col) in left_colors.iter().enumerate() {
        let py_center = core_y + left_step * (i as f32 + 0.5);
        let pad = Bounds {
            origin: point(px(x0 + 3.0), px(py_center - 4.0)),
            size: size(px(8.0), px(8.0)),
        };
        let trace = Bounds {
            origin: point(px(x0 + 11.0), px(py_center - 1.0)),
            size: size(px(7.0), px(2.0)),
        };
        window.paint_quad(fill(pad, rgb(col)));
        window.paint_quad(fill(trace, rgb(0x334155)));
    }

    // 4. Inner 8 columns × 4 rows = 32 silicon standard-cell tiles
    let inset = 5.0f32;
    let gap = 3.0f32;
    let grid_x = core_x + inset;
    let grid_y = core_y + inset;
    let grid_w = (core_w - inset * 2.0).max(16.0);
    let grid_h = (core_h - inset * 2.0).max(16.0);

    let tile_w = ((grid_w - gap * (TINY_TAPEOUT_COLS as f32 - 1.0)) / TINY_TAPEOUT_COLS as f32)
        .max(4.0);
    let tile_h = ((grid_h - gap * (TINY_TAPEOUT_ROWS as f32 - 1.0)) / TINY_TAPEOUT_ROWS as f32)
        .max(4.0);

    for (row, tile_row) in tile_map.iter().enumerate() {
        for (col, alloc) in tile_row.iter().enumerate() {
            let tx = grid_x + (col as f32) * (tile_w + gap);
            let ty = grid_y + (row as f32) * (tile_h + gap);
            let tile_bounds = Bounds {
                origin: point(px(tx), px(ty)),
                size: size(px(tile_w), px(tile_h)),
            };

            // Base free-silicon tile bed
            window.paint_quad(fill(tile_bounds, rgb(DIE_FREE_SILICON)));
            window.paint_quad(outline(tile_bounds, rgb(0x1E293B), BorderStyle::Solid));

            // Proportional macro fill rising from bottom of tile (standard-cell rows)
            if alloc.fill > 0.01
                && let Some(kind) = alloc.kind
                && kind != MacroKind::Free
            {
                let fill_h = ((tile_h - 2.0) * alloc.fill.clamp(0.1, 1.0)).max(2.0);
                let fill_y = ty + tile_h - 1.0 - fill_h;
                let macro_bounds = Bounds {
                    origin: point(px(tx + 1.0), px(fill_y)),
                    size: size(px((tile_w - 2.0).max(2.0)), px(fill_h)),
                };
                let base_color = if over_budget {
                    rgb(theme::DANGER)
                } else {
                    rgb(kind.color_hex())
                };
                window.paint_quad(fill(macro_bounds, base_color));

                // Subtle top highlight stripe to suggest metal routing / standard-cell rail
                let rail_bounds = Bounds {
                    origin: point(px(tx + 1.0), px(fill_y)),
                    size: size(px((tile_w - 2.0).max(2.0)), px(1.5)),
                };
                window.paint_quad(fill(rail_bounds, rgba(0xFFFFFF44)));
            }
        }
    }
}

fn legend_chip(label: &'static str, cells: u32, color_hex: u32) -> Div {
    div()
        .h_flex()
        .items_center()
        .gap(px(4.0))
        .font_family("Menlo")
        .text_xs()
        .child(
            div()
                .size(px(8.0))
                .rounded(px(2.0))
                .bg(rgb(color_hex))
                .border_1()
                .border_color(rgb(theme::BORDER_STRONG)),
        )
        .child(
            div()
                .text_color(rgb(theme::TEXT_SECONDARY))
                .child(format!("{label}:{cells}")),
        )
}

fn render_cell_budget_gauge(metrics: &CellMetrics, budget: &SiliconMacroBudget) -> Div {
    let pct = metrics.budget_percent();
    let clamped = (pct / 100.0).clamp(0.0, 1.0);
    let fits = metrics.fits_budget();
    let bar_color = if !fits {
        rgb(theme::DANGER)
    } else if pct >= 85.0 {
        rgb(theme::WARNING)
    } else {
        rgb(theme::SUCCESS)
    };
    let used_tiles = budget.used_tiles();

    theme::card()
        .p_2()
        .gap(px(5.0))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child("32K STANDARD-CELL BUDGET"),
                )
                .child(theme::badge(
                    if fits {
                        "✓ ≤ 32,000 cells"
                    } else {
                        "✕ OVER 32,000"
                    },
                    bar_color,
                )),
        )
        .child(
            div()
                .w_full()
                .h(px(8.0))
                .rounded_full()
                .bg(rgb(theme::BG_VOID))
                .border_1()
                .border_color(rgb(theme::BORDER_SUBTLE))
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(relative(clamped))
                        .rounded_full()
                        .bg(bar_color),
                ),
        )
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .font_family("Menlo")
                .text_xs()
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme::TEXT_PRIMARY))
                        .child(format!(
                            "{} / {} ({pct:.1}%)",
                            metrics.standard_cells, budget.budget_limit
                        )),
                )
                .child(
                    div()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(format!("{used_tiles:.1} / {TOTAL_TILES} tiles")),
                ),
        )
}

fn render_single_netlist_lock_card(app: &BitLevelApp) -> Div {
    let locked_hash = app
        .controller
        .save_bundle
        .progress
        .netlist_group_hashes
        .get(CAPSTONE_NETLIST_GROUP)
        .copied();
    let live_hash = app.controller.netlist_hash;

    let (lock_status_label, lock_color, display_hash) = match (locked_hash, live_hash) {
        (Some(locked), Some(live)) if locked == live => (
            "LOCKED & MATCHED ✓",
            rgb(theme::SUCCESS),
            format!("0x{}", &locked.to_hex()[..12]),
        ),
        (Some(locked), Some(_live)) => (
            "HASH MISMATCH ⚠",
            rgb(theme::DANGER),
            format!("Locked 0x{}", &locked.to_hex()[..12]),
        ),
        (Some(locked), None) => (
            "LOCKED",
            rgb(theme::ACCENT_PRIMARY),
            format!("0x{}", &locked.to_hex()[..12]),
        ),
        (None, Some(live)) => (
            "READY TO LOCK",
            rgb(theme::WARNING),
            format!("Live 0x{}", &live.to_hex()[..12]),
        ),
        (None, None) => (
            "UNCOMPILED",
            rgb(theme::TEXT_MUTED),
            "No synthesized netlist".into(),
        ),
    };

    let completions = &app.controller.save_bundle.progress.completions;
    let active_id = &app.controller.active_level_id.0;

    let render_proto_pill = |spec: &ProtocolBadgeSpec| {
        let cleared = completions
            .get(&LevelId::new(spec.level_id))
            .is_some_and(|c| c.cleared);
        let is_active = active_id == spec.level_id;
        let (bg, border, fg, prefix) = if cleared {
            (
                rgb(theme::BG_SURFACE),
                rgb(theme::SUCCESS),
                rgb(theme::SUCCESS),
                "✓ ",
            )
        } else if is_active {
            (
                rgb(theme::BG_ACTIVE),
                rgb(theme::ACCENT_PRIMARY),
                rgb(theme::ACCENT_PRIMARY),
                "▶ ",
            )
        } else {
            (
                rgb(theme::BG_SURFACE),
                rgb(theme::BORDER_SUBTLE),
                rgb(theme::TEXT_MUTED),
                "○ ",
            )
        };

        div()
            .h_flex()
            .items_center()
            .px(px(6.0))
            .py(px(2.0))
            .rounded_sm()
            .bg(bg)
            .border_1()
            .border_color(border)
            .text_xs()
            .font_weight(if cleared || is_active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .text_color(fg)
            .child(format!("{prefix}{}", spec.label))
    };

    let core_cleared = PROTOCOL_SPECS
        .iter()
        .filter(|s| {
            s.is_core
                && completions
                    .get(&LevelId::new(s.level_id))
                    .is_some_and(|c| c.cleared)
        })
        .count();

    theme::card()
        .p_2()
        .gap(px(6.0))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child("SINGLE-NETLIST LOCK (ASIC RULE)"),
                )
                .child(theme::badge(lock_status_label, lock_color)),
        )
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .px_2()
                .py(px(3.0))
                .rounded_sm()
                .bg(rgb(theme::BG_SURFACE))
                .border_1()
                .border_color(rgb(theme::BORDER_SUBTLE))
                .font_family("Menlo")
                .text_xs()
                .child(
                    div()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child("Hardware Hash:"),
                )
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme::ACCENT_SECONDARY))
                        .child(display_hash),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::TEXT_MUTED))
                .child(format!(
                    "Required Core ({core_cleared}/4 proven on same hardware; ROM swaps allowed):"
                )),
        )
        .child(
            div()
                .h_flex()
                .flex_wrap()
                .gap(px(4.0))
                .children(
                    PROTOCOL_SPECS
                        .iter()
                        .filter(|s| s.is_core)
                        .map(render_proto_pill),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::TEXT_MUTED))
                .child("Stretch Boss Protocols:"),
        )
        .child(
            div()
                .h_flex()
                .flex_wrap()
                .gap(px(4.0))
                .children(
                    PROTOCOL_SPECS
                        .iter()
                        .filter(|s| !s.is_core)
                        .map(render_proto_pill),
                ),
        )
}

fn render_export_card(cx: &mut Context<BitLevelApp>) -> Div {
    let last_dir = LAST_EXPORT_DIR.with(|c| c.borrow().clone());

    theme::card()
        .p_2()
        .gap(px(5.0))
        .child(
            div()
                .h_flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::TEXT_SECONDARY))
                        .child("TINY TAPEOUT EXPORT"),
                )
                .child(
                    div()
                        .font_family("Menlo")
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child("IHP SG13G2"),
                ),
        )
        .child(
            theme::action_btn(
                "asic-export-tt-bundle",
                "Export Tiny Tapeout Bundle",
                Some(theme::ACCENT_PRIMARY),
            )
            .w_full()
            .py(px(6.0))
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
                .h_flex()
                .flex_wrap()
                .gap_1()
                .font_family("Menlo")
                .text_xs()
                .child(theme::icon_pill(
                    "tt_um_bitlevel_asic.v",
                    theme::BG_SURFACE,
                    theme::ACCENT_PRIMARY,
                ))
                .child(theme::icon_pill(
                    "test.py",
                    theme::BG_SURFACE,
                    theme::SUCCESS,
                ))
                .child(theme::icon_pill(
                    "info.yaml",
                    theme::BG_SURFACE,
                    theme::WARNING,
                )),
        )
        .when_some(last_dir, |card, dir| {
            card.child(
                div()
                    .px_2()
                    .py(px(3.0))
                    .rounded_sm()
                    .bg(rgb(theme::BG_SURFACE))
                    .border_1()
                    .border_color(rgb(theme::SUCCESS))
                    .font_family("Menlo")
                    .text_xs()
                    .text_color(rgb(theme::SUCCESS))
                    .child(format!("✓ Saved: {}", dir.display())),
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
