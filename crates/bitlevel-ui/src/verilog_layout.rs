//! Verilog → hardware layout engine (Phase 6 contract stub).
//!
//! The verilog worktree replaces the body of [`netlist_to_schematic`] with the layered placement
//! and track routing pipeline. Every type below is the shared contract: the controller stores a
//! [`SynthLayout`], the canvas paints its `graph`, and the editor links lines through `node_lines`.

use bitlevel_core::{CellId, NetId, Netlist, NodeId, PinId, SchematicGraph};
use bitlevel_sim::ComponentLibrary;
use std::collections::BTreeMap;

/// Tunables for the layered layout.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutOptions {
    /// Horizontal gap between node columns, in world units.
    pub column_gap: f32,
    /// Vertical gap between stacked nodes, in world units.
    pub row_gap: f32,
    /// Show word-level cells (`ADD` as one chip) instead of the gate-lowered netlist.
    pub word_level: bool,
    /// Above this many display cells the layout groups cells and sets `truncated`.
    pub max_cells: usize,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        Self {
            column_gap: 112.0,
            row_gap: 32.0,
            word_level: true,
            max_cells: 300,
        }
    }
}

/// A laid-out schematic plus the maps that tie it back to the netlist and the source.
#[derive(Debug, Clone, Default)]
pub struct SynthLayout {
    pub graph: SchematicGraph,
    pub cell_to_node: BTreeMap<CellId, NodeId>,
    pub node_to_cell: BTreeMap<NodeId, CellId>,
    pub port_to_node: BTreeMap<String, NodeId>,
    pub pin_to_net: BTreeMap<PinId, NetId>,
    pub stable_keys: BTreeMap<NodeId, u64>,
    /// Source line range per node (1-based, inclusive).
    pub node_lines: BTreeMap<NodeId, (u32, u32)>,
    pub truncated: bool,
}

/// Why a layout could not be produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutError {
    Unimplemented,
    Empty,
    TooLarge { cells: usize },
    Unsupported(String),
}

/// Lay out `nl` as a schematic, reusing node positions from `prev` where stable keys match.
pub fn netlist_to_schematic(
    nl: &Netlist,
    lib: &ComponentLibrary,
    prev: Option<&SynthLayout>,
    opts: &LayoutOptions,
) -> Result<SynthLayout, LayoutError> {
    let _ = (nl, lib, prev, opts);
    Err(LayoutError::Unimplemented)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn defaults_match_contract_and_stub_reports_unimplemented() {
        let opts = LayoutOptions::default();
        assert_eq!(opts.column_gap, 112.0);
        assert_eq!(opts.row_gap, 32.0);
        assert!(opts.word_level);
        assert_eq!(opts.max_cells, 300);

        let nl = Netlist::default();
        let lib = ComponentLibrary::new();
        assert_eq!(
            netlist_to_schematic(&nl, &lib, None, &opts).unwrap_err(),
            LayoutError::Unimplemented
        );
    }
}
