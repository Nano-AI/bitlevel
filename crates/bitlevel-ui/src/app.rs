//! Root GPUI application view (`BitLevelApp`): 52px top bar, 200px parts tray, the board (full
//! width; the mission's machine lives on it), optional code editor, the compact truth-table strip,
//! and floating overlays (`Payoff`, `Brief`, `Map`, `Waveform`, `AsicDie`, `Inspector`, toast).

use crate::asic_floorplan;
use crate::campaign_map;
use crate::coachmarks;
use crate::guide_steps;
use crate::code_editor;
use crate::controller::{AppScreen, BenchMode, EditorTab, GameController};
use crate::external_editor::ExternalEditorBridge;
use crate::inspector_panel;
use crate::materials::{self, Elevation, PlateKind};
use crate::mission_bar;
use crate::parts_bay::{self, PartCategory};
use crate::payoff;
use crate::project_file::{self, ProjectFile};
use crate::tech_tree;
use crate::theme;
use crate::truth_table_strip;
use crate::vim_editor::VimState;
use crate::waveform_view;
use bitlevel_core::{DeviceKind, LevelId, LevelMode, NodeId, SchematicNodeKind, TierId};
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::input::EditorState;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::path::{Path, PathBuf};
use std::time::Duration;

gpui_kit::actions!(
    bitlevel,
    [
        VerifyLevel,
        ViewCampaignTree,
        ViewWorkbench,
        ViewAsicDie,
        SelectModeBuild,
        SelectModeVerilogHw,
        SelectModeFirmware,
        ToggleCodeSplit,
        ToggleWaveform,
        ToggleGuide,
        ToggleInspector,
        OpenExternalEditor,
        QuitApp,
        SaveProject,
        OpenProject,
        CopyShareCode,
        PasteShareCode,
        ToggleFullscreen,
        ToggleWindowFullscreen,
    ]
);

/// Register native macOS / cross-platform command shortcuts for BitLevel.
pub fn register_keybindings(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-enter", VerifyLevel, Some("BitLevelApp")),
        KeyBinding::new("ctrl-enter", VerifyLevel, Some("BitLevelApp")),
        KeyBinding::new("cmd-m", ViewCampaignTree, Some("BitLevelApp")),
        KeyBinding::new("cmd-1", SelectModeBuild, Some("BitLevelApp")),
        KeyBinding::new("cmd-2", SelectModeVerilogHw, Some("BitLevelApp")),
        KeyBinding::new("cmd-3", SelectModeFirmware, Some("BitLevelApp")),
        KeyBinding::new("cmd-b", ToggleCodeSplit, Some("BitLevelApp")),
        KeyBinding::new("cmd-k", ToggleCodeSplit, Some("BitLevelApp")),
        KeyBinding::new("cmd-w", ToggleWaveform, Some("BitLevelApp")),
        KeyBinding::new("cmd-/", ToggleGuide, Some("BitLevelApp")),
        KeyBinding::new("cmd-d", ViewAsicDie, Some("BitLevelApp")),
        KeyBinding::new("cmd-i", ToggleInspector, Some("BitLevelApp")),
        KeyBinding::new("cmd-e", OpenExternalEditor, Some("BitLevelApp")),
        KeyBinding::new("cmd-q", QuitApp, Some("BitLevelApp")),
        KeyBinding::new("cmd-s", SaveProject, Some("BitLevelApp")),
        KeyBinding::new("cmd-o", OpenProject, Some("BitLevelApp")),
        KeyBinding::new("cmd-shift-c", CopyShareCode, Some("BitLevelApp")),
        KeyBinding::new("cmd-shift-v", PasteShareCode, Some("BitLevelApp")),
        KeyBinding::new("cmd-shift-f", ToggleFullscreen, Some("BitLevelApp")),
        KeyBinding::new("cmd-ctrl-f", ToggleWindowFullscreen, Some("BitLevelApp")),
        KeyBinding::new("f11", ToggleWindowFullscreen, Some("BitLevelApp")),
    ]);
}

/// Any panel, modal, or board node that can expand to fill 100% of the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FullscreenTarget {
    Board,
    Node(NodeId),
    CodeEditor,
    Waveform,
    Inspector,
    Lesson,
    CampaignMap,
}

/// Optional CLI launch view target (`--view <campaign|workbench|asic>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchView {
    Campaign,
    Workbench,
    Asic,
}

/// Optional CLI launch configuration parsed from `std::env::args()`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchConfig {
    pub level_id: Option<LevelId>,
    pub initial_view: Option<LaunchView>,
    pub sandbox_idx: Option<usize>,
    /// `--solved`: open the level with its worked reference solution loaded (demos, screenshots).
    pub solved: bool,
}

impl LaunchConfig {
    /// Parse `--level <id>`, `--view <campaign|workbench|asic>`, `--sandbox <0..4>` (4 = Run
    /// Doom) and `--solved`.
    pub fn from_args<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut cfg = Self::default();
        let mut iter = args.into_iter().map(|s| s.as_ref().to_string());
        while let Some(arg) = iter.next() {
            if let Some(val) = arg.strip_prefix("--level=") {
                if !val.trim().is_empty() {
                    cfg.level_id = Some(LevelId::new(val.trim()));
                }
            } else if arg == "--level" {
                if let Some(val) = iter.next()
                    && !val.trim().is_empty()
                {
                    cfg.level_id = Some(LevelId::new(val.trim()));
                }
            } else if let Some(val) = arg.strip_prefix("--view=") {
                cfg.initial_view = parse_launch_view(val);
            } else if arg == "--view" {
                if let Some(val) = iter.next() {
                    cfg.initial_view = parse_launch_view(&val);
                }
            } else if arg == "--solved" {
                cfg.solved = true;
            } else if let Some(val) = arg.strip_prefix("--sandbox=") {
                cfg.sandbox_idx = val.trim().parse::<usize>().ok();
            } else if arg == "--sandbox"
                && let Some(val) = iter.next()
            {
                cfg.sandbox_idx = val.trim().parse::<usize>().ok();
            }
        }
        cfg
    }
}

fn parse_launch_view(raw: &str) -> Option<LaunchView> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "campaign" | "tree" | "tech-tree" => Some(LaunchView::Campaign),
        "workbench" | "work" | "editor" | "schematic" => Some(LaunchView::Workbench),
        "asic" | "die" | "floorplan" => Some(LaunchView::Asic),
        _ => None,
    }
}

/// Transient status bar notification shown after exports, external-editor sync, or verification.
#[derive(Debug, Clone)]
pub struct StatusBanner {
    pub message: SharedString,
    pub is_error: bool,
}

/// Active drag-and-drop state when dragging a component tile from the progressive dock onto the canvas.
#[derive(Debug, Clone)]
pub struct DockDragState {
    pub kind: SchematicNodeKind,
    pub label: SharedString,
    pub screen_pos: Point<Pixels>,
    pub start_pos: Point<Pixels>,
    pub is_dragging: bool,
}

/// Layout mode for the embedded Code Editor relative to the schematic board.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CodeSplitMode {
    #[default]
    Hidden,
    Split,
    Float,
    Full,
}

/// Active pop-out overlay panel (canvas stays visible underneath; `Esc` closes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PopoutPanel {
    Map,
    Guide,
    Waveform,
    AsicDie,
    Inspector,
}

/// Legacy center view mode retained for compatibility with Phase 3B views during Phase 5B migration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CenterViewMode {
    Schematic,
    Code,
    SplitSchematicCode,
    AsicFloorplan,
}

