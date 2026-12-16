//! Bidirectional live `SchematicGraph` / `Netlist` -> clean, idiomatic, commented
//! synthesizable Verilog-2005 RTL emitter for BitLevel's live Schematic <-> Verilog mirror.

use bitlevel_core::{
    Cell, CellKind, CellMetrics, DeviceKind, Diagnostic, LogicVec, NetId, Netlist, PinId, PortDef,
    PortDir, SchematicGraph, SchematicNodeKind, SourceKind, keyboard_port_name,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

/// Convert a visual [`SchematicGraph`] into a canonical [`Netlist`] plus any schematic DRC warnings.
pub fn schematic_to_netlist(schematic: &SchematicGraph) -> (Netlist, Vec<Diagnostic>) {
    let mut diagnostics = Vec::new();
    let mod_name = sanitize_ident(if schematic.name.is_empty() {
        "schematic_top"
    } else {
        &schematic.name
    });
    let mut netlist = Netlist::new(mod_name);

    // Assign every pin a dense union-find index
    let mut pin_to_uf: HashMap<PinId, usize> = HashMap::new();
    let mut uf_pins: Vec<PinId> = Vec::new();
    for node in &schematic.nodes {
        for (idx, _) in node.pins.iter().enumerate() {
            let pid = PinId {
                node: node.id,
                index: idx as u16,
            };
            let id = uf_pins.len();
            pin_to_uf.insert(pid, id);
            uf_pins.push(pid);
        }
    }

    let mut parent: Vec<usize> = (0..uf_pins.len()).collect();
    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    fn union(parent: &mut [usize], a: usize, b: usize) {
        let ra = find(parent, a);
        let rb = find(parent, b);
        if ra != rb {
            parent[rb] = ra;
        }
    }

    // Union pins connected by wires
    for wire in &schematic.wires {
        if let (Some(&a), Some(&b)) = (pin_to_uf.get(&wire.from), pin_to_uf.get(&wire.to)) {
            union(&mut parent, a, b);
        } else {
            diagnostics.push(
                Diagnostic::warning(
                    SourceKind::Schematic,
                    "SCH-W001",
                    format!("Wire {} references an unknown node/pin", wire.id.0),
                )
                .with_hint("Reconnect both ends of the wire to valid component pins."),
            );
        }
    }

    // Union pins sharing named net tunnels
    let mut tunnel_groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for tunnel in &schematic.tunnels {
        if let Some(pin) = tunnel.attached_pin
            && let Some(&uf_idx) = pin_to_uf.get(&pin)
        {
            tunnel_groups
                .entry(tunnel.net_name.clone())
                .or_default()
                .push(uf_idx);
        }
    }
    for indices in tunnel_groups.values() {
        for pair in indices.windows(2) {
            union(&mut parent, pair[0], pair[1]);
        }
    }

    // Create top-level ports first and remember which union-find root they belong to
    let mut root_to_net: HashMap<usize, NetId> = HashMap::new();
    let mut used_names: BTreeSet<String> = BTreeSet::new();

    for node in &schematic.nodes {
        let port_def_opt = match &node.kind {
            SchematicNodeKind::InputPort { name, width, .. } => {
                Some(PortDef::input(sanitize_ident(name), *width))
            }
            SchematicNodeKind::OutputPort { name, width } => {
                Some(PortDef::output(sanitize_ident(name), *width))
            }
            SchematicNodeKind::InOutPort {
                name,
                width,
                pullup,
            } => Some(PortDef::inout(sanitize_ident(name), *width, *pullup, *pullup)),
            SchematicNodeKind::ClockSource { .. } => {
                let cname = sanitize_ident(if node.label.is_empty() {
                    "clk"
                } else {
                    &node.label
                });
                Some(PortDef::input(cname, 1))
            }
            SchematicNodeKind::Device(DeviceKind::Keyboard { .. }) => {
                Some(PortDef::input(keyboard_port_name(node.id), 8))
            }
            _ => None,
        };

        if let Some(mut pdef) = port_def_opt {
            pdef.name = make_unique_name(&pdef.name, &mut used_names);
            let net_id = netlist.add_port(pdef);
            if matches!(node.kind, SchematicNodeKind::ClockSource { .. })
                && let Some(n) = netlist.nets.get_mut(net_id.0 as usize)
            {
                n.is_clock = true;
            }
            // Bind node's pin 0 to this port net (and its connected component)
            if let Some(&uf_idx) = pin_to_uf.get(&PinId {
                node: node.id,
                index: 0,
            }) {
                let root = find(&mut parent, uf_idx);
                if let Some(&existing_net) = root_to_net.get(&root) {
                    // Two top-level ports wired straight together (e.g., feedthrough `assign out = in`)
                    let (src, dst) = match &node.kind {
                        SchematicNodeKind::OutputPort { .. } => (existing_net, net_id),
                        _ => (net_id, existing_net),
                    };
                    let w = netlist.net(dst).map(|n| n.width).unwrap_or(1);
                    let mut ins = BTreeMap::new();
                    ins.insert("a".into(), src);
                    let mut outs = BTreeMap::new();
                    outs.insert("y".into(), dst);
                    netlist.add_cell(
                        format!("buf_port_{}", node.id.0),
                        CellKind::Buf,
                        w,
                        ins,
                        outs,
                    );
                } else {
                    root_to_net.insert(root, net_id);
                }
            }
        }
    }

    // Preferred names for internal nets from tunnels and labeled wires
    let mut root_preferred_name: HashMap<usize, (String, usize)> = HashMap::new();
    for tunnel in &schematic.tunnels {
        if let Some(pin) = tunnel.attached_pin
            && let Some(&uf_idx) = pin_to_uf.get(&pin)
        {
            let root = find(&mut parent, uf_idx);
            root_preferred_name
                .entry(root)
                .or_insert_with(|| (sanitize_ident(&tunnel.net_name), tunnel.width.max(1)));
        }
    }
    for wire in &schematic.wires {
        if let Some(wname) = &wire.net_name
            && let Some(&uf_idx) = pin_to_uf.get(&wire.from)
        {
            let root = find(&mut parent, uf_idx);
            root_preferred_name
                .entry(root)
                .or_insert_with(|| (sanitize_ident(wname), wire.width.max(1)));
        }
    }

    // Helper to resolve or allocate a NetId for any PinId
    let mut next_wire_idx = 0u32;
    let mut resolve_pin = |pin: PinId, pin_width: usize, netlist: &mut Netlist| -> NetId {
        let uf_idx = pin_to_uf[&pin];
        let root = find(&mut parent, uf_idx);
        if let Some(&existing) = root_to_net.get(&root) {
            return existing;
        }
        let (base_name, width) = root_preferred_name
            .get(&root)
            .cloned()
            .unwrap_or_else(|| {
                let n = format!("n_{next_wire_idx}");
                next_wire_idx += 1;
                (n, pin_width.max(1))
            });
        let name = make_unique_name(&base_name, &mut used_names);
        let net_id = netlist.add_net(name, width.max(pin_width));
        root_to_net.insert(root, net_id);
        net_id
    };

    // Instantiate cells for primitives & custom components
    for node in &schematic.nodes {
        let cell_kind = match &node.kind {
            SchematicNodeKind::Primitive(k) => k.clone(),
            SchematicNodeKind::CustomComponent(cref) => CellKind::CustomInst {
                component_id: cref.id.0.clone(),
                version: cref.version,
            },
            SchematicNodeKind::InputPort { .. }
            | SchematicNodeKind::OutputPort { .. }
            | SchematicNodeKind::InOutPort { .. }
            | SchematicNodeKind::ClockSource { .. }
            | SchematicNodeKind::Probe { .. }
            | SchematicNodeKind::Device(_)
            | SchematicNodeKind::Editor { .. }
            | SchematicNodeKind::Note { .. } => continue,
        };

        let mut ins = BTreeMap::new();
        let mut outs = BTreeMap::new();
        let mut max_w = 1usize;

        for (idx, pin_layout) in node.pins.iter().enumerate() {
            let pid = PinId {
                node: node.id,
                index: idx as u16,
            };
            let net_id = resolve_pin(pid, pin_layout.width, &mut netlist);
            max_w = max_w.max(pin_layout.width.max(1));
            let pname = pin_layout.name.to_ascii_lowercase();
            match pin_layout.dir {
                PortDir::Input => {
                    ins.insert(pname, net_id);
                }
                PortDir::Output | PortDir::InOut => {
                    outs.insert(pname, net_id);
                }
            }
        }

        let cname = sanitize_ident(if node.label.is_empty() {
            "u_cell"
        } else {
            &node.label
        });
        netlist.add_cell(cname, cell_kind, max_w, ins, outs);
    }

    (netlist, diagnostics)
}

/// Emit clean, idiomatic, commented synthesizable Verilog-2005 RTL directly from a [`SchematicGraph`].
pub fn emit_verilog_from_schematic(schematic: &SchematicGraph) -> String {
    let (netlist, _) = schematic_to_netlist(schematic);
    emit_verilog_from_netlist(&netlist)
}

/// Emit clean, idiomatic, commented synthesizable Verilog-2005 RTL directly from a canonical [`Netlist`].
pub fn emit_verilog_from_netlist(netlist: &Netlist) -> String {
    let mod_name = sanitize_ident(if netlist.module_name.is_empty() {
        "bitlevel_module"
    } else {
        &netlist.module_name
    });
    let metrics = CellMetrics::estimate_from_netlist(netlist);

    // Identify which nets are driven by DFF/DLATCH so they can be declared `reg`
    let mut reg_nets: BTreeSet<NetId> = BTreeSet::new();
    for cell in &netlist.cells {
        if matches!(cell.kind, CellKind::Dff { .. } | CellKind::Dlatch) {
            for &out_net in cell.outputs.values() {
                reg_nets.insert(out_net);
            }
        }
    }

    // Build deterministic unique Verilog identifiers for every net
    let mut net_names: HashMap<NetId, String> = HashMap::new();
    let mut used_names: BTreeSet<String> = BTreeSet::new();

    // Reserve port names first
    for port in &netlist.ports {
        if let Some(&nid) = netlist.port_nets.get(&port.name) {
            let clean = make_unique_name(&sanitize_ident(&port.name), &mut used_names);
            net_names.insert(nid, clean);
        }
    }
    for net in &netlist.nets {
        net_names.entry(net.id).or_insert_with(|| {
            let raw = if net.name.is_empty() {
                format!("w_{}", net.id.0)
            } else {
                sanitize_ident(&net.name)
            };
            make_unique_name(&raw, &mut used_names)
        });
    }

    let mut out = String::new();
    let _ = writeln!(
        out,
        "// ============================================================================"
    );
    let _ = writeln!(out, "// BitLevel Synthesizable Verilog-2005 RTL");
    let _ = writeln!(
        out,
        "// Module: {mod_name} | Gates: {} | StdCells: {} | FFs: {}",
        metrics.gate_count, metrics.standard_cells, metrics.flip_flops
    );
    let _ = writeln!(
        out,
        "// ============================================================================"
    );
    let _ = writeln!(out);

    // Module header (ANSI port list)
    if netlist.ports.is_empty() {
        let _ = writeln!(out, "module {mod_name} ();");
    } else {
        let _ = writeln!(out, "module {mod_name} (");
        for (idx, port) in netlist.ports.iter().enumerate() {
            let dir_kw = match port.dir {
                PortDir::Input => "input ",
                PortDir::Output => "output",
                PortDir::InOut => "inout ",
            };
            let nid = netlist.port_nets.get(&port.name).copied();
            let is_reg = port.dir == PortDir::Output
                && nid.map(|id| reg_nets.contains(&id)).unwrap_or(false);
            let kind_kw = if is_reg { "reg " } else { "wire" };
            let range = format_range(port.width);
            let pname = nid
                .and_then(|id| net_names.get(&id))
                .cloned()
                .unwrap_or_else(|| sanitize_ident(&port.name));
            let comma = if idx + 1 < netlist.ports.len() {
                ","
            } else {
                ""
            };
            let _ = writeln!(out, "    {dir_kw} {kind_kw} {range}{pname}{comma}");
        }
        let _ = writeln!(out, ");");
    }

    // Internal net declarations (exclude top-level ports)
    let port_net_set: BTreeSet<NetId> = netlist.port_nets.values().copied().collect();
    let internal_nets: Vec<_> = netlist
        .nets
        .iter()
        .filter(|n| !port_net_set.contains(&n.id))
        .collect();

    if !internal_nets.is_empty() {
        let _ = writeln!(out);
        let _ = writeln!(out, "    // Internal signals");
        for net in &internal_nets {
            let kw = if reg_nets.contains(&net.id) {
                "reg "
            } else {
                "wire"
            };
            let range = format_range(net.width);
            let nname = &net_names[&net.id];
            let _ = writeln!(out, "    {kw} {range}{nname};");
        }
    }

    // Partition cells into Constants, Combinational, Sequential, and Instances
    let mut const_cells = Vec::new();
    let mut comb_cells = Vec::new();
    let mut seq_cells = Vec::new();
    let mut inst_cells = Vec::new();

    for cell in &netlist.cells {
        match &cell.kind {
            CellKind::Const(_) => const_cells.push(cell),
            CellKind::Dff { .. } | CellKind::Dlatch => seq_cells.push(cell),
            CellKind::CustomInst { .. }
            | CellKind::Sram { .. }
            | CellKind::Rom { .. }
            | CellKind::Bl16Core { .. }
            | CellKind::BitPioCore { .. } => inst_cells.push(cell),
            _ => comb_cells.push(cell),
        }
    }

    if !const_cells.is_empty() {
        let _ = writeln!(out);
        let _ = writeln!(out, "    // Constant drivers");
        for cell in const_cells {
            if let CellKind::Const(vec) = &cell.kind
                && let Some(y) = first_output(cell, &net_names)
            {
                let _ = writeln!(out, "    assign {y} = {};", format_verilog_literal(vec));
            }
        }
    }

    if !comb_cells.is_empty() {
        let _ = writeln!(out);
        let _ = writeln!(out, "    // Combinational logic");
        for cell in comb_cells {
            emit_comb_cell(&mut out, cell, netlist, &net_names);
        }
    }

    if !seq_cells.is_empty() {
        let _ = writeln!(out);
        let _ = writeln!(out, "    // Sequential registers");
        for cell in seq_cells {
            emit_seq_cell(&mut out, cell, &net_names);
        }
    }

    if !inst_cells.is_empty() {
        let _ = writeln!(out);
        let _ = writeln!(out, "    // Submodule & memory instances");
        for cell in inst_cells {
            emit_inst_cell(&mut out, cell, &net_names);
        }
    }

    let _ = writeln!(out);
    let _ = writeln!(out, "endmodule");
    out
}

fn emit_comb_cell(
    out: &mut String,
    cell: &Cell,
    netlist: &Netlist,
    net_names: &HashMap<NetId, String>,
) {
    let get_in = |key: &str| -> String {
        cell.inputs
            .get(key)
            .and_then(|id| net_names.get(id))
            .cloned()
            .unwrap_or_else(|| "1'b0".into())
    };
    let get_in_or_nth = |key: &str, idx: usize| -> String {
        cell.inputs
            .get(key)
            .or_else(|| cell.inputs.values().nth(idx))
            .and_then(|id| net_names.get(id))
            .cloned()
            .unwrap_or_else(|| "1'b0".into())
    };
    let y = match first_output(cell, net_names) {
        Some(name) => name,
        None => return,
    };

    match &cell.kind {
        CellKind::Nand => {
            let a = get_in_or_nth("a", 0);
            let b = get_in_or_nth("b", 1);
            let _ = writeln!(out, "    assign {y} = ~({a} & {b});");
        }
        CellKind::And => {
            let a = get_in_or_nth("a", 0);
            let b = get_in_or_nth("b", 1);
            let _ = writeln!(out, "    assign {y} = {a} & {b};");
        }
        CellKind::Or => {
            let a = get_in_or_nth("a", 0);
            let b = get_in_or_nth("b", 1);
            let _ = writeln!(out, "    assign {y} = {a} | {b};");
        }
        CellKind::Nor => {
            let a = get_in_or_nth("a", 0);
            let b = get_in_or_nth("b", 1);
            let _ = writeln!(out, "    assign {y} = ~({a} | {b});");
        }
        CellKind::Xor => {
            let a = get_in_or_nth("a", 0);
            let b = get_in_or_nth("b", 1);
            let _ = writeln!(out, "    assign {y} = {a} ^ {b};");
        }
        CellKind::Xnor => {
            let a = get_in_or_nth("a", 0);
            let b = get_in_or_nth("b", 1);
            let _ = writeln!(out, "    assign {y} = ~({a} ^ {b});");
        }
        CellKind::Not => {
            let a = get_in_or_nth("a", 0);
            let _ = writeln!(out, "    assign {y} = ~{a};");
        }
        CellKind::Buf => {
            let a = get_in_or_nth("a", 0);
            let _ = writeln!(out, "    assign {y} = {a};");
        }
        CellKind::PullUp => {
            let ones = format_verilog_literal(&LogicVec::ones(cell.width));
            let _ = writeln!(out, "    assign {y} = {ones}; // pull-up");
        }
        CellKind::PullDown => {
            let zeros = format_verilog_literal(&LogicVec::zeros(cell.width));
            let _ = writeln!(out, "    assign {y} = {zeros}; // pull-down");
        }
        CellKind::TriBuf => {
            let a = get_in_or_nth("a", 0);
            let en = get_in_or_nth("en", 1);
            let z = format_verilog_literal(&LogicVec::high_z(cell.width));
            let _ = writeln!(out, "    assign {y} = {en} ? {a} : {z};");
        }
        CellKind::Mux { select_bits } => {
            let sel = get_in("sel");
            if *select_bits <= 1 {
                let d0 = get_in_or_nth("d0", 0);
                let d1 = get_in_or_nth("d1", 1);
                let _ = writeln!(out, "    assign {y} = {sel} ? {d1} : {d0};");
            } else {
                let ways = 1usize << (*select_bits).min(6);
                let mut expr = get_in(&format!("d{}", ways - 1));
                for w in (0..ways - 1).rev() {
                    let dw = get_in(&format!("d{w}"));
                    expr = format!("({sel} == {select_bits}'d{w}) ? {dw} : ({expr})");
                }
                let _ = writeln!(out, "    assign {y} = {expr};");
            }
        }
        CellKind::Add => {
            let a = get_in_or_nth("a", 0);
            let b = get_in_or_nth("b", 1);
            let _ = writeln!(out, "    assign {y} = {a} + {b};");
        }
        CellKind::Sub => {
            let a = get_in_or_nth("a", 0);
            let b = get_in_or_nth("b", 1);
            let _ = writeln!(out, "    assign {y} = {a} - {b};");
        }
        CellKind::Mul => {
            let a = get_in_or_nth("a", 0);
            let b = get_in_or_nth("b", 1);
            let _ = writeln!(out, "    assign {y} = {a} * {b};");
        }
        CellKind::DivU | CellKind::RemU | CellKind::Div | CellKind::Rem => {
            let a = get_in_or_nth("a", 0);
            let b = get_in_or_nth("b", 1);
            let op = if matches!(cell.kind, CellKind::DivU | CellKind::Div) { "/" } else { "%" };
            if matches!(cell.kind, CellKind::Div | CellKind::Rem) {
                let _ = writeln!(out, "    assign {y} = $signed({a}) {op} $signed({b});");
            } else {
                let _ = writeln!(out, "    assign {y} = {a} {op} {b};");
            }
        }
        CellKind::Shl => {
            let a = get_in_or_nth("a", 0);
            let b = get_in_or_nth("b", 1);
            let _ = writeln!(out, "    assign {y} = {a} << {b};");
        }
        CellKind::Shr => {
            let a = get_in_or_nth("a", 0);
            let b = get_in_or_nth("b", 1);
            let _ = writeln!(out, "    assign {y} = {a} >> {b};");
        }
        CellKind::Sar => {
            let a = get_in_or_nth("a", 0);
            let b = get_in_or_nth("b", 1);
            let _ = writeln!(out, "    assign {y} = {a} >>> {b};");
        }
        CellKind::Eq => {
            let a = get_in_or_nth("a", 0);
            let b = get_in_or_nth("b", 1);
            let _ = writeln!(out, "    assign {y} = ({a} == {b});");
        }
        CellKind::Lt | CellKind::Ltu => {
            let a = get_in_or_nth("a", 0);
            let b = get_in_or_nth("b", 1);
            let _ = writeln!(out, "    assign {y} = ({a} < {b});");
        }
        CellKind::Split { ranges } => {
            let a = get_in_or_nth("a", 0);
            let src_w = cell
                .inputs
                .get("a")
                .or_else(|| cell.inputs.values().next())
                .and_then(|id| netlist.net(*id))
                .map(|n| n.width)
                .unwrap_or(cell.width);
            for (idx, &(msb, lsb)) in ranges.iter().enumerate() {
                let out_key = format!("y{idx}");
                if let Some(out_net_id) = cell.outputs.get(&out_key)
                    && let Some(out_name) = net_names.get(out_net_id)
                {
                    if src_w == 1 && msb == 0 && lsb == 0 {
                        let _ = writeln!(out, "    assign {out_name} = {a};");
                    } else if msb == lsb {
                        let _ = writeln!(out, "    assign {out_name} = {a}[{msb}];");
                    } else {
                        let _ = writeln!(out, "    assign {out_name} = {a}[{msb}:{lsb}];");
                    }
                }
            }
        }
        CellKind::Concat => {
            let parts: Vec<String> = cell
                .inputs
                .values()
                .filter_map(|id| net_names.get(id).cloned())
                .collect();
            if !parts.is_empty() {
                let _ = writeln!(out, "    assign {y} = {{{}}};", parts.join(", "));
            }
        }
        _ => {}
    }
}

fn emit_seq_cell(out: &mut String, cell: &Cell, net_names: &HashMap<NetId, String>) {
    let q = match cell
        .outputs
        .get("q")
        .or_else(|| cell.outputs.values().next())
        .and_then(|id| net_names.get(id))
    {
        Some(n) => n,
        None => return,
    };
    let d = cell
        .inputs
        .get("d")
        .and_then(|id| net_names.get(id))
        .map(String::as_str)
        .unwrap_or("1'b0");

    match &cell.kind {
        CellKind::Dff {
            async_reset,
            reset_value,
        } => {
            let clk = cell
                .inputs
                .get("clk")
                .and_then(|id| net_names.get(id))
                .map(String::as_str)
                .unwrap_or("clk");
            let rst = cell.inputs.get("rst").and_then(|id| net_names.get(id));
            if *async_reset
                && let Some(rst_name) = rst
            {
                let _ = writeln!(out, "    always @(posedge {clk} or posedge {rst_name}) begin");
                let _ = writeln!(out, "        if ({rst_name})");
                let _ = writeln!(
                    out,
                    "            {q} <= {};",
                    format_verilog_literal(reset_value)
                );
                let _ = writeln!(out, "        else");
                let _ = writeln!(out, "            {q} <= {d};");
                let _ = writeln!(out, "    end");
                return;
            }
            if let Some(rst_name) = rst {
                let _ = writeln!(out, "    always @(posedge {clk}) begin");
                let _ = writeln!(out, "        if ({rst_name})");
                let _ = writeln!(
                    out,
                    "            {q} <= {};",
                    format_verilog_literal(reset_value)
                );
                let _ = writeln!(out, "        else");
                let _ = writeln!(out, "            {q} <= {d};");
                let _ = writeln!(out, "    end");
            } else {
                let _ = writeln!(out, "    always @(posedge {clk}) begin");
                let _ = writeln!(out, "        {q} <= {d};");
                let _ = writeln!(out, "    end");
            }
        }
        CellKind::Dlatch => {
            let en = cell
                .inputs
                .get("en")
                .and_then(|id| net_names.get(id))
                .map(String::as_str)
                .unwrap_or("en");
            let _ = writeln!(out, "    always @(*) begin");
            let _ = writeln!(out, "        if ({en})");
            let _ = writeln!(out, "            {q} = {d};");
            let _ = writeln!(out, "    end");
        }
        _ => {}
    }
}

fn emit_inst_cell(out: &mut String, cell: &Cell, net_names: &HashMap<NetId, String>) {
    let (mod_type, comment) = match &cell.kind {
        CellKind::CustomInst {
            component_id,
            version,
        } => (
            sanitize_ident(component_id),
            format!(" // {component_id}@v{version}"),
        ),
        CellKind::Sram { depth, width } => (
            "bitlevel_sram".into(),
            format!(" // SRAM {depth}x{width}"),
        ),
        CellKind::Rom { width, data } => (
            "bitlevel_rom".into(),
            format!(" // ROM {}x{width}", data.len()),
        ),
        CellKind::Bl16Core { pipelined } => (
            "bl16_core".into(),
            format!(" // BL-16 CPU (pipelined={pipelined})"),
        ),
        CellKind::BitPioCore {
            core_index,
            sm_count,
            fifo_depth,
        } => (
            "bitpio_core".into(),
            format!(" // BitPIO #{core_index} ({sm_count} SMs, FIFO={fifo_depth})"),
        ),
        _ => return,
    };
    let inst_name = sanitize_ident(&cell.name);
    let mut conns = Vec::new();
    for (pin, nid) in &cell.inputs {
        if let Some(nname) = net_names.get(nid) {
            conns.push(format!(".{}({nname})", sanitize_ident(pin)));
        }
    }
    for (pin, nid) in &cell.outputs {
        if let Some(nname) = net_names.get(nid) {
            conns.push(format!(".{}({nname})", sanitize_ident(pin)));
        }
    }
    let _ = writeln!(
        out,
        "    {mod_type} {inst_name} ({});{comment}",
        conns.join(", ")
    );
}

fn first_output(cell: &Cell, net_names: &HashMap<NetId, String>) -> Option<String> {
    cell.outputs
        .get("y")
        .or_else(|| cell.outputs.values().next())
        .and_then(|id| net_names.get(id))
        .cloned()
}

fn format_range(width: usize) -> String {
    if width <= 1 {
        String::new()
    } else {
        format!("[{}:0] ", width - 1)
    }
}

/// Format a [`LogicVec`] as a clean Verilog sized literal (e.g. `1'b0`, `4'b1010`, `8'hFF`, `1'bz`).
pub fn format_verilog_literal(vec: &LogicVec) -> String {
    let w = vec.width();
    if w >= 8 && w.is_multiple_of(4) && vec.is_fully_known() {
        format!("{w}'h{}", vec.to_hex_string())
    } else {
        format!("{w}'b{}", vec.to_bin_string())
    }
}

/// Sanitize an arbitrary label into a valid, keyword-safe Verilog identifier.
pub fn sanitize_ident(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().max(1));
    for (i, ch) in raw.chars().enumerate() {
        let valid = ch.is_ascii_alphanumeric() || ch == '_';
        if i == 0 {
            if ch.is_ascii_alphabetic() || ch == '_' {
                out.push(ch);
            } else if ch.is_ascii_digit() {
                out.push('_');
                out.push(ch);
            } else {
                out.push('_');
            }
        } else if valid {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        out.push_str("sig");
    }
    // Avoid colliding with Verilog reserved keywords
    const KEYWORDS: &[&str] = &[
        "module", "endmodule", "input", "output", "inout", "wire", "reg", "logic", "assign",
        "always", "begin", "end", "if", "else", "case", "default", "endcase", "and", "or",
        "nand", "nor", "xor", "xnor", "not", "buf", "for", "parameter", "localparam",
    ];
    if KEYWORDS.contains(&out.as_str()) {
        out.push_str("_sig");
    }
    out
}

fn make_unique_name(base: &str, used: &mut BTreeSet<String>) -> String {
    if used.insert(base.to_string()) {
        return base.to_string();
    }
    let mut suffix = 1u32;
    loop {
        let candidate = format!("{base}_{suffix}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        suffix += 1;
    }
}
