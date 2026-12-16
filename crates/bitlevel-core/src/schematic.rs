//! Interactive schematic graph model: nodes, pins, orthogonal wires, named net tunnels,
//! immutable versioned custom components (`IC@v1`), and viewport state.

use crate::metrics::CellMetrics;
use crate::netlist::{CellKind, Netlist, PortDef, PortDir};
use serde::{Deserialize, Serialize};

/// 2D world coordinate in schematic canvas space.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// Snap this point to a square grid of spacing `grid`.
    pub fn snap(self, grid: f32) -> Self {
        if grid <= 0.0 {
            return self;
        }
        Self {
            x: (self.x / grid).round() * grid,
            y: (self.y / grid).round() * grid,
        }
    }
}

/// Camera viewport transform for the schematic canvas.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Viewport {
    pub pan: Vec2,
    pub zoom: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            pan: Vec2::new(40.0, 40.0),
            zoom: 1.0,
        }
    }
}

/// Unique identifier for a placed node in a [`SchematicGraph`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NodeId(pub u32);

/// Unique identifier for a pin on a [`SchematicNode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PinId {
    pub node: NodeId,
    pub index: u16,
}

/// Unique identifier for a wire connecting two pins or junctions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct WireId(pub u32);

/// Unique identifier for a named net tunnel portal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TunnelId(pub u32);

/// Stable component library identifier (e.g., `"FULL_ADD"`, `"ALU8"`, `"Ref_RegFile"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ComponentId(pub String);

/// Immutable versioned reference to a custom component (`IC@v1`), preventing edits to old
/// components from silently breaking higher-tier CPU/ASIC schematics.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ComponentRef {
    pub id: ComponentId,
    pub version: u32,
}

impl ComponentRef {
    pub fn new(id: impl Into<String>, version: u32) -> Self {
        Self {
            id: ComponentId(id.into()),
            version,
        }
    }

    pub fn display_tag(&self) -> String {
        format!("{}@v{}", self.id.0, self.version)
    }
}

/// Visual layout and logical metadata for a pin on a schematic node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinLayout {
    pub name: String,
    pub dir: PortDir,
    pub width: usize,
    /// Offset relative to node origin in world coordinates.
    pub offset: Vec2,
}

/// Kind of placed node in a schematic diagram.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SchematicNodeKind {
    /// `key`: while the board has focus, holding this key drives the input to 1.
    InputPort {
        name: String,
        width: usize,
        #[serde(default)]
        key: Option<String>,
    },
    OutputPort { name: String, width: usize },
    InOutPort { name: String, width: usize, pullup: bool },
    Primitive(CellKind),
    CustomComponent(ComponentRef),
    Probe { label: String },
    ClockSource { period_ticks: u32 },
}

/// A placed logic gate, port, probe, or custom IC on the schematic canvas.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SchematicNode {
    pub id: NodeId,
    pub label: String,
    pub kind: SchematicNodeKind,
    pub position: Vec2,
    pub size: Vec2,
    pub rotation_quarter_turns: u8,
    pub pins: Vec<PinLayout>,
}

/// An orthogonal wire route connecting an output pin to an input pin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wire {
    pub id: WireId,
    pub from: PinId,
    pub to: PinId,
    pub width: usize,
    /// Intermediate world-space Manhattan bend points between `from` and `to`.
    pub waypoints: Vec<Vec2>,
    pub net_name: Option<String>,
}

/// A named net tunnel portal (KiCad/Logisim-style) eliminating long-distance wire spaghetti.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NetTunnel {
    pub id: TunnelId,
    pub net_name: String,
    pub width: usize,
    pub position: Vec2,
    pub attached_pin: Option<PinId>,
}

/// Immutable versioned custom component snapshot stored in the player's Component Factory
/// or the verified Reference Library.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomComponentDef {
    pub component_ref: ComponentRef,
    pub display_name: String,
    pub description: String,
    pub is_reference_library: bool,
    pub ports: Vec<PortDef>,
    pub netlist: Netlist,
    pub schematic: Option<SchematicGraph>,
    pub metrics: CellMetrics,
}

