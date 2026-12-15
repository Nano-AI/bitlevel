//! Static Timing Analysis (STA) and Clock Domain Crossing (CDC) analyzer.
//!
//! Computes critical-path logic depth and picosecond delay estimates (IHP 130nm / Sky130-inspired),
//! detects setup/hold violations against a target clock period, and identifies naive asynchronous
//! clock-domain crossings versus proper 2-FF synchronizer chains.

use bitlevel_core::{Cell, CellId, CellKind, Diagnostic, NetId, Netlist, PortDir, SourceKind};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Configuration parameters for static timing analysis (in picoseconds).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimingConfig {
    /// Target clock period in picoseconds (default: 20_000 ps = 50 MHz).
    pub clock_period_ps: u32,
    /// Flip-flop clock-to-Q propagation delay in ps.
    pub dff_clk_to_q_ps: u32,
    /// Flip-flop setup time requirement in ps.
    pub dff_setup_ps: u32,
    /// Flip-flop hold time requirement in ps.
    pub dff_hold_ps: u32,
    /// Estimated fanout load penalty per sink in ps.
    pub fanout_load_ps: u32,
}

impl Default for TimingConfig {
    fn default() -> Self {
        Self {
            clock_period_ps: 20_000, // 50 MHz (Tiny Tapeout nominal)
            dff_clk_to_q_ps: 180,
            dff_setup_ps: 90,
            dff_hold_ps: 35,
            fanout_load_ps: 15,
        }
    }
}

/// One node along the longest combinational critical path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimingPathNode {
    pub cell_id: Option<CellId>,
    pub label: String,
    pub net_id: NetId,
    pub net_name: String,
    pub stage_delay_ps: u32,
    pub cumulative_ps: u32,
    pub cumulative_depth: u32,
}

/// Classification of a static timing violation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimingViolationKind {
    Setup,
    Hold,
    CombinationalLoop,
}

/// A detected setup, hold, or combinational-loop timing violation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimingViolation {
    pub kind: TimingViolationKind,
    pub endpoint: String,
    pub required_ps: u32,
    pub actual_ps: u32,
    pub slack_ps: i64,
    pub message: String,
}

/// Status of a detected clock-domain crossing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CdcStatus {
    /// Properly isolated through a 2+ flip-flop synchronizer chain in the destination domain.
    Synchronized2Ff,
    /// Unsafe direct crossing (or combinational logic between source and destination FFs).
    NaiveUnsafe,
}

/// Detailed report for one clock-domain crossing between two distinct clock nets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CdcFinding {
    pub source_clock: String,
    pub dest_clock: String,
    pub source_cell: String,
    pub dest_cell: String,
    pub status: CdcStatus,
    pub sync_stages: usize,
    pub detail: String,
}

/// Full output of static timing and CDC analysis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimingReport {
    pub config: TimingConfig,
    /// Critical path depth in normalized gate levels.
    pub critical_depth: u32,
    /// Longest combinational + register launch/capture delay in picoseconds.
    pub critical_delay_ps: u32,
    /// Worst setup slack (`clock_period - required_total`); negative indicates setup violation.
    pub worst_setup_slack_ps: i64,
    /// Maximum achievable clock frequency in MHz given `critical_delay_ps`.
    pub max_freq_mhz: f64,
    /// Detailed ordered nodes along the critical path.
    pub critical_path: Vec<TimingPathNode>,
    /// All setup/hold/loop violations discovered.
    pub violations: Vec<TimingViolation>,
    /// All clock-domain crossings discovered (both safe 2-FF and unsafe naive).
    pub cdc_findings: Vec<CdcFinding>,
    /// Actionable diagnostics suitable for UI display.
    pub diagnostics: Vec<Diagnostic>,
}

impl TimingReport {
    pub fn has_timing_violations(&self) -> bool {
        !self.violations.is_empty()
    }

    pub fn has_unsafe_cdc(&self) -> bool {
        self.cdc_findings
            .iter()
            .any(|f| f.status == CdcStatus::NaiveUnsafe)
    }
}

