//! The player's layer on a synthesized board (spec 8d): on a Verilog board the circuit is drawn
//! from the code and can't be edited, but the parts placed around it (the Editor, Notes,
//! devices) are the player's. They live in their own graph, whose ids start at
//! [`LAYER_ID_BASE`], and the board shows both merged into one graph.
//!
//! A layer pin is wired to a circuit port by the port's *name* (a tunnel in the layer graph), so
//! the link survives every re-synthesis. The circuit sits right of the first Editor node, "next
//! to the circuit it produces", and follows it when the Editor moves.

use bitlevel_core::{
    LAYER_ID_BASE, NodeId, PinId, SchematicGraph, SchematicNode, SchematicNodeKind, TunnelId,
    Vec2, Wire, WireId,
};
use std::collections::BTreeMap;

/// Board wire id of the link made from layer tunnel `t`: `LINK_WIRE_BASE + t`.
pub const LINK_WIRE_BASE: u32 = 1 << 25;
/// Room between the Editor and the circuit, and between the circuit and parts it pushes aside.
const GAP: f32 = 96.0;

/// An empty layer.
pub fn empty_layer(name: &str) -> SchematicGraph {
    SchematicGraph::with_id_base(name, LAYER_ID_BASE)
}

/// Board wire id of a link.
pub fn link_wire_id(tunnel: TunnelId) -> WireId {
    WireId(LINK_WIRE_BASE.wrapping_add(tunnel.0))
}

/// The layer tunnel behind a board wire, if the wire is a link.
pub fn link_tunnel(wire: WireId) -> Option<TunnelId> {
    (wire.0 >= LINK_WIRE_BASE + LAYER_ID_BASE).then(|| TunnelId(wire.0 - LINK_WIRE_BASE))
}

/// Top-left and bottom-right corners of every node of `g`.
pub fn bounds(g: &SchematicGraph) -> Option<(Vec2, Vec2)> {
    let mut it = g.nodes.iter();
    let first = it.next()?;
    let mut lo = first.position;
    let mut hi = Vec2::new(first.position.x + first.size.x, first.position.y + first.size.y);
    for n in it {
        lo = Vec2::new(lo.x.min(n.position.x), lo.y.min(n.position.y));
        hi = Vec2::new(hi.x.max(n.position.x + n.size.x), hi.y.max(n.position.y + n.size.y));
    }
    Some((lo, hi))
}

/// How far the circuit moves from where the layout put it: its top-left goes right of the first
/// Editor node (top-aligned). Without an Editor it stays put.
pub fn circuit_offset(circuit: &SchematicGraph, layer: &SchematicGraph) -> Vec2 {
    let editor = layer
        .nodes
        .iter()
        .find(|n| matches!(n.kind, SchematicNodeKind::Editor { .. }));
    match (editor, bounds(circuit)) {
        (Some(e), Some((lo, _))) => Vec2::new(
            e.position.x + e.size.x + GAP - lo.x,
            e.position.y - lo.y,
        ),
        _ => Vec2::default(),
    }
}

/// Where the circuit sits on the board (its corners after [`circuit_offset`]).
pub fn circuit_rect(circuit: &SchematicGraph, layer: &SchematicGraph) -> Option<(Vec2, Vec2)> {
    let (lo, hi) = bounds(circuit)?;
    let d = circuit_offset(circuit, layer);
    Some((Vec2::new(lo.x + d.x, lo.y + d.y), Vec2::new(hi.x + d.x, hi.y + d.y)))
}

/// The board: the circuit (moved beside the Editor; 1-bit inputs get their key from
/// `port_keys`), then the layer's nodes and wires, then one wire per link whose port exists.
pub fn merge(
    circuit: &SchematicGraph,
    port_to_node: &BTreeMap<String, NodeId>,
    layer: &SchematicGraph,
    port_keys: &BTreeMap<String, String>,
) -> SchematicGraph {
    let d = circuit_offset(circuit, layer);
    let mut board = circuit.clone();
    for n in &mut board.nodes {
        n.position = Vec2::new(n.position.x + d.x, n.position.y + d.y);
        if let SchematicNodeKind::InputPort { name, width: 1, key } = &mut n.kind {
            *key = port_keys.get(name).cloned();
        }
    }
    for w in &mut board.wires {
        for p in &mut w.waypoints {
            *p = Vec2::new(p.x + d.x, p.y + d.y);
        }
    }
    board.tunnels.clear();
    append_layer(&mut board, port_to_node, layer);
    board
}

/// Append `layer`'s nodes, wires, and port-link wires onto a `board` whose prefix already holds
/// the translated synthesized circuit. Used by [`merge`] and by incremental layer-only updates
/// (so dragging a device or note never clones the synthesized CPU circuit).
pub fn append_layer(
    board: &mut SchematicGraph,
    port_to_node: &BTreeMap<String, NodeId>,
    layer: &SchematicGraph,
) {
    board.nodes.extend(layer.nodes.iter().cloned());
    board.wires.extend(layer.wires.iter().cloned());
    for t in &layer.tunnels {
        let (Some(pin), Some(&port)) = (t.attached_pin, port_to_node.get(&t.net_name)) else {
            continue;
        };
        if board.node(port).is_none_or(|n| n.pins.is_empty()) {
            continue;
        }
        // Left pin first: the board's router draws left-to-right wires cleanly.
        let port_pin = PinId { node: port, index: 0 };
        let x = |p: PinId| board.pin_world_pos(p).map_or(0.0, |v| v.x);
        let (from, to) = if x(port_pin) <= x(pin) { (port_pin, pin) } else { (pin, port_pin) };
        board.wires.push(Wire {
            id: link_wire_id(t.id),
            from,
            to,
            width: t.width,
            waypoints: Vec::new(),
            net_name: Some(t.net_name.clone()),
        });
    }
}

