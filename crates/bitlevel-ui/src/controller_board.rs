//! Board selection, device/node settings, Terminal I/O, live Keyboard input, and group
//! copy/paste extracted from `controller.rs`.

use super::{next_unique_node_label, BenchMode, EditDefinitionSession, EditorTab, GameController};
use crate::keys::PressedKeyInfo;
use bitlevel_core::{
    CellKind, CellMetrics, ComponentRef, CustomComponentDef, DeviceKind, LogicVec, NodeId,
    PinId, PinLayout, PortDir, SchematicGraph, SchematicNodeKind, Vec2,
};
use bitlevel_curriculum::UserComponentLibrary;
use bitlevel_sim::{ComponentLibrary, compile_schematic};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

/// Last bytes a Terminal node keeps.
const TERMINAL_KEEP: usize = 4096;
/// Grid offset applied per paste step so pasted groups do not stack on top of the source.
const PASTE_STEP_WORLD: f32 = 32.0;

/// Clipboard payload for a copied group of board nodes and their internal wires.
#[derive(Debug, Clone)]
pub(crate) struct GroupClipboard {
    nodes: Vec<ClipboardNode>,
    wires: Vec<ClipboardWire>,
    paste_count: u32,
}

#[derive(Debug, Clone)]
struct ClipboardNode {
    kind: SchematicNodeKind,
    position: Vec2,
    size: Vec2,
    rotation_quarter_turns: u8,
    pins: Vec<PinLayout>,
}

#[derive(Debug, Clone)]
struct ClipboardWire {
    from_idx: usize,
    from_pin: u16,
    to_idx: usize,
    to_pin: u16,
    width: usize,
    waypoints: Vec<Vec2>,
    net_name: Option<String>,
}

impl GameController {
    /// Delete every selected node (fixed level I/O ports stay) and their wires, as one undo step.
    pub fn delete_selected(&mut self) {
        let ids: Vec<NodeId> = self.selected.iter().copied().chain(self.selected_node).collect();
        self.delete_nodes(&ids);
    }

    // -----------------------------------------------------------------------
    // Selection (spec 8g): click selects one, Shift-click toggles, box select, Esc clears
    // -----------------------------------------------------------------------

    /// Click on a node: select just it, or with `additive` (Shift) add / remove it.
    pub fn click_node(&mut self, id: NodeId, additive: bool) {
        if !additive {
            self.selected.clear();
        }
        if self.selected.insert(id) {
            self.selected_node = Some(id);
        } else {
            self.selected.remove(&id);
            if self.selected_node == Some(id) {
                self.selected_node = None;
            }
        }
        self.release_keyboard();
    }

    /// Select the nodes whose bounds touch the rectangle `a`–`b` (world units); `additive`
    /// keeps the current selection.
    pub fn box_select(&mut self, a: Vec2, b: Vec2, additive: bool) {
        if !additive {
            self.selected.clear();
        }
        let hits = crate::schematic_canvas::nodes_in_world_rect(self.board_graph(), a, b);
        self.selected.extend(hits);
        self.selected_node = None;
        self.release_keyboard();
    }

    /// Esc / click on empty board.
    pub fn clear_selection(&mut self) {
        self.selected.clear();
        self.selected_node = None;
        self.release_keyboard();
    }

    /// Drop selection entries whose node no longer exists (after undo, a recompile, a delete).
    /// Runs every frame, so it is one pass over the nodes and allocates only when something is stale.
    pub fn prune_selection(&mut self) {
        if self.selected.is_empty() && self.selected_node.is_none() {
            return;
        }
        let graph = self.board_graph();
        let live = graph.nodes.iter().filter(|n| self.selected.contains(&n.id)).count();
        let primary_ok = self
            .selected_node
            .is_none_or(|id| graph.nodes.iter().any(|n| n.id == id));
        if live != self.selected.len() {
            let ids: BTreeSet<NodeId> = graph.nodes.iter().map(|n| n.id).collect();
            self.selected.retain(|id| ids.contains(id));
        }
        if !primary_ok {
            self.selected_node = None;
        }
    }

    // -----------------------------------------------------------------------
    // Copy-pasteable groups
    // -----------------------------------------------------------------------

    /// Copy the currently selected editable nodes and all wires connecting them internally.
    /// Returns the number of nodes copied (`0` if nothing copyable is selected).
    pub fn copy_selected_group(&mut self) -> usize {
        let selected_ids: BTreeSet<NodeId> = self
            .selected
            .iter()
            .copied()
            .chain(self.selected_node)
            .collect();
        if selected_ids.is_empty() {
            return 0;
        }
        let free_build = self.is_free_build() || self.editing_component().is_some();
        let graph = self.edit_graph();
        let mut id_to_idx: BTreeMap<NodeId, usize> = BTreeMap::new();
        let mut nodes = Vec::new();
        for node in &graph.nodes {
            if !selected_ids.contains(&node.id) {
                continue;
            }
            // Fixed campaign I/O ports belong to the mission spec and must not be duplicated.
            if !free_build
                && matches!(
                    node.kind,
                    SchematicNodeKind::InputPort { .. }
                        | SchematicNodeKind::OutputPort { .. }
                        | SchematicNodeKind::InOutPort { .. }
                )
            {
                continue;
            }
            let idx = nodes.len();
            id_to_idx.insert(node.id, idx);
            nodes.push(ClipboardNode {
                kind: node.kind.clone(),
                position: node.position,
                size: node.size,
                rotation_quarter_turns: node.rotation_quarter_turns,
                pins: node.pins.clone(),
            });
        }
        if nodes.is_empty() {
            return 0;
        }
        let wires = graph
            .wires
            .iter()
            .filter_map(|w| {
                let from_idx = *id_to_idx.get(&w.from.node)?;
                let to_idx = *id_to_idx.get(&w.to.node)?;
                Some(ClipboardWire {
                    from_idx,
                    from_pin: w.from.index,
                    to_idx,
                    to_pin: w.to.index,
                    width: w.width,
                    waypoints: w.waypoints.clone(),
                    net_name: w.net_name.clone(),
                })
            })
            .collect();
        let count = nodes.len();
        self.group_clipboard = Some(GroupClipboard {
            nodes,
            wires,
            paste_count: 0,
        });
        count
    }

    /// Paste the copied group onto the active editable graph with a clean grid offset, remapped
    /// node IDs, unique labels, and a single atomic undo entry. Returns the newly created node IDs.
    pub fn paste_group(&mut self) -> Vec<NodeId> {
        if !self.board_takes_edits() {
            return Vec::new();
        }
        let free_build = self.is_free_build();
        let unlocked = (!free_build).then(|| self.unlocked_dock_kinds());
        let available_ics = (!free_build).then(|| self.available_components());
        let Some(mut clip) = self.group_clipboard.take() else {
            return Vec::new();
        };

        // On campaign missions, reject locked parts so copy-paste cannot bypass tier unlocks,
        // while matching Probe labels, width-adapted Splitters, and available CustomComponents.
        let editing_comp = self.editing_component().is_some();
        let cycle_conflict = clip.nodes.iter().any(|n| {
            matches!(
                &n.kind,
                SchematicNodeKind::CustomComponent(r) if self.would_component_create_cycle(r)
            )
        });
        let allowed = !cycle_conflict
            && unlocked.as_ref().is_none_or(|tray| {
                let ics = available_ics.as_deref().unwrap_or(&[]);
                clip.nodes.iter().all(|n| {
                    (editing_comp
                        && matches!(
                            n.kind,
                            SchematicNodeKind::InputPort { .. }
                                | SchematicNodeKind::OutputPort { .. }
                                | SchematicNodeKind::InOutPort { .. }
                        ))
                        || node_kind_allowed_in_mission(&n.kind, tray, ics, &self.save_bundle)
                })
            });
        if !allowed || clip.nodes.is_empty() {
            self.group_clipboard = Some(clip);
            return Vec::new();
        }

        clip.paste_count = clip.paste_count.saturating_add(1);
        let step = PASTE_STEP_WORLD * clip.paste_count as f32;
        let offset = Vec2::new(step, step);

        self.push_undo();
        let mut new_ids = Vec::with_capacity(clip.nodes.len());
        let mut has_new_ports = false;

        for node in &clip.nodes {
            let prefix = crate::gate_shapes::node_label_prefix(&node.kind);
            let label = next_unique_node_label(self.edit_graph(), prefix);
            let kind = match &node.kind {
                SchematicNodeKind::InputPort { width, key, .. } => {
                    has_new_ports = true;
                    SchematicNodeKind::InputPort {
                        name: label.clone(),
                        width: *width,
                        key: key.clone(),
                    }
                }
                SchematicNodeKind::OutputPort { width, .. } => {
                    has_new_ports = true;
                    SchematicNodeKind::OutputPort {
                        name: label.clone(),
                        width: *width,
                    }
                }
                SchematicNodeKind::InOutPort { width, pullup, .. } => {
                    has_new_ports = true;
                    SchematicNodeKind::InOutPort {
                        name: label.clone(),
                        width: *width,
                        pullup: *pullup,
                    }
                }
                SchematicNodeKind::Probe { .. } => SchematicNodeKind::Probe {
                    label: label.clone(),
                },
                other => other.clone(),
            };
            let pos = Vec2::new(node.position.x + offset.x, node.position.y + offset.y).snap(16.0);
            let id = self.edit_graph_mut().add_node(
                label,
                kind,
                pos,
                node.size,
                node.pins.clone(),
            );
            if let Some(added) = self.edit_graph_mut().nodes.last_mut() {
                added.rotation_quarter_turns = node.rotation_quarter_turns % 4;
            }
            new_ids.push(id);
        }

        for wire in &clip.wires {
            let from = PinId {
                node: new_ids[wire.from_idx],
                index: wire.from_pin,
            };
            let to = PinId {
                node: new_ids[wire.to_idx],
                index: wire.to_pin,
            };
            let waypoints: Vec<Vec2> = wire
                .waypoints
                .iter()
                .map(|p| Vec2::new(p.x + offset.x, p.y + offset.y).snap(16.0))
                .collect();
            self.edit_graph_mut()
                .add_wire(from, to, wire.width, waypoints);
            if let Some(added) = self.edit_graph_mut().wires.last_mut() {
                added.net_name = wire.net_name.clone();
            }
        }

        self.group_clipboard = Some(clip);
        self.selected = new_ids.iter().copied().collect();
        self.selected_node = (new_ids.len() == 1).then(|| new_ids[0]);
        self.release_keyboard();
        if has_new_ports && !self.is_layered() {
            self.init_input_port_states_from_schematic();
        }
        self.after_edit();
        new_ids
    }

    // -----------------------------------------------------------------------
    // Properties card & settings
    // -----------------------------------------------------------------------

    /// The node whose properties card is open: the one clicked node, when it has settings.
    pub fn properties_card(&self) -> Option<NodeId> {
        let id = self.selected_node.filter(|_| self.selected.len() == 1)?;
        let kind = &self.board_graph().node(id)?.kind;
        if self.is_layered() && self.layer.node(id).is_none() {
            // Synthesized hardware isn't the player's to configure, except, in a sandbox, a key
            // for a 1-bit input of the player's own (kept by port name, not on the node).
            return self.binds_port_keys(kind).then_some(id);
        }
        if !self.board_takes_edits() {
            return None;
        }
        let settings = match kind {
            // A Keyboard / Terminal wired to gates has no address to set.
            SchematicNodeKind::Device(d) if !d.is_bus_only() => self.device_on_bus(id),
            SchematicNodeKind::InputPort { .. }
            | SchematicNodeKind::OutputPort { .. }
            | SchematicNodeKind::InOutPort { .. }
                if self.editing_definition.is_some() =>
            {
                true
            }
            kind => node_has_settings(kind),
        };
        settings.then_some(id)
    }

