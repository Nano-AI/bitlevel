//! Core application controller connecting all 5 BitLevel backend crates (`bitlevel-core`,
//! `bitlevel-sim`, `bitlevel-hdl`, `bitlevel-asm`, `bitlevel-curriculum`) to the GPUI view layer.

use bitlevel_asm::{
    assemble_bitpio_detailed, assemble_bl16_with_isa, bitpio_firmware, compile_tiny_c_with_isa,
    BitPioAssembly, CompiledTinyC,
};
use bitlevel_core::{
    AssembledProgram, CellKind, CellMetrics, ComponentId, ComponentRef, CustomComponentDef,
    CustomIsaTable, Diagnostic, LevelId, LevelMode, LevelTrack, LogicBit, LogicVec, NetId,
    Netlist, NetlistHash, NodeId, PinId, PinLayout, PlayMode, PortDir, ProtocolFrame,
    ProtocolKind, SchematicGraph, SchematicNodeKind, SourceKind, TestResult, Vec2,
    VerificationReport, Viewport, WaveformTrace, WireId, TINY_TAPEOUT_CELL_BUDGET,
};
use bitlevel_curriculum::{
    available_components_for_level, compute_campaign_summary, default_campaign_levels,
    is_level_unlocked, level_by_id, record_level_completion, reference_component_by_id,
    reference_library_components, reference_library_entries, sandbox_presets, CampaignSummary,
    LevelSpec, ProgressStore, ReferenceIcEntry, SandboxPreset, SaveBundle, VerificationSpec,
};
use bitlevel_hdl::{
    emit_verilog_from_schematic, evaluate_mutants, export_tiny_tapeout_bundle, synthesize_verilog,
    MutationConfig, TinyTapeoutConfig,
};
use bitlevel_sim::{
    compile_schematic, decode_i2c, decode_mystery, decode_pwm, decode_spi, decode_uart,
    sample_bit_stream, verify_bl16_program, verify_pio_protocol, verify_sequential,
    verify_truth_table, BitPioBlock, BitPioMachine, Bl16Cpu, Bl16Expectation, CanConfig,
    ComponentLibrary, CpuMode, CpuStopReason, I2cConfig, MedalThresholds, MysteryConfig,
    PinMapping, PioProtocolDecoder, PioProtocolSpec, PioSmConfig, PwmConfig, ShiftDir, SimConfig,
    SimEngine, SpiConfig, UartConfig, Ws2812bConfig,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Top-level application screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppScreen {
    TechTree,
    Workbench,
    Sandbox,
}

/// Active primary editor tab inside the Workbench / Sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EditorTab {
    Schematic,
    Verilog,
    Bl16Asm,
    BitPioAsm,
    TinyC,
    TinyCIr,
}

impl EditorTab {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Schematic => "Schematic",
            Self::Verilog => "Verilog RTL",
            Self::Bl16Asm => "BL-16 ASM",
            Self::BitPioAsm => "BitPIO ASM",
            Self::TinyC => "Tiny-C",
            Self::TinyCIr => "IR / ASM",
        }
    }

    pub const fn is_code_tab(self) -> bool {
        !matches!(self, Self::Schematic)
    }
}

/// Complete game state & orchestration controller shared by all GPUI views.
pub struct GameController {
    // Campaign, reference library & persistence
    pub catalog: Vec<LevelSpec>,
    pub reference_library: Vec<ReferenceIcEntry>,
    pub sandbox_presets: Vec<SandboxPreset>,
    pub progress_store: ProgressStore,
    pub save_bundle: SaveBundle,

    // Navigation & view selection
    pub screen: AppScreen,
    pub active_level_id: LevelId,
    pub active_sandbox_idx: Option<usize>,
    pub active_tab: EditorTab,

    // Interactive schematic state
    pub schematic: SchematicGraph,
    pub undo_stack: Vec<SchematicGraph>,
    pub redo_stack: Vec<SchematicGraph>,
    pub selected_node: Option<NodeId>,
    pub wiring_from_pin: Option<PinId>,
    pub viewport: Viewport,
    pub input_port_states: BTreeMap<String, LogicVec>,
    pub pin_to_net: BTreeMap<PinId, NetId>,

    // Code buffers & live mirror
    pub verilog_source: String,
    pub asm_source: String,
    pub pio_source: String,
    pub tiny_c_source: String,
    pub live_verilog_mirror: String,
    pub custom_isa: CustomIsaTable,
    pub pio_tx_bytes: Vec<u8>,

    // Live simulation & compilation state
    pub netlist: Option<Netlist>,
    pub netlist_hash: Option<NetlistHash>,
    pub sim_engine: Option<SimEngine>,
    pub bl16_cpu: Option<Bl16Cpu>,
    pub assembled_bl16: Option<AssembledProgram>,
    pub bitpio_machine: Option<BitPioMachine>,
    pub bitpio_block: Option<BitPioBlock>,
    pub assembled_pio: Option<BitPioAssembly>,
    pub compiled_tiny_c: Option<CompiledTinyC>,
    pub waveform: WaveformTrace,
    pub protocol_frames: Vec<ProtocolFrame>,
    pub cell_metrics: CellMetrics,
    pub diagnostics: Vec<Diagnostic>,
    pub last_verification: Option<VerificationReport>,
    pub revealed_hints: usize,
    pub scrub_cycle: Option<u64>,
    pub sim_running: bool,
    pub active_protocol_hint: ProtocolKind,
}

impl GameController {
    /// Construct a new controller backed by the default OS progress store path.
    pub fn new() -> Self {
        Self::with_progress_store(ProgressStore::default_location())
    }

    /// Construct a controller backed by a specific [`ProgressStore`] (ideal for tests).
    pub fn with_progress_store(progress_store: ProgressStore) -> Self {
        let save_bundle = progress_store.load().unwrap_or_default();
        let catalog = default_campaign_levels();
        let reference_library = reference_library_entries();
        let presets = sandbox_presets();

        let mut controller = Self {
            catalog,
            reference_library,
            sandbox_presets: presets,
            progress_store,
            save_bundle,
            screen: AppScreen::TechTree,
            active_level_id: LevelId::new("1.01"),
            active_sandbox_idx: None,
            active_tab: EditorTab::Schematic,
            schematic: SchematicGraph::new("first_spark"),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            selected_node: None,
            wiring_from_pin: None,
            viewport: Viewport::default(),
            input_port_states: BTreeMap::new(),
            pin_to_net: BTreeMap::new(),
            verilog_source: String::new(),
            asm_source: String::new(),
            pio_source: String::new(),
            tiny_c_source: String::new(),
            live_verilog_mirror: String::new(),
            custom_isa: CustomIsaTable::default(),
            pio_tx_bytes: vec![0x48, 0x69], // "Hi" default interactive payload
            netlist: None,
            netlist_hash: None,
            sim_engine: None,
            bl16_cpu: None,
            assembled_bl16: None,
            bitpio_machine: None,
            bitpio_block: None,
            assembled_pio: None,
            compiled_tiny_c: None,
            waveform: WaveformTrace::new(20),
            protocol_frames: Vec::new(),
            cell_metrics: CellMetrics::default(),
            diagnostics: Vec::new(),
            last_verification: None,
            revealed_hints: 0,
            scrub_cycle: None,
            sim_running: false,
            active_protocol_hint: ProtocolKind::Uart,
        };

        controller.load_starter_for_level();
        controller.sync_and_simulate();
        controller
    }

    /// Return the currently selected campaign [`LevelSpec`], if any.
    pub fn active_level(&self) -> Option<&LevelSpec> {
        self.catalog.iter().find(|l| l.id == self.active_level_id)
    }

    /// Return aggregate campaign mastery telemetry across all 6 tiers.
    pub fn campaign_summary(&self) -> CampaignSummary {
        compute_campaign_summary(&self.save_bundle, &self.catalog)
    }

    /// Returns `true` if `level_id` is unlocked under current play mode and completed prereqs.
    pub fn is_level_unlocked(&self, level_id: &LevelId) -> bool {
        is_level_unlocked(&self.save_bundle.progress, level_id)
    }

    /// Switch global [`PlayMode`] (`Guided`, `FastTrack`, `Sandbox`, `AsicFocus`) and persist.
    pub fn set_play_mode(&mut self, mode: PlayMode) {
        self.save_bundle.progress.play_mode = mode;
        let _ = self.progress_store.save_atomic(&self.save_bundle);
    }

    /// Return all Reference Library and player-published custom components available on this level.
    pub fn available_components(&self) -> Vec<CustomComponentDef> {
        available_components_for_level(&self.save_bundle, &self.active_level_id)
    }

