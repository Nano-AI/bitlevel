//! Verilog → hardware layout engine (`Netlist` → [`SchematicGraph`]).
//!
//! Converts any synthesized [`Netlist`] into a clean, deterministic, grid-aligned PCB schematic
//! with:
//! 1. Safe `Buf` elision (merging redundant buffer nets without collapsing distinct output ports)
//! 2. Cycle-breaking for sequential (`Dff`/`Dlatch`/`Sram`/`Rom`) and combinational feedback loops
//! 3. Longest-path topological layering (inputs on column 0, cells across middle columns, outputs
//!    on the final column)
//! 4. 4-pass alternating down/up barycenter crossing reduction (preserving port declaration order)
//! 5. 16-unit grid coordinates, guaranteed non-overlapping node bounding boxes, and stable
//!    position preservation across incremental edits via `prev: Option<&SynthLayout>`
//! 6. Left-edge interval vertical track assignment for clean orthogonal routing, with feedback
//!    arcs routed cleanly above the top row
//! 7. Bidirectional Verilog source-line ↔ hardware node linking via [`SynthLayout::apply_cell_spans`]

use crate::controller::default_geometry_for_kind;
use bitlevel_core::{
    Cell, CellId, CellKind, ComponentRef, NetId, Netlist, NodeId, PinId, PinLayout, PortDir,
    SchematicGraph, SchematicNodeKind, Span, Vec2,
};
use bitlevel_sim::ComponentLibrary;
use std::collections::{BTreeMap, HashMap, HashSet};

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
    /// Exact source span per node populated from `SynthesisResult.cell_spans`.
    pub node_to_span: BTreeMap<NodeId, Span>,
    /// Reverse index mapping 1-based Verilog source line -> synthesized schematic nodes.
    pub line_to_nodes: BTreeMap<usize, Vec<NodeId>>,
    /// Combinational / topological column depth (excluding input/output port columns).
    pub depth: usize,
    pub truncated: bool,
}

impl SynthLayout {
    /// Populate `node_lines`, `node_to_span`, and `line_to_nodes` from synthesizer `cell_spans`.
    pub fn apply_cell_spans(&mut self, cell_spans: &BTreeMap<CellId, Span>) {
        self.node_lines.clear();
        self.node_to_span.clear();
        self.line_to_nodes.clear();

        for (&node_id, &cell_id) in &self.node_to_cell {
            if let Some(&span) = cell_spans.get(&cell_id)
                && span.line >= 1
            {
                let start_line = span.line;
                let end_line = span.end_line.max(start_line);
                self.node_lines
                    .insert(node_id, (start_line as u32, end_line as u32));
                self.node_to_span.insert(node_id, span);
                for line in start_line..=end_line {
                    self.line_to_nodes.entry(line).or_default().push(node_id);
                }
            }
        }
        for nodes in self.line_to_nodes.values_mut() {
            nodes.sort_by_key(|n| n.0);
            nodes.dedup();
        }
    }

    /// Return all synthesized schematic nodes associated with a 1-based Verilog source line.
    pub fn nodes_for_line(&self, line: usize) -> &[NodeId] {
        self.line_to_nodes
            .get(&line)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    /// Return the primary 1-based Verilog source line that produced `node`, if any.
    pub fn line_for_node(&self, node: NodeId) -> Option<usize> {
        self.node_lines.get(&node).map(|&(start, _)| start as usize)
    }
}

/// Why a layout could not be produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutError {
    Unimplemented,
    Empty,
    TooLarge { cells: usize },
    Unsupported(String),
}

impl std::fmt::Display for LayoutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unimplemented => write!(f, "Verilog layout engine not yet implemented"),
            Self::Empty => write!(f, "Netlist has no ports or cells to lay out"),
            Self::TooLarge { cells } => {
                write!(f, "Netlist has {cells} cells, exceeding layout limit")
            }
            Self::Unsupported(msg) => write!(f, "Unsupported cell in netlist: {msg}"),
        }
    }
}

/// Canonical schematic pin name translation table where synthesizer pin names may differ from
/// schematic pin names.
pub fn canonical_pin_name(kind: &CellKind, raw_pin: &str, is_output: bool) -> String {
    match kind {
        CellKind::Mux { .. } => match raw_pin {
            "in0" => "d0".into(),
            "in1" => "d1".into(),
            "in2" => "d2".into(),
            "in3" => "d3".into(),
            "s" | "select" => "sel".into(),
            "out" if is_output => "y".into(),
            other => other.into(),
        },
        CellKind::Dff { .. } => match raw_pin {
            "clock" => "clk".into(),
            "reset" => "rst".into(),
            "reset_n" => "rst_n".into(),
            "ce" => "en".into(),
            "out" if is_output => "q".into(),
            other => other.into(),
        },
        CellKind::Dlatch => match raw_pin {
            "enable" | "g" | "gate" => "en".into(),
            "out" if is_output => "q".into(),
            other => other.into(),
        },
        CellKind::Not
        | CellKind::Buf
        | CellKind::And
        | CellKind::Nand
        | CellKind::Or
        | CellKind::Nor
        | CellKind::Xor
        | CellKind::Xnor
        | CellKind::Add
        | CellKind::Sub
        | CellKind::Mul
        | CellKind::Div
        | CellKind::DivU
        | CellKind::Rem
        | CellKind::RemU
        | CellKind::Shl
        | CellKind::Shr
        | CellKind::Sar
        | CellKind::Eq
        | CellKind::Lt
        | CellKind::Ltu => match raw_pin {
            "in" | "in0" if !is_output => "a".into(),
            "in1" if !is_output => "b".into(),
            "out" if is_output => "y".into(),
            other => other.into(),
        },
        CellKind::TriBuf => match raw_pin {
            "in" | "d" if !is_output => "a".into(),
            "oe" | "enable" if !is_output => "en".into(),
            "out" if is_output => "y".into(),
            other => other.into(),
        },
        CellKind::Const(_) | CellKind::PullUp | CellKind::PullDown => {
            if is_output && raw_pin == "out" {
                "y".into()
            } else {
                raw_pin.into()
            }
        }
        _ => raw_pin.into(),
    }
}

/// Lay out `nl` as a schematic and attach bidirectional source spans from `cell_spans`.
pub fn netlist_to_schematic_with_spans(
    nl: &Netlist,
    cell_spans: &BTreeMap<CellId, Span>,
    lib: &ComponentLibrary,
    prev: Option<&SynthLayout>,
    opts: &LayoutOptions,
) -> Result<SynthLayout, LayoutError> {
    let mut layout = netlist_to_schematic(nl, lib, prev, opts)?;
    layout.apply_cell_spans(cell_spans);
    Ok(layout)
}

