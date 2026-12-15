//! Four-state digital logic, timing, waveform, and Tier 6 wire-protocol simulation engine.

use bitlevel_core::{CellMetrics, LogicVec, Netlist, WaveformTrace};
use std::collections::BTreeMap;

/// Placeholder simulation engine scaffold; full event-driven & protocol implementation lands in Phase 2B.
#[derive(Debug, Clone)]
pub struct Simulator {
    netlist: Netlist,
    cycle: u64,
    trace: WaveformTrace,
}

impl Simulator {
    pub fn new(netlist: Netlist) -> Self {
        Self {
            netlist,
            cycle: 0,
            trace: WaveformTrace::new(20),
        }
    }

    pub fn netlist(&self) -> &Netlist {
        &self.netlist
    }

    pub fn cycle(&self) -> u64 {
        self.cycle
    }

    pub fn metrics(&self) -> CellMetrics {
        CellMetrics::estimate_from_netlist(&self.netlist)
    }

    pub fn step(&mut self, inputs: &BTreeMap<String, LogicVec>) {
        for (name, value) in inputs {
            self.trace.record(name, self.cycle, value.clone());
        }
        self.cycle += 1;
    }

    pub fn trace(&self) -> &WaveformTrace {
        &self.trace
    }
}