/// Returns `(delay_ps, gate_depth)` for a single cell (combinational propagation delay).
pub fn cell_delay_model(cell: &Cell) -> (u32, u32) {
    let w = cell.width.max(1) as u32;
    match &cell.kind {
        CellKind::Const(_) | CellKind::Split { .. } | CellKind::Concat => (0, 0),
        CellKind::Not | CellKind::Buf | CellKind::PullUp | CellKind::PullDown => (45, 1),
        CellKind::Nand | CellKind::Nor => (65, 1),
        CellKind::And | CellKind::Or => (110, 2),
        CellKind::Xor | CellKind::Xnor => (180, 3),
        CellKind::TriBuf => (120, 2),
        CellKind::Mux { select_bits } => {
            let s = (*select_bits as u32).max(1);
            (150 * s, 2 * s)
        }
        CellKind::Add | CellKind::Sub => (120 * w, 2 * w),
        CellKind::Mul => (220 * w, 3 * w),
        CellKind::Shl | CellKind::Shr | CellKind::Sar => {
            let stages = (w as f32).log2().ceil().max(1.0) as u32;
            (130 * stages, 2 * stages)
        }
        CellKind::Eq | CellKind::Lt | CellKind::Ltu => {
            let stages = w.min(16);
            (95 * stages, stages)
        }
        CellKind::Dff { .. } => (180, 1),
        CellKind::Dlatch => (140, 1),
        CellKind::Sram { .. } => (950, 4),
        CellKind::Rom { .. } => (650, 3),
        CellKind::CustomInst { .. } => (250, 3),
        CellKind::Bl16Core { pipelined } => {
            if *pipelined {
                (2_800, 14)
            } else {
                (5_200, 26)
            }
        }
        CellKind::BitPioCore { .. } => (2_100, 10),
    }
}

fn is_sequential_boundary(kind: &CellKind) -> bool {
    matches!(
        kind,
        CellKind::Dff { .. }
            | CellKind::Sram { .. }
            | CellKind::Bl16Core { .. }
            | CellKind::BitPioCore { .. }
    )
}

