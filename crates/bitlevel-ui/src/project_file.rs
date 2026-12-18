//! `.bitlevel` project files and `bitlevel1:` share codes.
//!
//! A project holds everything needed to reopen a creation on another machine: the board (nodes,
//! positions, wires, tunnels), the player-packaged ICs it uses, every code buffer, the bench mode,
//! the input switch states, and where it came from. It never holds paths, user or machine names.
//!
//! Everything read from outside is untrusted: [`ProjectFile::from_json`] checks the header,
//! rebuilds the board with fresh ids (so a dangling wire can never reach the simulator), and
//! bounds every number that sizes an allocation.

use crate::controller::{BenchMode, EditorTab};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bitlevel_core::{
    CellKind, ComponentRef, CustomComponentDef, LogicVec, Netlist, PinId, SchematicGraph,
    SchematicNodeKind,
};
use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::io::{Read as _, Write as _};

/// `format` field every project carries.
pub const FORMAT: &str = "bitlevel";
/// Newest project version this build reads and the one it writes.
pub const VERSION: u32 = 1;
/// File extension, without the dot.
pub const EXTENSION: &str = "bitlevel";
/// Prefix of a share code: `bitlevel1:` + base64url(deflate(json)).
pub const SHARE_PREFIX: &str = "bitlevel1:";
/// Largest project JSON accepted, from a file or after inflating a share code.
pub const MAX_JSON_BYTES: usize = 4 * 1024 * 1024;
/// Longest share code accepted or produced (fits long chat messages, not novels).
pub const MAX_SHARE_CODE_CHARS: usize = 100_000;

/// Widest bus any port, pin, wire or net may claim.
const MAX_WIDTH: usize = 1024;
/// Most mux select bits (2^n data inputs).
const MAX_SELECT_BITS: usize = 16;
/// Largest SRAM depth / ROM image.
const MAX_MEMORY_WORDS: usize = 1 << 20;
const MAX_TITLE_CHARS: usize = 120;

/// A saved or shared sandbox creation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectFile {
    pub format: String,
    pub version: u32,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub origin: ProjectOrigin,
    pub bench_mode: BenchMode,
    pub editor_tab: EditorTab,
    pub board: SchematicGraph,
    /// Player-packaged ICs the board uses (built-in reference ICs ship with the game).
    #[serde(default)]
    pub custom_ics: Vec<CustomComponentDef>,
    #[serde(default)]
    pub code: ProjectCode,
    /// Input switch states by port name.
    #[serde(default)]
    pub inputs: BTreeMap<String, LogicVec>,
    /// The player's parts around a synthesized circuit (Verilog boards), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<SchematicGraph>,
    /// Keys bound to the synthesized circuit's 1-bit inputs, by port name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub port_keys: BTreeMap<String, String>,
}

/// Every code buffer of the bench.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectCode {
    pub verilog: String,
    pub bl16_asm: String,
    pub bitpio_asm: String,
    pub tiny_c: String,
}

/// The sandbox preset or mission a project started from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum ProjectOrigin {
    Sandbox(String),
    Level(String),
}

/// Why a project or share code could not be opened. `Display` is the player-facing toast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectError {
    NotAProject,
    NewerVersion,
    Damaged,
    TooLarge,
    BadShareCode,
    ShareCodeTooLarge,
}

impl fmt::Display for ProjectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotAProject => "This isn't a BitLevel project.",
            Self::NewerVersion => "This project needs a newer version of BitLevel.",
            Self::Damaged => "This project is damaged and can't be opened.",
            Self::TooLarge => "This project is too large to open.",
            Self::BadShareCode => "That isn't a BitLevel share code.",
            Self::ShareCodeTooLarge => {
                "This board is too big for a share code. Save it as a file instead."
            }
        })
    }
}

impl std::error::Error for ProjectError {}

/// Just enough to tell a BitLevel project (and its version) from anything else.
#[derive(Deserialize)]
struct Header {
    format: String,
    version: u32,
}

