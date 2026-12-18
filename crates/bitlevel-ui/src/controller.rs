//! Core application controller connecting all 5 BitLevel backend crates (`bitlevel-core`,
//! `bitlevel-sim`, `bitlevel-hdl`, `bitlevel-asm`, `bitlevel-curriculum`) to the GPUI view layer.

use bitlevel_asm::{
    assemble_bitpio_detailed, assemble_bl16_with_isa, bitpio_firmware, compile_tiny_c_with_isa,
    BitPioAssembly, CompiledTinyC,
};
use bitlevel_core::{
    AssembledProgram, CellKind, CellMetrics, ComponentId, ComponentRef, CustomComponentDef,
    CustomIsaTable, DeviceKind, Diagnostic, EditorLanguage, LevelId, LevelMode, LevelTrack, LogicBit, LogicVec, NetId,
    Netlist, NetlistHash, NodeId, PinId, PinLayout, PlayMode, PortDir, ProtocolFrame,
    ProtocolKind, SchematicGraph, SchematicNodeKind, SourceKind, TestResult, TierId, Vec2,
    VerificationReport, Viewport, WaveformTrace, WireId, TINY_TAPEOUT_CELL_BUDGET,
};
use crate::project_file::{self, ProjectCode, ProjectFile, ProjectOrigin};
use crate::verilog_layout::{netlist_to_schematic_with_spans, LayoutOptions, SynthLayout};
use bitlevel_curriculum::{
    available_components_for_level, compute_campaign_summary, default_campaign_levels,
    fast_track::all_sandbox_presets, is_level_unlocked, level_by_id, mission_for,
    record_level_completion, reference_component_by_id, reference_library_components,
    reference_library_entries, CampaignSummary, LevelSpec, MissionBrief, ProgressStore,
    ReferenceIcEntry, Rv32CheckKind, SandboxPreset, SaveBundle, VerificationSpec,
};
use bitlevel_hdl::{
    emit_verilog_from_schematic, evaluate_mutants, export_tiny_tapeout_bundle, synthesize_verilog,
    synthesize_verilog_with_options, MutationConfig, SynthOptions, TinyTapeoutConfig,
};
use bitlevel_sim::{
    check_cpu_with_budgets, compile_schematic, decode_i2c, decode_mystery, decode_pwm, decode_spi,
    decode_uart, rv32_kit::{doom_cartridge, test_kit}, sample_bit_stream, verify_bl16_program,
    verify_pio_protocol, verify_sequential, verify_truth_table, BitPioBlock, BitPioMachine,
    Bl16Cpu, Bl16Expectation, CanConfig, ComponentLibrary, CpuMode, CpuStopReason, DoomMachine,
    I2cConfig, MedalThresholds, MysteryConfig, PinMapping, PioProtocolDecoder, PioProtocolSpec,
    PioSmConfig, PwmConfig, ShiftDir, SimConfig, SimEngine, SpiConfig, TurboSim, UartConfig,
    Ws2812bConfig,
};
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::hash::{Hash as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

#[path = "controller_board.rs"]
mod board;
pub use board::{device_register, min_node_size, node_has_settings, note_kind};

/// Idle debounce duration before live Verilog synthesis + layout runs while typing.
const VERILOG_DEBOUNCE: Duration = Duration::from_millis(250);

/// Top-level application screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppScreen {
    TechTree,
    Workbench,
    Sandbox,
}

/// Which of the three bench positions the player is working in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BenchMode {
    /// Drag parts and wire them on the board.
    #[default]
    Build,
    /// Write Verilog and watch it become hardware on the board.
    VerilogHw,
    /// Assembly, BitPIO and Tiny-C firmware editing.
    Firmware,
}

/// Active primary editor tab inside the Workbench / Sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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

/// Live state for tangible on-board hardware output peripherals (7-Segment LED, 16×16 RGB
/// Pixel Screen, Phosphor Serial CRT Terminal, and interactive Truth Table selection).
#[derive(Debug, Clone)]
pub struct HardwareDisplayState {
    /// Live numeric value (`0..=255`) driving the on-board 7-Segment LED display when an
    /// arithmetic / counter / multi-bit output bus is active.
    pub seven_seg_value: Option<u8>,
    /// 16×16 live RGB pixel framebuffer (`0xRRGGBB` per pixel) driven by BL-16 MMIO
    /// (`0xFF10..=0xFF8F`, `0xFF04` plot command) or Tier 6 SPI OLED streams.
    pub pixel_fb: [u32; 256],
    /// `true` once any non-zero pixel has been written to `pixel_fb` during the active session.
    pub pixel_fb_dirty: bool,
    /// Live ASCII stream for the miniature Phosphor Serial CRT Terminal (UART TX/RX decoded
    /// frames + BL-16 MMIO stdout `0xFF00`).
    pub serial_crt: String,
    /// Currently previewed/selected column index in the bottom interactive LED Truth Table strip.
    pub truth_table_preview_row: Option<usize>,
}

impl Default for HardwareDisplayState {
    fn default() -> Self {
        Self {
            seven_seg_value: None,
            pixel_fb: [0x111316; 256],
            pixel_fb_dirty: false,
            serial_crt: String::new(),
            truth_table_preview_row: None,
        }
    }
}

impl HardwareDisplayState {
    /// Reset transient peripheral outputs while preserving static defaults.
    pub fn clear(&mut self) {
        self.seven_seg_value = None;
        self.pixel_fb.fill(0x111316);
        self.pixel_fb_dirty = false;
        self.serial_crt.clear();
        self.truth_table_preview_row = None;
    }
}

/// Evaluated single column for the bottom interactive Live Visual Truth Table strip.
/// Saved parent board state while editing a user component definition on the canvas.
#[derive(Debug, Clone)]
pub(super) struct EditDefinitionSession {
    pub comp_ref: ComponentRef,
    pub parent_schematic: SchematicGraph,
    pub parent_layer: SchematicGraph,
    pub parent_undo_stack: Vec<SchematicGraph>,
    pub parent_redo_stack: Vec<SchematicGraph>,
    pub parent_bench_mode: BenchMode,
    pub parent_active_tab: EditorTab,
    pub parent_selected: Vec<NodeId>,
    pub parent_selected_node: Option<NodeId>,
    pub parent_viewport: Viewport,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TruthTableRowEval {
    pub index: usize,
    pub label: String,
    pub inputs: Vec<(String, LogicVec)>,
    pub expected: Vec<(String, LogicVec)>,
    pub actual: Vec<(String, Option<LogicVec>)>,
    pub matched: bool,
}

const DOOM_PRESET_ID: &str = "sandbox_doom";
/// The worked RV32IM CPU that `--solved` loads on the Run Doom sandbox.
const REFERENCE_RV32_CPU: &str = include_str!("../../../assets/doom/reference_cpu.v");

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
    /// The node last clicked (anchors the properties card); always also in `selected`.
    pub selected_node: Option<NodeId>,
    /// Every selected node on the board (click, Shift-click, box select).
    pub selected: BTreeSet<NodeId>,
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
    /// Tangible on-board hardware peripheral state (7-seg, 16×16 RGB framebuffer, CRT, truth table).
    pub hardware_displays: HardwareDisplayState,
    /// Monotonic phase counter for subtle animated signal-flow pulses on active HIGH wires.
    pub pulse_tick: u64,

    // Phase 6 · Flight Bench contract state
    /// Active bench position (`Build` until the Verilog worktree wires the selector).
    pub bench_mode: BenchMode,
    /// Authored mission for the active level or sandbox, if one exists (`mission_for`).
    pub active_mission: Option<MissionBrief>,
    /// Hardware synthesized from the Verilog buffer in `BenchMode::VerilogHw`.
    pub synth_layout: Option<SynthLayout>,
    /// Last synthesis failure message (the last good layout stays on the board).
    pub synth_error: Option<String>,
    /// Bumped on every input change; cache key for the mission bar checks.
    pub input_generation: u64,
    /// Timestamp of the last uncompiled edit in `BenchMode::VerilogHw` (debounced ~250ms).
    pub verilog_dirty_at: Option<Instant>,
    /// Elapsed wall time (ms) of the last successful Verilog synthesis + layout.
    pub last_synth_ms: u32,
    /// Active 1-based Verilog source line for bidirectional source-line <-> gate highlighting.
    pub highlighted_verilog_line: Option<usize>,
    /// Synthesized schematic nodes produced by `highlighted_verilog_line`.
    pub highlighted_synth_nodes: Vec<NodeId>,