/// Run Static Timing Analysis and Clock-Domain Crossing verification on a [`Netlist`].
pub fn analyze_timing(netlist: &Netlist, config: TimingConfig) -> TimingReport {
    let mut violations = Vec::new();
    let mut diagnostics = Vec::new();

    // Build fanout map and driver map
    let mut net_fanout: BTreeMap<NetId, usize> = BTreeMap::new();
    let mut net_sinks: BTreeMap<NetId, Vec<CellId>> = BTreeMap::new();
    let mut comb_cells: Vec<CellId> = Vec::new();
    let mut seq_cells: Vec<CellId> = Vec::new();

    for cell in &netlist.cells {
        if is_sequential_boundary(&cell.kind) {
            seq_cells.push(cell.id);
        } else {
            comb_cells.push(cell.id);
        }
        for &nid in cell.inputs.values() {
            *net_fanout.entry(nid).or_default() += 1;
            net_sinks.entry(nid).or_default().push(cell.id);
        }
    }

    // Track arrival times (max and min) on every net:
    // (max_ps, max_depth, min_ps, launched_by_seq, predecessor_node)
    #[derive(Clone)]
    struct NetArrival {
        max_ps: u32,
        max_depth: u32,
        min_ps: u32,
        from_seq: bool,
        driver_cell: Option<CellId>,
        prev_net: Option<NetId>,
        stage_ps: u32,
    }

    let mut arrivals: BTreeMap<NetId, NetArrival> = BTreeMap::new();

    // Primary inputs arrive at t = 0
    for port in &netlist.ports {
        if matches!(port.dir, PortDir::Input | PortDir::InOut) {
            if let Some(&nid) = netlist.port_nets.get(&port.name) {
                arrivals.insert(
                    nid,
                    NetArrival {
                        max_ps: 0,
                        max_depth: 0,
                        min_ps: 0,
                        from_seq: false,
                        driver_cell: None,
                        prev_net: None,
                        stage_ps: 0,
                    },
                );
            }
        }
    }

    // Sequential cell outputs launch at clk_to_q
    for &cid in &seq_cells {
        let cell = &netlist.cells[cid.0 as usize];
        let launch_ps = match &cell.kind {
            CellKind::Dff { .. } => config.dff_clk_to_q_ps,
            _ => cell_delay_model(cell).0,
        };
        for &nid in cell.outputs.values() {
            let fo = net_fanout.get(&nid).copied().unwrap_or(0) as u32;
            let total_launch = launch_ps + fo.saturating_sub(1) * config.fanout_load_ps;
            arrivals.insert(
                nid,
                NetArrival {
                    max_ps: total_launch,
                    max_depth: 0,
                    min_ps: launch_ps,
                    from_seq: true,
                    driver_cell: Some(cid),
                    prev_net: None,
                    stage_ps: total_launch,
                },
            );
        }
    }

    // Topological sort (Kahn's algorithm) over combinational cells
    let comb_set: BTreeSet<CellId> = comb_cells.iter().copied().collect();
    let mut comb_driver_of_net: BTreeMap<NetId, Vec<CellId>> = BTreeMap::new();
    for &cid in &comb_cells {
        for &nid in netlist.cells[cid.0 as usize].outputs.values() {
            comb_driver_of_net.entry(nid).or_default().push(cid);
        }
    }

    let mut in_degree: BTreeMap<CellId, usize> = BTreeMap::new();
    let mut adj: BTreeMap<CellId, Vec<CellId>> = BTreeMap::new();
    for &cid in &comb_cells {
        in_degree.insert(cid, 0);
    }
    for &cid in &comb_cells {
        let cell = &netlist.cells[cid.0 as usize];
        let mut pred_cells: BTreeSet<CellId> = BTreeSet::new();
        for &in_net in cell.inputs.values() {
            if let Some(drivers) = comb_driver_of_net.get(&in_net) {
                for &drv in drivers {
                    if drv != cid && comb_set.contains(&drv) {
                        pred_cells.insert(drv);
                    }
                }
            }
        }
        *in_degree.get_mut(&cid).unwrap() = pred_cells.len();
        for p in pred_cells {
            adj.entry(p).or_default().push(cid);
        }
    }

    let mut queue: VecDeque<CellId> = in_degree
        .iter()
        .filter_map(|(&cid, &deg)| if deg == 0 { Some(cid) } else { None })
        .collect();
    let mut topo_order: Vec<CellId> = Vec::with_capacity(comb_cells.len());

    while let Some(cid) = queue.pop_front() {
        topo_order.push(cid);
        if let Some(neighbors) = adj.get(&cid) {
            for &next in neighbors {
                if let Some(deg) = in_degree.get_mut(&next) {
                    *deg = deg.saturating_sub(1);
                    if *deg == 0 {
                        queue.push_back(next);
                    }
                }
            }
        }
    }

    if topo_order.len() < comb_cells.len() {
        let loop_cells: Vec<String> = comb_cells
            .iter()
            .filter(|c| !topo_order.contains(c))
            .map(|c| netlist.cells[c.0 as usize].name.clone())
            .collect();
        let msg = format!(
            "Combinational loop detected involving cells: {}",
            loop_cells.join(", ")
        );
        violations.push(TimingViolation {
            kind: TimingViolationKind::CombinationalLoop,
            endpoint: loop_cells.first().cloned().unwrap_or_default(),
            required_ps: config.clock_period_ps,
            actual_ps: u32::MAX,
            slack_ps: -(config.clock_period_ps as i64),
            message: msg.clone(),
        });
        diagnostics.push(
            Diagnostic::warning(SourceKind::Simulation, "TIM-W001", msg)
                .with_hint("Break combinational feedback with a DFF register stage."),
        );
        // Append remaining cells so STA still finishes gracefully
        for &cid in &comb_cells {
            if !topo_order.contains(&cid) {
                topo_order.push(cid);
            }
        }
    }

    // Propagate arrival times in topological order
    for cid in topo_order {
        let cell = &netlist.cells[cid.0 as usize];
        let (cell_ps, cell_depth) = cell_delay_model(cell);

        let mut best_in_ps = 0u32;
        let mut best_in_depth = 0u32;
        let mut best_in_net: Option<NetId> = None;
        let mut min_in_ps = u32::MAX;
        let mut any_from_seq = false;

        for &in_net in cell.inputs.values() {
            if let Some(arr) = arrivals.get(&in_net) {
                if arr.max_ps >= best_in_ps {
                    best_in_ps = arr.max_ps;
                    best_in_depth = arr.max_depth;
                    best_in_net = Some(in_net);
                }
                if arr.min_ps < min_in_ps {
                    min_in_ps = arr.min_ps;
                }
                if arr.from_seq {
                    any_from_seq = true;
                }
            }
        }
        if min_in_ps == u32::MAX {
            min_in_ps = 0;
        }

        for &out_net in cell.outputs.values() {
            let fo = net_fanout.get(&out_net).copied().unwrap_or(0) as u32;
            let stage_ps = cell_ps + fo.saturating_sub(1) * config.fanout_load_ps;
            let new_max = best_in_ps.saturating_add(stage_ps);
            let new_depth = best_in_depth.saturating_add(cell_depth);
            let new_min = min_in_ps.saturating_add(cell_ps);

            let should_update = arrivals
                .get(&out_net)
                .map(|old| new_max >= old.max_ps)
                .unwrap_or(true);
            if should_update {
                arrivals.insert(
                    out_net,
                    NetArrival {
                        max_ps: new_max,
                        max_depth: new_depth,
                        min_ps: new_min,
                        from_seq: any_from_seq,
                        driver_cell: Some(cid),
                        prev_net: best_in_net,
                        stage_ps,
                    },
                );
            }
        }
    }

    // Check setup & hold at sequential endpoints (D inputs of DFFs, data/addr of SRAM)
    let mut critical_delay_ps = 0u32;
    let mut critical_depth = 0u32;
    let mut critical_end_net: Option<NetId> = None;

    for &cid in &seq_cells {
        let cell = &netlist.cells[cid.0 as usize];
        for (pin_name, &in_net) in &cell.inputs {
            if matches!(pin_name.as_str(), "clk" | "clock" | "rst" | "rst_n") {
                continue;
            }
            if let Some(arr) = arrivals.get(&in_net) {
                let total_setup_ps = arr.max_ps.saturating_add(config.dff_setup_ps);
                if total_setup_ps > critical_delay_ps {
                    critical_delay_ps = total_setup_ps;
                    critical_depth = arr.max_depth;
                    critical_end_net = Some(in_net);
                }

                let setup_slack = (config.clock_period_ps as i64) - (total_setup_ps as i64);
                if setup_slack < 0 {
                    let msg = format!(
                        "Setup violation at '{}.{}': arrival {} ps + setup {} ps > clock period {} ps (slack {} ps)",
                        cell.name, pin_name, arr.max_ps, config.dff_setup_ps, config.clock_period_ps, setup_slack
                    );
                    violations.push(TimingViolation {
                        kind: TimingViolationKind::Setup,
                        endpoint: format!("{}.{}", cell.name, pin_name),
                        required_ps: config.clock_period_ps,
                        actual_ps: total_setup_ps,
                        slack_ps: setup_slack,
                        message: msg.clone(),
                    });
                    diagnostics.push(
                        Diagnostic::error(SourceKind::Simulation, "TIM-E001", msg)
                            .with_hint("Pipeline the combinational path with an extra register or increase the clock period."),
                    );
                }

                // Hold check applies on register-to-register paths
                if arr.from_seq && arr.min_ps < config.dff_hold_ps {
                    let hold_slack = (arr.min_ps as i64) - (config.dff_hold_ps as i64);
                    let msg = format!(
                        "Hold violation at '{}.{}': min arrival {} ps < hold {} ps (slack {} ps)",
                        cell.name, pin_name, arr.min_ps, config.dff_hold_ps, hold_slack
                    );
                    violations.push(TimingViolation {
                        kind: TimingViolationKind::Hold,
                        endpoint: format!("{}.{}", cell.name, pin_name),
                        required_ps: config.dff_hold_ps,
                        actual_ps: arr.min_ps,
                        slack_ps: hold_slack,
                        message: msg.clone(),
                    });
                    diagnostics.push(
                        Diagnostic::error(SourceKind::Simulation, "TIM-E002", msg)
                            .with_hint("Insert a delay buffer on the short register-to-register path."),
                    );
                }
            }
        }
    }

    // Also inspect primary output ports for pure combinational circuits
    for port in &netlist.ports {
        if matches!(port.dir, PortDir::Output | PortDir::InOut) {
            if let Some(&nid) = netlist.port_nets.get(&port.name) {
                if let Some(arr) = arrivals.get(&nid) {
                    if arr.max_ps > critical_delay_ps {
                        critical_delay_ps = arr.max_ps;
                        critical_depth = arr.max_depth;
                        critical_end_net = Some(nid);
                    }
                }
            }
        }
    }

    // Fallback: inspect all nets if circuit has no output ports wired
    if critical_end_net.is_none() {
        for (&nid, arr) in &arrivals {
            if arr.max_ps >= critical_delay_ps {
                critical_delay_ps = arr.max_ps;
                critical_depth = arr.max_depth;
                critical_end_net = Some(nid);
            }
        }
    }

    // Reconstruct critical path backwards
    let mut critical_path = Vec::new();
    let mut cursor = critical_end_net;
    let mut visited_nets = BTreeSet::new();
    while let Some(nid) = cursor {
        if !visited_nets.insert(nid) {
            break;
        }
        if let Some(arr) = arrivals.get(&nid) {
            let label = arr
                .driver_cell
                .map(|cid| netlist.cells[cid.0 as usize].name.clone())
                .unwrap_or_else(|| {
                    netlist
                        .net(nid)
                        .map(|n| format!("port:{}", n.name))
                        .unwrap_or_else(|| "input".into())
                });
            let net_name = netlist
                .net(nid)
                .map(|n| n.name.clone())
                .unwrap_or_else(|| format!("n{}", nid.0));
            critical_path.push(TimingPathNode {
                cell_id: arr.driver_cell,
                label,
                net_id: nid,
                net_name,
                stage_delay_ps: arr.stage_ps,
                cumulative_ps: arr.max_ps,
                cumulative_depth: arr.max_depth,
            });
            cursor = arr.prev_net;
        } else {
            break;
        }
    }
    critical_path.reverse();

    // CDC Analysis: trace clock domains between sequential elements
    let cdc_findings = analyze_cdc(netlist, &seq_cells, &net_sinks, &mut diagnostics);

    let worst_setup_slack_ps = (config.clock_period_ps as i64) - (critical_delay_ps as i64);
    let max_freq_mhz = if critical_delay_ps == 0 {
        f64::INFINITY
    } else {
        1_000_000.0 / (critical_delay_ps as f64)
    };

    TimingReport {
        config,
        critical_depth,
        critical_delay_ps,
        worst_setup_slack_ps,
        max_freq_mhz,
        critical_path,
        violations,
        cdc_findings,
        diagnostics,
    }
}

