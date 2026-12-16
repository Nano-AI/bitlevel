//! Canonical hardware netlist IR shared by schematics, Verilog synthesis, and simulation.

use crate::logic::LogicVec;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;

/// Unique identifier for a net within a [`Netlist`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NetId(pub u32);

/// Unique identifier for a cell instance within a [`Netlist`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CellId(pub u32);

/// Port direction on a module or cell boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PortDir {
    Input,
    Output,
    InOut,
}

/// Top-level or subcircuit port declaration.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PortDef {
    pub name: String,
    pub dir: PortDir,
    pub width: usize,
    /// If true, models an external pull-up resistor (resolves `Z` to `1`, e.g., I2C SCL/SDA).
    #[serde(default)]
    pub pullup: bool,
    /// If true, models an open-drain pin contract.
    #[serde(default)]
    pub open_drain: bool,
}

impl PortDef {
    pub fn input(name: impl Into<String>, width: usize) -> Self {
        Self {
            name: name.into(),
            dir: PortDir::Input,
            width: width.max(1),
            pullup: false,
            open_drain: false,
        }
    }

    pub fn output(name: impl Into<String>, width: usize) -> Self {
        Self {
            name: name.into(),
            dir: PortDir::Output,
            width: width.max(1),
            pullup: false,
            open_drain: false,
        }
    }

    pub fn inout(name: impl Into<String>, width: usize, pullup: bool, open_drain: bool) -> Self {
        Self {
            name: name.into(),
            dir: PortDir::InOut,
            width: width.max(1),
            pullup,
            open_drain,
        }
    }
}

/// A named connection binding a cell pin to a [`NetId`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PinBinding {
    pub pin: String,
    pub net: NetId,
}

/// Primitive and macro cell kinds supported by the BitLevel simulation & synthesis engine.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CellKind {
    // Tier 1 combinational primitives
    Nand,
    And,
    Or,
    Nor,
    Xor,
    Xnor,
    Not,
    Buf,
    Const(LogicVec),
    Mux {
        select_bits: usize,
    },
    Add,
    Sub,
    Mul,
    /// Signed divide (RISC-V DIV semantics).
    Div,
    DivU,
    Rem,
    RemU,
    Shl,
    Shr,
    Sar,
    Eq,
    Lt,
    Ltu,
    /// Split a multi-bit bus into sub-ranges `(msb, lsb)`.
    Split {
        ranges: Vec<(usize, usize)>,
    },
    /// Concatenate multiple input nets in MSB-to-LSB order.
    Concat,

    // Tier 2 sequential & tri-state primitives
    Dff {
        async_reset: bool,
        reset_value: LogicVec,
    },
    Dlatch,
    TriBuf,
    PullUp,
    PullDown,

    // Memory blocks
    Sram {
        depth: usize,
        width: usize,
    },
    Rom {
        width: usize,
        data: Vec<u64>,
    },

    // Hierarchical & architectural blocks
    CustomInst {
        component_id: String,
        version: u32,
    },
    Bl16Core {
        pipelined: bool,
    },
    BitPioCore {
        core_index: u8,
        sm_count: u8,
        fifo_depth: u8,
    },
}

/// A single cell instance inside a [`Netlist`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cell {
    pub id: CellId,
    pub name: String,
    pub kind: CellKind,
    pub width: usize,
    pub inputs: BTreeMap<String, NetId>,
    pub outputs: BTreeMap<String, NetId>,
}

/// A named signal net connecting cell outputs to cell inputs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Net {
    pub id: NetId,
    pub name: String,
    pub width: usize,
    pub is_clock: bool,
    pub pullup: bool,
    pub pulldown: bool,
}

/// Deterministic structural hash of a netlist's hardware topology (independent of comments/layout).
///
/// Used in Tier 6 to enforce that UART, SPI, I2C, and the Mystery Protocol all execute on the
/// exact same synthesized ASIC hardware netlist, varying only loadable firmware.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NetlistHash(pub u128);

impl NetlistHash {
    pub fn to_hex(&self) -> String {
        format!("{:032x}", self.0)
    }
}

impl fmt::Display for NetlistHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_hex())
    }
}

/// Canonical synthesizable/simulatable hardware netlist.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Netlist {
    pub module_name: String,
    pub ports: Vec<PortDef>,
    pub port_nets: BTreeMap<String, NetId>,
    pub nets: Vec<Net>,
    pub cells: Vec<Cell>,
}

impl Netlist {
    pub fn new(module_name: impl Into<String>) -> Self {
        Self {
            module_name: module_name.into(),
            ports: Vec::new(),
            port_nets: BTreeMap::new(),
            nets: Vec::new(),
            cells: Vec::new(),
        }
    }

    /// Add a net and return its [`NetId`].
    pub fn add_net(&mut self, name: impl Into<String>, width: usize) -> NetId {
        let id = NetId(self.nets.len() as u32);
        self.nets.push(Net {
            id,
            name: name.into(),
            width: width.max(1),
            is_clock: false,
            pullup: false,
            pulldown: false,
        });
        id
    }