/// Lay out `nl` as a schematic, reusing node positions from `prev` where stable keys match.
pub fn netlist_to_schematic(
    nl: &Netlist,
    lib: &ComponentLibrary,
    prev: Option<&SynthLayout>,
    opts: &LayoutOptions,
) -> Result<SynthLayout, LayoutError> {
    if nl.ports.is_empty() && nl.cells.is_empty() {
        return Err(LayoutError::Empty);
    }
    if opts.max_cells == 0 && !nl.cells.is_empty() {
        return Err(LayoutError::TooLarge {
            cells: nl.cells.len(),
        });
    }

    // -------------------------------------------------------------------------
    // 1. Safe Buf Elision via Union-Find over NetIds
    // -------------------------------------------------------------------------
    let elision = elide_buffers(nl);
    let mut active_cells: Vec<&Cell> = nl
        .cells
        .iter()
        .filter(|c| !elision.elided_cells.contains(&c.id))
        .collect();

    // Check cell cap; group submodule prefixes when exceeding `opts.max_cells`.
    let mut truncated = false;
    let grouped_blocks: Vec<GroupedSubmodule>;
    if active_cells.len() > opts.max_cells {
        let (remaining, groups) = group_submodules(&active_cells, nl, &elision);
        if !groups.is_empty() {
            active_cells = remaining;
            grouped_blocks = groups;
            truncated = true;
        } else {
            grouped_blocks = Vec::new();
            if active_cells.len() > opts.max_cells.saturating_mul(4).max(1200) {
                return Err(LayoutError::TooLarge {
                    cells: active_cells.len(),
                });
            }
            truncated = true;
        }
    } else {
        grouped_blocks = Vec::new();
    }

    // -------------------------------------------------------------------------
    // 2. Build Layout Vertices (InputPorts, Cells / Submodule Blocks, OutputPorts)
    // -------------------------------------------------------------------------
    let mut vertices: Vec<LayoutVertex> = Vec::new();
    let mut net_driver: HashMap<usize, (usize, usize)> = HashMap::new(); // canon_net -> (vertex_idx, pin_idx)
    let mut net_sinks: HashMap<usize, Vec<(usize, usize, NetId)>> = HashMap::new(); // canon_net -> [(vertex_idx, pin_idx, orig_net)]
    let mut net_preferred_name: HashMap<usize, String> = HashMap::new();

    // Seed preferred names from ports first so stable keys survive temp-net renumbering
    for port in &nl.ports {
        if let Some(&nid) = nl.port_nets.get(&port.name) {
            let root = elision.root(nid);
            net_preferred_name
                .entry(root)
                .or_insert_with(|| format!("port:{}", port.name));
        }
    }
    for net in &nl.nets {
        let root = elision.root(net.id);
        net_preferred_name
            .entry(root)
            .or_insert_with(|| net.name.clone());
    }

    // 2a. Input & InOut ports (declaration order preserved)
    for (decl_idx, port) in nl.ports.iter().enumerate() {
        let Some(&orig_net) = nl.port_nets.get(&port.name) else {
            continue;
        };
        let root = elision.root(orig_net);
        match port.dir {
            PortDir::Input => {
                let kind = SchematicNodeKind::InputPort {
                    name: port.name.clone(),
                    width: port.width.max(1),
                    key: None,
                };
                let (size, pins) = default_geometry_for_kind(&kind, lib);
                let vidx = vertices.len();
                let skey = hash_port_key("in", &port.name, port.width);
                net_driver.entry(root).or_insert((vidx, 0));
                vertices.push(LayoutVertex {
                    role: VertexRole::InputPort {
                        port_name: port.name.clone(),
                        decl_idx,
                    },
                    label: port.name.clone(),
                    kind,
                    size,
                    pins,
                    pin_orig_nets: vec![orig_net],
                    stable_key: skey,
                    is_seq_source: false,
                    is_const_source: false,
                });
            }
            PortDir::InOut => {
                let kind = SchematicNodeKind::InOutPort {
                    name: port.name.clone(),
                    width: port.width.max(1),
                    pullup: port.pullup,
                };
                let (size, pins) = default_geometry_for_kind(&kind, lib);
                let vidx = vertices.len();
                let skey = hash_port_key("inout", &port.name, port.width);
                net_driver.entry(root).or_insert((vidx, 0));
                vertices.push(LayoutVertex {
                    role: VertexRole::InputPort {
                        port_name: port.name.clone(),
                        decl_idx,
                    },
                    label: port.name.clone(),
                    kind,
                    size,
                    pins,
                    pin_orig_nets: vec![orig_net],
                    stable_key: skey,
                    is_seq_source: false,
                    is_const_source: false,
                });
            }
            PortDir::Output => {}
        }
    }

    // 2b. Active cells
    for (cell_order, cell) in active_cells.iter().enumerate() {
        let (kind, label, size, pins, pin_orig_nets) = build_cell_node(cell, nl, lib);
        let vidx = vertices.len();

        let is_seq_source = matches!(
            cell.kind,
            CellKind::Dff { .. } | CellKind::Dlatch | CellKind::Sram { .. } | CellKind::Rom { .. }
        );
        let is_const_source = matches!(
            cell.kind,
            CellKind::Const(_) | CellKind::PullUp | CellKind::PullDown
        );

        let skey = hash_cell_key(cell, &elision, &net_preferred_name);

        for (pidx, (pin, &orig_net)) in pins.iter().zip(pin_orig_nets.iter()).enumerate() {
            if orig_net == NetId(u32::MAX) {
                continue;
            }
            let root = elision.root(orig_net);
            match pin.dir {
                PortDir::Output => {
                    net_driver.entry(root).or_insert((vidx, pidx));
                }
                PortDir::Input => {
                    net_sinks.entry(root).or_default().push((vidx, pidx, orig_net));
                }
                PortDir::InOut => {
                    if let std::collections::hash_map::Entry::Vacant(e) = net_driver.entry(root) {
                        e.insert((vidx, pidx));
                    } else {
                        net_sinks.entry(root).or_default().push((vidx, pidx, orig_net));
                    }
                }
            }
        }

        vertices.push(LayoutVertex {
            role: VertexRole::Cell {
                cell_id: cell.id,
                order: cell_order,
            },
            label,
            kind,
            size,
            pins,
            pin_orig_nets,
            stable_key: skey,
            is_seq_source,
            is_const_source,
        });
    }

    // 2c. Grouped submodule blocks (when truncated)
    for (gidx, grp) in grouped_blocks.iter().enumerate() {
        let vidx = vertices.len();
        let mut pins = Vec::new();
        let mut pin_orig_nets = Vec::new();

        for &(ref pname, orig_net, width) in &grp.inputs {
            let pidx = pins.len();
            pins.push(PinLayout {
                name: pname.clone(),
                dir: PortDir::Input,
                width: width.max(1),
                offset: Vec2::new(0.0, 0.0),
            });
            pin_orig_nets.push(orig_net);
            net_sinks
                .entry(elision.root(orig_net))
                .or_default()
                .push((vidx, pidx, orig_net));
        }
        for &(ref pname, orig_net, width) in &grp.outputs {
            let pidx = pins.len();
            pins.push(PinLayout {
                name: pname.clone(),
                dir: PortDir::Output,
                width: width.max(1),
                offset: Vec2::new(0.0, 0.0),
            });
            pin_orig_nets.push(orig_net);
            net_driver
                .entry(elision.root(orig_net))
                .or_insert((vidx, pidx));
        }
        let kind = SchematicNodeKind::Primitive(CellKind::CustomInst {
            component_id: grp.prefix.clone(),
            version: 1,
        });
        let title = crate::gate_shapes::dip_ic_authoritative_title(&kind, &grp.prefix);
        let size = layout_dip_ic_geometry(&title, &mut pins);

        let skey = hash_port_key("group", &grp.prefix, grp.cell_ids.len());
        vertices.push(LayoutVertex {
            role: VertexRole::Group {
                rep_cell: grp.cell_ids[0],
                order: active_cells.len() + gidx,
            },
            label: grp.prefix.clone(),
            kind,
            size,
            pins,
            pin_orig_nets,
            stable_key: skey,
            is_seq_source: grp.has_seq,
            is_const_source: false,
        });
    }

    // 2d. Output ports (declaration order preserved)
    for (decl_idx, port) in nl.ports.iter().enumerate() {
        if port.dir != PortDir::Output {
            continue;
        }
        let Some(&orig_net) = nl.port_nets.get(&port.name) else {
            continue;
        };
        let root = elision.root(orig_net);
        let kind = SchematicNodeKind::OutputPort {
            name: port.name.clone(),
            width: port.width.max(1),
        };
        let (size, pins) = default_geometry_for_kind(&kind, lib);
        let vidx = vertices.len();
        let skey = hash_port_key("out", &port.name, port.width);
        net_sinks
            .entry(root)
            .or_default()
            .push((vidx, 0, orig_net));
        vertices.push(LayoutVertex {
            role: VertexRole::OutputPort {
                port_name: port.name.clone(),
                decl_idx,
            },
            label: port.name.clone(),
            kind,
            size,
            pins,
            pin_orig_nets: vec![orig_net],
            stable_key: skey,
            is_seq_source: false,
            is_const_source: false,
        });
    }

    // -------------------------------------------------------------------------
    // 3. Build Directed Edges & Cut Sequential + Combinational Feedback Cycles
    // -------------------------------------------------------------------------
    let mut edges: Vec<LayoutEdge> = Vec::new();
    let mut seen_sinks: HashSet<(usize, usize)> = HashSet::new();

    // Deterministic iteration over canonical nets
    let mut canon_nets: Vec<usize> = net_sinks.keys().copied().collect();
    canon_nets.sort_unstable();

    for root in canon_nets {
        let Some(&(src_v, src_p)) = net_driver.get(&root) else {
            continue;
        };
        let src_orig_net = vertices[src_v].pin_orig_nets[src_p];
        let width = nl.net(src_orig_net).map(|n| n.width).unwrap_or(1).max(1);
        let sinks = &net_sinks[&root];

        for &(dst_v, dst_p, _dst_orig_net) in sinks {
            if src_v == dst_v && src_p == dst_p {
                continue;
            }
            if !seen_sinks.insert((dst_v, dst_p)) {
                continue;
            }
            // Sequential outputs feeding into non-output-port cells are feedback edges
            let dst_is_output_port = matches!(vertices[dst_v].role, VertexRole::OutputPort { .. });
            let is_feedback = (vertices[src_v].is_seq_source && !dst_is_output_port) || src_v == dst_v;
            edges.push(LayoutEdge {
                src_v,
                src_p,
                dst_v,
                dst_p,
                canon_net: root,
                orig_net: src_orig_net,
                width,
                is_feedback,
            });
        }
    }

    // Cut any remaining combinational cycles via deterministic DFS back-edge marking
    cut_combinational_cycles(vertices.len(), &mut edges);

    // -------------------------------------------------------------------------
    // 4. Longest-Path Topological Layering
    // -------------------------------------------------------------------------
    let (layers, max_mid_layer) = assign_layers(&vertices, &edges);
    let output_layer = max_mid_layer + 1;
    let total_layers = output_layer + 1;

    let mut columns: Vec<Vec<usize>> = vec![Vec::new(); total_layers];
    for (vidx, &layer) in layers.iter().enumerate() {
        columns[layer].push(vidx);
    }

    // Initial deterministic order within each column
    for col in &mut columns {
        col.sort_by_key(|&v| vertices[v].tiebreak_key());
    }

    // -------------------------------------------------------------------------
    // 5. Barycenter Crossing Reduction (4 Alternating Down / Up Sweeps)
    // -------------------------------------------------------------------------
    reduce_crossings(&vertices, &edges, &mut columns, 4);

    // -------------------------------------------------------------------------
    // 6. Coordinates, Channel Sizing, 16-Unit Grid Snapping & Stability
    // -------------------------------------------------------------------------
    let col_widths: Vec<f32> = columns
        .iter()
        .map(|col| {
            col.iter()
                .map(|&v| vertices[v].size.x)
                .fold(0.0f32, f32::max)
        })
        .collect();

    // Count distinct nets using each inter-column gap (adjacent, skip-column, and feedback)
    let mut gap_nets: Vec<HashSet<usize>> = vec![HashSet::new(); total_layers];
    for e in &edges {
        let src_col = layers[e.src_v];
        let dst_col = layers[e.dst_v];
        if !e.is_feedback && dst_col > src_col {
            if src_col < total_layers {
                gap_nets[src_col].insert(e.canon_net);
            }
            if dst_col > src_col + 1 {
                gap_nets[dst_col - 1].insert(e.canon_net);
            }
        } else {
            if src_col < total_layers {
                gap_nets[src_col].insert(e.canon_net);
            }
            if dst_col > 0 {
                gap_nets[dst_col - 1].insert(e.canon_net);
            }
        }
    }

    let mut col_x = vec![64.0f32; total_layers];
    for c in 1..total_layers {
        let track_need = (gap_nets[c - 1].len() as f32 + 1.0) * TRACK_PITCH + CHANNEL_MARGIN * 2.0;
        let gap = opts.column_gap.max(track_need);
        col_x[c] = ceil16(col_x[c - 1] + col_widths[c - 1] + gap);
    }

    // Compute natural column heights and center each column on the tallest column
    let col_heights: Vec<f32> = columns
        .iter()
        .map(|col| {
            if col.is_empty() {
                0.0
            } else {
                let mut cursor = 0.0f32;
                for (idx, &v) in col.iter().enumerate() {
                    if idx > 0 {
                        cursor = ceil16(cursor + opts.row_gap);
                    }
                    cursor += vertices[v].size.y;
                }
                cursor
            }
        })
        .collect();
    let max_col_h = col_heights.iter().copied().fold(0.0f32, f32::max);

    let mut fresh_positions: Vec<Vec2> = vec![Vec2::new(0.0, 0.0); vertices.len()];
    for (c, col) in columns.iter().enumerate() {
        let start_y = snap16(64.0 + (max_col_h - col_heights[c]) * 0.5).max(64.0);
        let mut cursor = start_y;
        for &v in col {
            let y = ceil16(cursor);
            fresh_positions[v] = Vec2::new(col_x[c], y);
            cursor = y + vertices[v].size.y + opts.row_gap;
        }
    }

    // Apply position stability from `prev` (surviving nodes reclaim prior positions first,
    // guaranteed zero overlap and 16-unit grid alignment)
    let positions = apply_stability(&vertices, &fresh_positions, prev, opts.row_gap);

    // -------------------------------------------------------------------------
    // 7. Emit SchematicGraph Nodes & Index Maps
    // -------------------------------------------------------------------------
    let mut graph = SchematicGraph::new(if nl.module_name.is_empty() {
        "verilog_hw"
    } else {
        nl.module_name.as_str()
    });

    let mut cell_to_node: BTreeMap<CellId, NodeId> = BTreeMap::new();
    let mut node_to_cell: BTreeMap<NodeId, CellId> = BTreeMap::new();
    let mut port_to_node: BTreeMap<String, NodeId> = BTreeMap::new();
    let mut pin_to_net: BTreeMap<PinId, NetId> = BTreeMap::new();
    let mut stable_keys: BTreeMap<NodeId, u64> = BTreeMap::new();
    let mut vertex_to_node: Vec<NodeId> = Vec::with_capacity(vertices.len());

    for (vidx, v) in vertices.iter().enumerate() {
        let pos = positions[vidx];
        let nid = graph.add_node(
            v.label.clone(),
            v.kind.clone(),
            pos,
            v.size,
            v.pins.clone(),
        );
        vertex_to_node.push(nid);
        stable_keys.insert(nid, v.stable_key);

        match &v.role {
            VertexRole::InputPort { port_name, .. } | VertexRole::OutputPort { port_name, .. } => {
                port_to_node.insert(port_name.clone(), nid);
            }
            VertexRole::Cell { cell_id, .. } => {
                cell_to_node.insert(*cell_id, nid);
                node_to_cell.insert(nid, *cell_id);
            }
            VertexRole::Group { rep_cell, .. } => {
                cell_to_node.insert(*rep_cell, nid);
                node_to_cell.insert(nid, *rep_cell);
            }
        }

        for (pidx, &orig_net) in v.pin_orig_nets.iter().enumerate() {
            if orig_net != NetId(u32::MAX) {
                pin_to_net.insert(
                    PinId {
                        node: nid,
                        index: pidx as u16,
                    },
                    orig_net,
                );
            }
        }
    }

    // -------------------------------------------------------------------------
    // 8. Track-Based Orthogonal Routing (Left-Edge Interval Algorithm)
    // -------------------------------------------------------------------------
    route_wires(
        &mut graph,
        nl,
        &edges,
        &vertex_to_node,
        &layers,
        &col_x,
        &col_widths,
    );

    Ok(SynthLayout {
        graph,
        cell_to_node,
        node_to_cell,
        port_to_node,
        pin_to_net,
        stable_keys,
        node_lines: BTreeMap::new(),
        node_to_span: BTreeMap::new(),
        line_to_nodes: BTreeMap::new(),
        depth: max_mid_layer,
        truncated,
    })
}

// =============================================================================
// Internal Helpers
// =============================================================================

struct NetElision {
    parent: Vec<usize>,
    elided_cells: HashSet<CellId>,
}

impl NetElision {
    fn root(&self, id: NetId) -> usize {
        let mut x = id.0 as usize;
        if x >= self.parent.len() {
            return x;
        }
        while self.parent[x] != x {
            x = self.parent[x];
        }
        x
    }
}

