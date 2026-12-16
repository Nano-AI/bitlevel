//! The Doom machine on the board (Run Doom sandbox): a 320×200 screen, the console beside it,
//! the CPU bus pads on its left edge, and Run / Reset / Fast run / Load WAD… / Check my CPU. The
//! player's CPU runs on [`DoomRunner`]'s thread; this view only polls its status while it runs
//! and repaints when the runner publishes a new one.

use crate::app::{BitLevelApp, file_label};
use crate::controller::EditorTab;
use crate::doom_runner::{DoomCommand, DoomRunner, DoomStatus, PausedView, fetch_problem};
use crate::keys;
use crate::materials::{self, Elevation, PlateKind};
use crate::theme;
use bitlevel_core::{Netlist, NetlistHash};
use bitlevel_sim::rv32_kit::test_kit;
use bitlevel_sim::{Divergence, StoreEvent, TurboSim, check_cpu, is_wad};
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SCREEN_W: f32 = 320.0;
const SCREEN_H: f32 = 200.0;
/// Status poll while running; the runner publishes every ~30 ms (Fast run: every 250 ms) and
/// frames come ~1 s apart.
const POLL: Duration = Duration::from_millis(100);
/// Keep polling this long after a command so its effect (e.g. Run starting) is picked up.
const COMMAND_GRACE: Duration = Duration::from_millis(500);
/// Cycle budget per kit program (the reference CPU needs well under 1M).
const KIT_MAX_CYCLES: u64 = 2_000_000;
const CONSOLE_LINES: usize = 40;
/// Machine width: a 1× screen beside the bus pads.
const MACHINE_W: f32 = 470.0;
/// One `x10 00000104` register cell in the CPU strip.
const REG_CELL_W: f32 = 92.0;
const BUS_PORTS: [&str; 9] = [
    "clk",
    "rst",
    "imem_addr",
    "imem_data",
    "dmem_addr",
    "dmem_rdata",
    "dmem_wdata",
    "dmem_wmask",
    "dmem_we",
];

pub struct DoomPanel {
    runner: DoomRunner,
    focus: FocusHandle,
    status: DoomStatus,
    polling: bool,
    last_command: Instant,
    /// Netlist the runner's CPU was started from.
    started: Option<NetlistHash>,
    wad_name: Option<String>,
    check: KitCheck,
    /// Framebuffer the image was built from, and the image.
    image: Option<(Arc<Vec<u32>>, Arc<RenderImage>)>,
    mods: Modifiers,
    /// Doom keys pressed and not yet released; all released when the screen loses focus.
    held: BTreeSet<u8>,
    _blur: Subscription,
}

enum KitCheck {
    Idle,
    Running,
    Done(Result<Vec<KitLine>, String>),
}

pub struct KitLine {
    pub group: &'static str,
    pub passed: bool,
    pub why: Option<String>,
}

