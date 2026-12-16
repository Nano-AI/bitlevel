//! Runs the player's CPU against the Doom machine on a background thread. The UI sends
//! [`DoomCommand`]s and polls a [`DoomStatus`] snapshot; the thread owns the `TurboSim` and the
//! `DoomMachine` and runs in chunks while running: 100k cycles, or with Fast run on (the
//! default) about 100 ms of work, with status going out at most 4 times a second.

use bitlevel_core::Netlist;
use bitlevel_sim::rv32_kit::doom_cartridge;
use bitlevel_core::PortDir;
use bitlevel_sim::{DeviceMap, DoomMachine, FB_PIXELS, MemoryBus, TurboSim};
use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Virtual clock Doom's timer runs on in the app ("slow motion"). A gameplay frame costs about
/// 3.8M cycles on the reference CPU, so at 100 MHz each drawn frame advances about one game tic
/// (1/35 s) and Doom never spirals into catch-up tics. Tests keep the 1 MHz default.
pub const DOOM_NOMINAL_HZ: u64 = 100_000_000;
/// Cycles between command checks and status updates with Fast run off (~30 ms on the
/// reference CPU); also Fast run's chunk until the first MHz reading.
const CHUNK: u64 = 100_000;
/// Fast run: seconds of work per chunk (sized from the measured MHz), its upper bound in
/// cycles, and the shortest gap between status updates while running.
const FAST_CHUNK_SECS: f64 = 0.1;
const FAST_CHUNK_MAX: u64 = 100_000_000;
const FAST_PUBLISH_EVERY: Duration = Duration::from_millis(250);
/// No frame flip for this many cycles: the panel suggests "Check my CPU".
pub const STALL_THRESHOLD: u64 = 50_000_000;
/// MHz and frames/s are averaged over this window.
const RATE_WINDOW: Duration = Duration::from_millis(500);
const CONSOLE_TAIL_BYTES: usize = 4096;

pub enum DoomCommand {
    /// Compile `Netlist` as the CPU (bus ports required) and power the machine on, paused.
    Start(Netlist),
    Run,
    Pause,
    /// Power-cycle CPU and machine (the WAD stays), paused.
    Reset,
    Key {
        doom_key: u8,
        pressed: bool,
    },
    /// A valid WAD reboots the machine with it; anything else sets `error` and changes nothing.
    LoadWad(Vec<u8>),
    /// Any file as the cartridge; reboots the machine with it.
    LoadCartridge(Vec<u8>),
    /// The machine the board describes: its memory map and the program RAM starts with.
    /// Reboots it (the cartridge stays). Default: the reference map and the Doom program.
    Configure { map: DeviceMap, program: Vec<u8> },
    /// Drive one of the CPU's own input ports (spec 8c); kept across resets.
    SetInput { port: String, value: u64 },
    /// Fast run (on by default): bigger chunks, status at most 4×/s, and the PC/registers
    /// read back only while stopped.
    SetFastRun(bool),
}

#[derive(Debug, Clone)]
pub struct DoomStatus {
    /// 320×200 XRGB; replaced (not mutated) when a new frame arrives.
    pub framebuffer: Arc<Vec<u32>>,
    pub frames: u64,
    pub cycles: u64,
    pub mhz: f64,
    pub fps: f64,
    pub console_tail: String,
    pub running: bool,
    pub error: Option<String>,
    pub cycles_since_frame: u64,
    /// CPU readback, `None` before a CPU is started. Refreshed with every status update, but
    /// with Fast run on only while stopped (it holds still while running).
    pub paused_view: Option<PausedView>,
    pub fast_run: bool,
    /// Counts status updates: the panel repaints only when it moves.
    pub updates: u64,
    /// The CPU's own output ports (everything but the bus), by name.
    pub outputs: BTreeMap<String, u64>,
}

impl Default for DoomStatus {
    fn default() -> Self {
        Self {
            framebuffer: Arc::new(vec![0; FB_PIXELS]),
            frames: 0,
            cycles: 0,
            mhz: 0.0,
            fps: 0.0,
            console_tail: String::new(),
            running: false,
            error: None,
            cycles_since_frame: 0,
            paused_view: None,
            fast_run: true,
            updates: 0,
            outputs: BTreeMap::new(),
        }
    }
}

/// PC and registers, when the CPU names them like the bus spec (net `pc`, nets `x[0]`..`x[31]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PausedView {
    pub pc: Option<u32>,
    pub regs: Option<[u32; 32]>,
}