fn find_mut(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

/// Elide `CellKind::Buf` cells safely without collapsing two output/inout ports or two strong
/// drivers into the same equivalence class.
fn elide_buffers(nl: &Netlist) -> NetElision {
    let n = nl.nets.len();
    let mut parent: Vec<usize> = (0..n).collect();
    let mut has_output_port = vec![false; n];
    let mut has_strong_driver = vec![false; n];

    for p in &nl.ports {
        if let Some(&nid) = nl.port_nets.get(&p.name) {
            let idx = nid.0 as usize;
            if idx < n {
                match p.dir {
                    PortDir::Input => has_strong_driver[idx] = true,
                    PortDir::Output => has_output_port[idx] = true,
                    PortDir::InOut => {
                        has_output_port[idx] = true;
                        has_strong_driver[idx] = true;
                    }
                }
            }
        }
    }

    for cell in &nl.cells {
        if matches!(cell.kind, CellKind::Buf) {
            continue;
        }
        for &out_net in cell.outputs.values() {
            let idx = out_net.0 as usize;
            if idx < n {
                has_strong_driver[idx] = true;
            }
        }
    }

    let mut elided_cells = HashSet::new();
    for cell in &nl.cells {
        if !matches!(cell.kind, CellKind::Buf) {
            continue;
        }
        let Some(&src) = cell.inputs.get("a").or_else(|| cell.inputs.values().next()) else {
            continue;
        };
        let Some(&dst) = cell.outputs.get("y").or_else(|| cell.outputs.values().next()) else {
            continue;
        };
        let si = src.0 as usize;
        let di = dst.0 as usize;
        if si >= n || di >= n {
            continue;
        }
        let sw = nl.nets[si].width;
        let dw = nl.nets[di].width;
        if sw != dw {
            continue;
        }
        let rs = find_mut(&mut parent, si);
        let rd = find_mut(&mut parent, di);
        if rs == rd {
            continue;
        }
        // Never merge two output ports (compile_schematic needs distinct net groups per output port)
        if has_output_port[rs] && has_output_port[rd] {
            continue;
        }
        // Never merge two distinct strong drivers
        if has_strong_driver[rs] && has_strong_driver[rd] {
            continue;
        }

        // Union rd -> rs so rs (driver side) stays root
        parent[rd] = rs;
        has_output_port[rs] |= has_output_port[rd];
        has_strong_driver[rs] |= has_strong_driver[rd];
        elided_cells.insert(cell.id);
    }

    // Path-compress all entries
    for i in 0..n {
        let r = find_mut(&mut parent, i);
        parent[i] = r;
    }

    NetElision {
        parent,
        elided_cells,
    }
}

struct GroupedSubmodule {
    prefix: String,
    cell_ids: Vec<CellId>,
    inputs: Vec<(String, NetId, usize)>,
    outputs: Vec<(String, NetId, usize)>,
    has_seq: bool,
}

fn is_primitive_prefix(prefix: &str) -> bool {
    matches!(
        prefix,
        "and"
            | "nand"
            | "or"
            | "nor"
            | "xor"
            | "xnor"
            | "not"
            | "buf"
            | "const"
            | "mux"
            | "add"
            | "sub"
            | "mul"
            | "shl"
            | "shr"
            | "sar"
            | "eq"
            | "lt"
            | "ltu"
            | "split"
            | "concat"
            | "dff"
            | "dlatch"
            | "tribuf"
            | "pullup"
            | "pulldown"
            | "sram"
            | "rom"
            | "u"
            | "b"
    )
}

fn group_submodules<'a>(
    cells: &[&'a Cell],
    nl: &Netlist,
    elision: &NetElision,
) -> (Vec<&'a Cell>, Vec<GroupedSubmodule>) {
    let mut by_prefix: BTreeMap<String, Vec<&'a Cell>> = BTreeMap::new();
    let mut ungrouped: Vec<&'a Cell> = Vec::new();

    for &cell in cells {
        if let Some((prefix, _rest)) = cell.name.split_once('_')
            && !prefix.is_empty()
            && !is_primitive_prefix(prefix)
        {
            by_prefix.entry(prefix.to_string()).or_default().push(cell);
        } else {
            ungrouped.push(cell);
        }
    }

    // Only collapse prefixes with >= 3 cells; return tiny groups back to ungrouped
    let mut groups = Vec::new();
    for (prefix, members) in by_prefix {
        if members.len() < 3 {
            ungrouped.extend(members);
            continue;
        }
        let mut internal_driven: HashSet<usize> = HashSet::new();
        for c in &members {
            for &out_n in c.outputs.values() {
                internal_driven.insert(elision.root(out_n));
            }
        }
        // Nets read by cells outside this group or by top-level outputs
        let member_ids: HashSet<CellId> = members.iter().map(|c| c.id).collect();
        let mut external_readers: HashSet<usize> = HashSet::new();
        for p in &nl.ports {
            if matches!(p.dir, PortDir::Output | PortDir::InOut)
                && let Some(&nid) = nl.port_nets.get(&p.name)
            {
                external_readers.insert(elision.root(nid));
            }
        }
        for c in cells {
            if !member_ids.contains(&c.id) {
                for &in_n in c.inputs.values() {
                    external_readers.insert(elision.root(in_n));
                }
            }
        }

        let mut seen_in = HashSet::new();
        let mut inputs = Vec::new();
        let mut seen_out = HashSet::new();
        let mut outputs = Vec::new();
        let mut has_seq = false;

        for c in &members {
            if matches!(
                c.kind,
                CellKind::Dff { .. } | CellKind::Dlatch | CellKind::Sram { .. } | CellKind::Rom { .. }
            ) {
                has_seq = true;
            }
            for &in_n in c.inputs.values() {
                let r = elision.root(in_n);
                if !internal_driven.contains(&r) && seen_in.insert(r) {
                    let w = nl.net(in_n).map(|n| n.width).unwrap_or(1);
                    inputs.push((format!("i{}", inputs.len()), in_n, w));
                }
            }
            for &out_n in c.outputs.values() {
                let r = elision.root(out_n);
                if external_readers.contains(&r) && seen_out.insert(r) {
                    let w = nl.net(out_n).map(|n| n.width).unwrap_or(1);
                    outputs.push((format!("o{}", outputs.len()), out_n, w));
                }
            }
        }

        groups.push(GroupedSubmodule {
            prefix,
            cell_ids: members.iter().map(|c| c.id).collect(),
            inputs,
            outputs,
            has_seq,
        });
    }

    (ungrouped, groups)
}

#[derive(Debug, Clone)]
enum VertexRole {
    InputPort { port_name: String, decl_idx: usize },
    Cell { cell_id: CellId, order: usize },
    Group { rep_cell: CellId, order: usize },
    OutputPort { port_name: String, decl_idx: usize },
}

#[derive(Debug, Clone)]
struct LayoutVertex {
    role: VertexRole,
    label: String,
    kind: SchematicNodeKind,
    size: Vec2,
    pins: Vec<PinLayout>,
    pin_orig_nets: Vec<NetId>,
    stable_key: u64,
    is_seq_source: bool,
    is_const_source: bool,
}

impl LayoutVertex {
    fn tiebreak_key(&self) -> (u8, usize) {
        match &self.role {
            VertexRole::InputPort { decl_idx, .. } => (0, *decl_idx),
            VertexRole::Cell { order, .. } => (1, *order),
            VertexRole::Group { order, .. } => (2, *order),
            VertexRole::OutputPort { decl_idx, .. } => (3, *decl_idx),
        }
    }
}

#[derive(Debug, Clone)]
struct LayoutEdge {
    src_v: usize,
    src_p: usize,
    dst_v: usize,
    dst_p: usize,
    canon_net: usize,
    orig_net: NetId,
    width: usize,
    is_feedback: bool,
}

fn net_width(nl: &Netlist, id: NetId, fallback: usize) -> usize {
    nl.net(id).map(|n| n.width).unwrap_or(fallback).max(1)
}

fn cell_display_label(cell: &Cell) -> String {
    match &cell.kind {
        CellKind::Nand => "NAND".into(),
        CellKind::And => "AND".into(),
        CellKind::Or => "OR".into(),
        CellKind::Nor => "NOR".into(),
        CellKind::Xor => "XOR".into(),
        CellKind::Xnor => "XNOR".into(),
        CellKind::Not => "NOT".into(),
        CellKind::Buf => "BUF".into(),
        CellKind::TriBuf => "TRI".into(),
        CellKind::PullUp => "VCC".into(),
        CellKind::PullDown => "GND".into(),
        CellKind::Const(v) => {
            if v.width() == 1 {
                v.to_bin_string()
            } else if let Some(n) = v.to_u64() {
                format!("0x{n:X}")
            } else {
                v.to_bin_string()
            }
        }
        CellKind::Mux { select_bits } => format!("MUX{}", 1usize << (*select_bits).min(3)),
        CellKind::Add => format!("ADD{}", cell.width),
        CellKind::Sub => format!("SUB{}", cell.width),
        CellKind::Mul => format!("MUL{}", cell.width),
        CellKind::Div => format!("DIV{}", cell.width),
        CellKind::DivU => format!("DIVU{}", cell.width),
        CellKind::Rem => format!("REM{}", cell.width),
        CellKind::RemU => format!("REMU{}", cell.width),
        CellKind::Shl => "SHL".into(),
        CellKind::Shr => "SHR".into(),
        CellKind::Sar => "SAR".into(),
        CellKind::Eq => "EQ".into(),
        CellKind::Lt => "LT".into(),
        CellKind::Ltu => "LTU".into(),
        CellKind::Split { .. } => "SPLIT".into(),
        CellKind::Concat => "CAT".into(),
        CellKind::Dff { .. } => {
            if let Some(rest) = cell.name.strip_prefix("dff_") {
                // Trim trailing `_<counter>` for clean silkscreen label (e.g. `dff_count_3` -> `REG count`)
                let stem = rest
                    .rsplit_once('_')
                    .filter(|(_, suf)| suf.chars().all(|c| c.is_ascii_digit()))
                    .map(|(s, _)| s)
                    .unwrap_or(rest);
                format!("DFF {stem}")
            } else {
                "DFF".into()
            }
        }
        CellKind::Dlatch => "LATCH".into(),
        CellKind::Sram { depth, width } => format!("RAM {depth}x{width}"),
        CellKind::Rom { width, .. } => format!("ROM x{width}"),
        CellKind::CustomInst { component_id, .. } => component_id.clone(),
        CellKind::Bl16Core { .. } => "BL-16".into(),
        CellKind::BitPioCore { .. } => "BitPIO".into(),
    }
}

/// Vertical routing track spacing (world units) in inter-column channels.
const TRACK_PITCH: f32 = 12.0;
/// Clearance kept between chip edges and the nearest routing track (world units).
const CHANNEL_MARGIN: f32 = 20.0;
/// Reserved top header strip height on synthesized DIP ICs (`y = 0..24`).
const DIP_HEADER_H: f32 = 24.0;
/// Vertical pitch between consecutive pin rows on synthesized DIP ICs.
const DIP_PIN_PITCH: f32 = 20.0;

/// Compute pin label display width in world units for DIP IC sizing.
fn dip_pin_label_width(pin: &PinLayout) -> f32 {
    let width_chars = if pin.width > 1 {
        2 + pin.width.to_string().len()
    } else {
        0
    };
    let chars = pin.name.chars().count() + width_chars;
    let clk_extra = if pin.name.eq_ignore_ascii_case("clk") {
        8.0
    } else {
        0.0
    };
    (chars as f32) * 6.4 + clk_extra
}

/// Lay out a DIP IC with a dedicated header strip above pin row 0 (`y >= 32`) and compute a
/// minimum width from `max_left_pin_width + max_right_pin_width + center_gap` and `title_width`.
fn layout_dip_ic_geometry(title: &str, pins: &mut [PinLayout]) -> Vec2 {
    let left_indices: Vec<usize> = pins
        .iter()
        .enumerate()
        .filter(|(_, p)| p.dir != PortDir::Output)
        .map(|(i, _)| i)
        .collect();
    let right_indices: Vec<usize> = pins
        .iter()
        .enumerate()
        .filter(|(_, p)| p.dir == PortDir::Output)
        .map(|(i, _)| i)
        .collect();

    let first_y = DIP_HEADER_H + 8.0; // 32.0: clean gap below 24-unit header
    let rows = left_indices.len().max(right_indices.len()).max(1);
    let h = ceil16(first_y + (rows.saturating_sub(1) as f32) * DIP_PIN_PITCH + 16.0);

    let max_left_w = left_indices
        .iter()
        .map(|&i| dip_pin_label_width(&pins[i]))
        .fold(0.0_f32, f32::max);
    let max_right_w = right_indices
        .iter()
        .map(|&i| dip_pin_label_width(&pins[i]))
        .fold(0.0_f32, f32::max);
    let title_w = (title.chars().count() as f32) * 7.6 + 22.0;
    let inset_each_side = 11.0;
    let center_gap = 12.0;
    let w = ceil16(
        (inset_each_side * 2.0 + max_left_w + max_right_w + center_gap)
            .max(title_w)
            .max(80.0),
    );

    for (row, &idx) in left_indices.iter().enumerate() {
        pins[idx].offset = Vec2::new(0.0, first_y + (row as f32) * DIP_PIN_PITCH);
    }
    for (row, &idx) in right_indices.iter().enumerate() {
        let y = if right_indices.len() == 1 && left_indices.len() >= 2 {
            first_y + ((left_indices.len() - 1) as f32 * 0.5) * DIP_PIN_PITCH
        } else {
            first_y + (row as f32) * DIP_PIN_PITCH
        };
        pins[idx].offset = Vec2::new(w, y);
    }
    Vec2::new(w, h)
}

/// Build the schematic node kind, label, size, pin layouts, and matching original `NetId`s for `cell`.
///
/// Uses [`default_geometry_for_kind`] as the canonical baseline and adapts widths/dynamic pin lists
/// (for multi-bit buses, `Split`, `Concat`, `Dff`, `Sram`, `CustomInst`) so `compile_schematic`
/// round-trips with zero bus-width errors.
fn build_cell_node(
    cell: &Cell,
    nl: &Netlist,
    lib: &ComponentLibrary,
) -> (SchematicNodeKind, String, Vec2, Vec<PinLayout>, Vec<NetId>) {
    let label = cell_display_label(cell);

    // Canonicalize pin maps through our explicit translation table
    let mut norm_in: BTreeMap<String, NetId> = BTreeMap::new();
    for (k, &v) in &cell.inputs {
        norm_in.insert(canonical_pin_name(&cell.kind, k, false), v);
    }
    let mut norm_out: BTreeMap<String, NetId> = BTreeMap::new();
    for (k, &v) in &cell.outputs {
        norm_out.insert(canonical_pin_name(&cell.kind, k, true), v);
    }

    // Special compact bus taps: Split & Concat (8px wide per §6.2)
    if let CellKind::Split { ranges } = &cell.kind {
        let count = ranges.len().max(cell.outputs.len()).max(1);
        let h = ((count as f32) * 16.0 + 16.0).max(32.0);
        let w = 8.0;
        let mut pins = Vec::new();
        let mut nets = Vec::new();

        let in_net = norm_in
            .get("a")
            .or_else(|| norm_in.values().next())
            .copied()
            .unwrap_or(NetId(u32::MAX));
        pins.push(PinLayout {
            name: "a".into(),
            dir: PortDir::Input,
            width: if in_net != NetId(u32::MAX) {
                net_width(nl, in_net, cell.width)
            } else {
                cell.width
            },
            offset: Vec2::new(0.0, h * 0.5),
        });
        nets.push(in_net);

        for i in 0..count {
            let pname = format!("y{i}");
            let out_net = norm_out.get(&pname).copied().unwrap_or(NetId(u32::MAX));
            let pw = if out_net != NetId(u32::MAX) {
                net_width(nl, out_net, 1)
            } else if let Some(&(hi, lo)) = ranges.get(i) {
                hi.saturating_sub(lo) + 1
            } else {
                1
            };
            pins.push(PinLayout {
                name: pname,
                dir: PortDir::Output,
                width: pw,
                offset: Vec2::new(w, 12.0 + (i as f32) * 16.0),
            });
            nets.push(out_net);
        }
        return (
            SchematicNodeKind::Primitive(cell.kind.clone()),
            label,
            Vec2::new(w, h),
            pins,
            nets,
        );
    }

    if matches!(cell.kind, CellKind::Concat) {
        let count = norm_in.len().max(1);
        let h = ((count as f32) * 16.0 + 16.0).max(32.0);
        let w = 8.0;
        let mut pins = Vec::new();
        let mut nets = Vec::new();

        for (i, (pname, &in_net)) in norm_in.iter().enumerate() {
            pins.push(PinLayout {
                name: pname.clone(),
                dir: PortDir::Input,
                width: net_width(nl, in_net, 1),
                offset: Vec2::new(0.0, 12.0 + (i as f32) * 16.0),
            });
            nets.push(in_net);
        }
        let out_net = norm_out
            .get("y")
            .or_else(|| norm_out.values().next())
            .copied()
            .unwrap_or(NetId(u32::MAX));
        pins.push(PinLayout {
            name: "y".into(),
            dir: PortDir::Output,
            width: if out_net != NetId(u32::MAX) {
                net_width(nl, out_net, cell.width)
            } else {
                cell.width
            },
            offset: Vec2::new(w, h * 0.5),
        });
        nets.push(out_net);
        return (
            SchematicNodeKind::Primitive(cell.kind.clone()),
            label,
            Vec2::new(w, h),
            pins,
            nets,
        );
    }

    // Registered custom component in library -> SchematicNodeKind::CustomComponent
    if let CellKind::CustomInst {
        component_id,
        version,
    } = &cell.kind
    {
        let comp_ref = ComponentRef::new(component_id.clone(), *version);
        if lib.get(&comp_ref).is_some() {
            let kind = SchematicNodeKind::CustomComponent(comp_ref);
            let (size, mut pins) = default_geometry_for_kind(&kind, lib);
            let mut nets = Vec::with_capacity(pins.len());
            for pin in &mut pins {
                let net_opt = match pin.dir {
                    PortDir::Input => norm_in.get(&pin.name).copied(),
                    PortDir::Output => norm_out.get(&pin.name).copied(),
                    PortDir::InOut => norm_in
                        .get(&pin.name)
                        .or_else(|| norm_out.get(&pin.name))
                        .copied(),
                };
                if let Some(nid) = net_opt {
                    pin.width = net_width(nl, nid, pin.width);
                    nets.push(nid);
                } else {
                    nets.push(NetId(u32::MAX));
                }
            }
            return (kind, label, size, pins, nets);
        }
    }

    // Dynamic DIP blocks (Sram, Rom, Bl16Core, BitPioCore, unregistered CustomInst)
    if matches!(
        cell.kind,
        CellKind::Sram { .. }
            | CellKind::Rom { .. }
            | CellKind::Bl16Core { .. }
            | CellKind::BitPioCore { .. }
            | CellKind::CustomInst { .. }
    ) {
        let mut pins = Vec::new();
        let mut nets = Vec::new();
        for (pname, &nid) in &norm_in {
            pins.push(PinLayout {
                name: pname.clone(),
                dir: PortDir::Input,
                width: net_width(nl, nid, 1),
                offset: Vec2::new(0.0, 0.0),
            });
            nets.push(nid);
        }
        for (pname, &nid) in &norm_out {
            pins.push(PinLayout {
                name: pname.clone(),
                dir: PortDir::Output,
                width: net_width(nl, nid, 1),
                offset: Vec2::new(0.0, 0.0),
            });
            nets.push(nid);
        }
        let kind = SchematicNodeKind::Primitive(cell.kind.clone());
        let title = crate::gate_shapes::dip_ic_authoritative_title(&kind, &label);
        let size = layout_dip_ic_geometry(&title, &mut pins);
        return (
            kind,
            label,
            size,
            pins,
            nets,
        );
    }

    // Standard primitives: start from `default_geometry_for_kind` and match widths/extra pins
    let kind = SchematicNodeKind::Primitive(cell.kind.clone());
    let (mut size, mut pins) = default_geometry_for_kind(&kind, lib);
    let mut nets = Vec::with_capacity(pins.len());
    let mut matched_in: HashSet<String> = HashSet::new();
    let mut matched_out: HashSet<String> = HashSet::new();

    for pin in &mut pins {
        let net_opt = match pin.dir {
            PortDir::Input => norm_in.get(&pin.name).copied(),
            PortDir::Output => norm_out.get(&pin.name).copied(),
            PortDir::InOut => norm_in
                .get(&pin.name)
                .or_else(|| norm_out.get(&pin.name))
                .copied(),
        };
        if let Some(nid) = net_opt {
            pin.width = net_width(nl, nid, cell.width);
            nets.push(nid);
            match pin.dir {
                PortDir::Input => {
                    matched_in.insert(pin.name.clone());
                }
                PortDir::Output => {
                    matched_out.insert(pin.name.clone());
                }
                PortDir::InOut => {
                    matched_in.insert(pin.name.clone());
                    matched_out.insert(pin.name.clone());
                }
            }
        } else {
            nets.push(NetId(u32::MAX));
        }
    }

    // Append any extra cell pins not in the default template (e.g., `Add.cout`, `Dff.en`, `Dff.q_n`)
    let mut extra_in_y = size.y + 8.0;
    for (pname, &nid) in &norm_in {
        if !matched_in.contains(pname) {
            pins.push(PinLayout {
                name: pname.clone(),
                dir: PortDir::Input,
                width: net_width(nl, nid, 1),
                offset: Vec2::new(0.0, extra_in_y),
            });
            nets.push(nid);
            extra_in_y += 16.0;
            size.y = size.y.max(extra_in_y);
        }
    }
    let mut extra_out_y = size.y + 8.0;
    for (pname, &nid) in &norm_out {
        if !matched_out.contains(pname) {
            pins.push(PinLayout {
                name: pname.clone(),
                dir: PortDir::Output,
                width: net_width(nl, nid, 1),
                offset: Vec2::new(size.x, extra_out_y),
            });
            nets.push(nid);
            extra_out_y += 16.0;
            size.y = size.y.max(extra_out_y);
        }
    }

    // Drop unconnected optional pins on DFF (like unused `rst`) so compile_schematic has zero
    // spurious nets while keeping `d`, `clk`, `q` always present.
    if matches!(cell.kind, CellKind::Dff { .. }) {
        let mut kept_pins = Vec::with_capacity(pins.len());
        let mut kept_nets = Vec::with_capacity(nets.len());
        for (pin, nid) in pins.into_iter().zip(nets) {
            if pin.dir == PortDir::Input && pin.name == "rst" && nid == NetId(u32::MAX) {
                continue;
            }
            kept_pins.push(pin);
            kept_nets.push(nid);
        }
        pins = kept_pins;
        nets = kept_nets;
    }

    // Reserve dedicated header strip and pin-label clearance on every synthesized DIP IC.
    if crate::gate_shapes::classify_silhouette(&kind)
        == crate::gate_shapes::HardwareSilhouetteKind::DipIc
    {
        let title = crate::gate_shapes::dip_ic_authoritative_title(&kind, &label);
        size = layout_dip_ic_geometry(&title, &mut pins);
    }

    (kind, label, size, pins, nets)
}

/// Mark back-edges in any remaining combinational cycle as `is_feedback = true` using iterative DFS.
fn cut_combinational_cycles(num_vertices: usize, edges: &mut [LayoutEdge]) {
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); num_vertices];
    for (eidx, e) in edges.iter().enumerate() {
        if !e.is_feedback {
            adj[e.src_v].push(eidx);
        }
    }

    // 0 = unvisited, 1 = on recursion stack, 2 = finished
    let mut color = vec![0u8; num_vertices];
    for start in 0..num_vertices {
        if color[start] != 0 {
            continue;
        }
        let mut stack: Vec<(usize, usize)> = vec![(start, 0)];
        color[start] = 1;
        while let Some((u, next_i)) = stack.last_mut() {
            let u_val = *u;
            if *next_i < adj[u_val].len() {
                let eidx = adj[u_val][*next_i];
                *next_i += 1;
                if edges[eidx].is_feedback {
                    continue;
                }
                let v = edges[eidx].dst_v;
                match color[v] {
                    0 => {
                        color[v] = 1;
                        stack.push((v, 0));
                    }
                    1 => {
                        // Back-edge discovered: cut cycle here
                        edges[eidx].is_feedback = true;
                    }
                    _ => {}
                }
            } else {
                color[u_val] = 2;
                stack.pop();
            }
        }
    }
}