impl CenterViewMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Schematic => "Schematic",
            Self::Code => "Code Editor",
            Self::SplitSchematicCode => "Split View",
            Self::AsicFloorplan => "ASIC Floorplan",
        }
    }
}

/// Root GPUI window entity owning [`GameController`], embedded [`EditorState`]s,
/// [`ExternalEditorBridge`], progressive pop-outs, drag-drop ghost state, and Vim editor state.
pub struct BitLevelApp {
    pub controller: GameController,
    pub verilog_editor: Entity<EditorState>,
    pub asm_editor: Entity<EditorState>,
    pub pio_editor: Entity<EditorState>,
    pub tiny_c_editor: Entity<EditorState>,
    pub external_editor: ExternalEditorBridge,
    pub status_banner: Option<StatusBanner>,

    // Phase 5 Minimal Canvas-First Shell & Pop-Out State
    pub dock_drag: Option<DockDragState>,
    pub vim_enabled: bool,
    pub vim_state: VimState,
    pub code_layout: CodeSplitMode,
    pub active_popout: Option<PopoutPanel>,
    pub show_displays: bool,
    pub pulse_phase: f32,
    pub coachmark_dismissed: bool,
    pub show_victory_stamp: bool,

    // Phase 6 Flight Bench shell state
    pub parts_bay_open: bool,
    pub parts_category: PartCategory,
    pub truth_table_collapsed: bool,
    pub brief_open: bool,
    pub payoff: Option<payoff::PayoffRun>,
    /// Mission-bar checks cache: `(netlist hash, input generation, passing, total)`.
    pub checks_cache: Option<(u128, u64, usize, usize)>,

    // Legacy dock toggles kept defaulted to `false` for clean Phase 5B compatibility
    pub show_lesson_drawer: bool,
    pub show_waveform_dock: bool,
    pub show_inspector_dock: bool,
    pub show_asic_floorplan: bool,
    pub selected_tier_filter: Option<TierId>,
    pub center_view_mode: CenterViewMode,
    pub focus_handle: FocusHandle,
    /// The machine on a Verilog board built from nodes (`system_board`); dropping it stops its
    /// CPU thread.
    pub system: Option<crate::system_board::SystemBoard>,
    /// Focus handles of text fields drawn on the board (properties card, Note being edited),
    /// refreshed every frame by `board_overlays::render`.
    pub board_text_focus: Vec<FocusHandle>,
    /// Focus handle of the schematic canvas, refreshed during render so `capture_escape` never
    /// reads keyed element state from an event handler.
    pub board_canvas_focus: Option<FocusHandle>,
    /// Active full-window target (`Board`, `Node(id)`, `CodeEditor`, `Waveform`, `Inspector`,
    /// `Lesson`, or `CampaignMap`).
    pub fullscreen_target: Option<FullscreenTarget>,
}