    /// Change a device node's base address.
    pub fn set_device_base(&mut self, id: NodeId, base: u32) {
        self.edit_setting(id, "base", |k| match k {
            SchematicNodeKind::Device(d) if d.base().is_some_and(|b| b != base) => {
                d.set_base(base);
                true
            }
            _ => false,
        });
    }

    /// Change a Cartridge node's size-register address.
    pub fn set_cartridge_size_reg(&mut self, id: NodeId, addr: u32) {
        self.set_device_register(id, addr);
    }

    /// Change a device's one register besides its base: the Cartridge's size register, the
    /// Screen's frame flip, the Control's halt.
    pub fn set_device_register(&mut self, id: NodeId, addr: u32) {
        self.edit_setting(id, "register", |k| {
            let reg = match k {
                SchematicNodeKind::Device(DeviceKind::Cartridge { size_reg: r, .. })
                | SchematicNodeKind::Device(DeviceKind::Screen { flip: r, .. })
                | SchematicNodeKind::Device(DeviceKind::Control { halt: r }) => r,
                _ => return false,
            };
            let changed = *reg != addr;
            *reg = addr;
            changed
        });
    }

    /// Bind (or with `None` unbind) a key to a 1-bit input node.
    pub fn set_input_key(&mut self, id: NodeId, binding: Option<String>) {
        if self.is_layered() && self.layer.node(id).is_none() {
            let kind = self.board_graph().node(id).map(|n| n.kind.clone());
            let Some(SchematicNodeKind::InputPort { name, .. }) =
                kind.filter(|k| self.binds_port_keys(k))
            else {
                return;
            };
            match binding {
                Some(key) => self.port_keys.insert(name, key),
                None => self.port_keys.remove(&name),
            };
            self.invalidate_board_cache();
            self.rebuild_board();
            return;
        }
        self.end_setting_edit(); // each binding is its own undo step
        self.edit_setting(id, "key", |k| match k {
            SchematicNodeKind::InputPort { key, .. } if *key != binding => {
                *key = binding;
                true
            }
            _ => false,
        });
    }

    /// Replace a Note's text.
    pub fn set_note_text(&mut self, id: NodeId, new_text: String) {
        self.edit_setting(id, "text", |k| match k {
            SchematicNodeKind::Note { text } if *text != new_text => {
                *text = new_text;
                true
            }
            _ => false,
        });
    }

    /// Start a new undo step for the next setting change (a new card or note edit session).
    pub fn end_setting_edit(&mut self) {
        self.setting_edit = None;
    }

    /// Apply `change` to the node's kind when it changes something. The first change to a
    /// `(node, field)` pushes one undo step; following keystrokes on the same field share it
    /// without cloning the graph.
    fn edit_setting(
        &mut self,
        id: NodeId,
        field: &'static str,
        change: impl FnOnce(&mut SchematicNodeKind) -> bool,
    ) {
        let Some(index) = self.edit_graph().nodes.iter().position(|n| n.id == id) else {
            return;
        };
        if self.setting_edit == Some((id, field)) {
            if !change(&mut self.edit_graph_mut().nodes[index].kind) {
                return;
            }
            self.rebuild_board();
            return;
        }
        let prev_kind = self.edit_graph().nodes[index].kind.clone();
        if !change(&mut self.edit_graph_mut().nodes[index].kind) {
            return;
        }
        let new_kind = std::mem::replace(&mut self.edit_graph_mut().nodes[index].kind, prev_kind);
        let before = self.edit_graph().clone();
        self.edit_graph_mut().nodes[index].kind = new_kind;
        self.undo_stack.push(before);
        if self.undo_stack.len() > 64 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
        self.setting_edit = Some((id, field));
        self.rebuild_board();
    }

    /// Resize a Note or Editor node live during a corner drag (snapped, never below its minimum;
    /// call [`Self::begin_drag_snapshot`] once first).
    pub fn resize_node_live(&mut self, id: NodeId, size: Vec2) {
        if let Some(n) = self.edit_graph_mut().nodes.iter_mut().find(|n| n.id == id)
            && matches!(n.kind, SchematicNodeKind::Note { .. } | SchematicNodeKind::Editor { .. })
        {
            let min = min_node_size(&n.kind);
            let snapped = size.snap(16.0);
            n.size = Vec2::new(snapped.x.max(min.x), snapped.y.max(min.y));
            self.rebuild_board();
        }
    }

    /// An Editor node on the board hosts the Verilog buffer, so the Verilog code panel is not
    /// shown (spec 8d). Assembly / Tiny-C / PIO buffers keep their panel.
    pub fn editor_node_hosts_code(&self) -> bool {
        matches!(self.active_tab, EditorTab::Schematic | EditorTab::Verilog)
            && self
                .board_graph()
                .nodes
                .iter()
                .any(|n| matches!(n.kind, SchematicNodeKind::Editor { .. }))
    }

    /// Whether a device node's `bus` pin is wired (so it is mapped on a CPU's memory bus).
    pub fn device_on_bus(&self, id: NodeId) -> bool {
        let graph = self.board_graph();
        let Some(index) = graph
            .node(id)
            .and_then(|n| n.pins.iter().position(|p| p.name == "bus"))
        else {
            return false;
        };
        let pin = PinId {
            node: id,
            index: index as u16,
        };
        graph.wires.iter().any(|w| w.from == pin || w.to == pin)
    }

    /// Key under which a Cartridge / RAM node's file is remembered on this machine:
    /// the project (or sandbox / level) plus the node's label.
    pub fn device_file_key(&self, id: NodeId) -> Option<String> {
        let label = &self.board_graph().node(id)?.label;
        let project = match (&self.project_title, self.active_sandbox_idx) {
            (Some(title), _) => title.clone(),
            (None, Some(i)) => self.sandbox_presets.get(i).map(|p| p.id.clone())?,
            (None, None) => self.active_level_id.0.clone(),
        };
        Some(format!("{project}/{label}"))
    }

    /// The file loaded into a Cartridge / RAM node, if any.
    pub fn device_file(&self, id: NodeId) -> Option<&PathBuf> {
        self.device_files.get(&self.device_file_key(id)?)
    }

    /// Record a loaded Cartridge / RAM file path and bump [`Self::board_revision`] only when changed.
    pub fn set_device_file(&mut self, key: String, path: PathBuf) {
        if self.device_files.get(&key) == Some(&path) {
            return;
        }
        self.device_files.insert(key, path);
        self.board_revision = self.board_revision.wrapping_add(1);
    }

    // -----------------------------------------------------------------------
    // Terminals & live keyboard input
    // -----------------------------------------------------------------------

    /// Text a Terminal node has printed so far.
    pub fn terminal_text(&self, id: NodeId) -> &str {
        self.terminal_text.get(&id).map_or("", String::as_str)
    }

    /// Drop `terminal_text` entries whose Terminal node is no longer on the board.
    pub(super) fn prune_terminal_text(&mut self) {
        if self.terminal_text.is_empty() {
            return;
        }
        let live: BTreeSet<NodeId> = self
            .board_graph()
            .nodes
            .iter()
            .filter(|n| matches!(n.kind, SchematicNodeKind::Device(DeviceKind::Terminal { .. })))
            .map(|n| n.id)
            .collect();
        self.terminal_text.retain(|id, _| live.contains(id));
    }

    /// After each clock: every Terminal whose `we` is 1 prints the byte on its `data` pins.
    /// `terminals` is `(node, data pin, we pin)` from [`Self::terminal_pins`].
    pub(super) fn sample_terminals(&mut self, terminals: &[(NodeId, PinId, PinId)]) {
        for &(id, data, we) in terminals {
            let we = self.live_pin_value(we).and_then(|v| v.to_u64());
            let data = self.live_pin_value(data).and_then(|v| v.to_u64());
            if let (Some(1), Some(byte)) = (we, data) {
                terminal_put(self.terminal_text.entry(id).or_default(), byte as u8);
            }
        }
    }

    /// Terminal nodes on the board with their `data` and `we` pins (looked up by name).
    pub(super) fn terminal_pins(&self) -> Vec<(NodeId, PinId, PinId)> {
        self.board_graph()
            .nodes
            .iter()
            .filter(|n| matches!(n.kind, SchematicNodeKind::Device(DeviceKind::Terminal { .. })))
            .filter_map(|n| {
                let pin = |name: &str| {
                    let index = n.pins.iter().position(|p| p.name == name)?;
                    Some(PinId { node: n.id, index: index as u16 })
                };
                Some((n.id, pin("data")?, pin("we")?))
            })
            .collect()
    }

    /// A key went down/up while the board has focus: every input bound to `key` is driven to
    /// 1/0, and a selected Keyboard node holds the key's ASCII code (last pressed wins, release
    /// → 0). Returns whether the key was used (so the caller skips board shortcuts).
    pub fn key_event(&mut self, key: &str, down: bool) -> bool {
        let bound = self.drive_bound_inputs(|k| k.eq_ignore_ascii_case(key), down);
        let typed = self.keyboard_key(key, down);
        bound || typed
    }

    /// Board lost focus: release every key-bound input and any held Keyboard key.
    pub fn release_bound_keys(&mut self) {
        self.drive_bound_inputs(|_| true, false);
        self.release_keyboard();
    }

    /// Currently held key readout for a gate-wired Keyboard node, if that node is holding one.
    pub fn held_keyboard_key(&self, node_id: NodeId) -> Option<PressedKeyInfo> {
        let (held_id, key) = self.held_keyboard.as_ref()?;
        if *held_id != node_id {
            return None;
        }
        let ascii = crate::keys::ascii_for_key(key)?;
        Some(PressedKeyInfo {
            label: crate::keys::key_display_label(key),
            ascii_or_code: ascii,
            doom_key_code: None,
            doom_name: None,
        })
    }

    fn keyboard_key(&mut self, key: &str, down: bool) -> bool {
        let Some(ascii) = crate::keys::ascii_for_key(key) else {
            return false;
        };
        if !down {
            if !self
                .held_keyboard
                .as_ref()
                .is_some_and(|(_, k)| k.eq_ignore_ascii_case(key))
            {
                return false;
            }
            self.release_keyboard();
            return true;
        }
        // Only a Keyboard selected on its own types: with a group selected, keys stay shortcuts.
        let keyboard = match (self.selected.len(), self.selected.first()) {
            (1, Some(&id)) => id,
            _ => return false,
        };
        let is_keyboard = self.board_graph().node(keyboard).is_some_and(|n| {
            matches!(n.kind, SchematicNodeKind::Device(DeviceKind::Keyboard { .. }))
        });
        if !is_keyboard {
            return false;
        }
        self.held_keyboard = Some((keyboard, key.to_string()));
        self.set_input_value(
            &bitlevel_core::keyboard_port_name(keyboard),
            LogicVec::from_u64(ascii as u64, 8),
        );
        true
    }

    /// Every Keyboard node lets go of its key (its net reads 0).
    pub(super) fn release_keyboard(&mut self) {
        if self.held_keyboard.take().is_none() {
            return;
        }
        let ports: Vec<String> = self
            .board_graph()
            .nodes
            .iter()
            .filter(|n| matches!(n.kind, SchematicNodeKind::Device(DeviceKind::Keyboard { .. })))
            .map(|n| bitlevel_core::keyboard_port_name(n.id))
            .collect();
        for port in ports {
            self.set_input_value(&port, LogicVec::zeros(8));
        }
    }