    /// Text each Terminal node has printed (last 4 KB), cleared on reset.
    pub terminal_text: BTreeMap<NodeId, String>,
    /// The running machine's CPU output ports by name (`system_board`); lamps show these.
    pub machine_outputs: BTreeMap<String, LogicVec>,
    /// Node and key a selected Keyboard node is holding down (released on key up or blur).
    held_keyboard: Option<(NodeId, String)>,
    /// Setting being edited (node, field): its keystrokes share one undo step.
    setting_edit: Option<(NodeId, &'static str)>,
    /// Incremented on undo/redo/project-import so open overlays refresh stale fields.
    pub undo_epoch: u64,
    /// Incremented whenever the visible board graph changes (geometry, wires, labels, files).
    pub board_revision: u64,
    /// Pre-built component library (reference + user components), refreshed on mutation only.
    cached_component_lib: std::sync::Arc<ComponentLibrary>,
    /// Hash of `verilog_source`, refreshed only when `verilog_source` changes.
    cached_verilog_hash: u64,
    /// Active component definition edit session (isolates the subcircuit on the canvas).
    editing_definition: Option<EditDefinitionSession>,
    /// Copied group of nodes and internal wires for Cmd+C / Cmd+V.
    group_clipboard: Option<board::GroupClipboard>,
    /// Files loaded into Cartridge / RAM nodes, by [`Self::device_file_key`]. Remembered on
    /// this machine only; never saved in projects or share codes.
    pub device_files: BTreeMap<String, PathBuf>,

    /// The player's parts on a synthesized board (spec 8d): Editor, Notes, devices and their
    /// links to the circuit's ports. Edited instead of `schematic` while [`Self::is_layered`].
    pub layer: SchematicGraph,
    /// Keys bound to the synthesized circuit's 1-bit inputs, by port name.
    pub port_keys: BTreeMap<String, String>,
    /// What a layered board shows: the circuit beside the Editor plus the layer
    /// ([`crate::board_layer::merge`]); rebuilt after every edit and synthesis.
    board_cache: SchematicGraph,
    board_cache_circuit_nodes: usize,
    board_cache_circuit_wires: usize,
    board_cache_circuit_offset: Vec2,
    board_cache_circuit_valid: bool,

    /// Title of the project file this bench was opened from or last saved as.
    pub project_title: Option<String>,
    /// Board + code fingerprint at the last load/save; differs once the player edits.
    project_baseline: String,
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
        let presets = all_sandbox_presets();

        // Canvas-first startup: launch straight into the first uncompleted core level (defaults to 1.01).
        let startup_level_id = catalog
            .iter()
            .find(|lvl| {
                lvl.track == LevelTrack::CoreSpine
                    && is_level_unlocked(&save_bundle.progress, &lvl.id)
                    && !save_bundle
                        .progress
                        .completions
                        .get(&lvl.id)
                        .is_some_and(|c| c.cleared)
            })
            .map(|lvl| lvl.id.clone())
            .unwrap_or_else(|| LevelId::new("1.01"));
        let startup_level = catalog.iter().find(|l| l.id == startup_level_id);
        let startup_tab = startup_level
            .map(default_tab_for_level)
            .unwrap_or(EditorTab::Schematic);
        let startup_bench_mode = startup_level
            .map(default_bench_mode_for_level)
            .unwrap_or(BenchMode::Build);

        let mut controller = Self {
            catalog,
            reference_library,
            sandbox_presets: presets,
            progress_store,
            save_bundle,
            screen: AppScreen::Workbench,
            active_level_id: startup_level_id,
            active_sandbox_idx: None,
            active_tab: startup_tab,
            schematic: SchematicGraph::new("first_spark"),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            selected_node: None,
            selected: BTreeSet::new(),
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
            hardware_displays: HardwareDisplayState::default(),
            pulse_tick: 0,
            bench_mode: startup_bench_mode,
            active_mission: None,
            synth_layout: None,
            synth_error: None,
            input_generation: 0,
            verilog_dirty_at: None,
            last_synth_ms: 0,
            highlighted_verilog_line: None,
            highlighted_synth_nodes: Vec::new(),
            terminal_text: BTreeMap::new(),
            machine_outputs: BTreeMap::new(),
            held_keyboard: None,
            setting_edit: None,
            undo_epoch: 0,
            board_revision: 0,
            cached_component_lib: Default::default(),
            cached_verilog_hash: 0,
            editing_definition: None,
            group_clipboard: None,
            device_files: BTreeMap::new(),
            layer: crate::board_layer::empty_layer("layer"),
            port_keys: BTreeMap::new(),
            board_cache: SchematicGraph::default(),
            board_cache_circuit_nodes: 0,
            board_cache_circuit_wires: 0,
            board_cache_circuit_offset: Vec2::default(),
            board_cache_circuit_valid: false,
            project_title: None,
            project_baseline: String::new(),
        };

        controller.refresh_component_library();
        controller.active_mission = mission_for(&controller.active_level_id);
        controller.load_starter_for_level();
        controller.refresh_verilog_hash();
        controller.sync_and_simulate();
        controller.mark_project_clean();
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

    /// Pre-built [`ComponentLibrary`] containing all Reference Library ICs plus every
    /// immutable version of the player's custom Component Factory ICs (zero per-frame clones).
    pub fn component_library(&self) -> &ComponentLibrary {
        &self.cached_component_lib
    }

    /// Shared handle to the library (O(1); e.g., for background simulation threads).
    pub fn build_component_library(&self) -> std::sync::Arc<ComponentLibrary> {
        std::sync::Arc::clone(&self.cached_component_lib)
    }

    /// Rebuild `cached_component_lib` after `save_bundle.user_components` changes.
    pub fn refresh_component_library(&mut self) {
        static REF_BASE: OnceLock<ComponentLibrary> = OnceLock::new();
        let base = REF_BASE.get_or_init(|| {
            let mut lib = ComponentLibrary::new();
            for comp in reference_library_components() {
                lib.register(comp);
            }
            lib
        });
        let mut lib = base.clone();
        for versions in self.save_bundle.user_components.versions.values() {
            for comp in versions {
                lib.register(comp.clone());
            }
        }
        self.cached_component_lib = std::sync::Arc::new(lib);
    }

    /// O(1) hash of `verilog_source` (recomputed only when the Verilog buffer changes).
    pub fn verilog_source_hash(&self) -> u64 {
        self.cached_verilog_hash
    }

    fn refresh_verilog_hash(&mut self) {
        let mut hasher = DefaultHasher::new();
        self.verilog_source.hash(&mut hasher);
        self.cached_verilog_hash = hasher.finish();
    }

    /// Navigate to a campaign level, loading its starter schematic/code and resetting sim state.
    pub fn select_level(&mut self, id: LevelId) {
        self.editing_definition = None;
        self.active_level_id = id;
        self.active_sandbox_idx = None;
        self.screen = AppScreen::Workbench;
        self.revealed_hints = 0;
        self.last_verification = None;
        self.scrub_cycle = None;
        self.sim_running = false;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.clear_selection();
        self.terminal_text.clear();
        self.machine_outputs.clear();
        self.wiring_from_pin = None;
        self.hardware_displays.clear();
        self.bench_mode = BenchMode::Build;
        self.synth_layout = None;
        self.synth_error = None;
        self.verilog_dirty_at = None;
        self.highlighted_verilog_line = None;
        self.highlighted_synth_nodes.clear();
        self.layer = crate::board_layer::empty_layer(&self.active_level_id.0);
        self.port_keys.clear();
        self.invalidate_board_cache();
        self.active_mission = mission_for(&self.active_level_id);

        if let Some(level) = self.active_level().cloned() {
            self.active_tab = default_tab_for_level(&level);
            self.bench_mode = default_bench_mode_for_level(&level);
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
        self.project_title = None;
        self.mark_project_clean();
    }

    /// Open one of the three built-in open-ended Sandbox presets (`0` Logic, `1` BL-16, `2` ASIC).
    pub fn select_sandbox(&mut self, preset_idx: usize) {
        self.editing_definition = None;
        let idx = preset_idx.min(self.sandbox_presets.len().saturating_sub(1));
        self.active_sandbox_idx = Some(idx);
        self.screen = AppScreen::Sandbox;
        self.revealed_hints = 0;
        self.last_verification = None;
        self.scrub_cycle = None;
        self.sim_running = false;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.clear_selection();
        self.terminal_text.clear();
        self.machine_outputs.clear();
        self.wiring_from_pin = None;
        self.hardware_displays.clear();
        self.bench_mode = BenchMode::Build;
        self.synth_layout = None;
        self.synth_error = None;
        self.verilog_dirty_at = None;
        self.highlighted_verilog_line = None;
        self.highlighted_synth_nodes.clear();
        self.active_mission = self
            .sandbox_presets
            .get(idx)
            .and_then(|p| mission_for(&LevelId::new(p.id.as_str())));

        if let Some(preset) = self.sandbox_presets.get(idx).cloned() {
            self.active_tab = default_tab_for_mode(preset.mode);
            self.bench_mode = default_bench_mode_for_mode(preset.mode);
            let starter = preset
                .starters
                .starter_schematic
                .unwrap_or_else(|| SchematicGraph::new(&preset.id));
            self.port_keys.clear();
            self.invalidate_board_cache();
            // Run Doom: `layer` holds the peripheral machine (`BUS1`, `SCR1`, ...) and `schematic`
            // holds the CPU bus ports positioned cleanly to the right of `BUS1` for Build mode.
            if preset.id == DOOM_PRESET_ID {
                self.layer = starter;
                self.schematic = doom_cpu_starter_schematic(
                    &preset.id,
                    &preset.ports,
                    &self.build_component_library(),
                );
            } else {
                self.layer = crate::board_layer::empty_layer(&preset.id);
                self.schematic = starter;
            }
            self.verilog_source = preset.starters.starter_verilog.unwrap_or_default();
            self.refresh_verilog_hash();
            self.asm_source = preset.starters.starter_asm.unwrap_or_default();
            self.pio_source = preset
                .starters
                .starter_pio
                .unwrap_or_else(|| bitpio_firmware::UART_TX.to_string());
            self.tiny_c_source = preset.starters.starter_tiny_c.unwrap_or_default();
            self.init_input_port_states_from_schematic();
        }

        self.sync_and_simulate();
        self.project_title = None;
        self.mark_project_clean();
    }

    // -----------------------------------------------------------------------
    // Project files & share codes
    // -----------------------------------------------------------------------

    /// Snapshot the bench as a shareable project: board, every code buffer, inputs, bench mode,
    /// and the player-packaged ICs the board uses (reference ICs ship with every copy).
    pub fn export_project(&self, title: &str) -> ProjectFile {
        let preset = self
            .active_sandbox_idx
            .and_then(|i| self.sandbox_presets.get(i))
            .filter(|_| self.screen == AppScreen::Sandbox);
        let origin = match preset {
            Some(p) => ProjectOrigin::Sandbox(p.id.clone()),
            None => ProjectOrigin::Level(self.active_level_id.0.clone()),
        };
        let (src_board, src_layer, export_bench_mode, export_tab) =
            if let Some(session) = &self.editing_definition {
                (
                    &session.parent_schematic,
                    &session.parent_layer,
                    session.parent_bench_mode,
                    session.parent_active_tab,
                )
            } else {
                (&self.schematic, &self.layer, self.bench_mode, self.active_tab)
            };
        let mut board = src_board.clone();
        board.viewport = self.viewport;
        let mut custom_ics = self.user_ics_used_by(&board);
        let layer_ics = self.user_ics_used_by(src_layer);
        for def in layer_ics {
            if !custom_ics
                .iter()
                .any(|d| d.component_ref == def.component_ref)
            {
                custom_ics.push(def);
            }
        }
        ProjectFile {
            format: project_file::FORMAT.into(),
            version: project_file::VERSION,
            title: title.trim().to_string(),
            description: None,
            origin,
            bench_mode: export_bench_mode,
            editor_tab: export_tab,
            custom_ics,
            board,
            code: ProjectCode {
                verilog: self.verilog_source.clone(),
                bl16_asm: self.asm_source.clone(),
                bitpio_asm: self.pio_source.clone(),
                tiny_c: self.tiny_c_source.clone(),
            },
            inputs: self.input_port_states.clone(),
            // Layered boards (e.g. Doom sandbox) persist an explicit empty layer so an emptied
            // board does not reload the preset layer on reopen.
            layer: (self.is_layered() || self.is_doom_sandbox() || !src_layer.nodes.is_empty())
                .then(|| src_layer.clone()),
            port_keys: self.port_keys.clone(),
        }
    }

    /// Open a validated project on the sandbox bench (replacing the board without asking:
    /// the caller confirms first when [`Self::has_unsaved_changes`]).
    pub fn import_project(&mut self, project: ProjectFile) {
        self.editing_definition = None;
        let preset_idx = self.sandbox_index_for(&project.origin);
        self.select_sandbox(preset_idx);

        self.schematic = self.adopt_custom_ics(project.custom_ics, project.board);
        self.viewport = self.schematic.viewport;
        self.verilog_source = project.code.verilog;
        self.refresh_verilog_hash();
        self.asm_source = project.code.bl16_asm;
        self.pio_source = project.code.bitpio_asm;
        self.tiny_c_source = project.code.tiny_c;
        self.input_port_states = project.inputs;
        self.init_input_port_states_from_schematic();
        if let Some(layer) = project.layer {
            self.layer = layer;
        }
        self.port_keys = project.port_keys;
        self.invalidate_board_cache();
        self.undo_epoch = self.undo_epoch.wrapping_add(1);

        self.set_bench_mode(project.bench_mode);
        if project.bench_mode == BenchMode::Firmware
            && matches!(
                project.editor_tab,
                EditorTab::Bl16Asm | EditorTab::BitPioAsm | EditorTab::TinyC
            )
        {
            self.active_tab = project.editor_tab;
            self.sync_and_simulate();
        }
        self.project_title = Some(project.title);
        self.mark_project_clean();
    }

    /// Whether the board or any code buffer changed since the last load or save.
    pub fn has_unsaved_changes(&self) -> bool {
        self.project_fingerprint() != self.project_baseline
    }

    /// Record the current board + code as saved.
    pub fn mark_project_clean(&mut self) {
        self.project_baseline = self.project_fingerprint();
    }

    fn project_fingerprint(&self) -> String {
        serde_json::to_string(&(
            &self.schematic,
            (&self.layer, &self.port_keys),
            &self.verilog_source,
            &self.asm_source,
            &self.pio_source,
            &self.tiny_c_source,
        ))
        .unwrap_or_default()
    }

    /// Sandbox preset a project opens on: its own preset, or the one matching its mission's mode.
    pub fn sandbox_index_for(&self, origin: &ProjectOrigin) -> usize {
        let preset_id = match origin {
            ProjectOrigin::Sandbox(id) => id.as_str(),
            ProjectOrigin::Level(id) => match self.level(&LevelId::new(id.as_str())).map(|l| l.mode)
            {
                Some(LevelMode::Assembly | LevelMode::TinyC) => "sandbox_bl16",
                Some(LevelMode::AsicProtocol) => "sandbox_asic_protocol",
                Some(LevelMode::Verilog) => "sandbox_verilog_studio",
                _ => "sandbox_logic",
            },
        };
        self.sandbox_presets
            .iter()
            .position(|p| p.id == preset_id)
            .unwrap_or(0)
    }

    /// Player-packaged ICs `graph` uses, including ICs nested inside them.
    fn user_ics_used_by(&self, graph: &SchematicGraph) -> Vec<CustomComponentDef> {
        let mut seen = BTreeSet::new();
        let mut pending: Vec<ComponentRef> = project_file::ic_refs_in(graph).collect();
        let mut out = Vec::new();
        while let Some(comp_ref) = pending.pop() {
            if !seen.insert(comp_ref.clone()) {
                continue;
            }
            if let Some(def) = self.save_bundle.user_components.get(&comp_ref) {
                pending.extend(project_file::ic_refs_in_def(def));
                out.push(def.clone());
            }
        }
        out
    }

    /// Add a project's ICs to the player's library. An IC whose `id@vN` already exists with
    /// different hardware is published as a new version and the board is pointed at it.
    // ponytail: only the board is remapped; a clashing IC nested inside another IC keeps the
    // local version. Remap nested netlists too if shared IC hierarchies become common.
    fn adopt_custom_ics(
        &mut self,
        defs: Vec<CustomComponentDef>,
        mut board: SchematicGraph,
    ) -> SchematicGraph {
        if defs.is_empty() {
            return board;
        }
        let library = self.build_component_library();
        let mut remap = BTreeMap::new();
        for def in defs {
            let shared_ref = def.component_ref.clone();
            let id = shared_ref.id.0.clone();
            match library.get(&shared_ref) {
                Some(local) if local.netlist == def.netlist => {}
                Some(_) => {
                    let local_ref = self.save_bundle.user_components.publish_version(def);
                    remap.insert(shared_ref, local_ref);
                }
                None => {
                    let versions = self
                        .save_bundle
                        .user_components
                        .versions
                        .entry(id.clone())
                        .or_default();
                    versions.push(def);
                    versions.sort_by_key(|d| d.component_ref.version);
                }
            }
            self.save_bundle.progress.unlocked_components.insert(id);
        }
        for node in &mut board.nodes {
            if let SchematicNodeKind::CustomComponent(comp_ref) = &mut node.kind
                && let Some(local) = remap.get(comp_ref)
            {
                *comp_ref = local.clone();
            }
        }
        let _ = self.progress_store.save_atomic(&self.save_bundle);
        self.refresh_component_library();
        board
    }

    /// True on the **Run Doom** sandbox: the CPU circuit wired to the Doom machine's devices.
    pub fn is_doom_sandbox(&self) -> bool {
        self.screen == AppScreen::Sandbox
            && self
                .active_sandbox_idx
                .and_then(|i| self.sandbox_presets.get(i))
                .is_some_and(|p| p.id == DOOM_PRESET_ID)
    }

    /// Open the dedicated **Verilog Studio** sandbox directly in `BenchMode::VerilogHw`.
    pub fn select_verilog_studio(&mut self) {
        if let Some(idx) = self
            .sandbox_presets
            .iter()
            .position(|p| p.id == "sandbox_verilog_studio")
        {
            self.select_sandbox(idx);
        }
    }

    /// Reveal the next progressive hint tier (clamped to `0..=4`).
    pub fn reveal_next_hint(&mut self) {
        if self.revealed_hints < 4 {
            self.revealed_hints += 1;
        }
    }

    /// Should the board offer the ghost blueprint? True once the "ghost blueprint" hint tier is
    /// revealed on the active level, while building on the board, until the level's test passes.
    pub fn ghost_blueprint_active(&self) -> bool {
        let Some(spec) = self.active_level() else {
            return false;
        };
        let revealed = spec
            .hints
            .iter()
            .take(self.revealed_hints)
            .any(|h| h.tier == bitlevel_core::HintTier::GhostBlueprint);
        let passed = self
            .last_verification
            .as_ref()
            .is_some_and(|r| r.passed && r.level_id == self.active_level_id);
        revealed
            && !passed
            && self.screen != AppScreen::Sandbox
            && self.bench_mode == BenchMode::Build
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
            EditorTab::Verilog => {
                if self.verilog_source != content {
                    self.verilog_source = content;
                    self.refresh_verilog_hash();
                    if self.bench_mode == BenchMode::VerilogHw {
                        self.mark_verilog_dirty();
                    }
                }
            }
            EditorTab::Bl16Asm => self.asm_source = content,
            EditorTab::BitPioAsm => self.pio_source = content,
            EditorTab::TinyC => self.tiny_c_source = content,
            EditorTab::Schematic | EditorTab::TinyCIr => {}
        }
    }

    /// Flag the Verilog buffer as edited so `poll_debounced_compile()` synthesizes it after ~250ms.
    pub fn mark_verilog_dirty(&mut self) {
        self.verilog_dirty_at = Some(Instant::now());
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
        self.refresh_verilog_hash();
        self.asm_source = spec.starters.starter_asm.unwrap_or_default();
        self.pio_source = spec.starters.starter_pio.unwrap_or_default();
        self.tiny_c_source = spec.starters.starter_tiny_c.unwrap_or_default();

        self.init_input_port_states_from_schematic();
    }

    /// Populate the active workspace with the level's worked reference skeleton/solution (when available).
    pub fn load_reference_solution(&mut self) {
        if self.is_doom_sandbox() {
            self.verilog_source = REFERENCE_RV32_CPU.into();
            self.refresh_verilog_hash();
            self.active_tab = EditorTab::Verilog;
            self.sync_and_simulate();
            return;
        }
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
                        self.refresh_verilog_hash();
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
            self.refresh_verilog_hash();
        }
        self.revealed_hints = 4;
        self.sync_and_simulate();
    }

    // -----------------------------------------------------------------------
    // Interactive Schematic Editing
    // -----------------------------------------------------------------------

    fn push_undo(&mut self) {
        self.setting_edit = None;
        let snapshot = self.edit_graph().clone();
        self.undo_stack.push(snapshot);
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
        let id = self.edit_graph_mut().add_node(label, kind, snapped, size, pins);
        self.selected_node = Some(id);
        if !self.is_layered() {
            self.init_input_port_states_from_schematic();
        }
        self.after_edit();
        id
    }

    /// Move an existing node to a new snapped world coordinate (pushes one undo step).
    pub fn move_node(&mut self, id: NodeId, pos: Vec2) {
        let snapped = pos.snap(16.0);
        if self
            .edit_graph()
            .nodes
            .iter()
            .any(|n| n.id == id && n.position != snapped)
        {
            self.push_undo();
            if let Some(node_mut) = self.edit_graph_mut().nodes.iter_mut().find(|n| n.id == id) {
                node_mut.position = snapped;
            }
            self.rebuild_board();
        }
    }

    /// Capture a single undo snapshot at the start of an interactive drag gesture so dragging
    /// across many grid cells collapses cleanly into one `Cmd+Z` undo entry.
    pub fn begin_drag_snapshot(&mut self) {
        self.push_undo();
    }

    /// Update a node's snapped position live during a drag without pushing extra undo frames.
    pub fn move_node_live(&mut self, id: NodeId, pos: Vec2) {
        self.move_nodes_live([(id, pos)]);
    }

    /// Move several nodes, rebuilding the board once (not once per node) if anything moved.
    pub fn move_nodes_live(&mut self, moves: impl IntoIterator<Item = (NodeId, Vec2)>) {
        let targets: BTreeMap<NodeId, Vec2> =
            moves.into_iter().map(|(id, p)| (id, p.snap(16.0))).collect();
        let mut moved = false;
        for node in &mut self.edit_graph_mut().nodes {
            if let Some(&p) = targets.get(&node.id)
                && node.position != p
            {
                node.position = p;
                moved = true;
            }
        }
        if moved {
            self.rebuild_board();
        }
    }

    /// Place a component at an exact world coordinate (ideal for Dock-to-Canvas drag-and-drop),
    /// generating a unique readable silkscreen tag automatically.
    pub fn place_component_at(&mut self, kind: SchematicNodeKind, world_pos: Vec2) -> NodeId {
        if let SchematicNodeKind::CustomComponent(ref comp_ref) = kind
            && self.would_component_create_cycle(comp_ref)
        {
            return NodeId(0);
        }
        let prefix = crate::gate_shapes::node_label_prefix(&kind);
        let label = next_unique_node_label(self.edit_graph(), prefix);
        let kind = match kind {
            SchematicNodeKind::InputPort { width, key, .. } => SchematicNodeKind::InputPort {
                name: label.clone(),
                width,
                key,
            },
            SchematicNodeKind::OutputPort { width, .. } => SchematicNodeKind::OutputPort {
                name: label.clone(),
                width,
            },
            SchematicNodeKind::InOutPort { width, pullup, .. } => SchematicNodeKind::InOutPort {
                name: label.clone(),
                width,
                pullup,
            },
            SchematicNodeKind::Probe { .. } => SchematicNodeKind::Probe {
                label: label.clone(),
            },
            other => other,
        };
        let id = self.place_component(kind, label, world_pos);
        if self.edit_graph().node(id).and_then(|n| bus_adapter_is_split(&n.kind)).is_some() {
            self.resize_bus_adapter(id, self.default_bus_width());
            self.after_edit();
        }
        id
    }

    /// Re-pin a splitter / joiner to `bits` bit pins. Bit pins keep their index and position, so
    /// existing bit wires stay attached; callers make sure no wire sits on the bus pin or on a
    /// bit that would disappear.
    fn resize_bus_adapter(&mut self, id: NodeId, bits: usize) {
        let Some(node) = self.edit_graph_mut().nodes.iter_mut().find(|n| n.id == id) else {
            return;
        };
        let Some(split) = bus_adapter_is_split(&node.kind) else {
            return;
        };
        if split {
            node.kind = splitter_kind(bits);
        }
        (node.size, node.pins) = bus_adapter_geometry(split, bits);
    }

    /// Can the bus pin `pin` of a splitter / joiner take a `bits`-wide bus by resizing the part?
    /// Only while its bus pin is free and every wired bit still exists afterwards.
    fn adapter_can_take(&self, pin: PinId, bits: usize) -> bool {
        let Some(node) = self.edit_graph().node(pin.node) else {
            return false;
        };
        let Some(split) = bus_adapter_is_split(&node.kind) else {
            return false;
        };
        let count = node.pins.len();
        if adapter_bit_of(split, count, pin.index as usize).is_some() {
            return false;
        }
        self.edit_graph()
            .wires
            .iter()
            .flat_map(|w| [w.from, w.to])
            .filter(|p| p.node == pin.node)
            .all(|p| adapter_bit_of(split, count, p.index as usize).is_some_and(|bit| bit < bits))
    }