impl DoomPanel {
    fn new(window: &mut Window, cx: &mut Context<BitLevelApp>) -> Self {
        let runner = DoomRunner::new();
        let focus = cx.focus_handle();
        // ⌘Esc, a click elsewhere or switching away: Doom must not keep holding keys.
        let blur = cx.on_blur(&focus, window, |app, _, _| release_held(app));
        // The remembered WAD (often 12 MB) is read off the UI thread.
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_executor()
                .spawn(async { read_remembered_wad() });
            let Some((name, bytes)) = read.await else {
                return;
            };
            let _ = this.update(cx, |app, cx| {
                if let Some(p) = app.doom.as_mut()
                    && p.wad_name.is_none()
                {
                    p.wad_name = Some(name);
                    p.runner.send(DoomCommand::LoadWad(bytes));
                    cx.notify();
                }
            });
        })
        .detach();
        Self {
            status: runner.status(),
            runner,
            focus,
            polling: false,
            last_command: Instant::now(),
            started: None,
            wad_name: None,
            check: KitCheck::Idle,
            image: None,
            mods: Modifiers::default(),
            held: BTreeSet::new(),
            _blur: blur,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Copy (pure, tested)
// ---------------------------------------------------------------------------------------------

/// Board copy when the CPU has gone `threshold` cycles without presenting a frame.
pub fn stall_sentence(status: &DoomStatus, threshold: u64) -> Option<String> {
    (status.cycles_since_frame > threshold).then(|| {
        format!(
            "No new frame in {} M cycles — try Check my CPU",
            threshold / 1_000_000
        )
    })
}

pub fn readout(status: &DoomStatus) -> String {
    format!("{:.1} MHz · {:.1} frames/s", status.mhz, status.fps)
}

/// `0x0000_0104`
fn hex32(v: u32) -> String {
    format!("0x{:04X}_{:04X}", v >> 16, v & 0xFFFF)
}

fn store_text(e: &StoreEvent) -> String {
    let lanes = if e.mask == 0xF {
        String::new()
    } else {
        format!(" (bytes {:04b})", e.mask)
    };
    format!("{} to {}{lanes}", hex32(e.data), hex32(e.addr))
}

/// "At store #4, your CPU wrote … but sltu x5, x6, x7 at 0x0000_0104 should write …".
pub fn divergence_sentence(d: &Divergence) -> String {
    let did = match &d.got {
        Some(got) => format!("wrote {}", store_text(got)),
        None => "stopped before storing anything".into(),
    };
    format!(
        "At store #{}, your CPU {did} but {} at {} should write {}.",
        d.store_index + 1,
        d.instruction,
        hex32(d.model_pc),
        store_text(&d.expected)
    )
}

/// Every kit program against `netlist` in lockstep with the RISC-V model. `Err` when the CPU
/// can't run at all (e.g. a missing bus port).
pub fn run_kit(netlist: &Netlist) -> Result<Vec<KitLine>, String> {
    let mut sim = TurboSim::compile_cpu(netlist).map_err(|diags| {
        diags
            .iter()
            .map(|d| d.message.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    // A CPU that never fetches would fail every group the same way; say why once instead.
    if let Some(why) = fetch_problem(&mut sim) {
        return Err(why);
    }
    test_kit()
        .iter()
        .map(|&(group, bin)| {
            let c = check_cpu(netlist, bin, KIT_MAX_CYCLES).map_err(|diags| {
                diags
                    .iter()
                    .map(|d| d.message.as_str())
                    .collect::<Vec<_>>()
                    .join("\n")
            })?;
            let why = (!c.passed).then(|| match &c.divergence {
                Some(d) => divergence_sentence(d),
                None => "Your CPU made every store but didn't halt with 0.".into(),
            });
            Ok(KitLine {
                group,
                passed: c.passed,
                why,
            })
        })
        .collect()
}

/// Largest whole-pixel scale of the 320×200 screen that fits `w`×`h`; shrinks below 1 only
/// when even 1× doesn't fit.
fn screen_scale(w: f32, h: f32) -> f32 {
    let fit = (w / SCREEN_W).min(h / SCREEN_H).max(0.0);
    if fit >= 1.0 { fit.floor() } else { fit }
}

// ---------------------------------------------------------------------------------------------
// WAD path memory (doom.json next to progress.json; the path only, never the WAD)
// ---------------------------------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct DoomPrefs {
    wad_path: PathBuf,
}

fn prefs_path() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("BitLevel").join("doom.json"))
}

fn remembered_wad() -> Option<PathBuf> {
    let json = std::fs::read_to_string(prefs_path()?).ok()?;
    Some(serde_json::from_str::<DoomPrefs>(&json).ok()?.wad_path)
}

/// The remembered WAD's file name and bytes, if it is still there and still a WAD.
fn read_remembered_wad() -> Option<(String, Vec<u8>)> {
    let path = remembered_wad()?;
    let bytes = std::fs::read(&path).ok()?;
    is_wad(&bytes).then(|| (file_label(&path), bytes))
}

fn remember_wad(path: &Path) {
    let Some(file) = prefs_path() else { return };
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let prefs = DoomPrefs {
        wad_path: path.to_path_buf(),
    };
    if let Ok(json) = serde_json::to_string(&prefs) {
        let _ = std::fs::write(file, json);
    }
}

// ---------------------------------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------------------------------

/// Send a command and poll the runner until it settles (see [`COMMAND_GRACE`]).
fn send(
    app: &mut BitLevelApp,
    cmd: DoomCommand,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) {
    let Some(p) = app.doom.as_mut() else { return };
    p.runner.send(cmd);
    p.last_command = Instant::now();
    if p.polling {
        return;
    }
    p.polling = true;
    cx.spawn_in(window, async move |this, cx| {
        loop {
            cx.background_executor().timer(POLL).await;
            let again = this
                .update(cx, |app, cx| {
                    let Some(p) = app.doom.as_mut() else {
                        return false;
                    };
                    let status = p.runner.status();
                    let fresh = status.updates != p.status.updates;
                    p.status = status;
                    p.polling = p.status.running || p.last_command.elapsed() < COMMAND_GRACE;
                    if fresh {
                        cx.notify();
                    }
                    p.polling
                })
                .unwrap_or(false);
            if !again {
                break;
            }
        }
    })
    .detach();
}

/// The CPU in the Verilog editor right now, synthesized for turbo, or `None` (with a toast)
/// if it doesn't build. Always the Verilog buffer, whichever tab compiled last.
fn current_cpu(
    app: &mut BitLevelApp,
    cx: &mut Context<BitLevelApp>,
) -> Option<(Netlist, Option<NetlistHash>)> {
    let text = app.verilog_editor.read(cx).value().to_string();
    app.controller.set_code_for_tab(EditorTab::Verilog, text);
    match app.controller.doom_cpu() {
        Ok(cpu) => Some(cpu),
        Err(why) => {
            app.set_status(why, true, cx);
            None
        }
    }
}

fn run(app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>) {
    let Some((netlist, hash)) = current_cpu(app, cx) else {
        return;
    };
    let Some(p) = app.doom.as_mut() else { return };
    // A new or edited CPU (or one that failed to start) powers the machine on from scratch.
    if hash.is_none() || p.started != hash || p.status.error.is_some() {
        p.runner.send(DoomCommand::Start(netlist));
        p.started = hash;
    }
    send(app, DoomCommand::Run, window, cx);
}

/// Run the RV32IM kit against the player's CPU on a background task (also ⌘⏎ here).
pub(crate) fn check_my_cpu(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) {
    if app
        .doom
        .as_ref()
        .is_none_or(|p| matches!(p.check, KitCheck::Running))
    {
        return;
    }
    let Some((netlist, _)) = current_cpu(app, cx) else {
        return;
    };
    let Some(p) = app.doom.as_mut() else { return };
    p.check = KitCheck::Running;
    let task = cx
        .background_executor()
        .spawn(async move { run_kit(&netlist) });
    cx.spawn_in(window, async move |this, cx| {
        let result = task.await;
        let _ = this.update(cx, |app, cx| {
            if let Some(p) = app.doom.as_mut() {
                p.check = KitCheck::Done(result);
            }
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

fn prompt_for_wad(window: &mut Window, cx: &mut Context<BitLevelApp>) {
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some("Load WAD".into()),
    });
    cx.spawn_in(window, async move |this, cx| {
        let Ok(Ok(Some(paths))) = picked.await else {
            return;
        };
        let Some(path) = paths.into_iter().next() else {
            return;
        };
        let _ = this.update_in(cx, |app, window, cx| load_wad_path(app, &path, window, cx));
    })
    .detach();
}

/// Read a WAD from disk and hand it to the machine. A bad file leaves the machine untouched.
fn load_wad_path(
    app: &mut BitLevelApp,
    path: &Path,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) {
    let name = file_label(path);
    let bytes = match std::fs::read(path) {
        Ok(b) if is_wad(&b) => b,
        Ok(_) => {
            app.set_status(
                format!("{name} isn't a Doom WAD (it must start with IWAD or PWAD)."),
                true,
                cx,
            );
            return;
        }
        Err(_) => {
            app.set_status(format!("Couldn't read {name}."), true, cx);
            return;
        }
    };
    let Some(p) = app.doom.as_mut() else { return };
    p.wad_name = Some(name.clone());
    remember_wad(path);
    send(app, DoomCommand::LoadWad(bytes), window, cx);
    app.set_status(format!("Loaded {name}."), false, cx);
}

fn send_key(app: &mut BitLevelApp, key: &str, pressed: bool) {
    let (Some(p), Some(doom_key)) = (app.doom.as_mut(), keys::doom_key_for(key)) else {
        return;
    };
    let changed = if pressed {
        p.held.insert(doom_key)
    } else {
        p.held.remove(&doom_key)
    };
    if changed {
        p.runner.send(DoomCommand::Key { doom_key, pressed });
    }
}

/// Empty `held`, returning the keys that need a release event.
fn release_all(held: &mut BTreeSet<u8>) -> Vec<u8> {
    std::mem::take(held).into_iter().collect()
}

fn release_held(app: &mut BitLevelApp) {
    let Some(p) = app.doom.as_mut() else { return };
    for doom_key in release_all(&mut p.held) {
        p.runner.send(DoomCommand::Key {
            doom_key,
            pressed: false,
        });
    }
    p.mods = Modifiers::default();
}

/// True while the Doom screen has keyboard focus (keys belong to Doom).
pub(crate) fn screen_focused(app: &BitLevelApp, window: &Window) -> bool {
    app.doom
        .as_ref()
        .is_some_and(|p| p.focus.is_focused(window))
}

// ---------------------------------------------------------------------------------------------
// Render
// ---------------------------------------------------------------------------------------------

/// XRGB pixels as a gpui image (BGRA bytes: XRGB little-endian with X forced opaque).
fn frame_image(fb: &[u32]) -> Arc<RenderImage> {
    let bytes: Vec<u8> = fb
        .iter()
        .flat_map(|px| (px | 0xFF00_0000).to_le_bytes())
        .collect();
    let buffer = image::RgbaImage::from_raw(SCREEN_W as u32, SCREEN_H as u32, bytes)
        .expect("320×200 framebuffer");
    Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]))
}

pub fn render(
    app: &mut BitLevelApp,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> AnyElement {
    if app.doom.is_none() {
        app.doom = Some(DoomPanel::new(window, cx));
    }
    let cpu_board = crate::schematic_canvas::render(app, window, cx);
    let Some(p) = app.doom.as_mut() else {
        return cpu_board;
    };
    if p.image
        .as_ref()
        .is_none_or(|(src, _)| !Arc::ptr_eq(src, &p.status.framebuffer))
    {
        let fresh = (
            p.status.framebuffer.clone(),
            frame_image(&p.status.framebuffer),
        );
        if let Some((_, old)) = p.image.replace(fresh) {
            let _ = window.drop_image(old);
        }
    }
    let image = p.image.as_ref().map(|(_, img)| img.clone());
    let focused = p.focus.is_focused(window);
    let status = p.status.clone();
    let stall = stall_sentence(&status, p.runner.stall_threshold());
    let no_wad = p.wad_name.is_none();
    let checking = matches!(p.check, KitCheck::Running);
    let check_view = render_check(&p.check);
    let focus = p.focus.clone();

    let screen = div()
        .id("doom-screen")
        .track_focus(&focus)
        .key_context("DoomScreen")
        .w_full()
        .h(px(SCREEN_H + 8.0))
        .flex_shrink_0()
        .p(px(4.0))
        .rounded(px(4.0))
        .bg(rgb(0x000000))
        .focus(|s| s.shadow(theme::focus_ring_shadows()))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|app, _, window, cx| {
                if let Some(p) = &app.doom {
                    window.focus(&p.focus, cx);
                }
                cx.stop_propagation();
                cx.notify();
            }),
        )
        .on_key_down(cx.listener(|app, ev: &KeyDownEvent, window, cx| {
            let ks = &ev.keystroke;
            if ks.modifiers.platform {
                if ks.key == "escape" {
                    window.focus(&app.focus_handle, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
                return; // other ⌘ shortcuts keep working
            }
            cx.stop_propagation();
            if !ev.is_held {
                send_key(app, &ks.key, true);
            }
        }))
        .on_key_up(cx.listener(|app, ev: &KeyUpEvent, _, cx| {
            cx.stop_propagation();
            send_key(app, &ev.keystroke.key, false);
        }))
        .on_modifiers_changed(cx.listener(|app, ev: &ModifiersChangedEvent, _, _| {
            let Some(p) = app.doom.as_mut() else { return };
            let was = std::mem::replace(&mut p.mods, ev.modifiers);
            if was.control != ev.modifiers.control {
                send_key(app, "control", ev.modifiers.control);
            }
            if was.shift != ev.modifiers.shift {
                send_key(app, "shift", ev.modifiers.shift);
            }
        }))
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let Some(image) = image else { return };
                    let (w, h) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
                    let s = screen_scale(w, h);
                    let (sw, sh) = (SCREEN_W * s, SCREEN_H * s);
                    let rect = Bounds::new(
                        point(
                            bounds.origin.x + px(((w - sw) / 2.0).floor()),
                            bounds.origin.y + px(((h - sh) / 2.0).floor()),
                        ),
                        size(px(sw), px(sh)),
                    );
                    let _ = window.paint_image(rect, rect, Corners::default(), image, 0, false);
                },
            )
            .size_full(),
        );

    let hint = if focused {
        "Keys go to Doom · ⌘Esc to let go"
    } else {
        "Click the screen to play"
    };

    let running = status.running;
    let fast_run = status.fast_run;
    let controls = div()
        .h_flex()
        .flex_wrap()
        .gap_2()
        .child(if running {
            materials::plate_button("doom-pause", "Pause", PlateKind::Secondary, false).on_click(
                cx.listener(|app, _, window, cx| send(app, DoomCommand::Pause, window, cx)),
            )
        } else {
            materials::plate_button("doom-run", "Run", PlateKind::Primary, false)
                .on_click(cx.listener(|app, _, window, cx| run(app, window, cx)))
        })
        .child(
            materials::plate_button("doom-reset", "Reset", PlateKind::Secondary, false).on_click(
                cx.listener(|app, _, window, cx| send(app, DoomCommand::Reset, window, cx)),
            ),
        )
        .child(
            materials::plate_button("doom-fast-run", "Fast run", PlateKind::Secondary, fast_run)
                .tooltip(move |window, cx| {
                    Tooltip::new(if fast_run {
                        "Fast run is on: the CPU view and registers update when you pause"
                    } else {
                        "Turn on Fast run: skip live CPU updates while Doom runs"
                    })
                    .build(window, cx)
                })
                .on_click(cx.listener(move |app, _, window, cx| {
                    send(app, DoomCommand::SetFastRun(!fast_run), window, cx)
                })),
        )
        .child(
            materials::plate_button("doom-load-wad", "Load WAD…", PlateKind::Secondary, false)
                .on_click(cx.listener(|_, _, window, cx| prompt_for_wad(window, cx))),
        )
        .child(
            materials::plate_button(
                "doom-check-cpu",
                if checking {
                    "Checking…"
                } else {
                    "Check my CPU"
                },
                PlateKind::Secondary,
                checking,
            )
            .when(!checking, |b| {
                b.on_click(cx.listener(|app, _, window, cx| check_my_cpu(app, window, cx)))
            }),
        )
        .child(div().flex_1())
        .when(status.cycles > 0, |row| {
            row.child(
                div()
                    .font(theme::mono_font(FontWeight::NORMAL))
                    .text_size(px(theme::T13))
                    .text_color(rgb(theme::INK_2))
                    .child(readout(&status)),
            )
        });

    let note = |text: String, color: u32| {
        div()
            .text_size(px(theme::T13))
            .text_color(rgb(color))
            .child(text)
    };
    let notes = div()
        .v_flex()
        .gap_1()
        .when_some(status.error.clone(), |c, e| c.child(note(e, theme::SIG_X)))
        .when_some(stall, |c, s| c.child(note(s, theme::AMBER)))
        .when(no_wad, |c| {
            c.child(note(
                "Load your DOOM1.WAD or DOOM.WAD to play. The free shareware DOOM1.WAD works."
                    .into(),
                theme::INK_2,
            ))
        })
        .children(check_view);

    let hint = div()
        .text_size(px(theme::T13))
        .text_color(rgb(if focused { theme::AMBER } else { theme::INK_3 }))
        .child(hint);

    // The Doom machine: bus pads on its left edge facing the CPU, then screen, controls,
    // messages and console.
    let machine = materials::panel(Elevation::Flush)
        .h_flex()
        .items_stretch()
        .w(px(MACHINE_W))
        .flex_shrink_0()
        .min_h_0()
        .p_3()
        .gap_3()
        .child(render_bus_pads())
        .child(
            div()
                .v_flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .gap_2()
                .child(materials::engraved("DOOM MACHINE", theme::T11))
                .child(screen)
                .child(hint)
                .child(controls)
                .child(notes)
                .child(render_console(&status)),
        );

    // The player's CPU drawn on the board (synthesized layout), its live registers under it.
    let cpu = div()
        .v_flex()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .gap_2()
        .child(
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .child(cpu_board),
        )
        .child(render_cpu_strip(
            status.paused_view.as_ref(),
            status.running && status.fast_run,
        ));

    div()
        .id("doom-board")
        .h_flex()
        .items_stretch() // h_flex centers by default, which would collapse both columns
        .size_full()
        .min_w_0()
        .min_h_0()
        .gap_3()
        .p_3()
        .bg(rgb(theme::MASK_DEEP))
        .on_drop(cx.listener(|app, paths: &ExternalPaths, window, cx| {
            if let Some(path) = paths.paths().first() {
                load_wad_path(app, path, window, cx);
            }
        }))
        .child(cpu)
        .child(machine)
        .into_any_element()
}

