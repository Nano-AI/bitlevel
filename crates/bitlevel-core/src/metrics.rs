//! Area, gate count, propagation delay, and IHP 130nm / Tiny Tapeout 32K standard-cell metrics.

use crate::netlist::{CellKind, Netlist};
use serde::{Deserialize, Serialize};

/// Tiny Tapeout 8x4 tile ASIC standard-cell ceiling modeled in Tier 6.
pub const TINY_TAPEOUT_CELL_BUDGET: u32 = 32_000;
/// Columns in the Tiny Tapeout 8x4 floorplan visualization.
pub const TINY_TAPEOUT_COLS: usize = 8;
/// Rows in the Tiny Tapeout 8x4 floorplan visualization.
pub const TINY_TAPEOUT_ROWS: usize = 4;

/// Engineering quality metrics calculated from a schematic or synthesized Verilog netlist.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CellMetrics {
    /// NAND2-equivalent gate count (primary metric for Tiers 1–2).
    pub gate_count: u32,
    /// Estimated critical-path propagation delay in normalized gate levels (ps-scaled proxy).
    pub propagation_delay: u32,
    /// Estimated IHP 130nm / Tiny Tapeout standard-cell count (primary metric for Tiers 3–6).
    pub standard_cells: u32,
    /// Total sequential flip-flop bits (`DFF` / `DLATCH`).
    pub flip_flops: u32,
    /// Total on-chip SRAM / ROM storage in bytes.
    pub sram_bytes: u32,
    /// Target ASIC cell ceiling (defaults to 32,000 for Tier 6).
    pub budget_limit: u32,
    /// Estimated occupancy (`0.0..=1.0`) per tile on the 8x4 Tiny Tapeout floorplan grid.
    pub tile_occupancy: [[f32; TINY_TAPEOUT_COLS]; TINY_TAPEOUT_ROWS],
}

impl Default for CellMetrics {
    fn default() -> Self {
        Self {
            gate_count: 0,
            propagation_delay: 0,
            standard_cells: 0,
            flip_flops: 0,
            sram_bytes: 0,
            budget_limit: TINY_TAPEOUT_CELL_BUDGET,
            tile_occupancy: [[0.0; TINY_TAPEOUT_COLS]; TINY_TAPEOUT_ROWS],
        }
    }
}

impl CellMetrics {
    /// Percentage of the ASIC standard-cell budget consumed (`0.0..=100.0+`).
    pub fn budget_percent(&self) -> f32 {
        if self.budget_limit == 0 {
            return 0.0;
        }
        (self.standard_cells as f32 / self.budget_limit as f32) * 100.0
    }

    /// Returns `true` if `standard_cells <= budget_limit`.
    pub const fn fits_budget(&self) -> bool {
        self.standard_cells <= self.budget_limit
    }

