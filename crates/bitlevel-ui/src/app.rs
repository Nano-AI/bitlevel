//! Root GPUI application view (`BitLevelApp`) coordinating top-level navigation chrome,
//! resizable workbench docks, embedded code editors, external editor hot-reload polling,
//! and Phase 3B view modules.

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
            Self::Schematic => "Schematic Canvas",
            Self::Code => "Code Editor",
            Self::SplitSchematicCode => "Split Schematic + Code",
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

        Self {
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
                        "Level {} is locked — clear current prerequisites or enable Free Explore in Tech Tree.",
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
        self.set_status("Reset workspace to starter template.", false, cx);
    }

    /// Apply the level's worked reference skeleton/solution so learners can inspect working code.
    pub fn apply_reference_solution(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.controller.load_reference_solution();
        if self.controller.active_tab.is_code_tab() && self.center_view_mode == CenterViewMode::Schematic {
            self.center_view_mode = CenterViewMode::Code;
        }
        self.sync_editors_from_controller(window, cx);
        self.set_status(
            "Loaded reference solution — inspect, run simulation, or click Verify & Submit.",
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
                    "Verified PASS ({}/{}) — {} medal(s) earned!",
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
                    "Verification failed ({}/{} passed) — inspect test vectors & waveform.",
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
                    format!("Opened {} in {name} (live hot-reload active)", path.display()),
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
                format!("Hot-reloaded {} from external editor", update.path.display()),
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
            .h(px(44.0))
            .px_3()
            .gap_3()
            .bg(rgb(theme::BG_TOOLBAR))
            .border_b_1()
            .border_color(rgb(theme::BORDER_DEFAULT))
            // Left: Brand + Primary Screen Switchers
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_1()
                            .pr_2()
                            .child(
                                div()
                                    .size(px(8.0))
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
                        theme::action_btn(
                            "nav-campaign-tree",
                            "Campaign Tree",
                            if is_tree {
                                Some(theme::ACCENT_PRIMARY)
                            } else {
                                None
                            },
                        )
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.controller.screen = AppScreen::TechTree;
                            cx.notify();
                        })),
                    )
                    .child(
                        theme::action_btn(
                            "nav-workbench",
                            "Workbench",
                            if is_workbench {
                                Some(theme::ACCENT_PRIMARY)
                            } else {
                                None
                            },
                        )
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
                        theme::action_btn(
                            "nav-asic-die",
                            "ASIC Die",
                            if is_asic_view {
                                Some(theme::MEDAL_SILICON)
                            } else {
                                None
                            },
                        )
                        .on_click(cx.listener(|app, _, _, cx| {
                            if app.controller.screen == AppScreen::TechTree {
                                app.controller.screen = AppScreen::Workbench;
                            }
                            app.center_view_mode = CenterViewMode::AsicFloorplan;
                            app.show_asic_floorplan = true;
                            cx.notify();
                        })),
                    ),
            )
            // Center: Active Level Breadcrumb + Prev/Next Navigation
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        theme::action_btn("nav-prev-lvl", "← Prev", None)
                            .opacity(if has_prev { 1.0 } else { 0.45 })
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.navigate_prev_level(window, cx);
                            })),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py(px(4.0))
                            .rounded_sm()
                            .bg(rgb(theme::BG_SURFACE))
                            .border_1()
                            .border_color(rgb(theme::BORDER_DEFAULT))
                            .child(div().size(px(7.0)).rounded_full().bg(tier_accent))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::TEXT_PRIMARY))
                                    .child(level_breadcrumb),
                            ),
                    )
                    .child(
                        theme::action_btn("nav-next-lvl", "Next →", None)
                            .opacity(if has_next { 1.0 } else { 0.45 })
                            .on_click(cx.listener(|app, _, window, cx| {
                                app.navigate_next_level(window, cx);
                            })),
                    ),
            )
            // Right: Dock Toggles, Open in Zed, Verify CTA, XP/Medals Pill
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .when(!is_tree, |bar| {
                        bar.child(
                            theme::action_btn(
                                "toggle-lesson",
                                "Lesson",
                                if self.show_lesson_drawer {
                                    Some(theme::BG_ACTIVE)
                                } else {
                                    None
                                },
                            )
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.show_lesson_drawer = !app.show_lesson_drawer;
                                cx.notify();
                            })),
                        )
                        .child(
                            theme::action_btn(
                                "toggle-wave",
                                "Wave",
                                if self.show_waveform_dock {
                                    Some(theme::BG_ACTIVE)
                                } else {
                                    None
                                },
                            )
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.show_waveform_dock = !app.show_waveform_dock;
                                cx.notify();
                            })),
                        )
                        .child(
                            theme::action_btn(
                                "toggle-insp",
                                "Inspector",
                                if self.show_inspector_dock {
                                    Some(theme::BG_ACTIVE)
                                } else {
                                    None
                                },
                            )
                            .text_color(rgb(theme::TEXT_PRIMARY))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.show_inspector_dock = !app.show_inspector_dock;
                                cx.notify();
                            })),
                        )
                    })
                    .child(
                        theme::action_btn("top-open-zed", format!("Open in {ext_name}"), None)
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.open_active_in_external_editor(cx);
                            })),
                    )
                    .child(
                        theme::action_btn(
                            "top-verify-btn",
                            "Verify & Submit",
                            Some(theme::SUCCESS),
                        )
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
            .px_3()
            .py(px(5.0))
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
                        let accent = if m == mode {
                            Some(theme::ACCENT_PRIMARY)
                        } else {
                            None
                        };
                        let id: SharedString = format!("center-mode-{m:?}").into();
                        theme::action_btn(id, m.label(), accent).on_click(cx.listener(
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
                div().h_flex().items_center().gap_1().children(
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
                        theme::action_btn(
                            id,
                            tab.label(),
                            if selected {
                                Some(theme::ACCENT_SECONDARY)
                            } else {
                                None
                            },
                        )
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.pull_active_editor_into_controller(cx);
                            app.controller.active_tab = tab;
                            if app.center_view_mode == CenterViewMode::Schematic
                                || app.center_view_mode == CenterViewMode::AsicFloorplan
                            {
                                app.center_view_mode = CenterViewMode::Code;
                            }
                            app.controller.sync_and_simulate();
                            cx.notify();
                        }))
                    }),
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
            .child(self.render_center_mode_bar(cx))
            .child(div().flex_1().size_full().overflow_hidden().child(center_body));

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
            let mut right_col = div()
                .v_flex()
                .size_full()
                .child(
                    div()
                        .flex_1()
                        .size_full()
                        .overflow_hidden()
                        .child(inspector_panel::render(self, window, cx)),
                );
            if self.show_asic_floorplan && self.center_view_mode != CenterViewMode::AsicFloorplan {
                right_col = right_col.child(asic_floorplan::render(self, window, cx));
            }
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
                .py(px(5.0))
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
                        .cursor_pointer()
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
            .track_focus(&self.focus_handle)
            .child(self.render_top_nav(cx))
            .child(div().flex_1().size_full().overflow_hidden().child(body))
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
