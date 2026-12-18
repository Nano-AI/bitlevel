//! Guided mission steps: the concept card on mission start and the one-step-at-a-time card on the
//! board. Steps advance on their own by reading the live board and simulation every frame.
//!
//! Integration contract (owned by app.rs, do not move): `render` is called once per frame and its
//! element is added as an absolutely-positioned child of the board area (above the canvas).
//! `coachmarks::render_brief_sheet` reopens the concept card through [`render_concept`].
//!
//! Per-level session state (concept dismissed, collapsed, latched toggles) lives in a gpui
//! `Global` keyed by level id, so nothing is persisted and app.rs needs no extra fields.

use crate::app::{BitLevelApp, CodeSplitMode, FullscreenTarget};
use crate::controller::{AppScreen, BenchMode, GameController};
use crate::theme::FocusRing as _;
use crate::{lesson_panel, theme};
use bitlevel_core::{HintTier, PinId, PortDir, SchematicGraph, SchematicNodeKind};
use bitlevel_curriculum::{
    concept_for, guided_steps, translation_for, ConceptTable, GuideStep, StepCheck, Translation,
    PHRASEBOOK,
};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex, FocusTrapElement as _, Icon, StyledExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

const STEP_CARD_W: f32 = 360.0;
const CONCEPT_W: f32 = 540.0;
const INSET: f32 = 12.0;
/// Floating cards sit one flat tone above the board (DESIGN rule 8: no borders, shadows or glow).
const CARD_FILL: u32 = theme::STEEL_800;
const WELL_FILL: u32 = theme::STEEL_900;
/// Lighter amber for the primary button hover; pressed uses the darker lens tone.
const AMBER_HOVER: u32 = theme::LAMP_AMBER_TOP;
const AMBER_PRESSED: u32 = theme::LAMP_AMBER_BOT;
/// Board dim behind the concept card: enough to focus the card, the board stays readable.
const SCRIM_ALPHA: f32 = 0.55;

#[derive(Default)]
struct GuideState {
    levels: HashMap<String, LevelGuide>,
}

impl Global for GuideState {}

#[derive(Default)]
struct LevelGuide {
    concept_done: bool,
    collapsed: bool,
    learn_more: bool,
    /// Event steps (toggle a switch) that were seen while current.
    latched: HashSet<usize>,
    /// Input values when the current event step became current: `(step, values)`.
    event_base: Option<(usize, Vec<Option<u64>>)>,
    /// The "How to read goals" phrase list is open.
    phrasebook: bool,
    /// Switches of the "try it" preview, one per truth-table input column.
    try_inputs: Vec<bool>,
    /// Predicted output cells, row-major (`row * outputs + output`); `None` still shows "?".
    guesses: Vec<Option<bool>>,
    /// The prediction was checked; cells show right or wrong until "Try again".
    checked: bool,
}

fn level_key(app: &BitLevelApp) -> Option<String> {
    let ctl = &app.controller;
    if ctl.active_sandbox_idx.is_some() || ctl.screen == AppScreen::Sandbox {
        return None;
    }
    ctl.active_level().map(|l| l.id.0.clone())
}

fn guide<'a>(cx: &'a mut App, key: &str) -> &'a mut LevelGuide {
    cx.default_global::<GuideState>()
        .levels
        .entry(key.to_string())
        .or_default()
}

