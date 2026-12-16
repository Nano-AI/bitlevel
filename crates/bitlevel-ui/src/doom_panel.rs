//! The Doom machine on the board (Run Doom sandbox): a 320×200 screen, the console beside it,
//! the CPU bus pads on its left edge, and Run / Reset / Load WAD… / Check my CPU. The player's
//! CPU runs on [`DoomRunner`]'s thread; this view only polls its status while it runs.

use crate::app::{BitLevelApp, file_label};
use crate::doom_runner::{DoomCommand, DoomRunner, DoomStatus, PausedView};
use crate::keys;
use crate::materials::{self, Elevation, PlateKind};
use crate::theme;
use bitlevel_core::{Netlist, NetlistHash};
use bitlevel_sim::rv32_kit::test_kit;
use bitlevel_sim::{Divergence, StoreEvent, check_cpu, is_wad};
use gpui_kit::component::StyledExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SCREEN_W: f32 = 320.0;
const SCREEN_H: f32 = 200.0;
/// Status poll while running; the runner publishes every ~60 ms and frames come ~2 s apart.
const POLL: Duration = Duration::from_millis(100);
/// Keep polling this long after a command so its effect (e.g. Run starting) is picked up.
const COMMAND_GRACE: Duration = Duration::from_millis(500);
/// Cycle budget per kit program (the reference CPU needs well under 1M).
const KIT_MAX_CYCLES: u64 = 2_000_000;
const CONSOLE_LINES: usize = 40;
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
    fn new(cx: &mut Context<BitLevelApp>) -> Self {
        let runner = DoomRunner::new();
        let mut wad_name = None;
        if let Some(path) = remembered_wad()
            && let Ok(bytes) = std::fs::read(&path)
            && is_wad(&bytes)
        {
            wad_name = Some(file_label(&path));
            runner.send(DoomCommand::LoadWad(bytes));
        }
        Self {
            status: runner.status(),
            runner,
            focus: cx.focus_handle(),
            polling: false,
            last_command: Instant::now(),
            started: None,
            wad_name,
            check: KitCheck::Idle,
            image: None,
            mods: Modifiers::default(),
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
                    p.status = p.runner.status();
                    p.polling = p.status.running || p.last_command.elapsed() < COMMAND_GRACE;
                    cx.notify();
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

/// The CPU as synthesized from the editor right now, or `None` (with a toast) if it doesn't build.
fn current_cpu(
    app: &mut BitLevelApp,
    cx: &mut Context<BitLevelApp>,
) -> Option<(Netlist, Option<NetlistHash>)> {
    app.pull_active_editor_into_controller(cx);
    if app.controller.verilog_dirty_at.take().is_some() {
        app.controller.compile_code();
    }
    match app.controller.netlist.clone() {
        Some(nl) => Some((nl, app.controller.netlist_hash)),
        None => {
            let why = app
                .controller
                .synth_error
                .clone()
                .unwrap_or_else(|| "Your CPU doesn't build yet.".into());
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

fn check_my_cpu(app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>) {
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
    if let (Some(p), Some(doom_key)) = (app.doom.as_ref(), keys::doom_key_for(key)) {
        p.runner.send(DoomCommand::Key { doom_key, pressed });
    }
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
    let p = app.doom.get_or_insert_with(|| DoomPanel::new(cx));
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
        .flex_1()
        .min_w_0()
        .min_h_0()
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

    let screen_col = div()
        .v_flex()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .gap_1p5()
        .child(screen)
        .child(
            div()
                .text_size(px(theme::T13))
                .text_color(rgb(if focused { theme::AMBER } else { theme::INK_3 }))
                .child(hint),
        );

    let top = div()
        .h_flex()
        .items_stretch()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .gap_3()
        .child(render_bus_pads())
        .child(screen_col)
        .child(render_console(&status));

    let running = status.running;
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

    div()
        .id("doom-machine-board")
        .size_full()
        .min_w_0()
        .min_h_0()
        .p_4()
        .bg(rgb(theme::MASK_DEEP))
        .on_drop(cx.listener(|app, paths: &ExternalPaths, window, cx| {
            if let Some(path) = paths.paths().first() {
                load_wad_path(app, path, window, cx);
            }
        }))
        .child(
            materials::panel(Elevation::Flush)
                .v_flex()
                .size_full()
                .min_w_0()
                .min_h_0()
                .p_3()
                .gap_3()
                .child(materials::engraved("DOOM MACHINE", theme::T11))
                .child(top)
                .child(controls)
                .child(notes),
        )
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

/// Console output (last lines), plus the PC and registers while stopped.
fn render_console(status: &DoomStatus) -> Div {
    let lines: Vec<&str> = status.console_tail.lines().collect();
    let tail = &lines[lines.len().saturating_sub(CONSOLE_LINES)..];
    let regs = match &status.paused_view {
        Some(view) if status.cycles > 0 => Some(render_registers(view)),
        _ => None,
    };
    materials::well()
        .v_flex()
        .w(px(300.0))
        .flex_shrink_0()
        .min_h_0()
        .p_2()
        .gap_2()
        .overflow_hidden()
        .child(
            div()
                .v_flex()
                .flex_1()
                .min_h_0()
                .justify_end()
                .overflow_hidden()
                .children(tail.iter().map(|l| mono_line(l.to_string(), theme::INK_2))),
        )
        .children(regs)
}

fn render_registers(view: &PausedView) -> Div {
    let mut col = div().v_flex().flex_shrink_0().gap_0p5();
    if let Some(pc) = view.pc {
        col = col.child(mono_line(format!("pc  {}", hex32(pc)), theme::INK));
    }
    if let Some(regs) = view.regs {
        for row in 0..16 {
            col = col.child(mono_line(
                format!(
                    "x{:<2} {}  x{:<2} {}",
                    row,
                    hex32(regs[row]),
                    row + 16,
                    hex32(regs[row + 16])
                ),
                theme::INK_3,
            ));
        }
    }
    col
}

fn render_check(check: &KitCheck) -> Option<Div> {
    let KitCheck::Done(result) = check else {
        return None;
    };
    let lines = match result {
        Err(e) => return Some(div().child(mono_line(e.clone(), theme::SIG_X))),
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