impl ProjectFile {
    /// Pretty JSON for a `.bitlevel` file.
    pub fn to_json(&self) -> String {
        // A tree of strings, numbers and string-keyed maps always serializes.
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// Parse and validate untrusted project JSON.
    pub fn from_json(json: &str) -> Result<Self, ProjectError> {
        if json.len() > MAX_JSON_BYTES {
            return Err(ProjectError::TooLarge);
        }
        let header: Header =
            serde_json::from_str(json).map_err(|_| ProjectError::NotAProject)?;
        if header.format != FORMAT || header.version == 0 {
            return Err(ProjectError::NotAProject);
        }
        if header.version > VERSION {
            return Err(ProjectError::NewerVersion);
        }
        let raw: Self = match serde_json::from_str(json) {
            Ok(p) => p,
            Err(_) if json.contains("\"Control\"") => {
                let mut val: serde_json::Value =
                    serde_json::from_str(json).map_err(|_| ProjectError::Damaged)?;
                upgrade_legacy_control_nodes(&mut val);
                serde_json::from_value(val).map_err(|_| ProjectError::Damaged)?
            }
            Err(_) => return Err(ProjectError::Damaged),
        };
        raw.sanitized()
    }

    /// Compact share code: `bitlevel1:` + base64url (no padding) of deflated compact JSON.
    pub fn to_share_code(&self) -> Result<String, ProjectError> {
        let json = serde_json::to_vec(self).map_err(|_| ProjectError::Damaged)?;
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::best());
        enc.write_all(&json).map_err(|_| ProjectError::Damaged)?;
        let packed = enc.finish().map_err(|_| ProjectError::Damaged)?;
        let code = format!("{SHARE_PREFIX}{}", URL_SAFE_NO_PAD.encode(packed));
        if code.len() > MAX_SHARE_CODE_CHARS {
            return Err(ProjectError::ShareCodeTooLarge);
        }
        Ok(code)
    }

    /// Decode an untrusted share code (whitespace that chat apps insert is ignored).
    pub fn from_share_code(text: &str) -> Result<Self, ProjectError> {
        let text = text.trim();
        if text.len() > MAX_SHARE_CODE_CHARS {
            return Err(ProjectError::ShareCodeTooLarge);
        }
        let body: String = text
            .strip_prefix(SHARE_PREFIX)
            .ok_or(ProjectError::BadShareCode)?
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let packed = URL_SAFE_NO_PAD
            .decode(body)
            .map_err(|_| ProjectError::BadShareCode)?;
        // Cap the inflated size so a tiny code can't expand into gigabytes.
        let mut json = Vec::new();
        DeflateDecoder::new(packed.as_slice())
            .take(MAX_JSON_BYTES as u64 + 1)
            .read_to_end(&mut json)
            .map_err(|_| ProjectError::BadShareCode)?;
        if json.len() > MAX_JSON_BYTES {
            return Err(ProjectError::TooLarge);
        }
        let json = String::from_utf8(json).map_err(|_| ProjectError::BadShareCode)?;
        Self::from_json(&json).map_err(|err| match err {
            ProjectError::NotAProject => ProjectError::BadShareCode,
            other => other,
        })
    }

    /// File name suggested in the save dialog, from the title (`Half adder` -> `half-adder.bitlevel`).
    pub fn suggested_file_name(&self) -> String {
        let mut slug = String::new();
        for c in self.title.chars() {
            if c.is_alphanumeric() {
                slug.extend(c.to_lowercase());
            } else if !slug.is_empty() && !slug.ends_with('-') {
                slug.push('-');
            }
        }
        let slug = slug.trim_end_matches('-');
        let slug = if slug.is_empty() { "board" } else { slug };
        format!("{slug}.{EXTENSION}")
    }

    fn sanitized(mut self) -> Result<Self, ProjectError> {
        self.title = clamp_chars(self.title.trim(), MAX_TITLE_CHARS);
        if self.title.is_empty() {
            self.title = "Untitled board".into();
        }
        self.board = sanitize_graph(&self.board, SchematicGraph::new(""))?;
        if let Some(layer) = &self.layer {
            self.layer = Some(sanitize_graph(layer, crate::board_layer::empty_layer(""))?);
        }
        for def in &mut self.custom_ics {
            check_ic_id(&def.component_ref)?;
            check_netlist(&def.netlist)?;
            if let Some(graph) = &def.schematic {
                def.schematic = Some(sanitize_graph(graph, SchematicGraph::new(""))?);
            }
            def.is_reference_library = false;
        }
        if self.inputs.values().any(|v| v.width() > MAX_WIDTH) {
            return Err(ProjectError::Damaged);
        }
        // Key bindings: only port names and key names that could be real, and not too many.
        self.port_keys = std::mem::take(&mut self.port_keys)
            .into_iter()
            .filter(|(port, key)| port_name_ok(port) && key_name_ok(key))
            .take(MAX_PORT_KEYS)
            .collect();
        Ok(self)
    }
}

