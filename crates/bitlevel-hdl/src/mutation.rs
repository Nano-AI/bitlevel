//! Mutation-testing fault injector for BitLevel Tier 3 verification levels.
//!
//! Injects realistic hardware faults (stuck-at-0, stuck-at-1, inverted gates, and swapped MUX
//! branches) into a canonical [`Netlist`] so player testbenches receive a real mutation-coverage
//! score rather than a rubber-stamp pass.

use bitlevel_core::{CellId, CellKind, LogicVec, NetId, Netlist};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Category of injected hardware fault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FaultKind {
    /// Output net of a cell forced permanently to all-`0`.
    StuckAt0 {
        net: NetId,
        net_name: String,
    },
    /// Output net of a cell forced permanently to all-`1`.
    StuckAt1 {
        net: NetId,
        net_name: String,
    },
    /// Gate primitive swapped with its logical dual/inverse (`And <-> Nand`, `Or <-> Nor`,
    /// `Xor <-> Xnor`, `Not <-> Buf`, `Add <-> Sub`, `PullUp <-> PullDown`).
    InvertedGate {
        cell: CellId,
        cell_name: String,
        original: CellKind,
        mutated: CellKind,
    },
    /// 2:1 `Mux` `d0` and `d1` data branches swapped (models inverted `if`/`else` or `?:`).
    SwappedBranch {
        cell: CellId,
        cell_name: String,
    },
}

/// A single mutated [`Netlist`] representing one injected hardware fault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mutant {
    pub id: usize,
    pub description: String,
    pub fault: FaultKind,
    pub netlist: Netlist,
}

/// Configuration selecting which fault families to inject.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MutationConfig {
    pub stuck_at_0: bool,
    pub stuck_at_1: bool,
    pub inverted_gate: bool,
    pub swapped_branch: bool,
    /// Optional cap on total generated mutants for large netlists.
    pub max_mutants: Option<usize>,
}

impl Default for MutationConfig {
    fn default() -> Self {
        Self {
            stuck_at_0: true,
            stuck_at_1: true,
            inverted_gate: true,
            swapped_branch: true,
            max_mutants: None,
        }
    }
}

/// Per-mutant execution verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MutantOutcome {
    pub id: usize,
    pub description: String,
    pub fault: FaultKind,
    /// `true` if the testbench caught (failed on) the faulty mutant; `false` if it survived.
    pub killed: bool,
}

/// Summary of running a testbench across the golden design and all generated mutants.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MutationReport {
    /// Whether the unmodified golden netlist passed the testbench.
    pub golden_passed: bool,
    pub total_mutants: usize,
    pub killed: usize,
    pub survived: usize,
    /// Percentage of mutants killed (`0.0..=100.0`).
    pub score_percent: f32,
    pub outcomes: Vec<MutantOutcome>,
}

/// Generate a deterministic suite of single-fault [`Mutant`]s from a golden [`Netlist`].
pub fn generate_mutants(netlist: &Netlist, config: &MutationConfig) -> Vec<Mutant> {
    let mut mutants = Vec::new();
    let mut seen_stuck_nets: BTreeSet<NetId> = BTreeSet::new();

    let limit = config.max_mutants.unwrap_or(usize::MAX);

    for (cell_idx, cell) in netlist.cells.iter().enumerate() {
        if mutants.len() >= limit {
            break;
        }

        // 1. Inverted gate mutation
        if config.inverted_gate {
            if let Some(mutated_kind) = invert_cell_kind(&cell.kind) {
                let mut mutated = netlist.clone();
                mutated.cells[cell_idx].kind = mutated_kind.clone();
                let id = mutants.len();
                mutants.push(Mutant {
                    id,
                    description: format!(
                        "Inverted gate `{}`: {:?} -> {:?}",
                        cell.name, cell.kind, mutated_kind
                    ),
                    fault: FaultKind::InvertedGate {
                        cell: cell.id,
                        cell_name: cell.name.clone(),
                        original: cell.kind.clone(),
                        mutated: mutated_kind,
                    },
                    netlist: mutated,
                });
                if mutants.len() >= limit {
                    break;
                }
            }
        }

        // 2. Swapped MUX branch mutation
        if config.swapped_branch {
            if let CellKind::Mux { select_bits: 1 } = cell.kind {
                if let (Some(&d0), Some(&d1)) = (cell.inputs.get("d0"), cell.inputs.get("d1")) {
                    if d0 != d1 {
                        let mut mutated = netlist.clone();
                        mutated.cells[cell_idx].inputs.insert("d0".into(), d1);
                        mutated.cells[cell_idx].inputs.insert("d1".into(), d0);
                        let id = mutants.len();
                        mutants.push(Mutant {
                            id,
                            description: format!("Swapped branches (d0 <-> d1) on mux `{}`", cell.name),
                            fault: FaultKind::SwappedBranch {
                                cell: cell.id,
                                cell_name: cell.name.clone(),
                            },
                            netlist: mutated,
                        });
                        if mutants.len() >= limit {
                            break;
                        }
                    }
                }
            }
        }

        // 3. Stuck-at-0 and Stuck-at-1 on non-constant cell output nets
        if matches!(
            cell.kind,
            CellKind::Const(_) | CellKind::Split { .. } | CellKind::Concat
        ) {
            continue;
        }

        for (pin_name, &out_net) in &cell.outputs {
            if netlist.net(out_net).map(|n| n.is_clock).unwrap_or(false) {
                continue;
            }
            if !seen_stuck_nets.insert(out_net) {
                continue;
            }
            let net_name = netlist
                .net(out_net)
                .map(|n| n.name.clone())
                .unwrap_or_else(|| format!("net_{}", out_net.0));
            let width = netlist.net(out_net).map(|n| n.width).unwrap_or(1);

            if config.stuck_at_0 && mutants.len() < limit {
                let mutated = inject_stuck_at(netlist, cell_idx, pin_name, out_net, LogicVec::zeros(width));
                let id = mutants.len();
                mutants.push(Mutant {
                    id,
                    description: format!("Net `{net_name}` stuck-at-0"),
                    fault: FaultKind::StuckAt0 {
                        net: out_net,
                        net_name: net_name.clone(),
                    },
                    netlist: mutated,
                });
            }

            if config.stuck_at_1 && mutants.len() < limit {
                let mutated = inject_stuck_at(netlist, cell_idx, pin_name, out_net, LogicVec::ones(width));
                let id = mutants.len();
                mutants.push(Mutant {
                    id,
                    description: format!("Net `{net_name}` stuck-at-1"),
                    fault: FaultKind::StuckAt1 {
                        net: out_net,
                        net_name,
                    },
                    netlist: mutated,
                });
            }
        }
    }

    mutants
}