/// Board overlay for the current mission: the concept card until it is dismissed, then the step card.
pub fn render(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Option<AnyElement> {
    let key = level_key(app)?;
    if app.payoff.is_some() || app.code_layout == CodeSplitMode::Full || app.brief_open {
        return None;
    }
    if !guide(cx, &key).concept_done {
        return Some(render_concept(app, window, cx));
    }
    // Board steps only make sense while building on the board; in code modes the editor owns the left side.
    if app.controller.bench_mode != BenchMode::Build {
        return None;
    }
    Some(render_step_card(app, &key, cx))
}

// ---------------------------------------------------------------------------
// Step evaluation
// ---------------------------------------------------------------------------

fn is_event(check: &StepCheck) -> bool {
    matches!(check, StepCheck::Toggle { .. } | StepCheck::AllOn { .. })
}

fn event_ports(step: &GuideStep) -> Vec<String> {
    step.checks
        .iter()
        .flat_map(|c| match c {
            StepCheck::Toggle { port } => vec![port.clone()],
            StepCheck::AllOn { ports } => ports.clone(),
            _ => vec![],
        })
        .collect()
}

/// Index of the current step (`steps.len()` once everything is done). Latches event steps.
fn advance(ctl: &GameController, steps: &[GuideStep], g: &mut LevelGuide) -> usize {
    if test_passed(ctl) {
        return steps.len();
    }
    for (i, step) in steps.iter().enumerate() {
        if g.latched.contains(&i) {
            continue;
        }
        let structural = step
            .checks
            .iter()
            .filter(|c| !is_event(c))
            .all(|c| holds(ctl, c));
        if !structural {
            return i;
        }
        let ports = event_ports(step);
        if ports.is_empty() {
            continue;
        }
        let now: Vec<Option<u64>> = ports
            .iter()
            .map(|p| ctl.input_value(p).and_then(|v| v.to_u64()))
            .collect();
        let done = match &g.event_base {
            Some((idx, base)) if *idx == i => step.checks.iter().all(|c| match c {
                StepCheck::Toggle { port } => {
                    let k = ports.iter().position(|p| p == port).unwrap_or(0);
                    now[k] != base[k]
                }
                StepCheck::AllOn { ports: on } => on.iter().all(|p| {
                    let k = ports.iter().position(|q| q == p).unwrap_or(0);
                    now[k].is_some_and(|v| v != 0)
                }),
                _ => true,
            }),
            _ => {
                g.event_base = Some((i, now));
                false
            }
        };
        if !done {
            return i;
        }
        g.latched.insert(i);
        g.event_base = None;
    }
    steps.len()
}

fn test_passed(ctl: &GameController) -> bool {
    ctl.last_verification
        .as_ref()
        .is_some_and(|r| r.passed && r.level_id == ctl.active_level_id)
}

fn holds(ctl: &GameController, check: &StepCheck) -> bool {
    let g = ctl.board_graph();
    match check {
        StepCheck::Place { kind, n } => {
            g.nodes
                .iter()
                .filter(|node| matches!(&node.kind, SchematicNodeKind::Primitive(k) if k == kind))
                .count()
                >= *n
        }
        StepCheck::PlaceAny { n } => g.nodes.iter().filter(|node| is_part(&node.kind)).count() >= *n,
        StepCheck::Feeds { port, n } => port_pin(g, port, true)
            .map(|pin| {
                net_of(g, pin)
                    .into_iter()
                    .filter(|p| pin_is(g, *p, PortDir::Input, true))
                    .count()
            })
            .unwrap_or(0)
            >= *n,
        StepCheck::Drives { port } => drives(ctl, g, port),
        StepCheck::DriveAll => g.nodes.iter().all(|node| match &node.kind {
            SchematicNodeKind::OutputPort { name, .. } => drives(ctl, g, name),
            _ => true,
        }),
        StepCheck::TestPassed => test_passed(ctl),
        StepCheck::Toggle { .. } | StepCheck::AllOn { .. } => false,
    }
}

fn is_part(kind: &SchematicNodeKind) -> bool {
    matches!(
        kind,
        SchematicNodeKind::Primitive(_) | SchematicNodeKind::CustomComponent(_)
    )
}

/// The single pin of input (`input == true`) or output port `name`.
fn port_pin(g: &SchematicGraph, name: &str, input: bool) -> Option<PinId> {
    g.nodes.iter().find_map(|node| {
        let hit = match &node.kind {
            SchematicNodeKind::InputPort { name: n, .. } => input && n == name,
            SchematicNodeKind::OutputPort { name: n, .. } => !input && n == name,
            _ => false,
        };
        hit.then_some(PinId {
            node: node.id,
            index: 0,
        })
    })
}

/// Every pin wired (directly or through other wires) to `start`.
fn net_of(g: &SchematicGraph, start: PinId) -> HashSet<PinId> {
    let mut seen = HashSet::from([start]);
    let mut stack = vec![start];
    while let Some(p) = stack.pop() {
        for w in &g.wires {
            let other = if w.from == p {
                w.to
            } else if w.to == p {
                w.from
            } else {
                continue;
            };
            if seen.insert(other) {
                stack.push(other);
            }
        }
    }
    seen
}

/// Whether `pin` has direction `dir` and (when `on_part`) sits on a gate or chip.
fn pin_is(g: &SchematicGraph, pin: PinId, dir: PortDir, on_part: bool) -> bool {
    g.node(pin.node).is_some_and(|node| {
        (!on_part || is_part(&node.kind))
            && node.pins.get(pin.index as usize).is_some_and(|p| p.dir == dir)
    })
}

/// Output `port` is wired to some driver, or the simulator already resolves it to a known value.
fn drives(ctl: &GameController, g: &SchematicGraph, port: &str) -> bool {
    let wired = port_pin(g, port, false).is_some_and(|pin| {
        net_of(g, pin)
            .into_iter()
            .any(|p| p != pin && pin_is(g, p, PortDir::Output, false))
    });
    wired || ctl.output_value(port).is_some_and(|v| v.is_fully_known())
}

// ---------------------------------------------------------------------------
// Step card
// ---------------------------------------------------------------------------

fn render_step_card(app: &mut BitLevelApp, key: &str, cx: &mut Context<BitLevelApp>) -> AnyElement {
    let steps = guided_steps(&app.controller.active_level_id);
    let (current, collapsed) = {
        let g = guide(cx, key);
        (advance(&app.controller, &steps, g), g.collapsed)
    };
    let total = steps.len();
    let all_done = current >= total;
    let anim_id: SharedString = format!("guide-step-{key}-{current}").into();

    let dots = h_flex().gap(px(5.0)).children((0..total).map(|i| {
        let color = if i < current {
            theme::SIG_ONE
        } else if i == current {
            theme::AMBER
        } else {
            theme::STEEL_500
        };
        div().size(px(7.0)).rounded_full().bg(rgb(color))
    }));

    let chevron = icon_btn(
        "guide-collapse",
        if collapsed {
            IconName::ChevronDown
        } else {
            IconName::ChevronUp
        },
        if collapsed { "Show step" } else { "Hide step" },
    )
    .on_click(cx.listener({
        let key = key.to_string();
        move |_, _, _, cx| {
            let g = guide(cx, &key);
            g.collapsed = !g.collapsed;
            cx.notify();
        }
    }));

    let card = div()
        .id("guide-step-card")
        .absolute()
        .top(px(INSET))
        .left(px(INSET))
        .w(px(STEP_CARD_W))
        .flex()
        .flex_col()
        .gap_1p5()
        .px_3().py_2p5()
        .rounded(px(6.0))
        .bg(rgb(CARD_FILL))
        .text_color(rgb(theme::INK))
        // Clicks on the card never fall through to the board underneath.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

    if collapsed {
        let label = if all_done {
            "All steps done".to_string()
        } else {
            format!("Step {} of {}", current + 1, total)
        };
        return card
            .child(
                h_flex()
                    .gap_3()
                    .child(dots)
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(theme::T13))
                            .text_color(rgb(theme::INK_2))
                            .child(label),
                    )
                    .child(chevron),
            )
            .into_any_element();
    }

    let (glyph, text): (AnyElement, SharedString) = if all_done {
        (
            Icon::new(IconName::CircleCheck)
                .size(px(18.0))
                .text_color(rgb(theme::SIG_ONE))
                .into_any_element(),
            "Circuit verified. Every case passes.".into(),
        )
    } else {
        let step = &steps[current];
        (step_glyph(step), step.text.clone().into())
    };

    let failing_note = (!all_done && current + 1 == total)
        .then_some(app.controller.last_verification.as_ref())
        .flatten()
        .filter(|r| !r.passed && r.level_id == app.controller.active_level_id)
        .map(|r| {
            let failed = r.total_tests.saturating_sub(r.passed_tests);
            format!(
                "{failed} of {} cases fail. The table below shows which.",
                r.total_tests
            )
        });

    let headline = h_flex()
        .items_start()
        .gap_2p5()
        .child(
            div()
                .flex_shrink_0()
                .w(px(28.0))
                .h(px(20.0))
                .flex()
                .items_center()
                .justify_center()
                .child(glyph),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(theme::T15))
                .line_height(px(20.0))
                .font_weight(FontWeight::MEDIUM)
                .child(text),
        )
        .child(chevron);

    let body = div()
        .flex()
        .flex_col()
        .gap_2()
        .child(headline)
        .when_some(failing_note, |col, note| {
            col.child(
                h_flex()
                    .gap_2()
                    .pl(px(38.0))
                    .child(div().size(px(6.0)).rounded_full().bg(rgb(theme::SIG_X)))
                    .child(
                        div()
                            .text_size(px(theme::T13))
                            .text_color(rgb(theme::INK_2))
                            .child(note),
                    ),
            )
        });
    let body = fade_in(body, anim_id);

    let spec_hints = app
        .controller
        .active_level()
        .map(|l| l.hints.clone())
        .unwrap_or_default();
    let revealed = app.controller.revealed_hints.min(spec_hints.len());
    let hint_label = match revealed {
        0 => "Hint",
        n if n < spec_hints.len() => "Next hint",
        _ => "",
    };

    let footer = h_flex()
        .gap_3()
        .child(dots)
        .child(div().flex_1())
        .when(!all_done && !hint_label.is_empty(), |row| {
            row.child(
                ghost_btn("guide-hint", hint_label).on_click(cx.listener(|app, _, _, cx| {
                    app.controller.reveal_next_hint();
                    cx.notify();
                })),
            )
        });

    let hint_block = (revealed > 0 && !all_done).then(|| {
        let hint = &spec_hints[revealed - 1];
        let tier = match hint.tier {
            HintTier::ConceptPrimer => "Idea",
            HintTier::SocraticPrompt => "Question",
            HintTier::GhostBlueprint => "Blueprint",
            HintTier::WorkedWalkthrough => "Walkthrough",
        };
        div()
            .id("guide-hint-body")
            .flex()
            .flex_col()
            .gap_1()
            .p_2p5()
            .rounded(px(4.0))
            .bg(rgb(WELL_FILL))
            .max_h(px(220.0))
            .overflow_y_scroll()
            .child(
                div()
                    .text_size(px(theme::T11))
                    .text_color(rgb(theme::INK_3))
                    .child(format!("{tier} · hint {revealed} of {}", spec_hints.len())),
            )
            .children(hint.markdown.lines().filter(|l| !l.trim().is_empty()).map(|l| {
                div()
                    .text_size(px(theme::T13))
                    .line_height(px(19.0))
                    .text_color(rgb(theme::INK_2))
                    .child(l.replace("**", "").replace('`', ""))
            }))
    });

    card.child(body)
        .children(hint_block)
        .child(footer)
        .into_any_element()
}

