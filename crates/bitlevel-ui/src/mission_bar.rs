//! Top bar (52px): `‹ 1.02 ›`, mission title, goal sentence, check pips, an optional bench-mode
//! switch (only when the mission allows more than one mode), icon buttons for unlocked tools,
//! the brief button, and the amber primary `Test` button.

use crate::app::{
    BitLevelApp, CodeSplitMode, CopyShareCode, FullscreenTarget, OpenProject, PasteShareCode,
    PopoutPanel, SaveProject,
};
use crate::controller::{AppScreen, BenchMode};
use crate::payoff;
use crate::theme::{self, FocusRing as _};
use gpui_kit::component::Selectable;
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::menu::DropdownMenu;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

/// Fixed height of the top bar.
pub const HEIGHT: f32 = 52.0;

/// Above this many checks the pip row collapses to the `n/m` count alone.
const MAX_PIPS: usize = 12;

/// Evaluate and cache `(passing, total)` truth-table checks on `app.checks_cache`,
/// keyed by `(netlist_hash, input_generation)`.
pub fn cached_truth_checks(app: &mut BitLevelApp) -> (usize, usize) {
    let vectors = app.controller.active_truth_table_vectors();
    if vectors.is_empty() {
        return app
            .controller
            .last_verification
            .as_ref()
            .map(|r| (r.passed_tests, r.total_tests))
            .unwrap_or((0, 0));
    }

    let hash_key = app.controller.netlist_hash.map(|h| h.0).unwrap_or(0);
    let gen_key = app.controller.input_generation;
    if let Some((cached_hash, cached_gen, passed, total)) = app.checks_cache
        && cached_hash == hash_key
        && cached_gen == gen_key
    {
        return (passed, total);
    }

    let rows = app.controller.evaluate_truth_table_live();
    let total = rows.len();
    let passed = rows.iter().filter(|r| r.matched).count();
    app.checks_cache = Some((hash_key, gen_key, passed, total));
    (passed, total)
}

