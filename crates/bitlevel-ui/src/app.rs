//! Root GPUI application view (`BitLevelApp`) implementing BitLevel's Solder-Mask Flight Bench:
//! 72px avionics Mission Bar, 56px+240px KSP-style Parts Bay (responsive flyout < 1180px),
//! 40px Bench-Mode Selector (`BUILD` / `VERILOG -> HARDWARE` / `FIRMWARE`), live PCB Canvas +
//! resizable Code Editor, 300px Machine Bay (248px < 1320px), docked 120px Test Panel, and
//! floating overlays (`Payoff`, `Brief`, `Map`, `Waveform`, `AsicDie`, `Inspector`, status toast).

use crate::asic_floorplan;
use crate::campaign_map;
use crate::coachmarks;
use crate::guide_steps;
use crate::code_editor;
use crate::contraptions;
use crate::controller::{AppScreen, BenchMode, EditorTab, GameController};
use crate::external_editor::ExternalEditorBridge;
use crate::inspector_panel;
use crate::materials::{self, Elevation, PlateKind};
use crate::mission_bar;
use crate::parts_bay::{self, PartCategory};
use crate::payoff;
use crate::schematic_canvas;
use crate::tech_tree;
use crate::theme;
use crate::truth_table_strip;
use crate::vim_editor::VimState;
use crate::waveform_view;
use bitlevel_core::{LevelId, LevelMode, SchematicNodeKind, TierId};
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::input::EditorState;
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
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
        OpenExternalEditor,
        QuitApp,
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
        KeyBinding::new("cmd-e", OpenExternalEditor, Some("BitLevelApp")),
        KeyBinding::new("cmd-q", QuitApp, Some("BitLevelApp")),
    ]);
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
}

