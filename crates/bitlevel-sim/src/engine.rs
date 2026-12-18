//! High-performance compiled levelized 4-state (`0`, `1`, `X`, `Z`) digital logic & sequential
//! simulator (`SimEngine`).
//!
//! Features:
//! - Evaluates every [`CellKind`] primitive including combinational gates, arithmetic/comparators,
//!   bus `Split`/`Concat`, `TriBuf`, `PullUp`/`PullDown`, `Dff`, `Dlatch`, `Sram`, `Rom`,
//!   hierarchical `CustomInst`, embedded `Bl16Core`, and embedded `BitPioCore`
//! - Multi-driver wired net resolution via [`LogicBit::resolve_wired`] with weak pull-up/pull-down
//!   fallback and tri-state bus contention (`X`) detection
//! - Levelized topological scheduling with combinational loop detection & graceful convergence limit
//! - Cycle-by-cycle `tick()` recording compressed [`WaveformTrace`], O(1) time-travel snapshots
//!   (`seek_cycle(c)`), and [`CellMetrics`] computation.

use crate::cpu::{Bl16Cpu, Bl16Snapshot, CpuMode};
use crate::pio::{BitPioBlock, BitPioBlockSnapshot, PioSmConfig};
use crate::schematic_compile::ComponentLibrary;
use crate::timing::{analyze_timing, TimingConfig, TimingReport};
use bitlevel_core::{
    BitPioProgram, CellId, CellKind, CellMetrics, Diagnostic, LogicBit, LogicVec, NetId, Netlist,
    PortDir, SourceKind, WaveformTrace,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Maximum iterations allowed for combinational loop settling before flagging non-convergence.
pub const MAX_SETTLE_ITERS: usize = 64;

/// Configuration options for [`SimEngine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimConfig {
    /// Waveform timescale in nanoseconds (default: 20 ns = 50 MHz).
    pub timescale_ns: u32,
    /// Record all internal nets (true) or only top-level ports + probes (false).
    pub record_internal_nets: bool,
    /// Save O(1) time-travel snapshots every cycle.
    pub enable_snapshots: bool,
    /// Maximum combinational relaxation iterations before declaring oscillation.
    pub max_settle_iters: usize,
}

impl Default for SimConfig {
    fn default() -> Self {
        Self {
            timescale_ns: 20,
            record_internal_nets: false,
            enable_snapshots: true,
            max_settle_iters: MAX_SETTLE_ITERS,
        }
    }
}

/// Recorded tri-state / multi-driver bus contention event (`0` vs `1` -> `X`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentionEvent {
    pub cycle: u64,
    pub net_id: NetId,
    pub net_name: String,
    pub resolved_value: LogicVec,
}

/// Complete O(1)-restorable simulation state at a specific cycle.
#[derive(Debug, Clone)]
pub struct SimSnapshot {
    pub cycle: u64,
    pub net_values: Vec<LogicVec>,
    pub prev_net_values: Vec<LogicVec>,
    pub dff_state: BTreeMap<CellId, LogicVec>,
    pub latch_state: BTreeMap<CellId, LogicVec>,
    pub sram_state: BTreeMap<CellId, Vec<LogicVec>>,
    pub custom_sub_snapshots: BTreeMap<CellId, Box<SimSnapshot>>,
    pub cpu_snapshots: BTreeMap<CellId, Bl16Snapshot>,
    pub pio_snapshots: BTreeMap<CellId, BitPioBlockSnapshot>,
    pub external_inputs: BTreeMap<NetId, LogicVec>,
}

/// Compiled levelized 4-state digital logic & sequential simulator.
#[derive(Debug, Clone)]
pub struct SimEngine {
    netlist: Netlist,
    config: SimConfig,
    /// Topologically sorted combinational cells (evaluation order).
    comb_order: Vec<CellId>,
    /// True if the combinational subgraph contains a feedback cycle.
    has_comb_loop: bool,
    /// Sequential cells evaluated on clock edges (`Dff`, `Sram`, `Bl16Core`, `BitPioCore`).
    seq_cells: Vec<CellId>,
    /// Current 4-state value of every net (indexed by `NetId.0`).
    net_values: Vec<LogicVec>,
    /// Previous cycle net values (used for rising-edge clock detection).
    prev_net_values: Vec<LogicVec>,
    /// Externally driven top-level input/inout port values.
    external_inputs: BTreeMap<NetId, LogicVec>,
    /// DFF register values (`Q`).
    dff_state: BTreeMap<CellId, LogicVec>,
    /// Transparent D-latch stored values.
    latch_state: BTreeMap<CellId, LogicVec>,
    /// SRAM cell memory arrays.
    sram_state: BTreeMap<CellId, Vec<LogicVec>>,
    /// Embedded sub-engines for hierarchical `CustomInst` cells.
    custom_subs: BTreeMap<CellId, Box<SimEngine>>,
    /// Embedded `BL-16` CPU instances for `CellKind::Bl16Core`.
    cpu_cores: BTreeMap<CellId, Bl16Cpu>,
    /// Embedded `BitPIO` ASIC blocks for `CellKind::BitPioCore`.
    pio_cores: BTreeMap<CellId, BitPioBlock>,
    /// Optional probe names -> NetId to include in waveform trace.
    probes: BTreeMap<String, NetId>,
    /// Current simulation cycle counter.
    cycle: u64,
    /// Compressed waveform trace.
    trace: WaveformTrace,
    /// O(1) indexed state snapshots (`snapshots[c]` holds state after cycle `c`).
    snapshots: Vec<SimSnapshot>,
    /// Contention events detected during simulation.
    contentions: Vec<ContentionEvent>,
    /// Simulation diagnostics (e.g. combinational loop oscillation, missing custom IC).
    diagnostics: Vec<Diagnostic>,
}

impl SimEngine {
    /// Construct a new [`SimEngine`] from a canonical [`Netlist`] with default config.
    pub fn new(netlist: Netlist) -> Self {
        Self::with_library(netlist, &ComponentLibrary::new(), SimConfig::default())
    }