/// Evaluate a testbench predicate (`true` = testbench passes) against the golden netlist and
/// all generated mutants to compute a real mutation coverage score.
pub fn evaluate_mutants<F>(
    netlist: &Netlist,
    config: &MutationConfig,
    mut test_passes: F,
) -> MutationReport
where
    F: FnMut(&Netlist) -> bool,
{
    let golden_passed = test_passes(netlist);
    let mutants = generate_mutants(netlist, config);
    let mut outcomes = Vec::with_capacity(mutants.len());
    let mut killed = 0usize;

    for mutant in mutants {
        let passed = test_passes(&mutant.netlist);
        let is_killed = !passed;
        if is_killed {
            killed += 1;
        }
        outcomes.push(MutantOutcome {
            id: mutant.id,
            description: mutant.description,
            fault: mutant.fault,
            killed: is_killed,
        });
    }

    let total_mutants = outcomes.len();
    let survived = total_mutants.saturating_sub(killed);
    let score_percent = if total_mutants == 0 {
        if golden_passed { 100.0 } else { 0.0 }
    } else {
        (killed as f32 / total_mutants as f32) * 100.0
    };

    MutationReport {
        golden_passed,
        total_mutants,
        killed,
        survived,
        score_percent,
        outcomes,
    }
}

fn invert_cell_kind(kind: &CellKind) -> Option<CellKind> {
    match kind {
        CellKind::And => Some(CellKind::Nand),
        CellKind::Nand => Some(CellKind::And),
        CellKind::Or => Some(CellKind::Nor),
        CellKind::Nor => Some(CellKind::Or),
        CellKind::Xor => Some(CellKind::Xnor),
        CellKind::Xnor => Some(CellKind::Xor),
        CellKind::Not => Some(CellKind::Buf),
        CellKind::Buf => Some(CellKind::Not),
        CellKind::Add => Some(CellKind::Sub),
        CellKind::Sub => Some(CellKind::Add),
        CellKind::PullUp => Some(CellKind::PullDown),
        CellKind::PullDown => Some(CellKind::PullUp),
        _ => None,
    }
}

fn inject_stuck_at(
    netlist: &Netlist,
    driver_cell_idx: usize,
    driver_pin: &str,
    target_net: NetId,
    forced_val: LogicVec,
) -> Netlist {
    let mut mutated = netlist.clone();
    let width = forced_val.width();

    // Disconnect original cell's output from `target_net` onto an isolated sink net
    let sink_net = mutated.add_net(format!("_mutant_disconnected_{}", target_net.0), width);
    mutated.cells[driver_cell_idx]
        .outputs
        .insert(driver_pin.to_string(), sink_net);

    // Drive `target_net` with the stuck-at constant
    let mut outs = BTreeMap::new();
    outs.insert("y".into(), target_net);
    mutated.add_cell(
        format!("_mutant_stuck_{}", target_net.0),
        CellKind::Const(forced_val),
        width,
        BTreeMap::new(),
        outs,
    );
    mutated
}