/// Every custom IC a graph places directly.
pub fn ic_refs_in(graph: &SchematicGraph) -> impl Iterator<Item = ComponentRef> + '_ {
    graph.nodes.iter().filter_map(|n| match &n.kind {
        SchematicNodeKind::CustomComponent(r) => Some(r.clone()),
        _ => None,
    })
}

/// Every custom IC a packaged IC instantiates (its schematic and its netlist).
pub fn ic_refs_in_def(def: &CustomComponentDef) -> Vec<ComponentRef> {
    let mut refs: Vec<ComponentRef> = def.schematic.iter().flat_map(ic_refs_in).collect();
    refs.extend(def.netlist.cells.iter().filter_map(|c| match &c.kind {
        CellKind::CustomInst {
            component_id,
            version,
        } => Some(ComponentRef::new(component_id.clone(), *version)),
        _ => None,
    }));
    refs
}

/// Most key bindings a project keeps.
const MAX_PORT_KEYS: usize = 64;

/// A Verilog port name: `[A-Za-z_][A-Za-z0-9_]*`, at most 64 characters.
fn port_name_ok(name: &str) -> bool {
    name.len() <= 64
        && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A key name as the keyboard reports it (`a`, `space`, `f1`, `-`): visible ASCII, at most 16.
fn key_name_ok(key: &str) -> bool {
    !key.is_empty() && key.len() <= 16 && key.chars().all(|c| c.is_ascii_graphic())
}

fn clamp_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// Upgrade Task-12 unit `"Device": "Control"` nodes to `{"Device": {"Control": {}}}` so
/// `bitlevel-core`'s `#[serde(default = "default_halt")]` applies cleanly.
fn upgrade_legacy_control_nodes(root: &mut serde_json::Value) {
    fn upgrade_graph(graph: &mut serde_json::Value) {
        let Some(nodes) = graph.get_mut("nodes").and_then(serde_json::Value::as_array_mut) else {
            return;
        };
        for node in nodes {
            if let Some(dev) = node.pointer_mut("/kind/Device")
                && dev.as_str() == Some("Control")
            {
                *dev = serde_json::json!({ "Control": {} });
            }
        }
    }

    if let Some(board) = root.get_mut("board") {
        upgrade_graph(board);
    }
    if let Some(layer) = root.get_mut("layer") {
        upgrade_graph(layer);
    }
    if let Some(ics) = root.get_mut("custom_ics").and_then(serde_json::Value::as_array_mut) {
        for ic in ics {
            if let Some(sch) = ic.get_mut("schematic") {
                upgrade_graph(sch);
            }
        }
    }
}

fn width_ok(width: usize) -> Result<(), ProjectError> {
    if width <= MAX_WIDTH {
        Ok(())
    } else {
        Err(ProjectError::Damaged)
    }
}

/// IC ids are `[A-Za-z0-9_]+`, the same rule packaging applies.
fn check_ic_id(r: &ComponentRef) -> Result<(), ProjectError> {
    let id = &r.id.0;
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(ProjectError::Damaged);
    }
    Ok(())
}

fn check_cell(kind: &CellKind) -> Result<(), ProjectError> {
    match kind {
        CellKind::Const(v) => width_ok(v.width()),
        CellKind::Dff { reset_value, .. } => width_ok(reset_value.width()),
        CellKind::Mux { select_bits } if *select_bits > MAX_SELECT_BITS => {
            Err(ProjectError::Damaged)
        }
        CellKind::Split { ranges } => ranges
            .iter()
            .try_for_each(|(msb, lsb)| width_ok(*msb).and(width_ok(*lsb))),
        CellKind::Sram { depth, .. } if *depth > MAX_MEMORY_WORDS => Err(ProjectError::Damaged),
        CellKind::Rom { data, .. } if data.len() > MAX_MEMORY_WORDS => Err(ProjectError::Damaged),
        CellKind::Sram { width, .. } | CellKind::Rom { width, .. } => width_ok(*width),
        _ => Ok(()),
    }
}

