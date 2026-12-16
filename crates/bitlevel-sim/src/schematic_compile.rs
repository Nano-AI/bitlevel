//! Schematic-to-Netlist compiler with Design Rule Checks (DRC), named net tunnel merging,
//! and versioned custom component (`IC@vN`) resolution.

use bitlevel_core::{
    CellId, CellKind, ComponentRef, CustomComponentDef, DeviceKind, Diagnostic, NetId, Netlist,
    PinId, PortDef, PortDir, SchematicGraph, SchematicNode, SchematicNodeKind, SourceKind,
    keyboard_port_name,
};
use std::collections::{BTreeMap, BTreeSet};

/// Registry of immutable versioned custom components (`IC@v1`, Reference Library ICs, etc.)
/// used during schematic compilation and hierarchical simulation.
#[derive(Debug, Clone, Default)]
pub struct ComponentLibrary {
    components: BTreeMap<ComponentRef, CustomComponentDef>,
}

impl ComponentLibrary {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a [`CustomComponentDef`], indexed by its immutable [`ComponentRef`].
    pub fn register(&mut self, def: CustomComponentDef) {
        self.components.insert(def.component_ref.clone(), def);
    }

    /// Look up a custom component definition by exact `(id, version)`.
    pub fn get(&self, comp_ref: &ComponentRef) -> Option<&CustomComponentDef> {
        self.components.get(comp_ref)
    }

    /// Look up by string id and version number.
    pub fn get_by_id(&self, component_id: &str, version: u32) -> Option<&CustomComponentDef> {
        self.get(&ComponentRef::new(component_id, version))
    }

    /// Return all registered definitions.
    pub fn all(&self) -> &BTreeMap<ComponentRef, CustomComponentDef> {
        &self.components
    }
}

/// Output of compiling a [`SchematicGraph`] into a canonical [`Netlist`].
#[derive(Debug, Clone)]
pub struct SchematicCompileResult {
    pub netlist: Netlist,
    pub diagnostics: Vec<Diagnostic>,
    /// Maps each schematic pin to its allocated electrical [`NetId`].
    pub pin_to_net: BTreeMap<PinId, NetId>,
    /// Maps each primitive or custom-IC schematic node to its [`CellId`].
    pub node_to_cell: BTreeMap<bitlevel_core::NodeId, CellId>,
    /// Named probe nets (`probe_label -> NetId`) for live inspection/waveform capture.
    pub probes: BTreeMap<String, NetId>,
}

impl SchematicCompileResult {
    /// Returns `true` if any emitted diagnostic has [`bitlevel_core::Severity::Error`].
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|d| d.is_error())
    }
}

/// Disjoint-set (Union-Find) over schematic pin indices to merge electrically connected pins.
struct UnionFind {
    parent: Vec<usize>,
}

impl UnionFind {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
        }
    }

    fn find(&mut self, x: usize) -> usize {
        if self.parent[x] != x {
            let root = self.find(self.parent[x]);
            self.parent[x] = root;
        }
        self.parent[x]
    }

    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            self.parent[rb] = ra;
        }
    }
}

