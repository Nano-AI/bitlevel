//! Root GPUI application view (`BitLevelApp`) coordinating navigation, top toolbar, embedded
//! code editors, external editor polling, and Phase 3B dockable panels.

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
use bitlevel_core::LevelId;
use gpui_kit::component::input::EditorState;
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::StyledExt as _;
use gpui_kit::*;
use std::time::Duration;

/// Transient status bar notification shown after exports, external-editor sync, or verification.
#[derive(Debug, Clone)]
pub struct StatusBanner {
    pub message: SharedString,
    pub is_error: bool,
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

    /// Select a campaign level and refresh all embedded editors.
    pub fn select_level(&mut self, id: LevelId, window: &mut Window, cx: &mut Context<Self>) {
        let is_tier6 = id.0.starts_with("6.") || id.0 == "T6-SKIP";
        self.controller.select_level(id);
        self.show_asic_floorplan = is_tier6;
        self.sync_editors_from_controller(window, cx);
        cx.notify();
    }

    /// Open a sandbox preset and refresh all embedded editors.
    pub fn select_sandbox(&mut self, preset_idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.controller.select_sandbox(preset_idx);
        self.show_asic_floorplan = preset_idx == 2;
        self.sync_editors_from_controller(window, cx);
        cx.notify();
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
                    "Verification failed ({}/{} passed) — inspect diagnostics & waveform.",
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

    /// Display a transient status message in the top toolbar.
    pub fn set_status(&mut self, msg: impl Into<String>, is_error: bool, cx: &mut Context<Self>) {
        self.status_banner = Some(StatusBanner {
            message: msg.into().into(),
            is_error,
        });
        cx.notify();
    }

    fn render_top_toolbar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let level_label = self
            .controller
            .active_level()
            .map(|l| format!("{} — {}", l.id, l.title))
            .unwrap_or_else(|| "BitLevel Sandbox".into());
        let active_tab = self.controller.active_tab;
        let is_tech_tree = self.controller.screen == AppScreen::TechTree;

        div()
            .h_flex()
            .justify_between()
            .items_center()
            .px_3()
            .py(px(6.0))
            .bg(rgb(theme::BG_TOOLBAR))
            .border_b_1()
            .border_color(rgb(theme::BORDER_SUBTLE))
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme::ACCENT_PRIMARY))
                            .child("BITLEVEL"),
                    )
                    .child(
                        theme::action_btn(
                            "nav-tech-tree",
                            if is_tech_tree { "Workbench" } else { "Tech Tree" },
                            None,
                        )
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.controller.screen = if app.controller.screen == AppScreen::TechTree {
                                AppScreen::Workbench
                            } else {
                                AppScreen::TechTree
                            };
                            cx.notify();
                        })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::TEXT_SECONDARY))
                            .child(level_label),
                    ),
            )
            .child(
                div().h_flex().items_center().gap_1().children(
                    [
                        EditorTab::Schematic,
                        EditorTab::Verilog,
                        EditorTab::Bl16Asm,
                        EditorTab::BitPioAsm,
                        EditorTab::TinyC,
                    ]
                    .into_iter()
                    .map(|tab| {
                        let accent = if tab == active_tab && !is_tech_tree {
                            Some(theme::ACCENT_PRIMARY)
                        } else {
                            None
                        };
                        let id: SharedString = format!("tab-{tab:?}").into();
                        theme::action_btn(id, tab.label(), accent).on_click(cx.listener(
                            move |app, _, _window, cx| {
                                app.pull_active_editor_into_controller(cx);
                                app.controller.active_tab = tab;
                                if app.controller.screen == AppScreen::TechTree {
                                    app.controller.screen = AppScreen::Workbench;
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
                    .gap_2()
                    .child(theme::action_btn("btn-step", "Step", None).on_click(cx.listener(
                        |app, _, _, cx| {
                            app.controller.step_clock();
                            cx.notify();
                        },
                    )))
                    .child(theme::action_btn("btn-reset", "Reset", None).on_click(cx.listener(
                        |app, _, _, cx| {
                            app.controller.reset_sim();
                            cx.notify();
                        },
                    )))
                    .child(
                        theme::action_btn("btn-verify", "Verify", Some(theme::SUCCESS)).on_click(
                            cx.listener(|app, _, window, cx| {
                                app.run_verify(window, cx);
                            }),
                        ),
                    ),
            )
    }

    fn render_workbench(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let center_el = match self.controller.active_tab {
            EditorTab::Schematic => schematic_canvas::render(self, window, cx),
            _ => code_editor::render(self, window, cx),
        };

        let mut mid_row = h_resizable("workbench-columns");
        if self.show_lesson_drawer {
            mid_row = mid_row.child(
                resizable_panel()
                    .size(px(280.0))
                    .child(lesson_panel::render(self, window, cx)),
            );
        }
        mid_row = mid_row.child(resizable_panel().child(center_el));
        if self.show_inspector_dock {
            let mut right_col = div()
                .v_flex()
                .size_full()
                .child(div().flex_1().child(inspector_panel::render(self, window, cx)));
            if self.show_asic_floorplan {
                right_col = right_col.child(asic_floorplan::render(self, window, cx));
            }
            mid_row = mid_row.child(resizable_panel().size(px(300.0)).child(right_col));
        }

        if self.show_waveform_dock {
            v_resizable("workbench-rows")
                .child(resizable_panel().child(mid_row))
                .child(
                    resizable_panel()
                        .size(px(220.0))
                        .child(waveform_view::render(self, window, cx)),
                )
                .into_any_element()
        } else {
            mid_row.into_any_element()
        }
    }
}

impl Render for BitLevelApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.controller.screen {
            AppScreen::TechTree => tech_tree::render(self, window, cx),
            AppScreen::Workbench | AppScreen::Sandbox => self.render_workbench(window, cx),
        };

        let banner = self.status_banner.as_ref().map(|b| {
            let fg = if b.is_error {
                rgb(theme::DANGER)
            } else {
                rgb(theme::SUCCESS)
            };
            div()
                .h_flex()
                .justify_between()
                .items_center()
                .px_3()
                .py(px(4.0))
                .bg(rgb(theme::BG_VOID))
                .border_t_1()
                .border_color(rgb(theme::BORDER_SUBTLE))
                .text_xs()
                .text_color(fg)
                .child(b.message.clone())
        });

        div()
            .v_flex()
            .size_full()
            .bg(rgb(theme::BG_VOID))
            .text_color(rgb(theme::TEXT_PRIMARY))
            .track_focus(&self.focus_handle)
            .child(self.render_top_toolbar(cx))
            .child(div().flex_1().size_full().child(body))
            .children(banner)
    }
}