    /// Width check for a wire between `a` and `b`: `Ok(None)` when widths match, `Ok(Some(..))`
    /// when a splitter / joiner must first resize to fit, `Err` with the hover line for `b`.
    fn wire_width_fit(&self, a: PinId, b: PinId) -> Result<Option<(NodeId, usize)>, &'static str> {
        let width = |p: PinId| {
            self.board_graph()
                .node(p.node)
                .and_then(|n| n.pins.get(p.index as usize))
                .map(|l| l.width)
        };
        let (Some(wa), Some(wb)) = (width(a), width(b)) else {
            return Ok(None);
        };
        if wa == wb {
            return Ok(None);
        }
        for (pin, bits) in [(b, wa), (a, wb)] {
            if bits > 1 && self.adapter_can_take(pin, bits) {
                return Ok(Some((pin.node, bits)));
            }
        }
        Err(needs_width_text(wb))
    }

    /// Why a wire from `from` can't end on `to` because of bus width ("Needs a 1-bit wire…"),
    /// or `None` when it fits (possibly after a splitter / joiner resizes itself).
    pub fn wire_width_problem(&self, from: PinId, to: PinId) -> Option<&'static str> {
        self.wire_width_fit(from, to).err()
    }

    /// Delete a single wire by its [`WireId`] with one undo snapshot and immediate re-simulation.
    pub fn delete_wire(&mut self, wire_id: WireId) -> bool {
        // A link to a circuit port is a tunnel in the layer.
        if let Some(tunnel) = crate::board_layer::link_tunnel(wire_id).filter(|_| self.is_layered()) {
            if !self.layer.tunnels.iter().any(|t| t.id == tunnel) {
                return false;
            }
            self.push_undo();
            self.layer.tunnels.retain(|t| t.id != tunnel);
            self.after_edit();
            return true;
        }
        let before = self.edit_graph().wires.len();
        if !self.edit_graph().wires.iter().any(|w| w.id == wire_id) {
            return false;
        }
        self.push_undo();
        self.edit_graph_mut().wires.retain(|w| w.id != wire_id);
        let removed = self.edit_graph().wires.len() < before;
        if removed {
            self.after_edit();
        }
        removed
    }

    /// Delete multiple deletable nodes (never fixed level I/O ports) and their incident wires
    /// in a single undo step. Returns the number of nodes removed.
    pub fn delete_nodes(&mut self, node_ids: &[NodeId]) -> usize {
        if node_ids.is_empty() {
            return 0;
        }
        let allow_ports = self.editing_definition.is_some();
        let removable: Vec<NodeId> = node_ids
            .iter()
            .copied()
            .filter(|id| {
                self.edit_graph().node(*id).is_some_and(|n| {
                    allow_ports
                        || !matches!(
                            n.kind,
                            SchematicNodeKind::InputPort { .. }
                                | SchematicNodeKind::OutputPort { .. }
                                | SchematicNodeKind::InOutPort { .. }
                        )
                })
            })
            .collect();
        if removable.is_empty() {
            return 0;
        }
        self.push_undo();
        let graph = self.edit_graph_mut();
        let before = graph.nodes.len();
        graph.nodes.retain(|n| !removable.contains(&n.id));
        graph
            .wires
            .retain(|w| !removable.contains(&w.from.node) && !removable.contains(&w.to.node));
        graph
            .tunnels
            .retain(|t| t.attached_pin.is_none_or(|p| !removable.contains(&p.node)));
        let after = graph.nodes.len();
        self.selected.retain(|id| !removable.contains(id));
        if self
            .selected_node
            .is_some_and(|sel| removable.contains(&sel))
        {
            self.selected_node = None;
        }
        if self
            .wiring_from_pin
            .is_some_and(|pin| removable.contains(&pin.node))
        {
            self.wiring_from_pin = None;
        }
        let removed = before.saturating_sub(after);
        if removed > 0 {
            for id in &removable {
                self.terminal_text.remove(id);
            }
            self.after_edit();
        }
        removed
    }

    // -----------------------------------------------------------------------
    // Progressive Disclosure, Dock Filtering, Signal Pulse & Hardware Displays
    // -----------------------------------------------------------------------

    /// Return ONLY the component kinds unlocked for the active level so beginners start with
    /// 1–2 focused gates (e.g. `NAND` on `1.01`/`1.02`) and expand naturally by tier.
    /// In Sandbox / Free Explore (`PlayMode::Sandbox`), returns the full interactive kit.
    pub fn unlocked_dock_kinds(&self) -> Vec<SchematicNodeKind> {
        if self.is_free_build() {
            return full_dock_kit();
        }

        let Some(spec) = self.active_level() else {
            return full_dock_kit();
        };

        let tier_num = spec.tier as u8;
        let sub_num: u32 = spec
            .id
            .0
            .split('.')
            .nth(1)
            // Warm-up ids like "1.05a" sit right after their numbered neighbour.
            .and_then(|s| s.trim_end_matches(char::is_alphabetic).parse::<u32>().ok())
            .unwrap_or(1);
        let unlocked_set = &self.save_bundle.progress.unlocked_components;

        // Every schematic puzzle always has the universal NAND gate available.
        let mut kinds = vec![SchematicNodeKind::Primitive(CellKind::Nand)];

        // Progressive Tier 1 unlocks (based on prior cleared levels or current level step).
        let has = |tag: &str, min_tier: u8, min_sub: u32| -> bool {
            unlocked_set.contains(tag) || tier_num > min_tier || (tier_num == min_tier && sub_num >= min_sub)
        };

        if has("NOT", 1, 3) {
            kinds.push(SchematicNodeKind::Primitive(CellKind::Not));
        }
        if has("AND", 1, 4) {
            kinds.push(SchematicNodeKind::Primitive(CellKind::And));
        }
        if has("OR", 1, 4) {
            kinds.push(SchematicNodeKind::Primitive(CellKind::Or));
        }
        if has("NOR", 1, 5) {
            kinds.push(SchematicNodeKind::Primitive(CellKind::Nor));
        }
        if has("XOR", 1, 5) {
            kinds.push(SchematicNodeKind::Primitive(CellKind::Xor));
        }
        if has("XNOR", 1, 5) {
            kinds.push(SchematicNodeKind::Primitive(CellKind::Xnor));
        }
        if has("MUX2", 1, 7) {
            kinds.push(SchematicNodeKind::Primitive(CellKind::Mux {
                select_bits: 1,
            }));
        }
        if has("ADD8", 1, 10) {
            kinds.push(SchematicNodeKind::CustomComponent(ComponentRef::new(
                "ADD8", 1,
            )));
        }
        if has("ALU8", 2, 1) {
            kinds.push(SchematicNodeKind::CustomComponent(ComponentRef::new(
                "ALU8", 1,
            )));
        }

        // Tier 2+: Sequential & Clock hardware
        if tier_num >= 2 {
            kinds.push(SchematicNodeKind::ClockSource { period_ticks: 2 });
            kinds.push(SchematicNodeKind::Primitive(CellKind::Dff {
                async_reset: true,
                reset_value: LogicVec::zeros(1),
            }));
        }
        if has("REG8", 2, 5) {
            kinds.push(SchematicNodeKind::CustomComponent(ComponentRef::new(
                "REG8", 1,
            )));
        }
        if tier_num >= 2 && sub_num >= 7 || tier_num >= 3 {
            kinds.push(SchematicNodeKind::Primitive(CellKind::Sram {
                depth: 16,
                width: 8,
            }));
        }

        // Constants & signal tap probes once past the initial 2-gate onboarding
        if tier_num > 1 || sub_num >= 5 {
            kinds.push(SchematicNodeKind::Primitive(CellKind::Const(
                LogicVec::ones(1),
            )));
            kinds.push(SchematicNodeKind::Primitive(CellKind::Const(
                LogicVec::zeros(1),
            )));
            kinds.push(SchematicNodeKind::Probe { label: "P".into() });
        }

        // Splitter + joiner arrive with the first mission that has a multi-bit port (1.06).
        if spec.ports.iter().any(|p| p.width > 1) || has("SPLIT", 1, 6) {
            kinds.push(splitter_kind(TRAY_BUS_BITS));
            kinds.push(joiner_kind());
        }

        kinds
    }

    /// Sandbox / free explore: every part is in the tray.
    pub fn is_free_build(&self) -> bool {
        self.screen == AppScreen::Sandbox
            || self.save_bundle.progress.play_mode == PlayMode::Sandbox
            || self.active_level().is_none()
    }

    /// Bits a freshly placed splitter / joiner starts with: the widest bus port of the mission.
    fn default_bus_width(&self) -> usize {
        self.active_level()
            .and_then(|spec| spec.ports.iter().map(|p| p.width).filter(|&w| w > 1).max())
            .unwrap_or(8)
    }

    /// Returns `true` when the Code Editor toggle should be surfaced in the minimal top bar.
    pub fn is_code_unlocked(&self) -> bool {
        if self.screen == AppScreen::Sandbox
            || self.save_bundle.progress.play_mode == PlayMode::Sandbox
        {
            return true;
        }
        self.active_level().is_some_and(|l| {
            (l.tier as u8) >= 3
                || !matches!(l.mode, LevelMode::Schematic)
                || l.allowed_modes.iter().any(|m| *m != LevelMode::Schematic)
        })
    }

    /// Returns `true` when the Waveform Oscilloscope toggle should be surfaced (Tier 2+ or Sandbox).
    pub fn is_waveform_unlocked(&self) -> bool {
        if self.screen == AppScreen::Sandbox
            || self.save_bundle.progress.play_mode == PlayMode::Sandbox
        {
            return true;
        }
        self.active_level().is_some_and(|l| (l.tier as u8) >= 2)
    }

    /// Returns `true` when the Tiny Tapeout ASIC Die toggle should be surfaced (Tier 6 or Sandbox).
    pub fn is_asic_unlocked(&self) -> bool {
        if self.screen == AppScreen::Sandbox
            || self.save_bundle.progress.play_mode == PlayMode::Sandbox
        {
            return true;
        }
        self.active_level().is_some_and(|l| (l.tier as u8) >= 6)
    }

    /// Returns `true` when the Hardware Inspector pop-out is relevant (Tier 4+ CPU/BitPIO or Sandbox).
    pub fn is_inspector_unlocked(&self) -> bool {
        if self.screen == AppScreen::Sandbox
            || self.save_bundle.progress.play_mode == PlayMode::Sandbox
        {
            return true;
        }
        self.active_level().is_some_and(|l| (l.tier as u8) >= 4)
    }

    /// Advance the animated signal-flow pulse counter by one frame step.
    pub fn advance_pulse(&mut self) {
        self.pulse_tick = self.pulse_tick.wrapping_add(1);
    }

    /// Returns `true` if any active schematic pin is currently driven HIGH or carrying a non-zero bus.
    pub fn has_active_signals(&self) -> bool {
        self.pin_to_net.keys().any(|&pin| {
            self.live_pin_value(pin).is_some_and(|v| {
                if v.width() == 1 {
                    v.get(0) == LogicBit::One
                } else {
                    !v.has_unknown() && !v.has_high_z() && v.to_u128() != Some(0)
                }
            })
        })
    }

    /// Return the active level's combinational / short sequential test vectors (if any).
    pub fn active_truth_table_vectors(&self) -> &[bitlevel_core::TestVector] {
        if self.is_doom_sandbox() {
            return &[]; // no level here; the CPU is checked by the RV32IM kit instead
        }
        let Some(spec) = self.active_level() else {
            return &[];
        };
        match &spec.verification_spec {
            VerificationSpec::TruthTable { vectors, .. } => vectors.as_slice(),
            VerificationSpec::VerilogRtl { vectors, .. }
                if vectors.iter().all(|v| v.cycle == 0) =>
            {
                vectors.as_slice()
            }
            _ => &[],
        }
    }

    /// Inject the input values from truth-table vector `row_idx` directly onto the live board so
    /// the player can see every wire and gate respond immediately for that test case.
    pub fn apply_truth_table_row(&mut self, row_idx: usize) {
        let Some(vec) = self.active_truth_table_vectors().get(row_idx).cloned() else {
            return;
        };
        for (port_name, val) in vec.inputs {
            self.input_port_states.insert(port_name, val);
        }
        self.input_generation = self.input_generation.wrapping_add(1);
        self.hardware_displays.truth_table_preview_row = Some(row_idx);

        if let Some(engine) = &mut self.sim_engine {
            engine.set_inputs(&self.input_port_states);
            engine.eval_comb();
            self.waveform = engine.trace().clone();
        } else {
            self.sync_and_simulate();
        }
        self.refresh_hardware_displays();
    }

    /// Evaluate every combinational truth-table vector against the player's current compiled
    /// netlist so the bottom LED strip shows live `Input` / `Target` / `Yours` status per column.
    pub fn evaluate_truth_table_live(&self) -> Vec<TruthTableRowEval> {
        let vectors = self.active_truth_table_vectors();
        if vectors.is_empty() {
            return Vec::new();
        }
        let lib = self.build_component_library();
        let mut out = Vec::with_capacity(vectors.len());

        for (index, tv) in vectors.iter().enumerate() {
            let mut actual_pairs = Vec::with_capacity(tv.expected_outputs.len());
            let mut all_ok = self.netlist.is_some();

            if let Some(nl) = &self.netlist {
                let mut probe_engine = SimEngine::with_library(
                    nl.clone(),
                    &lib,
                    SimConfig {
                        record_internal_nets: false,
                        ..SimConfig::default()
                    },
                );
                probe_engine.set_inputs(&tv.inputs);
                probe_engine.eval_comb();

                for (name, exp_val) in &tv.expected_outputs {
                    let act = probe_engine.get_output(name).cloned();
                    let ok = act.as_ref().is_some_and(|v| v == exp_val);
                    if !ok {
                        all_ok = false;
                    }
                    actual_pairs.push((name.clone(), act));
                }
            } else {
                for name in tv.expected_outputs.keys() {
                    actual_pairs.push((name.clone(), None));
                }
            }

            out.push(TruthTableRowEval {
                index,
                label: tv.label.clone(),
                inputs: tv
                    .inputs
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
                expected: tv
                    .expected_outputs
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
                actual: actual_pairs,
                matched: all_ok,
            });
        }
        out
    }

    /// Refresh 7-Segment LED, 16×16 RGB Pixel Framebuffer, and Phosphor Serial CRT Terminal
    /// from the live schematic/Verilog simulator, BL-16 CPU MMIO bus, and decoded BitPIO frames.
    pub fn refresh_hardware_displays(&mut self) {
        // 1. 7-Segment LED: prefer `hex` port (Verilog Studio), else primary multi-bit output (>= 4b)
        let mut seven_seg: Option<u8> = None;
        if let Some(engine) = &self.sim_engine {
            if let Some(val) = engine.get_output("hex")
                && let Some(n) = val.to_u64()
            {
                seven_seg = Some((n & 0xFF) as u8);
            }
            if seven_seg.is_none() {
                for node in &self.board_graph().nodes {
                    if let SchematicNodeKind::OutputPort { name, width } = &node.kind
                        && *width >= 4
                        && let Some(val) = engine.get_output(name)
                        && let Some(n) = val.to_u64()
                    {
                        seven_seg = Some((n & 0xFF) as u8);
                        break;
                    }
                }
            }
            // Verilog Studio direct 16×16 pixel plot (`px_x`, `px_y`, `px_color`, `px_we`)
            if let (Some(we), Some(px_x), Some(px_y), Some(px_col)) = (
                engine.get_output("px_we").and_then(|v| v.to_u64()),
                engine.get_output("px_x").and_then(|v| v.to_u64()),
                engine.get_output("px_y").and_then(|v| v.to_u64()),
                engine.get_output("px_color").and_then(|v| v.to_u64()),
            ) && (we & 1) != 0
            {
                let x = (px_x & 0x0F) as usize;
                let y = (px_y & 0x0F) as usize;
                self.hardware_displays.pixel_fb[y * 16 + x] =
                    palette_color_4bit((px_col & 0x0F) as u8);
                self.hardware_displays.pixel_fb_dirty = true;
            }
        }
        if seven_seg.is_none()
            && let Some(cpu) = &self.bl16_cpu
        {
            seven_seg = Some((cpu.reg(1) & 0xFF) as u8);
        }
        self.hardware_displays.seven_seg_value = seven_seg;

        // 2. 16×16 Live RGB Pixel Framebuffer + Serial CRT from BL-16 MMIO
        let mut crt = String::new();
        if let Some(cpu) = &self.bl16_cpu {
            // Read framebuffer registers 0xFF10..=0xFF8F (each 16-bit word packs two 4-bit color pixels)
            for word_idx in 0u16..128 {
                let addr = 0xFF10u16 + word_idx;
                if let Some(&word) = cpu.mmio.registers.get(&addr) {
                    let lo = palette_color_4bit((word & 0x0F) as u8);
                    let hi = palette_color_4bit(((word >> 4) & 0x0F) as u8);
                    let px_idx = (word_idx as usize) * 2;
                    self.hardware_displays.pixel_fb[px_idx] = lo;
                    self.hardware_displays.pixel_fb[px_idx + 1] = hi;
                    if word != 0 {
                        self.hardware_displays.pixel_fb_dirty = true;
                    }
                }
            }

            // Replay chronological MMIO write log for 1-instruction pixel plot (0xFF04) & stdout (0xFF00)
            for &(_cycle, addr, val) in &cpu.mmio.write_log {
                if addr == 0xFF00 {
                    let ch = (val & 0xFF) as u8;
                    append_crt_byte(&mut crt, ch);
                } else if addr == 0xFF04 {
                    let y = ((val >> 8) & 0x0F) as usize;
                    let x = ((val >> 4) & 0x0F) as usize;
                    let col = palette_color_4bit((val & 0x0F) as u8);
                    self.hardware_displays.pixel_fb[y * 16 + x] = col;
                    self.hardware_displays.pixel_fb_dirty = true;
                }
            }
        }

        // 3. BitPIO Decoded Protocol Frames -> Serial CRT (UART) & 16×16 OLED (SPI)
        let mut spi_cursor = 0usize;
        for frame in &self.protocol_frames {
            if frame.is_error {
                continue;
            }
            match frame.protocol {
                ProtocolKind::Uart => {
                    for &b in &frame.payload_bytes {
                        append_crt_byte(&mut crt, b);
                    }
                }
                ProtocolKind::Spi => {
                    for &b in &frame.payload_bytes {
                        let lo = palette_color_4bit(b & 0x0F);
                        let hi = palette_color_4bit((b >> 4) & 0x0F);
                        self.hardware_displays.pixel_fb[spi_cursor % 256] = lo;
                        self.hardware_displays.pixel_fb[(spi_cursor + 1) % 256] = hi;
                        spi_cursor += 2;
                        self.hardware_displays.pixel_fb_dirty = true;
                    }
                }
                _ => {}
            }
        }

        self.hardware_displays.serial_crt = crt;
    }

    /// Connect two schematic pins with a Manhattan-routed orthogonal wire. Refuses mismatched
    /// widths (see [`Self::wire_width_problem`]) unless a splitter / joiner can resize to fit.
    pub fn connect_pins(&mut self, from: PinId, to: PinId) -> Option<WireId> {
        if from == to || from.node == to.node {
            return None;
        }
        if self.is_layered() {
            match (self.layer.node(from.node).is_some(), self.layer.node(to.node).is_some()) {
                (true, true) => {}
                (true, false) => return self.link_to_port(from, to),
                (false, true) => return self.link_to_port(to, from),
                (false, false) => return None, // the circuit follows the code
            }
        }
        // Prevent duplicate wire between same pair
        if self
            .edit_graph()
            .wires
            .iter()
            .any(|w| (w.from == from && w.to == to) || (w.from == to && w.to == from))
        {
            return None;
        }

        self.edit_graph().node(from.node)?.pins.get(from.index as usize)?;
        self.edit_graph().node(to.node)?.pins.get(to.index as usize)?;
        let resize = self.wire_width_fit(from, to).ok()?;
        self.push_undo();
        if let Some((node, bits)) = resize {
            self.resize_bus_adapter(node, bits);
        }

        let from_pin = self.edit_graph().node(from.node)?.pins[from.index as usize].clone();
        let to_pin = self.edit_graph().node(to.node)?.pins[to.index as usize].clone();

        // Normalize direction so output drives input when applicable
        let (src, dst, width) = if from_pin.dir == PortDir::Input && to_pin.dir == PortDir::Output {
            (to, from, to_pin.width)
        } else {
            (from, to, from_pin.width)
        };

        let p0 = self.edit_graph().pin_world_pos(src)?;
        let p1 = self.edit_graph().pin_world_pos(dst)?;
        let mid_x = ((p0.x + p1.x) * 0.5 / 16.0).round() * 16.0;
        let waypoints = vec![Vec2::new(mid_x, p0.y), Vec2::new(mid_x, p1.y)];

        let wid = self.edit_graph_mut().add_wire(src, dst, width, waypoints);
        self.wiring_from_pin = None;
        self.after_edit();
        Some(wid)
    }

    /// Wire layer pin `pin` to the circuit port whose terminal `port_pin` is on (a tunnel by
    /// port name). Widths must match.
    fn link_to_port(&mut self, pin: PinId, port_pin: PinId) -> Option<WireId> {
        let board = self.board_graph();
        let (name, width) = match &board.node(port_pin.node)?.kind {
            SchematicNodeKind::InputPort { name, width, .. }
            | SchematicNodeKind::OutputPort { name, width }
            | SchematicNodeKind::InOutPort { name, width, .. } => (name.clone(), *width),
            _ => return None,
        };
        let layout = board.node(pin.node)?.pins.get(pin.index as usize)?;
        if layout.width != width
            || self
                .layer
                .tunnels
                .iter()
                .any(|t| t.attached_pin == Some(pin) && t.net_name == name)
        {
            return None;
        }
        let pos = self.layer.pin_world_pos(pin)?;
        self.push_undo();
        let tunnel = self.layer.add_tunnel(name, width, pos, Some(pin));
        self.wiring_from_pin = None;
        self.after_edit();
        Some(crate::board_layer::link_wire_id(tunnel))
    }

    /// Undo the most recent schematic mutation.
    pub fn undo(&mut self) {
        if let Some(prev) = self.undo_stack.pop() {
            self.setting_edit = None;
            self.undo_epoch = self.undo_epoch.wrapping_add(1);
            let now = std::mem::replace(self.edit_graph_mut(), prev);
            self.redo_stack.push(now);
            self.prune_selection();
            self.after_edit();
        }
    }

    /// Redo the most recently undone schematic mutation.
    pub fn redo(&mut self) {
        if let Some(next) = self.redo_stack.pop() {
            self.setting_edit = None;
            self.undo_epoch = self.undo_epoch.wrapping_add(1);
            let now = std::mem::replace(self.edit_graph_mut(), next);
            self.undo_stack.push(now);
            self.prune_selection();
            self.after_edit();
        }
    }

    /// Toggle an interactive input port node (`0 <-> 1` for 1-bit, increment mod `2^W` for multi-bit)
    /// and re-evaluate live signals immediately (works in both Build and Verilog -> Hardware modes).
    pub fn toggle_input_pin(&mut self, node_id: NodeId) {
        let target = self.board_graph().node(node_id).and_then(|n| match &n.kind {
            SchematicNodeKind::InputPort { name, width, .. }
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
        self.set_input_value(&port_name, LogicVec::from_u64(next, width));
    }

    /// Drive input port `name` to `v`, bump `sim_revision`, re-evaluate the live netlist and
    /// refresh the hardware peripherals. Does NOT bump `board_revision` so geometry/routing caches stay hot.
    pub fn set_input_value(&mut self, name: &str, v: LogicVec) {
        self.input_port_states.insert(name.to_string(), v);
        self.input_generation = self.input_generation.wrapping_add(1);

        if let Some(engine) = &mut self.sim_engine {
            engine.set_inputs(&self.input_port_states);
            engine.eval_comb();
            self.waveform = engine.trace().clone();
        } else if !self.is_doom_sandbox() {
            // Run Doom has no teaching sim: its inputs go to the running CPU (`system_board`).
            self.sync_and_simulate();
        }
        self.refresh_hardware_displays();
    }

    /// Current driven value of input port `name`, if the port exists.
    pub fn input_value(&self, name: &str) -> Option<LogicVec> {
        self.input_port_states.get(name).cloned()
    }

    /// Current simulated value of output port `name`, if a netlist is live.
    pub fn output_value(&self, name: &str) -> Option<LogicVec> {
        self.sim_engine.as_ref()?.get_output(name).cloned()
    }

    /// Player-facing name for a port: the mission's machine label, else the raw port name.
    pub fn port_display_label(&self, port: &str) -> String {
        self.active_mission
            .as_ref()
            .and_then(|m| m.label_for(port))
            .map(|p| p.label.clone())
            .unwrap_or_else(|| port.to_string())
    }

    /// Switch bench position when unlocked, updating `active_tab` and compiling the target view.
    pub fn set_bench_mode(&mut self, mode: BenchMode) {
        let allowed = self.allowed_bench_modes();
        let is_locked = allowed
            .iter()
            .find(|(m, _)| *m == mode)
            .is_some_and(|(_, reason)| reason.is_some());
        if is_locked {
            return;
        }

        if self.bench_mode != mode {
            // Build edits the schematic and Verilog the layer: one undo history each.
            self.undo_stack.clear();
            self.redo_stack.clear();
        }
        self.bench_mode = mode;
        self.invalidate_board_cache();
        self.verilog_dirty_at = None;
        self.clear_selection();
        self.wiring_from_pin = None;

        match mode {
            BenchMode::Build => {
                self.active_tab = EditorTab::Schematic;
                self.highlighted_verilog_line = None;
                self.highlighted_synth_nodes.clear();
                self.sync_and_simulate();
            }
            BenchMode::VerilogHw => {
                self.active_tab = EditorTab::Verilog;
                if self.verilog_source.trim().is_empty() {
                    self.verilog_source = self.build_verilog_starter_stub();
                    self.refresh_verilog_hash();
                }
                self.compile_verilog_buffer();
                self.refresh_hardware_displays();
            }
            BenchMode::Firmware => {
                let target_tab = self
                    .active_level()
                    .map(|lvl| match lvl.mode {
                        LevelMode::TinyC => EditorTab::TinyC,
                        LevelMode::AsicProtocol => EditorTab::BitPioAsm,
                        _ => EditorTab::Bl16Asm,
                    })
                    .unwrap_or(EditorTab::Bl16Asm);
                self.active_tab = target_tab;
                self.sync_and_simulate();
            }
        }
    }

    /// Every bench position with its lock reason (`None` means unlocked).
    ///
    /// Rules:
    /// - Sandbox / Verilog Studio: all bench positions open.
    /// - Forced-Verilog missions (`LevelMode::Verilog`, Tier 3 HDL): `Build` locked.
    /// - Replay-in-Verilog: `VerilogHw` unlocked across all Tier 1-4 & Tier 6 missions so players
    ///   can write Verilog immediately and watch it render as live hardware.
    /// - Firmware: opens in Tier 4+ (or any firmware-mode mission / sandbox).
    pub fn allowed_bench_modes(&self) -> Vec<(BenchMode, Option<&'static str>)> {
        if self.editing_definition.is_some() {
            const EDITING: Option<&str> = Some("Finish editing function first");
            return vec![
                (BenchMode::Build, None),
                (BenchMode::VerilogHw, EDITING),
                (BenchMode::Firmware, EDITING),
            ];
        }
        if self.is_doom_sandbox() {
            const WHY: Option<&str> = Some("Run Doom is hardware only");
            return vec![
                (BenchMode::Build, None),
                (BenchMode::VerilogHw, None),
                (BenchMode::Firmware, WHY),
            ];
        }
        if self.screen == AppScreen::Sandbox
            || self.save_bundle.progress.play_mode == PlayMode::Sandbox
        {
            return vec![
                (BenchMode::Build, None),
                (BenchMode::VerilogHw, None),
                (BenchMode::Firmware, None),
            ];
        }

        let Some(level) = self.active_level() else {
            return vec![
                (BenchMode::Build, None),
                (BenchMode::VerilogHw, None),
                (BenchMode::Firmware, Some("Firmware opens in Tier 4")),
            ];
        };

        let build_lock = if is_forced_verilog_level(level) {
            Some("This mission is Verilog only")
        } else if matches!(level.mode, LevelMode::Assembly | LevelMode::TinyC) {
            Some("This mission runs BL-16 firmware")
        } else {
            None
        };

        let verilog_lock = match level.mode {
            LevelMode::Assembly | LevelMode::TinyC => Some("This mission is firmware only"),
            _ => None,
        };

        let firmware_lock = if level.tier == TierId::Tier7Machine32 {
            Some("Tier 7 builds RV32IM hardware")
        } else if (level.tier as u8) >= 4
            || matches!(
                level.mode,
                LevelMode::Assembly | LevelMode::TinyC | LevelMode::AsicProtocol
            )
        {
            None
        } else {
            Some("Firmware opens in Tier 4")
        };

        vec![
            (BenchMode::Build, build_lock),
            (BenchMode::VerilogHw, verilog_lock),
            (BenchMode::Firmware, firmware_lock),
        ]
    }

    /// The graph the board paints and hit-tests: synthesized hardware in `VerilogHw`,
    /// combined schematic + peripheral machine in Doom `Build` mode, else the player's schematic.
    pub fn board_graph(&self) -> &SchematicGraph {
        if self.is_layered() || (self.is_doom_sandbox() && self.editing_definition.is_none()) {
            &self.board_cache
        } else {
            &self.schematic
        }
    }

    /// Whether the player may drop, wire, move or delete gates. Inputs stay clickable regardless.
    pub fn board_is_editable(&self) -> bool {
        self.editing_definition.is_some() || self.bench_mode != BenchMode::VerilogHw
    }

    /// A synthesized board: the circuit follows the code, and the player edits the layer of
    /// parts around it ([`Self::layer`]).
    pub fn is_layered(&self) -> bool {
        self.editing_definition.is_none() && self.bench_mode == BenchMode::VerilogHw
    }

    /// Whether the board currently hosts a `SystemBoard` peripheral machine (synthesized `VerilogHw`
    /// machine or Doom sandbox `Build` mode, suppressed while editing a component definition).
    pub fn hosts_system_machine(&self) -> bool {
        self.editing_definition.is_none() && (self.is_layered() || self.is_doom_sandbox())
    }

    /// Whether the board takes placing, moving, wiring and deleting at all (gates on a Build
    /// board, the layer's parts on a synthesized one).
    pub fn board_takes_edits(&self) -> bool {
        self.board_is_editable() || self.is_layered()
    }

    /// Whether a board node is the player's to move or delete.
    pub fn node_is_editable(&self, id: NodeId) -> bool {
        self.edit_graph().node(id).is_some()
    }

    /// Whether a wire may start or end on `pin`: any pin of a part the player placed, and on a
    /// synthesized board also the circuit's port terminals.
    pub fn pin_takes_wires(&self, pin: PinId) -> bool {
        self.node_is_editable(pin.node)
            || (self.is_layered()
                && self.board_graph().node(pin.node).is_some_and(|n| {
                    matches!(
                        n.kind,
                        SchematicNodeKind::InputPort { .. }
                            | SchematicNodeKind::OutputPort { .. }
                            | SchematicNodeKind::InOutPort { .. }
                    )
                }))
    }

    /// Monotonic revision bumped ONLY on structural/geometry/label/file edits (never on hover,
    /// pan, zoom, simulation tick, or `set_input_value`).
    pub fn board_revision(&self) -> u64 {
        self.board_revision
    }

    /// Monotonic revision bumped whenever live simulation values change (inputs, clock steps,
    /// compiles, machine outputs, scrub).
    pub fn sim_revision(&self) -> u64 {
        self.input_generation
    }

    /// Bump [`Self::sim_revision`] when live machine outputs change without rebuilding geometry.
    pub fn bump_sim_revision(&mut self) {
        self.input_generation = self.input_generation.wrapping_add(1);
    }

    /// A synthesized node whose key the player may bind: a 1-bit input of their own (not the
    /// machine's `clk` / `rst`) on a sandbox board (Run Doom, Verilog studio). Missions' ports
    /// and gates never are.
    fn binds_port_keys(&self, kind: &SchematicNodeKind) -> bool {
        self.screen == AppScreen::Sandbox && board::is_bindable_port(kind)
    }

    /// The graph edits go to.
    fn edit_graph(&self) -> &SchematicGraph {
        if self.is_layered() { &self.layer } else { &self.schematic }
    }

    fn edit_graph_mut(&mut self) -> &mut SchematicGraph {
        if self.is_layered() { &mut self.layer } else { &mut self.schematic }
    }

    /// After a board edit: a layered board redraws, a Build board re-simulates.
    fn after_edit(&mut self) {
        if self.is_layered() {
            self.rebuild_board();
        } else {
            self.sync_and_simulate();
        }
        self.prune_terminal_text();
    }

    fn invalidate_board_cache(&mut self) {
        self.board_cache_circuit_valid = false;
    }

    /// Rebuild the layered board from the last circuit layout and the layer.
    /// Reuses the translated circuit prefix when only the layer (and not the Editor offset,
    /// synthesized layout, or port key bindings) changed, avoiding per-drag-step circuit clones.
    fn rebuild_board(&mut self) {
        self.board_revision = self.board_revision.wrapping_add(1);
        if !self.is_layered() {
            if self.is_doom_sandbox() && self.editing_definition.is_none() {
                let mut out = self.schematic.clone();
                let mut port_to_node = BTreeMap::new();
                for n in &self.schematic.nodes {
                    match &n.kind {
                        SchematicNodeKind::InputPort { name, .. }
                        | SchematicNodeKind::OutputPort { name, .. }
                        | SchematicNodeKind::InOutPort { name, .. } => {
                            port_to_node.insert(name.clone(), n.id);
                        }
                        _ => {}
                    }
                }
                let mut machine_layer = self.layer.clone();
                machine_layer
                    .nodes
                    .retain(|n| !matches!(n.kind, SchematicNodeKind::Editor { .. }));
                crate::board_layer::append_layer(&mut out, &port_to_node, &machine_layer);
                self.board_cache = out;
                self.board_cache_circuit_valid = false;
            }
            return;
        }
        let empty = SynthLayout::default();
        let layout = self.synth_layout.as_ref().unwrap_or(&empty);
        let offset = crate::board_layer::circuit_offset(&layout.graph, &self.layer);
        if self.board_cache_circuit_valid && self.board_cache_circuit_offset == offset {
            self.board_cache
                .nodes
                .truncate(self.board_cache_circuit_nodes);
            self.board_cache
                .wires
                .truncate(self.board_cache_circuit_wires);
            crate::board_layer::append_layer(
                &mut self.board_cache,
                &layout.port_to_node,
                &self.layer,
            );
        } else {
            self.board_cache = crate::board_layer::merge(
                &layout.graph,
                &layout.port_to_node,
                &self.layer,
                &self.port_keys,
            );
            self.board_cache_circuit_nodes = layout.graph.nodes.len();
            self.board_cache_circuit_wires = layout.graph.wires.len();
            self.board_cache_circuit_offset = offset;
            self.board_cache_circuit_valid = true;
        }
    }

    /// A new circuit layout: the parts it grew into step aside, then the board redraws.
    fn after_synthesis(&mut self) {
        self.invalidate_board_cache();
        if let Some(layout) = &self.synth_layout
            && let Some(rect) = crate::board_layer::circuit_rect(&layout.graph, &self.layer)
        {
            crate::board_layer::make_room(&mut self.layer, rect);
        }
        self.rebuild_board();
    }

    /// Where the circuit sits on a board that hosts a peripheral machine (top-left, bottom-right).
    pub fn circuit_rect(&self) -> Option<(Vec2, Vec2)> {
        if self.is_layered() {
            let layout = self.synth_layout.as_ref()?;
            return crate::board_layer::circuit_rect(&layout.graph, &self.layer);
        }
        if self.is_doom_sandbox() && self.editing_definition.is_none() {
            let mut min = Vec2::new(f32::MAX, f32::MAX);
            let mut max = Vec2::new(f32::MIN, f32::MIN);
            let mut any = false;
            for n in &self.schematic.nodes {
                any = true;
                min.x = min.x.min(n.position.x);
                min.y = min.y.min(n.position.y);
                max.x = max.x.max(n.position.x + n.size.x);
                max.y = max.y.max(n.position.y + n.size.y);
            }
            return any.then_some((min, max));
        }
        None
    }

    /// Run a pending debounced Verilog compile (~250ms idle). Returns `true` when the board updated.
    pub fn poll_debounced_compile(&mut self) -> bool {
        if self.bench_mode != BenchMode::VerilogHw && self.active_tab != EditorTab::Verilog {
            return false;
        }
        let Some(dirty_at) = self.verilog_dirty_at else {
            return false;
        };
        if dirty_at.elapsed() < VERILOG_DEBOUNCE {
            return false;
        }
        self.verilog_dirty_at = None;
        self.compile_verilog_buffer();
        self.refresh_hardware_displays();
        true
    }

    /// Sync the active 1-based Verilog line (from cursor or hover) with highlighted board nodes.
    pub fn set_highlighted_verilog_line(&mut self, line: Option<usize>) {
        self.highlighted_verilog_line = line;
        self.highlighted_synth_nodes = match (line, &self.synth_layout) {
            (Some(ln), Some(layout)) => layout.nodes_for_line(ln).to_vec(),
            _ => Vec::new(),
        };
    }

    /// Return the 1-based Verilog source line for the currently selected node on the board.
    pub fn selected_node_verilog_line(&self) -> Option<usize> {
        let node_id = self.selected_node?;
        self.synth_layout.as_ref()?.line_for_node(node_id)
    }

    /// Generate a clean pre-declared Verilog starter stub for the active level or schematic.
    fn build_verilog_starter_stub(&self) -> String {
        if let Some(spec) = self.active_level() {
            let mod_name = self
                .active_mission
                .as_ref()
                .map(|m| sanitize_verilog_ident(&m.codename))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("mission_{}", sanitize_verilog_ident(&spec.id.0)));
            let header = if let Some(m) = &self.active_mission {
                format!("// MISSION {} · {}\n// {}\n", spec.id.0, m.codename, m.goal)
            } else {
                format!("// MISSION {} · {}\n", spec.id.0, spec.title)
            };
            let mut ports_str = Vec::new();
            for p in &spec.ports {
                let dir = match p.dir {
                    PortDir::Input => "input",
                    PortDir::Output => "output",
                    PortDir::InOut => "inout",
                };
                if p.width > 1 {
                    ports_str.push(format!("{dir} [{}:0] {}", p.width - 1, p.name));
                } else {
                    ports_str.push(format!("{dir} {}", p.name));
                }
            }
            return format!(
                "{header}module {mod_name}({});\n  // your logic here\nendmodule\n",
                ports_str.join(", ")
            );
        }
        emit_verilog_from_schematic(&self.schematic)
    }

    /// Query the live 4-state signal value on any schematic pin (respecting active `scrub_cycle`).
    pub fn live_pin_value(&self, pin: PinId) -> Option<LogicVec> {
        let net_id = self.pin_to_net.get(&pin).copied()?;
        let engine = self.sim_engine.as_ref()?;
        if let Some(cycle) = self.scrub_cycle
            && let Some(net) = engine.netlist().net(net_id)
            && let Some(val) = self.waveform.value_at(&net.name, cycle)
        {
            return Some(val.clone());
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
        self.refresh_component_library();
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
                self.input_generation = self.input_generation.wrapping_add(1);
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
        self.rebuild_board();
        self.refresh_hardware_displays();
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
        self.refresh_verilog_hash();
        let started = Instant::now();
        let mod_name = if self.screen == AppScreen::Sandbox {
            String::new()
        } else {
            self.active_level()
                .map(|l| l.id.0.replace('.', "_"))
                .unwrap_or_default()
        };

        if self.is_doom_sandbox()
            || self
                .active_level()
                .is_some_and(|l| matches!(l.verification_spec, VerificationSpec::Rv32Core { .. }))
        {
            self.compile_doom_cpu(&mod_name);
            return;
        }

        let is_tier7 = self
            .active_level()
            .is_some_and(|l| l.tier == TierId::Tier7Machine32);

        // 1. Full gate-lowered + linted synthesis for metrics, hash, diagnostics & verification
        //    (Tier 7 keeps word-level arithmetic so `/`, `%`, and 32-bit datapaths compile fast).
        let synth = if is_tier7 {
            synthesize_verilog_with_options(
                &mod_name,
                &self.verilog_source,
                SynthOptions {
                    lower_arithmetic_to_gates: false,
                    run_linter: true,
                },
            )
        } else {
            synthesize_verilog(&mod_name, &self.verilog_source)
        };
        self.diagnostics = synth.diagnostics;

        if let Some(verify_nl) = synth.netlist {
            self.synth_error = None;
            self.cell_metrics = synth
                .metrics
                .unwrap_or_else(|| CellMetrics::estimate_from_netlist(&verify_nl));
            self.netlist_hash = synth.hash.or_else(|| Some(verify_nl.structural_hash()));

            // 2. Word-level display synthesis (shows `ADD` as one chip instead of 40 gates)
            let (disp_nl, disp_spans) = if is_tier7 {
                (verify_nl.clone(), synth.cell_spans)
            } else {
                let disp_synth = synthesize_verilog_with_options(
                    &mod_name,
                    &self.verilog_source,
                    SynthOptions {
                        lower_arithmetic_to_gates: false,
                        run_linter: false,
                    },
                );
                match disp_synth.netlist {
                    Some(dnl) => (dnl, disp_synth.cell_spans),
                    None => (verify_nl.clone(), synth.cell_spans),
                }
            };

            let lib = self.build_component_library();
            let layout_res = netlist_to_schematic_with_spans(
                &disp_nl,
                &disp_spans,
                &lib,
                self.synth_layout.as_ref(),
                &LayoutOptions::default(),
            );

            // Preserve existing input switch values and initialize any newly declared ports to 0
            for port in &disp_nl.ports {
                if matches!(port.dir, PortDir::Input | PortDir::InOut) {
                    self.input_port_states
                        .entry(port.name.clone())
                        .and_modify(|v| {
                            if v.width() != port.width {
                                *v = v.resize_zero(port.width.max(1));
                            }
                        })
                        .or_insert_with(|| LogicVec::zeros(port.width.max(1)));
                }
            }

            let sim_nl = match layout_res {
                Ok(layout) => {
                    self.pin_to_net = layout.pin_to_net.clone();
                    self.synth_layout = Some(layout);
                    self.set_highlighted_verilog_line(self.highlighted_verilog_line);
                    self.after_synthesis();
                    disp_nl
                }
                Err(_) => verify_nl.clone(),
            };

            let mut engine = SimEngine::with_library(
                sim_nl,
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
            self.netlist = Some(verify_nl);
            self.sim_engine = Some(engine);
            self.input_generation = self.input_generation.wrapping_add(1);
            self.last_synth_ms = started.elapsed().as_millis().max(1) as u32;
        } else {
            // Keep the last good `synth_layout`, `pin_to_net`, and `sim_engine` visible underneath
            // the hazard banner while invalidating `netlist` so Verify reports the error cleanly.
            let hazard = synth_hazard(&self.diagnostics);
            self.synth_error = Some(hazard);
            self.netlist = None;
            self.netlist_hash = None;
            if self.synth_layout.is_none() {
                self.sim_engine = None;
            }
            self.rebuild_board();
        }
    }

    /// Run Doom: word-level synthesis only (turbo runs `*`, `/`, `%` as cells; gate lowering
    /// can't). The CPU is drawn beside its Editor; it runs on the machine, so no teaching sim.
    fn compile_doom_cpu(&mut self, mod_name: &str) {
        let synth = synthesize_verilog_with_options(
            mod_name,
            &self.verilog_source,
            SynthOptions {
                lower_arithmetic_to_gates: false,
                run_linter: true,
            },
        );
        self.diagnostics = synth.diagnostics;
        self.sim_engine = None;
        match synth.netlist {
            Some(nl) => {
                self.synth_error = None;
                self.cell_metrics = synth
                    .metrics
                    .unwrap_or_else(|| CellMetrics::estimate_from_netlist(&nl));
                self.netlist_hash = synth.hash.or_else(|| Some(nl.structural_hash()));
                // The CPU drawn on the board (~10 ms for the reference core, once per compile).
                let lib = self.build_component_library();
                match netlist_to_schematic_with_spans(
                    &nl,
                    &synth.cell_spans,
                    &lib,
                    self.synth_layout.as_ref(),
                    &LayoutOptions::default(),
                ) {
                    Ok(layout) => {
                        self.pin_to_net = layout.pin_to_net.clone();
                        self.synth_layout = Some(layout);
                    }
                    Err(_) => {
                        self.pin_to_net.clear();
                        self.synth_layout = None;
                    }
                }
                self.after_synthesis();
                self.netlist = Some(nl);
                self.input_generation = self.input_generation.wrapping_add(1);
            }
            // The last good CPU stays drawn under the hazard banner.
            None => {
                self.synth_error = Some(synth_hazard(&self.diagnostics));
                self.netlist = None;
                self.netlist_hash = None;
                self.rebuild_board();
                self.input_generation = self.input_generation.wrapping_add(1);
            }
        }
    }

    /// Compile the schematic board as a CPU netlist (resolving `CustomComponent`s against the library).
    pub fn compile_schematic_cpu(&mut self) -> Result<(Netlist, Option<NetlistHash>), String> {
        let lib = self.build_component_library();
        let compiled = compile_schematic(&self.schematic, &lib);
        self.diagnostics = compiled.diagnostics.clone();
        self.pin_to_net = compiled.pin_to_net.clone();
        if compiled.has_errors() {
            let msg = compiled
                .diagnostics
                .iter()
                .find(|d| d.is_error())
                .map(|d| d.message.clone())
                .unwrap_or_else(|| "Your schematic CPU doesn't build yet.".into());
            self.synth_error = Some(msg.clone());
            self.netlist = None;
            self.netlist_hash = None;
            return Err(msg);
        }
        let hash = compiled.netlist.structural_hash();
        let metrics = CellMetrics::estimate_from_netlist(&compiled.netlist);
        self.synth_error = None;
        self.cell_metrics = metrics;
        self.netlist = Some(compiled.netlist.clone());
        self.netlist_hash = Some(hash);
        Ok((compiled.netlist, Some(hash)))
    }

    /// Run Doom: the active CPU (Verilog buffer in `VerilogHw`, or board schematic in `Build`),
    /// compiled now. `Err` is the synthesis/compilation error to show the player.
    pub fn doom_cpu(&mut self) -> Result<(Netlist, Option<NetlistHash>), String> {
        if self.bench_mode == BenchMode::Build {
            return self.compile_schematic_cpu();
        }
        self.verilog_dirty_at = None;
        self.compile_doom_cpu("");
        match &self.netlist {
            Some(nl) => Ok((nl.clone(), self.netlist_hash)),
            None => Err(self
                .synth_error
                .clone()
                .unwrap_or_else(|| "Your CPU doesn't build yet.".into())),
        }
    }

    /// The CPU a machine on this board runs: the schematic in `Build` mode, else the Verilog buffer
    /// synthesized word-level (turbo runs `*`, `/`, `%` as cells).
    pub fn machine_cpu(&mut self) -> Result<(Netlist, Option<NetlistHash>), String> {
        if self.bench_mode == BenchMode::Build {
            return self.compile_schematic_cpu();
        }
        if self.is_doom_sandbox() {
            return self.doom_cpu();
        }
        let synth = synthesize_verilog_with_options(
            "",
            &self.verilog_source,
            SynthOptions {
                lower_arithmetic_to_gates: false,
                run_linter: true,
            },
        );
        match synth.netlist {
            Some(nl) => {
                let hash = synth.hash.or_else(|| Some(nl.structural_hash()));
                Ok((nl, hash))
            }
            None => Err(synth_hazard(&synth.diagnostics)),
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
                let terminals = self.terminal_pins();
                self.sample_terminals(&terminals);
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
        self.input_generation = self.input_generation.wrapping_add(1);
        self.refresh_hardware_displays();
    }

    /// Advance the active simulation target by `n` clock cycles.
    pub fn run_cycles(&mut self, n: u64) {
        self.scrub_cycle = None;
        match self.active_tab {
            EditorTab::Schematic | EditorTab::Verilog => {
                let terminals = self.terminal_pins();
                if let Some(engine) = &mut self.sim_engine {
                    engine.set_inputs(&self.input_port_states);
                }
                for _ in 0..n {
                    if let Some(engine) = &mut self.sim_engine {
                        engine.tick();
                    }
                    self.sample_terminals(&terminals);
                }
                if let Some(engine) = &self.sim_engine {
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
        self.input_generation = self.input_generation.wrapping_add(1);
        self.refresh_hardware_displays();
    }

    /// Reset the active simulator back to cycle `0`.
    pub fn reset_sim(&mut self) {
        self.scrub_cycle = None;
        self.sim_running = false;
        self.protocol_frames.clear();
        self.terminal_text.clear();
        self.sync_and_simulate();
    }

    /// Seek the interactive time-travel scrubber to `cycle` (or `None` to return to live head).
    pub fn scrub_to_cycle(&mut self, cycle: Option<u64>) {
        if self.scrub_cycle != cycle {
            self.input_generation = self.input_generation.wrapping_add(1);
        }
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
        if let Some(spec) = self.active_level()
            && (self.bench_mode == BenchMode::VerilogHw || is_forced_verilog_level(spec))
        {
            self.active_tab = EditorTab::Verilog;
            self.verilog_dirty_at = None;
        }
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
                // Ensure Verilog buffer is synthesized even if user clicked Verify from another tab,
                // unless currently verifying a Build-mode schematic circuit.
                if self.bench_mode != BenchMode::Build
                    && self.active_tab != EditorTab::Verilog
                    && !self.verilog_source.trim().is_empty()
                {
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
            VerificationSpec::Rv32Core { checks } => {
                if self.bench_mode != BenchMode::Build && !self.verilog_source.trim().is_empty() {
                    self.compile_verilog_buffer();
                }
                if let Some(nl) = &self.netlist {
                    verify_rv32_checks(&spec, nl, &lib, checks, sim_thresholds, &self.diagnostics)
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
        self.refresh_hardware_displays();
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
                SchematicNodeKind::InputPort { name, width, .. }
                | SchematicNodeKind::InOutPort { name, width, .. } => {
                    let val = self
                        .input_port_states
                        .get(name)
                        .cloned()
                        .unwrap_or_else(|| LogicVec::zeros(*width));
                    next.insert(name.clone(), val.resize_zero(*width));
                }
                SchematicNodeKind::Device(DeviceKind::Keyboard { .. }) => {
                    let port = bitlevel_core::keyboard_port_name(node.id);
                    let val = self.input_port_states.get(&port).cloned();
                    next.insert(port, val.unwrap_or_else(|| LogicVec::zeros(8)));
                }
                _ => {}
            }
        }
        self.input_port_states = next;
        self.input_generation = self.input_generation.wrapping_add(1);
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

/// Banner for a failed synthesis: the first error, with its line when known.
fn synth_hazard(diagnostics: &[Diagnostic]) -> String {
    diagnostics
        .iter()
        .find(|d| d.is_error())
        .map(|d| match d.span {
            Some(sp) => format!("SYNTH HALTED · line {} · {}", sp.line, d.message),
            None => format!("SYNTH HALTED · {}", d.message),
        })
        .unwrap_or_else(|| "SYNTH HALTED · syntax error".into())
}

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

fn is_forced_verilog_level(level: &LevelSpec) -> bool {
    (level.mode == LevelMode::Verilog && !level.allowed_modes.contains(&LevelMode::Schematic))
        || level.tier == bitlevel_core::TierId::Tier3HdlBridge
}

fn default_tab_for_level(level: &LevelSpec) -> EditorTab {
    if is_forced_verilog_level(level) {
        EditorTab::Verilog
    } else {
        default_tab_for_mode(level.mode)
    }
}

fn default_bench_mode_for_level(level: &LevelSpec) -> BenchMode {
    if is_forced_verilog_level(level) {
        BenchMode::VerilogHw
    } else {
        default_bench_mode_for_mode(level.mode)
    }
}

fn default_bench_mode_for_mode(mode: LevelMode) -> BenchMode {
    match mode {
        LevelMode::Verilog | LevelMode::FastTrackTrial => BenchMode::VerilogHw,
        LevelMode::Assembly | LevelMode::TinyC => BenchMode::Firmware,
        LevelMode::Schematic
        | LevelMode::DualMirror
        | LevelMode::AsicProtocol
        | LevelMode::Sandbox => BenchMode::Build,
    }
}

fn sanitize_verilog_ident(raw: &str) -> String {
    let mut out: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    while out.contains("__") {
        out = out.replace("__", "_");
    }
    let trimmed = out.trim_matches('_').to_string();
    if trimmed.is_empty() || trimmed.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("m_{trimmed}")
    } else {
        trimmed
    }
}

fn next_unique_node_label(graph: &SchematicGraph, prefix: &str) -> String {
    let used: std::collections::BTreeSet<&str> = graph
        .nodes
        .iter()
        .flat_map(|n| {
            let port_name = match &n.kind {
                SchematicNodeKind::InputPort { name, .. }
                | SchematicNodeKind::OutputPort { name, .. }
                | SchematicNodeKind::InOutPort { name, .. } => Some(name.as_str()),
                _ => None,
            };
            [Some(n.label.as_str()), port_name].into_iter().flatten()
        })
        .collect();
    for idx in 1..1000 {
        let candidate = format!("{prefix}{idx}");
        if !used.contains(candidate.as_str()) {
            return candidate;
        }
    }
    format!("{prefix}X")
}

fn full_dock_kit() -> Vec<SchematicNodeKind> {
    vec![
        SchematicNodeKind::Primitive(CellKind::Nand),
        SchematicNodeKind::Primitive(CellKind::Not),
        SchematicNodeKind::Primitive(CellKind::And),
        SchematicNodeKind::Primitive(CellKind::Or),
        SchematicNodeKind::Primitive(CellKind::Nor),
        SchematicNodeKind::Primitive(CellKind::Xor),
        SchematicNodeKind::Primitive(CellKind::Xnor),
        SchematicNodeKind::Primitive(CellKind::Mux { select_bits: 1 }),
        SchematicNodeKind::ClockSource { period_ticks: 2 },
        SchematicNodeKind::Primitive(CellKind::Dff {
            async_reset: true,
            reset_value: LogicVec::zeros(1),
        }),
        SchematicNodeKind::CustomComponent(ComponentRef::new("ADD8", 1)),
        SchematicNodeKind::CustomComponent(ComponentRef::new("ALU8", 1)),
        SchematicNodeKind::CustomComponent(ComponentRef::new("REG8", 1)),
        SchematicNodeKind::Primitive(CellKind::Sram {
            depth: 16,
            width: 8,
        }),
        SchematicNodeKind::InputPort {
            name: "in".into(),
            width: 1,
            key: None,
        },
        SchematicNodeKind::OutputPort {
            name: "out".into(),
            width: 1,
        },
        SchematicNodeKind::Primitive(CellKind::Const(LogicVec::ones(1))),
        SchematicNodeKind::Primitive(CellKind::Const(LogicVec::zeros(1))),
        SchematicNodeKind::Probe { label: "P".into() },
        splitter_kind(TRAY_BUS_BITS),
        joiner_kind(),
        SchematicNodeKind::Device(DeviceKind::MemoryBus),
        SchematicNodeKind::Device(DeviceKind::Ram { base: 0 }),
        SchematicNodeKind::Device(DeviceKind::Cartridge {
            base: bitlevel_sim::doom_machine::ROM_BASE,
            size_reg: bitlevel_sim::doom_machine::WAD_SIZE_ADDR,
        }),
        SchematicNodeKind::Device(DeviceKind::Screen {
            base: bitlevel_sim::doom_machine::FB_BASE,
            flip: bitlevel_sim::doom_machine::FRAME_FLIP_ADDR,
        }),
        SchematicNodeKind::Device(DeviceKind::Terminal {
            base: bitlevel_sim::doom_machine::CONSOLE_ADDR,
        }),
        SchematicNodeKind::Device(DeviceKind::Keyboard {
            base: bitlevel_sim::doom_machine::KEYBOARD_ADDR,
        }),
        SchematicNodeKind::Device(DeviceKind::Timer {
            base: bitlevel_sim::doom_machine::TIMER_MS_ADDR,
        }),
        SchematicNodeKind::Device(DeviceKind::Speaker {
            base: bitlevel_sim::doom_machine::SOUND_ADDR,
        }),
        SchematicNodeKind::Device(DeviceKind::Control {
            halt: bitlevel_sim::doom_machine::HALT_ADDR,
        }),
        SchematicNodeKind::Editor {
            language: EditorLanguage::Verilog,
        },
    ]
}

/// 16-color hardware OLED palette for the live 16×16 RGB Pixel Screen.
pub fn palette_color_4bit(nibble: u8) -> u32 {
    const PALETTE: [u32; 16] = [
        0x111316, // 0: Off / Recessed Matte
        0x3EE67B, // 1: Phosphor Emerald
        0xE89B2D, // 2: Signal Amber
        0xF25C54, // 3: Signal Vermilion
        0x7EB8DA, // 4: Quartz Ice
        0xECEAE4, // 5: Silkscreen White
        0xD4A955, // 6: Burnished Gold
        0x52D1B8, // 7: Silicon Mint
        0xE07A5F, // 8: Copper Oxide
        0xF0C95C, // 9: Warm Yellow LED
        0x2B9E5A, // A: Deep Emerald
        0xB8443E, // B: Crimson LED
        0x4A7FA3, // C: Cobalt Steel
        0x8C939E, // D: Brushed Steel
        0x4C515C, // E: Gunmetal
        0xFFFFFF, // F: Pure Specular White
    ];
    PALETTE[(nibble & 0x0F) as usize]
}

fn append_crt_byte(crt: &mut String, byte: u8) {
    match byte {
        b'\n' => crt.push('\n'),
        b'\r' => {}
        0x20..=0x7E => crt.push(byte as char),
        _ => crt.push('.'),
    }
    if crt.len() > 1024 {
        let trim_at = crt.len() - 1024;
        crt.drain(..trim_at);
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

fn verify_rv32_checks(
    spec: &LevelSpec,
    nl: &Netlist,
    lib: &ComponentLibrary,
    checks: &[Rv32CheckKind],
    sim_thresholds: MedalThresholds,
    diagnostics: &[Diagnostic],
) -> VerificationReport {
    let mut visiting = Vec::new();
    let flat_nl = match crate::system_board::flatten_netlist_custom_insts(nl, lib, &mut visiting) {
        Ok(flat) => flat,
        Err(err) => {
            let mut diags = diagnostics.to_vec();
            diags.push(Diagnostic::error(SourceKind::Testbench, "RV32-CUSTOM", err));
            return failed_compile_report(spec.id.clone(), diags);
        }
    };

    let mut results = Vec::new();
    let mut total_cycles = 0u64;
    let mut first_failure_cycle = None;
    let mut all_passed = true;

    let format_diags = |diags: &[Diagnostic]| -> String {
        diags
            .iter()
            .map(|d| d.message.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };

    for check in checks {
        match check {
            Rv32CheckKind::InlineProgram {
                name,
                program,
                expected_console,
                max_cycles,
            } => {
                match check_cpu_with_budgets(&flat_nl, program, *max_cycles, *max_cycles) {
                    Ok(c) => {
                        total_cycles = total_cycles.saturating_add(c.cycles);
                        let console_ok = expected_console
                            .as_ref()
                            .is_none_or(|exp| c.console == *exp);
                        let passed = c.passed && console_ok;
                        if !passed {
                            all_passed = false;
                            first_failure_cycle.get_or_insert(c.cycles);
                        }
                        let detail = if passed {
                            format!("Passed in {} cycles.", c.cycles)
                        } else if !console_ok {
                            format!(
                                "Expected console {:?}, got {:?}.",
                                expected_console.as_deref().unwrap_or(""),
                                c.console
                            )
                        } else {
                            c.failure_message
                                .unwrap_or_else(|| "Inline RV32 program check failed.".into())
                        };
                        results.push(TestResult {
                            name: name.clone(),
                            passed,
                            failing_cycle: (!passed).then_some(c.cycles),
                            expected: expected_console.clone(),
                            actual: Some(c.console),
                            detail,
                        });
                    }
                    Err(diags) => {
                        all_passed = false;
                        first_failure_cycle.get_or_insert(0);
                        results.push(TestResult {
                            name: name.clone(),
                            passed: false,
                            failing_cycle: Some(0),
                            expected: Some("Valid RV32IM CPU bus".into()),
                            actual: Some("Compile error".into()),
                            detail: format_diags(&diags),
                        });
                    }
                }
            }
            Rv32CheckKind::KitGroups { groups, max_cycles } => {
                for &(group, bin) in test_kit() {
                    if !groups.iter().any(|g| g == group) {
                        continue;
                    }
                    match check_cpu_with_budgets(&flat_nl, bin, *max_cycles, *max_cycles) {
                        Ok(c) => {
                            total_cycles = total_cycles.saturating_add(c.cycles);
                            if !c.passed {
                                all_passed = false;
                                first_failure_cycle.get_or_insert(c.cycles);
                            }
                            let detail = if c.passed {
                                format!("Passed {group} kit group in {} cycles.", c.cycles)
                            } else {
                                c.failure_message.unwrap_or_else(|| {
                                    format!("RV32 kit group '{group}' did not halt with 0.")
                                })
                            };
                            results.push(TestResult {
                                name: format!("rv32_kit_{group}"),
                                passed: c.passed,
                                failing_cycle: (!c.passed).then_some(c.cycles),
                                expected: Some(format!("{group} lockstep match")),
                                actual: Some(if c.passed {
                                    "matched".into()
                                } else {
                                    "diverged".into()
                                }),
                                detail,
                            });
                        }
                        Err(diags) => {
                            all_passed = false;
                            first_failure_cycle.get_or_insert(0);
                            results.push(TestResult {
                                name: format!("rv32_kit_{group}"),
                                passed: false,
                                failing_cycle: Some(0),
                                expected: Some("Valid RV32IM CPU bus".into()),
                                actual: Some("Compile error".into()),
                                detail: format_diags(&diags),
                            });
                        }
                    }
                }
            }
            // Verify runs on the UI thread: a CPU that already failed the kit would only burn the
            // whole boot budget before failing here too.
            Rv32CheckKind::DoomBoot { .. } if !all_passed => {
                results.push(TestResult {
                    name: "doom_boot".into(),
                    passed: false,
                    failing_cycle: None,
                    expected: Some("Doom boots to Z_Init / IWAD prompt with 0 unmapped writes".into()),
                    actual: Some("skipped".into()),
                    detail: "Skipped: fix the failing checks above first.".into(),
                });
            }
            Rv32CheckKind::DoomBoot { max_cycles } => {
                use bitlevel_sim::MemoryBus as _;
                match TurboSim::compile_cpu_with_library(nl, lib) {
                    Ok(mut sim) => {
                        sim.reset_cpu();
                        let mut machine = DoomMachine::new(doom_cartridge());
                        let mut ran = 0u64;
                        while ran < *max_cycles {
                            let step = (*max_cycles - ran).min(100_000);
                            let took = sim.run_cpu(&mut machine, step);
                            ran = ran.saturating_add(took);
                            let console = machine.console();
                            if machine.frames() >= 1
                                || (console.contains("Z_Init")
                                    && console.contains("IWAD file 'doom1.wad' not found!"))
                                || machine.halted().is_some()
                                || took == 0
                            {
                                break;
                            }
                        }
                        total_cycles = total_cycles.saturating_add(ran);
                        let console = machine.console();
                        let unmapped = machine.unmapped_writes();
                        let booted = (machine.frames() >= 1
                            || (console.contains("Z_Init")
                                && console.contains("IWAD file 'doom1.wad' not found!")))
                            && unmapped == 0;
                        if !booted {
                            all_passed = false;
                            first_failure_cycle.get_or_insert(ran);
                        }
                        results.push(TestResult {
                            name: "doom_boot".into(),
                            passed: booted,
                            failing_cycle: (!booted).then_some(ran),
                            expected: Some("Doom boots to Z_Init / IWAD prompt with 0 unmapped writes".into()),
                            actual: Some(if booted {
                                format!("booted in {ran} cycles")
                            } else {
                                format!("stopped after {ran} cycles ({unmapped} unmapped writes)")
                            }),
                            detail: if booted {
                                format!("Doom booted cleanly in {ran} cycles.")
                            } else if unmapped > 0 {
                                format!("Doom startup performed {unmapped} unmapped bus write(s).")
                            } else {
                                format!(
                                    "CPU did not reach Doom startup within {max_cycles} cycles."
                                )
                            },
                        });
                    }
                    Err(diags) => {
                        all_passed = false;
                        first_failure_cycle.get_or_insert(0);
                        results.push(TestResult {
                            name: "doom_boot".into(),
                            passed: false,
                            failing_cycle: Some(0),
                            expected: Some("Valid RV32IM CPU bus".into()),
                            actual: Some("Compile error".into()),
                            detail: format_diags(&diags),
                        });
                    }
                }
            }
        }
    }

    let passed_tests = results.iter().filter(|r| r.passed).count();
    let total_tests = results.len().max(1);
    let passed = all_passed && !results.is_empty();
    let metrics = CellMetrics::estimate_from_netlist(nl);
    let earned_medals = sim_thresholds.compute_medals(passed, &metrics, total_cycles);

    VerificationReport {
        level_id: spec.id.clone(),
        passed,
        total_tests,
        passed_tests,
        total_cycles,
        first_failure_cycle,
        metrics,
        netlist_hash: Some(nl.structural_hash()),
        earned_medals,
        results,
        diagnostics: diagnostics.to_vec(),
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
        SchematicNodeKind::Device(device) => device.geometry(),
        SchematicNodeKind::Editor { .. } => (Vec2::new(480.0, 320.0), Vec::new()),
        SchematicNodeKind::Note { .. } => (Vec2::new(192.0, 96.0), Vec::new()),
        SchematicNodeKind::CustomComponent(comp_ref) => {
            if let Some(def) = library.get(comp_ref) {
                board::custom_component_geometry(def)
            } else {
                (Vec2::new(128.0, 50.0), Vec::new())
            }
        }
    }
}

fn doom_cpu_starter_schematic(
    name: &str,
    ports: &[bitlevel_core::PortDef],
    lib: &ComponentLibrary,
) -> SchematicGraph {
    let mut g = SchematicGraph::new(name);
    let mut in_idx = 0usize;
    let mut out_idx = 0usize;
    for port in ports {
        match port.dir {
            PortDir::Input | PortDir::InOut => {
                let kind = if port.dir == PortDir::InOut {
                    SchematicNodeKind::InOutPort {
                        name: port.name.clone(),
                        width: port.width,
                        pullup: false,
                    }
                } else {
                    SchematicNodeKind::InputPort {
                        name: port.name.clone(),
                        width: port.width,
                        key: None,
                    }
                };
                let (sz, pins) = default_geometry_for_kind(&kind, lib);
                let pos = Vec2::new(544.0, 64.0 + (in_idx as f32) * 80.0);
                g.add_node(&port.name, kind, pos, sz, pins);
                in_idx += 1;
            }
            PortDir::Output => {
                let kind = SchematicNodeKind::OutputPort {
                    name: port.name.clone(),
                    width: port.width,
                };
                let (sz, pins) = default_geometry_for_kind(&kind, lib);
                let pos = Vec2::new(960.0, 64.0 + (out_idx as f32) * 80.0);
                g.add_node(&port.name, kind, pos, sz, pins);
                out_idx += 1;
            }
        }
    }
    g
}

/// Bits shown on a splitter / joiner card in the tray; placing one resizes it to the mission's bus.
pub const TRAY_BUS_BITS: usize = 4;

/// A splitter: one `bits`-wide bus in, one wire per bit out (`y{i}` carries bit `i`).
pub fn splitter_kind(bits: usize) -> SchematicNodeKind {
    SchematicNodeKind::Primitive(CellKind::Split {
        ranges: (0..bits.max(1)).map(|i| (i, i)).collect(),
    })
}

/// A joiner: one wire per bit in, one bus out.
pub fn joiner_kind() -> SchematicNodeKind {
    SchematicNodeKind::Primitive(CellKind::Concat)
}

/// `Some(true)` for a splitter, `Some(false)` for a joiner, `None` for anything else.
pub fn bus_adapter_is_split(kind: &SchematicNodeKind) -> Option<bool> {
    match kind {
        SchematicNodeKind::Primitive(CellKind::Split { .. }) => Some(true),
        SchematicNodeKind::Primitive(CellKind::Concat) => Some(false),
        _ => None,
    }
}

/// Pin layout of a splitter (`split`) or joiner with `bits` bit pins, bit 0 on top.
///
/// Splitter: pin 0 is the bus input `a`, pin `1 + i` is bit `i` (`y{i}`, the engine's slice name).
/// Joiner: pin `i` is bit `i`, the last pin is the bus output `y`. Concat reads its inputs in
/// name order as MSB first, so bit `i` is named `in{bits-1-i:03}`.
pub fn bus_adapter_geometry(split: bool, bits: usize) -> (Vec2, Vec<PinLayout>) {
    const W: f32 = 48.0;
    const ROW: f32 = 16.0;
    let bits = bits.max(1);
    let h = ROW * (bits as f32 + 1.0);
    let bus_y = (h * 0.5 / ROW).round() * ROW;
    let bit_y = |i: usize| ROW * (i as f32 + 1.0);
    let bus = |dir, x| PinLayout {
        name: if split { "a" } else { "y" }.into(),
        dir,
        width: bits,
        offset: Vec2::new(x, bus_y),
    };
    let pins = if split {
        std::iter::once(bus(PortDir::Input, 0.0))
            .chain((0..bits).map(|i| PinLayout {
                name: format!("y{i}"),
                dir: PortDir::Output,
                width: 1,
                offset: Vec2::new(W, bit_y(i)),
            }))
            .collect()
    } else {
        (0..bits)
            .map(|i| PinLayout {
                name: format!("in{:03}", bits - 1 - i),
                dir: PortDir::Input,
                width: 1,
                offset: Vec2::new(0.0, bit_y(i)),
            })
            .chain(std::iter::once(bus(PortDir::Output, W)))
            .collect()
    };
    (Vec2::new(W, h), pins)
}

/// Bit pin index → bit number on a splitter (`split`) or joiner; `None` for the bus pin.
fn adapter_bit_of(split: bool, pin_count: usize, index: usize) -> Option<usize> {
    if split {
        index.checked_sub(1)
    } else {
        (index + 1 < pin_count).then_some(index)
    }
}

/// Hover line for a pin that refuses a wire of the wrong width.
fn needs_width_text(bits: usize) -> &'static str {
    // ponytail: fixed table of the widths the campaign uses; add a row when a mission needs one.
    match bits {
        1 => "Needs a 1-bit wire. Split the bus first",
        2 => "Needs a 2-bit bus",
        3 => "Needs a 3-bit bus",
        4 => "Needs a 4-bit bus",
        7 => "Needs a 7-bit bus",
        8 => "Needs an 8-bit bus",
        16 => "Needs a 16-bit bus",
        _ => "Bus widths must match",
    }
}

fn default_primitive_geometry(kind: &CellKind) -> (Vec2, Vec<PinLayout>) {
    match kind {
        CellKind::Split { ranges } => bus_adapter_geometry(true, ranges.len()),
        CellKind::Concat => bus_adapter_geometry(false, TRAY_BUS_BITS),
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
#[path = "controller_bus_tests.rs"]
mod bus_tests;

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

    #[test]
    fn phase5a_startup_progressive_disclosure_drag_undo_and_hardware_displays() {
        let (mut ctrl, dir) = temp_controller("phase5a_foundation");

        // 1. Canvas-first startup: launches directly into playable Level 1.01 Workbench
        assert_eq!(ctrl.screen, AppScreen::Workbench);
        assert_eq!(ctrl.active_level_id, LevelId::new("1.01"));

        // 2. Progressive disclosure on Level 1.01: ONLY NAND in dock, no Code/Wave/ASIC clutter
        let dock = ctrl.unlocked_dock_kinds();
        assert_eq!(dock, vec![SchematicNodeKind::Primitive(CellKind::Nand)]);
        assert!(!ctrl.is_code_unlocked());
        assert!(!ctrl.is_waveform_unlocked());
        assert!(!ctrl.is_asic_unlocked());

        // 3. place_component_at, single-snapshot drag undo, delete_wire, delete_nodes
        let n1 = ctrl.place_component_at(
            SchematicNodeKind::Primitive(CellKind::Nand),
            Vec2::new(192.0, 96.0),
        );
        let n2 = ctrl.place_component_at(
            SchematicNodeKind::Primitive(CellKind::Nand),
            Vec2::new(320.0, 96.0),
        );
        let wid = ctrl
            .connect_pins(PinId { node: n1, index: 2 }, PinId { node: n2, index: 0 })
            .expect("wire connected");

        let undo_before_drag = ctrl.undo_stack.len();
        ctrl.begin_drag_snapshot();
        ctrl.move_node_live(n1, Vec2::new(208.0, 96.0));
        ctrl.move_node_live(n1, Vec2::new(224.0, 112.0));
        ctrl.move_node_live(n1, Vec2::new(240.0, 128.0));
        assert_eq!(
            ctrl.undo_stack.len(),
            undo_before_drag + 1,
            "Multi-step drag must collapse into a single undo snapshot"
        );
        assert_eq!(
            ctrl.schematic.node(n1).unwrap().position,
            Vec2::new(240.0, 128.0)
        );
        ctrl.undo();
        assert_eq!(
            ctrl.schematic.node(n1).unwrap().position,
            Vec2::new(192.0, 96.0)
        );

        assert!(ctrl.delete_wire(wid));
        assert!(!ctrl.schematic.wires.iter().any(|w| w.id == wid));
        assert_eq!(ctrl.delete_nodes(&[n1, n2]), 2);

        // 4. Interactive truth-table preview row & live evaluation
        let evals = ctrl.evaluate_truth_table_live();
        assert!(!evals.is_empty(), "Level 1.01 must expose live truth table rows");
        ctrl.apply_truth_table_row(0);
        assert_eq!(ctrl.hardware_displays.truth_table_preview_row, Some(0));

        // 5. Tier 6 UART CRT & progressive unlock verification
        ctrl.select_level(LevelId::new("6.07"));
        assert!(ctrl.is_code_unlocked());
        assert!(ctrl.is_waveform_unlocked());
        assert!(ctrl.is_asic_unlocked());
        ctrl.active_tab = EditorTab::BitPioAsm;
        ctrl.active_protocol_hint = ProtocolKind::Uart;
        ctrl.pio_tx_bytes = vec![0x48, 0x69]; // "Hi"
        ctrl.pio_source = bitpio_firmware::UART_TX.to_string();
        ctrl.compile_code();
        ctrl.run_cycles(300);
        assert_eq!(ctrl.hardware_displays.serial_crt, "Hi");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn phase6_verilog_hw_mode_forced_tier3_replay_tier1_debounce_hazard_and_studio() {
        let (mut ctrl, dir) = temp_controller("phase6_vhw");

        // 1. Tier 1 Replay-in-Verilog: 1.01 unlocks VerilogHw immediately
        ctrl.select_level(LevelId::new("1.01"));
        assert_eq!(ctrl.bench_mode, BenchMode::Build);
        let modes_101 = ctrl.allowed_bench_modes();
        assert!(modes_101.contains(&(BenchMode::Build, None)));
        assert!(modes_101.contains(&(BenchMode::VerilogHw, None)));
        assert!(modes_101
            .iter()
            .any(|(m, lock)| *m == BenchMode::Firmware && lock.is_some()));

        ctrl.set_bench_mode(BenchMode::VerilogHw);
        assert_eq!(ctrl.bench_mode, BenchMode::VerilogHw);
        assert!(!ctrl.board_is_editable());
        ctrl.set_code_for_tab(
            EditorTab::Verilog,
            "module launch_interlock(input a, input b, output y);\n  assign y = ~(a & b);\nendmodule\n"
                .into(),
        );
        assert!(ctrl.verilog_dirty_at.is_some());
        // Simulate debounce expiry
        ctrl.verilog_dirty_at = Some(Instant::now() - Duration::from_millis(400));
        assert!(ctrl.poll_debounced_compile());
        assert!(ctrl.synth_error.is_none());
        let (node_a, node_b) = {
            let layout = ctrl.synth_layout.as_ref().expect("synth_layout populated");
            assert!(layout.graph.nodes.len() >= 4);
            assert!(!layout.nodes_for_line(2).is_empty());
            (layout.port_to_node["a"], layout.port_to_node["b"])
        };

        // Bidirectional line <-> node highlight sync
        ctrl.set_highlighted_verilog_line(Some(2));
        assert!(!ctrl.highlighted_synth_nodes.is_empty());
        ctrl.selected_node = Some(ctrl.highlighted_synth_nodes[0]);
        assert_eq!(ctrl.selected_node_verilog_line(), Some(2));

        // Interactive input rocker works on the synthesized board graph
        ctrl.toggle_input_pin(node_a);
        assert_eq!(ctrl.input_value("a").and_then(|v| v.to_u64()), Some(1));
        assert_eq!(ctrl.output_value("y").and_then(|v| v.to_u64()), Some(1));
        ctrl.toggle_input_pin(node_b);
        assert_eq!(ctrl.output_value("y").and_then(|v| v.to_u64()), Some(0));

        // Verify passes on synthesized Verilog for Tier 1 level 1.01
        let report = ctrl.verify_current_level();
        assert!(report.passed, "1.01 Replay-in-Verilog should pass: {report:?}");

        // Break syntax -> synth_error populated AND last good synth_layout stays visible
        ctrl.set_code_for_tab(
            EditorTab::Verilog,
            "module launch_interlock(input a, input b, output y);\n  assign y = ~(a & b)\nendmodule\n"
                .into(),
        );
        ctrl.verilog_dirty_at = Some(Instant::now() - Duration::from_millis(400));
        assert!(ctrl.poll_debounced_compile());
        assert!(
            ctrl.synth_error
                .as_deref()
                .is_some_and(|e| e.starts_with("SYNTH HALTED")),
            "expected SYNTH HALTED banner, got {:?}",
            ctrl.synth_error
        );
        assert!(
            ctrl.synth_layout.is_some(),
            "last good schematic must stay visible under hazard bar"
        );

        // 2. Forced-Verilog Tier 3 level (3.01): starts in VerilogHw and locks Build
        ctrl.select_level(LevelId::new("3.01"));
        assert_eq!(ctrl.bench_mode, BenchMode::VerilogHw);
        let modes_301 = ctrl.allowed_bench_modes();
        assert!(modes_301
            .iter()
            .any(|(m, lock)| *m == BenchMode::Build && lock.is_some()));
        assert!(modes_301.contains(&(BenchMode::VerilogHw, None)));
        ctrl.set_bench_mode(BenchMode::Build);
        assert_eq!(
            ctrl.bench_mode,
            BenchMode::VerilogHw,
            "locked Build mode must not override forced-Verilog mission"
        );

        // 3. Verilog Studio sandbox: opens directly in VerilogHw with live hardware & displays
        ctrl.select_verilog_studio();
        assert_eq!(ctrl.screen, AppScreen::Sandbox);
        assert_eq!(ctrl.bench_mode, BenchMode::VerilogHw);
        assert!(ctrl.synth_error.is_none());
        assert!(ctrl.synth_layout.is_some());
        ctrl.set_input_value("sw", LogicVec::from_u64(0x23, 8));
        ctrl.set_input_value("btn", LogicVec::from_u64(0x05, 4));
        assert_eq!(ctrl.hardware_displays.seven_seg_value, Some(0x28));
        assert!(ctrl.hardware_displays.pixel_fb_dirty);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn doom_sandbox_synthesizes_the_reference_cpu_word_level() {
        let (mut ctrl, dir) = temp_controller("doom");
        ctrl.select_sandbox(4);
        assert!(ctrl.is_doom_sandbox());
        assert!(ctrl.netlist.is_some(), "starter: {:?}", ctrl.synth_error);
        // The starter module is not a CPU yet: the kit check says so once, in plain words.
        let (starter, _) = ctrl.doom_cpu().expect("starter builds");
        let err = crate::system_board::run_kit(&starter).err().expect("starter rejected");
        assert!(err.contains("never changes imem_addr"), "{err}");

        // `--sandbox 4 --solved`: the reference CPU reaches the board and passes the kit.
        ctrl.load_reference_solution();
        assert!(ctrl.verilog_source.contains("module rv32_core"));
        assert!(ctrl.synth_error.is_none(), "{:?}", ctrl.synth_error);
        assert!(ctrl.synth_layout.is_some(), "the CPU is drawn on the board");
        assert_eq!(ctrl.bench_mode, BenchMode::VerilogHw);
        ctrl.set_bench_mode(BenchMode::Firmware); // locked here: stays hardware
        assert_eq!(ctrl.bench_mode, BenchMode::VerilogHw);
        ctrl.active_tab = EditorTab::Schematic; // e.g. after ⌘B; in VerilogHw the Doom CPU still comes from Verilog
        ctrl.sync_and_simulate();
        let (nl, _) = ctrl.doom_cpu().expect("reference CPU netlist");
        let (_, alu) = bitlevel_sim::rv32_kit::test_kit()[0];
        let check = bitlevel_sim::check_cpu(&nl, alu, 2_000_000).unwrap();
        assert!(check.passed, "{:?}", check.divergence);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bound_key_drives_input() {
        let (mut c, dir) = temp_controller("bound_key");
        c.select_sandbox(0);
        c.set_bench_mode(BenchMode::Build);
        c.place_component_at(
            SchematicNodeKind::InputPort { name: "go".into(), width: 1, key: Some("space".into()) },
            Vec2::new(40.0, 80.0),
        );
        let go = c.board_graph().nodes.iter().find_map(|n| match &n.kind { SchematicNodeKind::InputPort { name, key: Some(_), .. } => Some(name.clone()), _ => None }).unwrap();
        let on = LogicVec::from_u64(1, 1);
        let off = LogicVec::from_u64(0, 1);
        assert!(!c.key_event("x", true));
        assert_eq!(c.input_value(&go), Some(off.clone()));
        assert!(c.key_event("space", true));
        assert_eq!(c.input_value(&go), Some(on.clone()));
        c.key_event("space", false);
        assert_eq!(c.input_value(&go), Some(off.clone()));
        c.key_event("space", true);
        c.release_bound_keys();
        assert_eq!(c.input_value(&go), Some(off));
        let _ = fs::remove_dir_all(&dir);
    }

    fn device(d: DeviceKind) -> SchematicNodeKind {
        SchematicNodeKind::Device(d)
    }

    fn pin_of(c: &GameController, node: NodeId, name: &str) -> PinId {
        let n = c.schematic.node(node).unwrap();
        let index = n.pins.iter().position(|p| p.name == name).unwrap() as u16;
        PinId { node, index }
    }

    #[test]
    fn keyboard_node_drives_its_net() {
        let (mut c, dir) = temp_controller("kbd_net");
        c.select_sandbox(0);
        let kbd = c.place_component_at(device(DeviceKind::Keyboard { base: 0 }), Vec2::new(40.0, 80.0));
        let key = pin_of(&c, kbd, "key");
        let net = |c: &GameController| c.live_pin_value(key).and_then(|v| v.to_u64());
        assert_eq!(net(&c), Some(0));
        // Keys go to a Keyboard only while it is selected.
        c.clear_selection();
        assert!(!c.key_event("a", true));
        c.click_node(kbd, false);
        assert!(c.key_event("a", true));
        assert_eq!(net(&c), Some(97));
        assert!(c.key_event("b", true));
        assert_eq!(net(&c), Some(98));
        assert!(c.key_event("b", false));
        assert_eq!(net(&c), Some(0));
        assert!(!c.key_event("shift", true));
        c.key_event("c", true);
        c.release_bound_keys();
        assert_eq!(net(&c), Some(0));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn terminal_node_collects_characters() {
        let (mut c, dir) = temp_controller("terminal");
        c.select_sandbox(0);
        let kbd = c.place_component_at(device(DeviceKind::Keyboard { base: 0 }), Vec2::new(40.0, 80.0));
        let term = c.place_component_at(device(DeviceKind::Terminal { base: 0 }), Vec2::new(320.0, 80.0));
        let we = c.place_component_at(
            SchematicNodeKind::InputPort { name: "we".into(), width: 1, key: None },
            Vec2::new(40.0, 320.0),
        );
        c.connect_pins(pin_of(&c, kbd, "key"), pin_of(&c, term, "data")).unwrap();
        c.connect_pins(PinId { node: we, index: 0 }, pin_of(&c, term, "we")).unwrap();
        c.click_node(kbd, false);
        c.key_event("a", true);
        c.step_clock();
        assert_eq!(c.terminal_text(term), "", "we is 0: nothing prints");
        c.toggle_input_pin(we);
        c.step_clock();
        c.step_clock();
        assert_eq!(c.terminal_text(term), "aa");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bus_devices_need_a_cpu_bus() {
        let (mut c, dir) = temp_controller("bus_devices");
        c.select_sandbox(0);
        let e40 = |c: &GameController| c.diagnostics.iter().filter(|d| d.code == "SCH-E40").count();
        c.place_component_at(device(DeviceKind::Screen { base: 0x2000_0000, flip: 0x3000_000C }), Vec2::new(320.0, 80.0));
        assert_eq!(e40(&c), 1);
        let msg = &c.diagnostics.iter().find(|d| d.code == "SCH-E40").unwrap().message;
        assert_eq!(msg, "Connect this part to a CPU's memory bus");
        // Keyboard and Terminal work on gates: no bus needed.
        c.place_component_at(device(DeviceKind::Keyboard { base: 0 }), Vec2::new(40.0, 300.0));
        assert_eq!(e40(&c), 1);
        let hub = c.place_component_at(device(DeviceKind::MemoryBus), Vec2::new(40.0, 500.0));
        assert_eq!(e40(&c), 2, "an unwired hub has no CPU either");
        let addr = c.place_component_at(
            SchematicNodeKind::InputPort { name: "addr".into(), width: 32, key: None },
            Vec2::new(-200.0, 500.0),
        );
        c.connect_pins(PinId { node: addr, index: 0 }, pin_of(&c, hub, "dmem_addr")).unwrap();
        assert_eq!(e40(&c), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn selection_rules() {
        let (mut c, dir) = temp_controller("selection");
        c.select_sandbox(0);
        let a = c.place_component_at(SchematicNodeKind::Primitive(CellKind::Nand), Vec2::new(2000.0, 2000.0));
        let b = c.place_component_at(SchematicNodeKind::Primitive(CellKind::Nand), Vec2::new(2200.0, 2000.0));
        let far = c.place_component_at(SchematicNodeKind::Primitive(CellKind::Nand), Vec2::new(2800.0, 2800.0));
        let set = |ids: &[NodeId]| ids.iter().copied().collect::<BTreeSet<_>>();

        c.click_node(a, false);
        assert_eq!(c.selected, set(&[a]));
        c.click_node(b, false);
        assert_eq!(c.selected, set(&[b]), "a plain click selects one");
        c.click_node(a, true);
        assert_eq!(c.selected, set(&[a, b]), "Shift-click adds");
        c.click_node(b, true);
        assert_eq!(c.selected, set(&[a]), "Shift-click again removes");

        c.box_select(Vec2::new(1980.0, 1980.0), Vec2::new(2400.0, 2100.0), false);
        assert_eq!(c.selected, set(&[a, b]), "box picks the nodes inside");
        c.delete_selected();
        assert!(c.schematic.node(a).is_none() && c.schematic.node(b).is_none());
        assert!(c.schematic.node(far).is_some());
        assert!(c.selected.is_empty());

        c.click_node(far, false);
        c.clear_selection();
        assert!(c.selected.is_empty() && c.selected_node.is_none(), "Esc clears");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn properties_card_only_for_nodes_with_settings() {
        let (mut c, dir) = temp_controller("properties_card");
        c.select_sandbox(0);
        let gate = c.place_component_at(SchematicNodeKind::Primitive(CellKind::Nand), Vec2::new(0.0, 0.0));
        let cart = c.place_component_at(
            device(DeviceKind::Cartridge { base: 0x1000_0000, size_reg: 0x3000_0010 }),
            Vec2::new(300.0, 0.0),
        );
        let switch = c.place_component_at(
            SchematicNodeKind::InputPort { name: "s".into(), width: 1, key: None },
            Vec2::new(0.0, 200.0),
        );
        let note = c.place_component_at(note_kind(), Vec2::new(300.0, 300.0));
        c.click_node(gate, false);
        assert_eq!(c.properties_card(), None);
        c.click_node(cart, false);
        assert_eq!(c.properties_card(), Some(cart));
        c.click_node(switch, false);
        assert_eq!(c.properties_card(), Some(switch), "1-bit inputs can bind a key");
        c.click_node(note, false);
        assert_eq!(c.properties_card(), None);
        let kbd = c.place_component_at(device(DeviceKind::Keyboard { base: 0 }), Vec2::new(0.0, 400.0));
        c.click_node(kbd, false);
        assert_eq!(c.properties_card(), None, "a Keyboard on gates has no address");
        c.click_node(cart, false);
        c.click_node(gate, true);
        assert_eq!(c.properties_card(), None, "no card for a multi-selection");

        c.click_node(cart, false);
        c.set_device_base(cart, 0x4000_0000);
        c.set_cartridge_size_reg(cart, 0x4100_0000);
        assert_eq!(
            c.schematic.node(cart).unwrap().kind,
            device(DeviceKind::Cartridge { base: 0x4000_0000, size_reg: 0x4100_0000 })
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn keyboard_in_a_group_leaves_keys_to_the_board() {
        let (mut c, dir) = temp_controller("kbd_group");
        c.select_sandbox(0);
        let kbd = c.place_component_at(device(DeviceKind::Keyboard { base: 0 }), Vec2::new(2000.0, 2000.0));
        let gate = c.place_component_at(SchematicNodeKind::Primitive(CellKind::Nand), Vec2::new(2300.0, 2000.0));
        c.box_select(Vec2::new(1990.0, 1990.0), Vec2::new(2400.0, 2100.0), false);
        assert_eq!(c.selected.len(), 2);
        assert!(!c.key_event("a", true), "a group selection doesn't type");
        assert!(!c.key_event("backspace", true), "Delete belongs to the board");
        c.delete_selected();
        assert!(c.schematic.node(kbd).is_none() && c.schematic.node(gate).is_none());
        // Alone, a Keyboard still leaves Backspace to the board.
        let kbd = c.place_component_at(device(DeviceKind::Keyboard { base: 0 }), Vec2::new(2000.0, 2000.0));
        c.click_node(kbd, false);
        assert!(!c.key_event("backspace", true));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_properties_card_on_synthesized_hardware() {
        let (mut c, dir) = temp_controller("card_vhw");
        let first = |c: &GameController, is: fn(&SchematicNodeKind) -> bool| {
            c.board_graph().nodes.iter().find(|n| is(&n.kind)).map(|n| n.id)
        };
        c.select_verilog_studio();
        assert_eq!(c.bench_mode, BenchMode::VerilogHw);
        let input = first(&c, |k| matches!(k, SchematicNodeKind::InputPort { width: 1, .. }))
            .expect("the studio starter has a 1-bit input");
        c.click_node(input, false);
        assert_eq!(c.properties_card(), None, "clk is the machine's");
        let gate = first(&c, |k| matches!(k, SchematicNodeKind::Primitive(_))).expect("a gate");
        c.click_node(gate, false);
        assert_eq!(c.properties_card(), None, "synthesized gates have no settings");

        // The player's own 1-bit input in a sandbox can take a key.
        let code = c.verilog_source.replacen("  input clk,", "  input go,\n  input clk,", 1);
        assert_ne!(code, c.verilog_source);
        c.set_code_for_tab(EditorTab::Verilog, code);
        c.verilog_dirty_at = Some(Instant::now() - Duration::from_secs(1));
        assert!(c.poll_debounced_compile());
        let go = first(&c, |k| matches!(k, SchematicNodeKind::InputPort { name, .. } if name == "go"))
            .expect("go drawn");
        c.click_node(go, false);
        assert_eq!(c.properties_card(), Some(go));

        // A mission's synthesized ports are the mission's: no card, no binding.
        c.select_level(LevelId::new("1.01"));
        c.set_bench_mode(BenchMode::VerilogHw);
        let a = first(&c, |k| matches!(k, SchematicNodeKind::InputPort { name, width: 1, .. } if name == "a"))
            .expect("mission input a");
        c.click_node(a, false);
        assert_eq!(c.properties_card(), None);
        c.set_input_key(a, Some("space".into()));
        assert!(c.port_keys.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_edits_are_undoable_one_step_per_field() {
        let (mut c, dir) = temp_controller("settings_undo");
        c.select_sandbox(0);
        let scr = c.place_component_at(device(DeviceKind::Screen { base: 0x2000_0000, flip: 0x3000_000C }), Vec2::new(0.0, 0.0));
        let base_of = |c: &GameController| match &c.schematic.node(scr).unwrap().kind {
            SchematicNodeKind::Device(d) => d.base(),
            _ => None,
        };
        let steps = c.undo_stack.len();
        // Typing an address: every parsable keystroke applies, all in one undo step.
        c.set_device_base(scr, 0x4);
        c.set_device_base(scr, 0x40);
        c.set_device_base(scr, 0x4000_0000);
        assert_eq!(c.undo_stack.len(), steps + 1);
        c.set_device_base(scr, 0x4000_0000);
        assert_eq!(c.undo_stack.len(), steps + 1, "no step when nothing changes");
        c.undo();
        assert_eq!(base_of(&c), Some(0x2000_0000));

        let sw = c.place_component_at(
            SchematicNodeKind::InputPort { name: "s".into(), width: 1, key: None },
            Vec2::new(0.0, 300.0),
        );
        let steps = c.undo_stack.len();
        c.set_input_key(sw, Some("space".into()));
        c.set_input_key(sw, Some("x".into()));
        assert_eq!(c.undo_stack.len(), steps + 2, "each binding is its own step");
        c.undo();
        assert!(matches!(&c.schematic.node(sw).unwrap().kind, SchematicNodeKind::InputPort { key: Some(k), .. } if k == "space"));

        let note = c.place_component_at(note_kind(), Vec2::new(300.0, 300.0));
        let steps = c.undo_stack.len();
        c.end_setting_edit();
        c.set_note_text(note, String::new());
        assert_eq!(c.undo_stack.len(), steps, "opening a note without typing adds no step");
        c.set_note_text(note, "h".into());
        c.set_note_text(note, "hi".into());
        assert_eq!(c.undo_stack.len(), steps + 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn editor_node_replaces_only_the_verilog_panel() {
        let (mut c, dir) = temp_controller("editor_panel");
        c.select_sandbox(0);
        assert!(!c.editor_node_hosts_code());
        c.place_component_at(SchematicNodeKind::Editor { language: EditorLanguage::Verilog }, Vec2::new(0.0, 0.0));
        assert!(c.editor_node_hosts_code());
        c.active_tab = EditorTab::Bl16Asm;
        assert!(!c.editor_node_hosts_code(), "assembly keeps its panel");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn notes_are_ignored_by_compile() {
        let (mut c, dir) = temp_controller("notes_compile");
        c.select_sandbox(0);
        let a = c.place_component_at(
            SchematicNodeKind::InputPort { name: "a".into(), width: 1, key: None },
            Vec2::new(0.0, 0.0),
        );
        let n = c.place_component_at(SchematicNodeKind::Primitive(CellKind::Not), Vec2::new(160.0, 0.0));
        c.connect_pins(PinId { node: a, index: 0 }, PinId { node: n, index: 0 }).unwrap();
        let lib = c.build_component_library();
        let before = compile_schematic(&c.schematic, &lib).netlist.structural_hash();
        let note = c.place_component_at(note_kind(), Vec2::new(0.0, 200.0));
        c.set_note_text(note, "this NOT makes the lamp blink".into());
        let after = compile_schematic(&c.schematic, &lib);
        assert_eq!(after.netlist.structural_hash(), before);
        assert!(after.diagnostics.iter().all(|d| !d.message.contains("NOTE")));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_round_trips_between_players_with_custom_ic_and_code() {
        let (mut src, src_dir) = temp_controller("project_src");
        src.select_sandbox(0);
        src.set_bench_mode(BenchMode::Build);
        let a = src.place_component_at(
            SchematicNodeKind::InputPort { name: "a".into(), width: 1, key: None },
            Vec2::new(40.0, 80.0),
        );
        let nand = src.place_component(
            SchematicNodeKind::Primitive(CellKind::Nand),
            "U1",
            Vec2::new(200.0, 80.0),
        );
        let y = src.place_component_at(
            SchematicNodeKind::OutputPort { name: "y".into(), width: 1 },
            Vec2::new(360.0, 80.0),
        );
        src.connect_pins(PinId { node: a, index: 0 }, PinId { node: nand, index: 0 });
        src.connect_pins(PinId { node: a, index: 0 }, PinId { node: nand, index: 1 });
        src.connect_pins(PinId { node: nand, index: 2 }, PinId { node: y, index: 0 });
        let ic = src.package_custom_ic("My not").expect("package IC");
        src.place_component_at(SchematicNodeKind::CustomComponent(ic.clone()), Vec2::new(400.0, 240.0));
        src.set_code_for_tab(EditorTab::Bl16Asm, "HALT\n".into());
        src.set_code_for_tab(EditorTab::TinyC, "int main() { return 0; }\n".into());
        assert!(src.has_unsaved_changes());

        let project = src.export_project("My board");
        assert_eq!(project.custom_ics.len(), 1);
        let json = project.to_json();

        let (mut dst, dst_dir) = temp_controller("project_dst");
        dst.select_level(LevelId::new("1.02"));
        dst.import_project(ProjectFile::from_json(&json).expect("valid project"));
        assert_eq!(dst.screen, AppScreen::Sandbox);
        assert_eq!(dst.schematic.nodes.len(), src.schematic.nodes.len());
        assert_eq!(dst.schematic.wires.len(), src.schematic.wires.len());
        assert_eq!(dst.asm_source, "HALT\n");
        assert_eq!(dst.tiny_c_source, src.tiny_c_source);
        assert_eq!(dst.verilog_source, src.verilog_source);
        assert!(dst.save_bundle.user_components.get(&ic).is_some());
        assert_eq!(dst.project_title.as_deref(), Some("My board"));
        assert!(!dst.has_unsaved_changes());

        let _ = fs::remove_dir_all(&src_dir);
        let _ = fs::remove_dir_all(&dst_dir);
    }

    #[test]
    fn tier7_missions_and_fast_track_load_and_verify_in_controller() {
        let (mut ctrl, dir) = temp_controller("tier7_ui");

        let summary = ctrl.campaign_summary();
        let t7 = summary
            .tiers
            .iter()
            .find(|t| t.tier == TierId::Tier7Machine32)
            .expect("Tier 7 present in campaign summary");
        assert_eq!(t7.total_levels, 11);
        assert_ne!(
            crate::theme::tier_color(TierId::Tier7Machine32),
            crate::theme::tier_color(TierId::Tier6ProtocolAsic)
        );

        let ids = [
            "7.01", "7.02", "7.03", "7.04", "7.05", "7.06", "7.07", "7.08", "7.09", "7.10",
            "T7-SKIP",
        ];
        for id in ids {
            ctrl.select_level(LevelId::new(id));
            let spec = ctrl.active_level().expect("active level");
            assert_eq!(spec.tier, TierId::Tier7Machine32);
            assert!(
                ctrl.allowed_bench_modes()
                    .iter()
                    .any(|(m, lock)| *m == BenchMode::Firmware && lock.is_some()),
                "Firmware mode should be locked on {id}"
            );
            if id != "T7-SKIP" {
                assert!(
                    ctrl.allowed_bench_modes()
                        .contains(&(BenchMode::Build, None)),
                    "Build mode should be unlocked on {id} per allowed_modes"
                );
            }
        }

        // Verify `verify_rv32_checks` flattens `CustomInst` cells when verifying a schematic CPU.
        ctrl.select_level(LevelId::new("7.04"));
        ctrl.set_bench_mode(BenchMode::Build);
        assert_eq!(ctrl.bench_mode, BenchMode::Build);
        ctrl.load_reference_solution();
        let ref_synth = synthesize_verilog_with_options(
            "rv32_core",
            &ctrl.verilog_source,
            SynthOptions {
                lower_arithmetic_to_gates: false,
                run_linter: true,
            },
        );
        let core_nl = ref_synth.netlist.expect("reference core netlist");
        let core_def = CustomComponentDef {
            component_ref: ComponentRef::new("WrapCore", 1),
            display_name: "WrapCore".into(),
            description: "Wrapped RV32IM core".into(),
            is_reference_library: false,
            ports: core_nl.ports.clone(),
            metrics: Default::default(),
            netlist: core_nl,
            schematic: None,
        };
        let wrap_ref = ctrl.save_bundle.user_components.publish_version(core_def);
        ctrl.refresh_component_library();
        let lib = ctrl.build_component_library();
        let mut wrap_nl = Netlist::new("rv32_top");
        let mut ins = BTreeMap::new();
        let mut outs = BTreeMap::new();
        for p in &ctrl.active_level().unwrap().ports {
            let nid = wrap_nl.add_net(&p.name, p.width);
            wrap_nl.ports.push(p.clone());
            wrap_nl.port_nets.insert(p.name.clone(), nid);
            if p.dir == PortDir::Output {
                outs.insert(p.name.clone(), nid);
            } else {
                ins.insert(p.name.clone(), nid);
            }
        }
        wrap_nl.add_cell(
            "u_core",
            CellKind::CustomInst {
                component_id: wrap_ref.id.0,
                version: wrap_ref.version,
            },
            1,
            ins,
            outs,
        );
        let spec_704 = ctrl.active_level().unwrap().clone();
        if let VerificationSpec::Rv32Core { checks } = &spec_704.verification_spec {
            let rep = verify_rv32_checks(
                &spec_704,
                &wrap_nl,
                &lib,
                checks,
                MedalThresholds::default(),
                &[],
            );
            assert!(rep.passed, "CustomInst 7.04 failed: {:#?}", rep.results);
        } else {
            panic!("expected Rv32Core spec on 7.04");
        }

        // Reference solutions for VerilogRtl (7.01, 7.07 mul/div) and Rv32Core (7.04, 7.10 Doom)
        // synthesize word-level and pass `verify_current_level()` cleanly through GameController.
        for id in ["7.01", "7.04", "7.07", "7.10"] {
            ctrl.select_level(LevelId::new(id));
            let starter_hash = ctrl.verilog_source_hash();
            ctrl.load_reference_solution();
            assert_ne!(
                ctrl.verilog_source_hash(),
                starter_hash,
                "verilog_source_hash must update when load_reference_solution updates verilog_source on {id}"
            );
            assert!(
                ctrl.synth_error.is_none(),
                "{id} synth_error: {:?}",
                ctrl.synth_error
            );
            let report = ctrl.verify_current_level();
            assert!(
                report.passed,
                "{id} failed verify_current_level: {:#?}",
                report.results
            );
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn board_revision_is_constant_across_sim_ticks_and_inputs() {
        let (mut ctrl, dir) = temp_controller("board_rev_stability");
        ctrl.select_level(LevelId::new("2.01"));
        let rev0 = ctrl.board_revision();
        let sim0 = ctrl.sim_revision();

        ctrl.set_input_value("d", LogicVec::from_u64(1, 1));
        assert_eq!(ctrl.board_revision(), rev0, "set_input_value must not bust geometry caches");
        assert!(ctrl.sim_revision() > sim0);

        let sim1 = ctrl.sim_revision();
        ctrl.step_clock();
        assert_eq!(ctrl.board_revision(), rev0, "step_clock must not bust geometry caches");
        assert!(ctrl.sim_revision() > sim1);

        let sim2 = ctrl.sim_revision();
        ctrl.run_cycles(4);
        assert_eq!(ctrl.board_revision(), rev0, "run_cycles must not bust geometry caches");
        assert!(ctrl.sim_revision() > sim2);

        ctrl.scrub_to_cycle(Some(1));
        assert_eq!(ctrl.board_revision(), rev0);
        assert_eq!(ctrl.verilog_source_hash(), ctrl.verilog_source_hash());
        let _ = fs::remove_dir_all(&dir);
    }
}