fn step_glyph(step: &GuideStep) -> AnyElement {
    match step.checks.first() {
        Some(StepCheck::Place { kind, .. }) => crate::parts_bay::part_icon(
            &SchematicNodeKind::Primitive(kind.clone()),
            size(px(28.0), px(20.0)),
        ),
        Some(StepCheck::Toggle { .. } | StepCheck::AllOn { .. }) => switch_glyph(true).into_any_element(),
        Some(StepCheck::TestPassed) => kbd("⌘⏎").into_any_element(),
        _ => {
            // A wire: two pads joined by a trace.
            h_flex()
                .child(div().size(px(6.0)).rounded_full().bg(rgb(theme::PIN_GOLD)))
                .child(div().w(px(12.0)).h(px(2.0)).bg(rgb(theme::INK_2)))
                .child(div().size(px(6.0)).rounded_full().bg(rgb(theme::PIN_GOLD)))
                .into_any_element()
        }
    }
}

// ---------------------------------------------------------------------------
// Concept card
// ---------------------------------------------------------------------------

/// Concept card over a dimmed board. Used on mission start and when the player reopens the brief.
pub fn render_concept(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    let Some(spec) = app.controller.active_level().cloned() else {
        return div().into_any_element();
    };
    let key = spec.id.0.clone();
    let concept = concept_for(&spec);
    let learn_more = guide(cx, &key).learn_more;

    // Tab cycles inside the card; it opens with "Start building" focused (Enter starts).
    let (trap, start_focus) = theme::modal_focus_handles("guide-concept", window, cx);
    theme::hold_modal_focus(&trap, Some(&start_focus), window, cx);

    let dismiss = {
        let key = key.clone();
        move |app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>| {
            let g = guide(cx, &key);
            g.concept_done = true;
            g.learn_more = false;
            app.brief_open = false;
            window.focus(&app.focus_handle, cx);
            cx.notify();
        }
    };

    let translation = translation_for(&spec.id);
    // The predict exercise is the card's picture when the level has a small truth table;
    // otherwise the gate glyph alone.
    let picture = match concept.table.as_ref() {
        Some(t) => predict(t, concept.gate.as_ref(), translation.as_ref(), &key, cx),
        None => match concept.gate.as_ref() {
            Some(kind) => h_flex()
                .p_3()
                .rounded(px(4.0))
                .bg(rgb(WELL_FILL))
                .justify_center()
                .child(crate::parts_bay::part_icon(kind, size(px(88.0), px(56.0)))),
            None => div(),
        },
    };
    let translator = translation
        .as_ref()
        .map(|t| translator(t, guide(cx, &key).phrasebook, &key, cx));

    let lesson = learn_more.then(|| lesson_panel::render_markdown(&spec.lesson_markdown));

    // "The mission": what we're trying to make happen, in plain words, then the story that explains
    // what the board's switches and lamps are (e.g. who holds KEY 1).
    let objective = bitlevel_curriculum::mission_objective(&spec.id);
    let situation = app
        .controller
        .active_mission
        .as_ref()
        .map(|m| m.situation.clone())
        .filter(|s| !s.trim().is_empty());
    let story = (objective.is_some() || situation.is_some()).then(|| {
        div()
            .flex()
            .flex_col()
            .gap_1p5()
            .pb_3()
            .border_b_1()
            .border_color(rgb(theme::STEEL_600))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(theme::T13))
                            .text_color(rgb(theme::INK_3))
                            .child(format!("Mission {}", spec.id.0)),
                    )
                    .child(
                        ghost_btn("guide-concept-fullscreen", "⤢")
                            .px(px(6.0))
                            .tooltip(|w, cx| crate::mission_bar::tooltip("Fullscreen lesson", None, w, cx))
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.toggle_fullscreen_target(FullscreenTarget::Lesson, cx);
                            })),
                    ),
            )
            .when_some(objective, |el, text| {
                el.child(
                    div()
                        .text_size(px(17.0))
                        .line_height(px(24.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::INK))
                        .child(text),
                )
            })
            .when_some(situation, |el, text| {
                el.child(
                    div()
                        .text_size(px(theme::T15))
                        .line_height(px(22.0))
                        .text_color(rgb(theme::INK_2))
                        .child(text),
                )
            })
    });
    let has_story = story.is_some();
    let card = div()
        .id("guide-concept-card")
        .w_full()
        .max_w(px(CONCEPT_W))
        .max_h_full()
        .flex()
        .flex_col()
        .gap_4()
        .p_5()
        .rounded(px(6.0))
        .bg(rgb(CARD_FILL))
        .text_color(rgb(theme::INK))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_key_down(cx.listener({
            let dismiss = dismiss.clone();
            move |app, ev: &KeyDownEvent, window, cx| {
                if matches!(ev.keystroke.key.as_str(), "enter" | "escape") {
                    cx.stop_propagation();
                    dismiss(app, window, cx);
                }
            }
        }))
        .child(
            // Everything above the buttons scrolls, so "Start building" stays in reach on short windows.
            div()
                .id("guide-concept-body")
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_4()
                .pr_1()
                .children(story)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .child(section_label("The idea"))
                                .when(!has_story, |hdr| {
                                    hdr.child(
                                        ghost_btn("guide-concept-fullscreen-fallback", "⤢")
                                            .px(px(6.0))
                                            .tooltip(|w, cx| {
                                                crate::mission_bar::tooltip("Fullscreen lesson", None, w, cx)
                                            })
                                            .on_click(cx.listener(|app, _, _, cx| {
                                                app.toggle_fullscreen_target(FullscreenTarget::Lesson, cx);
                                            })),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .font_family(theme::FONT_DISPLAY)
                                .text_size(px(theme::T28))
                                .line_height(px(32.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(concept.headline.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(theme::T15))
                                .line_height(px(22.0))
                                .text_color(rgb(theme::INK_2))
                                .child(concept.idea.clone()),
                        ),
                )
                .children(translator)
                .child(picture)
                .children(lesson),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .gap_2()
                .child(
                    ghost_btn(
                        "guide-learn-more",
                        if learn_more { "Show less" } else { "Learn more" },
                    )
                    .on_click(cx.listener({
                        let key = key.clone();
                        move |_, _, _, cx| {
                            let g = guide(cx, &key);
                            g.learn_more = !g.learn_more;
                            cx.notify();
                        }
                    })),
                )
                .child(div().flex_1())
                .child(
                    primary_btn("guide-start", "Start building")
                        .track_focus(&start_focus)
                        .child(kbd_on_amber("⏎"))
                        .on_click(cx.listener(move |app, _, window, cx| dismiss(app, window, cx))),
                ),
        )
        .focus_trap("guide-concept-trap", &trap);

    let card = fade_in(card, format!("guide-concept-{key}").into());

    div()
        .id("guide-concept-scrim")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .p_4()
        .bg(theme::rgba_hex(theme::STEEL_950, SCRIM_ALPHA))
        // The scrim only blocks the board; the card stays the one thing to act on.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(card)
        .into_any_element()
}

fn section_label(text: &'static str) -> Div {
    div()
        .text_size(px(theme::T13))
        .text_color(rgb(theme::INK_3))
        .child(text)
}

/// "From words to logic": the goal sentence with its logic words marked, what each word becomes,
/// then the rewrite down to gates. The reusable phrase list sits behind "How to read goals".
fn translator(t: &Translation, open: bool, key: &str, cx: &mut Context<BitLevelApp>) -> Div {
    let mark = HighlightStyle {
        color: Some(rgb(theme::INK).into()),
        font_weight: Some(FontWeight::SEMIBOLD),
        background_color: Some(rgb(theme::STEEL_600).into()),
        ..Default::default()
    };
    let chip = |word: &'static str, gate: &'static str| {
        h_flex()
            .gap_1()
            .h(px(22.0))
            .px_1p5()
            .rounded(px(3.0))
            .bg(rgb(theme::STEEL_700))
            .text_size(px(theme::T13))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(word))
            .child(div().text_color(rgb(theme::INK_3)).child("→"))
            .child(div().font_family(theme::FONT_MONO).child(gate))
    };
    let last = t.steps.len() - 1;
    let rewrite = v_flex().gap_1().children(t.steps.iter().enumerate().skip(1).map(|(i, line)| {
        h_flex()
            .items_start()
            .gap_2()
            .text_size(px(theme::T13))
            .line_height(px(19.0))
            .child(div().text_color(rgb(theme::INK_3)).child("→"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(rgb(if i == last { theme::INK } else { theme::INK_2 }))
                    .when(i == last, |d| d.font_weight(FontWeight::MEDIUM))
                    .child(*line),
            )
    }));
    let phrases = open.then(|| {
        v_flex()
            .gap_1()
            .p_2p5()
            .rounded(px(4.0))
            .bg(rgb(WELL_FILL))
            .text_size(px(theme::T13))
            .line_height(px(19.0))
            .children(PHRASEBOOK.iter().map(|(phrase, logic, example)| {
                h_flex()
                    .items_start()
                    .gap_3()
                    .child(div().w(px(128.0)).flex_shrink_0().child(*phrase))
                    .child(
                        div()
                            .w(px(104.0))
                            .flex_shrink_0()
                            .font_family(theme::FONT_MONO)
                            .child(*logic),
                    )
                    .child(div().flex_1().min_w_0().text_color(rgb(theme::INK_3)).child(*example))
            }))
    });
    v_flex()
        .gap_2()
        .child(
            h_flex()
                .child(section_label("From words to logic"))
                .child(div().flex_1())
                .child(
                    ghost_btn(
                        "guide-phrasebook",
                        if open { "Hide phrases" } else { "How to read goals" },
                    )
                    .on_click(cx.listener({
                        let key = key.to_string();
                        move |_, _, _, cx| {
                            let g = guide(cx, &key);
                            g.phrasebook = !g.phrasebook;
                            cx.notify();
                        }
                    })),
                ),
        )
        .children(phrases)
        .child(
            div()
                .text_size(px(theme::T15))
                .line_height(px(22.0))
                .text_color(rgb(theme::INK_2))
                .child(StyledText::new(t.steps[0]).with_highlights(t.highlights().into_iter().map(|r| (r, mark)))),
        )
        .child(
            h_flex()
                .flex_wrap()
                .gap_1p5()
                .children(t.words.iter().map(|(w, g)| chip(w, g))),
        )
        .child(rewrite)
}

/// "Try it, then predict": a live preview (switches → gate → lamps) beside the truth table whose
/// output cells start hidden. The player guesses each one, then "Check" marks them right or wrong.
fn predict(
    t: &ConceptTable,
    gate: Option<&SchematicNodeKind>,
    translation: Option<&Translation>,
    key: &str,
    cx: &mut Context<BitLevelApp>,
) -> Div {
    let ins = t.first_output;
    let outs = t.header.len().saturating_sub(ins);
    let rows = t.rows.len();
    let (inputs, guesses, checked) = {
        let g = guide(cx, key);
        g.try_inputs.resize(ins, false);
        g.guesses.resize(rows * outs, None);
        (g.try_inputs.clone(), g.guesses.clone(), g.checked)
    };
    let bit = |on: bool| if on { "1" } else { "0" };
    let active_row = t.rows.iter().position(|r| {
        r.iter().zip(&inputs).all(|(cell, on)| cell == bit(*on))
    });
    let is_right = |r: usize, o: usize| guesses[r * outs + o].map(bit) == Some(t.rows[r][ins + o].as_str());

    // Live preview: flip a switch, the lamp follows the table row it selects.
    let switches = v_flex().gap_1().children((0..ins).map(|i| {
        div()
            .id(("guide-try", i))
            .h_flex()
            .gap_2()
            .h(px(24.0))
            .px_1p5()
            .rounded(px(4.0))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(theme::STEEL_700)))
            .active(|s| s.bg(rgb(theme::STEEL_950)))
            .child(switch_glyph(inputs[i]))
            .child(signal_label(t.header[i].clone()))
            .on_click(cx.listener({
                let key = key.to_string();
                move |_, _, _, cx| {
                    if let Some(on) = guide(cx, &key).try_inputs.get_mut(i) {
                        *on = !*on;
                    }
                    cx.notify();
                }
            }))
    }));
    let lamps = v_flex().gap_1().children((0..outs).map(|o| {
        let value = active_row.map_or("–", |r| t.rows[r][ins + o].as_str());
        h_flex()
            .gap_2()
            .h(px(24.0))
            .child(
                div()
                    .size(px(14.0))
                    .rounded_full()
                    .bg(rgb(if value == "1" { theme::SIG_ONE } else { theme::STEEL_500 })),
            )
            .child(signal_label(t.header[ins + o].clone()))
            .child(bit_text(value))
    }));
    let middle = match gate {
        Some(kind) if outs == 1 => crate::parts_bay::part_icon(kind, size(px(56.0), px(36.0))),
        _ => Icon::new(IconName::ArrowRight)
            .size(px(16.0))
            .text_color(rgb(theme::INK_3))
            .into_any_element(),
    };
    let preview = h_flex().gap_3().child(switches).child(middle).child(lamps);

    // Truth table, one column per signal so every column fits its label.
    let cell = || {
        div()
            .h(px(22.0))
            .px_2()
            .flex()
            .items_center()
            .justify_center()
            .gap_1()
            .font_family(theme::FONT_MONO)
            .text_size(px(theme::T13))
            .whitespace_nowrap()
    };
    let table = h_flex().items_start().children((0..t.header.len()).map(|c| {
        let column = v_flex()
            .min_w(px(36.0))
            // One meaningful line: it splits inputs from outputs.
            .when(c == ins, |d| d.border_l_1().border_color(rgb(theme::STEEL_500)))
            .child(
                cell()
                    .text_size(px(theme::T11))
                    .text_color(rgb(theme::INK_3))
                    .child(t.header[c].clone()),
            );
        column.children((0..rows).map(|r| {
            let base = cell().when(Some(r) == active_row, |d| d.bg(rgb(theme::STEEL_700)));
            if c < ins {
                return base.child(bit_text(&t.rows[r][c])).into_any_element();
            }
            let o = c - ins;
            let idx = r * outs + o;
            if checked {
                let right = is_right(r, o);
                return base
                    .when(!right, |d| d.bg(theme::rgba_hex(theme::SIG_X, 0.16)))
                    .child(if right {
                        bit_text(&t.rows[r][c])
                    } else {
                        div().text_color(rgb(theme::SIG_X)).child(t.rows[r][c].clone())
                    })
                    .child(
                        Icon::new(if right { IconName::Check } else { IconName::Close })
                            .size(px(11.0))
                            .text_color(rgb(if right { theme::SIG_ONE } else { theme::SIG_X })),
                    )
                    .into_any_element();
            }
            base.id(("guide-guess", idx))
                .rounded(px(3.0))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(theme::STEEL_600)))
                .child(match guesses[idx] {
                    Some(on) => bit_text(bit(on)),
                    None => div().text_color(rgb(theme::AMBER)).child("?"),
                })
                .on_click(cx.listener({
                    let key = key.to_string();
                    move |_, _, _, cx| {
                        if let Some(g) = guide(cx, &key).guesses.get_mut(idx) {
                            // ? → 0 → 1 → 0 …
                            *g = Some(*g == Some(false));
                        }
                        cx.notify();
                    }
                }))
                .into_any_element()
        }))
    }));

    let filled = guesses.iter().all(Option::is_some);
    let status = if checked {
        let cells = (0..rows).flat_map(|r| (0..outs).map(move |o| (r, o)));
        let total = rows * outs;
        let right = cells.clone().filter(|&(r, o)| is_right(r, o)).count();
        let (headline, why) = match cells.clone().find(|&(r, o)| !is_right(r, o)) {
            None => (format!("All {total} right."), "Every row matches. Now build it.".to_string()),
            Some((r, o)) => (
                format!("{right} of {total} right."),
                translation.map_or_else(
                    || format!("Row {}: {} is {}.", r + 1, t.header[ins + o], t.rows[r][ins + o]),
                    |tr| tr.explain(t, r, ins + o),
                ),
            ),
        };
        h_flex()
            .items_start()
            .gap_3()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .text_size(px(theme::T13))
                    .line_height(px(19.0))
                    .child(div().font_weight(FontWeight::MEDIUM).child(headline))
                    .child(div().text_color(rgb(theme::INK_2)).child(why)),
            )
            .when(right < total, |row| {
                row.child(ghost_btn("guide-retry", "Try again").on_click(cx.listener({
                    let key = key.to_string();
                    let wrong: Vec<usize> = cells
                        .filter(|&(r, o)| !is_right(r, o))
                        .map(|(r, o)| r * outs + o)
                        .collect();
                    move |_, _, _, cx| {
                        let g = guide(cx, &key);
                        g.checked = false;
                        // Keep the right guesses; only the wrong ones go back to "?".
                        for &i in &wrong {
                            if let Some(slot) = g.guesses.get_mut(i) {
                                *slot = None;
                            }
                        }
                        cx.notify();
                    }
                })))
            })
    } else {
        h_flex()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(theme::T13))
                    .text_color(rgb(theme::INK_3))
                    .child(if filled {
                        "Ready when you are."
                    } else {
                        "Flip the switches to try it. Then click each ? to guess 0 or 1."
                    }),
            )
            .child(
                secondary_btn("guide-check", "Check", filled).when(filled, |b| {
                    b.on_click(cx.listener({
                        let key = key.to_string();
                        move |_, _, _, cx| {
                            guide(cx, &key).checked = true;
                            cx.notify();
                        }
                    }))
                }),
            )
    };

    v_flex()
        .gap_2()
        .child(section_label("Try it, then predict"))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_center()
                .gap_6()
                .p_3()
                .rounded(px(4.0))
                .bg(rgb(WELL_FILL))
                .child(preview)
                .child(table),
        )
        .child(status)
}