    /// Add a top-level port and allocate its backing [`NetId`].
    pub fn add_port(&mut self, port: PortDef) -> NetId {
        let net_id = self.add_net(port.name.clone(), port.width);
        if let Some(net) = self.nets.get_mut(net_id.0 as usize) {
            net.pullup = port.pullup;
        }
        self.port_nets.insert(port.name.clone(), net_id);
        self.ports.push(port);
        net_id
    }

    /// Add a cell instance and return its [`CellId`].
    pub fn add_cell(
        &mut self,
        name: impl Into<String>,
        kind: CellKind,
        width: usize,
        inputs: BTreeMap<String, NetId>,
        outputs: BTreeMap<String, NetId>,
    ) -> CellId {
        let id = CellId(self.cells.len() as u32);
        self.cells.push(Cell {
            id,
            name: name.into(),
            kind,
            width: width.max(1),
            inputs,
            outputs,
        });
        id
    }

    /// Look up a net by [`NetId`].
    pub fn net(&self, id: NetId) -> Option<&Net> {
        self.nets.get(id.0 as usize)
    }

    /// Look up a cell by [`CellId`].
    pub fn cell(&self, id: CellId) -> Option<&Cell> {
        self.cells.get(id.0 as usize)
    }

    /// Compute a canonical 128-bit FNV-1a structural hash over module ports, cell kinds, widths,
    /// and net connectivity. Ignores ROM firmware data so firmware swaps on a fixed ASIC hardware
    /// netlist preserve the same hardware hash (or optionally include ROM via `structural_hash_with_rom`).
    pub fn structural_hash(&self) -> NetlistHash {
        self.compute_hash(false)
    }

    /// Compute a canonical hash including ROM image contents.
    pub fn structural_hash_with_rom(&self) -> NetlistHash {
        self.compute_hash(true)
    }

    fn compute_hash(&self, include_rom_data: bool) -> NetlistHash {
        const FNV_OFFSET: u128 = 0x6c62272e07bb014262b821756295c58d;
        const FNV_PRIME: u128 = 0x0000000001000000000000000000013b;

        let mut h = FNV_OFFSET;
        let mut feed = |bytes: &[u8]| {
            for &b in bytes {
                h ^= b as u128;
                h = h.wrapping_mul(FNV_PRIME);
            }
        };

        // Canonical sorted ports
        let mut sorted_ports = self.ports.clone();
        sorted_ports.sort_by(|a, b| a.name.cmp(&b.name));
        for p in &sorted_ports {
            feed(p.name.as_bytes());
            feed(&[p.dir as u8, p.pullup as u8, p.open_drain as u8]);
            feed(&(p.width as u64).to_le_bytes());
        }

        // Canonical sorted cells by structural signature (kind + width + pin bindings)
        let mut cell_sigs: Vec<String> = self
            .cells
            .iter()
            .map(|c| {
                let kind_str = match &c.kind {
                    CellKind::Rom { width, data } if !include_rom_data => {
                        format!("Rom(w={width},len={})", data.len())
                    }
                    other => serde_json::to_string(other).unwrap_or_default(),
                };
                let ins: Vec<String> = c
                    .inputs
                    .iter()
                    .map(|(k, v)| format!("{k}:{}", v.0))
                    .collect();
                let outs: Vec<String> = c
                    .outputs
                    .iter()
                    .map(|(k, v)| format!("{k}:{}", v.0))
                    .collect();
                format!("{}|w={}|in=[{}]|out=[{}]", kind_str, c.width, ins.join(","), outs.join(","))
            })
            .collect();
        cell_sigs.sort();
        for sig in &cell_sigs {
            feed(sig.as_bytes());
            feed(&[0xff]);
        }

        NetlistHash(h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structural_hash_ignores_firmware_swap_in_rom() {
        let build = |rom_data: Vec<u64>| {
            let mut nl = Netlist::new("tt_um_bitlevel_proto");
            let clk = nl.add_port(PortDef::input("clk", 1));
            let uo = nl.add_port(PortDef::output("uo_out", 8));
            let mut ins = BTreeMap::new();
            ins.insert("clk".into(), clk);
            let mut outs = BTreeMap::new();
            outs.insert("q".into(), uo);
            nl.add_cell(
                "fw_rom",
                CellKind::Rom {
                    width: 16,
                    data: rom_data,
                },
                16,
                ins,
                outs,
            );
            nl
        };

        let uart_asic = build(vec![0x1001, 0x2002]);
        let spi_asic = build(vec![0x9999, 0xAAAA]);
        assert_eq!(uart_asic.structural_hash(), spi_asic.structural_hash());
        assert_ne!(
            uart_asic.structural_hash_with_rom(),
            spi_asic.structural_hash_with_rom()
        );
    }
}