/// Title-case a string only when it is written in all caps (`CARGO HATCH` -> `Cargo Hatch`).
pub(crate) fn soften_caps(raw: &str) -> String {
    if raw.chars().any(|c| c.is_lowercase()) {
        return raw.to_string();
    }
    raw.split(' ')
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => first.to_string() + &chars.as_str().to_lowercase(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `(title, goal, technical_spec)` for a sandbox bench.
pub(crate) fn sandbox_header_copy(
    project_title: Option<&str>,
    preset: Option<&bitlevel_curriculum::SandboxPreset>,
    mission_goal: Option<&str>,
    is_doom: bool,
) -> (String, String, Option<String>) {
    let title = project_title
        .map(ToOwned::to_owned)
        .or_else(|| preset.map(|p| p.title.clone()))
        .unwrap_or_else(|| "Sandbox".into());
    let goal = mission_goal
        .map(str::trim)
        .filter(|g| !g.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            preset
                .filter(|_| is_doom)
                .map(|p| p.description.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| {
            if is_doom {
                "Design a 32-bit RV32IM CPU, check it against the RISC-V test kit, then plug it into the Doom machine and play.".into()
            } else {
                "Free bench: build anything.".into()
            }
        });
    let spec = preset
        .filter(|_| is_doom)
        .map(|p| p.subtitle.trim().to_string())
        .filter(|s| !s.is_empty());
    (soften_caps(&title), goal, spec)
}

/// `(level id, title, goal sentence, technical spec)` for the active mission or sandbox preset.
/// The goal sentence is the plain-language objective when one exists; the spec is then the
/// precise technical goal, shown on hover.
pub(crate) fn mission_header_copy(
    app: &BitLevelApp,
) -> (Option<String>, String, String, Option<String>) {
    let mission = app.controller.active_mission.as_ref();
    match app.controller.active_level() {
        Some(level) if app.controller.screen != AppScreen::Sandbox => {
            let title = mission
                .map(|m| m.codename.clone())
                .unwrap_or_else(|| level.title.clone());
            let goal = mission
                .map(|m| m.goal.clone())
                .filter(|g| !g.trim().is_empty())
                .unwrap_or_else(|| {
                    if !level.summary.trim().is_empty() {
                        level.summary.trim().to_string()
                    } else {
                        level.subtitle.trim().to_string()
                    }
                });
            match bitlevel_curriculum::mission_objective(&level.id) {
                Some(plain) => (Some(level.id.0.clone()), soften_caps(&title), plain.into(), Some(goal)),
                None => (Some(level.id.0.clone()), soften_caps(&title), goal, None),
            }
        }
        _ => {
            let preset = app
                .controller
                .active_sandbox_idx
                .and_then(|i| app.controller.sandbox_presets.get(i));
            let (title, goal, spec) = sandbox_header_copy(
                app.controller.project_title.as_deref(),
                preset,
                mission.map(|m| m.goal.as_str()),
                app.controller.is_doom_sandbox(),
            );
            (None, title, goal, spec)
        }
    }
}

/// Bench modes the player can switch between right now. Locked modes are hidden, and the code
/// modes stay hidden until code is unlocked (unless already active, e.g. after Replay in Verilog).
pub(crate) fn visible_bench_modes(app: &BitLevelApp) -> Vec<BenchMode> {
    let code_unlocked = app.controller.is_code_unlocked();
    let active = app.controller.bench_mode;
    app.controller
        .allowed_bench_modes()
        .into_iter()
        .filter(|(m, lock)| {
            lock.is_none() && (*m == BenchMode::Build || code_unlocked || *m == active)
        })
        .map(|(m, _)| m)
        .collect()
}

/// Tooltip: sentence-case label plus an optional mono shortcut.
pub(crate) fn tooltip(
    label: &'static str,
    shortcut: Option<&'static str>,
    _window: &mut Window,
    cx: &mut App,
) -> AnyView {
    struct Tip(&'static str, Option<&'static str>);
    impl Render for Tip {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .h_flex()
                .gap_2()
                .px_2()
                .py_1()
                .rounded(px(4.0))
                .bg(rgb(theme::STEEL_600))
                .text_size(px(theme::T13))
                .text_color(rgb(theme::INK))
                .child(self.0)
                .when_some(self.1, |el, key| {
                    el.child(
                        div()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(theme::T11))
                            .text_color(rgb(theme::INK_3))
                            .child(key),
                    )
                })
        }
    }
    cx.new(|_| Tip(label, shortcut)).into()
}

/// 16px stroke icons (1.5px, one style) for the top-bar tool buttons.
#[derive(Clone, Copy)]
enum Glyph {
    Prev,
    Next,
    Code,
    Wave,
    Die,
    Inspect,
    Map,
    Share,
}

fn glyph(kind: Glyph, color_hex: u32) -> AnyElement {
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let (x, y) = (b.origin.x.as_f32(), b.origin.y.as_f32());
            let p = |dx: f32, dy: f32| point(px(x + dx), px(y + dy));
            let mut s = PathBuilder::stroke(px(1.5));
            match kind {
                Glyph::Prev => {
                    s.move_to(p(10.0, 3.5));
                    s.line_to(p(5.5, 8.0));
                    s.line_to(p(10.0, 12.5));
                }
                Glyph::Next => {
                    s.move_to(p(6.0, 3.5));
                    s.line_to(p(10.5, 8.0));
                    s.line_to(p(6.0, 12.5));
                }
                Glyph::Code => {
                    s.move_to(p(5.0, 4.0));
                    s.line_to(p(1.5, 8.0));
                    s.line_to(p(5.0, 12.0));
                    s.move_to(p(11.0, 4.0));
                    s.line_to(p(14.5, 8.0));
                    s.line_to(p(11.0, 12.0));
                    s.move_to(p(9.0, 3.0));
                    s.line_to(p(7.0, 13.0));
                }
                Glyph::Wave => {
                    s.move_to(p(1.0, 11.5));
                    s.line_to(p(4.0, 11.5));
                    s.line_to(p(4.0, 4.5));
                    s.line_to(p(8.0, 4.5));
                    s.line_to(p(8.0, 11.5));
                    s.line_to(p(12.0, 11.5));
                    s.line_to(p(12.0, 4.5));
                    s.line_to(p(15.0, 4.5));
                }
                Glyph::Die => {
                    s.move_to(p(4.0, 4.0));
                    s.line_to(p(12.0, 4.0));
                    s.line_to(p(12.0, 12.0));
                    s.line_to(p(4.0, 12.0));
                    s.close();
                    for t in [6.5_f32, 9.5] {
                        s.move_to(p(t, 1.5));
                        s.line_to(p(t, 4.0));
                        s.move_to(p(t, 12.0));
                        s.line_to(p(t, 14.5));
                        s.move_to(p(1.5, t));
                        s.line_to(p(4.0, t));
                        s.move_to(p(12.0, t));
                        s.line_to(p(14.5, t));
                    }
                }
                Glyph::Inspect => {
                    for (row, knob) in [(4.0_f32, 10.0_f32), (8.0, 5.0), (12.0, 11.0)] {
                        s.move_to(p(2.0, row));
                        s.line_to(p(knob - 1.5, row));
                        s.move_to(p(knob + 1.5, row));
                        s.line_to(p(14.0, row));
                        s.move_to(p(knob - 1.5, row - 1.75));
                        s.line_to(p(knob - 1.5, row + 1.75));
                        s.line_to(p(knob + 1.5, row + 1.75));
                        s.line_to(p(knob + 1.5, row - 1.75));
                        s.close();
                    }
                }
                Glyph::Map => {
                    s.move_to(p(1.5, 3.5));
                    s.line_to(p(5.5, 2.0));
                    s.line_to(p(10.5, 3.5));
                    s.line_to(p(14.5, 2.0));
                    s.line_to(p(14.5, 12.5));
                    s.line_to(p(10.5, 14.0));
                    s.line_to(p(5.5, 12.5));
                    s.line_to(p(1.5, 14.0));
                    s.close();
                    s.move_to(p(5.5, 2.0));
                    s.line_to(p(5.5, 12.5));
                    s.move_to(p(10.5, 3.5));
                    s.line_to(p(10.5, 14.0));
                }
                Glyph::Share => {
                    s.move_to(p(8.0, 10.0));
                    s.line_to(p(8.0, 1.5));
                    s.move_to(p(5.0, 4.5));
                    s.line_to(p(8.0, 1.5));
                    s.line_to(p(11.0, 4.5));
                    s.move_to(p(3.0, 7.5));
                    s.line_to(p(3.0, 14.0));
                    s.line_to(p(13.0, 14.0));
                    s.line_to(p(13.0, 7.5));
                }
            }
            if let Ok(path) = s.build() {
                window.paint_path(path, rgb(color_hex));
            }
        },
    )
    .w(px(16.0))
    .h(px(16.0))
    .flex_shrink_0()
    .into_any_element()
}