    /// Construct a [`SimEngine`] with a [`ComponentLibrary`] (for `CustomInst` resolution) and [`SimConfig`].
    pub fn with_library(
        netlist: Netlist,
        library: &ComponentLibrary,
        config: SimConfig,
    ) -> Self {
        let mut diagnostics = Vec::new();
        let net_values: Vec<LogicVec> = netlist
            .nets
            .iter()
            .map(|n| {
                if n.pullup && !n.pulldown {
                    LogicVec::ones(n.width)
                } else if n.pulldown && !n.pullup {
                    LogicVec::zeros(n.width)
                } else {
                    LogicVec::high_z(n.width)
                }
            })
            .collect();
        let prev_net_values = net_values.clone();

        // Partition cells into combinational vs sequential boundaries
        let mut comb_cells = Vec::new();
        let mut seq_cells = Vec::new();
        let mut dff_state = BTreeMap::new();
        let mut latch_state = BTreeMap::new();
        let mut sram_state = BTreeMap::new();
        let mut custom_subs = BTreeMap::new();
        let mut cpu_cores = BTreeMap::new();
        let mut pio_cores = BTreeMap::new();

        for cell in &netlist.cells {
            match &cell.kind {
                CellKind::Dff { reset_value, .. } => {
                    seq_cells.push(cell.id);
                    dff_state.insert(cell.id, reset_value.resize_zero(cell.width));
                }
                CellKind::Dlatch => {
                    comb_cells.push(cell.id);
                    latch_state.insert(cell.id, LogicVec::zeros(cell.width));
                }
                CellKind::Sram { depth, width } => {
                    seq_cells.push(cell.id);
                    sram_state.insert(cell.id, vec![LogicVec::zeros(*width); (*depth).max(1)]);
                }
                CellKind::Bl16Core { pipelined } => {
                    seq_cells.push(cell.id);
                    let mode = if *pipelined {
                        CpuMode::Pipelined3Stage
                    } else {
                        CpuMode::SingleCycle
                    };
                    cpu_cores.insert(cell.id, Bl16Cpu::new(mode));
                }
                CellKind::BitPioCore { .. } => {
                    seq_cells.push(cell.id);
                    pio_cores.insert(cell.id, BitPioBlock::new());
                }
                CellKind::CustomInst {
                    component_id,
                    version,
                } => {
                    if let Some(def) = library.get_by_id(component_id, *version) {
                        let sub_cfg = SimConfig {
                            enable_snapshots: false,
                            ..config
                        };
                        let sub = SimEngine::with_library(def.netlist.clone(), library, sub_cfg);
                        if sub.seq_cells.is_empty() && sub.custom_subs.is_empty() {
                            comb_cells.push(cell.id);
                        } else {
                            // Hierarchical sequential custom IC needs both comb & seq updates
                            comb_cells.push(cell.id);
                            seq_cells.push(cell.id);
                        }
                        custom_subs.insert(cell.id, Box::new(sub));
                    } else {
                        diagnostics.push(Diagnostic::error(
                            SourceKind::Simulation,
                            "SIM-E001",
                            format!(
                                "CustomInst '{}' references unregistered component '{}@v{}'",
                                cell.name, component_id, version
                            ),
                        ));
                        comb_cells.push(cell.id);
                    }
                }
                _ => {
                    comb_cells.push(cell.id);
                }
            }
        }

        // Levelize combinational cells via Kahn's topological sort
        let (comb_order, has_comb_loop) = levelize_comb_cells(&netlist, &comb_cells);
        if has_comb_loop {
            diagnostics.push(
                Diagnostic::warning(
                    SourceKind::Simulation,
                    "SIM-W001",
                    "Combinational feedback loop detected; using bounded fixed-point relaxation",
                )
                .with_hint("Insert a DFF stage to break combinational feedback loops."),
            );
        }

        let mut engine = Self {
            netlist,
            config,
            comb_order,
            has_comb_loop,
            seq_cells,
            net_values,
            prev_net_values,
            external_inputs: BTreeMap::new(),
            dff_state,
            latch_state,
            sram_state,
            custom_subs,
            cpu_cores,
            pio_cores,
            probes: BTreeMap::new(),
            cycle: 0,
            trace: WaveformTrace::new(config.timescale_ns),
            snapshots: Vec::new(),
            contentions: Vec::new(),
            diagnostics,
        };

        // Pre-register top-level ports in the waveform trace for deterministic ordering
        let port_specs: Vec<(String, usize)> = engine
            .netlist
            .ports
            .iter()
            .map(|p| (p.name.clone(), p.width))
            .collect();
        for (name, width) in port_specs {
            engine.trace.ensure_signal(name, width);
        }

        engine.eval_comb();
        engine
    }

    pub fn netlist(&self) -> &Netlist {
        &self.netlist
    }

    pub fn cycle(&self) -> u64 {
        self.cycle
    }

    pub fn trace(&self) -> &WaveformTrace {
        &self.trace
    }

    pub fn trace_mut(&mut self) -> &mut WaveformTrace {
        &mut self.trace
    }

    pub fn has_comb_loop(&self) -> bool {
        self.has_comb_loop
    }

