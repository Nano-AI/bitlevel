//! Root GPUI application view (`BitLevelApp`) coordinating native macOS window chrome,
//! keyboard shortcuts, CLI launch routing, resizable workbench docks, embedded code editors,
//! external editor hot-reload polling, and Phase 3B view modules.

use crate::asic_floorplan;
use crate::code_editor;
use crate::controller::{AppScreen, EditorTab, GameController};
use crate::external_editor::ExternalEditorBridge;
use crate::inspector_panel;
use crate::lesson_panel;
use crate::schematic_canvas;
use crate::tech_tree;
use crate::theme;
use crate::waveform_view;
use bitlevel_core::{LevelId, LevelMode, TierId};
use gpui_kit::component::input::EditorState;
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::StyledExt as _;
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
        OpenExternalEditor,
        QuitApp,
    ]
);

/// Register native macOS / cross-platform command shortcuts for BitLevel.
///
/// Global commands (`Cmd+Enter`, `Cmd+1/2/3`, `Cmd+E`, `Cmd+Q`) work anywhere in the window.
/// Context-sensitive workspace keys (`Space` step clock, `Cmd+Z` / `Cmd+Shift+Z` schematic undo/redo)
/// are handled in [`BitLevelApp::handle_key_down`] only when no embedded code editor is focused so
/// typing and editing inside Verilog / ASM / Tiny-C buffers is never intercepted.
pub fn register_keybindings(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-enter", VerifyLevel, Some("BitLevelApp")),
        KeyBinding::new("ctrl-enter", VerifyLevel, Some("BitLevelApp")),
        KeyBinding::new("cmd-1", ViewCampaignTree, Some("BitLevelApp")),
        KeyBinding::new("cmd-2", ViewWorkbench, Some("BitLevelApp")),
        KeyBinding::new("cmd-3", ViewAsicDie, Some("BitLevelApp")),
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

/// Center workbench display mode.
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

/// Root GPUI window entity owning [`GameController`], embedded [`EditorState`]s, and
/// [`ExternalEditorBridge`].
pub struct BitLevelApp {
    pub controller: GameController,
    pub verilog_editor: Entity<EditorState>,
    pub asm_editor: Entity<EditorState>,
    pub pio_editor: Entity<EditorState>,
    pub tiny_c_editor: Entity<EditorState>,
    pub external_editor: ExternalEditorBridge,
    pub status_banner: Option<StatusBanner>,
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

        // Background timer polling external editor saves (Zed / VS Code) every 250ms
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let keep_going = cx
                    .update(|window, cx| {
                        this.update(cx, |app, cx| {
                            app.poll_external_editor(window, cx);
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
            show_lesson_drawer: true,
            show_waveform_dock: true,
            show_inspector_dock: true,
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
                    format!("Unknown CLI level '{}'. Opened Campaign Tree.", level_id),
                    true,
                    cx,
                );
            }
        }

        if let Some(view) = launch.initial_view {
            match view {
                LaunchView::Campaign => {
                    app.controller.screen = AppScreen::TechTree;
                }
                LaunchView::Workbench => {
                    if app.controller.screen == AppScreen::TechTree {
                        app.controller.screen = AppScreen::Workbench;
                    }
                    if app.center_view_mode == CenterViewMode::AsicFloorplan {
                        app.center_view_mode = CenterViewMode::Schematic;
                    }
                }
                LaunchView::Asic => {
                    if app.controller.screen == AppScreen::TechTree {
                        app.controller.screen = AppScreen::Workbench;
                    }
                    app.center_view_mode = CenterViewMode::AsicFloorplan;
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

    /// Select a campaign level, adapt workbench panels to its tier/mode, and refresh editors.
    pub fn select_level(&mut self, id: LevelId, window: &mut Window, cx: &mut Context<Self>) {
        let is_tier6 = id.0.starts_with("6.") || id.0 == "T6-SKIP";
        let is_high_tier = id.0.starts_with("4.")
            || id.0.starts_with("5.")
            || is_tier6
            || matches!(id.0.as_str(), "T4-SKIP" | "T5-SKIP");

        self.controller.select_level(id);
        self.show_asic_floorplan = is_tier6;
        if is_high_tier {
            self.show_inspector_dock = true;
        }
        self.center_view_mode = self
            .controller
            .active_level()
            .map(|lvl| default_center_mode(lvl.mode))
            .unwrap_or(CenterViewMode::Schematic);

        self.sync_editors_from_controller(window, cx);
        self.status_banner = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Open a sandbox preset and refresh all embedded editors.
    pub fn select_sandbox(&mut self, preset_idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.controller.select_sandbox(preset_idx);
        self.show_asic_floorplan = preset_idx == 2;
        self.show_inspector_dock = true;
        self.center_view_mode = match preset_idx {
            0 => CenterViewMode::SplitSchematicCode,
            1 => CenterViewMode::Code,
            _ => CenterViewMode::AsicFloorplan,
        };
        self.sync_editors_from_controller(window, cx);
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
        self.controller
            .catalog
            .get(idx + 1)
            .map(|l| l.id.clone())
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
            self.controller
                .catalog
                .get(idx - 1)
                .map(|l| l.id.clone())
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
                        "Level {} is locked. Clear its prerequisites or enable Free Explore in the Campaign Tree.",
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
        self.controller.sync_and_simulate();
        self.sync_editors_from_controller(window, cx);
        self.set_status("Workspace reset to starter template.", false, cx);
    }

    /// Apply the level's worked reference skeleton/solution so learners can inspect working code.
    pub fn apply_reference_solution(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.controller.load_reference_solution();
        if self.controller.active_tab.is_code_tab()
            && self.center_view_mode == CenterViewMode::Schematic
        {
            self.center_view_mode = CenterViewMode::Code;
        }
        self.sync_editors_from_controller(window, cx);
        self.set_status(
            "Reference solution loaded. Inspect the design or press Verify to run checks.",
            false,
            cx,
        );
    }

    /// Pull code edits, execute full verification on the active level, and update status banner.
    pub fn run_verify(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.pull_active_editor_into_controller(cx);
        let report = self.controller.verify_current_level();
        if report.passed {
            self.set_status(
                format!(
                    "Verification passed ({}/{} checks, {} medal(s)).",
                    report.passed_tests,
                    report.total_tests,
                    report.earned_medals.len()
                ),
                false,
                cx,
            );
        } else {
            self.set_status(
                format!(
                    "Verification failed ({}/{} passed). Inspect the failing test vectors and waveform.",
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
                    format!("Opened {} in {name}. Live hot-reload is active.", path.display()),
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

    fn handle_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Never intercept Space or Cmd+Z while typing inside a code editor buffer.
        if self.is_code_editor_focused(window, cx) {
            return;
        }

        let key = ev.keystroke.key.as_str();
        let mods = &ev.keystroke.modifiers;

        if key == "escape" && self.status_banner.is_some() {
            self.status_banner = None;
            cx.notify();
            return;
        }

        if key == "space" && !mods.platform && !mods.control && !mods.alt {
            if self.controller.screen != AppScreen::TechTree {
                self.controller.step_clock();
                cx.notify();
            }
            return;
        }

        if (mods.platform || mods.control) && key.eq_ignore_ascii_case("z") {
            if mods.shift {
                self.controller.redo();
            } else {
                self.controller.undo();
            }
            cx.notify();
        }
    }

    fn render_top_nav(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let summary = self.controller.campaign_summary();
        let is_tree = self.controller.screen == AppScreen::TechTree;
        let is_asic_view = !is_tree && self.center_view_mode == CenterViewMode::AsicFloorplan;
        let is_workbench = !is_tree && !is_asic_view;
        let ext_name = self.external_editor.detected_editor().display_name();

        let (tier_accent, level_breadcrumb) = match self.controller.active_level() {
            Some(l) if self.controller.screen != AppScreen::Sandbox => (
                theme::tier_color(l.tier),
                format!("{}  {}", l.id, l.title),
            ),
            _ => {
                let title = self
                    .controller
                    .active_sandbox_idx
                    .and_then(|i| self.controller.sandbox_presets.get(i))
                    .map(|p| p.title.clone())
                    .unwrap_or_else(|| "Sandbox".into());
                (rgb(theme::ACCENT_SECONDARY), title)
            }
        };

        let has_prev = self.prev_level_id().is_some();
        let has_next = self.next_level_id().is_some();

        div()
            .h_flex()
            .justify_between()
            .items_center()
            .h_10()
            .px_3()
            .gap_3()
            .bg(rgb(theme::BG_TOOLBAR))
            .border_b_1()
            .border_color(rgb(theme::BORDER_DEFAULT))
            // Left: Brand + Segmented Primary View Switcher (⌘1 / ⌘2 / ⌘3)
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .flex_shrink_0()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_1p5()
                            .pr_2()
                            .child(
                                div()
                                    .size_2()
                                    .rounded_full()
                                    .bg(rgb(theme::ACCENT_PRIMARY)),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(theme::TEXT_PRIMARY))
                                    .child("BitLevel"),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .p_0p5()
                            .gap_0p5()
                            .rounded_md()
                            .bg(rgb(theme::BG_VOID))
                            .border_1()
                            .border_color(rgb(theme::BORDER_SUBTLE))
                            .child(
                                theme::ghost_btn("nav-campaign-tree", "Campaign", is_tree)
                                    .child(theme::kbd_cap("⌘1", false))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.controller.screen = AppScreen::TechTree;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                theme::ghost_btn("nav-workbench", "Workbench", is_workbench)
                                    .child(theme::kbd_cap("⌘2", false))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        if app.controller.screen == AppScreen::TechTree {
                                            app.controller.screen = AppScreen::Workbench;
                                        }
                                        if app.center_view_mode == CenterViewMode::AsicFloorplan {
                                            app.center_view_mode = CenterViewMode::Schematic;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                theme::ghost_btn("nav-asic-die", "ASIC Die", is_asic_view)
                                    .child(theme::kbd_cap("⌘3", false))
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        if app.controller.screen == AppScreen::TechTree {
                                            app.controller.screen = AppScreen::Workbench;
                                        }
                                        app.center_view_mode = CenterViewMode::AsicFloorplan;
                                        app.show_asic_floorplan = true;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            // Center: Active Level Breadcrumb + Prev/Next Navigation
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_1p5()
                    .min_w_0()
                    .overflow_hidden()
                    .child(
                        theme::ghost_btn("nav-prev-lvl", "←", false)
                            .opacity(if has_prev { 1.0 } else { 0.4 })
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.navigate_prev_level(window, cx);
                            })),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .min_w_0()
                            .overflow_hidden()
                            .h_7()
                            .px_2p5()
                            .rounded_sm()
                            .bg(rgb(theme::BG_SURFACE))
                            .border_1()
                            .border_color(rgb(theme::BORDER_SUBTLE))
                            .child(
                                div()
                                    .size(px(7.0))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(tier_accent),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme::TEXT_PRIMARY))
                                    .child(level_breadcrumb),
                            ),
                    )
                    .child(
                        theme::ghost_btn("nav-next-lvl", "→", false)
                            .opacity(if has_next { 1.0 } else { 0.4 })
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.navigate_next_level(window, cx);
                            })),
                    ),
            )
            // Right: Quiet Dock Toggles, Open in Zed (⌘E), Single Primary Verify CTA (⌘⏎), XP
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_1p5()
                    .flex_shrink_0()
                    .when(!is_tree, |bar| {
                        bar.child(
                            theme::ghost_btn("toggle-lesson", "Lesson", self.show_lesson_drawer)
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.show_lesson_drawer = !app.show_lesson_drawer;
                                    cx.notify();
                                })),
                        )
                        .child(
                            theme::ghost_btn("toggle-wave", "Wave", self.show_waveform_dock)
                                .on_click(cx.listener(|app, _, _, cx| {
                                    app.show_waveform_dock = !app.show_waveform_dock;
                                    cx.notify();
                                })),
                        )
                        .child(
                            theme::ghost_btn(
                                "toggle-insp",
                                "Inspector",
                                self.show_inspector_dock,
                            )
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.show_inspector_dock = !app.show_inspector_dock;
                                cx.notify();
                            })),
                        )
                        .child(div().w(px(1.0)).h_4().bg(rgb(theme::BORDER_SUBTLE)))
                    })
                    .child(
                        theme::action_btn("top-open-zed", format!("Open in {ext_name}"), None)
                            .child(theme::kbd_cap("⌘E", false))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.open_active_in_external_editor(cx);
                            })),
                    )
                    .child(
                        theme::action_btn("top-verify-btn", "Verify", Some(theme::SUCCESS))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(theme::kbd_cap("⌘⏎", true))
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.run_verify(window, cx);
                            })),
                    )
                    .child(theme::icon_pill(
                        format!("{} XP • {}★", summary.total_xp, summary.total_medals),
                        theme::BG_SURFACE,
                        theme::MEDAL_GOLD,
                    )),
            )
    }

    fn render_center_mode_bar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let mode = self.center_view_mode;
        let active_tab = self.controller.active_tab;

        div()
            .h_flex()
            .justify_between()
            .items_center()
            .h_8()
            .px_3()
            .gap_2()
            .bg(rgb(theme::BG_SURFACE))
            .border_b_1()
            .border_color(rgb(theme::BORDER_SUBTLE))
            .child(
                div().h_flex().items_center().gap_1().children(
                    [
                        CenterViewMode::Schematic,
                        CenterViewMode::Code,
                        CenterViewMode::SplitSchematicCode,
                        CenterViewMode::AsicFloorplan,
                    ]
                    .into_iter()
                    .map(|m| {
                        let id: SharedString = format!("center-mode-{m:?}").into();
                        theme::ghost_btn(id, m.label(), m == mode).on_click(cx.listener(
                            move |app, _, _, cx| {
                                app.pull_active_editor_into_controller(cx);
                                app.center_view_mode = m;
                                match m {
                                    CenterViewMode::Schematic => {
                                        app.controller.active_tab = EditorTab::Schematic;
                                    }
                                    CenterViewMode::Code | CenterViewMode::SplitSchematicCode => {
                                        if app.controller.active_tab == EditorTab::Schematic {
                                            app.controller.active_tab = EditorTab::Verilog;
                                        }
                                    }
                                    CenterViewMode::AsicFloorplan => {
                                        app.show_asic_floorplan = true;
                                    }
                                }
                                app.controller.sync_and_simulate();
                                cx.notify();
                            },
                        ))
                    }),
                ),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_1()
                    .children(
                        [
                            EditorTab::Verilog,
                            EditorTab::Bl16Asm,
                            EditorTab::BitPioAsm,
                            EditorTab::TinyC,
                        ]
                        .into_iter()
                        .map(|tab| {
                            let selected = tab == active_tab
                                && matches!(
                                    mode,
                                    CenterViewMode::Code | CenterViewMode::SplitSchematicCode
                                );
                            let id: SharedString = format!("sub-lang-{tab:?}").into();
                            theme::ghost_btn(id, tab.label(), selected).on_click(cx.listener(
                                move |app, _, _, cx| {
                                    app.pull_active_editor_into_controller(cx);
                                    app.controller.active_tab = tab;
                                    if app.center_view_mode == CenterViewMode::Schematic
                                        || app.center_view_mode == CenterViewMode::AsicFloorplan
                                    {
                                        app.center_view_mode = CenterViewMode::Code;
                                    }
                                    app.controller.sync_and_simulate();
                                    cx.notify();
                                },
                            ))
                        }),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .pl_2()
                            .child(theme::kbd_cap("Space", false))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::TEXT_MUTED))
                                    .child("Step"),
                            ),
                    ),
            )
    }

    fn render_workbench(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let center_body: AnyElement = match self.center_view_mode {
            CenterViewMode::Schematic => schematic_canvas::render(self, window, cx),
            CenterViewMode::Code => code_editor::render(self, window, cx),
            CenterViewMode::SplitSchematicCode => h_resizable("split-schematic-code")
                .child(resizable_panel().child(schematic_canvas::render(self, window, cx)))
                .child(resizable_panel().child(code_editor::render(self, window, cx)))
                .into_any_element(),
            CenterViewMode::AsicFloorplan => asic_floorplan::render(self, window, cx),
        };

        let center_pane = div()
            .v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .child(self.render_center_mode_bar(cx))
            .child(
                div()
                    .flex_1()
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(center_body),
            );

        let center_with_wave: AnyElement = if self.show_waveform_dock {
            v_resizable("workbench-center-rows")
                .child(resizable_panel().child(center_pane))
                .child(
                    resizable_panel()
                        .size(px(220.0))
                        .child(waveform_view::render(self, window, cx)),
                )
                .into_any_element()
        } else {
            center_pane.into_any_element()
        };

        let mut cols = h_resizable("workbench-columns");
        if self.show_lesson_drawer {
            cols = cols.child(
                resizable_panel()
                    .size(px(340.0))
                    .child(lesson_panel::render(self, window, cx)),
            );
        }
        cols = cols.child(resizable_panel().child(center_with_wave));

        if self.show_inspector_dock {
            let right_col: AnyElement = if self.show_asic_floorplan
                && self.center_view_mode != CenterViewMode::AsicFloorplan
            {
                v_resizable("workbench-right-rows")
                    .child(resizable_panel().child(inspector_panel::render(self, window, cx)))
                    .child(
                        resizable_panel()
                            .size(px(280.0))
                            .child(asic_floorplan::render(self, window, cx)),
                    )
                    .into_any_element()
            } else {
                div()
                    .size_full()
                    .overflow_hidden()
                    .child(inspector_panel::render(self, window, cx))
                    .into_any_element()
            };
            cols = cols.child(resizable_panel().size(px(320.0)).child(right_col));
        }

        cols.into_any_element()
    }
}