/// Quiet 28px square button holding a glyph or a short text legend.
fn icon_button(id: &'static str, active: bool, enabled: bool) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(28.0))
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .rounded(px(4.0))
        .bg(if active {
            rgb(theme::STEEL_950)
        } else {
            rgba(0x0000_0000)
        })
        .when(enabled, |el| {
            el.cursor(CursorStyle::PointingHand)
                .hover(|s| s.bg(rgb(theme::STEEL_600)))
                .active(|s| s.bg(rgb(theme::STEEL_950)))
                .focus_ring()
        })
        .when(!enabled, |el| el.opacity(0.35))
}

/// An [`icon_button`] that opens a gpui-kit dropdown menu (menus need a `Selectable` trigger).
#[derive(IntoElement)]
struct MenuTrigger {
    base: Stateful<Div>,
    open: bool,
}

impl Selectable for MenuTrigger {
    fn selected(mut self, selected: bool) -> Self {
        self.open = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.open
    }
}

impl Styled for MenuTrigger {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl InteractiveElement for MenuTrigger {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.base.interactivity()
    }
}

impl RenderOnce for MenuTrigger {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.base.when(self.open, |el| el.bg(rgb(theme::STEEL_950)))
    }
}

impl DropdownMenu for MenuTrigger {}

/// Save / open / share menu. On a mission, saving writes a copy that opens as a sandbox project.
fn render_project_menu(in_sandbox: bool, action_focus: FocusHandle) -> impl IntoElement {
    let save_label = if in_sandbox { "Save as…" } else { "Save a copy…" };
    MenuTrigger {
        base: icon_button("hud-project", false, true)
            .tooltip(|w, cx| tooltip("Save and share", None, w, cx))
            .child(glyph(Glyph::Share, theme::INK_2)),
        open: false,
    }
    .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
        menu.action_context(action_focus.clone())
            .menu(save_label, Box::new(SaveProject))
            .menu("Open…", Box::new(OpenProject))
            .separator()
            .menu("Copy share code", Box::new(CopyShareCode))
            .menu("Paste share code", Box::new(PasteShareCode))
    })
}

/// Icon colour for a tool button.
fn icon_ink(active: bool) -> u32 {
    if active { theme::AMBER } else { theme::INK_2 }
}