impl BitLevelApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new_with_config(LaunchConfig::default(), window, cx)
    }

    pub fn new_with_config(
        launch: LaunchConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut controller = GameController::new();
        controller.device_files = crate::board_overlays::load_device_files();
        let initial_v = controller.verilog_source.clone();
        let initial_asm = controller.asm_source.clone();
        let initial_pio = controller.pio_source.clone();
        let initial_c = controller.tiny_c_source.clone();
        let initial_code_layout = controller
            .active_level()
            .map(|l| default_code_layout_for_mode(l.mode))
            .unwrap_or(CodeSplitMode::Hidden);

        let verilog_editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("verilog")
                .soft_wrap(false)
                // Fold icons have a fixed 18 px gutter that doesn't zoom with the board editor node.
                .folding(false)
                .default_value(initial_v)
        });
        let asm_editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("asm")
                .default_value(initial_asm)
        });
        let pio_editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("asm")
                .default_value(initial_pio)
        });
        let tiny_c_editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("c")
                .default_value(initial_c)
        });

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        // Background task: polls external editor saves (240ms) and debounced Verilog compiles.
        // Idle boards never call `cx.notify()` so static circuits consume zero animation frames.
        cx.spawn_in(window, async move |this, cx| {
            let mut tick_count: u64 = 0;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                tick_count = tick_count.wrapping_add(1);
                let poll_ext = tick_count.is_multiple_of(4);
                let keep_going = cx
                    .update(|window, cx| {
                        this.update(cx, |app, cx| {
                            if poll_ext {
                                app.poll_external_editor(window, cx);
                            }
                            if app.controller.poll_debounced_compile() {
                                cx.notify();
                            }
                        })
                        .is_ok()
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();

        let mut app = Self {
            controller,
            verilog_editor,
            asm_editor,
            pio_editor,
            tiny_c_editor,
            external_editor: ExternalEditorBridge::new(),
            status_banner: None,
            dock_drag: None,
            vim_enabled: false,
            vim_state: VimState::new(),
            code_layout: initial_code_layout,
            active_popout: None,
            show_displays: true,
            pulse_phase: 0.0,
            coachmark_dismissed: false,
            show_victory_stamp: false,
            parts_bay_open: true,
            parts_category: PartCategory::default(),
            truth_table_collapsed: false,
            brief_open: false,
            payoff: None,
            checks_cache: None,
            show_lesson_drawer: false,
            show_waveform_dock: false,
            show_inspector_dock: false,
            show_asic_floorplan: false,
            selected_tier_filter: None,
            center_view_mode: CenterViewMode::Schematic,
            focus_handle,
            system: None,
            board_text_focus: Vec::new(),
            board_canvas_focus: None,
            fullscreen_target: None,
        };

        // Apply optional CLI launch flags (--sandbox, --level, --view)
        if let Some(sandbox_idx) = launch.sandbox_idx {
            app.select_sandbox(sandbox_idx, window, cx);
            if launch.solved && app.controller.is_doom_sandbox() {
                app.apply_reference_solution(window, cx);
            }
        } else if let Some(level_id) = launch.level_id {
            if app.controller.catalog.iter().any(|l| l.id == level_id) {
                app.select_level(level_id, window, cx);
                if launch.solved {
                    app.apply_reference_solution(window, cx);
                }
            } else {
                app.set_status(
                    format!("Unknown CLI level '{}'. Opened active workbench.", level_id),
                    true,
                    cx,
                );
            }
        }

        if let Some(view) = launch.initial_view {
            match view {
                LaunchView::Campaign => {
                    app.active_popout = Some(PopoutPanel::Map);
                }
                LaunchView::Workbench => {
                    app.controller.screen = AppScreen::Workbench;
                    app.active_popout = None;
                }
                LaunchView::Asic => {
                    app.controller.screen = AppScreen::Workbench;
                    app.active_popout = Some(PopoutPanel::AsicDie);
                    app.show_asic_floorplan = true;
                }
            }
        }

        app
    }

    /// Returns `true` if any of the embedded rope code editors currently holds keyboard focus.
    pub fn is_code_editor_focused(&self, window: &Window, cx: &App) -> bool {
        [
            &self.verilog_editor,
            &self.asm_editor,
            &self.pio_editor,
            &self.tiny_c_editor,
        ]
        .iter()
        .any(|ed| ed.read(cx).focus_handle(cx).is_focused(window))
    }

    /// A code editor or a text field on the board has focus: typing must not trigger shortcuts.
    pub fn is_text_entry_focused(&self, window: &Window, cx: &App) -> bool {
        self.is_code_editor_focused(window, cx)
            || self.board_text_focus.iter().any(|f| f.is_focused(window))
    }

    /// Live pressed-key readout for a Keyboard node (bus-wired Doom Keyboard or gate-wired).
    pub fn keyboard_pressed_key(
        &self,
        node_id: bitlevel_core::NodeId,
    ) -> Option<crate::keys::PressedKeyInfo> {
        crate::system_board::keyboard_readout(self, node_id)
    }

    /// Whether Fast run is actively running on the machine (used to freeze the CPU circuit view).
    pub fn is_fast_run_active(&self) -> bool {
        crate::system_board::is_fast_run_active(self)
    }

    /// Active full-window target, if any.
    pub fn fullscreen_target(&self) -> Option<&FullscreenTarget> {
        self.fullscreen_target.as_ref()
    }

    /// Whether `target` is currently expanded to fill the window.
    pub fn is_fullscreen_target(&self, target: &FullscreenTarget) -> bool {
        self.fullscreen_target.as_ref() == Some(target)
    }

    /// Expand `target` to fill 100% of the window.
    pub fn enter_fullscreen_target(&mut self, target: FullscreenTarget, cx: &mut Context<Self>) {
        if self.fullscreen_target.as_ref() != Some(&target) {
            if self.fullscreen_target_is_screen() {
                crate::system_board::release_held(self);
            }
            self.fullscreen_target = Some(target);
            cx.notify();
        }
    }

    /// Toggle `target` between normal bench layout and 100% window fullscreen.
    pub fn toggle_fullscreen_target(&mut self, target: FullscreenTarget, cx: &mut Context<Self>) {
        if self.fullscreen_target.as_ref() == Some(&target) {
            self.exit_fullscreen(cx);
        } else {
            self.enter_fullscreen_target(target, cx);
        }
    }

    /// Exit any active in-window [`FullscreenTarget`], releasing any held Doom keys if needed.
    pub fn exit_fullscreen(&mut self, cx: &mut Context<Self>) {
        if self.fullscreen_target.take().is_some() {
            crate::system_board::release_held(self);
            cx.notify();
        }
    }

    /// Whether `fullscreen_target` currently shows a Doom/machine `Screen` node (where unmodified
    /// `Escape` belongs to Doom's in-game menu and `Shift+Esc` / `⌘⇧F` exits fullscreen).
    pub fn fullscreen_target_is_screen(&self) -> bool {
        let Some(FullscreenTarget::Node(id)) = self.fullscreen_target else {
            return false;
        };
        self.controller
            .board_graph()
            .node(id)
            .is_some_and(|n| matches!(n.kind, SchematicNodeKind::Device(DeviceKind::Screen { .. })))
    }

    /// Clear `FullscreenTarget::Node(id)` if that node no longer exists on the board.
    pub fn prune_fullscreen_target(&mut self) {
        if let Some(FullscreenTarget::Node(id)) = self.fullscreen_target
            && self.controller.board_graph().node(id).is_none()
        {
            self.fullscreen_target = None;
            crate::system_board::release_held(self);
        }
    }

    /// Return the embedded [`EditorState`] entity corresponding to `tab`.
    pub fn editor_for_tab(&self, tab: EditorTab) -> Entity<EditorState> {
        match tab {
            EditorTab::Schematic | EditorTab::Verilog => self.verilog_editor.clone(),
            EditorTab::Bl16Asm => self.asm_editor.clone(),
            EditorTab::BitPioAsm => self.pio_editor.clone(),
            EditorTab::TinyC | EditorTab::TinyCIr => self.tiny_c_editor.clone(),
        }
    }

    /// Push all controller code buffers into the GPUI embedded editors.
    pub fn sync_editors_from_controller(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let v = self.controller.verilog_source.clone();
        let a = self.controller.asm_source.clone();
        let p = self.controller.pio_source.clone();
        let c = self.controller.tiny_c_source.clone();

        self.verilog_editor
            .update(cx, |ed, cx| ed.set_value(v, window, cx));
        self.asm_editor
            .update(cx, |ed, cx| ed.set_value(a, window, cx));
        self.pio_editor
            .update(cx, |ed, cx| ed.set_value(p, window, cx));
        self.tiny_c_editor
            .update(cx, |ed, cx| ed.set_value(c, window, cx));
    }

    /// Pull the current text of the active GPUI editor back into `self.controller`.
    pub fn pull_active_editor_into_controller(&mut self, cx: &mut Context<Self>) {
        let tab = self.controller.active_tab;
        if !tab.is_code_tab() || tab == EditorTab::TinyCIr {
            return;
        }
        let entity = self.editor_for_tab(tab);
        let text = entity.read(cx).value().to_string();
        self.controller.set_code_for_tab(tab, text);
    }

    /// Toggle a pop-out panel (`Some(p)` closes if already open, otherwise switches cleanly).
    pub fn toggle_popout(&mut self, panel: PopoutPanel, cx: &mut Context<Self>) {
        if self.active_popout == Some(panel) {
            self.active_popout = None;
        } else {
            self.active_popout = Some(panel);
            if panel == PopoutPanel::Map {
                self.selected_tier_filter = self.controller.active_level().map(|l| l.tier);
            }
        }
        cx.notify();
    }

    /// Toggle the mission brief sheet (`BRIEF` button and `?` shortcut).
    pub fn toggle_brief(&mut self, cx: &mut Context<Self>) {
        self.brief_open = !self.brief_open;
        if self.brief_open {
            self.active_popout = None;
        }
        cx.notify();
    }

    /// Switch bench position (`BUILD` / `VERILOG -> HARDWARE` / `FIRMWARE`), respecting lock rules.
    pub fn switch_bench_mode(
        &mut self,
        mode: BenchMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, Some(reason))) = self
            .controller
            .allowed_bench_modes()
            .into_iter()
            .find(|(m, _)| *m == mode)
        {
            self.set_status(reason, true, cx);
            return;
        }

        self.pull_active_editor_into_controller(cx);
        self.controller.set_bench_mode(mode);
        if !self.controller.hosts_system_machine() {
            crate::system_board::clear_system(self, window);
        }
        self.checks_cache = None;
        self.apply_bench_layout(mode);
        self.sync_editors_from_controller(window, cx);
        cx.notify();
    }

    /// Code-editor placement and parts tray for a bench position.
    fn apply_bench_layout(&mut self, mode: BenchMode) {
        match mode {
            BenchMode::Build => {
                self.code_layout = CodeSplitMode::Hidden;
                self.center_view_mode = CenterViewMode::Schematic;
                if self.parts_category == PartCategory::Snippets {
                    self.parts_category = PartCategory::Gates;
                }
                self.parts_bay_open = true;
            }
            BenchMode::VerilogHw => {
                self.code_layout = CodeSplitMode::Split;
                self.center_view_mode = CenterViewMode::SplitSchematicCode;
                self.parts_category = PartCategory::Snippets;
                self.parts_bay_open = false;
            }
            BenchMode::Firmware => {
                self.code_layout = CodeSplitMode::Split;
                self.center_view_mode = CenterViewMode::Code;
                self.parts_bay_open = false;
            }
        }
    }

    /// Toggle Split-Screen Code Editor (`Hidden <-> Split`, or close from `Float`/`Full`).
    pub fn toggle_code_split(&mut self, cx: &mut Context<Self>) {
        self.pull_active_editor_into_controller(cx);
        match self.code_layout {
            CodeSplitMode::Hidden => {
                if self.controller.active_tab == EditorTab::Schematic {
                    self.controller.active_tab = EditorTab::Verilog;
                }
                self.code_layout = CodeSplitMode::Split;
                self.center_view_mode = CenterViewMode::SplitSchematicCode;
            }
            CodeSplitMode::Split | CodeSplitMode::Float | CodeSplitMode::Full => {
                self.code_layout = CodeSplitMode::Hidden;
                self.center_view_mode = CenterViewMode::Schematic;
                self.controller.active_tab = EditorTab::Schematic;
            }
        }
        self.controller.sync_and_simulate();
        self.checks_cache = None;
        cx.notify();
    }

    /// Select a campaign level, reset overlays cleanly, adapt layout to level mode, and refresh editors.
    pub fn select_level(&mut self, id: LevelId, window: &mut Window, cx: &mut Context<Self>) {
        let is_tier6 = id.0.starts_with("6.") || id.0 == "T6-SKIP";
        self.controller.select_level(id);
        crate::system_board::clear_system(self, window);
        self.fullscreen_target = None;
        self.active_popout = None;
        self.brief_open = false;
        self.dock_drag = None;
        self.coachmark_dismissed = false;
        self.show_victory_stamp = false;
        self.payoff = None;
        self.checks_cache = None;
        self.show_asic_floorplan = is_tier6;

        let mode = self
            .controller
            .active_level()
            .map(|lvl| lvl.mode)
            .unwrap_or(LevelMode::Schematic);
        self.code_layout = default_code_layout_for_mode(mode);
        self.center_view_mode = default_center_mode(mode);
        if self.controller.bench_mode == BenchMode::VerilogHw {
            self.parts_category = PartCategory::Snippets;
            self.parts_bay_open = false;
        } else if self.parts_category == PartCategory::Snippets {
            self.parts_category = PartCategory::Gates;
        }

        self.sync_editors_from_controller(window, cx);
        self.vim_state.reset_to_normal();
        self.status_banner = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Open a sandbox preset and refresh all embedded editors.
    pub fn select_sandbox(
        &mut self,
        preset_idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.controller.select_sandbox(preset_idx);
        crate::system_board::clear_system(self, window);
        self.fullscreen_target = None;
        self.active_popout = None;
        self.brief_open = false;
        self.dock_drag = None;
        self.show_victory_stamp = false;
        self.payoff = None;
        self.checks_cache = None;
        self.show_asic_floorplan = preset_idx == 2;
        self.code_layout = CodeSplitMode::Split;
        self.center_view_mode = match preset_idx {
            0 => CenterViewMode::SplitSchematicCode,
            1 => CenterViewMode::Code,
            2 => CenterViewMode::AsicFloorplan,
            _ => CenterViewMode::Schematic,
        };
        if preset_idx == 2 {
            self.active_popout = Some(PopoutPanel::AsicDie);
        }
        if self.controller.bench_mode == BenchMode::VerilogHw {
            self.parts_category = PartCategory::Snippets;
            self.parts_bay_open = false;
            self.code_layout = CodeSplitMode::Split;
        } else if self.parts_category == PartCategory::Snippets {
            self.parts_category = PartCategory::Gates;
        }
        self.sync_editors_from_controller(window, cx);
        self.vim_state.reset_to_normal();
        self.status_banner = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Return the next campaign level ID in catalog order, if any.
    pub fn next_level_id(&self) -> Option<LevelId> {
        let idx = self
            .controller
            .catalog
            .iter()
            .position(|l| l.id == self.controller.active_level_id)?;
        self.controller.catalog.get(idx + 1).map(|l| l.id.clone())
    }

    /// Return the previous campaign level ID in catalog order, if any.
    pub fn prev_level_id(&self) -> Option<LevelId> {
        let idx = self
            .controller
            .catalog
            .iter()
            .position(|l| l.id == self.controller.active_level_id)?;
        if idx == 0 {
            None
        } else {
            self.controller.catalog.get(idx - 1).map(|l| l.id.clone())
        }
    }

    /// Navigate to the next unlocked campaign level.
    pub fn navigate_next_level(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(next_id) = self.next_level_id() {
            if self.controller.is_level_unlocked(&next_id) {
                self.select_level(next_id, window, cx);
            } else {
                self.set_status(
                    format!(
                        "Level {} is locked. Clear its prerequisites or toggle Unlock All in Map.",
                        next_id
                    ),
                    true,
                    cx,
                );
            }
        }
    }

    /// Navigate to the previous campaign level.
    pub fn navigate_prev_level(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(prev_id) = self.prev_level_id() {
            self.select_level(prev_id, window, cx);
        }
    }

    /// Reset the active level back to its starter schematic and code templates.
    pub fn reset_current_level_starter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.controller.cancel_edit_component_definition();
        self.controller.load_starter_for_level();
        self.controller.last_verification = None;
        self.show_victory_stamp = false;
        self.payoff = None;
        self.checks_cache = None;
        self.controller.sync_and_simulate();
        self.sync_editors_from_controller(window, cx);
        self.set_status("Workspace reset to starter template.", false, cx);
    }

    /// Apply the level's worked reference skeleton/solution so learners can inspect working code.
    pub fn apply_reference_solution(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.controller.cancel_edit_component_definition();
        self.controller.load_reference_solution();
        self.checks_cache = None;
        if self.controller.active_tab.is_code_tab() && self.code_layout == CodeSplitMode::Hidden {
            self.code_layout = CodeSplitMode::Split;
            self.center_view_mode = CenterViewMode::SplitSchematicCode;
        }
        self.sync_editors_from_controller(window, cx);
        let msg = if self.controller.is_doom_sandbox() {
            "Reference CPU loaded. Press Run."
        } else {
            "Reference solution loaded. Press Test Circuit (⌘⏎)."
        };
        self.set_status(msg, false, cx);
    }

    /// Pull code edits, execute full verification on the active level, and run payoff or status toast.
    pub fn run_verify(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.controller.editing_component().is_some() {
            self.set_status(
                "Finish editing this component (Save & Return or Cancel) before verifying.",
                true,
                cx,
            );
            return;
        }
        // Run Doom has no level to verify: Test means the RV32IM kit (Check my CPU).
        if self.controller.is_doom_sandbox() {
            crate::system_board::check_my_cpu(self, window, cx);
            return;
        }
        self.pull_active_editor_into_controller(cx);
        let report = self.controller.verify_current_level();
        self.checks_cache = None;
        payoff::on_verify_result(self, &report, window, cx);
    }

    /// Save the active code buffer to disk and open it in Zed / VS Code / `$EDITOR`.
    pub fn open_active_in_external_editor(&mut self, cx: &mut Context<Self>) {
        self.pull_active_editor_into_controller(cx);
        let tab = if self.controller.active_tab.is_code_tab() {
            self.controller.active_tab
        } else {
            EditorTab::Verilog
        };
        let level_id = self.controller.active_level_id.0.clone();
        let content = self.controller.code_for_tab(tab).to_string();
        match self
            .external_editor
            .open_in_external_editor(&level_id, tab, &content)
        {
            Ok(path) => {
                let name = self.external_editor.detected_editor().display_name();
                self.set_status(
                    format!("Opened {} in {name} (hot-reload active).", path.display()),
                    false,
                    cx,
                );
            }
            Err(err) => self.set_status(err, true, cx),
        }
    }

    /// Convenience alias for [`Self::open_active_in_external_editor`].
    pub fn open_in_external_editor(&mut self, cx: &mut Context<Self>) {
        self.open_active_in_external_editor(cx);
    }

    /// Poll `notify` file watcher for saves performed in Zed / VS Code and hot-reload immediately.
    pub fn poll_external_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(update) = self.external_editor.poll_external_changes() {
            self.controller
                .set_code_for_tab(update.tab, update.content.clone());
            let ed = self.editor_for_tab(update.tab);
            ed.update(cx, |state, cx| state.set_value(update.content, window, cx));
            self.controller.compile_code();
            self.set_status(
                format!("Reloaded {} from external editor.", update.path.display()),
                false,
                cx,
            );
        }
    }

    /// Pull every embedded editor (not only the active tab) into the controller.
    fn pull_all_editors_into_controller(&mut self, cx: &mut Context<Self>) {
        for tab in [
            EditorTab::Verilog,
            EditorTab::Bl16Asm,
            EditorTab::BitPioAsm,
            EditorTab::TinyC,
        ] {
            let text = self.editor_for_tab(tab).read(cx).value().to_string();
            self.controller.set_code_for_tab(tab, text);
        }
    }

    /// Title for a new project: the opened project's, else the mission or preset title.
    fn default_project_title(&self) -> String {
        self.controller
            .project_title
            .clone()
            .unwrap_or_else(|| mission_bar::mission_header_copy(self).1)
    }

    /// `Save as…` (⌘S): native save dialog, then write a `.bitlevel` file. On a mission this
    /// saves a copy that opens as a sandbox project.
    pub fn save_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pull_all_editors_into_controller(cx);
        let suggested = self
            .controller
            .export_project(&self.default_project_title())
            .suggested_file_name();
        let dir = dirs::document_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        let picked = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let _ = this.update(cx, |app, cx| app.write_project(path, cx));
        })
        .detach();
    }

    fn write_project(&mut self, mut path: PathBuf, cx: &mut Context<Self>) {
        if path.extension().is_none() {
            path.set_extension(project_file::EXTENSION);
        }
        // The file name the player typed becomes the project title.
        let title = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.default_project_title());
        let project = self.controller.export_project(&title);
        match std::fs::write(&path, project.to_json()) {
            Ok(()) => {
                if self.controller.screen == AppScreen::Sandbox {
                    self.controller.project_title = Some(title);
                }
                self.controller.mark_project_clean();
                self.set_status(format!("Saved {}.", file_label(&path)), false, cx);
            }
            Err(err) => self.set_status(format!("Couldn't save the project: {err}."), true, cx),
        }
    }

    /// `Open…` (⌘O): native open dialog, then load the file onto the sandbox bench.
    pub fn open_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |app, window, cx| app.open_project_path(&path, window, cx));
        })
        .detach();
    }

    /// Read, validate and open a `.bitlevel` file (from the dialog or a window drop).
    pub fn open_project_path(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let too_big = std::fs::metadata(path)
            .is_ok_and(|m| m.len() > project_file::MAX_JSON_BYTES as u64);
        let parsed = if too_big {
            Err(project_file::ProjectError::TooLarge.to_string())
        } else {
            std::fs::read_to_string(path)
                .map_err(|_| format!("Couldn't read {}.", file_label(path)))
                .and_then(|json| ProjectFile::from_json(&json).map_err(|e| e.to_string()))
        };
        match parsed {
            Ok(project) => self.confirm_and_load_project(project, window, cx),
            Err(msg) => self.set_status(msg, true, cx),
        }
    }

    /// Copy a `bitlevel1:` share code of the bench to the clipboard (⇧⌘C).
    pub fn copy_share_code(&mut self, cx: &mut Context<Self>) {
        self.pull_all_editors_into_controller(cx);
        let project = self.controller.export_project(&self.default_project_title());
        match project.to_share_code() {
            Ok(code) => {
                let kb = code.len().div_ceil(1024);
                cx.write_to_clipboard(ClipboardItem::new_string(code));
                self.set_status(
                    format!("Share code copied ({kb} KB). Paste it with ⇧⌘V to open it."),
                    false,
                    cx,
                );
            }
            Err(err) => self.set_status(err.to_string(), true, cx),
        }
    }

    /// Open a share code from the clipboard (⇧⌘V).
    pub fn paste_share_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        match ProjectFile::from_share_code(&text) {
            Ok(project) => self.confirm_and_load_project(project, window, cx),
            Err(err) => self.set_status(err.to_string(), true, cx),
        }
    }

    /// Load `project`, asking "Replace the current board?" first if there are unsaved edits.
    fn confirm_and_load_project(
        &mut self,
        project: ProjectFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pull_all_editors_into_controller(cx);
        if !self.controller.has_unsaved_changes() {
            self.load_project(project, window, cx);
            return;
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            "Replace the current board?",
            Some("Your changes to this board haven't been saved."),
            &["Replace", "Cancel"],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let _ = this.update_in(cx, |app, window, cx| app.load_project(project, window, cx));
        })
        .detach();
    }

    fn load_project(&mut self, project: ProjectFile, window: &mut Window, cx: &mut Context<Self>) {
        let title = project.title.clone();
        let preset_idx = self.controller.sandbox_index_for(&project.origin);
        self.select_sandbox(preset_idx, window, cx);
        self.controller.import_project(project);
        self.apply_bench_layout(self.controller.bench_mode);
        self.sync_editors_from_controller(window, cx);
        self.checks_cache = None;
        self.set_status(format!("Opened \"{title}\"."), false, cx);
    }

    /// Display a transient status message in the bottom status strip.
    pub fn set_status(&mut self, msg: impl Into<String>, is_error: bool, cx: &mut Context<Self>) {
        self.status_banner = Some(StatusBanner {
            message: msg.into().into(),
            is_error,
        });
        cx.notify();
    }

    /// Escape closes the topmost overlay (payoff, brief, pop-out, floating code) before anything
    /// underneath sees the key, then hands keyboard focus back to the board.
    fn capture_escape(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev.keystroke.key != "escape" {
            return;
        }
        let text_focused = self.is_text_entry_focused(window, cx);
        if should_exit_fullscreen_on_escape(
            self.fullscreen_target.as_ref(),
            self.fullscreen_target_is_screen(),
            &ev.keystroke.modifiers,
            text_focused,
        ) {
            self.exit_fullscreen(cx);
            let target = self
                .board_canvas_focus
                .as_ref()
                .unwrap_or(&self.focus_handle);
            window.focus(target, cx);
            cx.stop_propagation();
            return;
        }
        if self.fullscreen_target_is_screen() || text_focused {
            return;
        }
        let closed = if payoff::handle_escape(self, cx) {
            true
        } else if self.brief_open {
            self.brief_open = false;
            true
        } else if self.active_popout.is_some() {
            self.active_popout = None;
            true
        } else if self.code_layout == CodeSplitMode::Float {
            self.code_layout = CodeSplitMode::Hidden;
            true
        } else {
            false
        };
        if closed {
            let target = self
                .board_canvas_focus
                .as_ref()
                .unwrap_or(&self.focus_handle);
            window.focus(target, cx);
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.fullscreen_target_is_screen()
            && crate::system_board::fullscreen_screen_key(
                self,
                ev.keystroke.key.as_str(),
                ev.keystroke.modifiers,
                true,
            )
        {
            cx.stop_propagation();
            return;
        }

        // Never intercept typing while a code editor or a board text field holds focus.
        if self.is_text_entry_focused(window, cx) {
            return;
        }

        let key = ev.keystroke.key.as_str();
        let mods = &ev.keystroke.modifiers;

        if key == "escape" {
            if self.dock_drag.is_some() {
                self.dock_drag = None;
                cx.notify();
                return;
            }
            if self.controller.wiring_from_pin.is_some() {
                self.controller.wiring_from_pin = None;
                cx.notify();
                return;
            }
            if self.status_banner.is_some() {
                self.status_banner = None;
                cx.notify();
                return;
            }
            if self.controller.selected_node.is_some() || !self.controller.selected.is_empty() {
                self.controller.clear_selection();
                cx.notify();
                return;
            }
        }

        // `?` (Shift+/ or literal `?`) toggles the mission brief sheet
        if (key == "?" || (key == "/" && mods.shift))
            && !mods.platform
            && !mods.control
            && !mods.alt
        {
            self.toggle_brief(cx);
            return;
        }

        if (key == "backspace" || key == "delete")
            && self.active_popout.is_none()
            && self.controller.board_takes_edits()
            && (self.controller.selected_node.is_some() || !self.controller.selected.is_empty())
        {
            self.controller.delete_selected();
            cx.notify();
            return;
        }

        if key == "space" && !mods.platform && !mods.control && !mods.alt {
            if self.controller.screen != AppScreen::TechTree && self.active_popout.is_none() {
                self.controller.step_clock();
                cx.notify();
            }
            return;
        }

        if (mods.platform || mods.control)
            && !mods.shift
            && !mods.alt
            && self.active_popout.is_none()
            && !self.brief_open
            && self.payoff.is_none()
            && self.code_layout != CodeSplitMode::Full
            && self.controller.screen != AppScreen::TechTree
        {
            if key.eq_ignore_ascii_case("c") {
                let count = self.controller.copy_selected_group();
                if count > 0 {
                    let noun = if count == 1 { "part" } else { "parts" };
                    self.set_status(format!("Copied {count} {noun}."), false, cx);
                }
                return;
            }
            if key.eq_ignore_ascii_case("v") && self.controller.board_takes_edits() {
                let pasted = self.controller.paste_group();
                if !pasted.is_empty() {
                    cx.notify();
                }
                return;
            }
        }

        if (mods.platform || mods.control)
            && key.eq_ignore_ascii_case("z")
            && self.controller.board_takes_edits()
        {
            if mods.shift {
                self.controller.redo();
            } else {
                self.controller.undo();
            }
            cx.notify();
        }
    }

    fn render_workbench(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let main_stage = code_editor::render_stage(self, window, cx);

        let mission_bar = mission_bar::render(self, window, cx);
        let parts_bay = parts_bay::render(self, window, cx);
        let test_panel = if self.code_layout != CodeSplitMode::Full
            && !self.controller.is_doom_sandbox()
        {
            truth_table_strip::render(self, window, cx)
        } else {
            None
        };

        let popout_layer: Option<AnyElement> = match self.active_popout {
            None => None,
            Some(PopoutPanel::Map) => Some(campaign_map::render(self, window, cx)),
            Some(PopoutPanel::Guide) => Some(coachmarks::render_popout(self, window, cx)),
            Some(PopoutPanel::Waveform) => Some(
                materials::panel(Elevation::Floating)
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(214.0))
                    .rounded(px(0.0))
                    .child(waveform_view::render(self, window, cx))
                    .into_any_element(),
            ),
            Some(PopoutPanel::AsicDie) => Some(
                div()
                    .id("asic-die-backdrop")
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p_6()
                    .bg(rgba(theme::MODAL_SCRIM_RGBA))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|app, _, _, cx| {
                            app.active_popout = None;
                            cx.notify();
                        }),
                    )
                    .child(
                        materials::panel(Elevation::Floating)
                            .id("asic-die-modal")
                            .v_flex()
                            .w_full()
                            .max_w(px(960.0))
                            .h_full()
                            .max_h(px(680.0))
                            .overflow_hidden()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .child(asic_floorplan::render(self, window, cx)),
                    )
                    .into_any_element(),
            ),
            Some(PopoutPanel::Inspector) => Some(
                materials::panel(Elevation::Floating)
                    .absolute()
                    .top(px(12.0))
                    .right(px(12.0))
                    .bottom(px(12.0))
                    .w(px(320.0))
                    .overflow_hidden()
                    .child(inspector_panel::render(self, window, cx))
                    .into_any_element(),
            ),
        };

        let payoff_layer = payoff::render(self, window, cx);
        let brief_layer = if self.brief_open {
            coachmarks::render_brief_sheet(self, window, cx)
        } else {
            None
        };
        let status_toast = self.render_status_toast(cx);

        let edit_banner = self.render_edit_definition_banner(cx);
        // Fixed slots: mission bar / [rail+bay | mode selector over board | machine bay] /
        // docked test panel, with overlays anchored below the mission bar.
        let canvas_stack = div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(theme::MASK_DEEP))
            .child(main_stage)
            .children(guide_steps::render(self, window, cx))
            .children(status_toast);

        let board_area = div()
            .v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(theme::MASK_DEEP))
            .when_some(edit_banner, |col, banner| {
                col.child(div().flex_shrink_0().w_full().child(banner))
            })
            .child(canvas_stack);

        let middle_row = div()
            .relative()
            .h_flex()
            .items_stretch() // h_flex defaults to items_center, which collapses the board
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(parts_bay)
            .child(board_area);

        let body = div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(theme::STEEL_950))
            .child(
                div()
                    .v_flex()
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .child(middle_row)
                    .when_some(test_panel, |col, panel| {
                        col.child(div().flex_shrink_0().w_full().child(panel))
                    }),
            )
            .children(popout_layer)
            .children(payoff_layer)
            .children(brief_layer);

        div()
            .v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(mission_bar)
            .child(body)
            .into_any_element()
    }

    /// Top banner shown while editing a reusable component definition on the canvas.
    fn render_edit_definition_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let name = self.controller.editing_component_name()?;
        let label = format!("Editing function: {name}");
        Some(
            div()
                .id("edit-fn-banner")
                .h_flex()
                .items_center()
                .justify_between()
                .w_full()
                .h(px(38.0))
                .px(px(14.0))
                .bg(rgb(theme::STEEL_900))
                .border_b_1()
                .border_color(rgb(theme::AMBER))
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .w(px(8.0))
                                .h(px(8.0))
                                .rounded(px(4.0))
                                .bg(rgb(theme::AMBER)),
                        )
                        .child(
                            div()
                                .text_size(px(theme::T13))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::INK))
                                .child(label),
                        )
                        .child(
                            div()
                                .text_size(px(theme::T11))
                                .text_color(rgb(theme::INK_3))
                                .child("Changes update all instances on Save"),
                        ),
                )
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            materials::plate_button(
                                "edit-fn-cancel",
                                "Cancel",
                                PlateKind::Secondary,
                                false,
                            )
                            .h(px(26.0))
                            .px(px(10.0))
                            .text_size(px(theme::T13))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.controller.cancel_edit_component_definition();
                                app.set_status("Discarded component edits.", false, cx);
                                cx.notify();
                            })),
                        )
                        .child(
                            materials::plate_button(
                                "edit-fn-save",
                                "Save & Return",
                                PlateKind::Primary,
                                false,
                            )
                            .h(px(26.0))
                            .px(px(12.0))
                            .text_size(px(theme::T13))
                            .on_click(cx.listener(|app, _, _, cx| {
                                let name = app
                                    .controller
                                    .editing_component_name()
                                    .unwrap_or_else(|| "component".into());
                                match app.controller.save_component_definition() {
                                    Ok(()) => app.set_status(
                                        format!("Saved {name} and updated live instances."),
                                        false,
                                        cx,
                                    ),
                                    Err(err) => app.set_status(err, true, cx),
                                }
                                cx.notify();
                            })),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Render the active [`FullscreenTarget`] at 100% of the window with a floating exit pill.
    fn render_fullscreen_host(
        &mut self,
        target: FullscreenTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if target != FullscreenTarget::Board
            && (window.focused(cx).is_none()
                || self
                    .board_canvas_focus
                    .as_ref()
                    .is_some_and(|f| f.is_focused(window)))
        {
            window.focus(&self.focus_handle, cx);
        }
        let is_screen = self.fullscreen_target_is_screen();
        let content: AnyElement = match target {
            FullscreenTarget::Board => {
                let edit_banner = self.render_edit_definition_banner(cx);
                let canvas = crate::schematic_canvas::render(self, window, cx);
                div()
                    .v_flex()
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .bg(rgb(theme::MASK_DEEP))
                    .when_some(edit_banner, |col, banner| {
                        col.child(div().flex_shrink_0().w_full().child(banner))
                    })
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .overflow_hidden()
                            .child(canvas),
                    )
                    .into_any_element()
            }
            FullscreenTarget::Node(id) => {
                crate::board_overlays::render_fullscreen_node(self, id, window, cx)
            }
            FullscreenTarget::CodeEditor => {
                crate::code_editor::render_fullscreen(self, window, cx)
            }
            FullscreenTarget::Waveform => div()
                .size_full()
                .bg(rgb(theme::STEEL_950))
                .child(crate::waveform_view::render(self, window, cx))
                .into_any_element(),
            FullscreenTarget::Inspector => div()
                .size_full()
                .bg(rgb(theme::STEEL_950))
                .child(crate::inspector_panel::render(self, window, cx))
                .into_any_element(),
            FullscreenTarget::Lesson => crate::lesson_panel::render_fullscreen(self, window, cx),
            FullscreenTarget::CampaignMap => {
                if self.active_popout == Some(PopoutPanel::Map) {
                    crate::campaign_map::render(self, window, cx)
                } else {
                    crate::tech_tree::render(self, window, cx)
                }
            }
        };

        let hint = if is_screen {
            "Shift+Esc · ⌘⇧F"
        } else {
            "Esc · ⌘⇧F"
        };
        let exit_pill = div()
            .id("fullscreen-exit-pill")
            .absolute()
            .top(px(12.0))
            .right(px(12.0))
            .h_flex()
            .items_center()
            .gap_1p5()
            .px_2()
            .py_1()
            .rounded(px(6.0))
            .bg(rgba(0x0C1016E0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(theme::T11))
                    .text_color(rgb(theme::INK_3))
                    .px_1()
                    .child(hint),
            )
            .child(
                materials::plate_button("fs-win-toggle", "⛶ Window", PlateKind::Ghost, false)
                    .h(px(26.0))
                    .px_2()
                    .text_size(px(theme::T11))
                    .on_click(|_, window, _| {
                        window.toggle_fullscreen();
                    }),
            )
            .child(
                materials::plate_button(
                    "fs-exit-btn",
                    "Exit Fullscreen",
                    PlateKind::Secondary,
                    false,
                )
                .h(px(26.0))
                .px_2p5()
                .text_size(px(theme::T11))
                .on_click(cx.listener(|app, _, _, cx| {
                    app.exit_fullscreen(cx);
                })),
            );

        let status_toast = self.render_status_toast(cx);
        div()
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(theme::STEEL_950))
            .child(content)
            .child(exit_pill)
            .children(status_toast)
            .into_any_element()
    }

    /// Render the bottom-left floating toast (flat, path-drawn check or cross).
    fn render_status_toast(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let banner = self.status_banner.as_ref()?;
        let is_err = banner.is_error;
        let accent_hex = if is_err { theme::SIG_X } else { theme::SIG_ONE };

        let glyph = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let x = bounds.origin.x.as_f32();
                let y = bounds.origin.y.as_f32();
                let w = bounds.size.width.as_f32();
                let h = bounds.size.height.as_f32();
                let col = rgb(accent_hex);

                let mut p = PathBuilder::stroke(px(1.8));
                if is_err {
                    p.move_to(point(px(x + 3.0), px(y + 3.0)));
                    p.line_to(point(px(x + w - 3.0), px(y + h - 3.0)));
                    p.move_to(point(px(x + w - 3.0), px(y + 3.0)));
                    p.line_to(point(px(x + 3.0), px(y + h - 3.0)));
                } else {
                    p.move_to(point(px(x + 2.5), px(y + h * 0.54)));
                    p.line_to(point(px(x + w * 0.42), px(y + h - 3.0)));
                    p.line_to(point(px(x + w - 2.5), px(y + 3.0)));
                }
                if let Ok(path) = p.build() {
                    window.paint_path(path, col);
                }
            },
        )
        .w(px(14.0))
        .h(px(14.0))
        .flex_shrink_0();

        Some(
            materials::panel(Elevation::Floating)
                .id("status-toast")
                .absolute()
                .left(px(12.0))
                .bottom(px(68.0))
                .max_w(px(460.0))
                .h_flex()
                .items_center()
                .gap_2p5()
                .pr_1()
                .pl_3()
                .py_1p5()
                .overflow_hidden()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(glyph)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(theme::T13))
                        .text_color(rgb(theme::INK))
                        .child(banner.message.clone()),
                )
                .child(
                    materials::plate_button("dismiss-status", "×", PlateKind::Ghost, false)
                        .w(px(24.0))
                        .h(px(24.0))
                        .px_0()
                        .text_size(px(theme::T13))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.status_banner = None;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }
}

