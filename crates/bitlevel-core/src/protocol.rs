//! Wire-level protocol metadata, decoded protocol frames, and compressed waveform trace types.

use crate::logic::{LogicBit, LogicVec};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Serial & wire protocols supported by BitLevel's Tier 6 Protocol Emulator ASIC track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ProtocolKind {
    Pwm,
    Ws2812b,
    Uart,
    Spi,
    I2c,
    Ps2,
    Jtag,
    Swd,
    Can,
    UsbLs,
    Ethernet10M,
    Mystery,
}

/// Decoded high-level packet/frame capsule displayed on the waveform logic-analyzer track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtocolFrame {
    pub protocol: ProtocolKind,
    pub start_cycle: u64,
    pub end_cycle: u64,
    pub label: String,
    pub payload_bytes: Vec<u8>,
    pub is_error: bool,
    pub error_reason: Option<String>,
}

/// Display radix for a signal row in the waveform viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SignalRadix {
    Bin,
    #[default]
    Hex,
    Dec,
    Ascii,
}

/// A single compressed value transition `(cycle, new_value)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaveformTransition {
    pub cycle: u64,
    pub value: LogicVec,
}

/// Compressed change-value history for one signal in a [`WaveformTrace`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaveformSignal {
    pub name: String,
    pub width: usize,
    pub radix: SignalRadix,
    pub transitions: Vec<WaveformTransition>,
}

impl WaveformSignal {
    pub fn new(name: impl Into<String>, width: usize) -> Self {
        Self {
            name: name.into(),
            width: width.max(1),
            radix: if width <= 1 {
                SignalRadix::Bin
            } else {
                SignalRadix::Hex
            },
            transitions: Vec::new(),
        }
    }

    /// Record a value at `cycle`, eliding redundant consecutive identical values.
    pub fn record(&mut self, cycle: u64, value: LogicVec) {
        if let Some(last) = self.transitions.last_mut() {
            if last.cycle == cycle {
                last.value = value;
                return;
            }
            if last.value == value {
                return;
            }
        }
        self.transitions.push(WaveformTransition { cycle, value });
    }

    /// O(log N) lookup of the signal value active at `cycle`.
    pub fn value_at(&self, cycle: u64) -> Option<&LogicVec> {
        if self.transitions.is_empty() {
            return None;
        }
        let idx = self.transitions.partition_point(|t| t.cycle <= cycle);
        if idx == 0 {
            None
        } else {
            Some(&self.transitions[idx - 1].value)
        }
    }
}

/// Complete waveform capture for a simulation or testbench run, including protocol decoder tracks.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WaveformTrace {
    pub timescale_ns: u32,
    pub total_cycles: u64,
    pub signals: Vec<WaveformSignal>,
    pub signal_index: BTreeMap<String, usize>,
    pub protocol_frames: Vec<ProtocolFrame>,
}

impl WaveformTrace {
    pub fn new(timescale_ns: u32) -> Self {
        Self {
            timescale_ns: timescale_ns.max(1),
            ..Default::default()
        }
    }

    /// Register a signal channel (idempotent) and return its index.
    pub fn ensure_signal(&mut self, name: impl Into<String>, width: usize) -> usize {
        let name_str = name.into();
        if let Some(&idx) = self.signal_index.get(&name_str) {
            return idx;
        }
        let idx = self.signals.len();
        self.signal_index.insert(name_str.clone(), idx);
        self.signals.push(WaveformSignal::new(name_str, width));
        idx
    }

    /// Record a sample on a named signal at `cycle`.
    pub fn record(&mut self, name: &str, cycle: u64, value: LogicVec) {
        let width = value.width();
        let idx = self.ensure_signal(name, width);
        self.signals[idx].record(cycle, value);
        if cycle + 1 > self.total_cycles {
            self.total_cycles = cycle + 1;
        }
    }

    /// Query a named signal's value at `cycle`.
    pub fn value_at(&self, name: &str, cycle: u64) -> Option<&LogicVec> {
        let &idx = self.signal_index.get(name)?;
        self.signals[idx].value_at(cycle)
    }

    /// Export this trace as a standard IEEE 1364 Value Change Dump (`.vcd`) string.
    pub fn to_vcd(&self, module_name: &str) -> String {
        let mut out = String::new();
        out.push_str(&format!("$timescale {}ns $end\n", self.timescale_ns));
        out.push_str(&format!("$scope module {module_name} $end\n"));
        let codes: Vec<String> = (0..self.signals.len())
            .map(|i| vcd_identifier(i))
            .collect();
        for (sig, code) in self.signals.iter().zip(&codes) {
            out.push_str(&format!("$var wire {} {} {} $end\n", sig.width, code, sig.name));
        }
        out.push_str("$upscope $end\n$enddefinitions $end\n");

        // Collect all unique timestamps
        let mut by_cycle: BTreeMap<u64, Vec<(usize, &LogicVec)>> = BTreeMap::new();
        for (idx, sig) in self.signals.iter().enumerate() {
            for t in &sig.transitions {
                by_cycle.entry(t.cycle).or_default().push((idx, &t.value));
            }
        }
        for (cycle, events) in by_cycle {
            out.push_str(&format!("#{cycle}\n"));
            for (idx, val) in events {
                let code = &codes[idx];
                if val.width() == 1 {
                    let c = val.get(0).to_char();
                    out.push_str(&format!("{c}{code}\n"));
                } else {
                    out.push_str(&format!("b{} {code}\n", val.to_bin_string()));
                }
            }
        }
        out
    }
}

fn vcd_identifier(mut index: usize) -> String {
    let mut chars = Vec::new();
    loop {
        let ch = (b'!' + (index % 94) as u8) as char;
        chars.push(ch);
        if index < 94 {
            break;
        }
        index = index / 94 - 1;
    }
    chars.into_iter().collect()
}

/// Convenience helper to construct a 1-bit transition value.
pub fn bit_val(b: LogicBit) -> LogicVec {
    LogicVec::from_bit(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waveform_trace_compression_lookup_and_vcd_export() {
        let mut trace = WaveformTrace::new(20);
        trace.record("clk", 0, bit_val(LogicBit::Zero));
        trace.record("clk", 1, bit_val(LogicBit::One));
        trace.record("clk", 2, bit_val(LogicBit::One)); // elided duplicate
        trace.record("clk", 3, bit_val(LogicBit::Zero));
        trace.record("tx_byte", 1, LogicVec::from_u64(0x41, 8));

        assert_eq!(trace.signals[0].transitions.len(), 3);
        assert_eq!(
            trace.value_at("clk", 2),
            Some(&bit_val(LogicBit::One))
        );
        assert_eq!(
            trace.value_at("tx_byte", 3),
            Some(&LogicVec::from_u64(0x41, 8))
        );

        let vcd = trace.to_vcd("uart_tb");
        assert!(vcd.contains("$var wire 1 ! clk $end"));
        assert!(vcd.contains("b01000001 \""));
    }
}