    fn drive_bound_inputs(&mut self, hit: impl Fn(&str) -> bool, down: bool) -> bool {
        let targets: Vec<(String, usize)> = self
            .board_graph()
            .nodes
            .iter()
            .filter_map(|n| match &n.kind {
                SchematicNodeKind::InputPort { name, width, key: Some(k) } if hit(k) => {
                    Some((name.clone(), *width))
                }
                _ => None,
            })
            .collect();
        for (name, width) in &targets {
            let v = LogicVec::from_u64(down as u64, *width);
            if self.input_value(name).as_ref() != Some(&v) {
                self.set_input_value(name, v);
            }
        }
        !targets.is_empty()
    }
}

/// Whether a copied node kind is permitted on a campaign mission board.
fn node_kind_allowed_in_mission(
    kind: &SchematicNodeKind,
    tray: &[SchematicNodeKind],
    available_ics: &[bitlevel_core::CustomComponentDef],
    save_bundle: &bitlevel_curriculum::SaveBundle,
) -> bool {
    match kind {
        SchematicNodeKind::Note { .. } => true,
        SchematicNodeKind::Probe { .. } => tray
            .iter()
            .any(|k| matches!(k, SchematicNodeKind::Probe { .. })),
        SchematicNodeKind::Primitive(CellKind::Split { .. }) => tray
            .iter()
            .any(|k| matches!(k, SchematicNodeKind::Primitive(CellKind::Split { .. }))),
        SchematicNodeKind::CustomComponent(cref) => {
            tray.contains(kind)
                || available_ics.iter().any(|c| c.component_ref == *cref)
                || save_bundle
                    .user_components
                    .versions
                    .get(&cref.id.0)
                    .is_some_and(|vs| vs.iter().any(|c| c.component_ref == *cref))
        }
        _ => tray.contains(kind),
    }
}

/// A blank Note (free text on the board; the parts tray offers it in every sandbox and level).
pub fn note_kind() -> SchematicNodeKind {
    SchematicNodeKind::Note {
        text: String::new(),
    }
}

/// Smallest size a Note or Editor node can be resized to (world units).
pub fn min_node_size(kind: &SchematicNodeKind) -> Vec2 {
    match kind {
        SchematicNodeKind::Editor { .. } => Vec2::new(240.0, 160.0),
        _ => Vec2::new(96.0, 48.0),
    }
}

/// Whether clicking the node opens a properties card (spec 8g): device addresses, and the key
/// binding of a 1-bit input. Gates, wires, notes and the editor have none.
pub fn node_has_settings(kind: &SchematicNodeKind) -> bool {
    match kind {
        SchematicNodeKind::InputPort { width: 1, .. } => true,
        SchematicNodeKind::CustomComponent(_) => true,
        SchematicNodeKind::Device(d) => device_register(d).is_some() || d.base().is_some(),
        _ => false,
    }
}

/// A device's register besides its base, with its card label: the Cartridge's size register,
/// the Screen's frame flip ("present"), the Control's halt.
pub fn device_register(d: &DeviceKind) -> Option<(&'static str, u32)> {
    match *d {
        DeviceKind::Cartridge { size_reg, .. } => Some(("Size register", size_reg)),
        DeviceKind::Screen { flip, .. } => Some(("Frame flip", flip)),
        DeviceKind::Control { halt } => Some(("Halt", halt)),
        _ => None,
    }
}

/// A synthesized 1-bit input a key can drive (the clock and reset belong to the machine).
pub(super) fn is_bindable_port(kind: &SchematicNodeKind) -> bool {
    matches!(kind, SchematicNodeKind::InputPort { name, width: 1, .. } if name != "clk" && name != "rst")
}

/// Append one byte to a Terminal's text: Enter/newline breaks the line, Backspace erases,
/// printable ASCII prints, anything else is ignored.
fn terminal_put(text: &mut String, byte: u8) {
    match byte {
        b'\r' | b'\n' => text.push('\n'),
        8 | 0x7f => {
            text.pop();
        }
        0x20..=0x7e => text.push(byte as char),
        _ => {}
    }
    if text.len() > TERMINAL_KEEP {
        text.drain(..text.len() - TERMINAL_KEEP);
    }
}

// ---------------------------------------------------------------------------
// Reusable Live-Instance Components (Extract, Place, Edit, Propagate, Rename)
// ---------------------------------------------------------------------------

/// Compute canonical `(size, pins)` for a `CustomComponent` DIP IC with a dedicated header strip
/// (`offset.y = 32.0 + i * 22.0`) and title/pin-width-aware horizontal sizing (`>= 128.0`).
pub(super) fn custom_component_geometry(def: &CustomComponentDef) -> (Vec2, Vec<PinLayout>) {
    let mut ins = Vec::new();
    let mut outs = Vec::new();
    for p in &def.ports {
        if p.dir == PortDir::Output {
            outs.push(p);
        } else {
            ins.push(p);
        }
    }
    let rows = ins.len().max(outs.len()).max(1);
    let h = (rows as f32) * 22.0 + 28.0;
    let left_chars = ins.iter().map(|p| p.name.len()).max().unwrap_or(0);
    let right_chars = outs.iter().map(|p| p.name.len()).max().unwrap_or(0);
    let title_chars = def.display_name.len().max(def.component_ref.id.0.len());
    let pins_w = ((left_chars + right_chars) as f32) * 7.5 + 48.0;
    let title_w = (title_chars as f32) * 8.0 + 36.0;
    let w = (pins_w.max(title_w).max(128.0) / 16.0).ceil() * 16.0;

    let mut pins = Vec::with_capacity(ins.len() + outs.len());
    for (i, p) in ins.iter().enumerate() {
        pins.push(PinLayout {
            name: p.name.clone(),
            dir: p.dir,
            width: p.width,
            offset: Vec2::new(0.0, 32.0 + (i as f32) * 22.0),
        });
    }
    for (i, p) in outs.iter().enumerate() {
        pins.push(PinLayout {
            name: p.name.clone(),
            dir: p.dir,
            width: p.width,
            offset: Vec2::new(w, 32.0 + (i as f32) * 22.0),
        });
    }
    (Vec2::new(w, h), pins)
}

fn is_extractable_node_kind(kind: &SchematicNodeKind) -> bool {
    !matches!(
        kind,
        SchematicNodeKind::Device(_)
            | SchematicNodeKind::Editor { .. }
            | SchematicNodeKind::Note { .. }
    )
}

fn is_logic_node_kind(kind: &SchematicNodeKind) -> bool {
    !matches!(
        kind,
        SchematicNodeKind::InputPort { .. }
            | SchematicNodeKind::OutputPort { .. }
            | SchematicNodeKind::InOutPort { .. }
            | SchematicNodeKind::Probe { .. }
    )
}

fn sanitize_identifier(raw: &str, fallback: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch);
        } else if !out.ends_with('_') && !out.is_empty() {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() {
        fallback.to_string()
    } else if trimmed
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_digit())
    {
        format!("_{trimmed}")
    } else {
        trimmed
    }
}

fn alloc_unique_port_name(candidate: &str, fallback: &str, used: &mut HashSet<String>) -> String {
    let base = sanitize_identifier(candidate, fallback);
    if used.insert(base.clone()) {
        return base;
    }
    let mut idx = 1usize;
    loop {
        let next = format!("{base}_{idx}");
        if used.insert(next.clone()) {
            return next;
        }
        idx += 1;
    }
}

fn next_default_fn_name(user_components: &UserComponentLibrary, lib: &ComponentLibrary) -> String {
    let mut n = 1usize;
    loop {
        let name = format!("Fn{n}");
        if !user_components.versions.contains_key(&name)
            && lib.get(&ComponentRef::new(&name, 1)).is_none()
        {
            return name;
        }
        n += 1;
    }
}

/// Collect direct child `ComponentId`s referenced inside a [`CustomComponentDef`].
fn direct_child_component_ids(def: &CustomComponentDef) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if let Some(sch) = &def.schematic {
        for n in &sch.nodes {
            if let SchematicNodeKind::CustomComponent(r) = &n.kind {
                out.insert(r.id.0.clone());
            }
        }
    }
    for c in &def.netlist.cells {
        if let CellKind::CustomInst { component_id, .. } = &c.kind {
            out.insert(component_id.clone());
        }
    }
    out
}

/// Returns `true` if instantiating `candidate_id` inside `root_id` would create a cycle
/// (`root_id -> ... -> candidate_id -> ... -> root_id`).
fn component_reaches(
    start_id: &str,
    target_id: &str,
    user_components: &UserComponentLibrary,
) -> bool {
    if start_id == target_id {
        return true;
    }
    let mut visited = HashSet::new();
    let mut stack = vec![start_id.to_string()];
    while let Some(curr) = stack.pop() {
        if !visited.insert(curr.clone()) {
            continue;
        }
        if curr == target_id {
            return true;
        }
        if let Some(def) = user_components.latest(&curr) {
            for child in direct_child_component_ids(def) {
                if !visited.contains(&child) {
                    stack.push(child);
                }
            }
        }
    }
    false
}

/// Update every live instance of `def.component_ref.id` in `graph` to `def`, preserving
/// wires connected to pins with matching `(name, dir, width)` and dropping wires on removed
/// or incompatible pins.
fn update_instances_in_graph(
    graph: &mut SchematicGraph,
    def: &CustomComponentDef,
    old_display_name: Option<&str>,
) {
    let mut pin_remaps: HashMap<NodeId, HashMap<u16, u16>> = HashMap::new();
    let (new_size, new_pins) = custom_component_geometry(def);

    for node in &mut graph.nodes {
        let matches_id = matches!(
            &node.kind,
            SchematicNodeKind::CustomComponent(r) if r.id == def.component_ref.id
        );
        if !matches_id {
            continue;
        }
        let old_pins = std::mem::take(&mut node.pins);
        node.kind = SchematicNodeKind::CustomComponent(def.component_ref.clone());
        node.size = new_size;
        node.pins = new_pins.clone();
        if old_display_name.is_some_and(|old| node.label == old) {
            node.label = def.display_name.clone();
        }

        let mut map = HashMap::new();
        for (old_idx, op) in old_pins.iter().enumerate() {
            if let Some((new_idx, _)) = new_pins
                .iter()
                .enumerate()
                .find(|(_, np)| np.name == op.name && np.dir == op.dir && np.width == op.width)
            {
                map.insert(old_idx as u16, new_idx as u16);
            }
        }
        pin_remaps.insert(node.id, map);
    }

    if pin_remaps.is_empty() {
        return;
    }

    graph.wires.retain_mut(|w| {
        if let Some(map) = pin_remaps.get(&w.from.node) {
            let Some(&new_idx) = map.get(&w.from.index) else {
                return false;
            };
            w.from.index = new_idx;
        }
        if let Some(map) = pin_remaps.get(&w.to.node) {
            let Some(&new_idx) = map.get(&w.to.index) else {
                return false;
            };
            w.to.index = new_idx;
        }
        true
    });

    graph.tunnels.retain_mut(|t| {
        let Some(pin) = t.attached_pin.as_mut() else {
            return true;
        };
        if let Some(map) = pin_remaps.get(&pin.node) {
            let Some(&new_idx) = map.get(&pin.index) else {
                return false;
            };
            pin.index = new_idx;
        }
        true
    });
}

fn validate_component_ports(graph: &SchematicGraph) -> Result<(), String> {
    let mut seen = HashSet::new();
    for node in &graph.nodes {
        let name = match &node.kind {
            SchematicNodeKind::InputPort { name, .. }
            | SchematicNodeKind::OutputPort { name, .. }
            | SchematicNodeKind::InOutPort { name, .. } => name.trim(),
            _ => continue,
        };
        if name.is_empty() {
            return Err("Component port names cannot be empty.".into());
        }
        if !seen.insert(name.to_string()) {
            return Err(format!("Duplicate port name '{name}' in component definition."));
        }
    }
    Ok(())
}