impl Render for BitLevelApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.prune_fullscreen_target();
        let body = if let Some(target) = self.fullscreen_target.clone() {
            self.render_fullscreen_host(target, window, cx)
        } else {
            match self.controller.screen {
                AppScreen::TechTree => div()
                    .v_flex()
                    .size_full()
                    .child(mission_bar::render(self, window, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .child(tech_tree::render(self, window, cx)),
                    )
                    .into_any_element(),
                AppScreen::Workbench | AppScreen::Sandbox => self.render_workbench(window, cx),
            }
        };

        div()
            .v_flex()
            .size_full()
            .bg(rgb(theme::STEEL_950))
            .text_color(rgb(theme::INK))
            .key_context("BitLevelApp")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|app, _: &VerifyLevel, window, cx| {
                // While the machine has the keyboard, Ctrl is fire: Ctrl+Enter belongs to it.
                if crate::system_board::keys_live(app) {
                    cx.propagate();
                    return;
                }
                app.run_verify(window, cx);
            }))
            .on_action(cx.listener(|app, _: &ViewCampaignTree, _, cx| {
                app.toggle_popout(PopoutPanel::Map, cx);
            }))
            .on_action(cx.listener(|app, _: &ViewWorkbench, _, cx| {
                app.controller.screen = AppScreen::Workbench;
                app.active_popout = None;
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &ViewAsicDie, _, cx| {
                app.toggle_popout(PopoutPanel::AsicDie, cx);
            }))
            .on_action(cx.listener(|app, _: &SelectModeBuild, window, cx| {
                app.switch_bench_mode(BenchMode::Build, window, cx);
            }))
            .on_action(cx.listener(|app, _: &SelectModeVerilogHw, window, cx| {
                app.switch_bench_mode(BenchMode::VerilogHw, window, cx);
            }))
            .on_action(cx.listener(|app, _: &SelectModeFirmware, window, cx| {
                app.switch_bench_mode(BenchMode::Firmware, window, cx);
            }))
            .on_action(cx.listener(|app, _: &ToggleCodeSplit, _, cx| {
                app.toggle_code_split(cx);
            }))
            .on_action(cx.listener(|app, _: &ToggleWaveform, _, cx| {
                app.toggle_popout(PopoutPanel::Waveform, cx);
            }))
            .on_action(cx.listener(|app, _: &ToggleGuide, _, cx| {
                app.toggle_popout(PopoutPanel::Guide, cx);
            }))
            .on_action(cx.listener(|app, _: &ToggleInspector, _, cx| {
                app.toggle_popout(PopoutPanel::Inspector, cx);
            }))
            .on_action(cx.listener(|app, _: &OpenExternalEditor, _, cx| {
                app.open_active_in_external_editor(cx);
            }))
            .on_action(cx.listener(|_app, _: &QuitApp, _, cx| {
                cx.quit();
            }))
            .on_action(cx.listener(|app, _: &SaveProject, window, cx| {
                app.save_project(window, cx);
            }))
            .on_action(cx.listener(|app, _: &OpenProject, window, cx| {
                app.open_project(window, cx);
            }))
            .on_action(cx.listener(|app, _: &CopyShareCode, _, cx| {
                app.copy_share_code(cx);
            }))
            .on_action(cx.listener(|app, _: &PasteShareCode, window, cx| {
                app.paste_share_code(window, cx);
            }))
            .on_action(cx.listener(|app, _: &ToggleFullscreen, _, cx| {
                if app.fullscreen_target.is_some() {
                    app.exit_fullscreen(cx);
                } else {
                    let target = default_fullscreen_target_for_context(
                        app.controller.screen,
                        app.active_popout,
                        app.brief_open,
                        app.controller.selected_node,
                    );
                    app.enter_fullscreen_target(target, cx);
                }
            }))
            .on_action(cx.listener(|_, _: &ToggleWindowFullscreen, window, _| {
                window.toggle_fullscreen();
            }))
            .on_drop(cx.listener(|app, paths: &ExternalPaths, window, cx| {
                let project = paths.paths().iter().find(|p| {
                    p.extension().is_some_and(|e| e == project_file::EXTENSION)
                });
                match project {
                    Some(path) => app.open_project_path(path, window, cx),
                    None => app.set_status("Drop a .bitlevel file to open it.", true, cx),
                }
            }))
            .capture_key_down(cx.listener(|app, ev: &KeyDownEvent, window, cx| {
                app.capture_escape(ev, window, cx);
            }))
            .on_key_down(cx.listener(|app, ev: &KeyDownEvent, window, cx| {
                app.handle_key_down(ev, window, cx);
            }))
            .on_key_up(cx.listener(|app, ev: &KeyUpEvent, _window, cx| {
                if app.fullscreen_target_is_screen()
                    && crate::system_board::fullscreen_screen_key(
                        app,
                        ev.keystroke.key.as_str(),
                        ev.keystroke.modifiers,
                        false,
                    )
                {
                    cx.stop_propagation();
                }
            }))
            .on_modifiers_changed(cx.listener(|app, ev: &ModifiersChangedEvent, _window, _cx| {
                if app.fullscreen_target_is_screen() {
                    crate::system_board::fullscreen_screen_modifiers(app, ev.modifiers);
                }
            }))
            .child(
                div()
                    .flex_1()
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(body),
            )
    }
}

