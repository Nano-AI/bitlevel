//! A machine built from nodes on a Verilog board (spec 8d): the CPU circuit the code produces,
//! wired into a Memory bus hub, and device nodes wired to the hub. This module reads that graph
//! ([`device_map`]: which devices are on the bus, whether every CPU bus port reaches the hub),
//! runs the CPU on [`DoomRunner`]'s thread, and draws the live parts inside their nodes: the
//! Screen's picture, the Terminal's text (through the controller's terminal text), the Control's
//! buttons and readout, the Cartridge's Load WAD…, and the PC / register strip under the circuit.
//! The Keyboard node sends real keys while it is selected on its own.

use crate::app::{BitLevelApp, file_label};
use crate::board_overlays::node_rect;
use crate::controller::EditorTab;
use crate::doom_runner::{DoomCommand, DoomRunner, DoomStatus, PausedView, fetch_problem};
use crate::gate_shapes::PANEL_TITLE_H;
use crate::keys;
use crate::materials::{self, PlateKind};
use crate::theme;
use bitlevel_core::{
    DeviceKind, LogicVec, MEMORY_BUS_CPU_PINS, Netlist, NetlistHash, NodeId, PinId,
    SchematicGraph, SchematicNode, SchematicNodeKind,
};
use bitlevel_sim::rv32_kit::{doom_cartridge, test_kit};
use bitlevel_sim::{DeviceMap, Divergence, StoreEvent, TurboSim, check_cpu, is_wad};
use gpui_kit::component::StyledExt as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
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
/// Console lines the Terminal node shows (the newest that fit).
const TERMINAL_LINES: usize = 40;
/// One `x10 00000104` register cell in the CPU strip.
const REG_CELL_W: f32 = 92.0;
/// Below this zoom the Control and Cartridge buttons are hidden (too small to use).
const BUTTONS_MIN_ZOOM: f32 = 0.45;
/// CPU ports the machine drives or reads itself; every other port is the player's own I/O.
const MACHINE_PORTS: [&str; 9] = [
    "clk",
    "rst",
    "imem_data",
    "dmem_rdata",
    "imem_addr",
    "dmem_addr",
    "dmem_wdata",
    "dmem_wmask",
    "dmem_we",
];