fn signal_label(text: String) -> Div {
    div()
        .text_size(px(theme::T13))
        .text_color(rgb(theme::INK_2))
        .whitespace_nowrap()
        .child(text)
}

/// A signal value: green 1, copper 0, plain otherwise.
fn bit_text(value: &str) -> Div {
    let color = match value {
        "1" => theme::SIG_ONE,
        "0" => theme::COPPER_HI,
        _ => theme::INK_3,
    };
    div()
        .font_family(theme::FONT_MONO)
        .text_size(px(theme::T13))
        .text_color(rgb(color))
        .child(value.to_string())
}

/// A tiny toggle switch: the lever sits right and lights when on.
fn switch_glyph(on: bool) -> Div {
    h_flex()
        .flex_shrink_0()
        .w(px(22.0))
        .h(px(12.0))
        .p(px(2.0))
        .when(on, |d| d.justify_end())
        .rounded(px(6.0))
        .bg(rgb(theme::STEEL_600))
        .child(
            div()
                .size(px(8.0))
                .rounded_full()
                .bg(rgb(if on { theme::SIG_ONE } else { theme::COPPER_HI })),
        )
}

// ---------------------------------------------------------------------------
// Step list (pop-out guide) used by `coachmarks::render_popout`
// ---------------------------------------------------------------------------