fn overlaps(n: &SchematicNode, lo: Vec2, hi: Vec2) -> bool {
    n.position.x < hi.x
        && n.position.x + n.size.x > lo.x
        && n.position.y < hi.y
        && n.position.y + n.size.y > lo.y
}

/// The circuit grew into the player's parts: push every part right of the circuit's left edge
/// (the Editor stays) far enough that none overlaps it. Returns whether anything moved.
// ponytail: one shift for the whole right side keeps the arrangement; it never moves parts back.
pub fn make_room(layer: &mut SchematicGraph, circuit: (Vec2, Vec2)) -> bool {
    let (lo, hi) = circuit;
    let movable = |n: &SchematicNode| {
        !matches!(n.kind, SchematicNodeKind::Editor { .. }) && n.position.x >= lo.x
    };
    let shift = layer
        .nodes
        .iter()
        .filter(|n| movable(n) && overlaps(n, lo, hi))
        .map(|n| hi.x + GAP - n.position.x)
        .fold(0.0f32, f32::max);
    if shift <= 0.0 {
        return false;
    }
    let shift = (shift / 16.0).ceil() * 16.0;
    for n in layer.nodes.iter_mut().filter(|n| movable(n)) {
        n.position.x += shift;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitlevel_core::{DeviceKind, EditorLanguage, PinLayout, PortDir};

    fn port(g: &mut SchematicGraph, name: &str, x: f32) -> NodeId {
        g.add_node(
            name,
            SchematicNodeKind::InputPort { name: name.into(), width: 1, key: None },
            Vec2::new(x, 0.0),
            Vec2::new(64.0, 32.0),
            vec![PinLayout {
                name: "out".into(),
                dir: PortDir::Output,
                width: 1,
                offset: Vec2::new(64.0, 16.0),
            }],
        )
    }

    #[::core::prelude::v1::test]
    fn layer_sits_beside_the_circuit_and_links_by_port_name() {
        let mut circuit = SchematicGraph::new("c");
        let go = port(&mut circuit, "go", 40.0);
        let ports = BTreeMap::from([("go".to_string(), go)]);
        let mut layer = empty_layer("l");
        layer.add_node(
            "ED1",
            SchematicNodeKind::Editor { language: EditorLanguage::Verilog },
            Vec2::new(0.0, 0.0),
            Vec2::new(480.0, 320.0),
            Vec::new(),
        );
        let (size, pins) = DeviceKind::Timer { base: 8 }.geometry();
        let timer = layer.add_node("TMR1", SchematicNodeKind::Device(DeviceKind::Timer { base: 8 }), Vec2::new(600.0, 0.0), size, pins);
        assert!(timer.0 >= LAYER_ID_BASE);
        let t = layer.add_tunnel("go", 1, Vec2::default(), Some(PinId { node: timer, index: 0 }));
        let keys = BTreeMap::from([("go".to_string(), "space".to_string())]);

        let board = merge(&circuit, &ports, &layer, &keys);
        let go_node = board.node(go).unwrap();
        assert_eq!(go_node.position, Vec2::new(480.0 + GAP, 0.0), "right of the Editor");
        assert!(matches!(&go_node.kind, SchematicNodeKind::InputPort { key: Some(k), .. } if k == "space"));
        let link = board.wires.iter().find(|w| w.id == link_wire_id(t)).expect("link wire");
        assert_eq!((link.from.node, link.to.node), (go, timer));
        assert_eq!(link_tunnel(link.id), Some(t));
        assert_eq!(link_tunnel(WireId(3)), None);

        // The timer overlaps the moved circuit: it is pushed right, the Editor stays.
        let rect = circuit_rect(&circuit, &layer).unwrap();
        assert!(make_room(&mut layer, rect));
        assert_eq!(layer.node(timer).unwrap().position.x, 744.0);
        assert_eq!(layer.nodes[0].position.x, 0.0);
        assert!(!make_room(&mut layer, rect), "nothing left to move");

        // A link to a port the code no longer has is simply not drawn.
        let board = merge(&circuit, &BTreeMap::new(), &layer, &keys);
        assert!(board.wires.iter().all(|w| w.id != link_wire_id(t)));
    }

    #[::core::prelude::v1::test]
    fn incremental_append_matches_full_merge() {
        let mut circuit = SchematicGraph::new("c");
        let go = port(&mut circuit, "go", 40.0);
        let ports = BTreeMap::from([("go".to_string(), go)]);
        let mut layer = empty_layer("l");
        layer.add_node(
            "ED1",
            SchematicNodeKind::Editor { language: EditorLanguage::Verilog },
            Vec2::new(0.0, 0.0),
            Vec2::new(480.0, 320.0),
            Vec::new(),
        );
        let (size, pins) = DeviceKind::Timer { base: 8 }.geometry();
        let timer = layer.add_node("TMR1", SchematicNodeKind::Device(DeviceKind::Timer { base: 8 }), Vec2::new(600.0, 0.0), size, pins);
        layer.add_tunnel("go", 1, Vec2::default(), Some(PinId { node: timer, index: 0 }));

        let mut cached = merge(&circuit, &ports, &layer, &BTreeMap::new());
        // Drag the timer without moving the Editor: incremental update matches full merge.
        layer.nodes[1].position = Vec2::new(680.0, 64.0);
        cached.nodes.truncate(circuit.nodes.len());
        cached.wires.truncate(circuit.wires.len());
        append_layer(&mut cached, &ports, &layer);
        assert_eq!(cached, merge(&circuit, &ports, &layer, &BTreeMap::new()));
    }
}