    /// Build a [`ComponentLibrary`] containing all verified Reference Library ICs plus every
    /// immutable version of the player's custom Component Factory ICs.
    pub fn build_component_library(&self) -> ComponentLibrary {
        let mut lib = ComponentLibrary::new();
        for comp in reference_library_components() {
            lib.register(comp);
        }
        for versions in self.save_bundle.user_components.versions.values() {
            for comp in versions {
                lib.register(comp.clone());
            }
        }
        lib
    }

    /// Navigate to a campaign level, loading its starter schematic/code and resetting sim state.
    pub fn select_level(&mut self, id: LevelId) {
        self.active_level_id = id;
        self.active_sandbox_idx = None;
        self.screen = AppScreen::Workbench;
        self.revealed_hints = 0;
        self.last_verification = None;
        self.scrub_cycle = None;
        self.sim_running = false;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.selected_node = None;
        self.wiring_from_pin = None;

        if let Some(level) = self.active_level().cloned() {
            self.active_tab = default_tab_for_mode(level.mode);
            if let VerificationSpec::ProtocolAsic { suites, .. } = &level.verification_spec
                && let Some(first) = suites.first()
            {
                self.active_protocol_hint = first.protocol;
                if !first.payload_bytes.is_empty() {
                    self.pio_tx_bytes = first.payload_bytes.clone();
                }
            }
        }

        self.load_starter_for_level();
        self.sync_and_simulate();
    }

    /// Open one of the three built-in open-ended Sandbox presets (`0` Logic, `1` BL-16, `2` ASIC).
    pub fn select_sandbox(&mut self, preset_idx: usize) {
        let idx = preset_idx.min(self.sandbox_presets.len().saturating_sub(1));
        self.active_sandbox_idx = Some(idx);
        self.screen = AppScreen::Sandbox;
        self.revealed_hints = 0;
        self.last_verification = None;
        self.scrub_cycle = None;
        self.sim_running = false;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.selected_node = None;
        self.wiring_from_pin = None;

        if let Some(preset) = self.sandbox_presets.get(idx).cloned() {
            self.active_tab = default_tab_for_mode(preset.mode);
            self.schematic = preset
                .starters
                .starter_schematic
                .unwrap_or_else(|| SchematicGraph::new(&preset.id));
            self.verilog_source = preset.starters.starter_verilog.unwrap_or_default();
            self.asm_source = preset.starters.starter_asm.unwrap_or_default();
            self.pio_source = preset
                .starters
                .starter_pio
                .unwrap_or_else(|| bitpio_firmware::UART_TX.to_string());
            self.tiny_c_source = preset.starters.starter_tiny_c.unwrap_or_default();
            self.init_input_port_states_from_schematic();
        }

        self.sync_and_simulate();
    }

    /// Reveal the next progressive hint tier (clamped to `0..=4`).
    pub fn reveal_next_hint(&mut self) {
        if self.revealed_hints < 4 {
            self.revealed_hints += 1;
        }
    }

    /// Read the active code buffer for a given code [`EditorTab`].
    pub fn code_for_tab(&self, tab: EditorTab) -> &str {
        match tab {
            EditorTab::Schematic => &self.live_verilog_mirror,
            EditorTab::Verilog => &self.verilog_source,
            EditorTab::Bl16Asm => &self.asm_source,
            EditorTab::BitPioAsm => &self.pio_source,
            EditorTab::TinyC => &self.tiny_c_source,
            EditorTab::TinyCIr => self
                .compiled_tiny_c
                .as_ref()
                .map(|c| c.ir_listing.as_str())
                .unwrap_or(""),
        }
    }

    /// Replace the source text for a given [`EditorTab`].
    pub fn set_code_for_tab(&mut self, tab: EditorTab, content: String) {
        match tab {
            EditorTab::Verilog => self.verilog_source = content,
            EditorTab::Bl16Asm => self.asm_source = content,
            EditorTab::BitPioAsm => self.pio_source = content,
            EditorTab::TinyC => self.tiny_c_source = content,
            EditorTab::Schematic | EditorTab::TinyCIr => {}
        }
    }

    /// Load starter schematic and starter code buffers for the active campaign level.
    pub fn load_starter_for_level(&mut self) {
        let Some(spec) = self.active_level().cloned() else {
            return;
        };

        self.schematic = spec
            .starters
            .starter_schematic
            .unwrap_or_else(|| bitlevel_curriculum::starter_schematic_from_ports(&spec.id.0, &spec.ports));
        self.viewport = self.schematic.viewport;

        self.verilog_source = spec.starters.starter_verilog.unwrap_or_else(|| {
            emit_verilog_from_schematic(&self.schematic)
        });
        self.asm_source = spec.starters.starter_asm.unwrap_or_default();
        self.pio_source = spec.starters.starter_pio.unwrap_or_default();
        self.tiny_c_source = spec.starters.starter_tiny_c.unwrap_or_default();

        self.init_input_port_states_from_schematic();
    }

    /// Populate the active workspace with the level's worked reference skeleton/solution (when available).
    pub fn load_reference_solution(&mut self) {
        let Some(spec) = self.active_level().cloned() else {
            return;
        };
        if let Some(hint) = spec
            .hints
            .iter()
            .rev()
            .find_map(|h| h.skeleton_code.as_ref())
        {
            match self.active_tab {
                EditorTab::Verilog | EditorTab::Schematic => {
                    if hint.contains("module ") {
                        self.verilog_source = hint.clone();
                        self.active_tab = EditorTab::Verilog;
                    }
                }
                EditorTab::Bl16Asm => self.asm_source = hint.clone(),
                EditorTab::BitPioAsm => self.pio_source = hint.clone(),
                EditorTab::TinyC => self.tiny_c_source = hint.clone(),
                EditorTab::TinyCIr => {}
            }
        }
        // Also check Reference Library IC matching this level's first unlock component
        if let Some(comp_id) = spec.unlocks_components.first()
            && let Some(entry) = self
                .reference_library
                .iter()
                .find(|r| r.component.component_ref.id.0 == *comp_id)
        {
            self.verilog_source = entry.verilog_source.to_string();
        }
        self.revealed_hints = 4;
        self.sync_and_simulate();
    }

    // -----------------------------------------------------------------------
    // Interactive Schematic Editing
    // -----------------------------------------------------------------------