/// All steps for the mission with done / current / upcoming marks, for the on-demand guide panel.
pub fn render_step_list(app: &mut BitLevelApp, cx: &mut Context<BitLevelApp>) -> AnyElement {
    let Some(key) = level_key(app) else {
        return div().into_any_element();
    };
    let steps = guided_steps(&app.controller.active_level_id);
    let current = advance(&app.controller, &steps, guide(cx, &key));
    div()
        .id("guide-step-list")
        .absolute()
        .top(px(INSET))
        .right(px(INSET))
        .w(px(320.0))
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded(px(6.0))
        .bg(rgb(CARD_FILL))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(theme::T13))
                        .text_color(rgb(theme::INK_3))
                        .child("Steps"),
                )
                .child(
                    ghost_btn("guide-steps-fullscreen", "⤢")
                        .px(px(6.0))
                        .tooltip(|w, cx| crate::mission_bar::tooltip("Fullscreen lesson", None, w, cx))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.toggle_fullscreen_target(FullscreenTarget::Lesson, cx);
                        })),
                ),
        )
        .children(steps.iter().enumerate().map(|(i, step)| {
            let (mark, color) = if i < current {
                (theme::SIG_ONE, theme::INK_3)
            } else if i == current {
                (theme::AMBER, theme::INK)
            } else {
                (theme::STEEL_500, theme::INK_2)
            };
            h_flex()
                .items_start()
                .gap_2()
                .child(div().mt(px(6.0)).size(px(7.0)).flex_shrink_0().rounded_full().bg(rgb(mark)))
                .child(
                    div()
                        .text_size(px(theme::T13))
                        .line_height(px(19.0))
                        .text_color(rgb(color))
                        .child(step.text.clone()),
                )
        }))
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Flat controls (DESIGN: primary amber fill, ghost text with hover fill, no borders or shadows)
// ---------------------------------------------------------------------------