impl GameController {
    /// Whether `comp_ref` belongs to the user's reusable component library (editable/renameable).
    pub fn is_user_custom_component(&self, comp_ref: &ComponentRef) -> bool {
        self.save_bundle
            .user_components
            .versions
            .get(&comp_ref.id.0)
            .is_some_and(|vers| vers.iter().any(|d| !d.is_reference_library))
    }

    /// Look up a `CustomComponentDef` from user components or the reference library.
    pub fn custom_component_def(&self, comp_ref: &ComponentRef) -> Option<&CustomComponentDef> {
        self.save_bundle
            .user_components
            .get(comp_ref)
            .or_else(|| self.save_bundle.user_components.latest(&comp_ref.id.0))
            .or_else(|| {
                self.reference_library
                    .iter()
                    .find(|e| e.component.component_ref.id == comp_ref.id)
                    .map(|e| &e.component)
            })
    }

    /// All latest user-defined reusable components, sorted deterministically by display name then id.
    pub fn user_reusable_components(&self) -> Vec<&CustomComponentDef> {
        let mut defs: Vec<&CustomComponentDef> = self
            .save_bundle
            .user_components
            .all_latest()
            .into_iter()
            .filter(|d| !d.is_reference_library)
            .collect();
        defs.sort_by(|a, b| {
            a.display_name
                .to_lowercase()
                .cmp(&b.display_name.to_lowercase())
                .then_with(|| a.component_ref.id.0.cmp(&b.component_ref.id.0))
        });
        defs
    }

    /// Active component definition currently open in Edit Definition mode, if any.
    pub fn editing_component(&self) -> Option<&ComponentRef> {
        self.editing_definition.as_ref().map(|s| &s.comp_ref)
    }

    /// Display name of the component definition currently open in Edit Definition mode.
    pub fn editing_component_name(&self) -> Option<String> {
        let comp_ref = self.editing_component()?;
        Some(
            self.custom_component_def(comp_ref)
                .map(|d| d.display_name.clone())
                .unwrap_or_else(|| comp_ref.id.0.clone()),
        )
    }

    /// Returns `true` if placing `comp_ref` right now would introduce a recursive cycle.
    pub fn would_component_create_cycle(&self, comp_ref: &ComponentRef) -> bool {
        let Some(editing) = &self.editing_definition else {
            return false;
        };
        component_reaches(
            &comp_ref.id.0,
            &editing.comp_ref.id.0,
            &self.save_bundle.user_components,
        )
    }