/// File name only: status messages never show the folder (it may contain the user's name).
pub(crate) fn file_label(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "the file".into())
}

fn default_code_layout_for_mode(mode: LevelMode) -> CodeSplitMode {
    match mode {
        LevelMode::Schematic | LevelMode::Sandbox => CodeSplitMode::Hidden,
        LevelMode::DualMirror
        | LevelMode::Verilog
        | LevelMode::Assembly
        | LevelMode::TinyC
        | LevelMode::AsicProtocol
        | LevelMode::FastTrackTrial => CodeSplitMode::Split,
    }
}

fn default_fullscreen_target_for_context(
    screen: AppScreen,
    popout: Option<PopoutPanel>,
    brief_open: bool,
    selected_node: Option<NodeId>,
) -> FullscreenTarget {
    if screen == AppScreen::TechTree || popout == Some(PopoutPanel::Map) {
        return FullscreenTarget::CampaignMap;
    }
    match popout {
        Some(PopoutPanel::Waveform) => return FullscreenTarget::Waveform,
        Some(PopoutPanel::Inspector) => return FullscreenTarget::Inspector,
        Some(PopoutPanel::Guide) => return FullscreenTarget::Lesson,
        _ => {}
    }
    if brief_open {
        return FullscreenTarget::Lesson;
    }
    if let Some(id) = selected_node {
        return FullscreenTarget::Node(id);
    }
    FullscreenTarget::Board
}