fn fade_in<E: IntoElement + 'static>(el: E, id: SharedString) -> AnyElement {
    if theme::reduce_motion() {
        return el.into_any_element();
    }
    div()
        .child(el)
        .with_animation(
            ElementId::Name(id),
            Animation::new(Duration::from_millis(180)).with_easing(theme::ease_out_cubic),
            |el, t| el.opacity(t),
        )
        .into_any_element()
}

fn primary_btn(id: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .h_flex()
        .gap_2()
        .h(px(32.0))
        .px_3()
        .rounded(px(4.0))
        .bg(rgb(theme::AMBER))
        .text_color(rgb(theme::STEEL_950))
        .text_size(px(theme::T13))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .hover(|s| s.bg(rgb(AMBER_HOVER)))
        .active(|s| s.bg(rgb(AMBER_PRESSED)))
        .focus_ring_on_fill()
        .child(label)
}

fn ghost_btn(id: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .h_flex()
        .h(px(28.0))
        .px_2p5()
        .rounded(px(4.0))
        .text_color(rgb(theme::INK_2))
        .text_size(px(theme::T13))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(theme::STEEL_700)).text_color(rgb(theme::INK)))
        .active(|s| s.bg(rgb(theme::STEEL_900)))
        .focus_ring()
        .child(label)
}

