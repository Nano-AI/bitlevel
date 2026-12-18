//! A machine built from nodes on a Verilog board (spec 8d): the CPU circuit the code produces,
//! wired into a Memory bus hub, and device nodes wired to the hub. This module reads that graph
//! ([`device_map`]: which devices are on the bus, whether every CPU bus port reaches the hub),
//! runs the CPU on [`DoomRunner`]'s thread, and draws the live parts inside their nodes: the
//! Screen's picture, the Terminal's text (through the controller's terminal text), the Control's
//! buttons and readout, the Cartridge's Load WAD…, and the PC / register strip under the circuit.
//! The Keyboard node sends real keys while it is selected on its own.

use crate::app::{BitLevelApp, file_label};
use crate::board_overlays::node_rect;
use crate::controller::{BenchMode, EditorTab, GameController};
use crate::doom_runner::{DoomCommand, DoomRunner, DoomStatus, PausedView, fetch_problem};
use crate::gate_shapes::{PANEL_TITLE_H, TERMINAL_PIN_GUTTER, zoom_px, zoom_text_px};
use crate::keys::{self, PressedKeyInfo};
use crate::materials::{self, Elevation, PlateKind};
use crate::theme;
use bitlevel_core::{
    CellKind, DeviceKind, LogicVec, MEMORY_BUS_CPU_PINS, NetId, Netlist, NetlistHash, NodeId,
    PinId, PortDir, SchematicGraph, SchematicNode, SchematicNodeKind,
};
use bitlevel_sim::rv32_kit::{doom_cartridge, test_kit};
use bitlevel_sim::{
    ComponentLibrary, DeviceMap, Divergence, StoreEvent, TurboSim, check_cpu, is_wad,
};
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
/// Status poll while running: a display frame, since the runner publishes each new Doom frame
/// (up to 60 Hz) as soon as it is drawn.
const POLL: Duration = Duration::from_millis(16);
/// Keep polling this long after a command so its effect (e.g. Run starting) is picked up.
const COMMAND_GRACE: Duration = Duration::from_millis(500);
/// Cycle budget per kit program (the reference CPU needs well under 1M).
const KIT_MAX_CYCLES: u64 = 2_000_000;
/// Console lines the Terminal node shows (the newest that fit).
const TERMINAL_LINES: usize = 40;
/// One `x10 00000104` register cell in the CPU strip (world units).
const REG_CELL_W: f32 = 92.0;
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

struct CachedBoardMeta {
    board_revision: u64,
    map_res: Result<DeviceMap, String>,
    own_inputs: Vec<String>,
    own_outputs: BTreeMap<String, usize>,
    ram: Option<NodeId>,
    cart: Option<NodeId>,
    screen: Option<SchematicNode>,
    terminal: Option<SchematicNode>,
    control: Option<SchematicNode>,
    cartridge: Option<SchematicNode>,
    has_keyboard: bool,
    circuit_rect: Option<(bitlevel_core::Vec2, bitlevel_core::Vec2)>,
}

impl CachedBoardMeta {
    fn build(ctrl: &GameController) -> Self {
        let board = ctrl.board_graph();
        let board_revision = ctrl.board_revision();
        let map_res = device_map(board);
        let mut own_inputs = Vec::new();
        let mut own_outputs = BTreeMap::new();
        let mut ram = None;
        let mut cart = None;
        let mut screen = None;
        let mut terminal = None;
        let mut control = None;
        let mut cartridge = None;
        let mut has_keyboard = false;

        for n in &board.nodes {
            match &n.kind {
                SchematicNodeKind::InputPort { name, .. }
                    if !MACHINE_PORTS.contains(&name.as_str()) =>
                {
                    own_inputs.push(name.clone());
                }
                SchematicNodeKind::OutputPort { name, width }
                    if !MACHINE_PORTS.contains(&name.as_str()) =>
                {
                    own_outputs.insert(name.clone(), *width);
                }
                SchematicNodeKind::Device(d) => match d {
                    DeviceKind::Ram { .. } if ram.is_none() => ram = Some(n.id),
                    DeviceKind::Cartridge { .. } if cart.is_none() => {
                        cart = Some(n.id);
                        cartridge = Some(n.clone());
                    }
                    DeviceKind::Screen { .. } if screen.is_none() => screen = Some(n.clone()),
                    DeviceKind::Terminal { .. } if terminal.is_none() => terminal = Some(n.clone()),
                    DeviceKind::Control { .. } if control.is_none() => control = Some(n.clone()),
                    DeviceKind::Keyboard { .. }
                        if !has_keyboard && keyboard_wired_to_bus(board, n.id) =>
                    {
                        has_keyboard = true;
                    }
                    _ => {}
                },
                _ => {}
            }
        }

        Self {
            board_revision,
            map_res,
            own_inputs,
            own_outputs,
            ram,
            cart,
            screen,
            terminal,
            control,
            cartridge,
            has_keyboard,
            circuit_rect: ctrl.circuit_rect(),
        }
    }
}

pub struct SystemBoard {
    runner: DoomRunner,
    status: DoomStatus,
    polling: bool,
    last_command: Instant,
    /// Netlist the runner's CPU was started from.
    started: Option<NetlistHash>,
    /// Machine last sent with `Configure`: `(map, ram_program_file)`.
    configured: Option<(DeviceMap, Option<PathBuf>)>,
    /// Fast key `(board_revision, ram_program_file)` matching `configured` in O(1).
    configured_key: Option<(u64, Option<PathBuf>)>,
    /// Cached device scan + `device_map` keyed by `board_revision`.
    board_meta: Option<CachedBoardMeta>,
    /// Cartridge file the runner holds.
    cartridge: Option<PathBuf>,
    check: KitCheck,
    /// Generation and CPU fingerprint for invalidating stale kit results when the CPU changes.
    check_gen: u64,
    check_source_hash: Option<u64>,
    check_netlist_hash: Option<NetlistHash>,
    /// Last-seen Verilog source & netlist hash to detect CPU edits.
    last_source_hash: Option<u64>,
    last_netlist_hash: Option<NetlistHash>,
    /// Framebuffer the image was built from, and the image.
    image: Option<(Arc<Vec<u32>>, Arc<RenderImage>)>,
    /// Status update last copied onto the board (terminal text, lamps).
    shown_updates: Option<u64>,
    /// Doom keys pressed through the Keyboard node and not yet released.
    held: BTreeSet<u8>,
    /// Order of currently held bus-wired Keyboard presses `(node, gpui_key, doom_key)`.
    held_stack: Vec<(NodeId, String, u8)>,
    mods: Modifiers,
    /// Values last sent to the CPU's own input ports.
    sent_inputs: BTreeMap<String, u64>,
    /// Keys belong to the machine right now (its bus-wired Keyboard is selected alone on a focused board).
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
            configured_key: None,
            board_meta: None,
            cartridge: None,
            check: KitCheck::Idle,
            check_gen: 0,
            check_source_hash: None,
            check_netlist_hash: None,
            last_source_hash: None,
            last_netlist_hash: None,
            image: None,
            shown_updates: None,
            held: BTreeSet::new(),
            held_stack: Vec::new(),
            mods: Modifiers::default(),
            sent_inputs: BTreeMap::new(),
            keys_live: false,
        }
    }
}

/// Drop the [`SystemBoard`] and explicitly release its cached `RenderImage` from the window's
/// GPU atlas so leaving the Doom board or switching modes never leaks texture memory.
pub(crate) fn clear_system(app: &mut BitLevelApp, window: &mut Window) {
    if let Some(mut sys) = app.system.take() {
        if let Some((_, img)) = sys.image.take() {
            let _ = window.drop_image(img);
        }
        app.controller.machine_outputs.clear();
    }
}