/// The CPU bus on the machine's left edge.
fn render_bus_pads() -> Div {
    div()
        .v_flex()
        .flex_shrink_0()
        .justify_center()
        .gap_1p5()
        .children(BUS_PORTS.iter().map(|name| {
            div()
                .h_flex()
                .gap_1p5()
                .child(
                    div()
                        .size(px(6.0))
                        .rounded(px(1.0))
                        .bg(rgb(theme::PIN_GOLD)),
                )
                .child(
                    div()
                        .font(theme::mono_font(FontWeight::NORMAL))
                        .text_size(px(theme::T11))
                        .text_color(rgb(theme::INK_3))
                        .child(*name),
                )
        }))
}

fn mono_line(text: String, color: u32) -> Div {
    div()
        .font(theme::mono_font(FontWeight::NORMAL))
        .text_size(px(theme::T11))
        .text_color(rgb(color))
        .whitespace_nowrap()
        .child(text)
}

/// Console output (last lines that fit).
fn render_console(status: &DoomStatus) -> Div {
    let lines: Vec<&str> = status.console_tail.lines().collect();
    let tail = &lines[lines.len().saturating_sub(CONSOLE_LINES)..];
    materials::well()
        .v_flex()
        .flex_1()
        .min_h(px(60.0))
        .p_2()
        .justify_end()
        .overflow_hidden()
        .children(tail.iter().map(|l| mono_line(l.to_string(), theme::INK_2)))
}