/// Flat steel fill one step above the card; dimmed and inert while `enabled` is false.
fn secondary_btn(id: &'static str, label: &'static str, enabled: bool) -> Stateful<Div> {
    div()
        .id(id)
        .h_flex()
        .flex_shrink_0()
        .h(px(28.0))
        .px_3()
        .rounded(px(4.0))
        .bg(rgb(theme::STEEL_700))
        .text_size(px(theme::T13))
        .font_weight(FontWeight::MEDIUM)
        .map(|b| {
            if enabled {
                b.text_color(rgb(theme::INK))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(theme::STEEL_600)))
                    .active(|s| s.bg(rgb(theme::STEEL_900)))
                    .focus_ring()
            } else {
                b.text_color(rgb(theme::INK_3)).opacity(0.6)
            }
        })
        .child(label)
}

fn icon_btn(id: &'static str, icon: IconName, tip: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .size(px(24.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .text_color(rgb(theme::INK_3))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(theme::STEEL_700)).text_color(rgb(theme::INK)))
        .active(|s| s.bg(rgb(theme::STEEL_900)))
        .focus_ring()
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx))
        .child(Icon::new(icon).size(px(14.0)))
}

fn kbd(text: &'static str) -> Div {
    div()
        .px_1()
        .rounded(px(3.0))
        .bg(rgb(theme::STEEL_600))
        .font_family(theme::FONT_MONO)
        .text_size(px(theme::T11))
        .text_color(rgb(theme::INK_2))
        .child(text)
}