    pub fn contentions(&self) -> &[ContentionEvent] {
        &self.contentions
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Attach named probe nets (from `SchematicCompileResult::probes`) to capture in waveform traces.
    pub fn set_probes(&mut self, probes: BTreeMap<String, NetId>) {
        for (label, &nid) in &probes {
            let width = self.netlist.net(nid).map(|n| n.width).unwrap_or(1);
            self.trace.ensure_signal(label.clone(), width);
        }
        self.probes = probes;
    }

    /// Compute ASIC/gate [`CellMetrics`], enriching `propagation_delay` with exact static timing depth.
    pub fn metrics(&self) -> CellMetrics {
        let mut m = CellMetrics::estimate_from_netlist(&self.netlist);
        let sta = analyze_timing(&self.netlist, TimingConfig::default());
        if sta.critical_depth > 0 {
            m.propagation_delay = sta.critical_depth;
        }
        m
    }

    /// Run static timing & CDC analysis on this engine's netlist.
    pub fn analyze_timing(&self, config: TimingConfig) -> TimingReport {
        analyze_timing(&self.netlist, config)
    }

    /// Access an embedded `BL-16` CPU core by [`CellId`] (e.g., to load firmware).
    pub fn cpu_core_mut(&mut self, cell_id: CellId) -> Option<&mut Bl16Cpu> {
        self.cpu_cores.get_mut(&cell_id)
    }

    pub fn cpu_core(&self, cell_id: CellId) -> Option<&Bl16Cpu> {
        self.cpu_cores.get(&cell_id)
    }

    /// Access an embedded `BitPIO` core by [`CellId`] (e.g., to load firmware onto SMs).
    pub fn pio_core_mut(&mut self, cell_id: CellId) -> Option<&mut BitPioBlock> {
        self.pio_cores.get_mut(&cell_id)
    }

    pub fn pio_core(&self, cell_id: CellId) -> Option<&BitPioBlock> {
        self.pio_cores.get(&cell_id)
    }

    /// Convenience helper to load a `BitPioProgram` into the first `BitPioCore` cell in the netlist.
    pub fn load_pio_program(&mut self, program: BitPioProgram, config: PioSmConfig) -> Option<usize> {
        let first_id = self.pio_cores.keys().next().copied()?;
        self.pio_cores
            .get_mut(&first_id)
            .map(|block| block.add_sm(program, config))
    }

    /// Drive a top-level input (or inout) port by name.
    pub fn set_input(&mut self, port_name: &str, value: LogicVec) -> bool {
        let Some(&nid) = self.netlist.port_nets.get(port_name) else {
            return false;
        };
        let width = self.netlist.net(nid).map(|n| n.width).unwrap_or(value.width());
        self.external_inputs.insert(nid, value.resize_zero(width));
        true
    }

    /// Drive a map of input ports at once.
    pub fn set_inputs(&mut self, inputs: &BTreeMap<String, LogicVec>) {
        for (name, val) in inputs {
            self.set_input(name, val.clone());
        }
    }

    /// Read the current 4-state value of a net by [`NetId`].
    pub fn get_net(&self, id: NetId) -> Option<&LogicVec> {
        self.net_values.get(id.0 as usize)
    }

    /// Read the current 4-state value of a top-level port by name.
    pub fn get_output(&self, port_name: &str) -> Option<&LogicVec> {
        let &nid = self.netlist.port_nets.get(port_name)?;
        self.get_net(nid)
    }

    /// Read all top-level output & inout ports as a map.
    pub fn outputs_map(&self) -> BTreeMap<String, LogicVec> {
        let mut out = BTreeMap::new();
        for port in &self.netlist.ports {
            if matches!(port.dir, PortDir::Output | PortDir::InOut)
                && let Some(v) = self.get_output(&port.name)
            {
                out.insert(port.name.clone(), v.clone());
            }
        }
        out
    }

    /// Reset sequential state, cycle counter, trace, and snapshots back to cycle 0.
    pub fn reset(&mut self) {
        self.cycle = 0;
        self.trace = WaveformTrace::new(self.config.timescale_ns);
        self.snapshots.clear();
        self.contentions.clear();
        self.external_inputs.clear();

        for cell in &self.netlist.cells {
            if let CellKind::Dff { reset_value, .. } = &cell.kind {
                self.dff_state
                    .insert(cell.id, reset_value.resize_zero(cell.width));
            } else if matches!(cell.kind, CellKind::Dlatch) {
                self.latch_state.insert(cell.id, LogicVec::zeros(cell.width));
            } else if let CellKind::Sram { depth, width } = &cell.kind {
                self.sram_state
                    .insert(cell.id, vec![LogicVec::zeros(*width); (*depth).max(1)]);
            }
        }
        for sub in self.custom_subs.values_mut() {
            sub.reset();
        }
        for cpu in self.cpu_cores.values_mut() {
            cpu.reset();
        }
        for pio in self.pio_cores.values_mut() {
            for sm in &mut pio.sms {
                sm.reset();
            }
            pio.irq_flags = 0;
            pio.cycle = 0;
        }
        for (i, net) in self.netlist.nets.iter().enumerate() {
            let init = if net.pullup && !net.pulldown {
                LogicVec::ones(net.width)
            } else if net.pulldown && !net.pullup {
                LogicVec::zeros(net.width)
            } else {
                LogicVec::high_z(net.width)
            };
            self.net_values[i] = init.clone();
            self.prev_net_values[i] = init;
        }
        self.eval_comb();
    }

    /// Evaluate combinational logic to steady state (with bounded fixed-point relaxation for loops).
    /// Returns `true` if settled cleanly, `false` if a combinational loop failed to converge.
    pub fn eval_comb(&mut self) -> bool {
        let max_iters = if self.has_comb_loop {
            self.config.max_settle_iters.max(2)
        } else {
            // Even without loops, 2 passes handle multi-driver / fan-in resolution cleanly
            2
        };

        let mut converged = false;
        for _iter in 0..max_iters {
            let before = self.net_values.clone();

            // Accumulate strong drivers per net; start at all-Z.
            let mut drivers: Vec<LogicVec> = self
                .netlist
                .nets
                .iter()
                .map(|n| LogicVec::high_z(n.width))
                .collect();
            let mut has_strong_driver: Vec<bool> = vec![false; self.netlist.nets.len()];
            let mut wired_contention: Vec<bool> = vec![false; self.netlist.nets.len()];

            // 1. Apply external inputs
            for (&nid, val) in &self.external_inputs {
                drive_net(&mut drivers, &mut has_strong_driver, &mut wired_contention, nid, val);
            }

            // 2. Apply sequential cell current outputs (Dff Q, Sram rd_data, Bl16Core, BitPioCore)
            for &cid in &self.seq_cells {
                let cell = &self.netlist.cells[cid.0 as usize];
                match &cell.kind {
                    CellKind::Dff {
                        async_reset,
                        reset_value,
                    } => {
                        let mut q = self
                            .dff_state
                            .get(&cid)
                            .cloned()
                            .unwrap_or_else(|| reset_value.resize_zero(cell.width));
                        if *async_reset && is_reset_asserted(cell, &self.net_values) {
                            q = reset_value.resize_zero(cell.width);
                            self.dff_state.insert(cid, q.clone());
                        }
                        if let Some(&q_net) =
                            cell.outputs.get("q").or_else(|| cell.outputs.values().next())
                        {
                            drive_net(&mut drivers, &mut has_strong_driver, &mut wired_contention, q_net, &q);
                        }
                        if let Some(&qn_net) = cell.outputs.get("q_n").or_else(|| cell.outputs.get("qn")) {
                            let qn = q.bit_not();
                            drive_net(&mut drivers, &mut has_strong_driver, &mut wired_contention, qn_net, &qn);
                        }
                    }
                    CellKind::Sram { depth, width } => {
                        let addr = read_pin_val(cell, &["addr", "raddr", "a"], &self.net_values)
                            .and_then(|v| v.to_u64())
                            .map(|v| v as usize)
                            .unwrap_or(0);
                        let word = self
                            .sram_state
                            .get(&cid)
                            .and_then(|mem| mem.get(addr % (*depth).max(1)))
                            .cloned()
                            .unwrap_or_else(|| LogicVec::unknown(*width));
                        if let Some(&dout) = cell
                            .outputs
                            .get("dout")
                            .or_else(|| cell.outputs.get("q"))
                            .or_else(|| cell.outputs.get("rdata"))
                            .or_else(|| cell.outputs.values().next())
                        {
                            drive_net(&mut drivers, &mut has_strong_driver, &mut wired_contention, dout, &word);
                        }
                    }
                    CellKind::Bl16Core { .. } => {
                        if let Some(cpu) = self.cpu_cores.get(&cid) {
                            if let Some(&pc_net) = cell.outputs.get("pc") {
                                drive_net(
                                    &mut drivers,
                                    &mut has_strong_driver,
                                    &mut wired_contention,
                                    pc_net,
                                    &LogicVec::from_u64(cpu.pc as u64, 16),
                                );
                            }
                            if let Some(&halt_net) = cell.outputs.get("halted") {
                                drive_net(
                                    &mut drivers,
                                    &mut has_strong_driver,
                                    &mut wired_contention,
                                    halt_net,
                                    &LogicVec::from_bit(LogicBit::from_bool(cpu.halted)),
                                );
                            }
                            if let Some(&r1_net) = cell.outputs.get("r1") {
                                drive_net(
                                    &mut drivers,
                                    &mut has_strong_driver,
                                    &mut wired_contention,
                                    r1_net,
                                    &LogicVec::from_u64(cpu.reg(1) as u64, 16),
                                );
                            }
                        }
                    }
                    CellKind::BitPioCore { .. } => {
                        if let Some(pio) = self.pio_cores.get(&cid) {
                            if let Some(&uo) = cell.outputs.get("uo_out") {
                                drive_net(
                                    &mut drivers,
                                    &mut has_strong_driver,
                                    &mut wired_contention,
                                    uo,
                                    &LogicVec::from_u64(pio.bus.uo_out as u64, 8),
                                );
                            }
                            if let Some(&uio_o) = cell.outputs.get("uio_out") {
                                drive_net(
                                    &mut drivers,
                                    &mut has_strong_driver,
                                    &mut wired_contention,
                                    uio_o,
                                    &LogicVec::from_u64(pio.bus.uio_out as u64, 8),
                                );
                            }
                            if let Some(&uio_oe) = cell.outputs.get("uio_oe") {
                                drive_net(
                                    &mut drivers,
                                    &mut has_strong_driver,
                                    &mut wired_contention,
                                    uio_oe,
                                    &LogicVec::from_u64(pio.bus.uio_oe as u64, 8),
                                );
                            }
                        }
                    }
                    CellKind::CustomInst { .. } => {
                        // Handled in combinational pass below
                    }
                    _ => {}
                }
            }

            // Publish current sequential + external net values so combinational cells see them immediately
            let mut working_nets = resolve_final_nets(&self.netlist, &drivers, &has_strong_driver);

            // 3. Evaluate combinational cells in levelized order
            for &cid in &self.comb_order {
                let cell = &self.netlist.cells[cid.0 as usize];
                match &cell.kind {
                    CellKind::PullUp | CellKind::PullDown => {
                        // Weak pulls are resolved via net.pullup / net.pulldown flags
                    }
                    CellKind::Dlatch => {
                        let en = read_pin_val(cell, &["en", "e", "g", "clk"], &working_nets)
                            .map(|v| v.get(0))
                            .unwrap_or(LogicBit::Zero);
                        let d = read_pin_val(cell, &["d", "in", "a"], &working_nets)
                            .unwrap_or_else(|| LogicVec::unknown(cell.width))
                            .resize_zero(cell.width);
                        let q = match en {
                            LogicBit::One => {
                                self.latch_state.insert(cid, d.clone());
                                d
                            }
                            LogicBit::Zero => self
                                .latch_state
                                .get(&cid)
                                .cloned()
                                .unwrap_or_else(|| LogicVec::zeros(cell.width)),
                            LogicBit::X | LogicBit::Z => {
                                let u = LogicVec::unknown(cell.width);
                                self.latch_state.insert(cid, u.clone());
                                u
                            }
                        };
                        if let Some(&q_net) =
                            cell.outputs.get("q").or_else(|| cell.outputs.values().next())
                        {
                            drive_net(&mut drivers, &mut has_strong_driver, &mut wired_contention, q_net, &q);
                            working_nets[q_net.0 as usize] =
                                resolve_one_net(&self.netlist.nets[q_net.0 as usize], &drivers[q_net.0 as usize]);
                        }
                    }
                    CellKind::CustomInst { .. } => {
                        if let Some(sub) = self.custom_subs.get_mut(&cid) {
                            for (pin_name, &in_net) in &cell.inputs {
                                sub.set_input(pin_name, working_nets[in_net.0 as usize].clone());
                            }
                            sub.eval_comb();
                            for (pin_name, &out_net) in &cell.outputs {
                                if let Some(val) = sub.get_output(pin_name).cloned() {
                                    drive_net(&mut drivers, &mut has_strong_driver, &mut wired_contention, out_net, &val);
                                    working_nets[out_net.0 as usize] = resolve_one_net(
                                        &self.netlist.nets[out_net.0 as usize],
                                        &drivers[out_net.0 as usize],
                                    );
                                }
                            }
                        }
                    }
                    _ => {
                        let out_vals = eval_combinational_cell(cell, &working_nets);
                        for (out_net, val) in out_vals {
                            drive_net(&mut drivers, &mut has_strong_driver, &mut wired_contention, out_net, &val);
                            working_nets[out_net.0 as usize] = resolve_one_net(
                                &self.netlist.nets[out_net.0 as usize],
                                &drivers[out_net.0 as usize],
                            );
                        }
                    }
                }
            }

            // Final resolution (incorporating weak pull-up/pull-down and contention checks)
            self.net_values = resolve_final_nets(&self.netlist, &drivers, &has_strong_driver);

            // Record genuine multi-driver contention (`0` vs `1` conflict on the same wire)
            for (idx, net) in self.netlist.nets.iter().enumerate() {
                if wired_contention[idx] {
                    let already = self
                        .contentions
                        .last()
                        .map(|c| c.cycle == self.cycle && c.net_id == net.id)
                        .unwrap_or(false);
                    if !already {
                        self.contentions.push(ContentionEvent {
                            cycle: self.cycle,
                            net_id: net.id,
                            net_name: net.name.clone(),
                            resolved_value: self.net_values[idx].clone(),
                        });
                    }
                }
            }

            if self.net_values == before {
                converged = true;
                break;
            }
        }

        if !converged && self.has_comb_loop {
            self.diagnostics.push(Diagnostic::warning(
                SourceKind::Simulation,
                "SIM-W002",
                format!(
                    "Combinational loop did not settle within {} iterations at cycle {}",
                    max_iters, self.cycle
                ),
            ));
        }
        converged
    }

    /// Advance the simulation by one full clock cycle:
    /// 1. Settle combinational logic with current inputs
    /// 2. Sample sequential next-state (on rising clock edge, or unconditional tick if clock is implicit)
    /// 3. Commit sequential state & re-settle combinational outputs
    /// 4. Record compressed [`WaveformTrace`] and O(1) time-travel [`SimSnapshot`].
    pub fn tick(&mut self) {
        // 1. Evaluate combinational paths before clock edge
        self.eval_comb();

        // 2. Capture next sequential states simultaneously (non-blocking `<=` semantics!)
        let mut next_dff: Vec<(CellId, LogicVec)> = Vec::new();
        let mut sram_writes: Vec<(CellId, usize, LogicVec)> = Vec::new();
        let mut ticked_customs: Vec<CellId> = Vec::new();
        let mut ticked_cpus: Vec<CellId> = Vec::new();
        let mut ticked_pios: Vec<(CellId, u8, u8, u8)> = Vec::new();

        for &cid in &self.seq_cells {
            let cell = &self.netlist.cells[cid.0 as usize];
            let has_clk_pin = cell.inputs.contains_key("clk") || cell.inputs.contains_key("clock");
            let rising_edge = if has_clk_pin {
                let clk_net = cell
                    .inputs
                    .get("clk")
                    .or_else(|| cell.inputs.get("clock"))
                    .copied()
                    .unwrap();
                let prev = self.prev_net_values[clk_net.0 as usize].get(0);
                let cur = self.net_values[clk_net.0 as usize].get(0);
                // If user explicitly drives clk low->high, latch on rising edge.
                // If user doesn't manually drive clk (remains Z or un-toggled), allow implicit tick!
                let clk_driven = self.external_inputs.contains_key(&clk_net)
                    || self.net_has_cell_driver(clk_net);
                if clk_driven {
                    prev == LogicBit::Zero && cur == LogicBit::One
                } else {
                    true
                }
            } else {
                true
            };

            match &cell.kind {
                CellKind::Dff {
                    async_reset,
                    reset_value,
                } => {
                    if *async_reset && is_reset_asserted(cell, &self.net_values) {
                        next_dff.push((cid, reset_value.resize_zero(cell.width)));
                    } else if rising_edge {
                        if is_reset_asserted(cell, &self.net_values) {
                            next_dff.push((cid, reset_value.resize_zero(cell.width)));
                        } else {
                            let en = read_pin_val(cell, &["en", "ce"], &self.net_values)
                                .map(|v| v.get(0))
                                .unwrap_or(LogicBit::One);
                            if en == LogicBit::One {
                                let d = read_pin_val(cell, &["d", "in", "a"], &self.net_values)
                                    .unwrap_or_else(|| LogicVec::unknown(cell.width))
                                    .resize_zero(cell.width);
                                next_dff.push((cid, d));
                            }
                        }
                    }
                }
                CellKind::Sram { depth, width } => {
                    if rising_edge {
                        let we = read_pin_val(cell, &["we", "wen", "wr_en"], &self.net_values)
                            .map(|v| v.get(0))
                            .unwrap_or(LogicBit::Zero);
                        if we == LogicBit::One
                            && let Some(addr) =
                                read_pin_val(cell, &["addr", "waddr", "a"], &self.net_values)
                                    .and_then(|v| v.to_u64())
                        {
                            let din =
                                read_pin_val(cell, &["din", "d", "wdata"], &self.net_values)
                                    .unwrap_or_else(|| LogicVec::unknown(*width))
                                    .resize_zero(*width);
                            sram_writes.push((cid, (addr as usize) % (*depth).max(1), din));
                        }
                    }
                }
                CellKind::CustomInst { .. } => {
                    ticked_customs.push(cid);
                }
                CellKind::Bl16Core { .. } => {
                    if rising_edge {
                        ticked_cpus.push(cid);
                    }
                }
                CellKind::BitPioCore { .. } if rising_edge => {
                    let ui_in = read_pin_val(cell, &["ui_in"], &self.net_values)
                        .and_then(|v| v.to_u64())
                        .unwrap_or(0) as u8;
                    let uio_in = read_pin_val(cell, &["uio_in"], &self.net_values)
                        .and_then(|v| v.to_u64())
                        .unwrap_or(0) as u8;
                    let rst = u8::from(is_reset_asserted(cell, &self.net_values));
                    ticked_pios.push((cid, ui_in, uio_in, rst));
                }
                _ => {}
            }
        }

        // 3. Commit all sequential state updates
        for (cid, val) in next_dff {
            self.dff_state.insert(cid, val);
        }
        for (cid, addr, val) in sram_writes {
            if let Some(mem) = self.sram_state.get_mut(&cid)
                && addr < mem.len()
            {
                mem[addr] = val;
            }
        }
        for cid in ticked_customs {
            let cell_inputs: Vec<(String, LogicVec)> = self.netlist.cells[cid.0 as usize]
                .inputs
                .iter()
                .map(|(k, &nid)| (k.clone(), self.net_values[nid.0 as usize].clone()))
                .collect();
            if let Some(sub) = self.custom_subs.get_mut(&cid) {
                for (k, v) in cell_inputs {
                    sub.set_input(&k, v);
                }
                sub.tick();
            }
        }
        for cid in ticked_cpus {
            let rst = is_reset_asserted(&self.netlist.cells[cid.0 as usize], &self.net_values);
            if let Some(cpu) = self.cpu_cores.get_mut(&cid) {
                if rst {
                    cpu.reset();
                } else {
                    cpu.step();
                }
            }
        }
        for (cid, ui_in, uio_in, rst) in ticked_pios {
            if let Some(pio) = self.pio_cores.get_mut(&cid) {
                if rst != 0 {
                    for sm in &mut pio.sms {
                        sm.reset();
                    }
                    pio.irq_flags = 0;
                } else {
                    pio.set_ui_in(ui_in);
                    pio.bus.ext_uio_out = uio_in;
                    pio.tick();
                }
            }
        }

        // Snapshot previous net values before post-edge combinational settle
        self.prev_net_values = self.net_values.clone();

        // 4. Re-evaluate combinational outputs reflecting updated sequential state
        self.eval_comb();

        // 5. Record waveform trace
        self.record_trace_cycle(self.cycle);

        // 6. Save O(1) time-travel snapshot
        if self.config.enable_snapshots {
            let snap = self.capture_snapshot();
            self.snapshots.push(snap);
        }

        self.cycle += 1;
    }

    /// Convenience backward-compatible step method (matches `bitlevel-ui` scaffold).
    /// Applies `inputs` and executes one full simulation cycle.
    pub fn step(&mut self, inputs: &BTreeMap<String, LogicVec>) {
        self.set_inputs(inputs);
        self.tick();
    }

    /// O(1) time-travel: restore exact simulation state at previously recorded cycle `target_cycle`.
    /// Returns `true` if the snapshot exists and was restored.
    pub fn seek_cycle(&mut self, target_cycle: u64) -> bool {
        let Some(snap) = self.snapshots.get(target_cycle as usize).cloned() else {
            return false;
        };
        self.restore_snapshot(&snap);
        true
    }

    /// Number of recorded time-travel snapshots currently stored.
    pub fn snapshot_count(&self) -> usize {
        self.snapshots.len()
    }

    fn capture_snapshot(&self) -> SimSnapshot {
        let custom_sub_snapshots = self
            .custom_subs
            .iter()
            .map(|(&cid, sub)| (cid, Box::new(sub.capture_snapshot())))
            .collect();
        let cpu_snapshots = self
            .cpu_cores
            .iter()
            .map(|(&cid, cpu)| (cid, cpu.snapshot()))
            .collect();
        let pio_snapshots = self
            .pio_cores
            .iter()
            .map(|(&cid, pio)| (cid, pio.snapshot()))
            .collect();
        SimSnapshot {
            cycle: self.cycle,
            net_values: self.net_values.clone(),
            prev_net_values: self.prev_net_values.clone(),
            dff_state: self.dff_state.clone(),
            latch_state: self.latch_state.clone(),
            sram_state: self.sram_state.clone(),
            custom_sub_snapshots,
            cpu_snapshots,
            pio_snapshots,
            external_inputs: self.external_inputs.clone(),
        }
    }

    fn restore_snapshot(&mut self, snap: &SimSnapshot) {
        self.cycle = snap.cycle;
        self.net_values = snap.net_values.clone();
        self.prev_net_values = snap.prev_net_values.clone();
        self.dff_state = snap.dff_state.clone();
        self.latch_state = snap.latch_state.clone();
        self.sram_state = snap.sram_state.clone();
        self.external_inputs = snap.external_inputs.clone();
        for (cid, sub_snap) in &snap.custom_sub_snapshots {
            if let Some(sub) = self.custom_subs.get_mut(cid) {
                sub.restore_snapshot(sub_snap);
            }
        }
        for (cid, cpu_snap) in &snap.cpu_snapshots {
            if let Some(cpu) = self.cpu_cores.get_mut(cid) {
                cpu.restore(cpu_snap);
            }
        }
        for (cid, pio_snap) in &snap.pio_snapshots {
            if let Some(pio) = self.pio_cores.get_mut(cid) {
                pio.restore(pio_snap);
            }
        }
    }

    fn record_trace_cycle(&mut self, cycle: u64) {
        if self.config.record_internal_nets {
            for (i, net) in self.netlist.nets.iter().enumerate() {
                self.trace
                    .record(&net.name, cycle, self.net_values[i].clone());
            }
        } else {
            let port_entries: Vec<(String, NetId)> = self
                .netlist
                .ports
                .iter()
                .filter_map(|p| {
                    self.netlist
                        .port_nets
                        .get(&p.name)
                        .map(|&nid| (p.name.clone(), nid))
                })
                .collect();
            for (name, nid) in port_entries {
                if let Some(val) = self.net_values.get(nid.0 as usize) {
                    self.trace.record(&name, cycle, val.clone());
                }
            }
            for (label, &nid) in &self.probes {
                if let Some(val) = self.net_values.get(nid.0 as usize) {
                    self.trace.record(label, cycle, val.clone());
                }
            }
        }
    }

    fn net_has_cell_driver(&self, net_id: NetId) -> bool {
        self.netlist.cells.iter().any(|c| {
            !matches!(c.kind, CellKind::PullUp | CellKind::PullDown)
                && c.outputs.values().any(|&n| n == net_id)
        })
    }
}

fn drive_net(
    drivers: &mut [LogicVec],
    has_strong: &mut [bool],
    wired_contention: &mut [bool],
    net_id: NetId,
    val: &LogicVec,
) {
    let idx = net_id.0 as usize;
    if idx < drivers.len() {
        let w = drivers[idx].width();
        let sized = val.resize_zero(w);
        for bit_i in 0..w {
            let a = drivers[idx].get(bit_i);
            let b = sized.get(bit_i);
            if matches!(
                (a, b),
                (LogicBit::Zero, LogicBit::One) | (LogicBit::One, LogicBit::Zero)
            ) {
                wired_contention[idx] = true;
            }
        }
        drivers[idx] = drivers[idx].resolve_wired(&sized);
        has_strong[idx] = true;
    }
}

fn resolve_one_net(net: &bitlevel_core::Net, strong: &LogicVec) -> LogicVec {
    let mut bits = Vec::with_capacity(net.width);
    for i in 0..net.width {
        let b = strong.get(i);
        let final_bit = if b == LogicBit::Z {
            match (net.pullup, net.pulldown) {
                (true, false) => LogicBit::One,
                (false, true) => LogicBit::Zero,
                (true, true) => LogicBit::X,
                (false, false) => LogicBit::Z,
            }
        } else {
            b
        };
        bits.push(final_bit);
    }
    LogicVec::from_bits_lsb(bits)
}

fn resolve_final_nets(
    netlist: &Netlist,
    drivers: &[LogicVec],
    _has_strong: &[bool],
) -> Vec<LogicVec> {
    netlist
        .nets
        .iter()
        .enumerate()
        .map(|(i, net)| resolve_one_net(net, &drivers[i]))
        .collect()
}

fn read_pin_val(
    cell: &bitlevel_core::Cell,
    aliases: &[&str],
    nets: &[LogicVec],
) -> Option<LogicVec> {
    for alias in aliases {
        if let Some(&nid) = cell.inputs.get(*alias) {
            return nets.get(nid.0 as usize).cloned();
        }
    }
    None
}

fn is_reset_asserted(cell: &bitlevel_core::Cell, nets: &[LogicVec]) -> bool {
    if let Some(&rst_net) = cell.inputs.get("rst").or_else(|| cell.inputs.get("reset"))
        && nets
            .get(rst_net.0 as usize)
            .map(|v| v.get(0) == LogicBit::One)
            .unwrap_or(false)
    {
        return true;
    }
    if let Some(&rst_n_net) = cell
        .inputs
        .get("rst_n")
        .or_else(|| cell.inputs.get("reset_n"))
        && nets
            .get(rst_n_net.0 as usize)
            .map(|v| v.get(0) == LogicBit::Zero)
            .unwrap_or(false)
    {
        return true;
    }
    false
}

/// Evaluate any pure combinational primitive cell and return `(output_net_id, value)` pairs.
fn eval_combinational_cell(
    cell: &bitlevel_core::Cell,
    nets: &[LogicVec],
) -> Vec<(NetId, LogicVec)> {
    let w = cell.width.max(1);
    let get_a = || {
        read_pin_val(cell, &["a", "in", "in0", "d0", "x"], nets)
            .or_else(|| cell.inputs.values().next().and_then(|n| nets.get(n.0 as usize)).cloned())
            .unwrap_or_else(|| LogicVec::unknown(w))
    };
    let get_b = || {
        read_pin_val(cell, &["b", "in1", "d1", "y"], nets)
            .or_else(|| cell.inputs.values().nth(1).and_then(|n| nets.get(n.0 as usize)).cloned())
            .unwrap_or_else(|| LogicVec::unknown(w))
    };
    let single_out = |val: LogicVec| -> Vec<(NetId, LogicVec)> {
        if let Some(&nid) = cell
            .outputs
            .get("y")
            .or_else(|| cell.outputs.get("out"))
            .or_else(|| cell.outputs.get("q"))
            .or_else(|| cell.outputs.values().next())
        {
            vec![(nid, val)]
        } else {
            Vec::new()
        }
    };

    match &cell.kind {
        CellKind::Const(v) => single_out(v.resize_zero(w)),
        CellKind::Not => single_out(get_a().resize_zero(w).bit_not()),
        CellKind::Buf => single_out(get_a().resize_zero(w)),
        CellKind::And => single_out(get_a().resize_zero(w).bit_and(&get_b().resize_zero(w))),
        CellKind::Or => single_out(get_a().resize_zero(w).bit_or(&get_b().resize_zero(w))),
        CellKind::Xor => single_out(get_a().resize_zero(w).bit_xor(&get_b().resize_zero(w))),
        CellKind::Nand => single_out(
            get_a()
                .resize_zero(w)
                .bit_and(&get_b().resize_zero(w))
                .bit_not(),
        ),
        CellKind::Nor => single_out(
            get_a()
                .resize_zero(w)
                .bit_or(&get_b().resize_zero(w))
                .bit_not(),
        ),
        CellKind::Xnor => single_out(
            get_a()
                .resize_zero(w)
                .bit_xor(&get_b().resize_zero(w))
                .bit_not(),
        ),
        CellKind::TriBuf => {
            let a = get_a().resize_zero(w);
            let en = read_pin_val(cell, &["en", "oe", "e"], nets)
                .map(|v| v.get(0))
                .unwrap_or(LogicBit::X);
            let out = match en {
                LogicBit::One => a,
                LogicBit::Zero => LogicVec::high_z(w),
                LogicBit::X | LogicBit::Z => LogicVec::unknown(w),
            };
            single_out(out)
        }
        CellKind::Mux { select_bits } => {
            let sel_vec = read_pin_val(cell, &["sel", "s"], nets)
                .unwrap_or_else(|| LogicVec::unknown((*select_bits).max(1)));
            let val = if let Some(sel_idx) = sel_vec.to_u64() {
                let idx = sel_idx as usize;
                let key_d = format!("d{idx}");
                let key_in = format!("in{idx}");
                if let Some(v) = read_pin_val(cell, &[&key_d, &key_in], nets) {
                    v.resize_zero(w)
                } else if idx == 0 {
                    get_a().resize_zero(w)
                } else if idx == 1 {
                    get_b().resize_zero(w)
                } else {
                    LogicVec::unknown(w)
                }
            } else {
                // Unknown select: if 2-way mux and both inputs are equal bit-for-bit, preserve known bits
                if *select_bits <= 1 {
                    let a = get_a().resize_zero(w);
                    let b = get_b().resize_zero(w);
                    let bits = (0..w)
                        .map(|i| {
                            if a.get(i) == b.get(i) && a.get(i).is_known() {
                                a.get(i)
                            } else {
                                LogicBit::X
                            }
                        })
                        .collect();
                    LogicVec::from_bits_lsb(bits)
                } else {
                    LogicVec::unknown(w)
                }
            };
            single_out(val)
        }
        CellKind::Add => {
            let a = get_a().resize_zero(w);
            let b = get_b().resize_zero(w);
            let cin = read_pin_val(cell, &["cin", "ci", "c_in"], nets)
                .map(|v| v.get(0))
                .unwrap_or(LogicBit::Zero);
            let (sum, cout) = a.wrapping_add_with_carry(&b, cin);
            let mut out = Vec::new();
            if let Some(&sum_net) = cell
                .outputs
                .get("sum")
                .or_else(|| cell.outputs.get("y"))
                .or_else(|| cell.outputs.get("out"))
                .or_else(|| cell.outputs.values().next())
            {
                out.push((sum_net, sum));
            }
            if let Some(&co_net) = cell
                .outputs
                .get("cout")
                .or_else(|| cell.outputs.get("co"))
                .or_else(|| cell.outputs.get("c_out"))
            {
                out.push((co_net, LogicVec::from_bit(cout)));
            }
            out
        }
        CellKind::Sub => single_out(get_a().resize_zero(w).wrapping_sub(&get_b().resize_zero(w))),
        CellKind::Mul => {
            let a = get_a().resize_zero(w);
            let b = get_b().resize_zero(w);
            let res = match (a.to_u128(), b.to_u128()) {
                (Some(av), Some(bv)) => LogicVec::from_u128(av.wrapping_mul(bv), w),
                _ => LogicVec::unknown(w),
            };
            single_out(res)
        }
        CellKind::Div | CellKind::DivU | CellKind::Rem | CellKind::RemU => {
            let a = get_a().resize_zero(w);
            let b = get_b().resize_zero(w);
            let signed = matches!(cell.kind, CellKind::Div | CellKind::Rem);
            let is_div = matches!(cell.kind, CellKind::Div | CellKind::DivU);
            let res = if w == 0 || w > 64 {
                LogicVec::unknown(w)
            } else {
                match (a.to_u64(), b.to_u64()) {
                    (Some(av), Some(bv)) => {
                        let mask = if w == 64 { u64::MAX } else { (1u64 << w) - 1 };
                        let r = if signed {
                            let sx = |v: u64| ((v << (64 - w)) as i64) >> (64 - w);
                            let (x, y) = (sx(av) as i128, sx(bv) as i128);
                            // i128 makes MIN / -1 exact; the mask below wraps it back to MIN.
                            let v = match (y, is_div) {
                                (0, true) => -1,
                                (0, false) => x,
                                (_, true) => x / y,
                                (_, false) => x % y,
                            };
                            v as u64 & mask
                        } else {
                            match (bv, is_div) {
                                (0, true) => mask,
                                (0, false) => av,
                                (_, true) => av / bv,
                                (_, false) => av % bv,
                            }
                        };
                        LogicVec::from_u64(r, w)
                    }
                    _ => LogicVec::unknown(w),
                }
            };
            single_out(res)
        }
        CellKind::Shl => {
            let a = get_a().resize_zero(w);
            let b = get_b();
            let res = match b.to_u64() {
                Some(sh) => a.shl(sh as usize),
                None => LogicVec::unknown(w),
            };
            single_out(res)
        }
        CellKind::Shr => {
            let a = get_a().resize_zero(w);
            let b = get_b();
            let res = match b.to_u64() {
                Some(sh) => a.shr_logical(sh as usize),
                None => LogicVec::unknown(w),
            };
            single_out(res)
        }
        CellKind::Sar => {
            let a = get_a().resize_zero(w);
            let b = get_b();
            let res = match b.to_u64() {
                Some(sh) => a.shr_arith(sh as usize),
                None => LogicVec::unknown(w),
            };
            single_out(res)
        }
        CellKind::Eq => {
            let a = get_a();
            let b = get_b();
            let bit = if !a.is_fully_known() || !b.is_fully_known() {
                LogicBit::X
            } else {
                LogicBit::from_bool(a.resize_zero(w) == b.resize_zero(w))
            };
            single_out(LogicVec::from_bit(bit))
        }
        CellKind::Lt => {
            let a = get_a().resize_zero(w);
            let b = get_b().resize_zero(w);
            let bit = match (a.to_i64(), b.to_i64()) {
                (Some(av), Some(bv)) => LogicBit::from_bool(av < bv),
                _ => LogicBit::X,
            };
            single_out(LogicVec::from_bit(bit))
        }
        CellKind::Ltu => {
            let a = get_a().resize_zero(w);
            let b = get_b().resize_zero(w);
            let bit = match (a.to_u128(), b.to_u128()) {
                (Some(av), Some(bv)) => LogicBit::from_bool(av < bv),
                _ => LogicBit::X,
            };
            single_out(LogicVec::from_bit(bit))
        }
        CellKind::Split { ranges } => {
            let src = get_a();
            let mut out = Vec::new();
            for (i, &(msb, lsb)) in ranges.iter().enumerate() {
                let slice_val = src.slice(msb, lsb);
                let key = format!("out{i}");
                if let Some(&nid) = cell
                    .outputs
                    .get(&key)
                    .or_else(|| cell.outputs.get(&format!("y{i}")))
                    .or_else(|| cell.outputs.values().nth(i))
                {
                    out.push((nid, slice_val));
                }
            }
            out
        }
        CellKind::Concat => {
            // Collect inputs sorted by key (e.g., `in0` = MSB part, `in1` = next, ...; or `hi`, `lo`)
            let parts: Vec<LogicVec> = if cell.inputs.contains_key("hi") && cell.inputs.contains_key("lo") {
                vec![
                    nets[cell.inputs["hi"].0 as usize].clone(),
                    nets[cell.inputs["lo"].0 as usize].clone(),
                ]
            } else {
                cell.inputs
                    .values()
                    .filter_map(|&nid| nets.get(nid.0 as usize).cloned())
                    .collect()
            };
            let refs: Vec<&LogicVec> = parts.iter().collect();
            single_out(LogicVec::concat(&refs))
        }
        CellKind::Rom { width, data } => {
            let addr = read_pin_val(cell, &["addr", "a"], nets).and_then(|v| v.to_u64());
            let word = match addr {
                Some(a) => {
                    let val = data.get(a as usize).copied().unwrap_or(0);
                    LogicVec::from_u64(val, *width)
                }
                None => LogicVec::unknown(*width),
            };
            single_out(word)
        }
        _ => Vec::new(),
    }
}

/// Topologically sort combinational cells via Kahn's algorithm, detecting combinational loops.
fn levelize_comb_cells(netlist: &Netlist, comb_cells: &[CellId]) -> (Vec<CellId>, bool) {
    let comb_set: BTreeSet<CellId> = comb_cells.iter().copied().collect();
    let mut drivers_by_net: BTreeMap<NetId, Vec<CellId>> = BTreeMap::new();
    for &cid in comb_cells {
        for &nid in netlist.cells[cid.0 as usize].outputs.values() {
            drivers_by_net.entry(nid).or_default().push(cid);
        }
    }

    let mut in_deg: BTreeMap<CellId, usize> = comb_cells.iter().map(|&c| (c, 0)).collect();
    let mut adj: BTreeMap<CellId, Vec<CellId>> = BTreeMap::new();
    let mut has_self_loop = false;

    for &cid in comb_cells {
        let cell = &netlist.cells[cid.0 as usize];
        let mut preds: BTreeSet<CellId> = BTreeSet::new();
        for &in_net in cell.inputs.values() {
            if let Some(drvs) = drivers_by_net.get(&in_net) {
                for &d in drvs {
                    if d == cid {
                        has_self_loop = true;
                    } else if comb_set.contains(&d) {
                        preds.insert(d);
                    }
                }
            }
        }
        *in_deg.get_mut(&cid).unwrap() = preds.len();
        for p in preds {
            adj.entry(p).or_default().push(cid);
        }
    }

    let mut q: VecDeque<CellId> = in_deg
        .iter()
        .filter_map(|(&c, &d)| if d == 0 { Some(c) } else { None })
        .collect();
    let mut order = Vec::with_capacity(comb_cells.len());

    while let Some(cid) = q.pop_front() {
        order.push(cid);
        if let Some(nexts) = adj.get(&cid) {
            for &n in nexts {
                if let Some(deg) = in_deg.get_mut(&n) {
                    *deg = deg.saturating_sub(1);
                    if *deg == 0 {
                        q.push_back(n);
                    }
                }
            }
        }
    }

    let has_loop = has_self_loop || order.len() < comb_cells.len();
    if order.len() < comb_cells.len() {
        let in_order: BTreeSet<CellId> = order.iter().copied().collect();
        for &cid in comb_cells {
            if !in_order.contains(&cid) {
                order.push(cid);
            }
        }
    }

    (order, has_loop)
}

#[cfg(test)]
mod div_tests {
    use super::*;
    use std::collections::BTreeMap;