/// Assign longest-path topological layers:
/// - InputPorts / InOutPorts -> layer 0
/// - Middle cells -> `1..=max_mid_layer` (longest path from inputs / sources)
/// - OutputPorts -> `max_mid_layer + 1`
fn assign_layers(vertices: &[LayoutVertex], edges: &[LayoutEdge]) -> (Vec<usize>, usize) {
    let n = vertices.len();
    let mut in_deg = vec![0usize; n];
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];

    for e in edges {
        if e.is_feedback {
            continue;
        }
        // Output ports are always pinned to the final column, so skip outgoing/incoming for DAG depth
        if matches!(vertices[e.dst_v].role, VertexRole::OutputPort { .. }) {
            continue;
        }
        adj[e.src_v].push(e.dst_v);
        in_deg[e.dst_v] += 1;
    }

    let mut layer = vec![0usize; n];
    let mut queue = std::collections::VecDeque::new();
    for v in 0..n {
        if matches!(vertices[v].role, VertexRole::OutputPort { .. }) {
            continue;
        }
        if in_deg[v] == 0 {
            layer[v] = match vertices[v].role {
                VertexRole::InputPort { .. } => 0,
                _ => 1,
            };
            queue.push_back(v);
        }
    }

    while let Some(u) = queue.pop_front() {
        let next_layer = layer[u] + 1;
        for &v in &adj[u] {
            if next_layer > layer[v] {
                layer[v] = next_layer;
            }
            in_deg[v] -= 1;
            if in_deg[v] == 0 {
                queue.push_back(v);
            }
        }
    }

    // Place constant/rail cells right before their earliest consumer when safe so wires stay short
    for v in 0..n {
        if vertices[v].is_const_source && !adj[v].is_empty() {
            let min_dst = adj[v].iter().map(|&d| layer[d]).min().unwrap_or(2);
            if min_dst >= 2 {
                layer[v] = min_dst - 1;
            }
        }
    }

    let mut max_mid = 0usize;
    for (v, &l) in layer.iter().enumerate() {
        if !matches!(vertices[v].role, VertexRole::OutputPort { .. }) {
            max_mid = max_mid.max(l);
        }
    }

    // Pin all OutputPorts to `max_mid + 1`
    let out_layer = max_mid + 1;
    for (v, vert) in vertices.iter().enumerate() {
        if matches!(vert.role, VertexRole::OutputPort { .. }) {
            layer[v] = out_layer;
        }
    }

    (layer, max_mid)
}

/// 4 alternating down/up barycenter sweeps to reduce wire crossings while keeping port
/// declaration order as tiebreaker.
fn reduce_crossings(
    vertices: &[LayoutVertex],
    edges: &[LayoutEdge],
    columns: &mut [Vec<usize>],
    sweeps: usize,
) {
    let n = vertices.len();
    let mut preds: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut succs: Vec<Vec<usize>> = vec![Vec::new(); n];

    for e in edges {
        if !e.is_feedback {
            preds[e.dst_v].push(e.src_v);
            succs[e.src_v].push(e.dst_v);
        }
    }

    let mut pos_in_col = vec![0usize; n];
    let update_positions = |cols: &[Vec<usize>], pos: &mut [usize]| {
        for col in cols {
            for (idx, &v) in col.iter().enumerate() {
                pos[v] = idx;
            }
        }
    };
    update_positions(columns, &mut pos_in_col);

    let num_cols = columns.len();
    if num_cols <= 2 {
        return;
    }

    for pass in 0..sweeps {
        let forward = pass % 2 == 0;
        let col_range: Vec<usize> = if forward {
            (1..num_cols.saturating_sub(1)).collect()
        } else {
            (1..num_cols.saturating_sub(1)).rev().collect()
        };

        for c in col_range {
            let neighbors = if forward { &preds } else { &succs };
            let mut scored: Vec<(f32, (u8, usize), usize)> = columns[c]
                .iter()
                .map(|&v| {
                    let nb = &neighbors[v];
                    let bary = if nb.is_empty() {
                        pos_in_col[v] as f32
                    } else {
                        let sum: usize = nb.iter().map(|&u| pos_in_col[u]).sum();
                        sum as f32 / nb.len() as f32
                    };
                    (bary, vertices[v].tiebreak_key(), v)
                })
                .collect();

            scored.sort_by(|a, b| {
                a.0.partial_cmp(&b.0)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.1.cmp(&b.1))
            });
            columns[c] = scored.into_iter().map(|(_, _, v)| v).collect();
            for (idx, &v) in columns[c].iter().enumerate() {
                pos_in_col[v] = idx;
            }
        }
    }
}