impl Render for BitLevelApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.controller.screen {
            AppScreen::TechTree => tech_tree::render(self, window, cx),
            AppScreen::Workbench | AppScreen::Sandbox => self.render_workbench(window, cx),
        };

        let banner = self.status_banner.as_ref().map(|b| {
            let accent = if b.is_error {
                rgb(theme::DANGER)
            } else {
                rgb(theme::SUCCESS)
            };
            div()
                .h_flex()
                .justify_between()
                .items_center()
                .px_3()
                .py_1()
                .bg(rgb(theme::BG_VOID))
                .border_t_1()
                .border_color(accent)
                .child(
                    div()
                        .h_flex()
                        .items_center()
                        .gap_2()
                        .child(div().size(px(6.0)).rounded_full().bg(accent))
                        .child(div().text_xs().text_color(accent).child(b.message.clone())),
                )
                .child(
                    div()
                        .id("dismiss-status")
                        .px_2()
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .hover(|s| s.text_color(rgb(theme::TEXT_PRIMARY)))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.status_banner = None;
                            cx.notify();
                        }))
                        .child("×"),
                )
        });

        div()
            .v_flex()
            .size_full()
            .bg(rgb(theme::BG_VOID))
            .text_color(rgb(theme::TEXT_PRIMARY))
            .key_context("BitLevelApp")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|app, _: &VerifyLevel, window, cx| {
                app.run_verify(window, cx);
            }))
            .on_action(cx.listener(|app, _: &ViewCampaignTree, _, cx| {
                app.controller.screen = AppScreen::TechTree;
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &ViewWorkbench, _, cx| {
                if app.controller.screen == AppScreen::TechTree {
                    app.controller.screen = AppScreen::Workbench;
                }
                if app.center_view_mode == CenterViewMode::AsicFloorplan {
                    app.center_view_mode = CenterViewMode::Schematic;
                }
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &ViewAsicDie, _, cx| {
                if app.controller.screen == AppScreen::TechTree {
                    app.controller.screen = AppScreen::Workbench;
                }
                app.center_view_mode = CenterViewMode::AsicFloorplan;
                app.show_asic_floorplan = true;
                cx.notify();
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
            .child(self.render_top_nav(cx))
            .child(
                div()
                    .flex_1()
                    .size_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(body),
            )
            .children(banner)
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