impl PausedView {
    pub fn read(sim: &TurboSim) -> Self {
        let mut regs = [0u32; 32];
        // x0 is hard-wired zero, so a CPU without an `x[0]` net still has a full register view.
        let all = (0..32).all(|k| match sim.get(&format!("x[{k}]")) {
            Some(v) => {
                regs[k] = v as u32;
                true
            }
            None => k == 0,
        });
        Self {
            pc: sim.get("pc").map(|v| v as u32),
            regs: all.then_some(regs),
        }
    }
}

/// Every read is `addi x0, x0, 0`: a working CPU walks its PC forward on it.
struct NopBus;

impl MemoryBus for NopBus {
    fn read32(&mut self, _addr: u32) -> u32 {
        0x0000_0013
    }
    fn write32(&mut self, _addr: u32, _data: u32, _mask: u8) {}
}

/// Plain-language reason `sim` can't run a program, if its `imem_addr` never moves after reset
/// (e.g. the starter module, which has no CPU logic yet). Leaves the CPU freshly reset.
pub fn fetch_problem(sim: &mut TurboSim) -> Option<String> {
    sim.reset_cpu();
    let first = sim.get("imem_addr");
    let moved = (0..16).any(|_| {
        sim.run_cpu(&mut NopBus, 1);
        sim.get("imem_addr") != first
    });
    sim.reset_cpu();
    (!moved).then(|| {
        "Your rv32_core never changes imem_addr, so it can't fetch a program yet. Write the CPU \
         in the module (the spec is linked at the top of the file)."
            .into()
    })
}

pub struct DoomRunner {
    tx: Option<Sender<DoomCommand>>,
    status: Arc<Mutex<DoomStatus>>,
    thread: Option<JoinHandle<()>>,
    stall_threshold: u64,
}

impl Default for DoomRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl DoomRunner {
    pub fn new() -> Self {
        Self::with_stall_threshold(STALL_THRESHOLD)
    }

    /// `stall_threshold`: cycles without a frame before the panel flags the CPU (tests lower it).
    pub fn with_stall_threshold(stall_threshold: u64) -> Self {
        let (tx, rx) = mpsc::channel();
        let status = Arc::new(Mutex::new(DoomStatus::default()));
        let shared = status.clone();
        let thread = std::thread::Builder::new()
            .name("doom-runner".into())
            .spawn(move || Worker::new(shared).run(rx))
            .expect("spawn doom runner thread");
        Self {
            tx: Some(tx),
            status,
            thread: Some(thread),
            stall_threshold,
        }
    }

    pub fn send(&self, cmd: DoomCommand) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(cmd);
        }
    }

    pub fn status(&self) -> DoomStatus {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    pub fn stall_threshold(&self) -> u64 {
        self.stall_threshold
    }
}