/// Check pips (8px squares) plus a short `n/m` count.
fn render_checks(passed: usize, total: usize, last_failed: bool, max_pips: usize) -> Div {
    let all_pass = total > 0 && passed == total;
    let mut row = div().h_flex().items_center().gap(px(3.0));
    if total <= max_pips {
        for i in 0..total {
            let lit = i < passed;
            row = row.child(div().size(px(8.0)).rounded(px(2.0)).bg(if lit {
                rgb(theme::SIG_ONE)
            } else if last_failed {
                theme::rgba_hex(theme::SIG_X, 0.55)
            } else {
                rgb(theme::STEEL_600)
            }));
        }
    }
    row.child(
        div()
            .ml_1()
            .font_family(theme::FONT_MONO)
            .text_size(px(theme::T13))
            .text_color(if all_pass {
                rgb(theme::SIG_ONE)
            } else {
                rgb(theme::INK_3)
            })
            .whitespace_nowrap()
            .child(format!("{passed}/{total}")),
    )
}

/// Segmented Build / Verilog / Firmware switch (only rendered for 2+ visible modes).
fn render_mode_switch(
    modes: &[BenchMode],
    active: BenchMode,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let mut seg = div()
        .h_flex()
        .flex_shrink_0()
        .h(px(28.0))
        .p(px(2.0))
        .gap(px(2.0))
        .rounded(px(5.0))
        .bg(rgb(theme::STEEL_900));
    for &mode in modes {
        let (id, label, key) = bench_mode_meta(mode);
        let selected = mode == active;
        seg = seg.child(
            div()
                .id(id)
                .h_full()
                .px_2p5()
                .flex()
                .items_center()
                .rounded(px(3.0))
                .text_size(px(theme::T13))
                .whitespace_nowrap()
                .cursor(CursorStyle::PointingHand)
                .when(selected, |el| {
                    el.bg(rgb(theme::STEEL_600))
                        .text_color(rgb(theme::INK))
                        .font_weight(FontWeight::MEDIUM)
                })
                .when(!selected, |el| {
                    el.text_color(rgb(theme::INK_3))
                        .hover(|s| s.text_color(rgb(theme::INK)))
                })
                .focus_ring()
                .tooltip(move |w, cx| tooltip(label, Some(key), w, cx))
                .on_click(cx.listener(move |app, _, window, cx| {
                    app.switch_bench_mode(mode, window, cx);
                }))
                .child(label),
        );
    }
    seg
}