    /// Check whether the current selection can be extracted into a reusable component.
    pub fn can_extract_selection_to_component(&self) -> Result<(), &'static str> {
        if !self.board_is_editable() {
            return Err("Switch to Build mode to package selected logic.");
        }
        let selected_ids: BTreeSet<NodeId> = self
            .selected
            .iter()
            .copied()
            .chain(self.selected_node)
            .collect();
        if selected_ids.is_empty() {
            return Err("Select at least one gate or component to package.");
        }
        let graph = self.edit_graph();
        let mut has_logic = false;
        for id in &selected_ids {
            let Some(node) = graph.node(*id) else {
                return Err("Only schematic nodes can be packaged into a component.");
            };
            if matches!(
                node.kind,
                SchematicNodeKind::InputPort { .. }
                    | SchematicNodeKind::OutputPort { .. }
                    | SchematicNodeKind::InOutPort { .. }
            ) {
                return Err(
                    "Exclude board I/O ports from the selection — boundary pins are created automatically.",
                );
            }
            if !is_extractable_node_kind(&node.kind) {
                return Err("Host devices, editors, and notes cannot live inside a component.");
            }
            if is_logic_node_kind(&node.kind) {
                has_logic = true;
            }
        }
        if !has_logic {
            return Err("Include at least one gate, flip-flop, or component in the selection.");
        }
        Ok(())
    }

    /// Place a `CustomComponent` instance on the active schematic with cycle-guard validation.
    pub fn place_custom_component(
        &mut self,
        comp_ref: ComponentRef,
        world_pos: Vec2,
    ) -> Result<NodeId, String> {
        if !self.board_takes_edits() {
            return Err("This board cannot accept new components.".into());
        }
        if self.would_component_create_cycle(&comp_ref) {
            let name = self
                .custom_component_def(&comp_ref)
                .map(|d| d.display_name.clone())
                .unwrap_or_else(|| comp_ref.id.0.clone());
            return Err(format!(
                "Cannot place '{name}': recursive component instantiation would create a cycle."
            ));
        }
        let label = self
            .custom_component_def(&comp_ref)
            .map(|d| d.display_name.clone())
            .unwrap_or_else(|| comp_ref.id.0.clone());
        let id = self.place_component(SchematicNodeKind::CustomComponent(comp_ref), label, world_pos);
        Ok(id)
    }

    /// Extract the selected nodes and internal wires into a reusable `CustomComponentDef`,
    /// replace them on the board with a single `CustomComponent` instance, and preserve all
    /// external boundary connections in one atomic undo step.
    pub fn extract_selection_to_component(
        &mut self,
        name: Option<&str>,
    ) -> Result<ComponentRef, String> {
        self.can_extract_selection_to_component()
            .map_err(str::to_string)?;

        let lib = self.build_component_library();
        let raw_name = match name.map(str::trim).filter(|s| !s.is_empty()) {
            Some(n) => n.to_string(),
            None => next_default_fn_name(&self.save_bundle.user_components, &lib),
        };
        let mut comp_id = sanitize_identifier(&raw_name, "Fn");
        if self.save_bundle.user_components.versions.contains_key(&comp_id)
            || lib.get(&ComponentRef::new(&comp_id, 1)).is_some()
        {
            let mut idx = 2usize;
            loop {
                let candidate = format!("{comp_id}_{idx}");
                if !self
                    .save_bundle
                    .user_components
                    .versions
                    .contains_key(&candidate)
                    && lib.get(&ComponentRef::new(&candidate, 1)).is_none()
                {
                    comp_id = candidate;
                    break;
                }
                idx += 1;
            }
        }

        let selected_set: BTreeSet<NodeId> = self
            .selected
            .iter()
            .copied()
            .chain(self.selected_node)
            .collect();
        let parent = self.edit_graph();

        let mut min_x = f32::MAX;
        let mut min_y = f32::MAX;
        let mut max_x = f32::MIN;
        let mut max_y = f32::MIN;
        for id in &selected_set {
            let Some(n) = parent.node(*id) else {
                continue;
            };
            min_x = min_x.min(n.position.x);
            min_y = min_y.min(n.position.y);
            max_x = max_x.max(n.position.x + n.size.x);
            max_y = max_y.max(n.position.y + n.size.y);
        }
        let center = Vec2::new((min_x + max_x) * 0.5 - 64.0, (min_y + max_y) * 0.5 - 32.0)
            .snap(16.0);
        let shift = Vec2::new(256.0 - min_x, 128.0 - min_y).snap(16.0);

        let mut sub_graph = SchematicGraph::new(comp_id.clone());
        let mut old_to_new: HashMap<NodeId, NodeId> = HashMap::new();
        let mut used_port_names = HashSet::new();
        let mut has_existing_inputs = false;
        let mut has_existing_outputs = false;

        for node in &parent.nodes {
            if !selected_set.contains(&node.id) {
                continue;
            }
            match &node.kind {
                SchematicNodeKind::InputPort { name, .. } => {
                    has_existing_inputs = true;
                    used_port_names.insert(name.clone());
                }
                SchematicNodeKind::OutputPort { name, .. } => {
                    has_existing_outputs = true;
                    used_port_names.insert(name.clone());
                }
                SchematicNodeKind::InOutPort { name, .. } => {
                    has_existing_inputs = true;
                    has_existing_outputs = true;
                    used_port_names.insert(name.clone());
                }
                _ => {}
            }
            let pos = Vec2::new(node.position.x + shift.x, node.position.y + shift.y).snap(16.0);
            let new_id = sub_graph.add_node(
                node.label.clone(),
                node.kind.clone(),
                pos,
                node.size,
                node.pins.clone(),
            );
            if let Some(added) = sub_graph.nodes.last_mut() {
                added.rotation_quarter_turns = node.rotation_quarter_turns % 4;
            }
            old_to_new.insert(node.id, new_id);
        }

        let mut wired_inside_pins: HashSet<PinId> = HashSet::new();
        // Incoming boundary: outside_pin -> Vec<(inside_pin, width)>
        let mut incoming_map: BTreeMap<(u32, u16), (PinId, usize, Vec<PinId>)> = BTreeMap::new();
        // Outgoing boundary: inside_pin -> Vec<(outside_pin, width)>
        let mut outgoing_map: BTreeMap<(u32, u16), (PinId, usize, Vec<PinId>)> = BTreeMap::new();

        for w in &parent.wires {
            let from_in = selected_set.contains(&w.from.node);
            let to_in = selected_set.contains(&w.to.node);
            if from_in && to_in {
                wired_inside_pins.insert(w.from);
                wired_inside_pins.insert(w.to);
                if let (Some(&nf), Some(&nt)) =
                    (old_to_new.get(&w.from.node), old_to_new.get(&w.to.node))
                {
                    let waypoints: Vec<Vec2> = w
                        .waypoints
                        .iter()
                        .map(|p| Vec2::new(p.x + shift.x, p.y + shift.y))
                        .collect();
                    sub_graph.add_wire(
                        PinId { node: nf, index: w.from.index },
                        PinId { node: nt, index: w.to.index },
                        w.width,
                        waypoints,
                    );
                }
            } else if !from_in && to_in {
                let from_dir = parent
                    .node(w.from.node)
                    .and_then(|n| n.pins.get(w.from.index as usize))
                    .map(|p| p.dir);
                let to_dir = parent
                    .node(w.to.node)
                    .and_then(|n| n.pins.get(w.to.index as usize))
                    .map(|p| p.dir);
                if to_dir == Some(PortDir::Output) && from_dir == Some(PortDir::Input) {
                    wired_inside_pins.insert(w.to);
                    outgoing_map
                        .entry((w.to.node.0, w.to.index))
                        .or_insert_with(|| (w.to, w.width, Vec::new()))
                        .2
                        .push(w.from);
                } else {
                    wired_inside_pins.insert(w.to);
                    incoming_map
                        .entry((w.from.node.0, w.from.index))
                        .or_insert_with(|| (w.from, w.width, Vec::new()))
                        .2
                        .push(w.to);
                }
            } else if from_in && !to_in {
                let from_dir = parent
                    .node(w.from.node)
                    .and_then(|n| n.pins.get(w.from.index as usize))
                    .map(|p| p.dir);
                let to_dir = parent
                    .node(w.to.node)
                    .and_then(|n| n.pins.get(w.to.index as usize))
                    .map(|p| p.dir);
                if from_dir == Some(PortDir::Input) && to_dir == Some(PortDir::Output) {
                    wired_inside_pins.insert(w.from);
                    incoming_map
                        .entry((w.to.node.0, w.to.index))
                        .or_insert_with(|| (w.to, w.width, Vec::new()))
                        .2
                        .push(w.from);
                } else {
                    wired_inside_pins.insert(w.from);
                    outgoing_map
                        .entry((w.from.node.0, w.from.index))
                        .or_insert_with(|| (w.from, w.width, Vec::new()))
                        .2
                        .push(w.to);
                }
            }
        }

        let mut incoming_entries: Vec<(PinId, usize, Vec<PinId>)> =
            incoming_map.into_values().collect();
        incoming_entries.sort_by(|a, b| {
            let ay = parent.pin_world_pos(a.0).map(|p| p.y).unwrap_or(0.0);
            let by = parent.pin_world_pos(b.0).map(|p| p.y).unwrap_or(0.0);
            ay.total_cmp(&by).then_with(|| a.0.node.0.cmp(&b.0.node.0))
        });

        let mut outgoing_entries: Vec<(PinId, usize, Vec<PinId>)> =
            outgoing_map.into_values().collect();
        outgoing_entries.sort_by(|a, b| {
            let ay = parent.pin_world_pos(a.0).map(|p| p.y).unwrap_or(0.0);
            let by = parent.pin_world_pos(b.0).map(|p| p.y).unwrap_or(0.0);
            ay.total_cmp(&by).then_with(|| a.0.node.0.cmp(&b.0.node.0))
        });

        let mut ext_inputs: Vec<(String, usize, PinId)> = Vec::new();
        for (idx, (outside_pin, width, targets)) in incoming_entries.into_iter().enumerate() {
            let candidate = parent
                .node(outside_pin.node)
                .and_then(|n| match &n.kind {
                    SchematicNodeKind::InputPort { name, .. } => Some(name.as_str()),
                    _ => targets
                        .first()
                        .and_then(|t| parent.node(t.node))
                        .and_then(|tn| tn.pins.get(targets[0].index as usize))
                        .map(|p| p.name.as_str()),
                })
                .unwrap_or("in");
            let fallback = format!("in_{idx}");
            let port_name = alloc_unique_port_name(candidate, &fallback, &mut used_port_names);
            let kind = SchematicNodeKind::InputPort {
                name: port_name.clone(),
                width,
                key: None,
            };
            let (sz, pins) = super::default_geometry_for_kind(&kind, &lib);
            let port_id = sub_graph.add_node(
                port_name.clone(),
                kind,
                Vec2::new(64.0, 128.0 + (idx as f32) * 64.0),
                sz,
                pins,
            );
            let port_pin = PinId { node: port_id, index: 0 };
            for t in targets {
                if let Some(&nt) = old_to_new.get(&t.node) {
                    sub_graph.add_wire(
                        port_pin,
                        PinId { node: nt, index: t.index },
                        width,
                        Vec::new(),
                    );
                }
            }
            ext_inputs.push((port_name, width, outside_pin));
        }

        let right_x = ((max_x + shift.x + 128.0) / 16.0).ceil() * 16.0;
        let mut ext_outputs: Vec<(String, usize, Vec<PinId>)> = Vec::new();
        for (idx, (inside_pin, width, outside_targets)) in outgoing_entries.into_iter().enumerate() {
            let candidate = outside_targets
                .first()
                .and_then(|t| parent.node(t.node))
                .and_then(|n| match &n.kind {
                    SchematicNodeKind::OutputPort { name, .. } => Some(name.as_str()),
                    _ => None,
                })
                .or_else(|| {
                    parent
                        .node(inside_pin.node)
                        .and_then(|n| n.pins.get(inside_pin.index as usize))
                        .map(|p| p.name.as_str())
                })
                .unwrap_or("out");
            let fallback = format!("out_{idx}");
            let port_name = alloc_unique_port_name(candidate, &fallback, &mut used_port_names);
            let kind = SchematicNodeKind::OutputPort {
                name: port_name.clone(),
                width,
            };
            let (sz, pins) = super::default_geometry_for_kind(&kind, &lib);
            let port_id = sub_graph.add_node(
                port_name.clone(),
                kind,
                Vec2::new(right_x, 128.0 + (idx as f32) * 64.0),
                sz,
                pins,
            );
            if let Some(&nf) = old_to_new.get(&inside_pin.node) {
                sub_graph.add_wire(
                    PinId { node: nf, index: inside_pin.index },
                    PinId { node: port_id, index: 0 },
                    width,
                    Vec::new(),
                );
            }
            ext_outputs.push((port_name, width, outside_targets));
        }

        // Zero-boundary fallback: expose unwired input/output pins when no boundary wires exist.
        if ext_inputs.is_empty() && !has_existing_inputs {
            let mut in_idx = 0usize;
            for node in &parent.nodes {
                if !selected_set.contains(&node.id) {
                    continue;
                }
                for (pidx, pin) in node.pins.iter().enumerate() {
                    if pin.dir != PortDir::Input {
                        continue;
                    }
                    let old_pin = PinId { node: node.id, index: pidx as u16 };
                    if wired_inside_pins.contains(&old_pin) {
                        continue;
                    }
                    let fallback = format!("in_{in_idx}");
                    let port_name =
                        alloc_unique_port_name(&pin.name, &fallback, &mut used_port_names);
                    let kind = SchematicNodeKind::InputPort {
                        name: port_name.clone(),
                        width: pin.width,
                        key: None,
                    };
                    let (sz, pins) = super::default_geometry_for_kind(&kind, &lib);
                    let port_id = sub_graph.add_node(
                        port_name,
                        kind,
                        Vec2::new(64.0, 128.0 + (in_idx as f32) * 64.0),
                        sz,
                        pins,
                    );
                    if let Some(&nt) = old_to_new.get(&node.id) {
                        sub_graph.add_wire(
                            PinId { node: port_id, index: 0 },
                            PinId { node: nt, index: pidx as u16 },
                            pin.width,
                            Vec::new(),
                        );
                    }
                    in_idx += 1;
                }
            }
        }
        if ext_outputs.is_empty() && !has_existing_outputs {
            let mut out_idx = 0usize;
            for node in &parent.nodes {
                if !selected_set.contains(&node.id) {
                    continue;
                }
                for (pidx, pin) in node.pins.iter().enumerate() {
                    if pin.dir != PortDir::Output {
                        continue;
                    }
                    let old_pin = PinId { node: node.id, index: pidx as u16 };
                    if wired_inside_pins.contains(&old_pin) {
                        continue;
                    }
                    let fallback = format!("out_{out_idx}");
                    let port_name =
                        alloc_unique_port_name(&pin.name, &fallback, &mut used_port_names);
                    let kind = SchematicNodeKind::OutputPort {
                        name: port_name.clone(),
                        width: pin.width,
                    };
                    let (sz, pins) = super::default_geometry_for_kind(&kind, &lib);
                    let port_id = sub_graph.add_node(
                        port_name,
                        kind,
                        Vec2::new(right_x, 128.0 + (out_idx as f32) * 64.0),
                        sz,
                        pins,
                    );
                    if let Some(&nf) = old_to_new.get(&node.id) {
                        sub_graph.add_wire(
                            PinId { node: nf, index: pidx as u16 },
                            PinId { node: port_id, index: 0 },
                            pin.width,
                            Vec::new(),
                        );
                    }
                    out_idx += 1;
                }
            }
        }

        validate_component_ports(&sub_graph)?;
        let compiled = compile_schematic(&sub_graph, &lib);
        if compiled.has_errors() {
            let msg = compiled
                .diagnostics
                .iter()
                .find(|d| d.is_error())
                .map(|d| d.message.clone())
                .unwrap_or_else(|| "Selected logic failed to compile into a component.".into());
            return Err(msg);
        }

        let def = CustomComponentDef {
            component_ref: ComponentRef::new(comp_id.clone(), 1),
            display_name: raw_name.clone(),
            description: format!("Reusable component extracted from {}", self.active_level_id),
            is_reference_library: false,
            ports: compiled.netlist.ports.clone(),
            metrics: CellMetrics::estimate_from_netlist(&compiled.netlist),
            netlist: compiled.netlist,
            schematic: Some(sub_graph),
        };
        let assigned = self.save_bundle.user_components.publish_version(def.clone());
        self.save_bundle.progress.unlocked_components.insert(comp_id);
        let _ = self.progress_store.save_atomic(&self.save_bundle);
        self.refresh_component_library();

        self.push_undo();
        let (inst_size, inst_pins) = custom_component_geometry(&def);
        {
            let graph = self.edit_graph_mut();
            graph.nodes.retain(|n| !selected_set.contains(&n.id));
            graph
                .wires
                .retain(|w| !selected_set.contains(&w.from.node) && !selected_set.contains(&w.to.node));
            graph
                .tunnels
                .retain(|t| t.attached_pin.is_none_or(|p| !selected_set.contains(&p.node)));

            let inst_id = graph.add_node(
                raw_name,
                SchematicNodeKind::CustomComponent(assigned.clone()),
                center,
                inst_size,
                inst_pins.clone(),
            );

            for (port_name, width, outside_pin) in ext_inputs {
                if let Some((idx, _)) = inst_pins
                    .iter()
                    .enumerate()
                    .find(|(_, p)| p.name == port_name && p.dir == PortDir::Input)
                {
                    graph.add_wire(
                        outside_pin,
                        PinId { node: inst_id, index: idx as u16 },
                        width,
                        Vec::new(),
                    );
                }
            }
            for (port_name, width, outside_targets) in ext_outputs {
                if let Some((idx, _)) = inst_pins
                    .iter()
                    .enumerate()
                    .find(|(_, p)| p.name == port_name && p.dir == PortDir::Output)
                {
                    let src = PinId { node: inst_id, index: idx as u16 };
                    for dst in outside_targets {
                        graph.add_wire(src, dst, width, Vec::new());
                    }
                }
            }

            self.selected.clear();
            self.selected.insert(inst_id);
            self.selected_node = Some(inst_id);
        }
        self.wiring_from_pin = None;
        self.undo_epoch = self.undo_epoch.wrapping_add(1);
        self.after_edit();
        Ok(assigned)
    }

    /// Open a user-defined `CustomComponent`'s internal schematic on the canvas for editing.
    pub fn begin_edit_component_definition(
        &mut self,
        comp_ref: ComponentRef,
    ) -> Result<(), String> {
        if self.editing_definition.is_some() {
            return Err("Finish editing the current component definition first.".into());
        }
        let def = self
            .save_bundle
            .user_components
            .get(&comp_ref)
            .or_else(|| self.save_bundle.user_components.latest(&comp_ref.id.0))
            .cloned()
            .ok_or_else(|| "Only user-defined components can be edited.".to_string())?;
        if def.is_reference_library {
            return Err("Reference library components are read-only.".into());
        }
        let internal_schematic = def
            .schematic
            .clone()
            .ok_or_else(|| "This component has no editable schematic definition.".to_string())?;

        let session = EditDefinitionSession {
            comp_ref: def.component_ref,
            parent_schematic: std::mem::replace(&mut self.schematic, internal_schematic),
            parent_layer: std::mem::replace(
                &mut self.layer,
                crate::board_layer::empty_layer("edit_fn"),
            ),
            parent_undo_stack: std::mem::take(&mut self.undo_stack),
            parent_redo_stack: std::mem::take(&mut self.redo_stack),
            parent_bench_mode: self.bench_mode,
            parent_active_tab: self.active_tab,
            parent_selected: self.selected.iter().copied().collect(),
            parent_selected_node: self.selected_node,
            parent_viewport: self.viewport,
        };
        self.editing_definition = Some(session);
        self.bench_mode = BenchMode::Build;
        self.active_tab = EditorTab::Schematic;
        self.selected.clear();
        self.selected_node = None;
        self.wiring_from_pin = None;
        self.setting_edit = None;
        self.undo_epoch = self.undo_epoch.wrapping_add(1);
        self.invalidate_board_cache();
        self.init_input_port_states_from_schematic();
        self.sync_and_simulate();
        Ok(())
    }

    /// Discard edits inside Edit Definition mode and return to the parent board.
    pub fn cancel_edit_component_definition(&mut self) {
        let Some(session) = self.editing_definition.take() else {
            return;
        };
        self.schematic = session.parent_schematic;
        self.layer = session.parent_layer;
        self.undo_stack = session.parent_undo_stack;
        self.redo_stack = session.parent_redo_stack;
        self.bench_mode = session.parent_bench_mode;
        self.active_tab = session.parent_active_tab;
        self.selected = session.parent_selected.into_iter().collect();
        self.selected_node = session.parent_selected_node;
        self.viewport = session.parent_viewport;
        self.setting_edit = None;
        self.wiring_from_pin = None;
        self.undo_epoch = self.undo_epoch.wrapping_add(1);
        self.invalidate_board_cache();
        self.init_input_port_states_from_schematic();
        self.sync_and_simulate();
    }

    /// Save changes to the component currently in Edit Definition mode and propagate updated
    /// pins/geometry/netlists live to ALL instances on the board and in nested components.
    pub fn save_component_definition(&mut self) -> Result<(), String> {
        let editing_id = self
            .editing_definition
            .as_ref()
            .map(|s| s.comp_ref.id.clone())
            .ok_or_else(|| "Not editing a component definition.".to_string())?;

        validate_component_ports(&self.schematic)?;
        for n in &self.schematic.nodes {
            if let SchematicNodeKind::CustomComponent(r) = &n.kind
                && component_reaches(&r.id.0, &editing_id.0, &self.save_bundle.user_components)
            {
                return Err(format!(
                    "Cannot save '{}': recursive reference through '{}' creates a cycle.",
                    editing_id.0, r.id.0
                ));
            }
        }

        let lib = self.build_component_library();
        let compiled = compile_schematic(&self.schematic, &lib);
        if compiled.has_errors() {
            let msg = compiled
                .diagnostics
                .iter()
                .find(|d| d.is_error())
                .map(|d| d.message.clone())
                .unwrap_or_else(|| "Component schematic has compilation errors.".into());
            return Err(msg);
        }

        let session = self
            .editing_definition
            .take()
            .ok_or_else(|| "Not editing a component definition.".to_string())?;

        let prev_def = self
            .save_bundle
            .user_components
            .latest(&editing_id.0)
            .cloned();
        let display_name = prev_def
            .as_ref()
            .map(|d| d.display_name.clone())
            .unwrap_or_else(|| editing_id.0.clone());
        let description = prev_def
            .as_ref()
            .map(|d| d.description.clone())
            .unwrap_or_default();

        let edited_schematic = std::mem::replace(&mut self.schematic, session.parent_schematic);
        self.layer = session.parent_layer;
        self.undo_stack = session.parent_undo_stack;
        self.redo_stack = session.parent_redo_stack;
        self.bench_mode = session.parent_bench_mode;
        self.active_tab = session.parent_active_tab;
        self.viewport = session.parent_viewport;

        let new_def = CustomComponentDef {
            component_ref: ComponentRef::new(editing_id.0.clone(), 1),
            display_name,
            description,
            is_reference_library: false,
            ports: compiled.netlist.ports.clone(),
            metrics: CellMetrics::estimate_from_netlist(&compiled.netlist),
            netlist: compiled.netlist,
            schematic: Some(edited_schematic),
        };
        let assigned = self.save_bundle.user_components.publish_version(new_def);
        let published = self
            .save_bundle
            .user_components
            .get(&assigned)
            .cloned()
            .ok_or_else(|| "Failed to store updated component definition.".to_string())?;

        let mut propagated_defs = vec![published];
        let mut idx = 0usize;
        while idx < propagated_defs.len() {
            let updated_def = propagated_defs[idx].clone();
            idx += 1;
            let caller_ids: Vec<String> = self
                .save_bundle
                .user_components
                .all_latest()
                .into_iter()
                .filter(|d| {
                    !d.is_reference_library
                        && d.component_ref.id != updated_def.component_ref.id
                        && direct_child_component_ids(d).contains(&updated_def.component_ref.id.0)
                })
                .map(|d| d.component_ref.id.0.clone())
                .collect();

            for cid in caller_ids {
                let Some(mut caller) = self.save_bundle.user_components.latest(&cid).cloned() else {
                    continue;
                };
                let Some(mut caller_sch) = caller.schematic.clone() else {
                    continue;
                };
                update_instances_in_graph(&mut caller_sch, &updated_def, None);
                // The cached library predates the versions just published above.
                self.refresh_component_library();
                let caller_compiled = compile_schematic(&caller_sch, self.component_library());
                if caller_compiled.has_errors() {
                    continue;
                }
                caller.ports = caller_compiled.netlist.ports.clone();
                caller.metrics = CellMetrics::estimate_from_netlist(&caller_compiled.netlist);
                caller.netlist = caller_compiled.netlist;
                caller.schematic = Some(caller_sch);
                let next_ref = self.save_bundle.user_components.publish_version(caller);
                if let Some(stored) = self
                    .save_bundle
                    .user_components
                    .get(&next_ref)
                    .cloned()
                {
                    propagated_defs.push(stored);
                }
            }
        }

        // Snapshot pre-propagation board so reverting the edit propagation is 1 parent undo step.
        self.push_undo();
        for def in &propagated_defs {
            update_instances_in_graph(&mut self.schematic, def, None);
            update_instances_in_graph(&mut self.layer, def, None);
        }

        self.selected = session.parent_selected.into_iter().collect();
        self.selected_node = session.parent_selected_node;
        self.prune_selection();
        self.wiring_from_pin = None;
        self.setting_edit = None;
        let _ = self.progress_store.save_atomic(&self.save_bundle);
        self.refresh_component_library();
        self.undo_epoch = self.undo_epoch.wrapping_add(1);
        self.invalidate_board_cache();
        self.init_input_port_states_from_schematic();
        self.sync_and_simulate();
        Ok(())
    }

    /// Rename a user-defined component and update its display name across all live instances.
    pub fn rename_custom_component(
        &mut self,
        comp_ref: &ComponentRef,
        new_name: &str,
    ) -> Result<(), String> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Err("Component name cannot be empty.".into());
        }
        let Some(versions) = self
            .save_bundle
            .user_components
            .versions
            .get_mut(&comp_ref.id.0)
        else {
            return Err("Only user-defined components can be renamed.".into());
        };
        if versions.iter().any(|d| d.is_reference_library) {
            return Err("Reference library components cannot be renamed.".into());
        }
        let old_name = versions
            .last()
            .map(|d| d.display_name.clone())
            .unwrap_or_else(|| comp_ref.id.0.clone());
        if old_name == trimmed {
            return Ok(());
        }
        for def in versions.iter_mut() {
            def.display_name = trimmed.to_string();
        }
        if let Some(latest_def) = versions.last().cloned() {
            update_instances_in_graph(&mut self.schematic, &latest_def, Some(&old_name));
            update_instances_in_graph(&mut self.layer, &latest_def, Some(&old_name));
            if let Some(session) = &mut self.editing_definition {
                update_instances_in_graph(&mut session.parent_schematic, &latest_def, Some(&old_name));
                update_instances_in_graph(&mut session.parent_layer, &latest_def, Some(&old_name));
            }
            for (cid, vers) in &mut self.save_bundle.user_components.versions {
                if cid == &comp_ref.id.0 {
                    continue;
                }
                for def in vers.iter_mut() {
                    if !def.is_reference_library
                        && let Some(sch) = &mut def.schematic
                    {
                        update_instances_in_graph(sch, &latest_def, Some(&old_name));
                    }
                }
            }
        }
        let _ = self.progress_store.save_atomic(&self.save_bundle);
        self.refresh_component_library();
        self.undo_epoch = self.undo_epoch.wrapping_add(1);
        self.rebuild_board();
        Ok(())
    }

    /// Rename an `InputPort`, `OutputPort`, or `InOutPort` node while in Edit Definition mode.
    pub fn rename_component_port(&mut self, id: NodeId, new_name: &str) -> Result<(), String> {
        if self.editing_definition.is_none() {
            return Err("Ports can only be renamed while editing a component definition.".into());
        }
        let clean = sanitize_identifier(new_name, "");
        if clean.is_empty() {
            return Err("Port name cannot be empty.".into());
        }
        let conflict = self.schematic.nodes.iter().any(|n| {
            n.id != id
                && match &n.kind {
                    SchematicNodeKind::InputPort { name, .. }
                    | SchematicNodeKind::OutputPort { name, .. }
                    | SchematicNodeKind::InOutPort { name, .. } => name == &clean,
                    _ => false,
                }
        });
        if conflict {
            return Err(format!("Port '{clean}' already exists in this component."));
        }
        let is_port = self.schematic.node(id).is_some_and(|n| {
            matches!(
                n.kind,
                SchematicNodeKind::InputPort { .. }
                    | SchematicNodeKind::OutputPort { .. }
                    | SchematicNodeKind::InOutPort { .. }
            )
        });
        if !is_port {
            return Err("Selected node is not a component port.".into());
        }
        self.push_undo();
        if let Some(node) = self.schematic.nodes.iter_mut().find(|n| n.id == id) {
            node.label = clean.clone();
            match &mut node.kind {
                SchematicNodeKind::InputPort { name, .. }
                | SchematicNodeKind::OutputPort { name, .. }
                | SchematicNodeKind::InOutPort { name, .. } => *name = clean.clone(),
                _ => {}
            }
            if let Some(pin) = node.pins.first_mut() {
                pin.name = clean;
            }
        }
        self.undo_epoch = self.undo_epoch.wrapping_add(1);
        self.init_input_port_states_from_schematic();
        self.after_edit();
        Ok(())
    }

    /// Resize an `InputPort`, `OutputPort`, or `InOutPort` width (1..=32) while in Edit Definition mode.
    pub fn set_component_port_width(&mut self, id: NodeId, width: usize) -> Result<(), String> {
        if self.editing_definition.is_none() {
            return Err("Port widths can only be changed while editing a component definition.".into());
        }
        let width = width.clamp(1, 32);
        let Some(new_kind) = self.schematic.node(id).and_then(|node| match &node.kind {
            SchematicNodeKind::InputPort { name, key, .. } => Some(SchematicNodeKind::InputPort {
                name: name.clone(),
                width,
                key: key.clone(),
            }),
            SchematicNodeKind::OutputPort { name, .. } => Some(SchematicNodeKind::OutputPort {
                name: name.clone(),
                width,
            }),
            SchematicNodeKind::InOutPort { name, pullup, .. } => {
                Some(SchematicNodeKind::InOutPort {
                    name: name.clone(),
                    width,
                    pullup: *pullup,
                })
            }
            _ => None,
        }) else {
            return Err("Selected node is not a component port.".into());
        };
        let lib = self.build_component_library();
        let (sz, pins) = super::default_geometry_for_kind(&new_kind, &lib);
        self.push_undo();
        if let Some(node) = self.schematic.nodes.iter_mut().find(|n| n.id == id) {
            node.kind = new_kind;
            node.size = sz;
            node.pins = pins;
        }
        // Drop wires on `id` whose width no longer matches.
        self.schematic
            .wires
            .retain(|w| (w.from.node != id && w.to.node != id) || w.width == width);
        self.undo_epoch = self.undo_epoch.wrapping_add(1);
        self.init_input_port_states_from_schematic();
        self.after_edit();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitlevel_core::{CellKind, LevelId};
    use bitlevel_curriculum::ProgressStore;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn temp_controller(tag: &str) -> (GameController, PathBuf) {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "bitlevel_ui_ctrl_board_{tag}_{}_{}",
            std::process::id(),
            n
        ));
        let _ = fs::remove_dir_all(&dir);
        let store = ProgressStore::at_path(dir.join("progress.json"));
        (GameController::with_progress_store(store), dir)
    }

    fn pin_of(c: &GameController, node: NodeId, name: &str) -> PinId {
        let n = c.board_graph().node(node).unwrap();
        let index = n.pins.iter().position(|p| p.name == name).unwrap() as u16;
        PinId { node, index }
    }

    #[test]
    fn copy_paste_group_preserves_internal_wires_offsets_and_undoes_atomically() {
        let (mut c, dir) = temp_controller("copy_paste");
        c.select_sandbox(0);
        let a = c.place_component_at(
            SchematicNodeKind::InputPort {
                name: "a".into(),
                width: 1,
                key: Some("q".into()),
            },
            Vec2::new(160.0, 160.0),
        );
        let not = c.place_component_at(
            SchematicNodeKind::Primitive(CellKind::Not),
            Vec2::new(320.0, 160.0),
        );
        let out = c.place_component_at(
            SchematicNodeKind::OutputPort {
                name: "y".into(),
                width: 1,
            },
            Vec2::new(480.0, 160.0),
        );
        let far = c.place_component_at(
            SchematicNodeKind::Primitive(CellKind::And),
            Vec2::new(800.0, 800.0),
        );
        c.connect_pins(PinId { node: a, index: 0 }, pin_of(&c, not, "a")).unwrap();
        c.connect_pins(pin_of(&c, not, "y"), PinId { node: out, index: 0 }).unwrap();
        // External wire leaving the copied group should NOT be duplicated.
        c.connect_pins(pin_of(&c, not, "y"), pin_of(&c, far, "a")).unwrap();

        c.box_select(Vec2::new(120.0, 120.0), Vec2::new(560.0, 240.0), false);
        assert_eq!(c.selected.len(), 3);
        assert_eq!(c.copy_selected_group(), 3);

        let before_nodes = c.schematic.nodes.len();
        let before_wires = c.schematic.wires.len();
        let pasted = c.paste_group();
        assert_eq!(pasted.len(), 3);
        assert_eq!(c.schematic.nodes.len(), before_nodes + 3);
        // 2 internal wires copied, 1 external wire skipped.
        assert_eq!(c.schematic.wires.len(), before_wires + 2);
        assert_eq!(c.selected, pasted.iter().copied().collect());

        // Check grid offset (+32, +32) and distinct remapped IDs & labels.
        let (orig0_pos, orig0_label) = {
            let orig0 = c.schematic.node(a).unwrap();
            (orig0.position, orig0.label.clone())
        };
        let p0 = c.schematic.node(pasted[0]).unwrap();
        assert_eq!(p0.position, Vec2::new(orig0_pos.x + 32.0, orig0_pos.y + 32.0));
        assert_ne!(p0.id, a);
        assert_ne!(p0.label, orig0_label);

        // Second paste cascades by another (+32, +32).
        let pasted2 = c.paste_group();
        assert_eq!(pasted2.len(), 3);
        let p2_0 = c.schematic.node(pasted2[0]).unwrap();
        assert_eq!(p2_0.position, Vec2::new(orig0_pos.x + 64.0, orig0_pos.y + 64.0));

        // Undo removes the second paste atomically (all 3 nodes + 2 wires).
        c.undo();
        assert_eq!(c.schematic.nodes.len(), before_nodes + 3);
        assert_eq!(c.schematic.wires.len(), before_wires + 2);
        c.undo();
        assert_eq!(c.schematic.nodes.len(), before_nodes);
        assert_eq!(c.schematic.wires.len(), before_wires);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn copy_paste_works_on_layered_board_and_respects_mission_port_rules() {
        let (mut c, dir) = temp_controller("copy_paste_layered");
        c.select_level(LevelId::new("1.01"));
        let nand = c.place_component_at(
            SchematicNodeKind::Primitive(CellKind::Nand),
            Vec2::new(240.0, 160.0),
        );
        let note = c.place_component_at(note_kind(), Vec2::new(240.0, 240.0));
        c.set_note_text(note, "keep me".into());
        // Select everything including mission ports; copy skips fixed mission ports.
        c.box_select(Vec2::new(-500.0, -500.0), Vec2::new(1000.0, 1000.0), false);
        assert_eq!(c.copy_selected_group(), 2);
        let pasted = c.paste_group();
        assert_eq!(pasted.len(), 2);
        assert!(pasted.iter().any(|id| matches!(
            &c.schematic.node(*id).unwrap().kind,
            SchematicNodeKind::Note { text } if text == "keep me"
        )));
        assert_ne!(pasted[0], nand);

        // Also test copying devices on a layered Doom board.
        c.select_sandbox(4);
        let ram = c
            .layer
            .nodes
            .iter()
            .find(|n| matches!(n.kind, SchematicNodeKind::Device(DeviceKind::Ram { .. })))
            .unwrap()
            .id;
        c.click_node(ram, false);
        assert_eq!(c.copy_selected_group(), 1);
        let before = c.layer.nodes.len();
        let layer_pasted = c.paste_group();
        assert_eq!(layer_pasted.len(), 1);
        assert_eq!(c.layer.nodes.len(), before + 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn undo_resets_setting_edit_so_redo_cannot_overwrite_newer_edits() {
        let (mut c, dir) = temp_controller("undo_setting_edit");
        c.select_sandbox(0);
        let scr = c.place_component_at(
            SchematicNodeKind::Device(DeviceKind::Screen {
                base: 0x2000_0000,
                flip: 0x3000_000C,
            }),
            Vec2::new(0.0, 0.0),
        );
        let base_of = |c: &GameController| match &c.schematic.node(scr).unwrap().kind {
            SchematicNodeKind::Device(d) => d.base(),
            _ => None,
        };
        let epoch0 = c.undo_epoch;
        c.set_device_base(scr, 0x4000_0000);
        c.undo();
        assert!(c.undo_epoch > epoch0);
        assert_eq!(base_of(&c), Some(0x2000_0000));
        // Now editing the same field must push a fresh undo step and clear redo_stack.
        c.set_device_base(scr, 0x5000_0000);
        assert!(c.redo_stack.is_empty());
        c.redo(); // must be a no-op, not revert to 0x4000_0000
        assert_eq!(base_of(&c), Some(0x5000_0000));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleting_terminal_node_cleans_up_terminal_text() {
        let (mut c, dir) = temp_controller("term_cleanup");
        c.select_sandbox(0);
        let kbd = c.place_component_at(
            SchematicNodeKind::Device(DeviceKind::Keyboard { base: 0 }),
            Vec2::new(40.0, 80.0),
        );
        let term = c.place_component_at(
            SchematicNodeKind::Device(DeviceKind::Terminal { base: 0 }),
            Vec2::new(320.0, 80.0),
        );
        let we = c.place_component_at(
            SchematicNodeKind::InputPort {
                name: "we".into(),
                width: 1,
                key: None,
            },
            Vec2::new(40.0, 320.0),
        );
        c.connect_pins(pin_of(&c, kbd, "key"), pin_of(&c, term, "data")).unwrap();
        c.connect_pins(PinId { node: we, index: 0 }, pin_of(&c, term, "we")).unwrap();
        c.click_node(kbd, false);
        c.key_event("x", true);
        c.toggle_input_pin(we);
        c.step_clock();
        assert_eq!(c.terminal_text(term), "x");
        assert!(c.terminal_text.contains_key(&term));

        c.delete_nodes(&[term]);
        assert!(!c.terminal_text.contains_key(&term));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn campaign_copy_paste_allows_probes_width_adapted_splits_and_custom_ics() {
        let (mut c, dir) = temp_controller("campaign_probe_split");
        c.select_level(LevelId::new("1.06"));
        let probe = c.place_component_at(
            SchematicNodeKind::Probe { label: "P".into() },
            Vec2::new(240.0, 160.0),
        );
        let split = c.place_component_at(crate::controller::splitter_kind(8), Vec2::new(320.0, 160.0));
        // Resize splitter to 2 bits (mission 1.06 width) so its kind differs from TRAY_BUS_BITS.
        let sel = c
            .schematic
            .nodes
            .iter()
            .find(|n| matches!(&n.kind, SchematicNodeKind::InputPort { name, .. } if name == "sel"))
            .unwrap()
            .id;
        c.connect_pins(PinId { node: sel, index: 0 }, pin_of(&c, split, "a")).unwrap();
        c.connect_pins(PinId { node: split, index: 1 }, pin_of(&c, probe, "in")).unwrap();

        c.click_node(probe, false);
        c.click_node(split, true);
        assert_eq!(c.copy_selected_group(), 2);
        let before = c.schematic.nodes.len();
        let pasted = c.paste_group();
        assert_eq!(pasted.len(), 2);
        assert_eq!(c.schematic.nodes.len(), before + 2);

        // Also check gate-wired Keyboard case-insensitive release after Shift change.
        c.select_sandbox(0);
        let kbd = c.place_component_at(
            SchematicNodeKind::Device(DeviceKind::Keyboard { base: 0 }),
            Vec2::new(160.0, 160.0),
        );
        c.click_node(kbd, false);
        assert!(c.key_event("A", true));
        assert!(c.held_keyboard_key(kbd).is_some());
        assert!(c.key_event("a", false));
        assert!(c.held_keyboard_key(kbd).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn extract_selection_preserves_boundary_wiring_simulation_and_undo() {
        let (mut c, dir) = temp_controller("extract_boundary");
        c.select_sandbox(0);
        c.set_bench_mode(BenchMode::Build);

        let a = c.place_component(
            SchematicNodeKind::InputPort {
                name: "a".into(),
                width: 1,
                key: None,
            },
            "a",
            Vec2::new(64.0, 128.0),
        );
        let b = c.place_component(
            SchematicNodeKind::InputPort {
                name: "b".into(),
                width: 1,
                key: None,
            },
            "b",
            Vec2::new(64.0, 224.0),
        );
        let nand = c.place_component(
            SchematicNodeKind::Primitive(CellKind::Nand),
            "N1",
            Vec2::new(224.0, 160.0),
        );
        let not_g = c.place_component(
            SchematicNodeKind::Primitive(CellKind::Not),
            "I1",
            Vec2::new(352.0, 160.0),
        );
        let y = c.place_component(
            SchematicNodeKind::OutputPort {
                name: "y".into(),
                width: 1,
            },
            "y",
            Vec2::new(512.0, 160.0),
        );

        assert!(c.connect_pins(PinId { node: a, index: 0 }, PinId { node: nand, index: 0 }).is_some());
        assert!(c.connect_pins(PinId { node: b, index: 0 }, PinId { node: nand, index: 1 }).is_some());
        assert!(c.connect_pins(PinId { node: nand, index: 2 }, PinId { node: not_g, index: 0 }).is_some());
        assert!(c.connect_pins(PinId { node: not_g, index: 1 }, PinId { node: y, index: 0 }).is_some());

        // Verify simulation before extraction: a & b.
        c.set_input_value("a", LogicVec::from_u64(1, 1));
        c.set_input_value("b", LogicVec::from_u64(0, 1));
        assert_eq!(c.output_value("y").and_then(|v| v.to_u64()), Some(0));
        c.set_input_value("b", LogicVec::from_u64(1, 1));
        assert_eq!(c.output_value("y").and_then(|v| v.to_u64()), Some(1));

        // Select only [nand, not_g] and extract into reusable component "MyAnd".
        c.click_node(nand, false);
        c.click_node(not_g, true);
        assert!(c.can_extract_selection_to_component().is_ok());
        let comp_ref = c
            .extract_selection_to_component(Some("MyAnd"))
            .expect("extract selection");
        assert!(c.is_user_custom_component(&comp_ref));
        assert!(c.schematic.node(nand).is_none());
        assert!(c.schematic.node(not_g).is_none());
        let inst = c
            .schematic
            .nodes
            .iter()
            .find(|n| matches!(&n.kind, SchematicNodeKind::CustomComponent(r) if r == &comp_ref))
            .expect("instance placed on board");
        // Verify DIP IC header geometry contract (`y = 32 + i*22`, `w >= 128`).
        assert!(inst.size.x >= 128.0);
        assert!(inst.pins.iter().all(|p| p.offset.y >= 32.0));

        // Simulation equivalence after extraction.
        c.set_input_value("a", LogicVec::from_u64(1, 1));
        c.set_input_value("b", LogicVec::from_u64(0, 1));
        assert_eq!(c.output_value("y").and_then(|v| v.to_u64()), Some(0));
        c.set_input_value("b", LogicVec::from_u64(1, 1));
        assert_eq!(c.output_value("y").and_then(|v| v.to_u64()), Some(1));

        // Single undo restores the two original gates and wires.
        c.undo();
        assert!(c.schematic.node(nand).is_some());
        assert!(c.schematic.node(not_g).is_some());
        assert_eq!(c.output_value("y").and_then(|v| v.to_u64()), Some(1));
        c.redo();
        assert!(c.schematic.node(nand).is_none());
        assert_eq!(c.output_value("y").and_then(|v| v.to_u64()), Some(1));

        // Host devices and board I/O ports cannot be packaged (boundary pins derive automatically).
        c.click_node(a, false);
        c.click_node(inst_id_placeholder(&c, &comp_ref), true);
        assert!(c.can_extract_selection_to_component().is_err());
        assert!(c.extract_selection_to_component(None).is_err());
        assert!(c.schematic.node(a).is_some());

        let scr = c.place_component(
            SchematicNodeKind::Device(DeviceKind::Screen { base: 0, flip: 0 }),
            "SCR",
            Vec2::new(160.0, 400.0),
        );
        c.click_node(scr, false);
        assert!(c.can_extract_selection_to_component().is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    fn inst_id_placeholder(c: &GameController, comp_ref: &ComponentRef) -> NodeId {
        c.schematic
            .nodes
            .iter()
            .find(|n| matches!(&n.kind, SchematicNodeKind::CustomComponent(r) if r == comp_ref))
            .map(|n| n.id)
            .unwrap()
    }

    #[test]
    fn edit_definition_updates_all_live_instances_and_nested_components() {
        let (mut c, dir) = temp_controller("live_propagate");
        c.select_sandbox(0);
        c.set_bench_mode(BenchMode::Build);

        let a = c.place_component(
            SchematicNodeKind::InputPort {
                name: "a".into(),
                width: 1,
                key: None,
            },
            "a",
            Vec2::new(64.0, 128.0),
        );
        let b = c.place_component(
            SchematicNodeKind::InputPort {
                name: "b".into(),
                width: 1,
                key: None,
            },
            "b",
            Vec2::new(64.0, 256.0),
        );
        let g1 = c.place_component(
            SchematicNodeKind::Primitive(CellKind::Not),
            "I1",
            Vec2::new(224.0, 128.0),
        );
        let y1 = c.place_component(
            SchematicNodeKind::OutputPort {
                name: "y1".into(),
                width: 1,
            },
            "y1",
            Vec2::new(400.0, 128.0),
        );
        let y2 = c.place_component(
            SchematicNodeKind::OutputPort {
                name: "y2".into(),
                width: 1,
            },
            "y2",
            Vec2::new(400.0, 256.0),
        );
        assert!(c.connect_pins(PinId { node: a, index: 0 }, PinId { node: g1, index: 0 }).is_some());
        assert!(c.connect_pins(PinId { node: g1, index: 1 }, PinId { node: y1, index: 0 }).is_some());

        c.click_node(g1, false);
        let inv_ref = c
            .extract_selection_to_component(Some("MyGate"))
            .expect("extract MyGate");
        let inst1 = c
            .schematic
            .nodes
            .iter()
            .find(|n| matches!(&n.kind, SchematicNodeKind::CustomComponent(r) if r == &inv_ref))
            .expect("inst1")
            .id;

        // Place a second live instance of MyGate and wire it to b -> y2.
        let inst2 = c
            .place_custom_component(inv_ref.clone(), Vec2::new(224.0, 256.0))
            .expect("place inst2");
        assert!(c.connect_pins(PinId { node: b, index: 0 }, PinId { node: inst2, index: 0 }).is_some());
        assert!(c.connect_pins(PinId { node: inst2, index: 1 }, PinId { node: y2, index: 0 }).is_some());

        // Rename component and verify both instances follow.
        c.rename_custom_component(&inv_ref, "Flip").expect("rename");
        assert_eq!(c.schematic.node(inst1).unwrap().label, "Flip");
        assert_eq!(c.schematic.node(inst2).unwrap().label, "Flip");

        // Edit definition: add a second output port driven by input (bypass) and rename first output.
        c.begin_edit_component_definition(inv_ref.clone())
            .expect("enter edit mode");
        assert_eq!(c.editing_component_name().as_deref(), Some("Flip"));
        assert!(c
            .allowed_bench_modes()
            .iter()
            .any(|(m, lock)| *m == BenchMode::VerilogHw && lock.is_some()));

        let in_node = c
            .schematic
            .nodes
            .iter()
            .find(|n| matches!(n.kind, SchematicNodeKind::InputPort { .. }))
            .expect("input port")
            .id;
        let out_copy = c.place_component(
            SchematicNodeKind::OutputPort {
                name: "copy".into(),
                width: 1,
            },
            "copy",
            Vec2::new(416.0, 240.0),
        );
        assert!(
            c.connect_pins(
                PinId { node: in_node, index: 0 },
                PinId { node: out_copy, index: 0 },
            )
            .is_some()
        );
        c.save_component_definition().expect("save definition");
        assert!(c.editing_component().is_none());

        // BOTH instances now have 1 input + 2 outputs and keep existing y1 / y2 wires!
        let n1 = c.schematic.node(inst1).expect("inst1 updated");
        let n2 = c.schematic.node(inst2).expect("inst2 updated");
        assert_eq!(n1.pins.len(), 3);
        assert_eq!(n2.pins.len(), 3);
        assert_ne!(n1.kind, SchematicNodeKind::CustomComponent(inv_ref.clone()));
        let latest_ref = match &n1.kind {
            SchematicNodeKind::CustomComponent(r) => r.clone(),
            other => panic!("expected CustomComponent, got {other:?}"),
        };

        c.set_input_value("a", LogicVec::from_u64(1, 1));
        c.set_input_value("b", LogicVec::from_u64(0, 1));
        assert_eq!(c.output_value("y1").and_then(|v| v.to_u64()), Some(0));
        assert_eq!(c.output_value("y2").and_then(|v| v.to_u64()), Some(1));

        // Cancel Edit Definition discards changes safely.
        c.begin_edit_component_definition(latest_ref.clone())
            .expect("re-enter edit mode");
        c.place_component(
            SchematicNodeKind::Primitive(CellKind::And),
            "TEMP",
            Vec2::new(320.0, 320.0),
        );
        c.cancel_edit_component_definition();
        assert!(c.editing_component().is_none());
        assert_eq!(c.schematic.node(inst1).unwrap().pins.len(), 3);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn editing_inner_component_republishes_outer_component() {
        let (mut c, dir) = temp_controller("nested_propagate");
        c.select_sandbox(0);
        c.set_bench_mode(BenchMode::Build);

        let g = c.place_component(
            SchematicNodeKind::Primitive(CellKind::Not),
            "G",
            Vec2::new(160.0, 160.0),
        );
        c.click_node(g, false);
        let inner = c.extract_selection_to_component(Some("Inner")).unwrap();
        let inner_inst = c
            .schematic
            .nodes
            .iter()
            .find(|n| matches!(&n.kind, SchematicNodeKind::CustomComponent(r) if r == &inner))
            .unwrap()
            .id;
        c.click_node(inner_inst, false);
        let outer = c.extract_selection_to_component(Some("Outer")).unwrap();
        let outer_version = |c: &GameController| {
            c.save_bundle.user_components.latest(&outer.id.0).unwrap().component_ref.version
        };
        let before = outer_version(&c);

        // Edit Inner: add a pass-through output, then save.
        c.begin_edit_component_definition(inner.clone()).unwrap();
        let in_node = c
            .schematic
            .nodes
            .iter()
            .find(|n| matches!(n.kind, SchematicNodeKind::InputPort { .. }))
            .unwrap()
            .id;
        let copy = c.place_component(
            SchematicNodeKind::OutputPort { name: "copy".into(), width: 1 },
            "copy",
            Vec2::new(416.0, 240.0),
        );
        assert!(c
            .connect_pins(PinId { node: in_node, index: 0 }, PinId { node: copy, index: 0 })
            .is_some());
        c.save_component_definition().expect("save Inner");

        // Outer must be republished against the new Inner version.
        assert!(outer_version(&c) > before, "Outer was not republished");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recursive_component_cycles_are_rejected() {
        let (mut c, dir) = temp_controller("cycle_guard");
        c.select_sandbox(0);
        c.set_bench_mode(BenchMode::Build);

        let g_a = c.place_component(
            SchematicNodeKind::Primitive(CellKind::Not),
            "A",
            Vec2::new(160.0, 160.0),
        );
        c.click_node(g_a, false);
        let ref_a = c.extract_selection_to_component(Some("CompA")).unwrap();

        let inst_a = c
            .schematic
            .nodes
            .iter()
            .find(|n| matches!(&n.kind, SchematicNodeKind::CustomComponent(r) if r == &ref_a))
            .unwrap()
            .id;
        c.click_node(inst_a, false);
        let ref_b = c.extract_selection_to_component(Some("CompB")).unwrap();

        c.begin_edit_component_definition(ref_a.clone()).unwrap();
        // Direct A -> A cycle and transitive A -> B -> A cycle are both blocked.
        assert!(c.would_component_create_cycle(&ref_a));
        assert!(c.would_component_create_cycle(&ref_b));
        assert!(c.place_custom_component(ref_a.clone(), Vec2::new(240.0, 240.0)).is_err());
        assert!(c.place_custom_component(ref_b.clone(), Vec2::new(240.0, 240.0)).is_err());
        assert_eq!(
            c.place_component_at(
                SchematicNodeKind::CustomComponent(ref_b),
                Vec2::new(240.0, 240.0),
            ),
            NodeId(0)
        );
        c.cancel_edit_component_definition();

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reusable_components_roundtrip_through_project_export_import() {
        let (mut c, dir) = temp_controller("project_roundtrip_fn");
        c.select_sandbox(0);
        c.set_bench_mode(BenchMode::Build);

        let inp = c.place_component(
            SchematicNodeKind::InputPort {
                name: "x".into(),
                width: 1,
                key: None,
            },
            "x",
            Vec2::new(64.0, 160.0),
        );
        let not_g = c.place_component(
            SchematicNodeKind::Primitive(CellKind::Not),
            "N1",
            Vec2::new(192.0, 160.0),
        );
        let out = c.place_component(
            SchematicNodeKind::OutputPort {
                name: "z".into(),
                width: 1,
            },
            "z",
            Vec2::new(320.0, 160.0),
        );
        c.connect_pins(PinId { node: inp, index: 0 }, PinId { node: not_g, index: 0 });
        c.connect_pins(PinId { node: not_g, index: 1 }, PinId { node: out, index: 0 });
        c.click_node(not_g, false);
        let fn_ref = c.extract_selection_to_component(Some("InvFn")).unwrap();

        let proj = c.export_project("WithInvFn");
        let json = serde_json::to_string(&proj).expect("serialize project");
        let parsed: crate::project_file::ProjectFile =
            serde_json::from_str(&json).expect("deserialize project");

        let (mut c2, dir2) = temp_controller("project_roundtrip_fn_2");
        c2.import_project(parsed);
        assert!(c2.user_reusable_components().iter().any(|d| d.display_name == "InvFn"));
        c2.set_input_value("x", LogicVec::from_u64(0, 1));
        assert_eq!(c2.output_value("z").and_then(|v| v.to_u64()), Some(1));
        c2.set_input_value("x", LogicVec::from_u64(1, 1));
        assert_eq!(c2.output_value("z").and_then(|v| v.to_u64()), Some(0));
        c2.begin_edit_component_definition(fn_ref).expect("open imported def");
        c2.cancel_edit_component_definition();

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&dir2);
    }
}