    fn run_w(kind: CellKind, w: usize, a: LogicVec, b: LogicVec) -> LogicVec {
        let mut nl = bitlevel_core::Netlist::new("t");
        let (na, nb, ny) = (nl.add_net("a", w), nl.add_net("b", w), nl.add_net("y", w));
        let ins = BTreeMap::from([("a".to_string(), na), ("b".to_string(), nb)]);
        let outs = BTreeMap::from([("y".to_string(), ny)]);
        nl.add_cell("c", kind, w, ins, outs);
        let nets = vec![a, b, LogicVec::unknown(w.max(1))];
        eval_combinational_cell(&nl.cells[0], &nets).remove(0).1
    }

    fn run(kind: CellKind, a: LogicVec, b: LogicVec) -> LogicVec {
        run_w(kind, 32, a, b)
    }

    #[test]
    fn div_rem_cells_follow_riscv_semantics() {
        let u = |v: u64| LogicVec::from_u64(v, 32);
        let s = |v: i64| LogicVec::from_i64(v, 32);
        assert_eq!(run(CellKind::DivU, u(7), u(2)).to_u64(), Some(3));
        assert_eq!(run(CellKind::DivU, u(5), u(0)).to_u64(), Some(0xFFFF_FFFF));
        assert_eq!(run(CellKind::Div, s(-7), s(2)).to_i64(), Some(-3));
        assert_eq!(run(CellKind::Div, s(-7), s(0)).to_i64(), Some(-1));
        assert_eq!(run(CellKind::Div, s(5), s(0)).to_i64(), Some(-1));
        assert_eq!(run(CellKind::Div, s(i32::MIN as i64), s(-1)).to_i64(), Some(i32::MIN as i64));
        assert_eq!(run(CellKind::Rem, s(-7), s(2)).to_i64(), Some(-1));
        assert_eq!(run(CellKind::Rem, s(-7), s(0)).to_i64(), Some(-7));
        assert_eq!(run(CellKind::RemU, u(5), u(0)).to_u64(), Some(5));
        assert_eq!(run(CellKind::Rem, s(i32::MIN as i64), s(-1)).to_i64(), Some(0));
        assert!(run(CellKind::DivU, LogicVec::unknown(32), u(2)).has_unknown());
        assert!(run(CellKind::DivU, u(7), LogicVec::unknown(32)).has_unknown());
        assert!(run(CellKind::Div, s(-7), LogicVec::unknown(32)).has_unknown());
        assert!(run(CellKind::Rem, s(-7), LogicVec::unknown(32)).has_unknown());
    }