/// Reuse previous positions for surviving nodes (matched by `stable_key`) whenever they don't
/// collide, and resolve any collision for newly introduced nodes while keeping all origins snapped
/// to the 16-unit grid.
fn apply_stability(
    vertices: &[LayoutVertex],
    fresh: &[Vec2],
    prev: Option<&SynthLayout>,
    row_gap: f32,
) -> Vec<Vec2> {
    let mut prev_by_key: HashMap<u64, Vec<Vec2>> = HashMap::new();
    if let Some(prev_layout) = prev {
        for node in &prev_layout.graph.nodes {
            if let Some(&key) = prev_layout.stable_keys.get(&node.id) {
                prev_by_key.entry(key).or_default().push(node.position);
            }
        }
    }

    let mut placed_rects: Vec<(Vec2, Vec2)> = Vec::with_capacity(vertices.len());
    let mut final_pos: Vec<Option<Vec2>> = vec![None; vertices.len()];
    let pad = 8.0f32;

    // Pass 1: let surviving nodes reclaim their prior positions first
    if !prev_by_key.is_empty() {
        for (vidx, v) in vertices.iter().enumerate() {
            if let Some(candidates) = prev_by_key.get_mut(&v.stable_key)
                && !candidates.is_empty()
            {
                let mut prev_p = snap16_vec(candidates.remove(0));
                // Outputs always sit in the current last column: when an edit adds logic depth,
                // an output reclaiming its old x would leave new gates drawn past it (and over
                // the on-board machine). Keep only its row.
                if matches!(v.role, VertexRole::OutputPort { .. }) {
                    prev_p.x = snap16_vec(fresh[vidx]).x;
                }
                if !rects_collide(prev_p, v.size, &placed_rects, pad) {
                    final_pos[vidx] = Some(prev_p);
                    placed_rects.push((prev_p, v.size));
                }
            }
        }
    }

    // Pass 2: place all remaining (new or collided) nodes at fresh positions, shifting down on
    // any collision with reclaimed nodes so zero overlaps ever occur.
    for (vidx, v) in vertices.iter().enumerate() {
        if final_pos[vidx].is_some() {
            continue;
        }
        let mut candidate = snap16_vec(fresh[vidx]);
        let mut guard = 0usize;
        while let Some(blocking_bottom) = colliding_bottom(candidate, v.size, &placed_rects, pad) {
            candidate.y = ceil16(blocking_bottom + row_gap.max(16.0));
            guard += 1;
            if guard > 512 {
                break;
            }
        }
        final_pos[vidx] = Some(candidate);
        placed_rects.push((candidate, v.size));
    }

    final_pos
        .into_iter()
        .map(|p| p.unwrap_or(Vec2::new(64.0, 64.0)))
        .collect()
}

fn rects_collide(pos: Vec2, size: Vec2, existing: &[(Vec2, Vec2)], pad: f32) -> bool {
    colliding_bottom(pos, size, existing, pad).is_some()
}

fn colliding_bottom(pos: Vec2, size: Vec2, existing: &[(Vec2, Vec2)], pad: f32) -> Option<f32> {
    let ax0 = pos.x - pad;
    let ay0 = pos.y - pad;
    let ax1 = pos.x + size.x + pad;
    let ay1 = pos.y + size.y + pad;

    for &(ep, es) in existing {
        let bx0 = ep.x;
        let by0 = ep.y;
        let bx1 = ep.x + es.x;
        let by1 = ep.y + es.y;
        if ax0 < bx1 && ax1 > bx0 && ay0 < by1 && ay1 > by0 {
            return Some(by1);
        }
    }
    None
}