fn check_kind(kind: &SchematicNodeKind) -> Result<(), ProjectError> {
    match kind {
        SchematicNodeKind::InputPort { width, .. }
        | SchematicNodeKind::OutputPort { width, .. }
        | SchematicNodeKind::InOutPort { width, .. } => width_ok(*width),
        SchematicNodeKind::Primitive(cell) => check_cell(cell),
        SchematicNodeKind::CustomComponent(r) => check_ic_id(r),
        SchematicNodeKind::Probe { .. }
        | SchematicNodeKind::ClockSource { .. }
        | SchematicNodeKind::Device(_)
        | SchematicNodeKind::Editor { .. }
        | SchematicNodeKind::Note { .. } => Ok(()),
    }
}

fn finite(v: bitlevel_core::Vec2) -> bool {
    v.x.is_finite() && v.y.is_finite()
}

/// Rebuild a graph through its own constructors: fresh sequential ids, every wire and tunnel
/// pointing at a real pin, every width bounded.
/// `out` is the empty graph to fill (its ids start where the caller wants them).
fn sanitize_graph(
    src: &SchematicGraph,
    mut out: SchematicGraph,
) -> Result<SchematicGraph, ProjectError> {
    out.name = clamp_chars(&src.name, MAX_TITLE_CHARS);
    if src.viewport.zoom.is_finite() && src.viewport.zoom > 0.0 && finite(src.viewport.pan) {
        out.viewport = src.viewport;
    }

    let mut ids = HashMap::new();
    for node in &src.nodes {
        check_kind(&node.kind)?;
        if !finite(node.position) || !finite(node.size) {
            return Err(ProjectError::Damaged);
        }
        for pin in &node.pins {
            width_ok(pin.width)?;
            if !finite(pin.offset) {
                return Err(ProjectError::Damaged);
            }
        }
        let id = out.add_node(
            node.label.clone(),
            node.kind.clone(),
            node.position,
            node.size,
            node.pins.clone(),
        );
        if let Some(added) = out.nodes.last_mut() {
            added.rotation_quarter_turns = node.rotation_quarter_turns % 4;
        }
        if ids.insert(node.id, (id, node.pins.len())).is_some() {
            return Err(ProjectError::Damaged);
        }
    }

    let map_pin = |pin: PinId| -> Result<PinId, ProjectError> {
        match ids.get(&pin.node) {
            Some(&(node, pin_count)) if usize::from(pin.index) < pin_count => Ok(PinId {
                node,
                index: pin.index,
            }),
            _ => Err(ProjectError::Damaged),
        }
    };

    for wire in &src.wires {
        width_ok(wire.width)?;
        if !wire.waypoints.iter().copied().all(finite) {
            return Err(ProjectError::Damaged);
        }
        out.add_wire(
            map_pin(wire.from)?,
            map_pin(wire.to)?,
            wire.width,
            wire.waypoints.clone(),
        );
        if let Some(added) = out.wires.last_mut() {
            added.net_name = wire.net_name.clone();
        }
    }

    for tunnel in &src.tunnels {
        width_ok(tunnel.width)?;
        if !finite(tunnel.position) {
            return Err(ProjectError::Damaged);
        }
        let attached = tunnel.attached_pin.map(map_pin).transpose()?;
        out.add_tunnel(
            tunnel.net_name.clone(),
            tunnel.width,
            tunnel.position,
            attached,
        );
    }
    Ok(out)
}