    #[test]
    fn div_rem_cells_handle_8bit_16bit_and_zero_width() {
        for w in [8usize, 16] {
            let u = |v: u64| LogicVec::from_u64(v, w);
            let s = |v: i64| LogicVec::from_i64(v, w);
            let mask = (1u64 << w) - 1;
            let min = -(1i64 << (w - 1));
            assert_eq!(run_w(CellKind::DivU, w, u(200), u(7)).to_u64(), Some(200 / 7));
            assert_eq!(run_w(CellKind::DivU, w, u(5), u(0)).to_u64(), Some(mask));
            assert_eq!(run_w(CellKind::RemU, w, u(200), u(0)).to_u64(), Some(200));
            assert_eq!(run_w(CellKind::Div, w, s(-20), s(6)).to_i64(), Some(-3));
            assert_eq!(run_w(CellKind::Div, w, s(-7), s(0)).to_i64(), Some(-1));
            assert_eq!(run_w(CellKind::Rem, w, s(-7), s(0)).to_i64(), Some(-7));
            assert_eq!(run_w(CellKind::Div, w, s(min), s(-1)).to_i64(), Some(min));
            assert_eq!(run_w(CellKind::Rem, w, s(min), s(-1)).to_i64(), Some(0));
        }
        // Width 0 cell clamps cleanly to 1 bit without shift-overflow panic.
        let r0 = run_w(CellKind::Div, 0, LogicVec::zeros(1), LogicVec::zeros(1));
        assert_eq!(r0.to_i64(), Some(-1));
    }
}