#[derive(Clone, Copy)]
struct NodeBox {
    id: NodeId,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

fn horiz_clear(
    y: f32,
    x_a: f32,
    x_b: f32,
    nodes: &[NodeBox],
    skip_a: NodeId,
    skip_b: NodeId,
    pad: f32,
) -> bool {
    let x0 = x_a.min(x_b);
    let x1 = x_a.max(x_b);
    if x1 - x0 <= 1.0 {
        return true;
    }
    !nodes.iter().any(|n| {
        n.id != skip_a
            && n.id != skip_b
            && x1 > n.x0 - pad
            && x0 < n.x1 + pad
            && y >= n.y0 - pad
            && y <= n.y1 + pad
    })
}

fn vert_clear(
    x: f32,
    y_a: f32,
    y_b: f32,
    nodes: &[NodeBox],
    skip_a: NodeId,
    skip_b: NodeId,
    pad: f32,
) -> bool {
    let y0 = y_a.min(y_b);
    let y1 = y_a.max(y_b);
    if y1 - y0 <= 1.0 {
        return true;
    }
    !nodes.iter().any(|n| {
        n.id != skip_a
            && n.id != skip_b
            && x >= n.x0 - pad
            && x <= n.x1 + pad
            && y1 > n.y0 - pad
            && y0 < n.y1 + pad
    })
}

/// Choose a clear horizontal channel Y between `x_a` and `x_b` that avoids every node rect and
/// staggers away from already-used horizontal runs in the same X span.
#[allow(clippy::too_many_arguments)]
fn pick_clear_channel_y(
    x_a: f32,
    x_b: f32,
    src_y: f32,
    dst_y: f32,
    y_min: f32,
    y_max: f32,
    nodes: &[NodeBox],
    skip_a: NodeId,
    skip_b: NodeId,
    used_horiz: &mut Vec<(f32, f32, f32)>,
    prefer_outer: bool,
) -> f32 {
    let x_lo = x_a.min(x_b);
    let x_hi = x_a.max(x_b);

    let mut intervals: Vec<(f32, f32)> = nodes
        .iter()
        .filter(|n| x_hi > n.x0 - 4.0 && x_lo < n.x1 + 4.0)
        .map(|n| (n.y0 - 8.0, n.y1 + 8.0))
        .collect();
    intervals.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut merged: Vec<(f32, f32)> = Vec::new();
    for (lo, hi) in intervals {
        if let Some(last) = merged.last_mut()
            && lo <= last.1
        {
            last.1 = last.1.max(hi);
            continue;
        }
        merged.push((lo, hi));
    }

    let mut candidates: Vec<f32> = Vec::new();
    if !prefer_outer {
        candidates.push(src_y);
        candidates.push(dst_y);
        for w in merged.windows(2) {
            let gap_lo = w[0].1;
            let gap_hi = w[1].0;
            if gap_hi >= gap_lo {
                let mid = (gap_lo + gap_hi) * 0.5;
                candidates.push(mid);
                if gap_hi - gap_lo >= 16.0 {
                    candidates.push(mid - 6.0);
                    candidates.push(mid + 6.0);
                }
            }
        }
    }
    let outer_limit = used_horiz.len() + 24;
    for k in 0..outer_limit {
        let offset = 24.0 + (k as f32) * 10.0;
        candidates.push(y_min - offset);
        candidates.push(y_max + offset);
    }

    let mut best_y = y_min - 24.0;
    let mut best_score = f32::INFINITY;
    for y in candidates {
        if !horiz_clear(y, x_lo, x_hi, nodes, skip_a, skip_b, 4.0) {
            continue;
        }
        let overlap_penalty: f32 = used_horiz
            .iter()
            .filter(|&&(uy, ux0, ux1)| {
                (uy - y).abs() < 7.0 && x_hi > ux0 - 4.0 && x_lo < ux1 + 4.0
            })
            .count() as f32
            * 10_000.0;
        let length_cost = (y - src_y).abs() + (y - dst_y).abs();
        let score = overlap_penalty + length_cost;
        if score < best_score {
            best_score = score;
            best_y = y;
            if overlap_penalty == 0.0 && length_cost < 1.0 {
                break;
            }
        }
    }
    used_horiz.push((best_y, x_lo, x_hi));
    best_y
}

fn push_unique_point(pts: &mut Vec<Vec2>, p: Vec2) {
    if pts
        .last()
        .is_none_or(|last| (last.x - p.x).abs() > 0.5 || (last.y - p.y).abs() > 0.5)
    {
        pts.push(p);
    }
}

fn simplify_orthogonal(pts: Vec<Vec2>) -> Vec<Vec2> {
    let mut dedup: Vec<Vec2> = Vec::with_capacity(pts.len());
    for p in pts {
        push_unique_point(&mut dedup, p);
    }
    let mut out: Vec<Vec2> = Vec::with_capacity(dedup.len());
    for p in dedup {
        while out.len() >= 2 {
            let a = out[out.len() - 2];
            let b = out[out.len() - 1];
            let same_x = (a.x - b.x).abs() < 0.5 && (b.x - p.x).abs() < 0.5;
            let same_y = (a.y - b.y).abs() < 0.5 && (b.y - p.y).abs() < 0.5;
            if same_x || same_y {
                out.pop();
            } else {
                break;
            }
        }
        out.push(p);
    }
    out
}

/// Route all wires using obstacle-avoiding orthogonal channels:
/// - Adjacent forward edges pack into separated vertical tracks in the inter-column gap;
/// - Multi-column skip edges jump across clear horizontal inter-row or outer corridors;
/// - Feedback / reverse edges exit/enter via their local column gaps and route through clear
///   overhead/underflow channels without ever crossing through chips.
fn route_wires(
    graph: &mut SchematicGraph,
    nl: &Netlist,
    edges: &[LayoutEdge],
    vertex_to_node: &[NodeId],
    layers: &[usize],
    col_x: &[f32],
    col_widths: &[f32],
) {
    let y_min = graph
        .nodes
        .iter()
        .map(|n| n.position.y)
        .fold(64.0f32, f32::min);
    let y_max = graph
        .nodes
        .iter()
        .map(|n| n.position.y + n.size.y)
        .fold(128.0f32, f32::max);

    let node_boxes: Vec<NodeBox> = graph
        .nodes
        .iter()
        .map(|n| NodeBox {
            id: n.id,
            x0: n.position.x,
            y0: n.position.y,
            x1: n.position.x + n.size.x,
            y1: n.position.y + n.size.y,
        })
        .collect();

    // Collect vertical intervals per `(gap_idx, canon_net)` across adjacent, skip, and feedback edges.
    let mut gap_net_intervals: BTreeMap<(usize, usize), (f32, f32)> = BTreeMap::new();
    let mut record_gap_net = |gap_idx: usize, canon_net: usize, y0: f32, y1: f32| {
        let lo = y0.min(y1);
        let hi = y0.max(y1);
        gap_net_intervals
            .entry((gap_idx, canon_net))
            .and_modify(|(cur_lo, cur_hi)| {
                *cur_lo = cur_lo.min(lo);
                *cur_hi = cur_hi.max(hi);
            })
            .or_insert((lo, hi));
    };

    for e in edges {
        let from_pin = PinId {
            node: vertex_to_node[e.src_v],
            index: e.src_p as u16,
        };
        let to_pin = PinId {
            node: vertex_to_node[e.dst_v],
            index: e.dst_p as u16,
        };
        let (Some(src_pos), Some(dst_pos)) =
            (graph.pin_world_pos(from_pin), graph.pin_world_pos(to_pin))
        else {
            continue;
        };
        let c_src = layers[e.src_v];
        let c_dst = layers[e.dst_v];

        if !e.is_feedback && c_dst > c_src && dst_pos.x > src_pos.x + 8.0 {
            if c_dst == c_src + 1 {
                record_gap_net(c_src, e.canon_net, src_pos.y, dst_pos.y);
            } else {
                record_gap_net(c_src, e.canon_net, src_pos.y, dst_pos.y);
                record_gap_net(c_dst.saturating_sub(1), e.canon_net, src_pos.y, dst_pos.y);
            }
        } else {
            record_gap_net(c_src, e.canon_net, src_pos.y, y_min);
            if c_dst > 0 {
                record_gap_net(c_dst - 1, e.canon_net, dst_pos.y, y_min);
            }
        }
    }

    // Left-edge interval packing per vertical gap
    let mut gap_track: HashMap<(usize, usize), usize> = HashMap::new();
    let mut gap_track_count: HashMap<usize, usize> = HashMap::new();
    let mut by_gap: BTreeMap<usize, Vec<(usize, f32, f32)>> = BTreeMap::new();
    for ((gap_idx, canon_net), (lo, hi)) in gap_net_intervals {
        by_gap.entry(gap_idx).or_default().push((canon_net, lo, hi));
    }

    for (gap_idx, mut intervals) in by_gap {
        intervals.sort_by(|a, b| {
            a.1.partial_cmp(&b.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });

        let mut track_ends: Vec<f32> = Vec::new();
        for (canon_net, lo, hi) in intervals {
            let mut chosen = None;
            for (t_idx, end_y) in track_ends.iter_mut().enumerate() {
                if lo >= *end_y + 10.0 {
                    *end_y = hi;
                    chosen = Some(t_idx);
                    break;
                }
            }
            let track = match chosen {
                Some(t) => t,
                None => {
                    let t = track_ends.len();
                    track_ends.push(hi);
                    t
                }
            };
            gap_track.insert((gap_idx, canon_net), track);
        }
        gap_track_count.insert(gap_idx, track_ends.len().max(1));
    }

    let gap_track_x = |gap_idx: usize, canon_net: usize, fallback_lo: f32, fallback_hi: f32| -> f32 {
        let gap_left = col_x
            .get(gap_idx)
            .copied()
            .zip(col_widths.get(gap_idx).copied())
            .map(|(x, w)| x + w)
            .unwrap_or(fallback_lo);
        let gap_right = col_x
            .get(gap_idx + 1)
            .copied()
            .unwrap_or(fallback_hi);
        let lo = (gap_left + CHANNEL_MARGIN).max(fallback_lo);
        let hi = (gap_right - CHANNEL_MARGIN).min(fallback_hi).max(lo);
        let track = gap_track.get(&(gap_idx, canon_net)).copied().unwrap_or(0);
        let count = gap_track_count.get(&gap_idx).copied().unwrap_or(1);
        let needed = (count.saturating_sub(1) as f32) * TRACK_PITCH;
        let pitch = if hi - lo > 1.0 && needed > (hi - lo) {
            (hi - lo) / count.saturating_sub(1).max(1) as f32
        } else {
            TRACK_PITCH
        };
        (lo + (track as f32) * pitch).clamp(lo, hi)
    };

    let mut used_horiz: Vec<(f32, f32, f32)> = Vec::new();
    let mut left_outer_idx = 0usize;

    // Emit wires
    for e in edges {
        let src_node = vertex_to_node[e.src_v];
        let dst_node = vertex_to_node[e.dst_v];
        let from_pin = PinId {
            node: src_node,
            index: e.src_p as u16,
        };
        let to_pin = PinId {
            node: dst_node,
            index: e.dst_p as u16,
        };
        let (Some(src_pos), Some(dst_pos)) =
            (graph.pin_world_pos(from_pin), graph.pin_world_pos(to_pin))
        else {
            continue;
        };

        let c_src = layers[e.src_v];
        let c_dst = layers[e.dst_v];
        let is_forward = !e.is_feedback && c_dst > c_src && dst_pos.x > src_pos.x + 8.0;

        let waypoints = if is_forward && c_dst == c_src + 1 {
            // Adjacent column forward wire
            if (src_pos.y - dst_pos.y).abs() < 0.5
                && horiz_clear(src_pos.y, src_pos.x + 2.0, dst_pos.x - 2.0, &node_boxes, src_node, dst_node, 2.0)
            {
                Vec::new()
            } else {
                let track_x = gap_track_x(c_src, e.canon_net, src_pos.x + 12.0, dst_pos.x - 12.0);
                if vert_clear(track_x, src_pos.y, dst_pos.y, &node_boxes, src_node, dst_node, 3.0) {
                    simplify_orthogonal(vec![
                        Vec2::new(track_x, src_pos.y),
                        Vec2::new(track_x, dst_pos.y),
                    ])
                } else {
                    let tx_a = gap_track_x(c_src, e.canon_net, src_pos.x + 12.0, dst_pos.x - 24.0);
                    let tx_b = col_x
                        .get(c_src + 1)
                        .copied()
                        .map(|nx| (nx - CHANNEL_MARGIN).clamp(tx_a + 8.0, dst_pos.x - 12.0))
                        .unwrap_or(dst_pos.x - 12.0);
                    let ch_y = pick_clear_channel_y(
                        tx_a,
                        tx_b,
                        src_pos.y,
                        dst_pos.y,
                        y_min,
                        y_max,
                        &node_boxes,
                        src_node,
                        dst_node,
                        &mut used_horiz,
                        false,
                    );
                    simplify_orthogonal(vec![
                        Vec2::new(tx_a, src_pos.y),
                        Vec2::new(tx_a, ch_y),
                        Vec2::new(tx_b, ch_y),
                        Vec2::new(tx_b, dst_pos.y),
                    ])
                }
            }
        } else if is_forward {
            // Multi-column skip forward wire: exit into src gap, ride clear horizontal corridor, enter dst gap
            let tx_start = gap_track_x(c_src, e.canon_net, src_pos.x + 12.0, dst_pos.x - 24.0);
            let tx_end = gap_track_x(
                c_dst.saturating_sub(1),
                e.canon_net,
                tx_start + 12.0,
                dst_pos.x - 12.0,
            );
            let ch_y = pick_clear_channel_y(
                tx_start,
                tx_end,
                src_pos.y,
                dst_pos.y,
                y_min,
                y_max,
                &node_boxes,
                src_node,
                dst_node,
                &mut used_horiz,
                false,
            );
            simplify_orthogonal(vec![
                Vec2::new(tx_start, src_pos.y),
                Vec2::new(tx_start, ch_y),
                Vec2::new(tx_end, ch_y),
                Vec2::new(tx_end, dst_pos.y),
            ])
        } else {
            // Feedback or reverse edge: exit into src's right gap, cross clear outer/corridor Y, enter dst's left gap
            let right_limit = if c_src + 1 < col_x.len() {
                f32::INFINITY
            } else {
                let count = gap_track_count.get(&c_src).copied().unwrap_or(1);
                src_pos.x + CHANNEL_MARGIN + (count as f32) * TRACK_PITCH + 24.0
            };
            let tx_start = gap_track_x(c_src, e.canon_net, src_pos.x + 14.0, right_limit);
            let tx_end = if c_dst > 0 {
                gap_track_x(c_dst - 1, e.canon_net, f32::NEG_INFINITY, dst_pos.x - 14.0)
            } else {
                let x = col_x[0] - 24.0 - (left_outer_idx as f32) * TRACK_PITCH;
                left_outer_idx += 1;
                x.min(dst_pos.x - 14.0)
            };
            let ch_y = pick_clear_channel_y(
                tx_start,
                tx_end,
                src_pos.y,
                dst_pos.y,
                y_min,
                y_max,
                &node_boxes,
                src_node,
                dst_node,
                &mut used_horiz,
                true,
            );
            simplify_orthogonal(vec![
                Vec2::new(tx_start, src_pos.y),
                Vec2::new(tx_start, ch_y),
                Vec2::new(tx_end, ch_y),
                Vec2::new(tx_end, dst_pos.y),
            ])
        };

        let wid = graph.add_wire(from_pin, to_pin, e.width, waypoints);
        if let Some(w) = graph.wires.iter_mut().find(|w| w.id == wid)
            && let Some(net) = nl.net(e.orig_net)
            && !net.name.starts_with("__")
        {
            w.net_name = Some(net.name.clone());
        }
    }
}

// ---------------------------------------------------------------------------
// Ghost blueprint: a level's reference solution laid out on the player's board
// ---------------------------------------------------------------------------

/// Gate-level references written from the hint text of the first missions, so their ghost only
/// uses parts the player already has (the stored skeletons use `&`/`|`, which synthesize to AND
/// and OR before those parts unlock).
const ALLOWED_PART_REFERENCES: &[(&str, &str)] = &[
    ("1.01", "nand u1(y, a, b);"),
    ("1.02", "nand u1(y, a, a);"),
    // The stored `{cout, sum} = a + b + cin` loses the carry (the sum is sized to `a`), so
    // these widen the operands first.
    (
        "1.09",
        "wire [8:0] s = {1'b0, a} + {1'b0, b} + {8'b0, cin};\nassign sum = s[7:0];\nassign cout = s[8];",
    ),
    (
        "1.S1",
        "wire [4:0] s = {1'b0, a} + {1'b0, b} + {4'b0, cin};\nassign sum = s[3:0];\nassign cout = s[4];",
    ),
    (
        "1.03",
        "wire n, na, nb;\nnand u1(n, a, b);\nnot u2(and_out, n);\n\
         not u3(na, a);\nnot u4(nb, b);\nnand u5(or_out, na, nb);",
    ),
    (
        "1.04",
        "wire n, t1, t2, o;\nnand u1(n, a, b);\nnand u2(t1, a, n);\nnand u3(t2, b, n);\n\
         nand u4(xor_out, t1, t2);\nnot u5(xnor_out, xor_out);\nor u6(o, a, b);\nnot u7(nor_out, o);",
    ),
];

/// Room kept between the ghost parts and the board's switches / lamps, in world units.
const GHOST_MARGIN: f32 = 24.0;
/// Narrowest gap between two ghost columns, in world units (room for a wire bend).
const GHOST_MIN_GAP: f32 = 24.0;

/// Verilog for the ghost of `spec`: the allowed-parts version when there is one, else the hint
/// skeleton wrapped in a module built from the level's ports. `None` when no hint has a circuit.
fn ghost_reference_source(spec: &bitlevel_curriculum::LevelSpec) -> Option<String> {
    let body = match ALLOWED_PART_REFERENCES.iter().find(|(id, _)| *id == spec.id.0) {
        Some((_, body)) => *body,
        None => {
            let code = spec.hints.iter().rev().find_map(|h| h.skeleton_code.as_deref())?;
            if code.contains("module ") {
                return Some(code.to_string());
            }
            // Comment-only skeletons ("// Lookup table ...") carry no circuit.
            if !code.contains("assign") {
                return None;
            }
            code
        }
    };
    let ports: Vec<String> = spec
        .ports
        .iter()
        .map(|p| {
            let dir = match p.dir {
                PortDir::Input => "input",
                PortDir::Output => "output",
                PortDir::InOut => "inout",
            };
            let range = if p.width > 1 { format!(" [{}:0]", p.width - 1) } else { String::new() };
            format!("{dir}{range} {}", p.name)
        })
        .collect();
    Some(format!("module ghost({});\n{body}\nendmodule\n", ports.join(", ")))
}

fn port_name(kind: &SchematicNodeKind) -> Option<&str> {
    match kind {
        SchematicNodeKind::InputPort { name, .. }
        | SchematicNodeKind::OutputPort { name, .. }
        | SchematicNodeKind::InOutPort { name, .. } => Some(name),
        _ => None,
    }
}

/// World bounds `(min, max)` of every non-port node in `g`.
fn parts_bounds(g: &SchematicGraph) -> Option<(Vec2, Vec2)> {
    g.nodes
        .iter()
        .filter(|n| port_name(&n.kind).is_none())
        .map(|n| (n.position, Vec2::new(n.position.x + n.size.x, n.position.y + n.size.y)))
        .reduce(|(lo, hi), (a, b)| {
            (Vec2::new(lo.x.min(a.x), lo.y.min(a.y)), Vec2::new(hi.x.max(b.x), hi.y.max(b.y)))
        })
}

/// Lay out a working solution for `spec` around the port nodes already on `board`.
///
/// The result is `board`'s port nodes (same ids, so it could replace the board as-is) plus the
/// reference circuit's parts, placed between the input switches and the outputs, and its wires
/// (no waypoints: they route to wherever the ports are). `None` when the level has no usable
/// reference or the reference's ports don't match the board's.
pub fn ghost_blueprint(
    spec: &bitlevel_curriculum::LevelSpec,
    board: &SchematicGraph,
    lib: &ComponentLibrary,
) -> Option<SchematicGraph> {
    let src = ghost_reference_source(spec)?;
    let nl = bitlevel_hdl::synthesize_verilog_with_options(
        "",
        &src,
        bitlevel_hdl::SynthOptions {
            lower_arithmetic_to_gates: false,
            run_linter: false,
        },
    )
    .netlist?;

    let ports = || board.nodes.iter().filter(|n| port_name(&n.kind).is_some());
    let in_right = ports()
        .filter(|n| !matches!(n.kind, SchematicNodeKind::OutputPort { .. }))
        .map(|n| n.position.x + n.size.x)
        .fold(f32::MIN, f32::max);
    let out_left = ports()
        .filter(|n| matches!(n.kind, SchematicNodeKind::OutputPort { .. }))
        .map(|n| n.position.x)
        .fold(f32::MAX, f32::min);
    let (sum_y, count) = ports().fold((0.0, 0.0), |(s, c), n| (s + n.position.y + n.size.y * 0.5, c + 1.0));
    if count == 0.0 || out_left <= in_right {
        return None;
    }
    let room = out_left - in_right - 2.0 * GHOST_MARGIN;

    let layout = netlist_to_schematic(&nl, lib, None, &LayoutOptions::default()).ok()?;
    let (lo, hi) = parts_bounds(&layout.graph)?;

    // The layout leaves wide routing channels between its columns; the ghost drops those routes,
    // so re-space the columns to fit the gap between the switches and the outputs.
    let mut columns: Vec<(f32, f32)> = Vec::new(); // (layout x, column width)
    for n in layout.graph.nodes.iter().filter(|n| port_name(&n.kind).is_none()) {
        match columns.iter_mut().find(|(x, _)| *x == n.position.x) {
            Some(col) => col.1 = col.1.max(n.size.x),
            None => columns.push((n.position.x, n.size.x)),
        }
    }
    columns.sort_by(|a, b| a.0.total_cmp(&b.0));
    let parts_w: f32 = columns.iter().map(|c| c.1).sum();
    let gaps = columns.len().saturating_sub(1) as f32;
    let gap = if gaps > 0.0 {
        ((room - parts_w) / gaps).clamp(GHOST_MIN_GAP, 112.0)
    } else {
        0.0
    };
    let block_w = parts_w + gap * gaps;
    // Shrink a circuit wider than the gap rather than cover the outputs; past half size it no
    // longer reads as a blueprint, so that level gets no ghost.
    let scale = (room / block_w).min(1.0);
    if scale < 0.5 {
        return None;
    }
    let place = |v: f32| if scale < 1.0 { v } else { snap16(v) };
    let mut cursor = (in_right + out_left - block_w * scale) * 0.5;
    let mut column_x: Vec<(f32, f32)> = Vec::with_capacity(columns.len()); // (layout x, board x)
    for (x, w) in columns {
        column_x.push((x, place(cursor)));
        cursor += (w + gap) * scale;
    }
    let (layout_cy, board_cy) = ((lo.y + hi.y) * 0.5, sum_y / count);

    let mut ghost = board.clone();
    ghost.nodes.retain(|n| port_name(&n.kind).is_some());
    ghost.wires.clear();
    ghost.tunnels.clear();

    let mut to_ghost: BTreeMap<NodeId, NodeId> = BTreeMap::new();
    for n in &layout.graph.nodes {
        let id = match port_name(&n.kind) {
            Some(name) => {
                ghost
                    .nodes
                    .iter()
                    .find(|b| {
                        port_name(&b.kind) == Some(name)
                            && std::mem::discriminant(&b.kind) == std::mem::discriminant(&n.kind)
                    })?
                    .id
            }
            None => ghost.add_node(
                n.label.clone(),
                n.kind.clone(),
                Vec2::new(
                    column_x.iter().find(|(x, _)| *x == n.position.x)?.1,
                    place(board_cy + (n.position.y - layout_cy) * scale),
                ),
                Vec2::new(n.size.x * scale, n.size.y * scale),
                n.pins
                    .iter()
                    .map(|p| PinLayout {
                        offset: Vec2::new(p.offset.x * scale, p.offset.y * scale),
                        ..p.clone()
                    })
                    .collect(),
            ),
        };
        to_ghost.insert(n.id, id);
    }
    for w in &layout.graph.wires {
        let pin = |p: PinId| Some(PinId { node: *to_ghost.get(&p.node)?, index: p.index });
        ghost.add_wire(pin(w.from)?, pin(w.to)?, w.width, Vec::new());
    }
    Some(ghost)
}

fn snap16(v: f32) -> f32 {
    (v / 16.0).round() * 16.0
}

fn ceil16(v: f32) -> f32 {
    (v / 16.0).ceil() * 16.0
}

fn snap16_vec(v: Vec2) -> Vec2 {
    Vec2::new(snap16(v.x), snap16(v.y))
}

// Deterministic FNV-1a 64-bit hash for stable layout keys
fn fnv_init() -> u64 {
    0xcbf2_9ce4_8422_2325
}

fn fnv_bytes(mut h: u64, bytes: &[u8]) -> u64 {
    const PRIME: u64 = 0x0100_0000_01b3;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(PRIME);
    }
    h
}

fn fnv_str(h: u64, s: &str) -> u64 {
    let h = fnv_bytes(h, s.as_bytes());
    fnv_bytes(h, &[0xFF])
}

fn hash_port_key(dir: &str, name: &str, width: usize) -> u64 {
    let mut h = fnv_init();
    h = fnv_str(h, dir);
    h = fnv_str(h, name);
    fnv_bytes(h, &(width as u64).to_le_bytes())
}

fn hash_cell_key(
    cell: &Cell,
    elision: &NetElision,
    net_names: &HashMap<usize, String>,
) -> u64 {
    let mut h = fnv_init();
    let kind_tag = format!("{:?}", std::mem::discriminant(&cell.kind));
    h = fnv_str(h, &kind_tag);
    h = fnv_bytes(h, &(cell.width as u64).to_le_bytes());

    let mut in_names: Vec<(String, String)> = cell
        .inputs
        .iter()
        .map(|(k, &nid)| {
            let root = elision.root(nid);
            let n = net_names.get(&root).cloned().unwrap_or_default();
            (k.clone(), n)
        })
        .collect();
    in_names.sort();
    for (k, n) in in_names {
        h = fnv_str(h, &k);
        h = fnv_str(h, &n);
    }

    let mut out_names: Vec<(String, String)> = cell
        .outputs
        .iter()
        .map(|(k, &nid)| {
            let root = elision.root(nid);
            let n = net_names.get(&root).cloned().unwrap_or_default();
            (k.clone(), n)
        })
        .collect();
    out_names.sort();
    for (k, n) in out_names {
        h = fnv_str(h, &k);
        h = fnv_str(h, &n);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitlevel_core::{LogicVec, PortDir};
    use bitlevel_curriculum::reference_library_entries;
    use bitlevel_hdl::{synthesize_verilog_with_options, SynthOptions};
    use bitlevel_sim::{compile_schematic, SimEngine};
    use std::time::Instant;

    fn assert_layout_invariants(layout: &SynthLayout, label: &str) {
        let g = &layout.graph;
        assert!(!g.nodes.is_empty(), "{label}: graph must have nodes");

        // 1. Every node origin is snapped to the 16-unit grid
        for n in &g.nodes {
            assert!(
                (n.position.x.rem_euclid(16.0)).abs() < 1e-4,
                "{label}: node {} x={} not on 16-grid",
                n.label,
                n.position.x
            );
            assert!(
                (n.position.y.rem_euclid(16.0)).abs() < 1e-4,
                "{label}: node {} y={} not on 16-grid",
                n.label,
                n.position.y
            );
        }

        // 2. Zero overlapping node bounding boxes
        for i in 0..g.nodes.len() {
            for j in (i + 1)..g.nodes.len() {
                let a = &g.nodes[i];
                let b = &g.nodes[j];
                let overlap_x =
                    a.position.x < b.position.x + b.size.x && a.position.x + a.size.x > b.position.x;
                let overlap_y =
                    a.position.y < b.position.y + b.size.y && a.position.y + a.size.y > b.position.y;
                assert!(
                    !(overlap_x && overlap_y),
                    "{label}: overlapping nodes '{}' ({:?}, {:?}) and '{}' ({:?}, {:?})",
                    a.label,
                    a.position,
                    a.size,
                    b.label,
                    b.position,
                    b.size
                );
            }
        }

        // 3. Every wire target pin receives at most one wire
        let mut sink_counts: HashMap<PinId, usize> = HashMap::new();
        for w in &g.wires {
            *sink_counts.entry(w.to).or_default() += 1;
        }
        for (pin, count) in sink_counts {
            assert_eq!(
                count, 1,
                "{label}: pin {:?} has {count} incoming wires (expected 1)",
                pin
            );
        }
    }

    fn verify_comb_equivalence(name: &str, nl_orig: &Netlist, nl_roundtrip: &Netlist) {
        let mut eng_orig = SimEngine::new(nl_orig.clone());
        let mut eng_rt = SimEngine::new(nl_roundtrip.clone());

        let inputs: Vec<(String, usize)> = nl_orig
            .ports
            .iter()
            .filter(|p| p.dir == PortDir::Input)
            .map(|p| (p.name.clone(), p.width))
            .collect();
        let outputs: Vec<String> = nl_orig
            .ports
            .iter()
            .filter(|p| p.dir == PortDir::Output)
            .map(|p| p.name.clone())
            .collect();

        let total_bits: usize = inputs.iter().map(|(_, w)| *w).sum();
        let mut vectors: Vec<BTreeMap<String, LogicVec>> = Vec::new();
        if total_bits <= 10 {
            let count = 1usize << total_bits;
            for mask in 0..count {
                let mut map = BTreeMap::new();
                let mut shift = 0usize;
                for (pname, w) in &inputs {
                    let vmask = if *w >= 64 { u64::MAX } else { (1u64 << *w) - 1 };
                    let val = ((mask as u64) >> shift) & vmask;
                    map.insert(pname.clone(), LogicVec::from_u64(val, *w));
                    shift += *w;
                }
                vectors.push(map);
            }
        } else {
            // Deterministic pseudo-random sampling (128 vectors including all-0 and all-1)
            let mut rng = 0x9E37_79B9_7F4A_7C15u64;
            for step in 0..128usize {
                let mut map = BTreeMap::new();
                for (pname, w) in &inputs {
                    let vmask = if *w >= 64 { u64::MAX } else { (1u64 << *w) - 1 };
                    let val = match step {
                        0 => 0,
                        1 => vmask,
                        _ => {
                            rng ^= rng << 13;
                            rng ^= rng >> 7;
                            rng ^= rng << 17;
                            rng & vmask
                        }
                    };
                    map.insert(pname.clone(), LogicVec::from_u64(val, *w));
                }
                vectors.push(map);
            }
        }

        for (vidx, vec_in) in vectors.iter().enumerate() {
            eng_orig.set_inputs(vec_in);
            eng_orig.eval_comb();
            eng_rt.set_inputs(vec_in);
            eng_rt.eval_comb();

            for out_name in &outputs {
                let a = eng_orig.get_output(out_name);
                let b = eng_rt.get_output(out_name);
                assert_eq!(
                    a, b,
                    "{name}: equivalence mismatch on output '{out_name}' at vector #{vidx} ({vec_in:?}): orig={a:?} vs layout={b:?}"
                );
            }
        }
    }

    #[::core::prelude::v1::test]
    fn empty_netlist_returns_empty_error_and_defaults_match_contract() {
        let opts = LayoutOptions::default();
        assert_eq!(opts.column_gap, 112.0);
        assert_eq!(opts.row_gap, 32.0);
        assert!(opts.word_level);
        assert_eq!(opts.max_cells, 300);

        let nl = Netlist::default();
        let lib = ComponentLibrary::new();
        assert_eq!(
            netlist_to_schematic(&nl, &lib, None, &opts).unwrap_err(),
            LayoutError::Empty
        );
    }

    #[::core::prelude::v1::test]
    fn equivalence_oracle_passes_all_tier1_reference_solutions_and_alu_under_20ms() {
        let lib = ComponentLibrary::new();
        let opts = LayoutOptions::default();
        let synth_opts = SynthOptions {
            lower_arithmetic_to_gates: false,
            run_linter: false,
        };

        let tier1_ids = [
            "NAND", "NOT", "AND", "OR", "NOR", "XOR", "XNOR", "MUX2", "MUX4", "DEMUX", "DEC3x8",
            "PRI_ENC", "HALF_ADD", "FULL_ADD", "ADD8", "SUB8", "CMP8", "SHIFTER8", "ALU8", "CLA4",
            "MUL4", "HEX7SEG",
        ];

        let refs = reference_library_entries();
        let mut tested = 0usize;

        for id in tier1_ids {
            let Some(entry) = refs
                .iter()
                .find(|r| r.component.component_ref.id.0 == id)
            else {
                continue;
            };
            let res = synthesize_verilog_with_options("", entry.verilog_source, synth_opts);
            let nl = res
                .netlist
                .unwrap_or_else(|| panic!("{id} failed to synthesize: {:?}", res.diagnostics));

            let t0 = Instant::now();
            let layout = netlist_to_schematic_with_spans(&nl, &res.cell_spans, &lib, None, &opts)
                .unwrap_or_else(|e| panic!("{id} layout failed: {e}"));
            let elapsed_ms = t0.elapsed().as_millis();

            if id == "ALU8" {
                assert!(
                    elapsed_ms < 20,
                    "ALU8 layout took {elapsed_ms}ms (budget: < 20ms)"
                );
            }

            assert_layout_invariants(&layout, id);

            // Round-trip through compile_schematic -> SimEngine and compare against original netlist
            let compiled = compile_schematic(&layout.graph, &lib);
            assert!(
                !compiled.has_errors(),
                "{id}: compile_schematic reported errors: {:?}",
                compiled.diagnostics
            );
            verify_comb_equivalence(id, &nl, &compiled.netlist);
            tested += 1;
        }

        assert!(
            tested >= 10,
            "Expected to verify at least 10 Tier 1 reference solutions, tested {tested}"
        );
    }

    #[::core::prelude::v1::test]
    fn combinational_mux_adder_dff_counter_and_cyclic_fsm_layout_cleanly_and_deterministically() {
        let lib = ComponentLibrary::new();
        let opts = LayoutOptions::default();
        let synth_opts = SynthOptions {
            lower_arithmetic_to_gates: false,
            run_linter: false,
        };

        let cases = [
            (
                "comb_mux",
                "module m(input sel, input [3:0] a, input [3:0] b, output [3:0] y);\n  assign y = sel ? a : b;\nendmodule\n",
            ),
            (
                "adder_4bit",
                "module a4(input [3:0] a, input [3:0] b, output [3:0] sum);\n  assign sum = a + b;\nendmodule\n",
            ),
            (
                "dff_counter",
                "module cnt(input clk, input rst, output reg [3:0] q);\n  always @(posedge clk or posedge rst) begin\n    if (rst) q <= 4'd0;\n    else q <= q + 4'd1;\n  end\nendmodule\n",
            ),
            (
                "cyclic_fsm",
                "module fsm(input clk, input rst, input go, output reg [1:0] state, output done);\n  always @(posedge clk or posedge rst) begin\n    if (rst) state <= 2'd0;\n    else case (state)\n      2'd0: state <= go ? 2'd1 : 2'd0;\n      2'd1: state <= 2'd2;\n      default: state <= 2'd0;\n    endcase\n  end\n  assign done = (state == 2'd2);\nendmodule\n",
            ),
            (
                "sr_nor_latch",
                "module sr(input s, input r, output q, output qn);\n  assign q = ~(r | qn);\n  assign qn = ~(s | q);\nendmodule\n",
            ),
        ];

        for (name, src) in cases {
            let res = synthesize_verilog_with_options("", src, synth_opts);
            let nl = res
                .netlist
                .unwrap_or_else(|| panic!("{name}: synth failed: {:?}", res.diagnostics));
            let l1 = netlist_to_schematic_with_spans(&nl, &res.cell_spans, &lib, None, &opts)
                .unwrap_or_else(|e| panic!("{name}: layout failed: {e}"));
            let l2 = netlist_to_schematic_with_spans(&nl, &res.cell_spans, &lib, None, &opts)
                .unwrap_or_else(|e| panic!("{name}: second layout failed: {e}"));

            assert_layout_invariants(&l1, name);
            // Determinism check: identical coordinates on repeat calls
            let pos1: Vec<Vec2> = l1.graph.nodes.iter().map(|n| n.position).collect();
            let pos2: Vec<Vec2> = l2.graph.nodes.iter().map(|n| n.position).collect();
            assert_eq!(pos1, pos2, "{name}: layout must be deterministic");

            // Bidirectional span map must be populated for all mapped cell nodes
            assert!(
                !l1.node_to_span.is_empty() && !l1.line_to_nodes.is_empty(),
                "{name}: bidirectional span maps must be populated"
            );
            for (&nid, &span) in &l1.node_to_span {
                assert!(
                    l1.nodes_for_line(span.line).contains(&nid),
                    "{name}: line_to_nodes missing node {nid:?} for line {}",
                    span.line
                );
                assert_eq!(l1.line_for_node(nid), Some(span.line));
            }
        }
    }

    #[::core::prelude::v1::test]
    fn incremental_edit_preserves_at_least_90_percent_of_node_positions() {
        let lib = ComponentLibrary::new();
        let opts = LayoutOptions::default();
        let synth_opts = SynthOptions {
            lower_arithmetic_to_gates: false,
            run_linter: false,
        };

        let v1 = "\
module m(input a, input b, input c, input d, output y1, output y2, output y3);
  assign y1 = ~(a & b);
  assign y2 = a ^ b;
  assign y3 = c | d;
endmodule
";
        let v2 = "\
module m(input a, input b, input c, input d, output y1, output y2, output y3, output y4);
  assign y1 = ~(a & b);
  assign y2 = a ^ b;
  assign y3 = c | d;
  assign y4 = c & d;
endmodule
";

        let r1 = synthesize_verilog_with_options("m", v1, synth_opts);
        let nl1 = r1.netlist.unwrap();
        let l1 = netlist_to_schematic_with_spans(&nl1, &r1.cell_spans, &lib, None, &opts).unwrap();

        let r2 = synthesize_verilog_with_options("m", v2, synth_opts);
        let nl2 = r2.netlist.unwrap();
        let l2 =
            netlist_to_schematic_with_spans(&nl2, &r2.cell_spans, &lib, Some(&l1), &opts).unwrap();

        assert_layout_invariants(&l2, "stability_v2");

        let prev_positions: HashMap<u64, Vec2> = l1
            .graph
            .nodes
            .iter()
            .filter_map(|n| l1.stable_keys.get(&n.id).map(|&k| (k, n.position)))
            .collect();

        let mut matched = 0usize;
        let mut preserved = 0usize;
        for n in &l2.graph.nodes {
            if let Some(&k) = l2.stable_keys.get(&n.id)
                && let Some(&old_pos) = prev_positions.get(&k)
            {
                matched += 1;
                if old_pos == n.position {
                    preserved += 1;
                }
            }
        }
        assert!(matched >= 8, "expected >= 8 surviving nodes, got {matched}");
        let ratio = (preserved as f32) / (matched as f32);
        assert!(
            ratio >= 0.90,
            "expected >= 90% preserved positions, got {preserved}/{matched} ({:.1}%)",
            ratio * 100.0
        );
    }

    #[::core::prelude::v1::test]
    fn canonical_pin_name_table_maps_aliases_correctly() {
        assert_eq!(
            canonical_pin_name(&CellKind::Mux { select_bits: 1 }, "in0", false),
            "d0"
        );
        assert_eq!(
            canonical_pin_name(&CellKind::Mux { select_bits: 1 }, "s", false),
            "sel"
        );
        assert_eq!(
            canonical_pin_name(
                &CellKind::Dff {
                    async_reset: false,
                    reset_value: LogicVec::zeros(1)
                },
                "clock",
                false
            ),
            "clk"
        );
        assert_eq!(
            canonical_pin_name(&CellKind::TriBuf, "oe", false),
            "en"
        );
    }

    /// Every Tier 1 level with a reference gets a ghost that sits between the board's switches
    /// and outputs, wires up the board's own ports, and passes the level's tests when built.
    #[::core::prelude::v1::test]
    fn tier1_ghost_blueprints_fit_the_board_and_pass_verification() {
        use crate::controller::GameController;
        use bitlevel_core::{LevelId, SchematicNodeKind};

        let dir = std::env::temp_dir().join(format!("bitlevel_ghost_test_{}", std::process::id()));
        let store = bitlevel_curriculum::ProgressStore::at_path(dir.join("progress.json"));
        let mut ctrl = GameController::with_progress_store(store);
        let ids: Vec<LevelId> = ctrl
            .catalog
            .iter()
            .filter(|l| l.tier as u8 == 1)
            .map(|l| l.id.clone())
            .collect();

        let mut with_ghost = Vec::new();
        for id in ids {
            ctrl.select_level(id.clone());
            let spec = ctrl.active_level().cloned().expect("level");
            let board = ctrl.schematic.clone();
            let Some(ghost) = ghost_blueprint(&spec, &board, &ctrl.build_component_library()) else {
                continue;
            };

            // Same port nodes, same ids, same names as the board.
            let ports = |g: &SchematicGraph| -> Vec<(NodeId, String)> {
                g.nodes
                    .iter()
                    .filter_map(|n| port_name(&n.kind).map(|s| (n.id, s.to_string())))
                    .collect()
            };
            assert_eq!(ports(&ghost), ports(&board), "{}: ghost ports", id.0);

            // Every output is driven, and the parts sit between inputs and outputs.
            for n in ghost.nodes.iter().filter(|n| matches!(n.kind, SchematicNodeKind::OutputPort { .. })) {
                assert!(ghost.wires.iter().any(|w| w.to.node == n.id), "{}: {} undriven", id.0, n.label);
            }
            let in_right = board
                .nodes
                .iter()
                .filter(|n| matches!(n.kind, SchematicNodeKind::InputPort { .. }))
                .map(|n| n.position.x + n.size.x)
                .fold(f32::MIN, f32::max);
            let out_left = board
                .nodes
                .iter()
                .filter(|n| matches!(n.kind, SchematicNodeKind::OutputPort { .. }))
                .map(|n| n.position.x)
                .fold(f32::MAX, f32::min);
            let (lo, hi) = parts_bounds(&ghost).expect("ghost parts");
            assert!(lo.x > in_right && hi.x < out_left, "{}: parts {lo:?}..{hi:?} outside {in_right}..{out_left}", id.0);

            // The first missions' ghosts use only parts already in the tray.
            if ["1.01", "1.02", "1.03", "1.04"].contains(&id.0.as_str()) {
                let tray = ctrl.unlocked_dock_kinds();
                for n in ghost.nodes.iter().filter(|n| port_name(&n.kind).is_none()) {
                    assert!(tray.contains(&n.kind), "{}: {:?} not in the tray yet", id.0, n.kind);
                }
            }

            // Wire it up for real: the level's own tests must pass.
            ctrl.schematic = ghost;
            let report = ctrl.verify_current_level();
            assert!(report.passed, "{}: ghost fails verification: {:?}", id.0, report.results);
            with_ghost.push(id.0);
        }
        // 1.12 and 1.S3 hints carry only a comment; the placement trial's ALU is too big to fit.
        assert_eq!(
            with_ghost,
            ["1.01", "1.02", "1.02a", "1.03", "1.04", "1.05", "1.05a", "1.06", "1.07", "1.08", "1.09", "1.10", "1.11", "1.S1", "1.S2"]
        );
    }

    #[::core::prelude::v1::test]
    fn ghost_blueprint_shows_from_the_third_hint_until_the_level_passes() {
        use crate::controller::GameController;
        use bitlevel_core::LevelId;

        let dir = std::env::temp_dir().join(format!("bitlevel_ghost_gate_{}", std::process::id()));
        let store = bitlevel_curriculum::ProgressStore::at_path(dir.join("progress.json"));
        let mut ctrl = GameController::with_progress_store(store);
        ctrl.select_level(LevelId::new("1.02"));

        ctrl.reveal_next_hint();
        ctrl.reveal_next_hint();
        assert!(!ctrl.ghost_blueprint_active(), "two hints: no ghost yet");
        ctrl.reveal_next_hint();
        assert!(ctrl.ghost_blueprint_active(), "third hint reveals the ghost");

        let spec = ctrl.active_level().cloned().expect("level");
        ctrl.schematic = ghost_blueprint(&spec, &ctrl.schematic, &ctrl.build_component_library()).expect("ghost");
        assert!(ctrl.verify_current_level().passed);
        assert!(!ctrl.ghost_blueprint_active(), "passing clears the ghost");

        ctrl.select_level(LevelId::new("1.03"));
        assert!(!ctrl.ghost_blueprint_active(), "a new level starts without a ghost");
    }
    #[::core::prelude::v1::test]
    fn outputs_stay_right_of_logic_when_an_edit_adds_depth() {
        let lib = ComponentLibrary::new();
        let opts = LayoutOptions::default();
        let synth = |src: &str| {
            synthesize_verilog_with_options("", src, SynthOptions::default())
                .netlist
                .expect("synthesizes")
        };
        let shallow = synth("module m(input a, input b, output y); assign y = a; endmodule");
        let deep = synth("module m(input a, input b, output y); assign y = ~(~(a & b) | (a ^ b)); endmodule");
        let l1 = netlist_to_schematic(&shallow, &lib, None, &opts).unwrap();
        let l2 = netlist_to_schematic(&deep, &lib, Some(&l1), &opts).unwrap();
        let is_port = |k: &SchematicNodeKind| {
            matches!(k, SchematicNodeKind::InputPort { .. } | SchematicNodeKind::OutputPort { .. })
        };
        let out_x = l2
            .graph
            .nodes
            .iter()
            .filter(|n| matches!(n.kind, SchematicNodeKind::OutputPort { .. }))
            .map(|n| n.position.x)
            .fold(f32::MAX, f32::min);
        for n in l2.graph.nodes.iter().filter(|n| !is_port(&n.kind)) {
            assert!(n.position.x + n.size.x <= out_x, "{} at x={} passes the outputs at x={}", n.label, n.position.x, out_x);
        }
    }

    #[::core::prelude::v1::test]
    fn synthesized_32bit_chips_reserve_header_and_route_around_chips() {
        let lib = ComponentLibrary::new();
        let opts = LayoutOptions::default();
        let src = "\
module alu32(
    input [31:0] a,
    input [31:0] b,
    input [1:0] op,
    output [31:0] y,
    output eq_flag
);
  wire [31:0] q_u = a / b;
  wire [31:0] s_q = $signed(a) / $signed(b);
  wire [31:0] sum = a + b;
  assign eq_flag = (a == b);
  assign y = (op == 2'd0) ? q_u : (op == 2'd1) ? s_q : sum;
endmodule
";
        let res = synthesize_verilog_with_options("", src, SynthOptions {
            lower_arithmetic_to_gates: false,
            run_linter: false,
        });
        let nl = res.netlist.expect("synthesizes");
        let layout = netlist_to_schematic(&nl, &lib, None, &opts).expect("layout");
        assert_layout_invariants(&layout, "alu32");

        // Every DIP IC reserves >= 24 units header clearance above pin row 0 and wide enough for pin labels.
        for n in &layout.graph.nodes {
            if crate::gate_shapes::classify_silhouette(&n.kind)
                == crate::gate_shapes::HardwareSilhouetteKind::DipIc
            {
                let max_left = n
                    .pins
                    .iter()
                    .filter(|p| p.offset.x <= 1.0)
                    .map(dip_pin_label_width)
                    .fold(0.0_f32, f32::max);
                let max_right = n
                    .pins
                    .iter()
                    .filter(|p| p.offset.x > 1.0)
                    .map(dip_pin_label_width)
                    .fold(0.0_f32, f32::max);
                assert!(
                    n.size.x >= max_left + max_right + 28.0 && n.size.x >= 80.0,
                    "DIP IC '{}' width {} too narrow for pin labels ({max_left} + {max_right})",
                    n.label,
                    n.size.x
                );
                for pin in &n.pins {
                    assert!(
                        pin.offset.y >= 30.0,
                        "DIP IC '{}' pin '{}' at y={} collides with header strip",
                        n.label,
                        pin.name,
                        pin.offset.y
                    );
                }
            }
        }

        // No routed wire segment passes through the interior of any non-endpoint node box.
        for w in &layout.graph.wires {
            let Some(p0) = layout.graph.pin_world_pos(w.from) else { continue };
            let Some(p1) = layout.graph.pin_world_pos(w.to) else { continue };
            let mut pts = Vec::with_capacity(w.waypoints.len() + 2);
            pts.push(p0);
            pts.extend_from_slice(&w.waypoints);
            pts.push(p1);
            for seg in pts.windows(2) {
                let min_x = seg[0].x.min(seg[1].x);
                let max_x = seg[0].x.max(seg[1].x);
                let min_y = seg[0].y.min(seg[1].y);
                let max_y = seg[0].y.max(seg[1].y);
                for n in &layout.graph.nodes {
                    if n.id == w.from.node || n.id == w.to.node {
                        continue;
                    }
                    let hits = max_x > n.position.x + 1.0
                        && min_x < n.position.x + n.size.x - 1.0
                        && max_y > n.position.y + 1.0
                        && min_y < n.position.y + n.size.y - 1.0;
                    assert!(
                        !hits,
                        "wire {:?} segment {:?}->{:?} cuts through chip '{}' ({:?}, {:?})",
                        w.id,
                        seg[0],
                        seg[1],
                        n.label,
                        n.position,
                        n.size
                    );
                }
            }
        }
    }
}