/// Net ids are their index; every cell and port must point at a real, bounded net.
fn check_netlist(netlist: &Netlist) -> Result<(), ProjectError> {
    let net_count = netlist.nets.len();
    let net_ok = |id: &bitlevel_core::NetId| {
        if (id.0 as usize) < net_count {
            Ok(())
        } else {
            Err(ProjectError::Damaged)
        }
    };
    for (i, net) in netlist.nets.iter().enumerate() {
        if net.id.0 as usize != i {
            return Err(ProjectError::Damaged);
        }
        width_ok(net.width)?;
    }
    for port in &netlist.ports {
        width_ok(port.width)?;
    }
    netlist.port_nets.values().try_for_each(net_ok)?;
    for cell in &netlist.cells {
        check_cell(&cell.kind)?;
        width_ok(cell.width)?;
        cell.inputs.values().chain(cell.outputs.values()).try_for_each(net_ok)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitlevel_core::{
        CellMetrics, ComponentId, PinLayout, PortDir, Vec2,
    };

    fn pin(name: &str, dir: PortDir, x: f32, y: f32) -> PinLayout {
        PinLayout {
            name: name.into(),
            dir,
            width: 1,
            offset: Vec2::new(x, y),
        }
    }

    fn sample_ic() -> CustomComponentDef {
        let mut inner = SchematicGraph::new("my_not");
        inner.add_node(
            "A",
            SchematicNodeKind::InputPort {
                name: "a".into(),
                width: 1,
                key: None,
            },
            Vec2::new(0.0, 0.0),
            Vec2::new(64.0, 32.0),
            vec![pin("out", PortDir::Output, 64.0, 16.0)],
        );
        CustomComponentDef {
            component_ref: ComponentRef {
                id: ComponentId("MY_NOT".into()),
                version: 1,
            },
            display_name: "My not".into(),
            description: "Custom component packaged from level 1.02".into(),
            is_reference_library: false,
            ports: Vec::new(),
            netlist: Netlist::new("my_not"),
            schematic: Some(inner),
            metrics: CellMetrics::default(),
        }
    }

    fn sample_project() -> ProjectFile {
        let mut board = SchematicGraph::new("half_adder");
        let a = board.add_node(
            "A",
            SchematicNodeKind::InputPort {
                name: "a".into(),
                width: 1,
                key: None,
            },
            Vec2::new(40.0, 80.0),
            Vec2::new(64.0, 32.0),
            vec![pin("out", PortDir::Output, 64.0, 16.0)],
        );
        let nand = board.add_node(
            "U1",
            SchematicNodeKind::Primitive(CellKind::Nand),
            Vec2::new(200.0, 80.0),
            Vec2::new(64.0, 48.0),
            vec![
                pin("a", PortDir::Input, 0.0, 12.0),
                pin("b", PortDir::Input, 0.0, 36.0),
                pin("y", PortDir::Output, 64.0, 24.0),
            ],
        );
        let ic = board.add_node(
            "U2",
            SchematicNodeKind::CustomComponent(ComponentRef::new("MY_NOT", 1)),
            Vec2::new(320.0, 80.0),
            Vec2::new(80.0, 48.0),
            vec![pin("a", PortDir::Input, 0.0, 24.0)],
        );
        board.nodes[2].rotation_quarter_turns = 1;
        board.add_wire(
            PinId { node: a, index: 0 },
            PinId { node: nand, index: 0 },
            1,
            vec![Vec2::new(120.0, 96.0)],
        );
        board.add_wire(
            PinId { node: nand, index: 2 },
            PinId { node: ic, index: 0 },
            1,
            Vec::new(),
        );
        board.add_tunnel("carry", 1, Vec2::new(10.0, 10.0), Some(PinId { node: a, index: 0 }));

        ProjectFile {
            format: FORMAT.into(),
            version: VERSION,
            title: "Half adder".into(),
            description: Some("Two bits in, sum and carry out.".into()),
            origin: ProjectOrigin::Sandbox("sandbox_logic".into()),
            bench_mode: BenchMode::Firmware,
            editor_tab: EditorTab::TinyC,
            board,
            custom_ics: vec![sample_ic()],
            code: ProjectCode {
                verilog: "module m(input a, output y); assign y = ~a; endmodule\n".into(),
                bl16_asm: "LDI r1, 5\nHALT\n".into(),
                bitpio_asm: "set pins, 1\n".into(),
                tiny_c: "int main() { return 0; }\n".into(),
            },
            inputs: BTreeMap::from([("a".to_string(), LogicVec::from_u64(1, 1))]),
            layer: None,
            port_keys: BTreeMap::new(),
        }
    }

    #[::core::prelude::v1::test]
    fn key_bindings_from_a_file_are_sanitized() {
        let mut project = sample_project();
        project.port_keys = BTreeMap::from([
            ("go".to_string(), "space".to_string()),
            ("fire_1".to_string(), "f".to_string()),
            ("bad name".to_string(), "a".to_string()),
            ("x".repeat(65), "a".to_string()),
            ("jump".to_string(), "a\u{7}".to_string()),
            ("left".to_string(), "k".repeat(17)),
            ("up".to_string(), String::new()),
        ]);
        for i in 0..100 {
            project.port_keys.insert(format!("p{i:03}"), "q".into());
        }
        let back = ProjectFile::from_json(&project.to_json()).unwrap();
        assert_eq!(back.port_keys.get("go").map(String::as_str), Some("space"));
        assert_eq!(back.port_keys.get("fire_1").map(String::as_str), Some("f"));
        for dropped in ["bad name", "jump", "left", "up"] {
            assert!(!back.port_keys.contains_key(dropped), "{dropped}");
        }
        assert!(!back.port_keys.contains_key(&"x".repeat(65)));
        assert_eq!(back.port_keys.len(), MAX_PORT_KEYS);
    }

    #[::core::prelude::v1::test]
    fn json_round_trips_board_ics_and_every_code_tab() {
        let project = sample_project();
        let back = ProjectFile::from_json(&project.to_json()).unwrap();
        assert_eq!(back, project);
    }

    #[::core::prelude::v1::test]
    fn project_file_round_trips_device_and_editor_nodes() {
        use bitlevel_core::{DeviceKind, EditorLanguage};
        let mut project = sample_project();
        let kinds = [
            SchematicNodeKind::Device(DeviceKind::MemoryBus),
            SchematicNodeKind::Device(DeviceKind::Cartridge { base: 0x1000_0000, size_reg: 0x3000_0010 }),
            SchematicNodeKind::Device(DeviceKind::Keyboard { base: 0x3000_0004 }),
            SchematicNodeKind::Editor { language: EditorLanguage::Verilog },
            SchematicNodeKind::Note { text: "Hello, board\nline two".into() },
        ];
        for (i, kind) in kinds.into_iter().enumerate() {
            project.board.add_node(
                format!("D{i}"),
                kind,
                Vec2::new(500.0, 100.0 * i as f32),
                Vec2::new(240.0, 160.0),
                vec![pin("bus", PortDir::InOut, 0.0, 32.0)],
            );
        }
        let back = ProjectFile::from_json(&project.to_json()).unwrap();
        assert_eq!(back, project);
        assert_eq!(ProjectFile::from_share_code(&project.to_share_code().unwrap()).unwrap(), project);
    }

    #[::core::prelude::v1::test]
    fn header_is_versioned_and_first_class() {
        let json = sample_project().to_json();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["format"], "bitlevel");
        assert_eq!(value["version"], 1);
        assert_eq!(value["origin"]["kind"], "sandbox");
        assert_eq!(value["bench_mode"], "firmware");
    }

    #[::core::prelude::v1::test]
    fn rejects_other_formats_and_garbage() {
        let mut value: serde_json::Value = serde_json::from_str(&sample_project().to_json()).unwrap();
        value["format"] = "logisim".into();
        assert_eq!(
            ProjectFile::from_json(&value.to_string()),
            Err(ProjectError::NotAProject)
        );
        assert_eq!(ProjectFile::from_json("{}"), Err(ProjectError::NotAProject));
        assert_eq!(ProjectFile::from_json("not json"), Err(ProjectError::NotAProject));
    }

    #[::core::prelude::v1::test]
    fn rejects_newer_versions() {
        let mut value: serde_json::Value = serde_json::from_str(&sample_project().to_json()).unwrap();
        value["version"] = 2.into();
        assert_eq!(
            ProjectFile::from_json(&value.to_string()),
            Err(ProjectError::NewerVersion)
        );
    }

    #[::core::prelude::v1::test]
    fn rejects_wires_to_missing_pins() {
        let mut project = sample_project();
        project.board.wires[0].to.index = 9;
        assert_eq!(
            ProjectFile::from_json(&project.to_json()),
            Err(ProjectError::Damaged)
        );
    }

    #[::core::prelude::v1::test]
    fn rejects_absurd_widths() {
        let mut project = sample_project();
        project.board.nodes[0].kind = SchematicNodeKind::InputPort {
            name: "a".into(),
            width: usize::MAX,
            key: None,
        };
        assert_eq!(
            ProjectFile::from_json(&project.to_json()),
            Err(ProjectError::Damaged)
        );
    }

    #[::core::prelude::v1::test]
    fn share_code_round_trips() {
        let project = sample_project();
        let code = project.to_share_code().unwrap();
        assert!(code.starts_with(SHARE_PREFIX));
        assert!(code.len() < project.to_json().len());
        // Chat apps wrap long lines.
        let wrapped = format!("  {}\n{}  ", &code[..20], &code[20..]);
        assert_eq!(ProjectFile::from_share_code(&wrapped).unwrap(), project);
    }

    #[::core::prelude::v1::test]
    fn share_code_rejects_garbage() {
        for bad in ["", "hello", "bitlevel1:", "bitlevel1:!!!!", "bitlevel1:aGVsbG8"] {
            assert_eq!(
                ProjectFile::from_share_code(bad),
                Err(ProjectError::BadShareCode),
                "{bad:?}"
            );
        }
        let huge = format!("{SHARE_PREFIX}{}", "A".repeat(MAX_SHARE_CODE_CHARS));
        assert_eq!(
            ProjectFile::from_share_code(&huge),
            Err(ProjectError::ShareCodeTooLarge)
        );
    }

    #[::core::prelude::v1::test]
    fn share_code_caps_inflated_size() {
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::best());
        enc.write_all(&vec![b' '; MAX_JSON_BYTES + 10]).unwrap();
        let bomb = format!("{SHARE_PREFIX}{}", URL_SAFE_NO_PAD.encode(enc.finish().unwrap()));
        assert_eq!(ProjectFile::from_share_code(&bomb), Err(ProjectError::TooLarge));
    }

    #[::core::prelude::v1::test]
    fn output_has_no_paths_or_user_names() {
        let json = sample_project().to_json();
        for needle in ["/Users/", "/home/", ":\\", "\\Users\\", "\"path\""] {
            assert!(!json.contains(needle), "found {needle}");
        }
        for var in ["USER", "HOME", "USERNAME", "HOSTNAME"] {
            if let Ok(val) = std::env::var(var)
                && val.len() > 2
            {
                assert!(!json.contains(&val), "found ${var}");
            }
        }
    }

    #[::core::prelude::v1::test]
    fn suggested_file_name_is_a_slug() {
        let mut project = sample_project();
        assert_eq!(project.suggested_file_name(), "half-adder.bitlevel");
        project.title = "  !!  ".into();
        assert_eq!(project.suggested_file_name(), "board.bitlevel");
    }

    #[::core::prelude::v1::test]
    fn loads_old_format_json_without_input_port_key_or_control_halt() {
        let mut value: serde_json::Value = serde_json::from_str(&sample_project().to_json()).unwrap();
        // Strip `key` from InputPort (pre-Task 12a format).
        let input_obj = value["board"]["nodes"][0]["kind"]["InputPort"]
            .as_object_mut()
            .unwrap();
        input_obj.remove("key");

        // Add a legacy Task-12 unit Control node and a Screen missing `flip`.
        let nodes = value["board"]["nodes"].as_array_mut().unwrap();
        nodes.push(serde_json::json!({
            "id": 90,
            "label": "CTRL1",
            "kind": { "Device": "Control" },
            "position": { "x": 100.0, "y": 100.0 },
            "size": { "x": 352.0, "y": 320.0 },
            "rotation_quarter_turns": 0,
            "pins": []
        }));
        nodes.push(serde_json::json!({
            "id": 91,
            "label": "SCR1",
            "kind": { "Device": { "Screen": { "base": 0x2000_0000u32 } } },
            "position": { "x": 500.0, "y": 100.0 },
            "size": { "x": 352.0, "y": 256.0 },
            "rotation_quarter_turns": 0,
            "pins": []
        }));

        let loaded = ProjectFile::from_json(&value.to_string()).expect("legacy project loads");
        assert!(matches!(
            &loaded.board.nodes[0].kind,
            SchematicNodeKind::InputPort { key: None, .. }
        ));
        assert!(loaded.board.nodes.iter().any(|n| matches!(
            n.kind,
            SchematicNodeKind::Device(bitlevel_core::DeviceKind::Control { halt: 0x3000_0014 })
        )));
        assert!(loaded.board.nodes.iter().any(|n| matches!(
            n.kind,
            SchematicNodeKind::Device(bitlevel_core::DeviceKind::Screen {
                base: 0x2000_0000,
                flip: 0x3000_000C
            })
        )));
    }
}