/// Complete visual schematic document for a level or subcircuit.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SchematicGraph {
    pub name: String,
    pub nodes: Vec<SchematicNode>,
    pub wires: Vec<Wire>,
    pub tunnels: Vec<NetTunnel>,
    pub viewport: Viewport,
    next_node_id: u32,
    next_wire_id: u32,
    next_tunnel_id: u32,
}

impl SchematicGraph {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Default::default()
        }
    }

    /// Add a node and assign a fresh [`NodeId`].
    pub fn add_node(
        &mut self,
        label: impl Into<String>,
        kind: SchematicNodeKind,
        position: Vec2,
        size: Vec2,
        pins: Vec<PinLayout>,
    ) -> NodeId {
        let id = NodeId(self.next_node_id);
        self.next_node_id += 1;
        self.nodes.push(SchematicNode {
            id,
            label: label.into(),
            kind,
            position,
            size,
            rotation_quarter_turns: 0,
            pins,
        });
        id
    }

    /// Connect two pins with a wire and assign a fresh [`WireId`].
    pub fn add_wire(
        &mut self,
        from: PinId,
        to: PinId,
        width: usize,
        waypoints: Vec<Vec2>,
    ) -> WireId {
        let id = WireId(self.next_wire_id);
        self.next_wire_id += 1;
        self.wires.push(Wire {
            id,
            from,
            to,
            width: width.max(1),
            waypoints,
            net_name: None,
        });
        id
    }

    /// Add a named net tunnel portal.
    pub fn add_tunnel(
        &mut self,
        net_name: impl Into<String>,
        width: usize,
        position: Vec2,
        attached_pin: Option<PinId>,
    ) -> TunnelId {
        let id = TunnelId(self.next_tunnel_id);
        self.next_tunnel_id += 1;
        self.tunnels.push(NetTunnel {
            id,
            net_name: net_name.into(),
            width: width.max(1),
            position,
            attached_pin,
        });
        id
    }

    /// Look up a placed node by [`NodeId`].
    pub fn node(&self, id: NodeId) -> Option<&SchematicNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// Compute the world-space position of a pin.
    pub fn pin_world_pos(&self, pin: PinId) -> Option<Vec2> {
        let node = self.node(pin.node)?;
        let layout = node.pins.get(pin.index as usize)?;
        Some(Vec2::new(
            node.position.x + layout.offset.x,
            node.position.y + layout.offset.y,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schematic_graph_nodes_wires_and_versioned_ref() {
        let mut graph = SchematicGraph::new("not_from_nand");
        let in_a = graph.add_node(
            "A",
            SchematicNodeKind::InputPort {
                name: "a".into(),
                width: 1,
                key: None,
            },
            Vec2::new(16.0, 32.0),
            Vec2::new(48.0, 32.0),
            vec![PinLayout {
                name: "out".into(),
                dir: PortDir::Output,
                width: 1,
                offset: Vec2::new(48.0, 16.0),
            }],
        );
        let nand = graph.add_node(
            "U1",
            SchematicNodeKind::Primitive(CellKind::Nand),
            Vec2::new(128.0, 32.0),
            Vec2::new(80.0, 48.0),
            vec![
                PinLayout {
                    name: "a".into(),
                    dir: PortDir::Input,
                    width: 1,
                    offset: Vec2::new(0.0, 12.0),
                },
                PinLayout {
                    name: "b".into(),
                    dir: PortDir::Input,
                    width: 1,
                    offset: Vec2::new(0.0, 36.0),
                },
                PinLayout {
                    name: "y".into(),
                    dir: PortDir::Output,
                    width: 1,
                    offset: Vec2::new(80.0, 24.0),
                },
            ],
        );

        let w = graph.add_wire(
            PinId { node: in_a, index: 0 },
            PinId { node: nand, index: 0 },
            1,
            vec![Vec2::new(96.0, 48.0)],
        );
        assert_eq!(w, WireId(0));
        assert_eq!(
            graph.pin_world_pos(PinId { node: nand, index: 2 }),
            Some(Vec2::new(208.0, 56.0))
        );

        let comp_ref = ComponentRef::new("FULL_ADD", 2);
        assert_eq!(comp_ref.display_tag(), "FULL_ADD@v2");
    }
}