    fn push_undo(&mut self) {
        self.undo_stack.push(self.schematic.clone());
        if self.undo_stack.len() > 64 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    /// Place a primitive, port, probe, or custom component on the schematic canvas with canonical pins.
    pub fn place_component(
        &mut self,
        kind: SchematicNodeKind,
        label: impl Into<String>,
        pos: Vec2,
    ) -> NodeId {
        self.push_undo();
        let snapped = pos.snap(16.0);
        let (size, pins) = default_geometry_for_kind(&kind, &self.build_component_library());
        let id = self.schematic.add_node(label, kind, snapped, size, pins);
        self.selected_node = Some(id);
        self.init_input_port_states_from_schematic();
        self.sync_and_simulate();
        id
    }

    /// Move an existing node to a new snapped world coordinate.
    pub fn move_node(&mut self, id: NodeId, pos: Vec2) {
        let snapped = pos.snap(16.0);
        if let Some(node) = self.schematic.nodes.iter_mut().find(|n| n.id == id) {
            if node.position != snapped {
                self.push_undo();
                if let Some(node_mut) = self.schematic.nodes.iter_mut().find(|n| n.id == id) {
                    node_mut.position = snapped;
                }
            }
        }
    }

    /// Connect two schematic pins with a Manhattan-routed orthogonal wire.
    pub fn connect_pins(&mut self, from: PinId, to: PinId) -> Option<WireId> {
        if from == to || from.node == to.node {
            return None;
        }
        // Prevent duplicate wire between same pair
        if self
            .schematic
            .wires
            .iter()
            .any(|w| (w.from == from && w.to == to) || (w.from == to && w.to == from))
        {
            return None;
        }

        let from_pin = self
            .schematic
            .node(from.node)?
            .pins
            .get(from.index as usize)?
            .clone();
        let to_pin = self
            .schematic
            .node(to.node)?
            .pins
            .get(to.index as usize)?
            .clone();

        // Normalize direction so output drives input when applicable
        let (src, dst, width) = if from_pin.dir == PortDir::Input && to_pin.dir == PortDir::Output {
            (to, from, to_pin.width)
        } else {
            (from, to, from_pin.width)
        };

        let p0 = self.schematic.pin_world_pos(src)?;
        let p1 = self.schematic.pin_world_pos(dst)?;
        let mid_x = ((p0.x + p1.x) * 0.5 / 16.0).round() * 16.0;
        let waypoints = vec![Vec2::new(mid_x, p0.y), Vec2::new(mid_x, p1.y)];

        self.push_undo();
        let wid = self.schematic.add_wire(src, dst, width, waypoints);
        self.wiring_from_pin = None;
        self.sync_and_simulate();
        Some(wid)
    }

    /// Delete the currently selected node (if not a fixed level I/O port) and its incident wires.
    pub fn delete_selected(&mut self) {
        let Some(node_id) = self.selected_node else {
            return;
        };
        let is_fixed_port = self.schematic.node(node_id).is_some_and(|n| {
            matches!(
                n.kind,
                SchematicNodeKind::InputPort { .. }
                    | SchematicNodeKind::OutputPort { .. }
                    | SchematicNodeKind::InOutPort { .. }
            )
        });
        if is_fixed_port {
            return;
        }

        self.push_undo();
        self.schematic.nodes.retain(|n| n.id != node_id);
        self.schematic
            .wires
            .retain(|w| w.from.node != node_id && w.to.node != node_id);
        self.selected_node = None;
        self.wiring_from_pin = None;
        self.sync_and_simulate();
    }

    /// Undo the most recent schematic mutation.
    pub fn undo(&mut self) {
        if let Some(prev) = self.undo_stack.pop() {
            self.redo_stack.push(self.schematic.clone());
            self.schematic = prev;
            self.sync_and_simulate();
        }
    }

    /// Redo the most recently undone schematic mutation.
    pub fn redo(&mut self) {
        if let Some(next) = self.redo_stack.pop() {
            self.undo_stack.push(self.schematic.clone());
            self.schematic = next;
            self.sync_and_simulate();
        }
    }

    /// Toggle an interactive input port node (`0 <-> 1` for 1-bit, increment mod `2^W` for multi-bit)
    /// and re-evaluate live signals immediately.
    pub fn toggle_input_pin(&mut self, node_id: NodeId) {
        let target = self.schematic.node(node_id).and_then(|n| match &n.kind {
            SchematicNodeKind::InputPort { name, width }
            | SchematicNodeKind::InOutPort { name, width, .. } => Some((name.clone(), *width)),
            _ => None,
        });
        let Some((port_name, width)) = target else {
            return;
        };

        let cur = self
            .input_port_states
            .get(&port_name)
            .and_then(|v| v.to_u64())
            .unwrap_or(0);
        let mask = if width >= 64 {
            u64::MAX
        } else {
            (1u64 << width) - 1
        };
        let next = (cur.wrapping_add(1)) & mask;
        self.input_port_states
            .insert(port_name.clone(), LogicVec::from_u64(next, width));

        if let Some(engine) = &mut self.sim_engine {
            engine.set_inputs(&self.input_port_states);
            engine.eval_comb();
            self.waveform = engine.trace().clone();
        } else {
            self.sync_and_simulate();
        }
    }

    /// Query the live 4-state signal value on any schematic pin (respecting active `scrub_cycle`).
    pub fn live_pin_value(&self, pin: PinId) -> Option<LogicVec> {
        let net_id = self.pin_to_net.get(&pin).copied()?;
        let engine = self.sim_engine.as_ref()?;
        if let Some(cycle) = self.scrub_cycle {
            if let Some(net) = engine.netlist().net(net_id)
                && let Some(val) = self.waveform.value_at(&net.name, cycle)
            {
                return Some(val.clone());
            }
        }
        engine.get_net(net_id).cloned()
    }

    /// Package the current schematic/netlist as an immutable versioned custom IC (`IC@v1`, `IC@v2`, ...)
    /// and persist it in the player's Component Factory.
    pub fn package_custom_ic(&mut self, name: impl Into<String>) -> Result<ComponentRef, String> {
        self.sync_and_simulate();
        let netlist = self
            .netlist
            .clone()
            .ok_or_else(|| "Cannot package IC: current design has compilation errors.".to_string())?;
        let raw_name = name.into();
        let id = raw_name
            .trim()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
            .collect::<String>();
        if id.is_empty() {
            return Err("Component name cannot be empty.".into());
        }

        let def = CustomComponentDef {
            component_ref: ComponentRef {
                id: ComponentId(id.clone()),
                version: 1,
            },
            display_name: raw_name,
            description: format!("Custom component packaged from level {}", self.active_level_id),
            is_reference_library: false,
            ports: netlist.ports.clone(),
            metrics: CellMetrics::estimate_from_netlist(&netlist),
            netlist,
            schematic: Some(self.schematic.clone()),
        };

        let assigned = self.save_bundle.user_components.publish_version(def);
        self.save_bundle.progress.unlocked_components.insert(id);
        let _ = self.progress_store.save_atomic(&self.save_bundle);
        Ok(assigned)
    }

    // -----------------------------------------------------------------------
    // Live Compilation, Simulation & Stepping
    // -----------------------------------------------------------------------

    /// Compile the active Schematic or code buffer, regenerate the live Verilog mirror, update
    /// area/cell metrics & structural netlist hash, and settle initial simulation state.
    pub fn sync_and_simulate(&mut self) {
        self.diagnostics.clear();
        self.pin_to_net.clear();
        self.live_verilog_mirror = emit_verilog_from_schematic(&self.schematic);

        match self.active_tab {
            EditorTab::Schematic => {
                let lib = self.build_component_library();
                let compiled = compile_schematic(&self.schematic, &lib);
                self.diagnostics = compiled.diagnostics;
                self.pin_to_net = compiled.pin_to_net;
                let hash = compiled.netlist.structural_hash();
                let metrics = CellMetrics::estimate_from_netlist(&compiled.netlist);

                let mut engine = SimEngine::with_library(
                    compiled.netlist.clone(),
                    &lib,
                    SimConfig {
                        record_internal_nets: true,
                        ..SimConfig::default()
                    },
                );
                engine.set_probes(compiled.probes);
                engine.set_inputs(&self.input_port_states);
                engine.eval_comb();
                engine.tick();

                self.waveform = engine.trace().clone();
                self.netlist = Some(compiled.netlist);
                self.netlist_hash = Some(hash);
                self.cell_metrics = metrics;
                self.sim_engine = Some(engine);
            }
            EditorTab::Verilog => {
                self.compile_verilog_buffer();
            }
            EditorTab::Bl16Asm => {
                self.compile_bl16_buffer();
            }
            EditorTab::BitPioAsm => {
                self.compile_bitpio_buffer();
            }
            EditorTab::TinyC | EditorTab::TinyCIr => {
                self.compile_tiny_c_buffer();
            }
        }
    }

    /// Compile the currently active code buffer (`Verilog`, `BL-16 ASM`, `BitPIO ASM`, or `Tiny-C`).
    pub fn compile_code(&mut self) {
        match self.active_tab {
            EditorTab::Schematic => self.sync_and_simulate(),
            EditorTab::Verilog => self.compile_verilog_buffer(),
            EditorTab::Bl16Asm => self.compile_bl16_buffer(),
            EditorTab::BitPioAsm => self.compile_bitpio_buffer(),
            EditorTab::TinyC | EditorTab::TinyCIr => self.compile_tiny_c_buffer(),
        }
    }

    fn compile_verilog_buffer(&mut self) {
        let mod_name = self
            .active_level()
            .map(|l| l.id.0.replace('.', "_"))
            .unwrap_or_else(|| "top".into());
        let synth = synthesize_verilog(&mod_name, &self.verilog_source);
        self.diagnostics = synth.diagnostics;

        if let Some(nl) = synth.netlist {
            self.cell_metrics = synth
                .metrics
                .unwrap_or_else(|| CellMetrics::estimate_from_netlist(&nl));
            self.netlist_hash = synth.hash.or_else(|| Some(nl.structural_hash()));

            let lib = self.build_component_library();
            let mut engine = SimEngine::with_library(
                nl.clone(),
                &lib,
                SimConfig {
                    record_internal_nets: true,
                    ..SimConfig::default()
                },
            );
            engine.set_inputs(&self.input_port_states);
            engine.eval_comb();
            engine.tick();
            self.waveform = engine.trace().clone();
            self.netlist = Some(nl);
            self.sim_engine = Some(engine);
        } else {
            self.netlist = None;
            self.netlist_hash = None;
            self.sim_engine = None;
        }
    }

    fn compile_bl16_buffer(&mut self) {
        let assembled = assemble_bl16_with_isa(&self.asm_source, &self.custom_isa);
        self.diagnostics = assembled.diagnostics.clone();

        if !assembled.has_errors() {
            let mode = self
                .active_level()
                .and_then(|l| match &l.verification_spec {
                    VerificationSpec::Bl16Program {
                        require_pipelined: true,
                        ..
                    } => Some(CpuMode::Pipelined3Stage),
                    _ => None,
                })
                .unwrap_or(CpuMode::SingleCycle);

            let mut cpu = Bl16Cpu::new(mode);
            cpu.set_custom_isa(self.custom_isa.clone());
            cpu.load_assembled(&assembled);
            self.bl16_cpu = Some(cpu);
            self.waveform = WaveformTrace::new(20);
            self.record_cpu_waveform_sample(0);
        }
        self.assembled_bl16 = Some(assembled);
    }

    fn compile_tiny_c_buffer(&mut self) {
        let compiled = compile_tiny_c_with_isa(&self.tiny_c_source, &self.custom_isa);
        self.diagnostics = compiled.program.diagnostics.clone();

        if !compiled.has_errors() {
            self.asm_source = compiled.asm_listing.clone();
            let mut cpu = Bl16Cpu::new(CpuMode::SingleCycle);
            cpu.set_custom_isa(self.custom_isa.clone());
            cpu.load_assembled(&compiled.program);
            self.bl16_cpu = Some(cpu);
            self.assembled_bl16 = Some(compiled.program.clone());
            self.waveform = WaveformTrace::new(20);
            self.record_cpu_waveform_sample(0);
        }
        self.compiled_tiny_c = Some(compiled);
    }

    fn compile_bitpio_buffer(&mut self) {
        let assembly = assemble_bitpio_detailed(&self.pio_source);
        self.diagnostics = assembly.assembled.diagnostics.clone();

        if !assembly.has_errors() {
            let sm_cfg = default_pio_config_for_protocol(
                self.active_protocol_hint,
                assembly.program.side_set_bits,
            );
            let mut sm = BitPioMachine::new(0, assembly.program.clone(), sm_cfg);
            let mut block = BitPioBlock::new();
            if self.active_protocol_hint == ProtocolKind::I2c {
                block.set_uio_pullup(0b0000_0011);
            }
            block.add_sm(assembly.program.clone(), sm_cfg);

            for &byte in &self.pio_tx_bytes {
                sm.push_tx(byte as u32);
                if let Some(b_sm) = block.sms.first_mut() {
                    b_sm.push_tx(byte as u32);
                }
            }

            self.bitpio_machine = Some(sm);
            self.bitpio_block = Some(block);
            self.waveform = WaveformTrace::new(20);
            self.protocol_frames.clear();

            // Also ensure ASIC cell metrics reflect active Verilog netlist or reference BitPIO ASIC
            if self.netlist.is_none()
                && let Some(asic_ref) = reference_component_by_id("PROTOCOL_ASIC_TOP")
            {
                self.cell_metrics = asic_ref.metrics.clone();
                self.netlist_hash = Some(asic_ref.netlist.structural_hash());
                self.netlist = Some(asic_ref.netlist);
            }
        }
        self.assembled_pio = Some(assembly);
    }

    /// Advance the active simulation target by 1 clock cycle and refresh waveforms & protocol frames.
    pub fn step_clock(&mut self) {
        self.scrub_cycle = None;
        match self.active_tab {
            EditorTab::Schematic | EditorTab::Verilog => {
                if let Some(engine) = &mut self.sim_engine {
                    engine.set_inputs(&self.input_port_states);
                    engine.tick();
                    self.waveform = engine.trace().clone();
                }
            }
            EditorTab::Bl16Asm | EditorTab::TinyC | EditorTab::TinyCIr => {
                if let Some(cpu) = &mut self.bl16_cpu {
                    let c = cpu.stats.cycles;
                    let _ = cpu.step();
                    self.record_cpu_waveform_sample(c + 1);
                }
            }
            EditorTab::BitPioAsm => {
                if let Some(block) = &mut self.bitpio_block {
                    block.tick();
                    if let Some(first_sm) = block.sms.first() {
                        self.bitpio_machine = Some(first_sm.clone());
                    }
                    self.waveform = block.trace.clone();
                    self.decode_live_pio_frames();
                }
            }
        }
    }

    /// Advance the active simulation target by `n` clock cycles.
    pub fn run_cycles(&mut self, n: u64) {
        self.scrub_cycle = None;
        match self.active_tab {
            EditorTab::Schematic | EditorTab::Verilog => {
                if let Some(engine) = &mut self.sim_engine {
                    engine.set_inputs(&self.input_port_states);
                    for _ in 0..n {
                        engine.tick();
                    }
                    self.waveform = engine.trace().clone();
                }
            }
            EditorTab::Bl16Asm | EditorTab::TinyC | EditorTab::TinyCIr => {
                for _ in 0..n {
                    let halted = self
                        .bl16_cpu
                        .as_mut()
                        .map(|cpu| {
                            let c = cpu.stats.cycles;
                            let stop = cpu.step();
                            (c + 1, stop == CpuStopReason::Halted)
                        });
                    if let Some((cycle, is_halted)) = halted {
                        self.record_cpu_waveform_sample(cycle);
                        if is_halted {
                            break;
                        }
                    } else {
                        break;
                    }
                }
            }
            EditorTab::BitPioAsm => {
                if let Some(block) = &mut self.bitpio_block {
                    block.run_cycles(n);
                    if let Some(first_sm) = block.sms.first() {
                        self.bitpio_machine = Some(first_sm.clone());
                    }
                    self.waveform = block.trace.clone();
                    self.decode_live_pio_frames();
                }
            }
        }
    }

    /// Reset the active simulator back to cycle `0`.
    pub fn reset_sim(&mut self) {
        self.scrub_cycle = None;
        self.sim_running = false;
        self.protocol_frames.clear();
        self.sync_and_simulate();
    }

    /// Seek the interactive time-travel scrubber to `cycle` (or `None` to return to live head).
    pub fn scrub_to_cycle(&mut self, cycle: Option<u64>) {
        self.scrub_cycle = cycle;
        if let (Some(c), Some(engine)) = (cycle, &mut self.sim_engine) {
            let _ = engine.seek_cycle(c);
        }
    }

    fn record_cpu_waveform_sample(&mut self, cycle: u64) {
        if let Some(cpu) = &self.bl16_cpu {
            self.waveform
                .record("pc", cycle, LogicVec::from_u64(cpu.pc as u64, 16));
            self.waveform
                .record("r1", cycle, LogicVec::from_u64(cpu.reg(1) as u64, 16));
            self.waveform
                .record("r2", cycle, LogicVec::from_u64(cpu.reg(2) as u64, 16));
            self.waveform
                .record("sp_r6", cycle, LogicVec::from_u64(cpu.reg(6) as u64, 16));
            self.waveform.record(
                "halted",
                cycle,
                LogicVec::from_bit(LogicBit::from_bool(cpu.halted)),
            );
        }
    }

    fn decode_live_pio_frames(&mut self) {
        let frames = match self.active_protocol_hint {
            ProtocolKind::Uart => {
                let tx = sample_bit_stream(&self.waveform, "uo_out", 0);
                decode_uart(
                    &tx,
                    UartConfig {
                        cycles_per_bit: 8,
                        ..UartConfig::default()
                    },
                )
            }
            ProtocolKind::Spi => {
                let cs = sample_bit_stream(&self.waveform, "uo_out", 2);
                let sclk = sample_bit_stream(&self.waveform, "uo_out", 1);
                let mosi = sample_bit_stream(&self.waveform, "uo_out", 0);
                decode_spi(&cs, &sclk, &mosi, None, SpiConfig::default())
            }
            ProtocolKind::I2c => {
                let sda = sample_bit_stream(&self.waveform, "uio", 0);
                let scl = sample_bit_stream(&self.waveform, "uio", 1);
                decode_i2c(&sda, &scl, I2cConfig::default())
            }
            ProtocolKind::Pwm => {
                let line = sample_bit_stream(&self.waveform, "uo_out", 0);
                decode_pwm(&line, PwmConfig::default())
            }
            ProtocolKind::Mystery => {
                let line = sample_bit_stream(&self.waveform, "uo_out", 0);
                decode_mystery(&line, MysteryConfig::default())
            }
            _ => Vec::new(),
        };
        self.protocol_frames = frames.clone();
        self.waveform.protocol_frames = frames;
    }

    // -----------------------------------------------------------------------
    // Unified Level Verification & Progress Persistence
    // -----------------------------------------------------------------------

    /// Execute the active level's full [`VerificationSpec`], award medals & XP, enforce Tier 6
    /// single-netlist locks & 32K cell ceilings, and atomically save progress on pass.
    pub fn verify_current_level(&mut self) -> VerificationReport {
        self.sync_and_simulate();
        let Some(spec) = self.active_level().cloned() else {
            return VerificationReport::empty_pass(self.active_level_id.clone());
        };

        let used_guided_hints = self.revealed_hints >= 2;
        let sim_thresholds = MedalThresholds {
            par_gates: spec.medals.par_gates,
            par_standard_cells: spec.medals.par_cells,
            par_delay: spec.medals.par_delay,
            par_cycles: spec.medals.par_cycles,
            used_guided_hints,
        };
        let lib = self.build_component_library();

        let mut report = match &spec.verification_spec {
            VerificationSpec::TruthTable { vectors, .. } => {
                if let Some(nl) = &self.netlist {
                    verify_truth_table(spec.id.clone(), nl, &lib, vectors, sim_thresholds)
                } else {
                    failed_compile_report(spec.id.clone(), self.diagnostics.clone())
                }
            }
            VerificationSpec::Sequential { vectors, .. } => {
                if let Some(nl) = &self.netlist {
                    verify_sequential(spec.id.clone(), nl, &lib, vectors, sim_thresholds)
                } else {
                    failed_compile_report(spec.id.clone(), self.diagnostics.clone())
                }
            }
            VerificationSpec::VerilogRtl {
                vectors,
                forbid_latches,
                forbid_blocking_in_ff,
                required_mutant_kills,
            } => {
                // Ensure Verilog buffer is synthesized even if user clicked Verify from another tab
                if self.active_tab != EditorTab::Verilog && !self.verilog_source.trim().is_empty() {
                    self.compile_verilog_buffer();
                }
                if let Some(nl) = &self.netlist {
                    let is_seq = vectors.iter().any(|v| v.cycle > 0);
                    let mut rep = if is_seq {
                        verify_sequential(spec.id.clone(), nl, &lib, vectors, sim_thresholds)
                    } else {
                        verify_truth_table(spec.id.clone(), nl, &lib, vectors, sim_thresholds)
                    };

                    // Enforce Verilog RTL synthesis lint rules
                    let mut lint_failed = false;
                    if *forbid_latches && self.diagnostics.iter().any(|d| d.code == "HDL-W001") {
                        lint_failed = true;
                        rep.results.push(TestResult {
                            name: "lint_zero_latches".into(),
                            passed: false,
                            failing_cycle: None,
                            expected: Some("0 inferred latches".into()),
                            actual: Some("HDL-W001 latch warning".into()),
                            detail: "Inferred latch detected in combinational block; assign defaults on all branches.".into(),
                        });
                    }
                    if *forbid_blocking_in_ff
                        && self.diagnostics.iter().any(|d| d.code == "HDL-W002")
                    {
                        lint_failed = true;
                        rep.results.push(TestResult {
                            name: "lint_nonblocking_ff".into(),
                            passed: false,
                            failing_cycle: None,
                            expected: Some("non-blocking (<=) in always_ff".into()),
                            actual: Some("HDL-W002 blocking (=) warning".into()),
                            detail: "Use non-blocking `<=` assignments inside sequential `always_ff` blocks.".into(),
                        });
                    }

                    // Run Tier 3 mutation testing if requested
                    if let Some(min_kills) = required_mutant_kills
                        && rep.passed
                    {
                        let mut_report =
                            evaluate_mutants(nl, &MutationConfig::default(), |candidate_nl| {
                                let m_rep = if is_seq {
                                    verify_sequential(
                                        spec.id.clone(),
                                        candidate_nl,
                                        &lib,
                                        vectors,
                                        MedalThresholds::default(),
                                    )
                                } else {
                                    verify_truth_table(
                                        spec.id.clone(),
                                        candidate_nl,
                                        &lib,
                                        vectors,
                                        MedalThresholds::default(),
                                    )
                                };
                                m_rep.passed
                            });
                        let ok = mut_report.killed >= (*min_kills as usize).min(mut_report.total_mutants);
                        if !ok {
                            lint_failed = true;
                        }
                        rep.results.push(TestResult {
                            name: "mutation_coverage".into(),
                            passed: ok,
                            failing_cycle: None,
                            expected: Some(format!(">= {min_kills} mutants killed")),
                            actual: Some(format!(
                                "{}/{} killed ({:.0}%)",
                                mut_report.killed,
                                mut_report.total_mutants,
                                mut_report.score_percent
                            )),
                            detail: "Automated mutation fault-injection coverage check.".into(),
                        });
                    }

                    rep.diagnostics.extend(self.diagnostics.clone());
                    if lint_failed {
                        rep.passed = false;
                        rep.earned_medals.clear();
                    }
                    rep
                } else {
                    failed_compile_report(spec.id.clone(), self.diagnostics.clone())
                }
            }
            VerificationSpec::Bl16Program {
                expectations,
                require_pipelined,
                ..
            } => {
                // Compile Tiny-C or BL-16 ASM
                if self.active_tab == EditorTab::TinyC || !self.tiny_c_source.trim().is_empty() && self.asm_source.trim().is_empty() {
                    self.compile_tiny_c_buffer();
                } else {
                    self.compile_bl16_buffer();
                }

                if let Some(assembled) = &self.assembled_bl16
                    && !assembled.has_errors()
                {
                    let mode = if *require_pipelined {
                        CpuMode::Pipelined3Stage
                    } else {
                        CpuMode::SingleCycle
                    };
                    let mut combined_results = Vec::new();
                    let mut total_passed = 0usize;
                    let mut total_tests = 0usize;
                    let mut total_cycles = 0u64;
                    let mut first_fail = None;
                    let mut last_wave = None;

                    for exp in expectations {
                        let sim_exp = Bl16Expectation {
                            mode,
                            max_cycles: exp.max_cycles,
                            require_halt: true,
                            initial_regs: BTreeMap::new(),
                            initial_mem_u16: exp.initial_ram.clone(),
                            initial_mmio: exp.initial_mmio.clone(),
                            expected_regs: exp.expected_regs.clone(),
                            expected_mem_u16: exp.expected_ram.clone(),
                            expected_mmio: exp.expected_mmio_writes.iter().copied().collect(),
                            custom_isa: Some(self.custom_isa.clone()),
                        };
                        let r = verify_bl16_program(
                            spec.id.clone(),
                            &assembled.words,
                            &sim_exp,
                            sim_thresholds,
                        );
                        total_passed += r.passed_tests;
                        total_tests += r.total_tests;
                        total_cycles = total_cycles.max(r.total_cycles);
                        if first_fail.is_none() {
                            first_fail = r.first_failure_cycle;
                        }
                        combined_results.extend(r.results);
                        if r.waveform.is_some() {
                            last_wave = r.waveform;
                        }
                    }

                    let passed = total_passed == total_tests && total_tests > 0;
                    let metrics = self.cell_metrics.clone();
                    let medals = sim_thresholds.compute_medals(passed, &metrics, total_cycles);
                    VerificationReport {
                        level_id: spec.id.clone(),
                        passed,
                        total_tests,
                        passed_tests: total_passed,
                        total_cycles,
                        first_failure_cycle: first_fail,
                        metrics,
                        netlist_hash: self.netlist_hash,
                        earned_medals: medals,
                        results: combined_results,
                        diagnostics: self.diagnostics.clone(),
                        waveform: last_wave,
                    }
                } else {
                    failed_compile_report(spec.id.clone(), self.diagnostics.clone())
                }
            }
            VerificationSpec::ProtocolAsic {
                suites,
                require_single_netlist,
            } => {
                // Compile BitPIO firmware + ensure hardware netlist metrics are available
                if !self.pio_source.trim().is_empty() {
                    self.compile_bitpio_buffer();
                } else if !self.verilog_source.trim().is_empty() {
                    self.compile_verilog_buffer();
                }

                let hardware_metrics = if self.cell_metrics.standard_cells > 0 {
                    self.cell_metrics.clone()
                } else {
                    reference_component_by_id("PROTOCOL_ASIC_TOP")
                        .map(|c| c.metrics)
                        .unwrap_or_default()
                };
                let hardware_hash = self.netlist_hash.or_else(|| {
                    reference_component_by_id("PROTOCOL_ASIC_TOP")
                        .map(|c| c.netlist.structural_hash())
                });

                if let Some(pio_asm) = &self.assembled_pio
                    && !pio_asm.has_errors()
                {
                    let suite = suites.first().cloned().unwrap_or_else(|| {
                        bitlevel_curriculum::ProtocolTestSpec::standard(
                            ProtocolKind::Uart,
                            115_200,
                            vec![0x48, 0x69],
                            400,
                        )
                    });
                    let pio_spec =
                        build_pio_protocol_spec(&suite, pio_asm.program.clone());
                    let mut rep = verify_pio_protocol(
                        spec.id.clone(),
                        &pio_spec,
                        hardware_metrics.clone(),
                        sim_thresholds,
                    );
                    rep.netlist_hash = hardware_hash;

                    // Enforce 32,000 standard-cell ceiling
                    let budget = spec
                        .medals
                        .max_cells
                        .unwrap_or(TINY_TAPEOUT_CELL_BUDGET);
                    if hardware_metrics.standard_cells > budget {
                        rep.passed = false;
                        rep.earned_medals.clear();
                        rep.results.push(TestResult {
                            name: "asic_cell_budget".into(),
                            passed: false,
                            failing_cycle: None,
                            expected: Some(format!("<= {budget} cells")),
                            actual: Some(format!("{} cells", hardware_metrics.standard_cells)),
                            detail: "Design exceeds the Tiny Tapeout 8x4 standard-cell ceiling."
                                .into(),
                        });
                    }
                    if *require_single_netlist && rep.netlist_hash.is_none() {
                        rep.passed = false;
                    }
                    rep
                } else if let Some(nl) = &self.netlist {
                    // Pure Verilog ASIC hardware block levels (e.g., 6.01..6.05)
                    let budget = spec
                        .medals
                        .max_cells
                        .unwrap_or(TINY_TAPEOUT_CELL_BUDGET);
                    let fits = hardware_metrics.standard_cells <= budget
                        && !self.diagnostics.iter().any(Diagnostic::is_error);
                    let mut rep = VerificationReport {
                        level_id: spec.id.clone(),
                        passed: fits,
                        total_tests: 1,
                        passed_tests: usize::from(fits),
                        total_cycles: 1,
                        first_failure_cycle: None,
                        metrics: hardware_metrics.clone(),
                        netlist_hash: Some(nl.structural_hash()),
                        earned_medals: sim_thresholds.compute_medals(fits, &hardware_metrics, 1),
                        results: vec![TestResult {
                            name: "asic_rtl_synthesis_and_budget".into(),
                            passed: fits,
                            failing_cycle: None,
                            expected: Some(format!("Clean RTL <= {budget} cells")),
                            actual: Some(format!("{} cells", hardware_metrics.standard_cells)),
                            detail: if fits {
                                "Synthesizable RTL verified within Tiny Tapeout cell budget.".into()
                            } else {
                                "RTL synthesis errors or cell budget exceeded.".into()
                            },
                        }],
                        diagnostics: self.diagnostics.clone(),
                        waveform: Some(self.waveform.clone()),
                    };
                    if let Some(w) = &rep.waveform {
                        self.protocol_frames = w.protocol_frames.clone();
                    }
                    rep.metrics = hardware_metrics;
                    rep
                } else {
                    failed_compile_report(spec.id.clone(), self.diagnostics.clone())
                }
            }
        };

        // Sync waveform & protocol overlays from verification run
        if let Some(wave) = &report.waveform {
            self.waveform = wave.clone();
            self.protocol_frames = wave.protocol_frames.clone();
        }
        self.cell_metrics = report.metrics.clone();

        // Enforce single-netlist lock & persist progress atomically on pass
        if report.passed {
            match record_level_completion(&mut self.save_bundle, &report, used_guided_hints) {
                Ok(_newly_unlocked) => {
                    let _ = self.progress_store.save_atomic(&self.save_bundle);
                }
                Err(err) => {
                    report.passed = false;
                    report.earned_medals.clear();
                    report.diagnostics.push(Diagnostic::error(
                        SourceKind::Testbench,
                        "ASIC-E001",
                        err.to_string(),
                    ));
                }
            }
        }

        self.last_verification = Some(report.clone());
        report
    }

    // -----------------------------------------------------------------------
    // Real-World Exports (IEEE VCD & Tiny Tapeout IHP 130nm Bundle)
    // -----------------------------------------------------------------------

    /// Export the current [`WaveformTrace`] as a standard IEEE `.vcd` file.
    pub fn export_vcd(&self, output_dir: Option<&Path>) -> Result<PathBuf, String> {
        let dir = output_dir
            .map(PathBuf::from)
            .unwrap_or_else(default_export_dir);
        fs::create_dir_all(&dir).map_err(|e| format!("failed to create export dir: {e}"))?;

        let mod_name = sanitize_file_stem(&self.active_level_id.0);
        let path = dir.join(format!("bitlevel_{mod_name}.vcd"));
        let vcd = self.waveform.to_vcd(&mod_name);
        fs::write(&path, vcd).map_err(|e| format!("failed to write VCD file: {e}"))?;
        Ok(path)
    }

    /// Export a complete Tiny Tapeout IHP 130nm bundle (`tt_um_bitlevel_asic.v`, `test.py`,
    /// `info.yaml`) for the active synthesized netlist (or reference ASIC if none built yet).
    pub fn export_tiny_tapeout(&self, output_dir: Option<&Path>) -> Result<PathBuf, String> {
        let netlist = self
            .netlist
            .clone()
            .or_else(|| reference_component_by_id("PROTOCOL_ASIC_TOP").map(|c| c.netlist))
            .ok_or_else(|| "No synthesized netlist available to export.".to_string())?;

        let level_title = self
            .active_level()
            .map(|l| l.title.clone())
            .unwrap_or_else(|| "BitLevel ASIC".into());

        let cfg = TinyTapeoutConfig {
            top_module: "tt_um_bitlevel_asic".into(),
            title: level_title,
            author: "bitlevel_builder".into(),
            description: "Synthesizable digital logic & protocol ASIC built in BitLevel".into(),
            clock_hz: 50_000_000,
            tiles: None,
        };

        let bundle = export_tiny_tapeout_bundle(&netlist, &cfg);
        let base_dir = output_dir
            .map(PathBuf::from)
            .unwrap_or_else(default_export_dir);
        let out_dir = base_dir.join(format!(
            "tinytapeout_{}",
            sanitize_file_stem(&self.active_level_id.0)
        ));
        fs::create_dir_all(&out_dir)
            .map_err(|e| format!("failed to create Tiny Tapeout export directory: {e}"))?;

        fs::write(out_dir.join(&bundle.verilog_filename), &bundle.verilog_source)
            .map_err(|e| format!("failed to write Verilog wrapper: {e}"))?;
        fs::write(
            out_dir.join(&bundle.testbench_filename),
            &bundle.testbench_source,
        )
        .map_err(|e| format!("failed to write cocotb testbench: {e}"))?;
        fs::write(
            out_dir.join(&bundle.info_yaml_filename),
            &bundle.info_yaml_source,
        )
        .map_err(|e| format!("failed to write info.yaml: {e}"))?;

        Ok(out_dir)
    }

    fn init_input_port_states_from_schematic(&mut self) {
        let mut next = BTreeMap::new();
        for node in &self.schematic.nodes {
            match &node.kind {
                SchematicNodeKind::InputPort { name, width }
                | SchematicNodeKind::InOutPort { name, width, .. } => {
                    let val = self
                        .input_port_states
                        .get(name)
                        .cloned()
                        .unwrap_or_else(|| LogicVec::zeros(*width));
                    next.insert(name.clone(), val.resize_zero(*width));
                }
                _ => {}
            }
        }
        self.input_port_states = next;
    }

    /// Look up any [`LevelSpec`] in the catalog by ID.
    pub fn level(&self, id: &LevelId) -> Option<&LevelSpec> {
        level_by_id(id)
            .and_then(|_| self.catalog.iter().find(|l| l.id == *id))
    }

    /// Returns whether the active level is a Fast-Track Placement Trial.
    pub fn is_active_fast_track(&self) -> bool {
        self.active_level()
            .is_some_and(|l| l.track == LevelTrack::PlacementTrial)
    }
}

impl Default for GameController {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// Internal Helpers
// ---------------------------------------------------------------------------

fn default_tab_for_mode(mode: LevelMode) -> EditorTab {
    match mode {
        LevelMode::Schematic | LevelMode::DualMirror => EditorTab::Schematic,
        LevelMode::Verilog | LevelMode::FastTrackTrial => EditorTab::Verilog,
        LevelMode::Assembly => EditorTab::Bl16Asm,
        LevelMode::TinyC => EditorTab::TinyC,
        LevelMode::AsicProtocol => EditorTab::BitPioAsm,
        LevelMode::Sandbox => EditorTab::Schematic,
    }
}

fn failed_compile_report(level_id: LevelId, diagnostics: Vec<Diagnostic>) -> VerificationReport {
    VerificationReport {
        level_id,
        passed: false,
        total_tests: 1,
        passed_tests: 0,
        total_cycles: 0,
        first_failure_cycle: Some(0),
        metrics: CellMetrics::default(),
        netlist_hash: None,
        earned_medals: Vec::new(),
        results: vec![TestResult {
            name: "compilation".into(),
            passed: false,
            failing_cycle: Some(0),
            expected: Some("0 compilation errors".into()),
            actual: Some(format!(
                "{} error(s)",
                diagnostics.iter().filter(|d| d.is_error()).count()
            )),
            detail: diagnostics
                .first()
                .map(ToString::to_string)
                .unwrap_or_else(|| "Design failed to compile.".into()),
        }],
        diagnostics,
        waveform: None,
    }
}

fn default_export_dir() -> PathBuf {
    dirs::data_dir()
        .map(|d| d.join("BitLevel").join("exports"))
        .unwrap_or_else(|| std::env::temp_dir().join("bitlevel_exports"))
}

fn sanitize_file_stem(raw: &str) -> String {
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn default_pio_config_for_protocol(protocol: ProtocolKind, side_set_bits: u8) -> PioSmConfig {
    let mut cfg = PioSmConfig {
        pins: PinMapping {
            out_base: 0,
            out_count: 1,
            set_base: 0,
            set_count: 1,
            in_base: 0,
            sideset_base: 0,
            sideset_count: side_set_bits,
            sideset_pindirs: false,
            jmp_pin: 0,
        },
        out_shift_dir: ShiftDir::Right,
        in_shift_dir: ShiftDir::Right,
        ..PioSmConfig::default()
    };

    match protocol {
        ProtocolKind::Uart => {
            cfg.pins.sideset_base = 0;
            cfg.pins.out_base = 0;
            cfg.pins.out_count = 1;
        }
        ProtocolKind::Spi => {
            cfg.out_shift_dir = ShiftDir::Left;
            cfg.in_shift_dir = ShiftDir::Left;
            cfg.pins.out_base = 0; // MOSI on bit 0
            cfg.pins.sideset_base = 1; // SCLK on bit 1
        }
        ProtocolKind::I2c => {
            cfg.out_shift_dir = ShiftDir::Left;
            cfg.use_uio_bus = true;
            cfg.read_from_uio = true;
            cfg.pins.sideset_pindirs = true;
            cfg.pins.sideset_base = 1; // SCL on uio[1]
            cfg.pins.out_base = 0;     // SDA on uio[0]
        }
        _ => {}
    }

    cfg
}

fn build_pio_protocol_spec(
    suite: &bitlevel_curriculum::ProtocolTestSpec,
    program: bitlevel_core::BitPioProgram,
) -> PioProtocolSpec {
    let sm_config = default_pio_config_for_protocol(suite.protocol, program.side_set_bits);
    let tx_fifo_words: Vec<u32> = suite.payload_bytes.iter().map(|&b| b as u32).collect();
    let uio_pullup_mask = if suite.protocol == ProtocolKind::I2c {
        0b0000_0011
    } else {
        0
    };

    let decoder = match suite.protocol {
        ProtocolKind::Uart => PioProtocolDecoder::Uart {
            signal: "uo_out".into(),
            bit: 0,
            config: UartConfig {
                cycles_per_bit: 8,
                ..UartConfig::default()
            },
            rx_inject_bytes: Vec::new(),
            rx_pin_bit: 0,
        },
        ProtocolKind::Spi => PioProtocolDecoder::Spi {
            signal: "uo_out".into(),
            cs_bit: 2,
            sclk_bit: 1,
            mosi_bit: 0,
            miso_in_bit: Some(0),
            config: SpiConfig::default(),
            slave_responses: Vec::new(),
        },
        ProtocolKind::I2c => PioProtocolDecoder::I2c {
            signal: "uio".into(),
            sda_bit: 0,
            scl_bit: 1,
            config: I2cConfig::default(),
            slave_addr: Some(0x50),
            slave_stretch_cycles: if suite.inject_backpressure { 4 } else { 0 },
            slave_tx_bytes: Vec::new(),
        },
        ProtocolKind::Ps2 => PioProtocolDecoder::Ps2 {
            signal: "uio".into(),
            clk_bit: 1,
            data_bit: 0,
        },
        ProtocolKind::Jtag | ProtocolKind::Swd => PioProtocolDecoder::Jtag {
            signal: "uo_out".into(),
            tck_bit: 0,
            tms_bit: 1,
            tdi_bit: 2,
        },
        ProtocolKind::Can => PioProtocolDecoder::Can {
            signal: "uo_out".into(),
            bit: 0,
            config: CanConfig::default(),
        },
        ProtocolKind::Pwm => PioProtocolDecoder::Pwm {
            signal: "uo_out".into(),
            bit: 0,
            config: PwmConfig::default(),
        },
        ProtocolKind::Ws2812b => PioProtocolDecoder::Ws2812b {
            signal: "uo_out".into(),
            bit: 0,
            config: Ws2812bConfig::default(),
        },
        ProtocolKind::Mystery | ProtocolKind::UsbLs | ProtocolKind::Ethernet10M => {
            PioProtocolDecoder::Mystery {
                signal: "uo_out".into(),
                bit: 0,
                config: MysteryConfig::default(),
            }
        }
    };

    PioProtocolSpec {
        name: format!("{:?}_suite", suite.protocol),
        protocol: suite.protocol,
        program,
        sm_config,
        uio_pullup_mask,
        tx_fifo_words,
        run_cycles: suite.max_cycles.clamp(120, 4_000),
        decoder,
        expected_wire_bytes: suite.payload_bytes.clone(),
        expected_rx_fifo: Vec::new(),
    }
}

/// Generate standard node dimensions and canonical pin layouts matching `bitlevel-sim::compile_schematic`.
pub fn default_geometry_for_kind(
    kind: &SchematicNodeKind,
    library: &ComponentLibrary,
) -> (Vec2, Vec<PinLayout>) {
    match kind {
        SchematicNodeKind::InputPort { width, .. } => (
            Vec2::new(64.0, 32.0),
            vec![PinLayout {
                name: "out".into(),
                dir: PortDir::Output,
                width: (*width).max(1),
                offset: Vec2::new(64.0, 16.0),
            }],
        ),
        SchematicNodeKind::OutputPort { width, .. } => (
            Vec2::new(64.0, 32.0),
            vec![PinLayout {
                name: "in".into(),
                dir: PortDir::Input,
                width: (*width).max(1),
                offset: Vec2::new(0.0, 16.0),
            }],
        ),
        SchematicNodeKind::InOutPort { width, .. } => (
            Vec2::new(64.0, 32.0),
            vec![PinLayout {
                name: "io".into(),
                dir: PortDir::InOut,
                width: (*width).max(1),
                offset: Vec2::new(64.0, 16.0),
            }],
        ),
        SchematicNodeKind::Probe { .. } => (
            Vec2::new(56.0, 28.0),
            vec![PinLayout {
                name: "in".into(),
                dir: PortDir::Input,
                width: 1,
                offset: Vec2::new(0.0, 14.0),
            }],
        ),
        SchematicNodeKind::ClockSource { .. } => (
            Vec2::new(64.0, 32.0),
            vec![PinLayout {
                name: "clk".into(),
                dir: PortDir::Output,
                width: 1,
                offset: Vec2::new(64.0, 16.0),
            }],
        ),
        SchematicNodeKind::Primitive(cell_kind) => default_primitive_geometry(cell_kind),
        SchematicNodeKind::CustomComponent(comp_ref) => {
            if let Some(def) = library.get(comp_ref) {
                let mut ins = Vec::new();
                let mut outs = Vec::new();
                for p in &def.ports {
                    if p.dir == PortDir::Output {
                        outs.push(p);
                    } else {
                        ins.push(p);
                    }
                }
                let rows = ins.len().max(outs.len()).max(2);
                let h = (rows as f32) * 24.0 + 24.0;
                let w = 112.0;
                let mut pins = Vec::new();
                for (i, p) in ins.iter().enumerate() {
                    pins.push(PinLayout {
                        name: p.name.clone(),
                        dir: p.dir,
                        width: p.width,
                        offset: Vec2::new(0.0, 20.0 + (i as f32) * 24.0),
                    });
                }
                for (i, p) in outs.iter().enumerate() {
                    pins.push(PinLayout {
                        name: p.name.clone(),
                        dir: p.dir,
                        width: p.width,
                        offset: Vec2::new(w, 20.0 + (i as f32) * 24.0),
                    });
                }
                (Vec2::new(w, h), pins)
            } else {
                (Vec2::new(96.0, 56.0), Vec::new())
            }
        }
    }
}

fn default_primitive_geometry(kind: &CellKind) -> (Vec2, Vec<PinLayout>) {
    match kind {
        CellKind::Not | CellKind::Buf => (
            Vec2::new(64.0, 40.0),
            vec![
                PinLayout {
                    name: "a".into(),
                    dir: PortDir::Input,
                    width: 1,
                    offset: Vec2::new(0.0, 20.0),
                },
                PinLayout {
                    name: "y".into(),
                    dir: PortDir::Output,
                    width: 1,
                    offset: Vec2::new(64.0, 20.0),
                },
            ],
        ),
        CellKind::Const(v) => (
            Vec2::new(56.0, 32.0),
            vec![PinLayout {
                name: "y".into(),
                dir: PortDir::Output,
                width: v.width(),
                offset: Vec2::new(56.0, 16.0),
            }],
        ),
        CellKind::PullUp | CellKind::PullDown => (
            Vec2::new(48.0, 32.0),
            vec![PinLayout {
                name: "y".into(),
                dir: PortDir::Output,
                width: 1,
                offset: Vec2::new(48.0, 16.0),
            }],
        ),
        CellKind::TriBuf => (
            Vec2::new(72.0, 48.0),
            vec![
                PinLayout {
                    name: "a".into(),
                    dir: PortDir::Input,
                    width: 1,
                    offset: Vec2::new(0.0, 16.0),
                },
                PinLayout {
                    name: "en".into(),
                    dir: PortDir::Input,
                    width: 1,
                    offset: Vec2::new(0.0, 36.0),
                },
                PinLayout {
                    name: "y".into(),
                    dir: PortDir::Output,
                    width: 1,
                    offset: Vec2::new(72.0, 24.0),
                },
            ],
        ),
        CellKind::Mux { select_bits } => {
            let ways = 1usize << (*select_bits).min(3);
            let h = (ways as f32) * 20.0 + 28.0;
            let mut pins = Vec::new();
            for i in 0..ways {
                pins.push(PinLayout {
                    name: format!("d{i}"),
                    dir: PortDir::Input,
                    width: 1,
                    offset: Vec2::new(0.0, 14.0 + (i as f32) * 20.0),
                });
            }
            pins.push(PinLayout {
                name: "sel".into(),
                dir: PortDir::Input,
                width: (*select_bits).max(1),
                offset: Vec2::new(36.0, h),
            });
            pins.push(PinLayout {
                name: "y".into(),
                dir: PortDir::Output,
                width: 1,
                offset: Vec2::new(76.0, h * 0.5),
            });
            (Vec2::new(76.0, h), pins)
        }
        CellKind::Dff { .. } => (
            Vec2::new(80.0, 64.0),
            vec![
                PinLayout {
                    name: "d".into(),
                    dir: PortDir::Input,
                    width: 1,
                    offset: Vec2::new(0.0, 16.0),
                },
                PinLayout {
                    name: "clk".into(),
                    dir: PortDir::Input,
                    width: 1,
                    offset: Vec2::new(0.0, 36.0),
                },
                PinLayout {
                    name: "rst".into(),
                    dir: PortDir::Input,
                    width: 1,
                    offset: Vec2::new(0.0, 52.0),
                },
                PinLayout {
                    name: "q".into(),
                    dir: PortDir::Output,
                    width: 1,
                    offset: Vec2::new(80.0, 24.0),
                },
            ],
        ),
        CellKind::Dlatch => (
            Vec2::new(80.0, 56.0),
            vec![
                PinLayout {
                    name: "d".into(),
                    dir: PortDir::Input,
                    width: 1,
                    offset: Vec2::new(0.0, 16.0),
                },
                PinLayout {
                    name: "en".into(),
                    dir: PortDir::Input,
                    width: 1,
                    offset: Vec2::new(0.0, 40.0),
                },
                PinLayout {
                    name: "q".into(),
                    dir: PortDir::Output,
                    width: 1,
                    offset: Vec2::new(80.0, 28.0),
                },
            ],
        ),
        _ => (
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
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitlevel_asm::tiny_c_examples;
    use bitlevel_core::Medal;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn temp_controller(tag: &str) -> (GameController, PathBuf) {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "bitlevel_ui_ctrl_{}_{}_{}",
            tag,
            std::process::id(),
            n
        ));
        let _ = fs::remove_dir_all(&dir);
        let store = ProgressStore::at_path(dir.join("progress.json"));
        (GameController::with_progress_store(store), dir)
    }

    #[test]
    fn tier1_not_gate_schematic_wiring_verifies_awards_medal_and_persists() {
        let (mut ctrl, dir) = temp_controller("not_gate");
        ctrl.select_level(LevelId::new("1.02"));

        // Locate starter input port `a` and output port `y`
        let in_a = ctrl
            .schematic
            .nodes
            .iter()
            .find(|n| matches!(&n.kind, SchematicNodeKind::InputPort { name, .. } if name == "a"))
            .expect("starter input a")
            .id;
        let out_y = ctrl
            .schematic
            .nodes
            .iter()
            .find(|n| matches!(&n.kind, SchematicNodeKind::OutputPort { name, .. } if name == "y"))
            .expect("starter output y")
            .id;

        // Place a single NAND gate and wire `a` -> both NAND inputs, NAND.y -> `y`
        let nand = ctrl.place_component(
            SchematicNodeKind::Primitive(CellKind::Nand),
            "U1",
            Vec2::new(224.0, 128.0),
        );
        assert!(ctrl
            .connect_pins(PinId { node: in_a, index: 0 }, PinId { node: nand, index: 0 })
            .is_some());
        assert!(ctrl
            .connect_pins(PinId { node: in_a, index: 0 }, PinId { node: nand, index: 1 })
            .is_some());
        assert!(ctrl
            .connect_pins(PinId { node: nand, index: 2 }, PinId { node: out_y, index: 0 })
            .is_some());

        // Live Schematic -> Verilog mirror must be generated (dataflow `assign ... = ~(... & ...)`)
        assert!(ctrl.live_verilog_mirror.contains("module "));
        assert!(ctrl.live_verilog_mirror.contains("~("));

        let report = ctrl.verify_current_level();
        assert!(report.passed, "NOT gate verification failed: {:?}", report.results);
        assert!(report.earned_medals.contains(&Medal::Cleared));
        assert!(report.earned_medals.contains(&Medal::EfficiencyStar));
        assert!(report.earned_medals.contains(&Medal::ArchitectCrown));

        // Progress persisted atomically on disk
        let reloaded = ctrl.progress_store.load().expect("reload save");
        assert!(reloaded.progress.completions[&LevelId::new("1.02")].cleared);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn verilog_module_synthesis_and_live_schematic_mirror() {
        let (mut ctrl, dir) = temp_controller("verilog_synth");
        ctrl.select_level(LevelId::new("3.02"));
        ctrl.active_tab = EditorTab::Verilog;
        ctrl.verilog_source = r#"
module xor_demo(
    input  wire a,
    input  wire b,
    output wire y
);
    assign y = a ^ b;
endmodule
"#
        .into();

        ctrl.compile_code();
        assert!(ctrl.diagnostics.iter().all(|d| !d.is_error()));
        assert!(ctrl.netlist.is_some());
        assert!(ctrl.netlist_hash.is_some());
        assert!(ctrl.cell_metrics.gate_count >= 1);
        assert!(ctrl.live_verilog_mirror.contains("module "));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tiny_c_fibonacci_compiles_to_bl16_asm_and_executes_on_cpu() {
        let (mut ctrl, dir) = temp_controller("tiny_c_fib");
        ctrl.active_tab = EditorTab::TinyC;
        ctrl.tiny_c_source = tiny_c_examples::FIBONACCI.to_string();

        ctrl.compile_code();
        assert!(
            ctrl.diagnostics.iter().all(|d| !d.is_error()),
            "Tiny-C errors: {:?}",
            ctrl.diagnostics
        );
        let compiled = ctrl.compiled_tiny_c.as_ref().expect("compiled Tiny-C");
        assert!(!compiled.ir_listing.is_empty());
        assert!(!compiled.asm_listing.is_empty());
        assert!(!compiled.program.words.is_empty());

        ctrl.run_cycles(2_000);
        let cpu = ctrl.bl16_cpu.as_ref().expect("BL-16 CPU active");
        assert!(cpu.halted, "Fibonacci program should halt cleanly");
        assert_eq!(cpu.reg(1), 13, "fib(7) must equal 13 in R1");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bitpio_uart_tx_firmware_executes_and_decodes_wire_frame() {
        let (mut ctrl, dir) = temp_controller("bitpio_uart");
        ctrl.active_tab = EditorTab::BitPioAsm;
        ctrl.active_protocol_hint = ProtocolKind::Uart;
        ctrl.pio_tx_bytes = vec![0x41, 0x42]; // "AB"
        ctrl.pio_source = bitpio_firmware::UART_TX.to_string();

        ctrl.compile_code();
        assert!(
            ctrl.diagnostics.iter().all(|d| !d.is_error()),
            "BitPIO errors: {:?}",
            ctrl.diagnostics
        );
        assert!(ctrl.bitpio_machine.is_some());

        ctrl.run_cycles(300);
        let decoded_bytes: Vec<u8> = ctrl
            .protocol_frames
            .iter()
            .filter(|f| !f.is_error)
            .flat_map(|f| f.payload_bytes.iter().copied())
            .collect();
        assert_eq!(
            decoded_bytes,
            vec![0x41, 0x42],
            "Decoded UART wire bytes must match TX FIFO payload; frames={:?}",
            ctrl.protocol_frames
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_tiny_tapeout_and_vcd_write_real_files() {
        let (mut ctrl, dir) = temp_controller("tapeout_export");
        ctrl.select_level(LevelId::new("6.01"));

        let tt_dir = ctrl
            .export_tiny_tapeout(Some(&dir))
            .expect("Tiny Tapeout export must succeed");
        assert!(tt_dir.join("tt_um_bitlevel_asic.v").exists());
        assert!(tt_dir.join("test.py").exists());
        assert!(tt_dir.join("info.yaml").exists());

        let vcd_path = ctrl.export_vcd(Some(&dir)).expect("VCD export must succeed");
        assert!(vcd_path.exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