impl Drop for DoomRunner {
    fn drop(&mut self) {
        drop(self.tx.take()); // the thread sees the channel close after its current chunk
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Worker {
    shared: Arc<Mutex<DoomStatus>>,
    sim: Option<TurboSim>,
    machine: DoomMachine,
    map: DeviceMap,
    program: Vec<u8>,
    wad: Vec<u8>,
    /// Values for the CPU's own input ports, re-applied after every reset.
    inputs: BTreeMap<String, u64>,
    /// The CPU's own output ports.
    extra_outputs: Vec<String>,
    running: bool,
    error: Option<String>,
    /// Frame count last seen and the machine cycle it was first seen at.
    last_frame: (u64, u64),
    /// Start of the current rate window: (time, cycles, frames).
    rate_mark: (Instant, u64, u64),
    mhz: f64,
    fps: f64,
    /// Frame count whose framebuffer was last published.
    published_frames: Option<u64>,
    fast_run: bool,
    /// When status last went out, with the `(running, fast_run)` it showed.
    published: (Instant, bool, bool),
    updates: u64,
}

/// Bus ports every CPU has; any other port is the player's own I/O.
const BUS_OUTPUTS: [&str; 5] = ["imem_addr", "dmem_addr", "dmem_wdata", "dmem_wmask", "dmem_we"];

fn boot_machine(map: &DeviceMap, program: &[u8], cartridge: &[u8]) -> DoomMachine {
    let mut m = DoomMachine::with_map(program, map.clone());
    m.set_nominal_hz(DOOM_NOMINAL_HZ);
    m.load_cartridge(cartridge.to_vec());
    m
}

impl Worker {
    fn new(shared: Arc<Mutex<DoomStatus>>) -> Self {
        Self {
            shared,
            sim: None,
            machine: boot_machine(&DeviceMap::reference(), doom_cartridge(), &[]),
            map: DeviceMap::reference(),
            program: doom_cartridge().to_vec(),
            wad: Vec::new(),
            inputs: BTreeMap::new(),
            extra_outputs: Vec::new(),
            running: false,
            error: None,
            last_frame: (0, 0),
            rate_mark: (Instant::now(), 0, 0),
            mhz: 0.0,
            fps: 0.0,
            published_frames: None,
            fast_run: true,
            published: (Instant::now(), false, true),
            updates: 0,
        }
    }

    fn run(mut self, rx: Receiver<DoomCommand>) {
        loop {
            let cmd = if self.running {
                match rx.try_recv() {
                    Ok(c) => Some(c),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => return,
                }
            } else {
                match rx.recv() {
                    Ok(c) => Some(c),
                    Err(_) => return,
                }
            };
            match cmd {
                Some(c) => self.handle(c),
                None => self.run_chunk(),
            }
            if self.publish_due() {
                self.publish();
            }
        }
    }

    /// Always with Fast run off or while stopped; while running with Fast run on, at most
    /// every [`FAST_PUBLISH_EVERY`] unless running or Fast run just changed.
    fn publish_due(&self) -> bool {
        let (at, running, fast_run) = self.published;
        !self.fast_run
            || !self.running
            || (running, fast_run) != (self.running, self.fast_run)
            || at.elapsed() >= FAST_PUBLISH_EVERY
    }

    /// Cycles to run before checking for commands again.
    fn chunk(&self) -> u64 {
        if self.fast_run && self.mhz > 0.0 {
            ((self.mhz * 1e6 * FAST_CHUNK_SECS) as u64).clamp(CHUNK, FAST_CHUNK_MAX)
        } else {
            CHUNK
        }
    }

    fn handle(&mut self, cmd: DoomCommand) {
        match cmd {
            DoomCommand::Start(netlist) => {
                self.extra_outputs = netlist
                    .ports
                    .iter()
                    .filter(|p| p.dir == PortDir::Output && !BUS_OUTPUTS.contains(&p.name.as_str()))
                    .map(|p| p.name.clone())
                    .collect();
                let started = TurboSim::compile_cpu(&netlist)
                    .map_err(|diags| {
                        let msgs: Vec<_> = diags.iter().map(|d| d.message.as_str()).collect();
                        msgs.join("\n")
                    })
                    .and_then(|mut sim| match fetch_problem(&mut sim) {
                        Some(why) => Err(why),
                        None => Ok(sim),
                    });
                match started {
                    Ok(sim) => {
                        self.sim = Some(sim);
                        self.error = None;
                        self.reboot();
                    }
                    Err(why) => {
                        self.sim = None;
                        self.running = false;
                        self.error = Some(why);
                    }
                }
            }
            DoomCommand::Run => {
                if self.sim.is_none() {
                    self.error
                        .get_or_insert_with(|| "No CPU to run yet.".into());
                    return;
                }
                if self.machine.halted().is_some() {
                    self.reboot(); // Run after Doom quit (e.g. no WAD) boots it again
                }
                self.running = true;
                self.rate_mark = (Instant::now(), self.machine.cycles(), self.machine.frames());
            }
            DoomCommand::Pause => self.running = false,
            DoomCommand::Reset => self.reboot(),
            DoomCommand::Key { doom_key, pressed } => self.machine.push_key(doom_key, pressed),
            DoomCommand::LoadWad(bytes) => match self.machine.load_wad(bytes.clone()) {
                Ok(()) => self.swap_cartridge(bytes),
                Err(e) => self.error = Some(e),
            },
            DoomCommand::LoadCartridge(bytes) => self.swap_cartridge(bytes),
            DoomCommand::Configure { map, program } => match map.validate() {
                Ok(()) => {
                    self.map = map;
                    self.program = program;
                    self.error = None;
                    self.reboot();
                }
                Err(e) => {
                    self.running = false;
                    self.error = Some(e);
                }
            },
            DoomCommand::SetInput { port, value } => {
                if let Some(sim) = &mut self.sim {
                    sim.set_input(&port, value);
                }
                self.inputs.insert(port, value);
            }
            DoomCommand::SetFastRun(on) => self.fast_run = on,
        }
    }

    /// New cartridge bytes: reboot with them, still running if it was.
    fn swap_cartridge(&mut self, bytes: Vec<u8>) {
        self.wad = bytes;
        self.error = None;
        let running = self.running;
        self.reboot();
        self.running = running;
    }

    /// Fresh machine (same map, program and cartridge) and CPU reset; stops running.
    fn reboot(&mut self) {
        self.machine = boot_machine(&self.map, &self.program, &self.wad);
        if let Some(sim) = &mut self.sim {
            sim.reset_cpu();
            for (port, &value) in &self.inputs {
                sim.set_input(port, value);
            }
        }
        self.running = false;
        self.last_frame = (0, 0);
        self.mhz = 0.0;
        self.fps = 0.0;
        self.rate_mark = (Instant::now(), 0, 0);
        self.published_frames = None;
    }

    fn run_chunk(&mut self) {
        let chunk = self.chunk();
        let Some(sim) = &mut self.sim else {
            self.running = false;
            return;
        };
        sim.run_cpu(&mut self.machine, chunk);
        if self.machine.halted().is_some() {
            self.running = false;
        }
        let (cycles, frames) = (self.machine.cycles(), self.machine.frames());
        if frames != self.last_frame.0 {
            self.last_frame = (frames, cycles);
        }
        let (t0, c0, f0) = self.rate_mark;
        let secs = t0.elapsed().as_secs_f64();
        if t0.elapsed() >= RATE_WINDOW {
            self.mhz = cycles.saturating_sub(c0) as f64 / secs / 1e6;
            self.fps = frames.saturating_sub(f0) as f64 / secs;
            self.rate_mark = (Instant::now(), cycles, frames);
        }
    }

    fn publish(&mut self) {
        let frames = self.machine.frames();
        let fresh_frame = self.published_frames != Some(frames);
        let framebuffer = fresh_frame.then(|| Arc::new(self.machine.framebuffer().to_vec()));
        self.published_frames = Some(frames);
        let console = self.machine.console();
        let mut cut = console.len().saturating_sub(CONSOLE_TAIL_BYTES);
        while !console.is_char_boundary(cut) {
            cut += 1;
        }
        let live_view = !(self.fast_run && self.running);
        let paused_view = live_view.then(|| self.sim.as_ref().map(PausedView::read));
        let outputs: BTreeMap<String, u64> = match &self.sim {
            Some(sim) => self
                .extra_outputs
                .iter()
                .filter_map(|name| Some((name.clone(), sim.get(name)?)))
                .collect(),
            None => BTreeMap::new(),
        };
        self.updates += 1;
        self.published = (Instant::now(), self.running, self.fast_run);
        let Ok(mut s) = self.shared.lock() else {
            return;
        };
        if let Some(fb) = framebuffer {
            s.framebuffer = fb;
        }
        s.frames = frames;
        s.cycles = self.machine.cycles();
        s.mhz = self.mhz;
        s.fps = self.fps;
        s.console_tail = console[cut..].to_string();
        s.running = self.running;
        s.error = self.error.clone();
        s.cycles_since_frame = self.machine.cycles() - self.last_frame.1;
        if let Some(view) = paused_view {
            s.paused_view = view;
        }
        s.fast_run = self.fast_run;
        s.updates = self.updates;
        s.outputs = outputs;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bitlevel_hdl::{SynthOptions, synthesize_verilog_with_options};
    use std::time::{Duration, Instant};

    fn synth(top: &str, src: &str) -> Netlist {
        let opts = SynthOptions {
            lower_arithmetic_to_gates: false,
            run_linter: true,
        };
        let res = synthesize_verilog_with_options(top, src, opts);
        res.netlist
            .unwrap_or_else(|| panic!("{:#?}", res.diagnostics))
    }

    fn reference_cpu() -> Netlist {
        synth(
            "rv32_core",
            include_str!("../../../assets/doom/reference_cpu.v"),
        )
    }

    /// Poll until `done` or `limit`; returns the last status.
    fn wait(
        runner: &DoomRunner,
        limit: Duration,
        done: impl Fn(&DoomStatus) -> bool,
    ) -> DoomStatus {
        let start = Instant::now();
        loop {
            let s = runner.status();
            if done(&s) || start.elapsed() > limit {
                return s;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    const LOOPING_CPU: &str = "module rv32_core(input clk, input rst, input [31:0] imem_data,
           input [31:0] dmem_rdata, output [31:0] imem_addr, output [31:0] dmem_addr,
           output [31:0] dmem_wdata, output [3:0] dmem_wmask, output dmem_we);
           reg [31:0] pc;
           always @(posedge clk) pc <= rst ? 32'd0 : (pc ^ 32'd4);
           assign imem_addr = pc; assign dmem_addr = 32'd0; assign dmem_wdata = 32'd0;
           assign dmem_wmask = 4'd0; assign dmem_we = 1'b0;
         endmodule";

    #[test]
    fn starter_cpu_is_rejected_in_plain_words() {
        let starter = bitlevel_curriculum::fast_track::doom_preset()
            .starters
            .starter_verilog
            .unwrap();
        let mut sim = TurboSim::compile_cpu(&synth("rv32_core", &starter)).unwrap();
        assert!(fetch_problem(&mut sim).is_some_and(|w| w.contains("never changes imem_addr")));
        let mut sim = TurboSim::compile_cpu(&synth("rv32_core", LOOPING_CPU)).unwrap();
        assert_eq!(fetch_problem(&mut sim), None);
        let mut sim = TurboSim::compile_cpu(&reference_cpu()).unwrap();
        assert_eq!(fetch_problem(&mut sim), None);

        let runner = DoomRunner::new();
        runner.send(DoomCommand::Start(synth("rv32_core", &starter)));
        runner.send(DoomCommand::Run);
        let s = wait(&runner, Duration::from_secs(10), |s| s.error.is_some());
        assert!(
            s.error
                .is_some_and(|e| e.contains("never changes imem_addr"))
        );
        assert!(!s.running);
    }

    #[test]
    fn doom_runner_boots_reference_cpu() {
        let runner = DoomRunner::new();
        runner.send(DoomCommand::Start(reference_cpu()));
        runner.send(DoomCommand::Run);
        let s = wait(&runner, Duration::from_secs(60), |s| {
            s.console_tail.contains("Z_Init")
        });
        assert!(s.console_tail.contains("Z_Init"), "{s:#?}");
        assert!(s.error.is_none(), "{:?}", s.error);
    }

    #[test]
    fn doom_runner_reports_bad_wad() {
        let runner = DoomRunner::new();
        runner.send(DoomCommand::LoadWad(b"ZZZZ not a wad".to_vec()));
        let s = wait(&runner, Duration::from_secs(10), |s| s.error.is_some());
        assert!(
            s.error.as_deref().is_some_and(|e| e.contains("WAD")),
            "{s:#?}"
        );
        assert!(!s.running);
    }

    #[test]
    fn doom_runner_flags_stuck_cpu() {
        // Loops between addresses 0 and 4 forever and never stores: no frame ever arrives.
        let stuck = synth("rv32_core", LOOPING_CPU);
        let runner = DoomRunner::with_stall_threshold(1_000_000);
        runner.send(DoomCommand::Start(stuck));
        runner.send(DoomCommand::Run);
        let s = wait(&runner, Duration::from_secs(60), |s| {
            s.cycles_since_frame > 1_000_000
        });
        runner.send(DoomCommand::Pause);
        assert!(s.cycles_since_frame > 1_000_000, "{s:#?}");
        assert_eq!(s.frames, 0);
        assert_eq!(
            crate::system_board::stall_sentence(&s, runner.stall_threshold()).as_deref(),
            Some("No new frame in 1 M cycles — try Check my CPU")
        );
        let paused = wait(&runner, Duration::from_secs(10), |s| !s.running);
        assert!(!paused.running);
    }

    #[test]
    fn loading_a_wad_while_running_keeps_the_runner_alive() {
        // A CPU that never halts: Doom on the reference CPU gives up on a 4-byte WAD within
        // ~600k cycles, before the first 0.5 s MHz reading in a release build.
        let runner = DoomRunner::new();
        runner.send(DoomCommand::Start(synth("rv32_core", LOOPING_CPU)));
        runner.send(DoomCommand::LoadWad(b"IWAD".to_vec()));
        runner.send(DoomCommand::Run);
        let s = wait(&runner, Duration::from_secs(30), |s| s.mhz > 0.0);
        assert!(s.mhz > 0.0, "{s:#?}");
        let mut wad = b"IWAD".to_vec();
        wad.extend_from_slice(&[0; 8]);
        runner.send(DoomCommand::LoadWad(wad)); // reboots: cycles and frames restart at 0
        std::thread::sleep(Duration::from_millis(700)); // past the next 0.5 s rate window
        runner.send(DoomCommand::Pause);
        let s = wait(&runner, Duration::from_secs(10), |s| !s.running);
        assert!(!s.running, "runner stopped answering: {s:#?}");
        assert!(s.mhz < 1000.0, "mhz {}", s.mhz);
    }

    #[test]
    fn fast_run_throttles_status() {
        let runner = DoomRunner::new();
        runner.send(DoomCommand::Start(synth("rv32_core", LOOPING_CPU)));
        runner.send(DoomCommand::Run);
        let s = wait(&runner, Duration::from_secs(10), |s| s.running);
        assert!(s.running && s.fast_run, "{s:#?}");
        std::thread::sleep(Duration::from_secs(1));
        let fast = runner.status().updates - s.updates;
        assert!(fast <= 5, "{fast} status updates in 1 s of Fast run");

        runner.send(DoomCommand::SetFastRun(false));
        let s = wait(&runner, Duration::from_secs(10), |s| !s.fast_run);
        assert!(!s.fast_run && s.running, "{s:#?}");
        std::thread::sleep(Duration::from_secs(1));
        let slow = runner.status().updates - s.updates;
        assert!(
            slow > 5,
            "only {slow} status updates in 1 s with Fast run off"
        );
        runner.send(DoomCommand::Pause);
    }

    /// Test-only wrapper: the reference CPU plus the player's own I/O (spec 8c). A store to
    /// `0x4000_0000` latches `led`; a load there reads `sw`.
    const IO_TOP: &str = "module io_top(input clk, input rst, input [31:0] imem_data,
           input [31:0] dmem_rdata, output [31:0] imem_addr, output [31:0] dmem_addr,
           output [31:0] dmem_wdata, output [3:0] dmem_wmask, output dmem_we,
           input [7:0] sw, output [7:0] led);
           wire io = dmem_addr == 32'h40000000;
           wire [31:0] cpu_rdata = io ? {24'd0, sw} : dmem_rdata;
           reg [7:0] led_r;
           rv32_core cpu(.clk(clk), .rst(rst), .imem_data(imem_data), .dmem_rdata(cpu_rdata),
             .imem_addr(imem_addr), .dmem_addr(dmem_addr), .dmem_wdata(dmem_wdata),
             .dmem_wmask(dmem_wmask), .dmem_we(dmem_we));
           always @(posedge clk) if (dmem_we && io) led_r <= dmem_wdata[7:0];
           assign led = led_r;
         endmodule";

    #[test]
    fn extra_ports_pass_through() {
        let src = format!("{}\n{IO_TOP}", include_str!("../../../assets/doom/reference_cpu.v"));
        // lui x1, 0x40000 · lw x2, 0(x1) · sw x2, 0(x1) · then j . (stay put)
        let program: Vec<u8> = [0x4000_00B7u32, 0x0000_A103, 0x0020_A023, 0x0000_006F]
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .collect();
        let runner = DoomRunner::new();
        runner.send(DoomCommand::Configure {
            map: DeviceMap::reference(),
            program,
        });
        runner.send(DoomCommand::SetInput {
            port: "sw".into(),
            value: 0x5A,
        });
        runner.send(DoomCommand::Start(synth("io_top", &src)));
        runner.send(DoomCommand::Run);
        let s = wait(&runner, Duration::from_secs(20), |s| {
            s.outputs.get("led") == Some(&0x5A)
        });
        runner.send(DoomCommand::Pause);
        assert_eq!(s.outputs.get("led"), Some(&0x5A), "{s:#?}");
        assert!(s.error.is_none(), "{:?}", s.error);
        assert!(!s.outputs.contains_key("dmem_addr"), "bus ports aren't the player's I/O");
    }

    #[test]
    fn paused_view_reads_pc_and_registers() {
        let mut sim = TurboSim::compile_cpu(&reference_cpu()).unwrap();
        sim.reset_cpu();
        let (_, kit_alu) = bitlevel_sim::rv32_kit::test_kit()[0];
        let mut m = bitlevel_sim::DoomMachine::new(kit_alu);
        sim.run_cpu(&mut m, 50);
        let view = PausedView::read(&sim);
        assert!(view.pc.is_some_and(|pc| pc > 0), "{view:?}");
        let regs = view.regs.expect("x[0]..x[31] nets");
        assert_eq!(regs[0], 0);
        assert!(regs[1..].iter().any(|&r| r != 0), "{regs:?}");
    }
}