impl LaunchConfig {
    /// Parse `--level <id>`, `--view <campaign|workbench|asic>`, and `--sandbox <0|1|2>`.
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
    pub machine_bay_open: bool,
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
        let controller = GameController::new();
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
            machine_bay_open: true,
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
        };

        // Apply optional CLI launch flags (--sandbox, --level, --view)
        if let Some(sandbox_idx) = launch.sandbox_idx {
            app.select_sandbox(sandbox_idx, window, cx);
        } else if let Some(level_id) = launch.level_id {
            if app.controller.catalog.iter().any(|l| l.id == level_id) {
                app.select_level(level_id, window, cx);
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
        self.checks_cache = None;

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

        self.sync_editors_from_controller(window, cx);
        cx.notify();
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
        self.controller.load_reference_solution();
        self.checks_cache = None;
        if self.controller.active_tab.is_code_tab() && self.code_layout == CodeSplitMode::Hidden {
            self.code_layout = CodeSplitMode::Split;
            self.center_view_mode = CenterViewMode::SplitSchematicCode;
        }
        self.sync_editors_from_controller(window, cx);
        self.set_status(
            "Reference solution loaded. Press Test Circuit (⌘⏎).",
            false,
            cx,
        );
    }

    /// Pull code edits, execute full verification on the active level, and run payoff or status toast.
    pub fn run_verify(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pull_active_editor_into_controller(cx);
        let report = self.controller.verify_current_level();
        self.checks_cache = None;
        payoff::on_verify_result(self, &report, window, cx);
        if !report.passed {
            self.set_status(
                format!(
                    "{} of {} checks pass. Red columns show where.",
                    report.passed_tests, report.total_tests
                ),
                true,
                cx,
            );
        }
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

    /// Display a transient status message in the bottom status strip.
    pub fn set_status(&mut self, msg: impl Into<String>, is_error: bool, cx: &mut Context<Self>) {
        self.status_banner = Some(StatusBanner {
            message: msg.into().into(),
            is_error,
        });
        cx.notify();
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Never intercept typing while an embedded code editor holds focus.
        if self.is_code_editor_focused(window, cx) {
            return;
        }

        let key = ev.keystroke.key.as_str();
        let mods = &ev.keystroke.modifiers;

        if key == "escape" {
            if payoff::handle_escape(self, cx) {
                return;
            }
            if self.brief_open {
                self.brief_open = false;
                cx.notify();
                return;
            }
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
            if self.active_popout.is_some() {
                self.active_popout = None;
                cx.notify();
                return;
            }
            if self.code_layout == CodeSplitMode::Float {
                self.code_layout = CodeSplitMode::Hidden;
                cx.notify();
                return;
            }
            if self.status_banner.is_some() {
                self.status_banner = None;
                cx.notify();
                return;
            }
            if self.controller.selected_node.is_some() {
                self.controller.selected_node = None;
                cx.notify();
                return;
            }
        }

        // `Tab` collapses or opens the parts bay drawer
        if key == "tab" && !mods.platform && !mods.control && !mods.alt {
            self.parts_bay_open = !self.parts_bay_open;
            cx.notify();
            return;
        }

        // Keys `1`..`6` select the corresponding parts bay category
        if !mods.platform && !mods.control && !mods.alt && !mods.shift && key.len() == 1 {
            let b = key.as_bytes()[0];
            if (b'1'..=b'6').contains(&b) {
                let slot = b - b'0';
                let verilog_mode = self.controller.bench_mode == BenchMode::VerilogHw;
                if let Some(cat) = PartCategory::from_shortcut_slot(slot, verilog_mode) {
                    self.parts_category = cat;
                    self.parts_bay_open = true;
                    cx.notify();
                    return;
                }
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
            && self.controller.board_is_editable()
            && self.controller.selected_node.is_some()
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
            && key.eq_ignore_ascii_case("z")
            && self.controller.board_is_editable()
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
        let win_w = window.viewport_size().width.as_f32();
        let machine_w = if win_w < 1320.0 {
            248.0
        } else {
            contraptions::BAY_W
        };

        let is_verilog_hw = self.controller.bench_mode == BenchMode::VerilogHw;

        let main_stage: AnyElement = if is_verilog_hw && self.code_layout != CodeSplitMode::Full {
            // In VERILOG -> HARDWARE mode, code stays on the left and live hardware on the right
            h_resizable("vhw-code-board")
                .child(resizable_panel().child(code_editor::render(self, window, cx)))
                .child(resizable_panel().child(schematic_canvas::render(self, window, cx)))
                .into_any_element()
        } else {
            match self.code_layout {
                CodeSplitMode::Hidden => schematic_canvas::render(self, window, cx),
                CodeSplitMode::Split => h_resizable("split-schematic-code")
                    .child(resizable_panel().child(schematic_canvas::render(self, window, cx)))
                    .child(resizable_panel().child(code_editor::render(self, window, cx)))
                    .into_any_element(),
                CodeSplitMode::Full => div()
                    .relative()
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .child(code_editor::render(self, window, cx))
                    .child(
                        div()
                            .absolute()
                            .bottom(px(12.0))
                            .right(px(14.0))
                            .h_flex()
                            .gap_1p5()
                            .child(
                                materials::plate_button(
                                    "code-full-to-split",
                                    "SPLIT VIEW",
                                    PlateKind::Secondary,
                                    false,
                                )
                                .h(px(28.0))
                                .on_click(cx.listener(
                                    |app, _, _, cx| {
                                        app.code_layout = CodeSplitMode::Split;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                materials::plate_button(
                                    "code-full-to-board",
                                    "BOARD",
                                    PlateKind::Secondary,
                                    false,
                                )
                                .h(px(28.0))
                                .on_click(cx.listener(
                                    |app, _, _, cx| {
                                        app.code_layout = CodeSplitMode::Hidden;
                                        app.controller.active_tab = EditorTab::Schematic;
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                    .into_any_element(),
                CodeSplitMode::Float => div()
                    .relative()
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .child(schematic_canvas::render(self, window, cx))
                    .child(
                        materials::panel(Elevation::Floating)
                            .id("floating-code-modal")
                            .absolute()
                            .top(px(16.0))
                            .right(px(16.0))
                            .w(relative(0.58))
                            .h(relative(0.76))
                            .overflow_hidden()
                            .border_color(rgb(theme::STEEL_RIM_HI))
                            .child(code_editor::render(self, window, cx)),
                    )
                    .into_any_element(),
            }
        };

        let mission_bar = mission_bar::render(self, window, cx);
        let mode_selector = mission_bar::render_mode_selector(self, window, cx);
        let parts_bay = parts_bay::render(self, window, cx);
        let parts_flyout = parts_bay::render_flyout(self, window, cx);
        let machine_bay = if self.machine_bay_open {
            contraptions::render_bay(self, window, cx)
        } else {
            None
        };
        let test_panel = if self.code_layout != CodeSplitMode::Full {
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
                    .border_0()
                    .border_t_1()
                    .border_color(rgb(theme::STEEL_RIM_HI))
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
                            .border_color(rgb(theme::STEEL_RIM_HI))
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
                    .border_color(rgb(theme::STEEL_RIM_HI))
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

        // Fixed slots: mission bar / [rail+bay | mode selector over board | machine bay] /
        // docked test panel, with overlays anchored below the mission bar.
        let board_area = div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(theme::MASK_DEEP))
            .child(main_stage)
            .children(guide_steps::render(self, window, cx))
            .children(status_toast);

        let board_column = div()
            .v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(mode_selector)
            .child(board_area);

        let middle_row = div()
            .relative()
            .h_flex()
            .items_stretch() // h_flex defaults to items_center, which collapses the board column
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(parts_bay)
            .child(board_column)
            .when_some(machine_bay, |row, bay| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .w(px(machine_w))
                        .h_full()
                        .border_l_1()
                        .border_color(rgb(theme::STEEL_500))
                        .child(bay),
                )
            })
            .children(parts_flyout);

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

    /// Render the bottom-left floating toast (3px left accent bar + path-drawn check or cross).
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
                .left(px(16.0))
                .bottom(px(54.0))
                .max_w(px(460.0))
                .h_flex()
                .items_center()
                .gap_2p5()
                .pr_2()
                .pl_0()
                .py_1p5()
                .overflow_hidden()
                .border_color(rgb(theme::STEEL_RIM_HI))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(div().w(px(3.0)).h(px(24.0)).bg(rgb(accent_hex)))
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
        let body = match self.controller.screen {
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
        };

        div()
            .v_flex()
            .size_full()
            .bg(rgb(theme::STEEL_950))
            .text_color(rgb(theme::INK))
            .key_context("BitLevelApp")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|app, _: &VerifyLevel, window, cx| {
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
            .on_action(cx.listener(|app, _: &OpenExternalEditor, _, cx| {
                app.open_active_in_external_editor(cx);
            }))
            .on_action(cx.listener(|_app, _: &QuitApp, _, cx| {
                cx.quit();
            }))
            .on_key_down(cx.listener(|app, ev: &KeyDownEvent, window, cx| {
                app.handle_key_down(ev, window, cx);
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