    /// Estimate realistic NAND2-eq gates, standard cells, FFs, SRAM bytes, and critical path
    /// delay directly from a canonical [`Netlist`].
    pub fn estimate_from_netlist(netlist: &Netlist) -> Self {
        let mut metrics = Self::default();
        let mut max_depth: u32 = 0;

        for cell in &netlist.cells {
            let w = cell.width.max(1) as u32;
            let (gates, std_cells, delay, ffs, sram) = match &cell.kind {
                CellKind::Nand | CellKind::Nor => (w, w, 1, 0, 0),
                CellKind::Not | CellKind::Buf | CellKind::PullUp | CellKind::PullDown => {
                    (w, w, 1, 0, 0)
                }
                CellKind::And | CellKind::Or => (2 * w, w, 2, 0, 0),
                CellKind::Xor | CellKind::Xnor => (4 * w, 2 * w, 3, 0, 0),
                CellKind::TriBuf => (2 * w, 2 * w, 2, 0, 0),
                CellKind::Const(_) | CellKind::Split { .. } | CellKind::Concat => (0, 0, 0, 0, 0),
                CellKind::Mux { select_bits } => {
                    let ways = 1u32 << (*select_bits).min(8);
                    let g = (ways.saturating_sub(1)) * 3 * w;
                    let sc = (ways.saturating_sub(1)) * 2 * w;
                    (g, sc, (*select_bits as u32).max(1) * 2, 0, 0)
                }
                CellKind::Add | CellKind::Sub => (5 * w, 4 * w, 2 * w, 0, 0),
                CellKind::Mul => (6 * w * w, 5 * w * w, 3 * w, 0, 0),
                CellKind::Div | CellKind::DivU | CellKind::Rem | CellKind::RemU => {
                    (8 * w * w, 6 * w * w, 4 * w, 0, 0)
                }
                CellKind::Shl | CellKind::Shr | CellKind::Sar => {
                    let stages = (w as f32).log2().ceil().max(1.0) as u32;
                    (3 * w * stages, 2 * w * stages, 2 * stages, 0, 0)
                }
                CellKind::Eq | CellKind::Lt | CellKind::Ltu => (4 * w, 3 * w, w.min(16), 0, 0),
                CellKind::Dff { .. } => (6 * w, 5 * w, 1, w, 0),
                CellKind::Dlatch => (4 * w, 3 * w, 1, w, 0),
                CellKind::Sram { depth, width } => {
                    let bytes = ((*depth * *width).div_ceil(8)) as u32;
                    let est_cells = (*depth as u32).saturating_mul(*width as u32) * 3;
                    (est_cells, est_cells, 4, (*depth * *width) as u32, bytes)
                }
                CellKind::Rom { width, data } => {
                    let bytes = ((data.len() * *width).div_ceil(8)) as u32;
                    let est_cells = (data.len() as u32).saturating_mul(*width as u32) / 2;
                    (est_cells, est_cells.max(4), 3, 0, bytes)
                }
                CellKind::CustomInst { .. } => (8 * w, 6 * w, 3, 0, 0),
                CellKind::Bl16Core { pipelined } => {
                    if *pipelined {
                        (4_200, 3_600, 14, 512, 0)
                    } else {
                        (2_900, 2_400, 26, 256, 0)
                    }
                }
                CellKind::BitPioCore {
                    sm_count,
                    fifo_depth,
                    ..
                } => {
                    let sms = (*sm_count).max(1) as u32;
                    let fifo = (*fifo_depth).max(4) as u32;
                    let cells = sms * (1_800 + fifo * 48);
                    let ffs = sms * (160 + fifo * 16);
                    (cells, cells, 10, ffs, sms * fifo * 4)
                }
            };

            metrics.gate_count = metrics.gate_count.saturating_add(gates);
            metrics.standard_cells = metrics.standard_cells.saturating_add(std_cells);
            metrics.flip_flops = metrics.flip_flops.saturating_add(ffs);
            metrics.sram_bytes = metrics.sram_bytes.saturating_add(sram);
            max_depth = max_depth.max(delay);
        }

        // Approximate combinational path depth when multiple cells exist
        if !netlist.cells.is_empty() {
            metrics.propagation_delay = max_depth.max(1);
        }

        // Distribute standard-cell footprint across the 8x4 Tiny Tapeout tile grid (1,000 cells/tile)
        let mut remaining = metrics.standard_cells as f32;
        let per_tile = (metrics.budget_limit as f32) / ((TINY_TAPEOUT_ROWS * TINY_TAPEOUT_COLS) as f32);
        for row in 0..TINY_TAPEOUT_ROWS {
            for col in 0..TINY_TAPEOUT_COLS {
                if remaining <= 0.0 {
                    metrics.tile_occupancy[row][col] = 0.0;
                } else {
                    let fill = (remaining / per_tile).min(1.0);
                    metrics.tile_occupancy[row][col] = fill;
                    remaining -= per_tile;
                }
            }
        }

        metrics
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netlist::PortDef;
    use std::collections::BTreeMap;

    #[test]
    fn metrics_estimate_tracks_cells_and_budget() {
        let mut nl = Netlist::new("pio_top");
        nl.add_port(PortDef::input("clk", 1));
        nl.add_cell(
            "pio0",
            CellKind::BitPioCore {
                core_index: 0,
                sm_count: 2,
                fifo_depth: 8,
            },
            16,
            BTreeMap::new(),
            BTreeMap::new(),
        );
        let m = CellMetrics::estimate_from_netlist(&nl);
        assert!(m.standard_cells > 0);
        assert!(m.fits_budget());
        assert!(m.budget_percent() < 50.0);
        assert!(m.tile_occupancy[0][0] > 0.9);
    }
}