/// Inspect clock-domain crossings across sequential cells.
fn analyze_cdc(
    netlist: &Netlist,
    seq_cells: &[CellId],
    net_sinks: &BTreeMap<NetId, Vec<CellId>>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<CdcFinding> {
    let mut findings = Vec::new();

    // Map each sequential cell to its clock NetId
    let mut cell_clock: BTreeMap<CellId, NetId> = BTreeMap::new();
    for &cid in seq_cells {
        let cell = &netlist.cells[cid.0 as usize];
        if let Some(&clk_net) = cell
            .inputs
            .get("clk")
            .or_else(|| cell.inputs.get("clock"))
        {
            cell_clock.insert(cid, clk_net);
        }
    }

    // For every sequential cell, traverse forward through combinational logic to find
    // reachable destination sequential cells.
    for &src_cid in seq_cells {
        let Some(&src_clk) = cell_clock.get(&src_cid) else {
            continue;
        };
        let src_cell = &netlist.cells[src_cid.0 as usize];

        // BFS: (net_id, passed_through_comb)
        let mut queue: VecDeque<(NetId, bool)> = VecDeque::new();
        let mut visited: BTreeSet<(NetId, bool)> = BTreeSet::new();
        for &out_net in src_cell.outputs.values() {
            queue.push_back((out_net, false));
            visited.insert((out_net, false));
        }

        while let Some((nid, had_comb)) = queue.pop_front() {
            let Some(sinks) = net_sinks.get(&nid) else {
                continue;
            };
            for &sink_cid in sinks {
                let sink = &netlist.cells[sink_cid.0 as usize];
                if is_sequential_boundary(&sink.kind) {
                    // Ignore clock/reset pin connections
                    let is_data_pin = sink.inputs.iter().any(|(pin, &in_n)| {
                        in_n == nid && !matches!(pin.as_str(), "clk" | "clock" | "rst" | "rst_n")
                    });
                    if !is_data_pin {
                        continue;
                    }
                    let Some(&dst_clk) = cell_clock.get(&sink_cid) else {
                        continue;
                    };
                    if dst_clk == src_clk {
                        continue;
                    }

                    let src_clk_name = netlist
                        .net(src_clk)
                        .map(|n| n.name.clone())
                        .unwrap_or_else(|| format!("clk{}", src_clk.0));
                    let dst_clk_name = netlist
                        .net(dst_clk)
                        .map(|n| n.name.clone())
                        .unwrap_or_else(|| format!("clk{}", dst_clk.0));

                    // Check if destination is a 2-FF synchronizer chain:
                    // Must have NO combinational logic before first sync FF, and first sync FF's Q
                    // must directly feed another DFF in the same `dst_clk` domain with no fanout
                    // to combinational logic in between.
                    let sync_stages = if !had_comb && matches!(sink.kind, CellKind::Dff { .. }) {
                        count_sync_dff_stages(netlist, sink_cid, dst_clk, &cell_clock, net_sinks)
                    } else {
                        1
                    };

                    if !had_comb && sync_stages >= 2 {
                        findings.push(CdcFinding {
                            source_clock: src_clk_name,
                            dest_clock: dst_clk_name,
                            source_cell: src_cell.name.clone(),
                            dest_cell: sink.name.clone(),
                            status: CdcStatus::Synchronized2Ff,
                            sync_stages,
                            detail: format!(
                                "Safe {sync_stages}-stage flip-flop synchronizer from '{}' to '{}'",
                                src_cell.name, sink.name
                            ),
                        });
                    } else {
                        let reason = if had_comb {
                            "combinational logic before destination synchronizer (glitch risk)"
                        } else {
                            "single-stage capture without 2-FF synchronizer (metastability risk)"
                        };
                        let detail = format!(
                            "Unsafe CDC from '{}' ({}) to '{}' ({}): {}",
                            src_cell.name, src_clk_name, sink.name, dst_clk_name, reason
                        );
                        diagnostics.push(
                            Diagnostic::warning(SourceKind::Simulation, "CDC-W001", detail.clone())
                                .with_hint(
                                    "Insert two back-to-back DFFs clocked by the destination clock with no combinational gates between them.",
                                ),
                        );
                        findings.push(CdcFinding {
                            source_clock: src_clk_name,
                            dest_clock: dst_clk_name,
                            source_cell: src_cell.name.clone(),
                            dest_cell: sink.name.clone(),
                            status: CdcStatus::NaiveUnsafe,
                            sync_stages,
                            detail,
                        });
                    }
                } else {
                    // Pure buffer/wire doesn't add glitchy multi-input combinational hazard,
                    // but any real gate does.
                    let adds_comb = !matches!(sink.kind, CellKind::Buf);
                    let next_comb = had_comb || adds_comb;
                    for &out_net in sink.outputs.values() {
                        if visited.insert((out_net, next_comb)) {
                            queue.push_back((out_net, next_comb));
                        }
                    }
                }
            }
        }
    }

    findings
}

/// Count consecutive back-to-back DFF stages in the exact same clock domain starting at `first_dff`.
fn count_sync_dff_stages(
    netlist: &Netlist,
    first_dff: CellId,
    dst_clk: NetId,
    cell_clock: &BTreeMap<CellId, NetId>,
    net_sinks: &BTreeMap<NetId, Vec<CellId>>,
) -> usize {
    let mut stages = 1usize;
    let mut current = first_dff;
    let mut visited = BTreeSet::new();
    visited.insert(current);

    loop {
        let cell = &netlist.cells[current.0 as usize];
        let Some(&q_net) = cell.outputs.get("q").or_else(|| cell.outputs.values().next()) else {
            break;
        };
        let Some(sinks) = net_sinks.get(&q_net) else {
            break;
        };
        // A clean synchronizer stage must only drive the next synchronizer DFF (no other combinational fanout)
        if sinks.len() != 1 {
            break;
        }
        let next_cid = sinks[0];
        if !visited.insert(next_cid) {
            break;
        }
        let next_cell = &netlist.cells[next_cid.0 as usize];
        if !matches!(next_cell.kind, CellKind::Dff { .. }) {
            break;
        }
        if cell_clock.get(&next_cid) != Some(&dst_clk) {
            break;
        }
        stages += 1;
        current = next_cid;
    }

    stages
}