fn should_exit_fullscreen_on_escape(
    target: Option<&FullscreenTarget>,
    is_screen_node: bool,
    mods: &Modifiers,
    text_focused: bool,
) -> bool {
    if target.is_none() || text_focused {
        return false;
    }
    if is_screen_node {
        return mods.shift;
    }
    true
}

fn default_center_mode(mode: LevelMode) -> CenterViewMode {
    match mode {
        LevelMode::Schematic | LevelMode::Sandbox => CenterViewMode::Schematic,
        LevelMode::DualMirror => CenterViewMode::SplitSchematicCode,
        LevelMode::Verilog
        | LevelMode::Assembly
        | LevelMode::TinyC
        | LevelMode::AsicProtocol
        | LevelMode::FastTrackTrial => CenterViewMode::Code,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn doom_screen_fullscreen_preserves_plain_escape_and_exits_on_shift_escape() {
        let screen = FullscreenTarget::Node(NodeId(42));
        let board = FullscreenTarget::Board;
        let plain = Modifiers::default();
        let shift = Modifiers {
            shift: true,
            ..Default::default()
        };

        assert!(!should_exit_fullscreen_on_escape(
            Some(&screen),
            true,
            &plain,
            false
        ));
        assert!(should_exit_fullscreen_on_escape(
            Some(&screen),
            true,
            &shift,
            false
        ));
        assert!(should_exit_fullscreen_on_escape(
            Some(&board),
            false,
            &plain,
            false
        ));
        assert!(!should_exit_fullscreen_on_escape(
            Some(&FullscreenTarget::CodeEditor),
            false,
            &plain,
            true
        ));
        assert!(!should_exit_fullscreen_on_escape(None, false, &plain, false));

        assert_eq!(
            default_fullscreen_target_for_context(
                AppScreen::Workbench,
                Some(PopoutPanel::Waveform),
                false,
                Some(NodeId(7))
            ),
            FullscreenTarget::Waveform
        );
        assert_eq!(
            default_fullscreen_target_for_context(
                AppScreen::Workbench,
                Some(PopoutPanel::Inspector),
                false,
                Some(NodeId(7))
            ),
            FullscreenTarget::Inspector
        );
        assert_eq!(
            default_fullscreen_target_for_context(
                AppScreen::Workbench,
                Some(PopoutPanel::Guide),
                false,
                Some(NodeId(7))
            ),
            FullscreenTarget::Lesson
        );
        assert_eq!(
            default_fullscreen_target_for_context(
                AppScreen::Workbench,
                None,
                true,
                Some(NodeId(7))
            ),
            FullscreenTarget::Lesson
        );
        assert_eq!(
            default_fullscreen_target_for_context(
                AppScreen::TechTree,
                None,
                false,
                Some(NodeId(7))
            ),
            FullscreenTarget::CampaignMap
        );
        assert_eq!(
            default_fullscreen_target_for_context(
                AppScreen::Workbench,
                None,
                false,
                Some(NodeId(7))
            ),
            FullscreenTarget::Node(NodeId(7))
        );
        assert_eq!(
            default_fullscreen_target_for_context(AppScreen::Workbench, None, false, None),
            FullscreenTarget::Board
        );
    }
}