/// Whether Fast run is currently running on the machine (used to freeze the CPU circuit view).
pub(crate) fn is_fast_run_active(app: &BitLevelApp) -> bool {
    app.system
        .as_ref()
        .is_some_and(|p| p.status.running && p.status.fast_run)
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
        sound: None,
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
            DeviceKind::Speaker { base } => {
                map.sound.get_or_insert(base);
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
    let turbo = if status.turbo { "Turbo · " } else { "" };
    format!("{turbo}{:.1} MHz · {:.1} frames/s", status.mhz, status.fps)
}

/// Turbo unlocks once "Check my CPU" passed every kit group for the CPU on the board (the
/// result is cleared whenever the CPU changes).
fn kit_passed(check: &KitCheck) -> bool {
    matches!(check, KitCheck::Done(Ok(lines)) if !lines.is_empty() && lines.iter().all(|l| l.passed))
}

/// Toggle Turbo, or say how to unlock it.
fn toggle_turbo(app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>) {
    let Some(p) = app.system.as_ref() else { return };
    let on = !p.status.turbo;
    if on && !kit_passed(&p.check) {
        app.set_status("Turbo unlocks once your CPU passes Check my CPU.", false, cx);
        return;
    }
    send(app, DoomCommand::SetTurbo(on), window, cx);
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

/// Flatten `CellKind::CustomInst` cells against `library` so `bitlevel_sim::check_cpu`
/// can evaluate hierarchical schematic CPUs without modifying `bitlevel-sim`.
pub(crate) fn flatten_netlist_custom_insts(
    netlist: &Netlist,
    library: &ComponentLibrary,
    visiting: &mut Vec<(String, u32)>,
) -> Result<Netlist, String> {
    if !netlist
        .cells
        .iter()
        .any(|c| matches!(c.kind, CellKind::CustomInst { .. }))
    {
        return Ok(netlist.clone());
    }
    let mut flat = Netlist {
        module_name: netlist.module_name.clone(),
        ports: netlist.ports.clone(),
        nets: netlist.nets.clone(),
        port_nets: netlist.port_nets.clone(),
        cells: Vec::new(),
    };
    let mut used_names: std::collections::HashSet<String> =
        netlist.cells.iter().map(|c| c.name.clone()).collect();

    for (idx, cell) in netlist.cells.iter().enumerate() {
        let CellKind::CustomInst {
            component_id,
            version,
        } = &cell.kind
        else {
            flat.add_cell(
                cell.name.clone(),
                cell.kind.clone(),
                cell.width,
                cell.inputs.clone(),
                cell.outputs.clone(),
            );
            continue;
        };

        let def = library
            .get_by_id(component_id, *version)
            .ok_or_else(|| format!("Unknown custom component '{component_id}@v{version}'."))?;
        let key = (component_id.clone(), *version);
        if visiting.contains(&key) {
            return Err(format!(
                "Recursive custom component '{component_id}@v{version}' on cell '{}'.",
                cell.name
            ));
        }
        visiting.push(key);
        let sub = flatten_netlist_custom_insts(&def.netlist, library, visiting);
        visiting.pop();
        let sub = sub?;

        let prefix = if used_names.insert(format!("{}/", cell.name)) {
            cell.name.clone()
        } else {
            format!("{}_{idx}", cell.name)
        };
        let mut sub_net_map = Vec::with_capacity(sub.nets.len());
        for sub_net in &sub.nets {
            let name = if let Some(rest) = sub_net.name.strip_prefix("__") {
                format!("__{prefix}_{rest}")
            } else {
                format!("{prefix}/{}", sub_net.name)
            };
            let new_id = flat.add_net(name, sub_net.width);
            if let Some(dst) = flat.nets.get_mut(new_id.0 as usize) {
                dst.pullup = sub_net.pullup;
                dst.pulldown = sub_net.pulldown;
                dst.is_clock = sub_net.is_clock;
            }
            sub_net_map.push(new_id);
        }

        let mut sub_driven = vec![false; sub.nets.len()];
        for sub_cell in &sub.cells {
            if !matches!(sub_cell.kind, CellKind::PullUp | CellKind::PullDown) {
                for &nid in sub_cell.outputs.values() {
                    if let Some(d) = sub_driven.get_mut(nid.0 as usize) {
                        *d = true;
                    }
                }
            }
            let remap = |m: &BTreeMap<String, NetId>| {
                m.iter()
                    .filter_map(|(k, &v)| sub_net_map.get(v.0 as usize).map(|&n| (k.clone(), n)))
                    .collect()
            };
            flat.add_cell(
                format!("{prefix}/{}", sub_cell.name),
                sub_cell.kind.clone(),
                sub_cell.width,
                remap(&sub_cell.inputs),
                remap(&sub_cell.outputs),
            );
        }

        for port in &sub.ports {
            let Some(&sub_net) = sub.port_nets.get(&port.name) else {
                continue;
            };
            let Some(&mapped_sub) = sub_net_map.get(sub_net.0 as usize) else {
                continue;
            };
            let w = port.width.max(1);
            let drive_in = matches!(port.dir, PortDir::Input)
                || (matches!(port.dir, PortDir::InOut)
                    && !sub_driven.get(sub_net.0 as usize).copied().unwrap_or(false));
            let drive_out = matches!(port.dir, PortDir::Output)
                || (matches!(port.dir, PortDir::InOut)
                    && sub_driven.get(sub_net.0 as usize).copied().unwrap_or(false));
            if drive_in && let Some(&parent_in) = cell.inputs.get(&port.name) {
                flat.add_cell(
                    format!("{prefix}/__in_{}", port.name),
                    CellKind::Buf,
                    w,
                    BTreeMap::from([("a".into(), parent_in)]),
                    BTreeMap::from([("y".into(), mapped_sub)]),
                );
            }
            if drive_out && let Some(&parent_out) = cell.outputs.get(&port.name) {
                flat.add_cell(
                    format!("{prefix}/__out_{}", port.name),
                    CellKind::Buf,
                    w,
                    BTreeMap::from([("a".into(), mapped_sub)]),
                    BTreeMap::from([("y".into(), parent_out)]),
                );
            }
        }
    }
    Ok(flat)
}

/// Every kit program against `netlist` in lockstep with the RISC-V model. `Err` when the CPU
/// can't run at all (e.g. a missing bus port).
pub fn run_kit(netlist: &Netlist) -> Result<Vec<KitLine>, String> {
    run_kit_with_library(netlist, &ComponentLibrary::new())
}

/// Like [`run_kit`], resolving `CellKind::CustomInst` cells against `library`.
pub fn run_kit_with_library(
    netlist: &Netlist,
    library: &ComponentLibrary,
) -> Result<Vec<KitLine>, String> {
    let mut sim = TurboSim::compile_cpu_with_library(netlist, library).map_err(|diags| {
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
    let mut visiting = Vec::new();
    let flat = flatten_netlist_custom_insts(netlist, library, &mut visiting)?;
    test_kit()
        .iter()
        .map(|&(group, bin)| {
            let c = check_cpu(&flat, bin, KIT_MAX_CYCLES).map_err(|diags| {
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
/// Fill the node (aspect kept): snapping to whole multiples made the picture jump while zooming.
fn screen_scale(w: f32, h: f32) -> f32 {
    (w / SCREEN_W).min(h / SCREEN_H).max(0.0)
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
                    if p.runner.updates() == p.status.updates {
                        p.polling = p.status.running || p.last_command.elapsed() < COMMAND_GRACE;
                        return p.polling;
                    }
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

fn cpu_source_hash(ctrl: &GameController) -> u64 {
    if ctrl.bench_mode == BenchMode::Build {
        ctrl.board_revision()
    } else {
        ctrl.verilog_source_hash()
    }
}

/// The active CPU (Verilog editor in `VerilogHw`, or board schematic in `Build`), compiled for
/// turbo, or `None` (with a toast) if it doesn't build.
fn current_cpu(
    app: &mut BitLevelApp,
    cx: &mut Context<BitLevelApp>,
) -> Option<(Netlist, Option<NetlistHash>, std::sync::Arc<ComponentLibrary>)> {
    if app.controller.bench_mode != BenchMode::Build {
        let text = app.verilog_editor.read(cx).value().to_string();
        app.controller.set_code_for_tab(EditorTab::Verilog, text);
    }
    match app.controller.machine_cpu() {
        Ok((nl, hash)) => {
            let lib = app.controller.build_component_library();
            Some((nl, hash, lib))
        }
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
    let Some((netlist, hash, lib)) = current_cpu(app, cx) else {
        return;
    };
    let Some(p) = app.system.as_mut() else { return };
    // A new or edited CPU (or one that failed to start) powers the machine on from scratch.
    if hash.is_none() || p.started != hash || p.status.error.is_some() {
        p.runner.send(DoomCommand::StartWithLibrary(netlist, lib));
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
    let Some((netlist, net_hash, lib)) = current_cpu(app, cx) else {
        return;
    };
    let src_hash = cpu_source_hash(&app.controller);
    let Some(p) = app.system.as_mut() else { return };
    p.check = KitCheck::Running;
    p.check_gen = p.check_gen.wrapping_add(1);
    let check_gen = p.check_gen;
    p.check_source_hash = Some(src_hash);
    p.check_netlist_hash = net_hash;
    p.last_source_hash = Some(src_hash);
    p.last_netlist_hash = net_hash;
    let task = cx
        .background_executor()
        .spawn(async move { run_kit_with_library(&netlist, &lib) });
    cx.spawn_in(window, async move |this, cx| {
        let result = task.await;
        let _ = this.update(cx, |app, cx| {
            if let Some(p) = app.system.as_mut()
                && p.check_gen == check_gen
            {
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
        app.controller.set_device_file(key, path.to_path_buf());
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

/// Forward a key event directly to Doom when a `Screen` node is in fullscreen mode.
/// Preserves `Escape` (unmodified) so Doom's in-game menu works; `Shift+Esc` and `⌘` shortcuts
/// stay reserved for app fullscreen/command controls.
pub(crate) fn screen_key_should_forward(key: &str, mods: Modifiers) -> bool {
    !mods.platform
        && !key.eq_ignore_ascii_case("f11")
        && !(key == "escape" && mods.shift)
}

pub(crate) fn fullscreen_screen_key(
    app: &mut BitLevelApp,
    key: &str,
    mods: Modifiers,
    down: bool,
) -> bool {
    if app.system.is_none() || !screen_key_should_forward(key, mods) {
        return false;
    }
    send_key(app, key, down);
    true
}

/// Forward `Control` (fire) and `Shift` (run) changes to Doom while `Screen` is fullscreened.
pub(crate) fn fullscreen_screen_modifiers(app: &mut BitLevelApp, mods: Modifiers) {
    let Some(p) = app.system.as_mut() else { return };
    let was = std::mem::replace(&mut p.mods, mods);
    if was.control != mods.control {
        send_key(app, "control", mods.control);
    }
    if was.shift != mods.shift {
        send_key(app, "shift", mods.shift);
    }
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

/// Whether `id` is a Keyboard node wired to the Memory bus hub's `devices` pin.
/// A gate-wired Keyboard (even on a board that also has a Memory bus) returns `false` so its
/// keys stay on its gate-level `key[8]` output instead of going to the Doom runner.
pub(crate) fn keyboard_wired_to_bus(board: &SchematicGraph, id: NodeId) -> bool {
    let Some(hub) = board
        .nodes
        .iter()
        .find(|n| matches!(n.kind, SchematicNodeKind::Device(DeviceKind::MemoryBus)))
    else {
        return false;
    };
    let Some(devices_pin) = pin_named(hub, "devices") else {
        return false;
    };
    wired_to(board, devices_pin).any(|n| {
        n.id == id && matches!(n.kind, SchematicNodeKind::Device(DeviceKind::Keyboard { .. }))
    })
}

/// The machine's bus-wired Keyboard node is selected on its own (keys go to the machine).
fn keyboard_selected(app: &BitLevelApp) -> bool {
    if app.system.is_none() || app.controller.selected.len() != 1 {
        return false;
    }
    let board = app.controller.board_graph();
    app.controller
        .selected
        .first()
        .is_some_and(|&id| keyboard_wired_to_bus(board, id))
}

/// Keys belong to the machine (so ⌘⏎ and Ctrl+Enter stay with the game).
pub(crate) fn keys_live(app: &BitLevelApp) -> bool {
    app.system.as_ref().is_some_and(|p| p.keys_live)
}

/// Live pressed-key snapshot for a Keyboard node (bus-wired Doom Keyboard or gate-wired Keyboard).
pub(crate) fn keyboard_readout(app: &BitLevelApp, node_id: NodeId) -> Option<PressedKeyInfo> {
    if let Some(p) = app.system.as_ref()
        && let Some((_, key, doom_key)) = p.held_stack.iter().rfind(|(id, _, _)| *id == node_id)
    {
        return Some(PressedKeyInfo {
            label: keys::key_display_label(key),
            ascii_or_code: keys::ascii_for_key(key).unwrap_or(*doom_key),
            doom_key_code: Some(*doom_key),
            doom_name: keys::doom_key_name(*doom_key),
        });
    }
    app.controller.held_keyboard_key(node_id)
}

fn send_key(app: &mut BitLevelApp, key: &str, pressed: bool) {
    let Some(doom_key) = keys::doom_key_for(key) else {
        return;
    };
    let selected_kbd = app.controller.selected.first().copied();
    let Some(p) = app.system.as_mut() else {
        return;
    };
    let changed = if pressed {
        p.held.insert(doom_key)
    } else {
        p.held.remove(&doom_key)
    };
    if pressed {
        if let Some(kbd_id) = selected_kbd {
            p.held_stack.retain(|(_, _, dk)| *dk != doom_key);
            p.held_stack.push((kbd_id, key.to_string(), doom_key));
        }
    } else {
        p.held_stack.retain(|(_, _, dk)| *dk != doom_key);
    }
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
    p.held_stack.clear();
    p.mods = Modifiers::default();
}

// ---------------------------------------------------------------------------------------------
// Keeping the runner in step with the board
// ---------------------------------------------------------------------------------------------

fn ensure_board_meta<'a>(p: &'a mut SystemBoard, ctrl: &GameController) -> &'a CachedBoardMeta {
    let rev = ctrl.board_revision();
    let stale = p
        .board_meta
        .as_ref()
        .is_none_or(|m| m.board_revision != rev);
    if stale {
        p.board_meta = Some(CachedBoardMeta::build(ctrl));
    }
    // `board_meta` was just populated above when stale.
    p.board_meta.as_ref().expect("board_meta populated")
}

/// Map, RAM program, cartridge file, the CPU's own inputs; then copy the latest status onto the
/// board (terminal text, lamps).
fn sync(app: &mut BitLevelApp, window: &mut Window, cx: &mut Context<BitLevelApp>) {
    let doom = app.controller.is_doom_sandbox();
    let src_hash = cpu_source_hash(&app.controller);
    let net_hash = app.controller.netlist_hash;
    let board_rev = app.controller.board_revision();

    let (ram, cart, has_own_inputs, needs_configure, fresh_outputs) = {
        let Some(p) = app.system.as_mut() else { return };
        if p.last_source_hash != Some(src_hash) || p.last_netlist_hash != net_hash {
            let cpu_changed = p.check_source_hash.is_some_and(|h| h != src_hash)
                || (p.check_netlist_hash.is_some() && net_hash != p.check_netlist_hash);
            if cpu_changed && !matches!(p.check, KitCheck::Idle) {
                p.check = KitCheck::Idle;
                p.check_gen = p.check_gen.wrapping_add(1);
            }
            p.last_source_hash = Some(src_hash);
            p.last_netlist_hash = net_hash;
        }
        let meta = ensure_board_meta(p, &app.controller);
        let ram = meta.ram;
        let cart = meta.cart;
        let has_own_inputs = !meta.own_inputs.is_empty();
        let program_file = ram.and_then(|id| app.controller.device_file(id).cloned());
        let needs_configure = p
            .configured_key
            .as_ref()
            .is_none_or(|(r, f)| *r != board_rev || *f != program_file);
        let fresh = p.shown_updates != Some(p.status.updates);
        p.shown_updates = Some(p.status.updates);
        (ram, cart, has_own_inputs, needs_configure, fresh)
    };

    let program_file = if needs_configure {
        ram.and_then(|id| app.controller.device_file(id).cloned())
    } else {
        None
    };
    let cart_file = cart.and_then(|id| app.controller.device_file(id).cloned());
    let inputs: Vec<(String, u64)> = if has_own_inputs {
        let Some(p) = app.system.as_ref() else { return };
        let Some(meta) = p.board_meta.as_ref() else { return };
        meta.own_inputs
            .iter()
            .map(|name| {
                let v = app
                    .controller
                    .input_value(name)
                    .and_then(|v| v.to_u64())
                    .unwrap_or(0);
                (name.clone(), v)
            })
            .collect()
    } else {
        Vec::new()
    };

    let Some(p) = app.system.as_mut() else { return };
    if needs_configure {
        let map_opt = p
            .board_meta
            .as_ref()
            .and_then(|m| m.map_res.as_ref().ok().cloned());
        if let Some(map) = map_opt {
            p.configured_key = Some((board_rev, program_file.clone()));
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
                            p.runner.send(DoomCommand::Configure {
                                map: want.0,
                                program,
                            });
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }
    }
    for (name, v) in inputs {
        if p.sent_inputs.get(&name) != Some(&v) {
            p.runner
                .send(DoomCommand::SetInput { port: name.clone(), value: v });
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
    if fresh_outputs {
        let lamps: BTreeMap<String, LogicVec> = {
            let Some(meta) = p.board_meta.as_ref() else { return };
            p.status
                .outputs
                .iter()
                .filter_map(|(name, &v)| {
                    Some((name.clone(), LogicVec::from_u64(v, *meta.own_outputs.get(name)?)))
                })
                .collect()
        };
        if app.controller.machine_outputs != lamps {
            app.controller.machine_outputs = lamps;
            app.controller.bump_sim_revision();
        }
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

/// Ensure `app.system` exists, is synced with the board, and holds an up-to-date `RenderImage`.
fn ensure_synced_system(
    app: &mut BitLevelApp,
    canvas_focused: bool,
    force_keys_live: bool,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> bool {
    if !app.controller.hosts_system_machine() || !has_machine(app.controller.board_graph()) {
        clear_system(app, window);
        return false;
    }
    if app.system.is_none() {
        app.system = Some(SystemBoard::new());
        // Run Doom remembers its WAD (often 12 MB, read off the UI thread by `sync`).
        let cart = device_node(
            app.controller.board_graph(),
            |d| matches!(d, DeviceKind::Cartridge { .. }),
        );
        if app.controller.is_doom_sandbox()
            && cart.is_some_and(|id| app.controller.device_file(id).is_none())
            && let Some(path) = remembered_wad()
        {
            remember_cartridge(app, &path);
        }
    }
    sync(app, window, cx);
    let live = force_keys_live || (canvas_focused && keyboard_selected(app));
    if !live && app.system.as_ref().is_some_and(|p| !p.held.is_empty()) {
        release_held(app);
    }
    let Some(p) = app.system.as_mut() else {
        return false;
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
    true
}

/// Overlays for a board with a machine on it (none otherwise; the runner stops when the
/// machine leaves the board).
pub(crate) fn overlays(
    app: &mut BitLevelApp,
    canvas_focused: bool,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Vec<AnyElement> {
    if !ensure_synced_system(app, canvas_focused, false, window, cx) {
        return Vec::new();
    }
    let Some(p) = app.system.as_ref() else {
        return Vec::new();
    };
    let vp = app.controller.viewport;
    let zoom = vp.zoom;
    let doom = app.controller.is_doom_sandbox();
    let no_cart_file = p
        .board_meta
        .as_ref()
        .and_then(|m| m.cartridge.as_ref())
        .is_none_or(|n| app.controller.device_file(n.id).is_none());

    let live = p.keys_live;
    let image = p.image.as_ref().map(|(_, img)| img.clone());
    let status = &p.status;
    let stall = stall_sentence(status, p.runner.stall_threshold());
    let checking = matches!(p.check, KitCheck::Running);
    let check_view = render_check(&p.check, zoom);
    let meta = p.board_meta.as_ref().expect("board_meta populated by sync");
    let map_problem = meta.map_res.as_ref().err().cloned();
    let screen = meta.screen.as_ref();
    let terminal = meta.terminal.as_ref();
    let control = meta.control.as_ref();
    let has_keyboard = meta.has_keyboard;
    let cartridge = meta.cartridge.as_ref();
    let circuit = meta.circuit_rect;
    let mut out = Vec::new();

    // Screen: the framebuffer filling the node body (aspect kept), so it zooms with the board.
    if let (Some(n), Some(image)) = (screen, image) {
        let (x, y, w, h) = body_rect(vp, n);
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

    // Terminal: the console's last lines scaled proportionally with zoom, keeping clear of the
    // left pin gutter (`TERMINAL_PIN_GUTTER` reserved for `data[8]` and `we`).
    if let Some(n) = terminal {
        let (x, y, w, h) = body_rect(vp, n);
        let gutter = (TERMINAL_PIN_GUTTER + 6.0) * zoom;
        let trimmed = status.console_tail.trim_end_matches('\n');
        let mut tail: Vec<&str> = if trimmed.is_empty() {
            Vec::new()
        } else {
            trimmed.rsplit('\n').take(TERMINAL_LINES).collect()
        };
        tail.reverse();
        out.push(
            div()
                .absolute()
                .left(px(x + gutter))
                .top(px(y + 4.0 * zoom))
                .w(px((w - gutter - 6.0 * zoom).max(0.0)))
                .h(px((h - 8.0 * zoom).max(0.0)))
                .overflow_hidden()
                .v_flex()
                .justify_end()
                .children(tail.into_iter().map(|l| mono_line(l.to_string(), theme::SIG_ONE, zoom)))
                .into_any_element(),
        );
    }

    // Control: Run / Pause, Reset, Fast run, Check my CPU, readout and hints, always visible and
    // scaled proportionally with zoom.
    if let Some(n) = control {
        let (x, y, w, h) = body_rect(vp, n);
        let running = status.running;
        let fast_run = status.fast_run;
        let turbo = status.turbo;
        let turbo_ready = kit_passed(&p.check);
        let btn = |id: &'static str, label: &'static str, kind: PlateKind, pressed: bool| {
            materials::plate_button(id, label, kind, pressed)
                .h(zoom_px(26.0, zoom))
                .px(zoom_px(10.0, zoom))
                .gap(zoom_px(4.0, zoom))
                .rounded(zoom_px(4.0, zoom))
                .text_size(zoom_text_px(theme::T13, zoom))
                .flex_1()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        };
        let row_gap = zoom_px(6.0, zoom);
        let row1 = div()
            .h_flex()
            .w_full()
            .gap(row_gap)
            .child(if running {
                btn("sys-pause", "Pause", PlateKind::Secondary, false)
                    .on_click(cx.listener(|app, _, window, cx| send(app, DoomCommand::Pause, window, cx)))
            } else {
                btn("sys-run", "Run", PlateKind::Primary, false)
                    .on_click(cx.listener(|app, _, window, cx| run(app, window, cx)))
            })
            .child(
                btn("sys-reset", "Reset", PlateKind::Secondary, false)
                    .on_click(cx.listener(|app, _, window, cx| send(app, DoomCommand::Reset, window, cx))),
            )
            .child(
                btn("sys-turbo", "Turbo", PlateKind::Secondary, turbo)
                    .opacity(if turbo || turbo_ready { 1.0 } else { 0.5 })
                    .tooltip(move |window, cx| {
                        Tooltip::new(if turbo {
                            "Turbo is on: the RV32IM spec your CPU passed runs in its place, in real time"
                        } else if turbo_ready {
                            "Run Doom at full speed on the RV32IM spec your CPU passed (reboots Doom)"
                        } else {
                            "Unlocks once your CPU passes Check my CPU"
                        })
                        .build(window, cx)
                    })
                    .on_click(cx.listener(|app, _, window, cx| toggle_turbo(app, window, cx))),
            );
        let row2 = div()
            .h_flex()
            .w_full()
            .gap(row_gap)
            .child(
                btn("sys-fast-run", "Fast run", PlateKind::Secondary, fast_run)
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
            )
            .child(
                btn(
                    "sys-check-cpu",
                    if checking { "Checking…" } else { "Check my CPU" },
                    PlateKind::Secondary,
                    checking,
                )
                .when(!checking, |b| {
                    b.on_click(cx.listener(|app, _, window, cx| check_my_cpu(app, window, cx)))
                }),
            );
        let note = |text: String, color: u32| {
            div()
                .text_size(zoom_text_px(theme::T13, zoom))
                .line_height(zoom_text_px(17.0, zoom))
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
                .gap(row_gap)
                .child(div().v_flex().w_full().gap(row_gap).child(row1).child(row2))
                .when(status.cycles > 0, |c| {
                    c.child(mono_line(readout(status), theme::INK_2, zoom))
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
        let (x, y, w, h) = node_rect(vp, n);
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
                .child(
                    div()
                        .absolute()
                        .right(px(8.0 * zoom))
                        .bottom(px(8.0 * zoom))
                        .child(
                            materials::plate_button("sys-load-cart", label, PlateKind::Secondary, false)
                                .h(zoom_px(24.0, zoom))
                                .px(zoom_px(10.0, zoom))
                                .rounded(zoom_px(4.0, zoom))
                                .text_size(zoom_text_px(theme::T13, zoom))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    if app.controller.is_doom_sandbox() {
                                        prompt_for_wad(window, cx);
                                    } else {
                                        crate::board_overlays::prompt_device_file(id, "Load file", window, cx);
                                    }
                                })),
                        ),
                )
                .into_any_element(),
        );
    }

    // PC and registers under the CPU circuit.
    if let Some((lo, hi)) = circuit {
        let x = vp.pan.x + lo.x * zoom;
        let y = vp.pan.y + (hi.y + 24.0) * zoom;
        let w = ((hi.x - lo.x) * zoom).max(REG_CELL_W * 4.0 * zoom);
        out.push(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .child(render_cpu_strip(
                    status.paused_view.as_ref(),
                    status.running && status.fast_run,
                    zoom,
                ))
                .into_any_element(),
        );
    }
    out
}

/// Full-window views for `SystemBoard`-hosted devices (`Screen`, `Terminal`, `Control`,
/// `Cartridge`), rendered at steady UI font sizes independent of canvas zoom.
pub(crate) fn render_fullscreen_device(
    app: &mut BitLevelApp,
    id: NodeId,
    window: &mut Window,
    cx: &mut Context<BitLevelApp>,
) -> Option<AnyElement> {
    let (label, device) = app.controller.board_graph().node(id).and_then(|n| {
        if let SchematicNodeKind::Device(d) = &n.kind {
            Some((n.label.clone(), d.clone()))
        } else {
            None
        }
    })?;

    match device {
        DeviceKind::Screen { .. } => {
            if !ensure_synced_system(app, true, true, window, cx) {
                return None;
            }
            let p = app.system.as_ref()?;
            let image = p.image.as_ref().map(|(_, img)| img.clone())?;
            let running = p.status.running;
            let status_text = if p.status.cycles > 0 {
                readout(&p.status)
            } else {
                "Paused — press Run to start Doom".into()
            };
            let error = p
                .board_meta
                .as_ref()
                .and_then(|m| m.map_res.as_ref().err().cloned())
                .or_else(|| p.status.error.clone());
            let no_wad = app.controller.is_doom_sandbox()
                && p.board_meta
                    .as_ref()
                    .and_then(|m| m.cartridge.as_ref())
                    .is_none_or(|c| app.controller.device_file(c.id).is_none());

            let focus_handle = app.focus_handle.clone();
            Some(
                div()
                    .id("fs-screen")
                    .relative()
                    .size_full()
                    .bg(rgb(0x050608))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        window.focus(&focus_handle, cx);
                    })
                    .child(
                        canvas(
                            |_, _, _| {},
                            move |bounds, _, window, _| {
                                let w = bounds.size.width.as_f32();
                                let h = bounds.size.height.as_f32();
                                let scale = (w / SCREEN_W).min(h / SCREEN_H).max(0.0);
                                let sw = SCREEN_W * scale;
                                let sh = SCREEN_H * scale;
                                let rect = Bounds::new(
                                    point(
                                        bounds.origin.x + px((w - sw) * 0.5),
                                        bounds.origin.y + px((h - sh) * 0.5),
                                    ),
                                    size(px(sw), px(sh)),
                                );
                                let _ = window.paint_image(
                                    rect,
                                    rect,
                                    Corners::default(),
                                    image,
                                    0,
                                    false,
                                );
                            },
                        )
                        .size_full(),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(12.0))
                            .left(px(12.0))
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py_1p5()
                            .rounded(px(6.0))
                            .bg(rgba(0x0C1016D8))
                            .child(
                                materials::plate_button(
                                    "fs-scr-run-toggle",
                                    if running { "Pause" } else { "Run" },
                                    if running {
                                        PlateKind::Secondary
                                    } else {
                                        PlateKind::Primary
                                    },
                                    false,
                                )
                                .h(px(26.0))
                                .px_2p5()
                                .text_size(px(theme::T13))
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    if running {
                                        send(app, DoomCommand::Pause, window, cx);
                                    } else {
                                        run(app, window, cx);
                                    }
                                    window.focus(&app.focus_handle, cx);
                                })),
                            )
                            .when(no_wad, |bar| {
                                bar.child(
                                    materials::plate_button(
                                        "fs-scr-wad",
                                        "Load WAD…",
                                        PlateKind::Secondary,
                                        false,
                                    )
                                    .h(px(26.0))
                                    .px_2p5()
                                    .text_size(px(theme::T13))
                                    .on_click(cx.listener(|_, _, window, cx| {
                                        prompt_for_wad(window, cx);
                                    })),
                                )
                            })
                            .child(
                                div()
                                    .font(theme::mono_font(FontWeight::NORMAL))
                                    .text_size(px(theme::T11))
                                    .text_color(rgb(theme::INK_2))
                                    .child(status_text),
                            )
                            .when_some(error, |bar, err| {
                                bar.child(
                                    div()
                                        .text_size(px(theme::T11))
                                        .text_color(rgb(theme::SIG_X))
                                        .child(err),
                                )
                            }),
                    )
                    .into_any_element(),
            )
        }
        DeviceKind::Terminal { .. } => {
            let synced = ensure_synced_system(app, false, false, window, cx);
            let bus_wired = synced
                && app
                    .system
                    .as_ref()
                    .and_then(|p| p.board_meta.as_ref())
                    .is_some_and(|m| m.terminal.as_ref().is_some_and(|t| t.id == id));
            let text = if bus_wired {
                app.system
                    .as_ref()
                    .map(|p| p.status.console_tail.clone())
                    .unwrap_or_default()
            } else {
                app.controller.terminal_text(id).to_string()
            };
            let lines: Vec<String> = text.lines().map(ToOwned::to_owned).collect();
            Some(
                div()
                    .id("fs-terminal")
                    .v_flex()
                    .size_full()
                    .bg(rgb(theme::STEEL_950))
                    .p_6()
                    .gap_4()
                    .child(
                        div()
                            .text_size(px(theme::T15))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::INK))
                            .child(format!("Terminal · {label}")),
                    )
                    .child(
                        materials::well()
                            .id("fs-terminal-scroll")
                            .flex_1()
                            .min_h_0()
                            .p_4()
                            .v_flex()
                            .gap_1()
                            .overflow_y_scroll()
                            .when(lines.is_empty(), |w| {
                                w.child(
                                    div()
                                        .font(theme::mono_font(FontWeight::NORMAL))
                                        .text_size(px(theme::T13))
                                        .text_color(rgb(theme::INK_3))
                                        .child("(no terminal output yet)"),
                                )
                            })
                            .children(lines.into_iter().map(|line| {
                                div()
                                    .font(theme::mono_font(FontWeight::NORMAL))
                                    .text_size(px(theme::T13))
                                    .line_height(px(18.0))
                                    .text_color(rgb(theme::SIG_ONE))
                                    .child(line)
                            })),
                    )
                    .into_any_element(),
            )
        }
        DeviceKind::Control { .. } => {
            if !ensure_synced_system(app, false, false, window, cx) {
                return None;
            }
            let p = app.system.as_ref()?;
            let running = p.status.running;
            let fast_run = p.status.fast_run;
            let turbo = p.status.turbo;
            let turbo_ready = kit_passed(&p.check);
            let checking = matches!(p.check, KitCheck::Running);
            let cycles = p.status.cycles;
            let readout_line = readout(&p.status);
            let stall = stall_sentence(&p.status, p.runner.stall_threshold());
            let error = p
                .board_meta
                .as_ref()
                .and_then(|m| m.map_res.as_ref().err().cloned())
                .or_else(|| p.status.error.clone());
            type KitCheckSnapshot = Result<Vec<(&'static str, bool, Option<String>)>, String>;
            let check_lines: Option<KitCheckSnapshot> = match &p.check {
                KitCheck::Idle | KitCheck::Running => None,
                KitCheck::Done(Err(e)) => Some(Err(e.clone())),
                KitCheck::Done(Ok(lines)) => Some(Ok(lines
                    .iter()
                    .map(|l| (l.group, l.passed, l.why.clone()))
                    .collect())),
            };
            let reg_view = p.status.paused_view.clone();

            Some(
                div()
                    .id("fs-control")
                    .v_flex()
                    .size_full()
                    .bg(rgb(theme::STEEL_950))
                    .p_6()
                    .gap_4()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .text_size(px(theme::T15))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(theme::INK))
                                    .child(format!("Control · {label}")),
                            )
                            .when(cycles > 0, |row| {
                                row.child(
                                    div()
                                        .font(theme::mono_font(FontWeight::NORMAL))
                                        .text_size(px(theme::T13))
                                        .text_color(rgb(theme::INK_2))
                                        .child(readout_line),
                                )
                            }),
                    )
                    .child(
                        div()
                            .h_flex()
                            .gap_2()
                            .child(
                                materials::plate_button(
                                    "fs-ctrl-run",
                                    if running { "Pause" } else { "Run" },
                                    if running {
                                        PlateKind::Secondary
                                    } else {
                                        PlateKind::Primary
                                    },
                                    false,
                                )
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    if running {
                                        send(app, DoomCommand::Pause, window, cx);
                                    } else {
                                        run(app, window, cx);
                                    }
                                    window.focus(&app.focus_handle, cx);
                                })),
                            )
                            .child(
                                materials::plate_button(
                                    "fs-ctrl-reset",
                                    "Reset",
                                    PlateKind::Secondary,
                                    false,
                                )
                                .on_click(cx.listener(|app, _, window, cx| {
                                    send(app, DoomCommand::Reset, window, cx);
                                })),
                            )
                            .child(
                                materials::plate_button(
                                    "fs-ctrl-fast",
                                    "Fast run",
                                    PlateKind::Secondary,
                                    fast_run,
                                )
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    send(app, DoomCommand::SetFastRun(!fast_run), window, cx);
                                })),
                            )
                            .child(
                                materials::plate_button("fs-ctrl-turbo", "Turbo", PlateKind::Secondary, turbo)
                                    .opacity(if turbo || turbo_ready { 1.0 } else { 0.5 })
                                    .on_click(cx.listener(|app, _, window, cx| {
                                        toggle_turbo(app, window, cx);
                                    })),
                            )
                            .child(
                                materials::plate_button(
                                    "fs-ctrl-kit",
                                    if checking { "Checking…" } else { "Check my CPU" },
                                    PlateKind::Secondary,
                                    checking,
                                )
                                .when(!checking, |b| {
                                    b.on_click(cx.listener(|app, _, window, cx| {
                                        check_my_cpu(app, window, cx);
                                    }))
                                }),
                            ),
                    )
                    .when_some(error, |c, err| {
                        c.child(
                            div()
                                .text_size(px(theme::T13))
                                .text_color(rgb(theme::SIG_X))
                                .child(err),
                        )
                    })
                    .when_some(stall, |c, s| {
                        c.child(
                            div()
                                .text_size(px(theme::T13))
                                .text_color(rgb(theme::AMBER))
                                .child(s),
                        )
                    })
                    .when_some(check_lines, |c, res| match res {
                        Err(e) => c.child(
                            materials::panel(Elevation::Flush).p_3().child(
                                div()
                                    .text_size(px(theme::T13))
                                    .text_color(rgb(theme::SIG_X))
                                    .child(e),
                            ),
                        ),
                        Ok(lines) => c.child(
                            materials::panel(Elevation::Flush)
                                .v_flex()
                                .p_3()
                                .gap_1p5()
                                .children(lines.into_iter().map(|(group, ok, why)| {
                                    div()
                                        .h_flex()
                                        .gap_2()
                                        .text_size(px(theme::T13))
                                        .text_color(rgb(if ok {
                                            theme::SIG_ONE
                                        } else {
                                            theme::SIG_X
                                        }))
                                        .child(format!(
                                            "{} {group}",
                                            if ok { "PASS" } else { "FAIL" }
                                        ))
                                        .when_some(why, |r, w| {
                                            r.child(
                                                div()
                                                    .text_color(rgb(theme::INK_2))
                                                    .child(w),
                                            )
                                        })
                                })),
                        ),
                    })
                    .child(render_cpu_strip(reg_view.as_ref(), running && fast_run, 1.0))
                    .into_any_element(),
            )
        }
        DeviceKind::Cartridge { .. } => {
            let _ = ensure_synced_system(app, false, false, window, cx);
            let doom = app.controller.is_doom_sandbox();
            let file_name = app
                .controller
                .device_file(id)
                .map(|p| file_label(p))
                .unwrap_or_else(|| "None loaded".into());
            let btn_label = if doom { "Load WAD…" } else { "Load file…" };
            Some(
                div()
                    .id("fs-cartridge")
                    .v_flex()
                    .size_full()
                    .bg(rgb(theme::STEEL_950))
                    .p_6()
                    .gap_4()
                    .on_drop(cx.listener(|app, paths: &ExternalPaths, window, cx| {
                        if let Some(path) = paths.paths().first() {
                            drop_on_cartridge(app, path, window, cx);
                        }
                    }))
                    .child(
                        div()
                            .text_size(px(theme::T15))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::INK))
                            .child(format!("Cartridge · {label}")),
                    )
                    .child(
                        materials::panel(Elevation::Flush)
                            .v_flex()
                            .p_4()
                            .gap_3()
                            .child(
                                div()
                                    .font(theme::mono_font(FontWeight::NORMAL))
                                    .text_size(px(theme::T13))
                                    .text_color(rgb(theme::INK_2))
                                    .child(format!("Loaded file: {file_name}")),
                            )
                            .child(
                                div()
                                    .h_flex()
                                    .gap_2()
                                    .child(
                                        materials::plate_button(
                                            "fs-cart-load",
                                            btn_label,
                                            PlateKind::Primary,
                                            false,
                                        )
                                        .on_click(cx.listener(
                                            move |app, _, window, cx| {
                                                if app.controller.is_doom_sandbox() {
                                                    prompt_for_wad(window, cx);
                                                } else {
                                                    crate::board_overlays::prompt_device_file(
                                                        id,
                                                        "Load file",
                                                        window,
                                                        cx,
                                                    );
                                                }
                                            },
                                        )),
                                    ),
                            ),
                    )
                    .into_any_element(),
            )
        }
        _ => None,
    }
}

fn mono_line(text: String, color: u32, zoom: f32) -> Div {
    div()
        .font(theme::mono_font(FontWeight::NORMAL))
        .text_size(zoom_text_px(theme::T11, zoom))
        .line_height(zoom_text_px(14.0, zoom))
        .text_color(rgb(color))
        .whitespace_nowrap()
        .child(text)
}

/// `pc` and `x0`..`x31` of the running (or stopped) CPU, wrapping to the circuit's width.
/// `held`: Fast run is holding the values from the last stop.
fn render_cpu_strip(view: Option<&PausedView>, held: bool, zoom: f32) -> Div {
    let strip = materials::well()
        .h_flex()
        .flex_wrap()
        .gap_x(zoom_px(12.0, zoom))
        .gap_y(zoom_px(2.0, zoom))
        .p(zoom_px(8.0, zoom))
        .rounded(zoom_px(4.0, zoom));
    let Some(view) = view else {
        return strip.child(
            div()
                .text_size(zoom_text_px(theme::T13, zoom))
                .text_color(rgb(theme::INK_3))
                .child("The PC and registers show here once the CPU runs."),
        );
    };
    let pc = view.pc.map_or("–".to_string(), |pc| format!("{pc:08x}"));
    let strip = strip
        .child(mono_line(format!("pc {pc}"), theme::INK, zoom))
        .when(held, |s| {
            s.child(mono_line("updates on Pause".into(), theme::INK_3, zoom))
        });
    match view.regs {
        Some(regs) => {
            strip.children(regs.iter().enumerate().map(|(k, r)| {
                mono_line(format!("x{k:<2} {r:08x}"), theme::INK_2, zoom).w(px(REG_CELL_W * zoom))
            }))
        }
        None => strip.child(
            div()
                .text_size(zoom_text_px(theme::T13, zoom))
                .text_color(rgb(theme::INK_3))
                .child("Name the register file x (reg [31:0] x [0:31]) to see the registers."),
        ),
    }
}

/// The kit result inside the Control: a summary and the first failure (it must fit the node).
fn render_check(check: &KitCheck, zoom: f32) -> Option<Div> {
    let KitCheck::Done(result) = check else {
        return None;
    };
    let text = |s: String, color: u32| {
        div()
            .text_size(zoom_text_px(theme::T13, zoom))
            .line_height(zoom_text_px(17.0, zoom))
            .text_color(rgb(color))
            .child(s)
    };
    Some(match result {
        Err(e) => div().child(text(e.clone(), theme::SIG_X)),
        Ok(lines) => {
            let (summary, all, first_fail) = kit_summary(lines);
            div()
                .v_flex()
                .gap(zoom_px(2.0, zoom))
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
        assert!(vp.zoom > 0.0, "opens at zoom {}", vp.zoom);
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
        let _ = (line, fail);
    }

    #[::core::prelude::v1::test]
    fn gate_wired_keyboard_on_bus_board_is_not_bus_wired() {
        let (mut c, dir) = doom("gate_kbd_bus");
        let bus_kbd = node_of(&c, |k| matches!(k, SchematicNodeKind::Device(DeviceKind::Keyboard { .. })));
        assert!(keyboard_wired_to_bus(c.board_graph(), bus_kbd));

        // Place a second Keyboard with only gate-level wiring (bus pin left unwired).
        let gate_kbd = c.place_component_at(
            SchematicNodeKind::Device(DeviceKind::Keyboard { base: 0 }),
            Vec2::new(-800.0, 500.0),
        );
        assert!(!keyboard_wired_to_bus(c.board_graph(), gate_kbd));
        c.click_node(gate_kbd, false);
        assert!(c.key_event("a", true));
        let readout = c.held_keyboard_key(gate_kbd).expect("gate keyboard readout");
        assert_eq!(readout.label, "A");
        assert_eq!(readout.ascii_or_code, b'a');
        assert_eq!(readout.doom_key_code, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[::core::prelude::v1::test]
    fn emptied_doom_board_reopens_empty() {
        let (mut c, dir) = doom("emptied_doom");
        let all_layer_ids: Vec<NodeId> = c.layer.nodes.iter().map(|n| n.id).collect();
        assert!(!all_layer_ids.is_empty());
        c.delete_nodes(&all_layer_ids);
        assert!(c.layer.nodes.is_empty());

        let project = c.export_project("Empty Doom");
        assert!(project.layer.as_ref().is_some_and(|l| l.nodes.is_empty()));
        let back = crate::project_file::ProjectFile::from_json(&project.to_json()).unwrap();
        let (mut reopened, dir2) = controller("emptied_doom_reopen");
        reopened.import_project(back);
        assert!(reopened.is_doom_sandbox());
        assert!(
            reopened.layer.nodes.is_empty(),
            "emptied Doom board must not reload the preset layer: {:?}",
            reopened.layer.nodes.len()
        );
        assert!(!has_machine(reopened.board_graph()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir2);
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
    fn screen_scale_fills_the_node_keeping_aspect() {
        assert_eq!(screen_scale(700.0, 450.0), 2.1875);
        assert_eq!(screen_scale(960.0, 600.0), 3.0);
        assert_eq!(screen_scale(640.0, 1000.0), 2.0);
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

    #[::core::prelude::v1::test]
    fn doom_build_mode_compiles_board_schematic_with_custom_inst_into_turbo_and_runner() {
        use bitlevel_core::{CellKind, ComponentRef, CustomComponentDef, LogicVec, Netlist, PinId, PortDef, Vec2};
        use crate::controller::{BenchMode, GameController};
        use std::collections::BTreeMap;

        let dir = std::env::temp_dir().join(format!(
            "bitlevel_doom_build_custom_inst_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = bitlevel_curriculum::ProgressStore::at_path(dir.join("save.json"));
        let mut ctrl = GameController::with_progress_store(store);
        ctrl.select_sandbox(4);
        assert!(ctrl.is_doom_sandbox());

        // Both Build and VerilogHw are unlocked; Firmware stays locked.
        let modes = ctrl.allowed_bench_modes();
        assert!(modes.contains(&(BenchMode::Build, None)));
        assert!(modes.contains(&(BenchMode::VerilogHw, None)));
        assert!(modes.iter().any(|(m, why)| *m == BenchMode::Firmware && why.is_some()));

        ctrl.set_bench_mode(BenchMode::Build);
        assert_eq!(ctrl.bench_mode, BenchMode::Build);
        // Combined board still keeps the Doom machine hosted (`hosts_system_machine`) and has a
        // non-empty `circuit_rect` for the PC/register strip.
        assert!(ctrl.hosts_system_machine());
        assert!(ctrl.circuit_rect().is_some());
        assert!(has_machine(ctrl.board_graph()));
        assert!(device_map(ctrl.board_graph()).is_ok());

        // Register a reusable 32-bit pass-through/adder-like CustomComponent and wire a
        // schematic counter driving `imem_addr` so `fetch_problem` passes on DoomRunner.
        let mut sub_nl = Netlist::new("PcStep");
        let a_net = sub_nl.add_net("a", 32);
        let y_net = sub_nl.add_net("y", 32);
        let four = sub_nl.add_net("four", 32);
        sub_nl.ports.push(PortDef::input("a", 32));
        sub_nl.ports.push(PortDef::output("y", 32));
        sub_nl.port_nets.insert("a".into(), a_net);
        sub_nl.port_nets.insert("y".into(), y_net);
        sub_nl.add_cell(
            "c4",
            CellKind::Const(LogicVec::from_u64(4, 32)),
            32,
            BTreeMap::new(),
            BTreeMap::from([("y".into(), four)]),
        );
        sub_nl.add_cell(
            "add4",
            CellKind::Add,
            32,
            BTreeMap::from([("a".into(), a_net), ("b".into(), four)]),
            BTreeMap::from([("y".into(), y_net)]),
        );
        let step_def = CustomComponentDef {
            component_ref: ComponentRef::new("PcStep", 1),
            display_name: "PcStep".into(),
            description: "Adds 4".into(),
            is_reference_library: false,
            ports: sub_nl.ports.clone(),
            metrics: Default::default(),
            netlist: sub_nl,
            schematic: None,
        };
        let step_ref = ctrl.save_bundle.user_components.publish_version(step_def);
        ctrl.refresh_component_library();

        let port_id = |ctrl: &GameController, name: &str| {
            ctrl.schematic
                .nodes
                .iter()
                .find(|n| match &n.kind {
                    SchematicNodeKind::InputPort { name: pn, .. }
                    | SchematicNodeKind::OutputPort { name: pn, .. } => pn == name,
                    _ => false,
                })
                .map(|n| n.id)
                .unwrap()
        };
        let clk = port_id(&ctrl, "clk");
        let rst = port_id(&ctrl, "rst");
        let imem_addr = port_id(&ctrl, "imem_addr");

        let dff = ctrl.place_component(
            SchematicNodeKind::Primitive(CellKind::Dff {
                async_reset: false,
                reset_value: LogicVec::zeros(32),
            }),
            "PC",
            Vec2::new(720.0, 128.0),
        );
        let step_inst = ctrl
            .place_custom_component(step_ref, Vec2::new(720.0, 256.0))
            .unwrap();
        // Connect PC.q (pin 3) -> PcStep.a (pin 0) -> PC.d (pin 2) and imem_addr (pin 0).
        // Dff pins: 0=clk, 1=rst, 2=d, 3=q
        assert!(ctrl.connect_pins(PinId { node: clk, index: 0 }, PinId { node: dff, index: 0 }).is_some());
        assert!(ctrl.connect_pins(PinId { node: rst, index: 0 }, PinId { node: dff, index: 1 }).is_some());
        // Resize splitter/adapt or direct 32-bit? Dff width comes from wire/compiler, or check Dff pin widths:
        // Wait: Dff default pin width is 1; wire width check refuses 1 vs 32 unless BusAdapter or 1-bit!
        // Instead drive Dff directly? Better: put the 32-bit Dff inside `PcCounter` CustomComponent!
        let _ = (step_inst, imem_addr);

        let mut pc_nl = Netlist::new("PcCounter");
        let p_clk = pc_nl.add_net("clk", 1);
        let p_rst = pc_nl.add_net("rst", 1);
        let p_q = pc_nl.add_net("q", 32);
        let p_next = pc_nl.add_net("next", 32);
        let p_c4 = pc_nl.add_net("c4", 32);
        pc_nl.ports = vec![
            PortDef::input("clk", 1),
            PortDef::input("rst", 1),
            PortDef::output("q", 32),
        ];
        pc_nl.port_nets.insert("clk".into(), p_clk);
        pc_nl.port_nets.insert("rst".into(), p_rst);
        pc_nl.port_nets.insert("q".into(), p_q);
        pc_nl.add_cell(
            "c4",
            CellKind::Const(LogicVec::from_u64(4, 32)),
            32,
            BTreeMap::new(),
            BTreeMap::from([("y".into(), p_c4)]),
        );
        pc_nl.add_cell(
            "add4",
            CellKind::Add,
            32,
            BTreeMap::from([("a".into(), p_q), ("b".into(), p_c4)]),
            BTreeMap::from([("y".into(), p_next)]),
        );
        pc_nl.add_cell(
            "reg",
            CellKind::Dff {
                async_reset: false,
                reset_value: LogicVec::zeros(32),
            },
            32,
            BTreeMap::from([("clk".into(), p_clk), ("rst".into(), p_rst), ("d".into(), p_next)]),
            BTreeMap::from([("q".into(), p_q)]),
        );
        let pc_def = CustomComponentDef {
            component_ref: ComponentRef::new("PcCounter", 1),
            display_name: "PcCounter".into(),
            description: "32-bit PC counter".into(),
            is_reference_library: false,
            ports: pc_nl.ports.clone(),
            metrics: Default::default(),
            netlist: pc_nl,
            schematic: None,
        };
        let pc_ref = ctrl.save_bundle.user_components.publish_version(pc_def);
        ctrl.refresh_component_library();
        ctrl.undo();
        ctrl.undo();
        ctrl.undo();
        let pc_node = ctrl
            .place_custom_component(pc_ref, Vec2::new(720.0, 128.0))
            .unwrap();
        assert!(ctrl.connect_pins(PinId { node: clk, index: 0 }, PinId { node: pc_node, index: 0 }).is_some());
        assert!(ctrl.connect_pins(PinId { node: rst, index: 0 }, PinId { node: pc_node, index: 1 }).is_some());
        assert!(ctrl.connect_pins(PinId { node: pc_node, index: 2 }, PinId { node: imem_addr, index: 0 }).is_some());

        let (nl, _) = ctrl.doom_cpu().expect("schematic CPU builds");
        assert!(nl.cells.iter().any(|c| matches!(c.kind, CellKind::CustomInst { .. })));
        let lib = ctrl.build_component_library();
        let runner = DoomRunner::new();
        runner.send(DoomCommand::StartWithLibrary(nl, lib));
        runner.send(DoomCommand::Run);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let s = runner.status();
            assert!(s.error.is_none(), "unexpected runner error: {:?}", s.error);
            if s.cycles > 0 {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "runner did not advance");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        runner.send(DoomCommand::Pause);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[::core::prelude::v1::test]
    fn system_board_per_frame_meta_and_source_hash_are_cached_under_doom_reference_cpu() {
        let (mut ctrl, dir) = {
            let d = std::env::temp_dir().join(format!(
                "bitlevel_sys_perf_{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            let store = bitlevel_curriculum::ProgressStore::at_path(d.join("save.json"));
            (GameController::with_progress_store(store), d)
        };
        ctrl.select_sandbox(4);
        ctrl.load_reference_solution();
        assert!(ctrl.board_graph().nodes.len() > 100);

        let mut sys = SystemBoard::new();
        let rev0 = ctrl.board_revision();
        let _ = ensure_board_meta(&mut sys, &ctrl);

        let started = std::time::Instant::now();
        let mut checksum = 0u64;
        for _ in 0..1_000 {
            assert_eq!(ctrl.board_revision(), rev0);
            let meta = ensure_board_meta(&mut sys, &ctrl);
            checksum = checksum
                .wrapping_add(meta.board_revision)
                .wrapping_add(cpu_source_hash(&ctrl))
                .wrapping_add(ctrl.component_library().all().len() as u64);
        }
        let elapsed = started.elapsed();
        assert_ne!(checksum, 0);
        // 1,000 steady-state frames must stay well under 0.1 ms/frame (< 100 ms total).
        assert!(
            elapsed < std::time::Duration::from_millis(100),
            "1,000 steady-state frame meta/hash/lib queries took {:?}",
            elapsed
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[::core::prelude::v1::test]
    fn fullscreen_screen_key_preserves_plain_escape_for_doom_and_reserves_shift_escape() {
        let mut sys = SystemBoard::new();
        let plain = Modifiers::default();
        let shift = Modifiers {
            shift: true,
            ..Default::default()
        };
        let cmd = Modifiers {
            platform: true,
            ..Default::default()
        };
        assert!(screen_key_should_forward("escape", plain));
        assert!(!screen_key_should_forward("escape", shift));
        assert!(!screen_key_should_forward("escape", cmd));
        assert!(!screen_key_should_forward("f11", plain));
        assert!(screen_key_should_forward("w", plain));
        sys.held.insert(keys::doom_key_for("escape").unwrap());
        let released = release_all(&mut sys.held);
        assert_eq!(released.len(), 1);
        assert!(sys.held.is_empty());
    }
}