/// Render the 52px top bar.
pub fn render(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    // Narrow windows keep the goal readable by dropping long pip rows (the count stays).
    let max_pips = if window.viewport_size().width.as_f32() < 1280.0 {
        4
    } else {
        MAX_PIPS
    };
    let map_open = app.active_popout == Some(PopoutPanel::Map);
    let has_prev = app.prev_level_id().is_some();
    let has_next = app.next_level_id().is_some();
    let (level_id, title, goal, spec) = mission_header_copy(app);
    let payoff_caption = payoff::caption(app);

    let (passed, total) = cached_truth_checks(app);
    let last_failed = app
        .controller
        .last_verification
        .as_ref()
        .is_some_and(|r| !r.passed);

    let modes = visible_bench_modes(app);
    let active_mode = app.controller.bench_mode;

    let code_open = app.code_layout != CodeSplitMode::Hidden;
    let wave_open = app.active_popout == Some(PopoutPanel::Waveform);
    let die_open = app.active_popout == Some(PopoutPanel::AsicDie);
    let insp_open = app.active_popout == Some(PopoutPanel::Inspector);
    let show_code = app.controller.is_code_unlocked() || code_open;
    let show_wave = app.controller.is_waveform_unlocked() || wave_open;
    let show_die = app.controller.is_asic_unlocked() || die_open;
    let show_insp = app.controller.is_inspector_unlocked() || insp_open;
    let brief_open = app.brief_open;
    let in_sandbox = app.controller.screen == AppScreen::Sandbox;

    // Left: ‹ 1.02 › + title
    let nav = div()
        .h_flex()
        .items_center()
        .flex_shrink_0()
        .when_some(level_id, |row, id| {
            row.child(
                icon_button("hud-prev-lvl", false, has_prev)
                    .tooltip(|w, cx| tooltip("Previous mission", None, w, cx))
                    .when(has_prev, |b| {
                        b.on_click(cx.listener(|app, _, window, cx| {
                            app.navigate_prev_level(window, cx);
                        }))
                    })
                    .child(glyph(Glyph::Prev, theme::INK_2)),
            )
            .child(
                div()
                    .id("hud-level-id")
                    .px_1()
                    .rounded(px(3.0))
                    .font_family(theme::FONT_MONO)
                    .text_size(px(theme::T13))
                    .text_color(if map_open {
                        rgb(theme::AMBER)
                    } else {
                        rgb(theme::INK_3)
                    })
                    .cursor(CursorStyle::PointingHand)
                    .hover(|s| s.text_color(rgb(theme::INK)))
                    .focus_ring()
                    .tooltip(|w, cx| tooltip("Mission map", Some("⌘M"), w, cx))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.toggle_popout(PopoutPanel::Map, cx);
                    }))
                    .child(id),
            )
            .child(
                icon_button("hud-next-lvl", false, has_next)
                    .tooltip(|w, cx| tooltip("Next mission", None, w, cx))
                    .when(has_next, |b| {
                        b.on_click(cx.listener(|app, _, window, cx| {
                            app.navigate_next_level(window, cx);
                        }))
                    })
                    .child(glyph(Glyph::Next, theme::INK_2)),
            )
        })
        .child(
            div()
                .ml_2()
                .font_family(theme::FONT_DISPLAY)
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(theme::T20))
                .text_color(rgb(theme::INK))
                .whitespace_nowrap()
                .child(title),
        );

    // Middle: one goal sentence (or the live payoff caption), up to two lines.
    let goal_el = div()
        .id("mission-goal")
        .when_some(spec, |el, spec| {
            el.tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(format!("Spec: {spec}")).build(window, cx)
            })
        })
        .flex_1()
        .min_w_0()
        .pl_2()
        .text_size(px(14.0))
        .line_height(px(18.0))
        .line_clamp(2)
        .text_color(if payoff_caption.is_some() {
            rgb(theme::AMBER)
        } else {
            rgb(theme::INK_2)
        })
        .child(payoff_caption.unwrap_or_else(|| goal.into()));

    // Tools: only what this mission has unlocked.
    let tool =
        |id: &'static str, g: Glyph, open: bool, label: &'static str, key: Option<&'static str>| {
            icon_button(id, open, true)
                .tooltip(move |w, cx| tooltip(label, key, w, cx))
                .child(glyph(g, icon_ink(open)))
        };
    let tools = div()
        .h_flex()
        .items_center()
        .gap_0p5()
        .flex_shrink_0()
        .when(show_code, |row| {
            row.child(
                tool(
                    "hud-code",
                    Glyph::Code,
                    code_open,
                    "Code editor",
                    Some("⌘B"),
                )
                .on_click(cx.listener(|app, _, _, cx| app.toggle_code_split(cx))),
            )
        })
        .when(show_wave, |row| {
            row.child(
                tool("hud-wave", Glyph::Wave, wave_open, "Waveform", Some("⌘W")).on_click(
                    cx.listener(|app, _, _, cx| app.toggle_popout(PopoutPanel::Waveform, cx)),
                ),
            )
        })
        .when(show_die, |row| {
            row.child(
                tool("hud-die", Glyph::Die, die_open, "Chip layout", Some("⌘D")).on_click(
                    cx.listener(|app, _, _, cx| app.toggle_popout(PopoutPanel::AsicDie, cx)),
                ),
            )
        })
        .when(show_insp, |row| {
            row.child(
                tool(
                    "hud-insp",
                    Glyph::Inspect,
                    insp_open,
                    "Inspector",
                    Some("⌘I"),
                )
                .on_click(
                    cx.listener(|app, _, _, cx| app.toggle_popout(PopoutPanel::Inspector, cx)),
                ),
            )
        })
        .child(render_project_menu(in_sandbox, app.focus_handle.clone()))
        .child(
            tool("hud-map", Glyph::Map, map_open, "Mission map", Some("⌘M"))
                .on_click(cx.listener(|app, _, _, cx| app.toggle_popout(PopoutPanel::Map, cx))),
        )
        .child(
            icon_button("hud-brief-btn", brief_open, true)
                .tooltip(|w, cx| tooltip("Mission brief", Some("?"), w, cx))
                .on_click(cx.listener(|app, _, _, cx| app.toggle_brief(cx)))
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(icon_ink(brief_open)))
                .child("?"),
        )
        .when(app.controller.screen != AppScreen::TechTree, |row| {
            let board_fs = app.is_fullscreen_target(&FullscreenTarget::Board);
            row.child(
                icon_button("hud-board-fullscreen", board_fs, true)
                    .tooltip(|w, cx| tooltip("Fullscreen board", Some("⌘⇧F"), w, cx))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.toggle_fullscreen_target(FullscreenTarget::Board, cx);
                    }))
                    .text_size(px(14.0))
                    .text_color(rgb(icon_ink(board_fs)))
                    .child("⤢"),
            )
        })
        .child(
            icon_button("hud-window-fullscreen", false, true)
                .tooltip(|w, cx| tooltip("Fullscreen window", Some("⌘⌃F"), w, cx))
                .on_click(|_, window, _| {
                    window.toggle_fullscreen();
                })
                .text_size(px(14.0))
                .text_color(rgb(theme::INK_2))
                .child("⛶"),
        );

    let test_btn = div()
        .id("hud-verify-btn")
        .h_flex()
        .items_center()
        .gap_2()
        .flex_shrink_0()
        .h(px(32.0))
        .px_3p5()
        .rounded(px(5.0))
        .cursor(CursorStyle::PointingHand)
        .bg(rgb(theme::AMBER))
        .text_color(rgb(theme::STEEL_950))
        .hover(|s| s.bg(rgb(theme::LAMP_AMBER_TOP)))
        .active(|s| s.bg(rgb(theme::LAMP_AMBER_BOT)))
        .focus_ring_on_fill()
        .tooltip(|w, cx| tooltip("Test every case", Some("⌘⏎"), w, cx))
        .on_click(cx.listener(|app, _, window, cx| app.run_verify(window, cx)))
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child("Test"),
        )
        .child(
            div()
                .font_family(theme::FONT_MONO)
                .text_size(px(theme::T11))
                .opacity(0.7)
                .child("⌘⏎"),
        );

    div()
        .h_flex()
        .items_center()
        .w_full()
        .h(px(HEIGHT))
        .flex_shrink_0()
        .px_2()
        .gap_3()
        .bg(rgb(theme::STEEL_800))
        .child(nav)
        .child(goal_el)
        .when(total > 0, |row| {
            row.child(render_checks(passed, total, last_failed, max_pips))
        })
        .when(modes.len() > 1, |row| {
            row.child(render_mode_switch(&modes, active_mode, cx))
        })
        .child(tools)
        .child(test_btn)
        .into_any_element()
}