pub struct SystemBoard {
    runner: DoomRunner,
    status: DoomStatus,
    polling: bool,
    last_command: Instant,
    /// Netlist the runner's CPU was started from.
    started: Option<NetlistHash>,
    /// Machine last sent with `Configure`: the map and the RAM program's file (`None`: default).
    configured: Option<(DeviceMap, Option<PathBuf>)>,
    /// Cartridge file the runner holds.
    cartridge: Option<PathBuf>,
    check: KitCheck,
    /// Framebuffer the image was built from, and the image.
    image: Option<(Arc<Vec<u32>>, Arc<RenderImage>)>,
    /// Status update last copied onto the board (terminal text, lamps).
    shown_updates: Option<u64>,
    /// Doom keys pressed through the Keyboard node and not yet released.
    held: BTreeSet<u8>,
    mods: Modifiers,
    /// Values last sent to the CPU's own input ports.
    sent_inputs: BTreeMap<String, u64>,
    /// Keys belong to the machine right now (its Keyboard is selected alone on a focused board).
    keys_live: bool,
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

impl SystemBoard {
    fn new() -> Self {
        let runner = DoomRunner::new();
        Self {
            status: runner.status(),
            runner,
            polling: false,
            last_command: Instant::now(),
            started: None,
            configured: None,
            cartridge: None,
            check: KitCheck::Idle,
            image: None,
            shown_updates: None,
            held: BTreeSet::new(),
            mods: Modifiers::default(),
            sent_inputs: BTreeMap::new(),
            keys_live: false,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The machine the board describes (pure, tested)
// ---------------------------------------------------------------------------------------------

/// Whether the board holds a machine at all (a Memory bus or a Control node).
pub fn has_machine(board: &SchematicGraph) -> bool {
    board.nodes.iter().any(|n| {
        matches!(
            n.kind,
            SchematicNodeKind::Device(DeviceKind::MemoryBus | DeviceKind::Control { .. })
        )
    })
}

fn pin_named(n: &SchematicNode, name: &str) -> Option<PinId> {
    let index = n.pins.iter().position(|p| p.name == name)?;
    Some(PinId { node: n.id, index: index as u16 })
}

/// Nodes at the other end of every wire on `pin`.
fn wired_to(board: &SchematicGraph, pin: PinId) -> impl Iterator<Item = &SchematicNode> {
    board.wires.iter().filter_map(move |w| {
        let other = if w.from == pin {
            w.to
        } else if w.to == pin {
            w.from
        } else {
            return None;
        };
        board.node(other.node)
    })
}

/// The memory map the board describes: every device wired to the Memory bus at its address
/// (Screen also brings the frame-flip register, Control the halt register), or what to fix
/// first, in plain words. A device that isn't wired to the bus is left out (reads 0).
pub fn device_map(board: &SchematicGraph) -> Result<DeviceMap, String> {
    let hub = board
        .nodes
        .iter()
        .find(|n| matches!(n.kind, SchematicNodeKind::Device(DeviceKind::MemoryBus)))
        .ok_or("Place a Memory bus and wire the CPU to it")?;
    for (name, _, _) in MEMORY_BUS_CPU_PINS {
        let reached = pin_named(hub, name).is_some_and(|pin| {
            wired_to(board, pin).any(|n| match &n.kind {
                SchematicNodeKind::InputPort { name: port, .. }
                | SchematicNodeKind::OutputPort { name: port, .. } => port == name,
                _ => false,
            })
        });
        if !reached {
            return Err(format!("Wire the CPU's {name} to the memory bus"));
        }
    }
    let mut map = DeviceMap {
        ram: None,
        cartridge: None,
        screen: None,
        terminal: None,
        keyboard: None,
        timer: None,
        frame_flip: None,
        halt: None,
    };
    let devices = pin_named(hub, "devices").into_iter().flat_map(|pin| wired_to(board, pin));
    for n in devices {
        let SchematicNodeKind::Device(d) = &n.kind else {
            continue;
        };
        // The first device of a kind wins; a second one is simply not mapped.
        match *d {
            DeviceKind::Ram { base } => {
                map.ram.get_or_insert(base);
            }
            DeviceKind::Cartridge { base, size_reg } => {
                map.cartridge.get_or_insert((base, size_reg));
            }
            DeviceKind::Screen { base, flip } => {
                if map.screen.is_none() {
                    map.screen = Some(base);
                    map.frame_flip = Some(flip);
                }
            }
            DeviceKind::Terminal { base } => {
                map.terminal.get_or_insert(base);
            }
            DeviceKind::Keyboard { base } => {
                map.keyboard.get_or_insert(base);
            }
            DeviceKind::Timer { base } => {
                map.timer.get_or_insert(base);
            }
            DeviceKind::Control { halt } => {
                map.halt.get_or_insert(halt);
            }
            DeviceKind::MemoryBus => {}
        }
    }
    map.validate().map_err(|e| {
        let mut e = e;
        if let Some(c) = e.get_mut(..1) {
            c.make_ascii_uppercase();
        }
        format!("{e}.")
    })?;
    Ok(map)
}

/// First node of a device kind on the board.
fn device_node(board: &SchematicGraph, is: impl Fn(&DeviceKind) -> bool) -> Option<NodeId> {
    board
        .nodes
        .iter()
        .find(|n| matches!(&n.kind, SchematicNodeKind::Device(d) if is(d)))
        .map(|n| n.id)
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
fn send(app: &mut BitLevelApp, cmd: DoomCommand, window: &mut Window, cx: &mut Context<BitLevelApp>) {
    let Some(p) = app.system.as_mut() else { return };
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
                    let Some(p) = app.system.as_mut() else {
                        return false;
                    };
                    let status = p.runner.status();
                    // With Fast run on, the board redraws only for what its parts show (a new
                    // frame, console text, lamps, run state); the CPU circuit holds still.
                    let fresh = status.updates != p.status.updates
                        && (!(status.running && status.fast_run)
                            || status.frames != p.status.frames
                            || status.running != p.status.running
                            || status.error != p.status.error
                            || status.outputs != p.status.outputs
                            || status.console_tail != p.status.console_tail);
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
/// if it doesn't build.
fn current_cpu(
    app: &mut BitLevelApp,
    cx: &mut Context<BitLevelApp>,
) -> Option<(Netlist, Option<NetlistHash>)> {
    let text = app.verilog_editor.read(cx).value().to_string();
    app.controller.set_code_for_tab(EditorTab::Verilog, text);
    match app.controller.machine_cpu() {
        Ok(cpu) => Some(cpu),
        Err(why) => {
            app.set_status(why, true, cx);
            None
        }
    }
}

fn run(app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>) {
    if let Err(why) = device_map(app.controller.board_graph()) {
        app.set_status(why, true, cx);
        return;
    }
    let Some((netlist, hash)) = current_cpu(app, cx) else {
        return;
    };
    let Some(p) = app.system.as_mut() else { return };
    // A new or edited CPU (or one that failed to start) powers the machine on from scratch.
    if hash.is_none() || p.started != hash || p.status.error.is_some() {
        p.runner.send(DoomCommand::Start(netlist));
        p.started = hash;
    }
    send(app, DoomCommand::Run, window, cx);
}

/// Run the RV32IM kit against the player's CPU on a background task (also ⌘⏎ here).
pub(crate) fn check_my_cpu(app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>) {
    let Some(p) = app.system.as_ref() else {
        // No Memory bus or Control left on the board: say what's missing.
        let why = no_machine_sentence(app.controller.board_graph());
        app.set_status(why, true, cx);
        return;
    };
    if matches!(p.check, KitCheck::Running) {
        return;
    }
    let Some((netlist, _)) = current_cpu(app, cx) else {
        return;
    };
    let Some(p) = app.system.as_mut() else { return };
    p.check = KitCheck::Running;
    let task = cx
        .background_executor()
        .spawn(async move { run_kit(&netlist) });
    cx.spawn_in(window, async move |this, cx| {
        let result = task.await;
        let _ = this.update(cx, |app, cx| {
            if let Some(p) = app.system.as_mut() {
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

/// Read a WAD from disk into the Cartridge. A bad file leaves the machine untouched.
fn load_wad_path(app: &mut BitLevelApp, path: &Path, window: &mut Window, cx: &mut Context<BitLevelApp>) {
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
    remember_wad(path);
    remember_cartridge(app, path);
    if let Some(p) = app.system.as_mut() {
        p.cartridge = Some(path.to_path_buf());
    }
    send(app, DoomCommand::LoadWad(bytes), window, cx);
    app.set_status(format!("Loaded {name}."), false, cx);
}

/// Show `path` as the Cartridge's file (in memory; Run Doom remembers its WAD in doom.json).
fn remember_cartridge(app: &mut BitLevelApp, path: &Path) {
    let board = app.controller.board_graph();
    if let Some(key) = device_node(board, |d| matches!(d, DeviceKind::Cartridge { .. }))
        .and_then(|id| app.controller.device_file_key(id))
    {
        app.controller.device_files.insert(key, path.to_path_buf());
    }
}

/// A file dropped on the Cartridge: a WAD on Run Doom, any file elsewhere.
fn drop_on_cartridge(app: &mut BitLevelApp, path: &Path, window: &mut Window, cx: &mut Context<BitLevelApp>) {
    if app.controller.is_doom_sandbox() {
        load_wad_path(app, path, window, cx);
    } else if let Some(id) =
        device_node(app.controller.board_graph(), |d| matches!(d, DeviceKind::Cartridge { .. }))
    {
        crate::board_overlays::set_device_file(app, id, path, cx);
    }
}

/// A key went down/up on the board: while the machine's Keyboard is selected on its own, it is
/// the machine's (⌘Esc lets go). Returns whether the key was used.
pub(crate) fn key(app: &mut BitLevelApp, key: &str, mods: Modifiers, down: bool) -> bool {
    if !keyboard_selected(app) {
        return false;
    }
    if mods.platform {
        if down && key == "escape" {
            release_held(app);
            app.controller.clear_selection();
            return true;
        }
        return false; // other ⌘ shortcuts keep working
    }
    send_key(app, key, down);
    true
}

/// Ctrl is fire and Shift is run: modifier changes count as keys while the Keyboard has them.
pub(crate) fn modifiers(app: &mut BitLevelApp, mods: Modifiers) {
    let live = keyboard_selected(app);
    let Some(p) = app.system.as_mut() else { return };
    let was = std::mem::replace(&mut p.mods, mods);
    if !live {
        return;
    }
    if was.control != mods.control {
        send_key(app, "control", mods.control);
    }
    if was.shift != mods.shift {
        send_key(app, "shift", mods.shift);
    }
}

/// The machine's Keyboard node is selected on its own (keys go to the machine).
fn keyboard_selected(app: &BitLevelApp) -> bool {
    if app.system.is_none() || app.controller.selected.len() != 1 {
        return false;
    }
    let board = app.controller.board_graph();
    app.controller
        .selected
        .first()
        .and_then(|id| board.node(*id))
        .is_some_and(|n| matches!(n.kind, SchematicNodeKind::Device(DeviceKind::Keyboard { .. })))
}

/// Keys belong to the machine (so ⌘⏎ and Ctrl+Enter stay with the game).
pub(crate) fn keys_live(app: &BitLevelApp) -> bool {
    app.system.as_ref().is_some_and(|p| p.keys_live)
}

fn send_key(app: &mut BitLevelApp, key: &str, pressed: bool) {
    let (Some(p), Some(doom_key)) = (app.system.as_mut(), keys::doom_key_for(key)) else {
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

/// The board lost focus or the Keyboard let go: the machine must not keep holding keys.
pub(crate) fn release_held(app: &mut BitLevelApp) {
    let Some(p) = app.system.as_mut() else { return };
    for doom_key in release_all(&mut p.held) {
        p.runner.send(DoomCommand::Key {
            doom_key,
            pressed: false,
        });
    }
    p.mods = Modifiers::default();
}

// ---------------------------------------------------------------------------------------------
// Keeping the runner in step with the board
// ---------------------------------------------------------------------------------------------

/// Map, RAM program, cartridge file, the CPU's own inputs; then copy the latest status onto the
/// board (terminal text, lamps).
fn sync(app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>) {
    let doom = app.controller.is_doom_sandbox();
    let board = app.controller.board_graph();
    let ram = device_node(board, |d| matches!(d, DeviceKind::Ram { .. }));
    let cart = device_node(board, |d| matches!(d, DeviceKind::Cartridge { .. }));
    let map = device_map(board);
    // The CPU's own ports (spec 8c): inputs to drive, outputs to light.
    let mut own_inputs = Vec::new();
    let mut own_outputs = BTreeMap::new();
    for n in &board.nodes {
        match &n.kind {
            SchematicNodeKind::InputPort { name, .. } if !MACHINE_PORTS.contains(&name.as_str()) => {
                own_inputs.push(name.clone());
            }
            SchematicNodeKind::OutputPort { name, width } if !MACHINE_PORTS.contains(&name.as_str()) => {
                own_outputs.insert(name.clone(), *width);
            }
            _ => {}
        }
    }
    let program_file = ram.and_then(|id| app.controller.device_file(id).cloned());
    let cart_file = cart.and_then(|id| app.controller.device_file(id).cloned());
    let inputs: Vec<(String, u64)> = own_inputs
        .into_iter()
        .map(|name| {
            let v = app.controller.input_value(&name).and_then(|v| v.to_u64()).unwrap_or(0);
            (name, v)
        })
        .collect();

    let Some(p) = app.system.as_mut() else { return };
    if let Ok(map) = map {
        let want = (map, program_file);
        if p.configured.as_ref() != Some(&want) {
            p.configured = Some(want.clone());
            // The program file is read off the UI thread; a newer machine wins over a slow read.
            let file = want.1.clone();
            let read = cx
                .background_executor()
                .spawn(async move { machine_program(file.as_deref(), doom) });
            cx.spawn_in(window, async move |this, cx| {
                let program = read.await;
                let _ = this.update(cx, |app, cx| {
                    if let Some(p) = app.system.as_mut()
                        && p.configured.as_ref() == Some(&want)
                    {
                        p.runner.send(DoomCommand::Configure { map: want.0, program });
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }
    for (name, v) in inputs {
        if p.sent_inputs.get(&name) != Some(&v) {
            p.runner.send(DoomCommand::SetInput { port: name.clone(), value: v });
            p.sent_inputs.insert(name, v);
        }
    }
    if cart_file != p.cartridge {
        p.cartridge = cart_file.clone();
        if let Some(path) = cart_file {
            let read = cx.background_executor().spawn(async move { std::fs::read(&path).ok() });
            cx.spawn_in(window, async move |this, cx| {
                let Some(bytes) = read.await else { return };
                let _ = this.update(cx, |app, cx| {
                    if let Some(p) = app.system.as_mut() {
                        // Run Doom checks the header; the runner keeps the old WAD on a bad one.
                        p.runner.send(if doom {
                            DoomCommand::LoadWad(bytes)
                        } else {
                            DoomCommand::LoadCartridge(bytes)
                        });
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }
    let fresh = p.shown_updates != Some(p.status.updates);
    p.shown_updates = Some(p.status.updates);
    if fresh {
        let lamps: BTreeMap<String, LogicVec> = p
            .status
            .outputs
            .iter()
            .filter_map(|(name, &v)| Some((name.clone(), LogicVec::from_u64(v, *own_outputs.get(name)?))))
            .collect();
        app.controller.machine_outputs = lamps;
    }
}

/// The program RAM starts with: the RAM node's file, else Doom's program on Run Doom, else
/// nothing. An unreadable file gives an empty RAM.
fn machine_program(file: Option<&Path>, doom: bool) -> Vec<u8> {
    match file {
        Some(path) => std::fs::read(path).unwrap_or_default(),
        None if doom => doom_cartridge().to_vec(),
        None => Vec::new(),
    }
}

/// Kit results as the Control shows them: one summary line, then the first failure's reason.
fn kit_summary(lines: &[KitLine]) -> (String, bool, Option<String>) {
    let passed = lines.iter().filter(|l| l.passed).count();
    let all = passed == lines.len();
    let summary = if all {
        format!("All {} test groups pass", lines.len())
    } else {
        format!("{passed} of {} test groups pass", lines.len())
    };
    let first_fail = lines
        .iter()
        .find(|l| !l.passed)
        .map(|l| format!("{}: {}", l.group, l.why.as_deref().unwrap_or("failed")));
    (summary, all, first_fail)
}

/// Whether the Cartridge's button fits inside its node at this size on screen.
fn cartridge_button_fits(w: f32, h: f32) -> bool {
    w >= 104.0 && h >= 56.0
}

/// Why ⌘⏎ / Check my CPU can't run on a board without a machine, in plain words.
pub(crate) fn no_machine_sentence(board: &SchematicGraph) -> String {
    device_map(board)
        .err()
        .unwrap_or_else(|| "Place a Control to run your CPU.".into())
}

// ---------------------------------------------------------------------------------------------
// Render: the live parts drawn over their nodes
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

/// Screen rect of a panel node's body (below its title strip), relative to the board.
fn body_rect(vp: bitlevel_core::Viewport, n: &SchematicNode) -> (f32, f32, f32, f32) {
    let (x, y, w, h) = node_rect(vp, n);
    let pad = 10.0 * vp.zoom;
    let title = PANEL_TITLE_H * vp.zoom;
    (x + pad, y + title, (w - 2.0 * pad).max(0.0), (h - title - pad * 0.5).max(0.0))
}

/// Overlays for a board with a machine on it (none otherwise; the runner stops when the
/// machine leaves the board).
pub(crate) fn overlays(
    app: &mut BitLevelApp,
    canvas_focused: bool,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Vec<AnyElement> {
    if !app.controller.is_layered() || !has_machine(app.controller.board_graph()) {
        if app.system.take().is_some() {
            app.controller.machine_outputs.clear();
        }
        return Vec::new();
    }
    if app.system.is_none() {
        app.system = Some(SystemBoard::new());
        // Run Doom remembers its WAD (often 12 MB, read off the UI thread by `sync`).
        let cart = device_node(app.controller.board_graph(), |d| matches!(d, DeviceKind::Cartridge { .. }));
        if app.controller.is_doom_sandbox()
            && cart.is_some_and(|id| app.controller.device_file(id).is_none())
            && let Some(path) = remembered_wad()
        {
            remember_cartridge(app, &path);
        }
    }
    sync(app, window, cx);
    let live = canvas_focused && keyboard_selected(app);
    let Some(p) = app.system.as_mut() else {
        return Vec::new();
    };
    p.keys_live = live;
    if p.image
        .as_ref()
        .is_none_or(|(src, _)| !Arc::ptr_eq(src, &p.status.framebuffer))
    {
        let fresh = (p.status.framebuffer.clone(), frame_image(&p.status.framebuffer));
        if let Some((_, old)) = p.image.replace(fresh) {
            let _ = window.drop_image(old);
        }
    }
    let image = p.image.as_ref().map(|(_, img)| img.clone());
    let status = p.status.clone();
    let stall = stall_sentence(&status, p.runner.stall_threshold());
    let checking = matches!(p.check, KitCheck::Running);
    let check_view = render_check(&p.check);

    let vp = app.controller.viewport;
    let board = app.controller.board_graph();
    let map_problem = device_map(board).err();
    let first = |is: fn(&DeviceKind) -> bool| {
        board
            .nodes
            .iter()
            .find(|n| matches!(&n.kind, SchematicNodeKind::Device(d) if is(d)))
            .cloned()
    };
    let screen = first(|d| matches!(d, DeviceKind::Screen { .. }));
    let terminal = first(|d| matches!(d, DeviceKind::Terminal { .. }));
    let control = first(|d| matches!(d, DeviceKind::Control { .. }));
    let has_keyboard = first(|d| matches!(d, DeviceKind::Keyboard { .. })).is_some();
    let cartridge = first(|d| matches!(d, DeviceKind::Cartridge { .. }));
    let no_cart_file = cartridge
        .as_ref()
        .is_none_or(|n| app.controller.device_file(n.id).is_none());
    let circuit = app.controller.circuit_rect();
    let doom = app.controller.is_doom_sandbox();
    let mut out = Vec::new();

    // Screen: the framebuffer at the largest whole scale that fits the node.
    if let (Some(n), Some(image)) = (screen, image) {
        let (x, y, w, h) = body_rect(vp, &n);
        out.push(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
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
                )
                .into_any_element(),
        );
    }

    // Terminal: the console's last lines at a readable size, newest at the bottom (the board
    // paints its own text at the zoom's size, which a fitted board would hide).
    if let Some(n) = terminal {
        let (x, y, w, h) = body_rect(vp, &n);
        let gutter = (44.0 + 6.0) * vp.zoom; // the `data` / `we` pin names
        let lines: Vec<&str> = status.console_tail.lines().collect();
        let tail = &lines[lines.len().saturating_sub(TERMINAL_LINES)..];
        out.push(
            div()
                .absolute()
                .left(px(x + gutter))
                .top(px(y + 4.0 * vp.zoom))
                .w(px((w - gutter - 6.0 * vp.zoom).max(0.0)))
                .h(px((h - 8.0 * vp.zoom).max(0.0)))
                .overflow_hidden()
                .v_flex()
                .justify_end()
                .children(tail.iter().map(|l| mono_line(l.to_string(), theme::SIG_ONE)))
                .into_any_element(),
        );
    }

    // Control: Run / Pause, Reset, Fast run, Check my CPU, the readout and what to fix.
    if let Some(n) = control.filter(|_| vp.zoom >= BUTTONS_MIN_ZOOM) {
        let (x, y, w, h) = body_rect(vp, &n);
        let running = status.running;
        let fast_run = status.fast_run;
        let stop = |b: Stateful<Div>| b.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let buttons = div()
            .h_flex()
            .flex_wrap()
            .gap_1p5()
            .child(stop(if running {
                materials::plate_button("sys-pause", "Pause", PlateKind::Secondary, false)
                    .on_click(cx.listener(|app, _, window, cx| send(app, DoomCommand::Pause, window, cx)))
            } else {
                materials::plate_button("sys-run", "Run", PlateKind::Primary, false)
                    .on_click(cx.listener(|app, _, window, cx| run(app, window, cx)))
            }))
            .child(stop(
                materials::plate_button("sys-reset", "Reset", PlateKind::Secondary, false)
                    .on_click(cx.listener(|app, _, window, cx| send(app, DoomCommand::Reset, window, cx))),
            ))
            .child(stop(
                materials::plate_button("sys-fast-run", "Fast run", PlateKind::Secondary, fast_run)
                    .tooltip(move |window, cx| {
                        Tooltip::new(if fast_run {
                            "Fast run is on: the CPU and its registers update when you pause"
                        } else {
                            "Turn on Fast run: skip live CPU updates while it runs"
                        })
                        .build(window, cx)
                    })
                    .on_click(cx.listener(move |app, _, window, cx| {
                        send(app, DoomCommand::SetFastRun(!fast_run), window, cx)
                    })),
            ))
            .child(stop(
                materials::plate_button(
                    "sys-check-cpu",
                    if checking { "Checking…" } else { "Check my CPU" },
                    PlateKind::Secondary,
                    checking,
                )
                .when(!checking, |b| {
                    b.on_click(cx.listener(|app, _, window, cx| check_my_cpu(app, window, cx)))
                }),
            ));
        let note = |text: String, color: u32| {
            div()
                .text_size(px(theme::T13))
                .text_color(rgb(color))
                .child(text)
        };
        let error = map_problem.or_else(|| status.error.clone());
        let wad_hint = (doom && no_cart_file).then(|| {
            "Load your DOOM1.WAD or DOOM.WAD into the Cartridge to play. The free shareware \
             DOOM1.WAD works."
                .to_string()
        });
        let keys_hint = if live {
            Some(("Keys go to the machine · ⌘Esc to let go", theme::AMBER))
        } else if running && has_keyboard {
            Some(("Select the Keyboard to play", theme::INK_3))
        } else {
            None
        };
        out.push(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .overflow_hidden() // everything stays inside the Control node
                .v_flex()
                .gap_1p5()
                .child(buttons)
                .when(status.cycles > 0, |c| {
                    c.child(mono_line(readout(&status), theme::INK_2))
                })
                .children(check_view)
                .when_some(error, |c, e| c.child(note(e, theme::SIG_X)))
                .when_some(stall, |c, s| c.child(note(s, theme::AMBER)))
                .when_some(wad_hint, |c, s| c.child(note(s, theme::INK_3)))
                .when_some(keys_hint, |c, (s, col)| c.child(note(s.into(), col)))
                .into_any_element(),
        );
    }

    // Cartridge: Load WAD… (any file elsewhere: Load file… on its card); drop a file on it.
    if let Some(n) = cartridge {
        let (x, y, w, h) = node_rect(vp, &n);
        let fits = vp.zoom >= BUTTONS_MIN_ZOOM && cartridge_button_fits(w, h);
        let label = if doom { "Load WAD…" } else { "Load file…" };
        let id = n.id;
        out.push(
            div()
                .id("sys-cartridge")
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .h(px(h))
                .overflow_hidden()
                .on_drop(cx.listener(|app, paths: &ExternalPaths, window, cx| {
                    if let Some(path) = paths.paths().first() {
                        drop_on_cartridge(app, path, window, cx);
                    }
                }))
                // Too small for the button: double-click the node or use its card instead.
                .when(fits, |d| d.child(
                    div().absolute().right(px(8.0 * vp.zoom)).bottom(px(8.0 * vp.zoom)).child(
                        materials::plate_button("sys-load-cart", label, PlateKind::Secondary, false)
                            .h(px(24.0))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |app, _, window, cx| {
                                if app.controller.is_doom_sandbox() {
                                    prompt_for_wad(window, cx);
                                } else {
                                    crate::board_overlays::prompt_device_file(id, "Load file", window, cx);
                                }
                            })),
                    ),
                ))
                .into_any_element(),
        );
    }

    // PC and registers under the CPU circuit.
    if let Some((lo, hi)) = circuit {
        let x = vp.pan.x + lo.x * vp.zoom;
        let y = vp.pan.y + (hi.y + 24.0) * vp.zoom;
        let w = ((hi.x - lo.x) * vp.zoom).max(REG_CELL_W * 4.0);
        out.push(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .child(render_cpu_strip(
                    status.paused_view.as_ref(),
                    status.running && status.fast_run,
                ))
                .into_any_element(),
        );
    }
    out
}

fn mono_line(text: String, color: u32) -> Div {
    div()
        .font(theme::mono_font(FontWeight::NORMAL))
        .text_size(px(theme::T11))
        .text_color(rgb(color))
        .whitespace_nowrap()
        .child(text)
}

/// `pc` and `x0`..`x31` of the running (or stopped) CPU, wrapping to the circuit's width.
/// `held`: Fast run is holding the values from the last stop.
fn render_cpu_strip(view: Option<&PausedView>, held: bool) -> Div {
    let strip = materials::well()
        .h_flex()
        .flex_wrap()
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

/// The kit result inside the Control: a summary and the first failure (it must fit the node).
fn render_check(check: &KitCheck) -> Option<Div> {
    let KitCheck::Done(result) = check else {
        return None;
    };
    let text = |s: String, color: u32| div().text_size(px(theme::T13)).text_color(rgb(color)).child(s);
    Some(match result {
        Err(e) => div().child(text(e.clone(), theme::SIG_X)),
        Ok(lines) => {
            let (summary, all, first_fail) = kit_summary(lines);
            div()
                .v_flex()
                .gap_0p5()
                .child(text(summary, if all { theme::SIG_ONE } else { theme::SIG_X }))
                .when_some(first_fail, |d, why| d.child(text(why, theme::INK_2)))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::{BenchMode, GameController};
    use crate::doom_runner::DoomRunner;
    use bitlevel_curriculum::ProgressStore;
    use bitlevel_hdl::{SynthOptions, synthesize_verilog_with_options};
    use bitlevel_core::Vec2;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn controller(tag: &str) -> (GameController, PathBuf) {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "bitlevel_system_{tag}_{}_{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let store = ProgressStore::at_path(dir.join("progress.json"));
        (GameController::with_progress_store(store), dir)
    }

    fn doom(tag: &str) -> (GameController, PathBuf) {
        let (mut c, dir) = controller(tag);
        c.select_sandbox(4);
        assert!(c.is_doom_sandbox());
        (c, dir)
    }

    fn node_of(c: &GameController, is: fn(&SchematicNodeKind) -> bool) -> NodeId {
        c.board_graph().nodes.iter().find(|n| is(&n.kind)).expect("node on the board").id
    }

    fn reference_cpu() -> Netlist {
        synthesize_verilog_with_options(
            "rv32_core",
            include_str!("../../../assets/doom/reference_cpu.v"),
            SynthOptions {
                lower_arithmetic_to_gates: false,
                run_linter: true,
            },
        )
        .netlist
        .unwrap()
    }

    #[::core::prelude::v1::test]
    fn doom_preset_is_prewired() {
        let (c, dir) = doom("prewired");
        let board = c.board_graph();
        let has = |is: fn(&SchematicNodeKind) -> bool| board.nodes.iter().any(|n| is(&n.kind));
        assert!(has(|k| matches!(k, SchematicNodeKind::Editor { .. })));
        assert!(has(|k| matches!(k, SchematicNodeKind::InputPort { name, .. } if name == "imem_data")),
            "the synthesized CPU is drawn on the board");
        assert_eq!(device_map(board), Ok(DeviceMap::reference()));
        // The CPU sits right of the Editor, the parts right of and below the CPU, none overlapping.
        let editor = board.nodes.iter().find(|n| matches!(n.kind, SchematicNodeKind::Editor { .. })).unwrap();
        let (lo, hi) = c.circuit_rect().expect("circuit drawn");
        assert!(lo.x > editor.position.x + editor.size.x);
        for n in c.layer.nodes.iter().filter(|n| !matches!(n.kind, SchematicNodeKind::Editor { .. })) {
            let clear = n.position.x >= hi.x || n.position.y >= hi.y || n.position.x + n.size.x <= lo.x;
            assert!(clear, "{} overlaps the CPU", n.label);
        }
        // The whole system fits a 1440×900 window (parts tray folded, 52 px top bar) at a zoom
        // where node titles still draw (0.6).
        let vp = crate::schematic_canvas::open_fit_viewport(
            &c,
            None,
            size(px(1440.0 - 14.0), px(900.0 - 52.0)),
        );
        assert!(vp.zoom >= 0.6, "fit zoom {}", vp.zoom);
        assert_eq!(vp, crate::schematic_canvas::compute_fit_viewport(
            board,
            None,
            size(px(1440.0 - 14.0), px(900.0 - 52.0)),
            1.0,
        ), "the starter system opens whole, CPU included");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The main play path (`--sandbox 4 --solved`): the reference CPU is a huge circuit, but the
    /// machine doesn't move and the board opens on it with its buttons drawn.
    #[::core::prelude::v1::test]
    fn doom_preset_is_prewired_with_the_reference_cpu() {
        let (mut c, dir) = doom("prewired_solved");
        let before: Vec<_> = c.layer.nodes.iter().map(|n| n.position).collect();
        c.load_reference_solution();
        assert!(c.synth_error.is_none(), "{:?}", c.synth_error);
        let after: Vec<_> = c.layer.nodes.iter().map(|n| n.position).collect();
        assert_eq!(after, before, "circuit growth never moves the machine");
        assert_eq!(device_map(c.board_graph()), Ok(DeviceMap::reference()));
        let (lo, hi) = c.circuit_rect().unwrap();
        for n in &c.layer.nodes {
            let clear = n.position.x + n.size.x <= lo.x || n.position.y >= hi.y || n.position.x >= hi.x;
            assert!(clear, "{} overlaps the CPU", n.label);
        }
        let (w, h) = (1440.0 - 14.0, 900.0 - 52.0);
        let vp = crate::schematic_canvas::open_fit_viewport(&c, None, size(px(w), px(h)));
        assert!(vp.zoom >= BUTTONS_MIN_ZOOM, "opens at zoom {}", vp.zoom);
        for n in c.layer.nodes.iter().filter(|n| matches!(n.kind, SchematicNodeKind::Device(_))) {
            let (x, y, nw, nh) = node_rect(vp, n);
            assert!(x >= 0.0 && y >= 0.0 && x + nw <= w && y + nh <= h, "{} off screen", n.label);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[::core::prelude::v1::test]
    fn no_machine_left_says_what_is_missing() {
        let (mut c, dir) = doom("no_machine");
        let hub = node_of(&c, |k| matches!(k, SchematicNodeKind::Device(DeviceKind::MemoryBus)));
        let ctrl = node_of(&c, |k| matches!(k, SchematicNodeKind::Device(DeviceKind::Control { .. })));
        c.delete_nodes(&[hub, ctrl]);
        assert!(!has_machine(c.board_graph()));
        assert_eq!(no_machine_sentence(c.board_graph()), "Place a Memory bus and wire the CPU to it");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[::core::prelude::v1::test]
    fn ram_program_comes_from_its_file_or_the_preset() {
        let dir = std::env::temp_dir().join(format!("bitlevel_ram_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("prog.bin");
        std::fs::write(&file, [1u8, 2, 3]).unwrap();
        assert_eq!(machine_program(Some(&file), true), vec![1, 2, 3]);
        assert_eq!(machine_program(None, true), doom_cartridge().to_vec());
        assert!(machine_program(None, false).is_empty());
        assert!(machine_program(Some(&dir.join("missing.bin")), true).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[::core::prelude::v1::test]
    fn control_and_cartridge_stay_inside_their_nodes() {
        let line = |group, passed, why: Option<&str>| KitLine { group, passed, why: why.map(Into::into) };
        let (s, all, fail) = kit_summary(&[line("alu", true, None), line("branch", true, None)]);
        assert_eq!((s.as_str(), all, fail), ("All 2 test groups pass", true, None));
        let (s, all, fail) = kit_summary(&[
            line("alu", true, None),
            line("load", false, Some("At store #1, …")),
            line("mul", false, None),
        ]);
        assert_eq!(s, "1 of 3 test groups pass");
        assert!(!all);
        assert_eq!(fail.as_deref(), Some("load: At store #1, …"));
        // Cartridge 208×80 world units: the button shows at the fitted zoom, not when tiny.
        assert!(cartridge_button_fits(208.0 * 0.8, 80.0 * 0.8));
        assert!(!cartridge_button_fits(208.0 * 0.45, 80.0 * 0.45));
    }

    #[::core::prelude::v1::test]
    fn unwired_bus_port_is_named() {
        let (mut c, dir) = doom("unwired");
        let link = c
            .board_graph()
            .wires
            .iter()
            .find(|w| {
                crate::board_layer::link_tunnel(w.id).is_some() && w.net_name.as_deref() == Some("dmem_addr")
            })
            .expect("dmem_addr link")
            .id;
        assert!(c.delete_wire(link));
        assert_eq!(
            device_map(c.board_graph()),
            Err("Wire the CPU's dmem_addr to the memory bus".to_string())
        );
        // Wiring it back from the hub to the CPU's port restores the machine.
        let hub = node_of(&c, |k| matches!(k, SchematicNodeKind::Device(DeviceKind::MemoryBus)));
        let port = node_of(&c, |k| matches!(k, SchematicNodeKind::OutputPort { name, .. } if name == "dmem_addr"));
        let hub_pin = pin_named(c.board_graph().node(hub).unwrap(), "dmem_addr").unwrap();
        assert!(c.connect_pins(hub_pin, PinId { node: port, index: 0 }).is_some());
        assert_eq!(device_map(c.board_graph()), Ok(DeviceMap::reference()));
        c.undo();
        assert!(device_map(c.board_graph()).is_err(), "undo takes the wire away again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[::core::prelude::v1::test]
    fn unplaced_screen_is_unmapped() {
        let (mut c, dir) = doom("no_screen");
        let screen = node_of(&c, |k| matches!(k, SchematicNodeKind::Device(DeviceKind::Screen { .. })));
        assert_eq!(c.delete_nodes(&[screen]), 1);
        let map = device_map(c.board_graph()).expect("still a machine");
        assert_eq!((map.screen, map.frame_flip), (None, None));
        assert_eq!(map.ram, Some(0));

        // The runner still boots Doom without a screen: the console keeps printing.
        let runner = DoomRunner::new();
        runner.send(DoomCommand::Configure { map, program: doom_cartridge().to_vec() });
        runner.send(DoomCommand::Start(reference_cpu()));
        runner.send(DoomCommand::Run);
        let start = Instant::now();
        let mut s = runner.status();
        while !s.console_tail.contains("Z_Init") && start.elapsed() < Duration::from_secs(60) {
            std::thread::sleep(Duration::from_millis(20));
            s = runner.status();
        }
        runner.send(DoomCommand::Pause);
        assert!(s.console_tail.contains("Z_Init"), "{s:#?}");
        assert!(s.error.is_none(), "{:?}", s.error);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[::core::prelude::v1::test]
    fn editing_the_code_redraws_the_circuit_beside_the_editor() {
        let (mut c, dir) = doom("redraw");
        let before = c.circuit_rect().unwrap();
        // A CPU with its own 1-bit input: the board draws it, and a key can drive it.
        let code = c.verilog_source.replace("input         rst,", "input         rst,\n  input go,");
        assert_ne!(code, c.verilog_source);
        c.set_code_for_tab(EditorTab::Verilog, code);
        c.verilog_dirty_at = Some(Instant::now() - Duration::from_secs(1));
        assert!(c.poll_debounced_compile(), "edits re-synthesize after the debounce");
        assert_ne!(c.circuit_rect().unwrap(), before);
        assert_eq!(device_map(c.board_graph()), Ok(DeviceMap::reference()), "links survive");

        let go = node_of(&c, |k| matches!(k, SchematicNodeKind::InputPort { name, .. } if name == "go"));
        let clk = node_of(&c, |k| matches!(k, SchematicNodeKind::InputPort { name, .. } if name == "clk"));
        c.click_node(clk, false);
        assert_eq!(c.properties_card(), None, "the clock is the machine's");
        c.click_node(go, false);
        assert_eq!(c.properties_card(), Some(go));
        c.set_input_key(go, Some("space".into()));
        assert!(c.key_event("space", true));
        assert_eq!(c.input_value("go").and_then(|v| v.to_u64()), Some(1));
        c.release_bound_keys();
        assert_eq!(c.input_value("go").and_then(|v| v.to_u64()), Some(0));

        // Moving the Editor takes its circuit along.
        let editor = node_of(&c, |k| matches!(k, SchematicNodeKind::Editor { .. }));
        let (lo, _) = c.circuit_rect().unwrap();
        c.move_node(editor, Vec2::new(0.0, 160.0));
        assert_eq!(c.circuit_rect().unwrap().0.y, lo.y + 160.0);

        // The binding is saved with the project, and so is the layer.
        let project = c.export_project("io");
        assert_eq!(project.port_keys.get("go").map(String::as_str), Some("space"));
        let back = crate::project_file::ProjectFile::from_json(&project.to_json()).unwrap();
        let (mut d, dir2) = controller("redraw_open");
        d.import_project(back);
        assert!(d.is_doom_sandbox());
        assert_eq!(d.layer.nodes.len(), c.layer.nodes.len());
        assert!(d.layer.nodes.iter().all(|n| n.id.0 >= bitlevel_core::LAYER_ID_BASE));
        assert_eq!(device_map(d.board_graph()), Ok(DeviceMap::reference()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir2);
    }

    #[::core::prelude::v1::test]
    fn devices_go_on_the_verilog_studio_board() {
        let (mut c, dir) = controller("studio");
        c.select_verilog_studio();
        assert_eq!(c.bench_mode, BenchMode::VerilogHw);
        let synthesized = c.board_graph().nodes.len();
        let gate = c.board_graph().nodes.iter().find(|n| matches!(n.kind, SchematicNodeKind::Primitive(_))).map(|n| (n.id, n.position));
        let hub = c.place_component_at(SchematicNodeKind::Device(DeviceKind::MemoryBus), Vec2::new(-600.0, 0.0));
        let note = c.place_component_at(crate::controller::note_kind(), Vec2::new(-600.0, 400.0));
        assert_eq!(c.board_graph().nodes.len(), synthesized + 2);
        assert!(c.node_is_editable(hub) && c.node_is_editable(note));
        assert!(c.schematic.node(hub).is_none(), "the Build board is untouched");
        // The synthesized circuit can't be moved or deleted.
        if let Some((id, pos)) = gate {
            assert!(!c.node_is_editable(id));
            c.move_node(id, Vec2::new(pos.x + 64.0, pos.y));
            assert_eq!(c.board_graph().node(id).unwrap().position, pos);
            assert_eq!(c.delete_nodes(&[id]), 0);
        }
        // A layer part wires to a circuit port of the same width only.
        let led = node_of(&c, |k| matches!(k, SchematicNodeKind::OutputPort { name, .. } if name == "led"));
        let hub_we = pin_named(c.board_graph().node(hub).unwrap(), "dmem_we").unwrap();
        assert!(c.connect_pins(hub_we, PinId { node: led, index: 0 }).is_none(), "1 bit vs 8 bits");
        assert_eq!(c.delete_nodes(&[note]), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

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