fn kbd_on_amber(text: &'static str) -> Div {
    div()
        .px_1()
        .rounded(px(3.0))
        .bg(theme::rgba_hex(theme::STEEL_950, 0.18))
        .font_family(theme::FONT_MONO)
        .text_size(px(theme::T11))
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitlevel_core::{CellKind, LevelId, LogicVec, Vec2};

    fn find_port(ctl: &GameController, name: &str, input: bool) -> PinId {
        port_pin(ctl.board_graph(), name, input).expect("port on board")
    }

    #[::core::prelude::v1::test]
    fn steps_for_1_02_advance_with_the_board() {
        let mut ctl = GameController::new();
        ctl.select_level(LevelId::new("1.02"));
        let steps = guided_steps(&ctl.active_level_id);
        let mut g = LevelGuide::default();
        assert_eq!(advance(&ctl, &steps, &mut g), 0, "nothing placed yet");

        let nand = ctl.place_component_at(
            SchematicNodeKind::Primitive(CellKind::Nand),
            Vec2::new(300.0, 200.0),
        );
        assert_eq!(advance(&ctl, &steps, &mut g), 1, "NAND placed");

        let a = find_port(&ctl, "a", true);
        let y = find_port(&ctl, "y", false);
        let pin = |dir: PortDir, nth: usize| {
            let node = ctl.board_graph().node(nand).unwrap();
            let idx = node.pins.iter().enumerate().filter(|(_, p)| p.dir == dir).nth(nth).unwrap().0;
            PinId { node: nand, index: idx as u16 }
        };
        let (in0, in1, out) = (pin(PortDir::Input, 0), pin(PortDir::Input, 1), pin(PortDir::Output, 0));
        ctl.connect_pins(a, in0);
        assert_eq!(advance(&ctl, &steps, &mut g), 1, "only one NAND input wired");
        ctl.connect_pins(a, in1);
        assert_eq!(advance(&ctl, &steps, &mut g), 2, "both inputs wired");
        ctl.connect_pins(out, y);
        assert_eq!(advance(&ctl, &steps, &mut g), 3, "output wired, waiting for a flip");
        assert_eq!(advance(&ctl, &steps, &mut g), 3, "no flip yet");

        let cur = ctl.input_value("a").and_then(|v| v.to_u64()).unwrap_or(0);
        ctl.set_input_value("a", LogicVec::from_u64(cur ^ 1, 1));
        assert_eq!(advance(&ctl, &steps, &mut g), 4, "flip seen, test step next");

        let report = ctl.verify_current_level();
        assert!(report.passed, "a NAND with tied inputs is a NOT");
        assert_eq!(advance(&ctl, &steps, &mut g), steps.len(), "all done after test");
    }
}