/// Element id, label and shortcut for each bench mode.
fn bench_mode_meta(mode: BenchMode) -> (&'static str, &'static str, &'static str) {
    match mode {
        BenchMode::Build => ("mode-btn-build", "Build", "⌘1"),
        BenchMode::VerilogHw => ("mode-btn-vhw", "Verilog", "⌘2"),
        BenchMode::Firmware => ("mode-btn-fw", "Firmware", "⌘3"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn bench_mode_meta_covers_all_positions() {
        assert_eq!(bench_mode_meta(BenchMode::Build).1, "Build");
        assert_eq!(bench_mode_meta(BenchMode::VerilogHw).1, "Verilog");
        assert_eq!(bench_mode_meta(BenchMode::Firmware).1, "Firmware");
    }

    #[::core::prelude::v1::test]
    fn top_bar_height_matches_design() {
        assert_eq!(HEIGHT, 52.0);
    }

    #[::core::prelude::v1::test]
    fn soften_caps_only_touches_all_caps() {
        assert_eq!(soften_caps("CARGO HATCH"), "Cargo Hatch");
        assert_eq!(soften_caps("Bit Abacus"), "Bit Abacus");
        assert_eq!(soften_caps("NAND"), "Nand");
    }

    #[::core::prelude::v1::test]
    fn doom_sandbox_does_not_show_free_bench_copy() {
        let doom = bitlevel_curriculum::fast_track::doom_preset();
        let (title, goal, spec) = sandbox_header_copy(None, Some(&doom), None, true);
        assert_eq!(title, "Run Doom");
        assert!(!goal.contains("Free bench"), "unexpected copy: {goal}");
        assert!(goal.contains("RV32IM") && goal.contains("Doom"), "{goal}");
        assert_eq!(spec.as_deref(), Some("Your RISC-V CPU vs. the 1993 classic"));

        let (_title, free_goal, free_spec) = sandbox_header_copy(None, None, None, false);
        assert_eq!(free_goal, "Free bench: build anything.");
        assert_eq!(free_spec, None);
    }
}