/// Compile a [`SchematicGraph`] into a canonical [`Netlist`], validating references, bus widths,
/// unconnected inputs, duplicate ports, and multi-driver conflicts.
pub fn compile_schematic(
    graph: &SchematicGraph,
    library: &ComponentLibrary,
) -> SchematicCompileResult {
    let mut diagnostics = Vec::new();
    let mut netlist = Netlist::new(if graph.name.is_empty() {
        "unnamed_schematic"
    } else {
        graph.name.as_str()
    });

    // 1. Index all valid pins across all nodes.
    let mut node_map: BTreeMap<bitlevel_core::NodeId, &SchematicNode> = BTreeMap::new();
    let mut pin_to_idx: BTreeMap<PinId, usize> = BTreeMap::new();
    let mut idx_to_pin: Vec<PinId> = Vec::new();

    for node in &graph.nodes {
        node_map.insert(node.id, node);
        for (i, _pin) in node.pins.iter().enumerate() {
            let pid = PinId {
                node: node.id,
                index: i as u16,
            };
            let idx = idx_to_pin.len();
            pin_to_idx.insert(pid, idx);
            idx_to_pin.push(pid);
        }
    }

    let mut uf = UnionFind::new(idx_to_pin.len());
    let mut explicit_net_names: BTreeMap<usize, String> = BTreeMap::new();
    let mut connected_pins: BTreeSet<PinId> = BTreeSet::new();

    // 2. Process wires and check pin validity + bus width consistency.
    for wire in &graph.wires {
        let from_idx = pin_to_idx.get(&wire.from).copied();
        let to_idx = pin_to_idx.get(&wire.to).copied();

        let (Some(fi), Some(ti)) = (from_idx, to_idx) else {
            diagnostics.push(
                Diagnostic::error(
                    SourceKind::Schematic,
                    "SCH-E001",
                    format!(
                        "Wire #{} references a missing node or pin ({:?} -> {:?})",
                        wire.id.0, wire.from, wire.to
                    ),
                )
                .with_hint("Delete and redraw the disconnected wire between valid pins."),
            );
            continue;
        };

        let from_layout = &node_map[&wire.from.node].pins[wire.from.index as usize];
        let to_layout = &node_map[&wire.to.node].pins[wire.to.index as usize];

        if from_layout.width != to_layout.width {
            diagnostics.push(
                Diagnostic::error(
                    SourceKind::Schematic,
                    "SCH-E003",
                    format!(
                        "Bus-width mismatch on wire #{}: '{}.{}' ({}-bit) -> '{}.{}' ({}-bit)",
                        wire.id.0,
                        node_map[&wire.from.node].label,
                        from_layout.name,
                        from_layout.width,
                        node_map[&wire.to.node].label,
                        to_layout.name,
                        to_layout.width
                    ),
                )
                .with_hint("Insert a Split or Concat bus adapter to match signal widths."),
            );
        } else if wire.width != from_layout.width {
            diagnostics.push(
                Diagnostic::warning(
                    SourceKind::Schematic,
                    "SCH-W003",
                    format!(
                        "Wire #{} declared width {} differs from pin width {}; using pin width",
                        wire.id.0, wire.width, from_layout.width
                    ),
                ),
            );
        }

        uf.union(fi, ti);
        connected_pins.insert(wire.from);
        connected_pins.insert(wire.to);
        if let Some(name) = &wire.net_name {
            explicit_net_names.insert(fi, name.clone());
        }
    }

    // 3. Process named NetTunnels: tunnels with identical `net_name` share one electrical net.
    let mut tunnel_groups: BTreeMap<String, Vec<(usize, usize)>> = BTreeMap::new();
    for tunnel in &graph.tunnels {
        let Some(attached) = tunnel.attached_pin else {
            diagnostics.push(
                Diagnostic::warning(
                    SourceKind::Schematic,
                    "SCH-W004",
                    format!("Net tunnel '{}' is not attached to any pin", tunnel.net_name),
                )
                .with_hint("Attach the tunnel portal to a node pin or remove it."),
            );
            continue;
        };
        let Some(&pidx) = pin_to_idx.get(&attached) else {
            diagnostics.push(
                Diagnostic::error(
                    SourceKind::Schematic,
                    "SCH-E001",
                    format!(
                        "Net tunnel '{}' references invalid pin {:?}",
                        tunnel.net_name, attached
                    ),
                ),
            );
            continue;
        };
        let pin_layout = &node_map[&attached.node].pins[attached.index as usize];
        if pin_layout.width != tunnel.width {
            diagnostics.push(
                Diagnostic::error(
                    SourceKind::Schematic,
                    "SCH-E003",
                    format!(
                        "Bus-width mismatch on net tunnel '{}': tunnel is {}-bit but pin '{}.{}' is {}-bit",
                        tunnel.net_name,
                        tunnel.width,
                        node_map[&attached.node].label,
                        pin_layout.name,
                        pin_layout.width
                    ),
                ),
            );
        }
        connected_pins.insert(attached);
        tunnel_groups
            .entry(tunnel.net_name.clone())
            .or_default()
            .push((pidx, tunnel.width));
    }

    for (tname, entries) in &tunnel_groups {
        if let Some(&(first_idx, first_w)) = entries.first() {
            explicit_net_names.insert(first_idx, tname.clone());
            for &(other_idx, other_w) in &entries[1..] {
                if other_w != first_w {
                    diagnostics.push(
                        Diagnostic::error(
                            SourceKind::Schematic,
                            "SCH-E003",
                            format!(
                                "Net tunnel '{}' has conflicting widths ({}-bit vs {}-bit)",
                                tname, first_w, other_w
                            ),
                        ),
                    );
                }
                uf.union(first_idx, other_idx);
            }
        }
    }

    // 4. Group pins by union-find root.
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for idx in 0..idx_to_pin.len() {
        let root = uf.find(idx);
        groups.entry(root).or_default().push(idx);
    }

    // 5. Allocate top-level ports first and bind their connected group roots to those port nets.
    let mut seen_ports: BTreeSet<String> = BTreeSet::new();
    let mut root_to_net: BTreeMap<usize, NetId> = BTreeMap::new();
    let mut pin_to_net: BTreeMap<PinId, NetId> = BTreeMap::new();

    for node in &graph.nodes {
        let port_def = match &node.kind {
            SchematicNodeKind::InputPort { name, width, .. } => Some(PortDef::input(name, *width)),
            SchematicNodeKind::OutputPort { name, width } => Some(PortDef::output(name, *width)),
            SchematicNodeKind::InOutPort {
                name,
                width,
                pullup,
            } => Some(PortDef::inout(name, *width, *pullup, *pullup)),
            SchematicNodeKind::Device(DeviceKind::Keyboard { .. }) => {
                Some(PortDef::input(keyboard_port_name(node.id), 8))
            }
            _ => None,
        };

        if let Some(port) = port_def {
            if !seen_ports.insert(port.name.clone()) {
                diagnostics.push(
                    Diagnostic::error(
                        SourceKind::Schematic,
                        "SCH-E004",
                        format!("Duplicate top-level port name '{}'", port.name),
                    )
                    .with_hint("Give every top-level input, output, and inout port a unique name."),
                );
                continue;
            }

            let net_id = netlist.add_port(port.clone());

            // Check if the port has a pin and bind its union-find group to this port's NetId.
            if !node.pins.is_empty() {
                let pid = PinId {
                    node: node.id,
                    index: 0,
                };
                let pidx = pin_to_idx[&pid];
                let root = uf.find(pidx);

                if let Some(&existing_net) = root_to_net.get(&root) {
                    // Two top-level ports are directly wired together (e.g., feedthrough input -> output).
                    // Insert a Buf cell connecting them so both ports retain distinct PortDefs.
                    let existing_is_in = netlist
                        .ports
                        .iter()
                        .find(|p| netlist.port_nets.get(&p.name) == Some(&existing_net))
                        .map(|p| matches!(p.dir, PortDir::Input | PortDir::InOut))
                        .unwrap_or(false);
                    let (src_net, dst_net) = if existing_is_in {
                        (existing_net, net_id)
                    } else {
                        (net_id, existing_net)
                    };
                    let mut ins = BTreeMap::new();
                    ins.insert("a".into(), src_net);
                    let mut outs = BTreeMap::new();
                    outs.insert("y".into(), dst_net);
                    netlist.add_cell(
                        format!("__feedthrough_{}", port.name),
                        CellKind::Buf,
                        port.width,
                        ins,
                        outs,
                    );
                } else {
                    root_to_net.insert(root, net_id);
                }
                pin_to_net.insert(pid, net_id);

                // Warn if an output port is completely unconnected.
                if matches!(node.kind, SchematicNodeKind::OutputPort { .. })
                    && !connected_pins.contains(&pid)
                {
                    diagnostics.push(
                        Diagnostic::warning(
                            SourceKind::Schematic,
                            "SCH-W001",
                            format!("Output port '{}' is unconnected", port.name),
                        )
                        .with_hint("Wire a signal into this output port."),
                    );
                }
            }
        }
    }

    // 6. Allocate remaining electrical nets for every non-port pin group.
    let mut anon_counter = 0u32;
    for (root, members) in &groups {
        let net_id = if let Some(&nid) = root_to_net.get(root) {
            nid
        } else {
            let mut width = 1usize;
            let mut chosen_name: Option<String> = None;
            let mut is_clock = false;

            for &m in members {
                let pid = idx_to_pin[m];
                let node = node_map[&pid.node];
                let pl = &node.pins[pid.index as usize];
                width = width.max(pl.width);
                if matches!(node.kind, SchematicNodeKind::ClockSource { .. }) {
                    is_clock = true;
                    chosen_name = Some(node.label.clone());
                }
                if let Some(explicit) = explicit_net_names.get(&m) {
                    chosen_name = Some(explicit.clone());
                }
            }

            let net_name = chosen_name.unwrap_or_else(|| {
                let name = format!("n{anon_counter}");
                anon_counter += 1;
                name
            });
            let nid = netlist.add_net(net_name, width);
            if is_clock
                && let Some(net) = netlist.nets.get_mut(nid.0 as usize)
            {
                net.is_clock = true;
            }
            root_to_net.insert(*root, nid);
            nid
        };

        for &m in members {
            let pid = idx_to_pin[m];
            pin_to_net.entry(pid).or_insert(net_id);
        }
    }

    // 7. Mark ClockSource nets as clock nets and register top-level clock port if not already present.
    for node in &graph.nodes {
        if let SchematicNodeKind::ClockSource { .. } = &node.kind
            && !node.pins.is_empty()
        {
            let pid = PinId {
                node: node.id,
                index: 0,
            };
            if let Some(&nid) = pin_to_net.get(&pid)
                && let Some(net) = netlist.nets.get_mut(nid.0 as usize)
            {
                net.is_clock = true;
            }
        }
    }

    // 8. Emit cells for Primitive and CustomComponent nodes, and record Probes. Bus devices need
    //    a Memory bus hub whose CPU side (`dmem_addr`) is wired.
    let has_cpu_bus = graph.nodes.iter().any(|n| {
        matches!(n.kind, SchematicNodeKind::Device(DeviceKind::MemoryBus))
            && n.pins.iter().enumerate().any(|(i, p)| {
                p.name == "dmem_addr"
                    && connected_pins.contains(&PinId {
                        node: n.id,
                        index: i as u16,
                    })
            })
    });
    let mut node_to_cell: BTreeMap<bitlevel_core::NodeId, CellId> = BTreeMap::new();
    let mut probes: BTreeMap<String, NetId> = BTreeMap::new();

    for node in &graph.nodes {
        match &node.kind {
            SchematicNodeKind::InputPort { .. }
            | SchematicNodeKind::OutputPort { .. }
            | SchematicNodeKind::InOutPort { .. }
            | SchematicNodeKind::ClockSource { .. }
            | SchematicNodeKind::Editor { .. }
            | SchematicNodeKind::Note { .. } => {}

            SchematicNodeKind::Device(device) => {
                if device.is_bus_only() && !has_cpu_bus {
                    diagnostics.push(
                        Diagnostic::error(
                            SourceKind::Schematic,
                            "SCH-E40",
                            "Connect this part to a CPU's memory bus",
                        )
                        .with_hint(format!(
                            "{} '{}' only works wired to a Memory bus that a CPU drives.",
                            device.title(),
                            node.label
                        )),
                    );
                }
            }

            SchematicNodeKind::Probe { label } => {
                if !node.pins.is_empty() {
                    let pid = PinId {
                        node: node.id,
                        index: 0,
                    };
                    if let Some(&nid) = pin_to_net.get(&pid) {
                        probes.insert(label.clone(), nid);
                    }
                }
            }

            SchematicNodeKind::Primitive(kind) => {
                let mut inputs = BTreeMap::new();
                let mut outputs = BTreeMap::new();
                let mut cell_width = 1usize;

                for (i, pin_layout) in node.pins.iter().enumerate() {
                    let pid = PinId {
                        node: node.id,
                        index: i as u16,
                    };
                    let nid = pin_to_net[&pid];
                    cell_width = cell_width.max(pin_layout.width);

                    match pin_layout.dir {
                        PortDir::Input => {
                            if !connected_pins.contains(&pid)
                                && !is_optional_input_pin(kind, &pin_layout.name)
                            {
                                diagnostics.push(
                                    Diagnostic::warning(
                                        SourceKind::Schematic,
                                        "SCH-W001",
                                        format!(
                                            "Unconnected input pin '{}.{}'",
                                            node.label, pin_layout.name
                                        ),
                                    )
                                    .with_hint(
                                        "Connect a driving signal or constant to avoid 'X' propagation.",
                                    ),
                                );
                            }
                            inputs.insert(pin_layout.name.clone(), nid);
                        }
                        PortDir::Output => {
                            outputs.insert(pin_layout.name.clone(), nid);
                        }
                        PortDir::InOut => {
                            inputs.insert(pin_layout.name.clone(), nid);
                            outputs.insert(pin_layout.name.clone(), nid);
                        }
                    }
                }

                // Mark PullUp / PullDown on target net for wired resolution
                if matches!(kind, CellKind::PullUp) {
                    for &nid in outputs.values() {
                        if let Some(net) = netlist.nets.get_mut(nid.0 as usize) {
                            net.pullup = true;
                        }
                    }
                } else if matches!(kind, CellKind::PullDown) {
                    for &nid in outputs.values() {
                        if let Some(net) = netlist.nets.get_mut(nid.0 as usize) {
                            net.pulldown = true;
                        }
                    }
                }

                let cid = netlist.add_cell(
                    node.label.clone(),
                    kind.clone(),
                    cell_width,
                    inputs,
                    outputs,
                );
                node_to_cell.insert(node.id, cid);
            }

            SchematicNodeKind::CustomComponent(comp_ref) => {
                let Some(def) = library.get(comp_ref) else {
                    diagnostics.push(
                        Diagnostic::error(
                            SourceKind::Schematic,
                            "SCH-E002",
                            format!(
                                "Custom component '{}' (node '{}') not found in component library",
                                comp_ref.display_tag(),
                                node.label
                            ),
                        )
                        .with_hint(
                            "Unlock or register this versioned IC in the Component Library before compiling.",
                        ),
                    );
                    continue;
                };

                let mut inputs = BTreeMap::new();
                let mut outputs = BTreeMap::new();
                let mut cell_width = 1usize;

                // Validate pin names and widths against the custom component's port definitions.
                let def_ports: BTreeMap<&str, &PortDef> =
                    def.ports.iter().map(|p| (p.name.as_str(), p)).collect();

                for (i, pin_layout) in node.pins.iter().enumerate() {
                    let pid = PinId {
                        node: node.id,
                        index: i as u16,
                    };
                    let nid = pin_to_net[&pid];
                    cell_width = cell_width.max(pin_layout.width);

                    if let Some(port_def) = def_ports.get(pin_layout.name.as_str()) {
                        if port_def.width != pin_layout.width {
                            diagnostics.push(
                                Diagnostic::error(
                                    SourceKind::Schematic,
                                    "SCH-E003",
                                    format!(
                                        "Custom IC '{}' pin '{}' width mismatch: expected {}-bit, found {}-bit",
                                        comp_ref.display_tag(),
                                        pin_layout.name,
                                        port_def.width,
                                        pin_layout.width
                                    ),
                                ),
                            );
                        }
                    } else {
                        diagnostics.push(
                            Diagnostic::error(
                                SourceKind::Schematic,
                                "SCH-E001",
                                format!(
                                    "Node '{}' references unknown pin '{}' on component '{}'",
                                    node.label,
                                    pin_layout.name,
                                    comp_ref.display_tag()
                                ),
                            ),
                        );
                    }

                    match pin_layout.dir {
                        PortDir::Input => {
                            if !connected_pins.contains(&pid) {
                                diagnostics.push(
                                    Diagnostic::warning(
                                        SourceKind::Schematic,
                                        "SCH-W001",
                                        format!(
                                            "Unconnected input pin '{}.{}' on custom IC '{}'",
                                            node.label,
                                            pin_layout.name,
                                            comp_ref.display_tag()
                                        ),
                                    ),
                                );
                            }
                            inputs.insert(pin_layout.name.clone(), nid);
                        }
                        PortDir::Output => {
                            outputs.insert(pin_layout.name.clone(), nid);
                        }
                        PortDir::InOut => {
                            inputs.insert(pin_layout.name.clone(), nid);
                            outputs.insert(pin_layout.name.clone(), nid);
                        }
                    }
                }

                let cid = netlist.add_cell(
                    node.label.clone(),
                    CellKind::CustomInst {
                        component_id: comp_ref.id.0.clone(),
                        version: comp_ref.version,
                    },
                    cell_width,
                    inputs,
                    outputs,
                );
                node_to_cell.insert(node.id, cid);
            }
        }
    }

    // 9. Multi-driver check: warn when >1 strong non-tristate driver shares a net.
    let mut strong_drivers: BTreeMap<NetId, Vec<String>> = BTreeMap::new();
    for port in &netlist.ports {
        if matches!(port.dir, PortDir::Input)
            && let Some(&nid) = netlist.port_nets.get(&port.name)
        {
            strong_drivers
                .entry(nid)
                .or_default()
                .push(format!("input port '{}'", port.name));
        }
    }
    for cell in &netlist.cells {
        let is_weak_or_tristate = matches!(
            cell.kind,
            CellKind::TriBuf | CellKind::PullUp | CellKind::PullDown
        );
        if is_weak_or_tristate {
            continue;
        }
        for (pin, &nid) in &cell.outputs {
            strong_drivers
                .entry(nid)
                .or_default()
                .push(format!("{}.{}", cell.name, pin));
        }
    }
    for (nid, drivers) in strong_drivers {
        if drivers.len() > 1 {
            let net_name = netlist
                .net(nid)
                .map(|n| n.name.as_str())
                .unwrap_or("unknown");
            diagnostics.push(
                Diagnostic::warning(
                    SourceKind::Schematic,
                    "SCH-W002",
                    format!(
                        "Net '{}' has multiple strong drivers ({}); contention will produce 'X'",
                        net_name,
                        drivers.join(", ")
                    ),
                )
                .with_hint(
                    "Use TriBuf cells for a shared bus, or remove the duplicate driver connection.",
                ),
            );
        }
    }

    SchematicCompileResult {
        netlist,
        diagnostics,
        pin_to_net,
        node_to_cell,
        probes,
    }
}

/// Optional pins (like `rst` or `en` on DFF/SRAM) don't emit unconnected-input warnings.
fn is_optional_input_pin(kind: &CellKind, pin_name: &str) -> bool {
    match kind {
        CellKind::Dff { .. } => matches!(pin_name, "rst" | "rst_n" | "en" | "ce"),
        CellKind::Sram { .. } => matches!(pin_name, "rst" | "en" | "re"),
        CellKind::Bl16Core { .. } | CellKind::BitPioCore { .. } => {
            matches!(pin_name, "rst" | "rst_n" | "ena" | "ui_in" | "uio_in")
        }
        _ => false,
    }
}