/// `pc` and `x0`..`x31` of the running (or stopped) CPU, wrapping to the board's width.
/// `held`: Fast run is holding the values from the last stop.
fn render_cpu_strip(view: Option<&PausedView>, held: bool) -> Div {
    let strip = materials::well()
        .h_flex()
        .flex_wrap()
        .flex_shrink_0()
        .gap_x_3()
        .gap_y_0p5()
        .p_2();
    let Some(view) = view else {
        return strip.child(
            div()
                .text_size(px(theme::T13))
                .text_color(rgb(theme::INK_3))
                .child("The PC and registers show here once the CPU runs."),
        );
    };
    let pc = view.pc.map_or("–".to_string(), |pc| format!("{pc:08x}"));
    let strip = strip
        .child(mono_line(format!("pc {pc}"), theme::INK))
        .when(held, |s| {
            s.child(mono_line("updates on Pause".into(), theme::INK_3))
        });
    match view.regs {
        Some(regs) => {
            strip.children(regs.iter().enumerate().map(|(k, r)| {
                mono_line(format!("x{k:<2} {r:08x}"), theme::INK_2).w(px(REG_CELL_W))
            }))
        }
        None => strip.child(
            div()
                .text_size(px(theme::T13))
                .text_color(rgb(theme::INK_3))
                .child("Name the register file x (reg [31:0] x [0:31]) to see the registers."),
        ),
    }
}

fn render_check(check: &KitCheck) -> Option<Div> {
    let KitCheck::Done(result) = check else {
        return None;
    };
    let lines = match result {
        Err(e) => {
            return Some(
                div()
                    .text_size(px(theme::T13))
                    .text_color(rgb(theme::SIG_X))
                    .child(e.clone()),
            );
        }
        Ok(lines) => lines,
    };
    Some(div().v_flex().gap_0p5().children(lines.iter().map(|l| {
        let (word, color) = if l.passed {
            ("pass", theme::SIG_ONE)
        } else {
            ("fail", theme::SIG_X)
        };
        div()
            .h_flex()
            .items_start()
            .gap_2()
            .text_size(px(theme::T13))
            .child(
                div()
                    .w(px(56.0))
                    .flex_shrink_0()
                    .font(theme::mono_font(FontWeight::NORMAL))
                    .text_color(rgb(theme::INK_2))
                    .child(l.group),
            )
            .child(
                div()
                    .w(px(32.0))
                    .flex_shrink_0()
                    .text_color(rgb(color))
                    .child(word),
            )
            .when_some(l.why.clone(), |row, why| {
                row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(rgb(theme::INK_2))
                        .child(why),
                )
            })
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitlevel_hdl::{SynthOptions, synthesize_verilog_with_options};

    #[::core::prelude::v1::test]
    fn screen_scale_is_the_largest_whole_multiple_that_fits() {
        assert_eq!(screen_scale(700.0, 450.0), 2.0);
        assert_eq!(screen_scale(960.0, 600.0), 3.0);
        assert_eq!(screen_scale(959.0, 1000.0), 2.0);
        assert_eq!(screen_scale(160.0, 200.0), 0.5);
    }

    #[::core::prelude::v1::test]
    fn release_all_lets_go_of_every_held_key() {
        let mut held = BTreeSet::from([0xa3, 0xac, b'1']);
        let mut released = release_all(&mut held);
        released.sort();
        assert_eq!(released, vec![b'1', 0xa3, 0xac]);
        assert!(held.is_empty());
        assert!(release_all(&mut held).is_empty());
    }

    #[::core::prelude::v1::test]
    fn readout_and_divergence_copy() {
        let status = DoomStatus {
            mhz: 1.84,
            fps: 1.2,
            ..DoomStatus::default()
        };
        assert_eq!(readout(&status), "1.8 MHz · 1.2 frames/s");
        let d = Divergence {
            store_index: 3,
            model_pc: 0x104,
            instruction: "sltu x5, x6, x7".into(),
            expected: StoreEvent {
                addr: 0x2000,
                data: 1,
                mask: 0xF,
            },
            got: Some(StoreEvent {
                addr: 0x2000,
                data: 0,
                mask: 0xF,
            }),
        };
        assert_eq!(
            divergence_sentence(&d),
            "At store #4, your CPU wrote 0x0000_0000 to 0x0000_2000 but sltu x5, x6, x7 at \
             0x0000_0104 should write 0x0000_0001 to 0x0000_2000."
        );
    }

    #[::core::prelude::v1::test]
    fn kit_check_passes_the_reference_cpu() {
        let res = synthesize_verilog_with_options(
            "rv32_core",
            include_str!("../../../assets/doom/reference_cpu.v"),
            SynthOptions {
                lower_arithmetic_to_gates: false,
                run_linter: true,
            },
        );
        let lines = run_kit(&res.netlist.unwrap()).unwrap();
        assert_eq!(lines.len(), test_kit().len());
        for l in &lines {
            assert!(l.passed, "{}: {:?}", l.group, l.why);
        }
    }
}
