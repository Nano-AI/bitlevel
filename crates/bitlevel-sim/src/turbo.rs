//! `TurboSim`: a 2-state compiled simulator for word-level netlists.
//!
//! The netlist is compiled once into a flat `Vec<u64>` of value slots (one per net, every net
//! ≤ 64 bits), a levelized list of [`Op`]s with pre-resolved slot indices, a Dff commit list and
//! SRAM word arrays. [`TurboSim::eval`] is a single pass over the ops; [`TurboSim::tick`] settles
//! and then clocks every Dff and SRAM. X and Z read as 0 (a net with only a pull-up reads as 1).
//!
//! Cell semantics mirror [`SimEngine`](crate::SimEngine) (the same pin-name fallbacks and output
//! naming), with two deliberate differences: every `tick` is a rising edge (only the top-level
//! `clk` port or an undriven net may clock a Dff/SRAM), and anything the 2-state model can't
//! express (shared/tri-state nets, loops, wide nets, embedded cores) is rejected at compile time.
//!
//! CPU mode ([`TurboSim::compile_cpu`]) wires the player's bus ports to a [`MemoryBus`]: the two
//! reads are levelized like cells, so one settle per cycle fetches, decodes and loads.

use crate::doom_machine::MemoryBus;
use crate::schematic_compile::ComponentLibrary;
use bitlevel_core::{
    Cell, CellKind, Diagnostic, LogicBit, LogicVec, NetId, Netlist, PortDir, SourceKind,
};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};

/// Slot that always reads 0: absent input pins (X/Z in 2-state).
pub(crate) const ZERO: u32 = 0;
/// Slot that always reads 1: absent active-high enables and active-low resets.
pub(crate) const ONE: u32 = 1;
/// Write-only slot for outputs that aren't connected.
pub(crate) const SINK: u32 = 2;
/// Net `n` lives in slot `n + FIRST_NET`.
pub(crate) const FIRST_NET: u32 = 3;

fn mask(width: usize) -> u64 {
    if width >= 64 {
        u64::MAX
    } else {
        (1u64 << width) - 1
    }
}

/// Sign-extend the low `w` bits of `v` (1 ≤ w ≤ 64).
fn sx(v: u64, w: u32) -> i64 {
    let sh = 64 - w;
    ((v << sh) as i64) >> sh
}

fn two_state(v: &LogicVec) -> u64 {
    v.bits_lsb()
        .iter()
        .take(64)
        .enumerate()
        .fold(0, |acc, (i, &b)| acc | (u64::from(b == LogicBit::One) << i))
}

/// RISC-V divide/remainder on `w`-bit operands (same rules as the teaching simulator).
fn div_rem(a: u64, b: u64, w: u32, signed: bool, div: bool) -> u64 {
    let m = mask(w as usize);
    let (a, b) = (a & m, b & m);
    if signed {
        let (x, y) = (sx(a, w) as i128, sx(b, w) as i128);
        (match (y, div) {
            (0, true) => -1,
            (0, false) => x,
            (_, true) => x / y,
            (_, false) => x % y,
        }) as u64
    } else {
        match (b, div) {
            (0, true) => m,
            (0, false) => a,
            (_, true) => a / b,
            (_, false) => a % b,
        }
    }
}

/// One levelized combinational step. Slot fields are indices into `TurboSim::slots`; `om` masks
/// the result to the narrower of the cell's result width and the output net's width.
#[derive(Debug, Clone)]
pub(crate) enum Op {
    Buf {
        a: u32,
        out: u32,
        om: u64,
    },
    Not {
        a: u32,
        out: u32,
        om: u64,
    },
    And {
        a: u32,
        b: u32,
        out: u32,
        om: u64,
    },
    Or {
        a: u32,
        b: u32,
        out: u32,
        om: u64,
    },
    Xor {
        a: u32,
        b: u32,
        out: u32,
        om: u64,
    },
    Nand {
        a: u32,
        b: u32,
        out: u32,
        om: u64,
    },
    Nor {
        a: u32,
        b: u32,
        out: u32,
        om: u64,
    },
    Xnor {
        a: u32,
        b: u32,
        out: u32,
        om: u64,
    },
    /// `off` is what the output net resolves to when the buffer is disabled (pull-up or 0).
    TriBuf {
        a: u32,
        en: u32,
        out: u32,
        om: u64,
        off: u64,
    },
    /// A 2-way mux on a 1-bit select: `out = sel ? b : a`.
    Mux2 {
        sel: u32,
        a: u32,
        b: u32,
        out: u32,
        om: u64,
    },
    /// `table[sel]` is the slot for that select value; out-of-table selects read 0.
    Mux {
        sel: u32,
        table: Box<[u32]>,
        out: u32,
        om: u64,
    },
    /// An adder with no carry in or out: plain wrapping add.
    Add2 {
        a: u32,
        b: u32,
        out: u32,
        om: u64,
    },
    Add {
        a: u32,
        b: u32,
        cin: u32,
        w: u32,
        out: u32,
        om: u64,
        cout: u32,
    },
    Sub {
        a: u32,
        b: u32,
        out: u32,
        om: u64,
    },
    Mul {
        a: u32,
        b: u32,
        out: u32,
        om: u64,
    },
    DivRem {
        a: u32,
        b: u32,
        w: u32,
        signed: bool,
        div: bool,
        out: u32,
        om: u64,
    },
    Shl {
        a: u32,
        b: u32,
        w: u32,
        out: u32,
        om: u64,
    },
    /// `m` is the operand mask for width `w`.
    Shr {
        a: u32,
        b: u32,
        w: u32,
        m: u64,
        out: u32,
        om: u64,
    },
    Sar {
        a: u32,
        b: u32,
        w: u32,
        out: u32,
        om: u64,
    },
    Eq {
        a: u32,
        b: u32,
        m: u64,
        out: u32,
    },
    Lt {
        a: u32,
        b: u32,
        w: u32,
        out: u32,
    },
    Ltu {
        a: u32,
        b: u32,
        m: u64,
        out: u32,
    },
    Slice {
        a: u32,
        lo: u32,
        out: u32,
        om: u64,
    },
    /// `(slot, mul)` pairs OR-ed together: `mul` is `1 << shift`, or the sum of those shifts
    /// when one slot fills several (non-overlapping) places, as in sign extension.
    Concat {
        parts: Box<[(u32, u64)]>,
        out: u32,
        om: u64,
    },
    Rom {
        addr: u32,
        data: Box<[u64]>,
        out: u32,
        om: u64,
    },
    SramRead {
        addr: u32,
        mem: u32,
        out: u32,
        om: u64,
    },
    Latch {
        en: u32,
        d: u32,
        out: u32,
        om: u64,
    },
    /// Async-reset Dff: force `q` to its reset value while reset is asserted.
    AsyncReset {
        rst: u32,
        rst_n: u32,
        q: u32,
        value: u64,
    },
    Qn {
        q: u32,
        out: u32,
        om: u64,
    },
    /// CPU mode: `out ← read32(addr & !3)`. Leaves `out` alone when no bus is attached.
    BusRead {
        addr: u32,
        out: u32,
    },
}

impl Op {
    /// Read-only visit of every slot field (outputs first), for bounds validation.
    #[cfg(feature = "jit")]
    pub(crate) fn visit_slots_ref(&self, f: &mut impl FnMut(u32, bool)) {
        match *self {
            Op::Buf { a, out, .. }
            | Op::Not { a, out, .. }
            | Op::Slice { a, out, .. }
            | Op::Qn { q: a, out, .. } => {
                f(out, true);
                f(a, false);
            }
            Op::And { a, b, out, .. }
            | Op::Or { a, b, out, .. }
            | Op::Xor { a, b, out, .. }
            | Op::Nand { a, b, out, .. }
            | Op::Nor { a, b, out, .. }
            | Op::Xnor { a, b, out, .. }
            | Op::Sub { a, b, out, .. }
            | Op::Add2 { a, b, out, .. }
            | Op::Mul { a, b, out, .. }
            | Op::DivRem { a, b, out, .. }
            | Op::Shl { a, b, out, .. }
            | Op::Shr { a, b, out, .. }
            | Op::Sar { a, b, out, .. }
            | Op::Eq { a, b, out, .. }
            | Op::Lt { a, b, out, .. }
            | Op::Ltu { a, b, out, .. } => {
                f(out, true);
                f(a, false);
                f(b, false);
            }
            Op::TriBuf { a, en, out, .. } | Op::Latch { en, d: a, out, .. } => {
                f(out, true);
                f(a, false);
                f(en, false);
            }
            Op::Mux2 { sel, a, b, out, .. } => {
                f(out, true);
                f(sel, false);
                f(a, false);
                f(b, false);
            }
            Op::Mux {
                sel,
                ref table,
                out,
                ..
            } => {
                f(out, true);
                f(sel, false);
                table.iter().for_each(|&t| f(t, false));
            }
            Op::Add {
                a,
                b,
                cin,
                out,
                cout,
                ..
            } => {
                f(out, true);
                f(cout, true);
                f(a, false);
                f(b, false);
                f(cin, false);
            }
            Op::Concat { ref parts, out, .. } => {
                f(out, true);
                parts.iter().for_each(|&(p, _)| f(p, false));
            }
            Op::Rom { addr, out, .. }
            | Op::SramRead { addr, out, .. }
            | Op::BusRead { addr, out } => {
                f(out, true);
                f(addr, false);
            }
            Op::AsyncReset { rst, rst_n, q, .. } => {
                f(q, true);
                f(rst, false);
                f(rst_n, false);
            }
        }
    }

    /// Calls `f(slot, is_output)` on every slot field (outputs first), for validation and the
    /// compile-time optimizations.
    pub(crate) fn visit_slots(&mut self, f: &mut impl FnMut(&mut u32, bool)) {
        match self {
            Op::Buf { a, out, .. }
            | Op::Not { a, out, .. }
            | Op::Slice { a, out, .. }
            | Op::Qn { q: a, out, .. } => {
                f(out, true);
                f(a, false);
            }
            Op::And { a, b, out, .. }
            | Op::Or { a, b, out, .. }
            | Op::Xor { a, b, out, .. }
            | Op::Nand { a, b, out, .. }
            | Op::Nor { a, b, out, .. }
            | Op::Xnor { a, b, out, .. }
            | Op::Sub { a, b, out, .. }
            | Op::Add2 { a, b, out, .. }
            | Op::Mul { a, b, out, .. }
            | Op::DivRem { a, b, out, .. }
            | Op::Shl { a, b, out, .. }
            | Op::Shr { a, b, out, .. }
            | Op::Sar { a, b, out, .. }
            | Op::Eq { a, b, out, .. }
            | Op::Lt { a, b, out, .. }
            | Op::Ltu { a, b, out, .. } => {
                f(out, true);
                f(a, false);
                f(b, false);
            }
            Op::TriBuf { a, en, out, .. } | Op::Latch { en, d: a, out, .. } => {
                f(out, true);
                f(a, false);
                f(en, false);
            }
            Op::Mux2 { sel, a, b, out, .. } => {
                f(out, true);
                f(sel, false);
                f(a, false);
                f(b, false);
            }
            Op::Mux {
                sel, table, out, ..
            } => {
                f(out, true);
                f(sel, false);
                table.iter_mut().for_each(|t| f(t, false));
            }
            Op::Add {
                a,
                b,
                cin,
                out,
                cout,
                ..
            } => {
                f(out, true);
                f(cout, true);
                f(a, false);
                f(b, false);
                f(cin, false);
            }
            Op::Concat { parts, out, .. } => {
                f(out, true);
                parts.iter_mut().for_each(|(p, _)| f(p, false));
            }
            Op::Rom { addr, out, .. }
            | Op::SramRead { addr, out, .. }
            | Op::BusRead { addr, out } => {
                f(out, true);
                f(addr, false);
            }
            Op::AsyncReset { rst, rst_n, q, .. } => {
                f(q, true);
                f(rst, false);
                f(rst_n, false);
            }
        }
    }
}

/// Exact CPU bus contract: (name, direction, width).
const BUS_PORTS: [(&str, PortDir, usize); 9] = [
    ("clk", PortDir::Input, 1),
    ("rst", PortDir::Input, 1),
    ("imem_data", PortDir::Input, 32),
    ("dmem_rdata", PortDir::Input, 32),
    ("imem_addr", PortDir::Output, 32),
    ("dmem_addr", PortDir::Output, 32),
    ("dmem_wdata", PortDir::Output, 32),
    ("dmem_wmask", PortDir::Output, 4),
    ("dmem_we", PortDir::Output, 1),
];

/// Slots of the bus ports the run loop touches.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BusSlots {
    pub(crate) imem_data: u32,
    pub(crate) dmem_rdata: u32,
    pub(crate) imem_addr: u32,
    pub(crate) dmem_addr: u32,
    pub(crate) dmem_wdata: u32,
    pub(crate) dmem_wmask: u32,
    pub(crate) dmem_we: u32,
}

#[derive(Debug, Clone)]
pub(crate) struct DffCommit {
    pub(crate) d: u32,
    pub(crate) en: u32,
    pub(crate) rst: u32,
    pub(crate) rst_n: u32,
    pub(crate) q: u32,
    pub(crate) om: u64,
    pub(crate) reset: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct SramWrite {
    pub(crate) we: u32,
    pub(crate) addr: u32,
    pub(crate) din: u32,
    pub(crate) mem: u32,
    pub(crate) wm: u64,
}

/// 2-state compiled simulator. See the module docs.
#[derive(Debug, Clone)]
pub struct TurboSim {
    pub(crate) slots: Vec<u64>,
    pub(crate) ops: Vec<Op>,
    pub(crate) dffs: Vec<DffCommit>,
    dff_next: Vec<u64>,
    pub(crate) sram_writes: Vec<SramWrite>,
    pub(crate) mems: Vec<Vec<u64>>,
    /// Input/inout port name -> (slot, width mask).
    inputs: HashMap<String, (u32, u64)>,
    /// Port and net names -> slot (ports win over nets of the same name).
    pub(crate) names: HashMap<String, u32>,
    cycle: u64,
    /// Power-on slot values (constants, Dff reset values, pulls), restored by `reset_cpu`.
    init: Vec<u64>,
    /// Set by `compile_cpu`.
    pub(crate) bus: Option<BusSlots>,
    /// Non-fatal compile warnings (e.g. `TURBO-W1` for undriven active-low reset).
    warnings: Vec<Diagnostic>,
    /// Optional Cranelift JIT compiled program; falls back to interpreter when `None`.
    #[cfg(feature = "jit")]
    jit: Option<std::sync::Arc<crate::turbo_jit::JitProgram>>,
}

#[cfg(feature = "jit")]
fn with_mem_ptrs<R>(mems: &mut [Vec<u64>], f: impl FnOnce(&mut [*mut u64]) -> R) -> R {
    if mems.len() <= 16 {
        let mut buf = [std::ptr::null_mut(); 16];
        for (dst, src) in buf.iter_mut().zip(mems.iter_mut()) {
            *dst = src.as_mut_ptr();
        }
        f(&mut buf[..mems.len()])
    } else {
        let mut buf: Vec<*mut u64> = mems.iter_mut().map(Vec::as_mut_ptr).collect();
        f(&mut buf)
    }
}

fn reset_asserted(s: &[u64], rst: u32, rst_n: u32) -> bool {
    s[rst as usize] & 1 == 1 || s[rst_n as usize] & 1 == 0
}

/// Every op slot index is in range: the precondition for the unchecked accesses in `settle`.
fn check_slots(ops: &mut [Op], n_slots: usize) -> Result<(), Vec<Diagnostic>> {
    let mut bad = None;
    for op in ops {
        op.visit_slots(&mut |s, _| {
            if *s as usize >= n_slots {
                bad = Some(*s);
            }
        });
    }
    match bad {
        Some(s) => Err(vec![err(
            "TURBO-E6",
            format!("internal: slot {s} is out of range ({n_slots} slots)"),
        )]),
        None => Ok(()),
    }
}

fn err(code: &str, msg: String) -> Diagnostic {
    Diagnostic::error(SourceKind::Simulation, code, msg)
}

impl TurboSim {
    /// Compile `netlist`, or explain (codes `TURBO-E1`..`TURBO-E5`) why turbo can't run it.
    pub fn compile(netlist: &Netlist) -> Result<TurboSim, Vec<Diagnostic>> {
        Self::compile_with_library(netlist, &ComponentLibrary::new())
    }

    /// Compile `netlist` resolving any [`CellKind::CustomInst`] cells against `library`.
    pub fn compile_with_library(
        netlist: &Netlist,
        library: &ComponentLibrary,
    ) -> Result<TurboSim, Vec<Diagnostic>> {
        let flat = flatten_custom_insts(netlist, library)?;
        Self::build(&flat, None, true)
    }

    /// Compile a CPU with the exact bus ports (`clk rst imem_data dmem_rdata` in, `imem_addr
    /// dmem_addr dmem_wdata dmem_wmask dmem_we` out). Every missing, misdirected or wrong-width
    /// port is listed in one `TURBO-E10`; otherwise as [`compile`](Self::compile).
    pub fn compile_cpu(netlist: &Netlist) -> Result<TurboSim, Vec<Diagnostic>> {
        Self::compile_cpu_with_library(netlist, &ComponentLibrary::new())
    }

    /// Compile a CPU resolving any [`CellKind::CustomInst`] cells against `library`.
    pub fn compile_cpu_with_library(
        netlist: &Netlist,
        library: &ComponentLibrary,
    ) -> Result<TurboSim, Vec<Diagnostic>> {
        Self::compile_cpu_inner(netlist, library, true)
    }

    /// [`compile_cpu`](Self::compile_cpu) without the JIT: for short runs (lockstep checks)
    /// where the Cranelift compile costs more than it saves.
    pub(crate) fn compile_cpu_interpreted(netlist: &Netlist) -> Result<TurboSim, Vec<Diagnostic>> {
        Self::compile_cpu_inner(netlist, &ComponentLibrary::new(), false)
    }

    fn compile_cpu_inner(
        netlist: &Netlist,
        library: &ComponentLibrary,
        jit: bool,
    ) -> Result<TurboSim, Vec<Diagnostic>> {
        let flat = flatten_custom_insts(netlist, library)?;
        let mut slots = [0u32; 9];
        let mut problems = Vec::new();
        let dir_name = |d: PortDir| format!("{d:?}").to_lowercase();
        for (i, &(name, dir, width)) in BUS_PORTS.iter().enumerate() {
            let port = flat.ports.iter().find(|p| p.name == name);
            match (port, flat.port_nets.get(name)) {
                (Some(p), Some(&id)) if p.dir == dir && p.width == width => {
                    slots[i] = id.0 + FIRST_NET;
                }
                (Some(p), Some(_)) => problems.push(format!(
                    "`{name}` is a {}-bit {}, expected a {width}-bit {}",
                    p.width,
                    dir_name(p.dir),
                    dir_name(dir)
                )),
                _ => problems.push(format!("missing {width}-bit {} `{name}`", dir_name(dir))),
            }
        }
        if !problems.is_empty() {
            return Err(vec![
                err(
                    "TURBO-E10",
                    format!("CPU bus ports don't match: {}", problems.join("; ")),
                )
                .with_hint(
                    "A CPU needs inputs clk, rst, imem_data[31:0], dmem_rdata[31:0] and outputs \
                     imem_addr[31:0], dmem_addr[31:0], dmem_wdata[31:0], dmem_wmask[3:0], dmem_we.",
                ),
            ]);
        }
        let [
            _,
            _,
            imem_data,
            dmem_rdata,
            imem_addr,
            dmem_addr,
            dmem_wdata,
            dmem_wmask,
            dmem_we,
        ] = slots;
        Self::build(
            &flat,
            Some(BusSlots {
                imem_data,
                dmem_rdata,
                imem_addr,
                dmem_addr,
                dmem_wdata,
                dmem_wmask,
                dmem_we,
            }),
            jit,
        )
    }

    /// Non-fatal diagnostics emitted while compiling this netlist (e.g. `TURBO-W1`).
    pub fn warnings(&self) -> &[Diagnostic] {
        &self.warnings
    }

    fn build(
        netlist: &Netlist,
        bus: Option<BusSlots>,
        jit: bool,
    ) -> Result<TurboSim, Vec<Diagnostic>> {
        let nets = &netlist.nets;
        let mut errs = Vec::new();
        let mut warnings = Vec::new();

        for net in nets.iter().filter(|n| n.width > 64) {
            errs.push(err(
                "TURBO-E2",
                format!(
                    "net `{}` is {} bits wide; turbo supports up to 64",
                    net.name, net.width
                ),
            ));
        }
        for cell in netlist.cells.iter().filter(|c| c.width > 64) {
            errs.push(err(
                "TURBO-E2",
                format!(
                    "cell `{}` is {} bits wide; turbo supports up to 64",
                    cell.name, cell.width
                ),
            ));
        }

        let mut drivers = vec![0usize; nets.len()];
        let mut is_inout_port = vec![false; nets.len()];
        let mut has_tribuf_driver = vec![false; nets.len()];
        for port in &netlist.ports {
            if matches!(port.dir, PortDir::Input | PortDir::InOut)
                && let Some(&id) = netlist.port_nets.get(&port.name)
                && let Some(d) = drivers.get_mut(id.0 as usize)
            {
                *d += 1;
                if port.dir == PortDir::InOut {
                    is_inout_port[id.0 as usize] = true;
                }
            }
        }
        for cell in netlist
            .cells
            .iter()
            .filter(|c| !matches!(c.kind, CellKind::PullUp | CellKind::PullDown))
        {
            for id in cell.outputs.values() {
                if let Some(d) = drivers.get_mut(id.0 as usize) {
                    *d += 1;
                    if cell.kind == CellKind::TriBuf {
                        has_tribuf_driver[id.0 as usize] = true;
                    }
                }
            }
        }
        for (i, (net, &n)) in nets.iter().zip(&drivers).enumerate().filter(|&(_, (_, &n))| n > 1) {
            let (msg, hint) = if is_inout_port[i] {
                (
                    format!(
                        "net `{}` is a bidirectional `inout` port with {n} drivers; turbo is 2-state and can't resolve shared or tri-state nets",
                        net.name
                    ),
                    "Split bidirectional `inout` ports into separate `input`, `output`, and enable signals, or replace tri-state (`TriBuf`) buses with a mux.",
                )
            } else if has_tribuf_driver[i] {
                (
                    format!(
                        "net `{}` has {n} drivers (including `TriBuf`); turbo is 2-state and can't resolve tri-state buses",
                        net.name
                    ),
                    "Replace tri-state (`TriBuf`) buses with a mux, or split bidirectional I/O into separate `input` and `output` ports.",
                )
            } else {
                (
                    format!(
                        "net `{}` has {n} drivers; turbo is 2-state and can't resolve shared or tri-state nets",
                        net.name
                    ),
                    "Use a mux instead of several drivers on one wire.",
                )
            };
            errs.push(err("TURBO-E4", msg).with_hint(hint));
        }

        let clk_port = netlist.port_nets.get("clk").copied();
        // A submodule or CustomInst port is wired through plain copies (`Buf`): follow them back
        // to the original source net for clock and undriven-reset checks.
        let copy_of: HashMap<NetId, NetId> = netlist
            .cells
            .iter()
            .filter(|c| c.kind == CellKind::Buf)
            .filter_map(|c| Some((*c.outputs.values().next()?, *c.inputs.get("a")?)))
            .collect();
        let root_of = |mut net: NetId| -> NetId {
            for _ in 0..=copy_of.len() {
                match copy_of.get(&net) {
                    Some(&src) => net = src,
                    None => return net,
                }
            }
            net
        };
        for cell in &netlist.cells {
            match &cell.kind {
                CellKind::CustomInst { .. }
                | CellKind::Bl16Core { .. }
                | CellKind::BitPioCore { .. } => {
                    errs.push(err(
                        "TURBO-E3",
                        format!(
                            "cell `{}` ({:?}) isn't supported by turbo",
                            cell.name, cell.kind
                        ),
                    ));
                }
                CellKind::Dff { .. } | CellKind::Sram { .. } => {
                    if matches!(cell.kind, CellKind::Dff { .. })
                        && let Some(&rst_n) =
                            cell.inputs.get("rst_n").or_else(|| cell.inputs.get("reset_n"))
                    {
                        let root = root_of(rst_n);
                        if drivers.get(root.0 as usize) == Some(&0)
                            && let Some(net) = nets.get(root.0 as usize)
                            && !(net.pullup && !net.pulldown)
                        {
                            warnings.push(
                                Diagnostic::warning(
                                    SourceKind::Simulation,
                                    "TURBO-W1",
                                    format!(
                                        "`{}` has an undriven active-low reset net `{}`; in 2-state turbo it reads 0 and holds the register in reset",
                                        cell.name, net.name
                                    ),
                                )
                                .with_hint("Drive the reset signal, add a pull-up, or disconnect `rst_n`."),
                            );
                        }
                    }
                    let clk = cell.inputs.get("clk").or_else(|| cell.inputs.get("clock"));
                    if let Some(&clk) = clk {
                        let root = root_of(clk);
                        if Some(root) != clk_port
                            && drivers.get(root.0 as usize).is_some_and(|&n| n > 0)
                        {
                            let name = nets.get(clk.0 as usize).map_or("?", |n| n.name.as_str());
                            errs.push(
                                err("TURBO-E5", format!("`{}` is clocked by `{name}`; turbo only runs logic clocked by the top-level `clk` port", cell.name))
                                    .with_hint("Clock every register from `clk` (use an enable instead of a gated or inverted clock)."),
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        if !errs.is_empty() {
            return Err(errs);
        }

        let mut b = Builder::new(netlist);
        for cell in &netlist.cells {
            b.cell(cell);
        }
        if let Some(p) = bus {
            // Virtual cells: each read runs after its address's producers, before its users.
            for (addr, out) in [(p.imem_addr, p.imem_data), (p.dmem_addr, p.dmem_rdata)] {
                b.push(Op::BusRead { addr, out }, &[addr], &[out]);
            }
        }
        let mut ops = b.levelize()?;
        check_slots(&mut ops, b.slots.len())?;
        let mut sim = TurboSim {
            dff_next: vec![0; b.dffs.len()],
            init: b.slots.clone(),
            bus,
            warnings,
            slots: b.slots,
            ops,
            dffs: b.dffs,
            sram_writes: b.sram_writes,
            mems: b.mems,
            inputs: HashMap::new(),
            names: HashMap::new(),
            cycle: 0,
            #[cfg(feature = "jit")]
            jit: None,
        };
        // Synthesizer temporaries (`__…`) aren't readable, so they may be optimized away.
        for (i, net) in nets.iter().enumerate() {
            if !net.name.starts_with("__") {
                sim.names
                    .entry(net.name.clone())
                    .or_insert(i as u32 + FIRST_NET);
            }
        }
        for port in &netlist.ports {
            if let Some(&id) = netlist.port_nets.get(&port.name)
                && let Some(net) = nets.get(id.0 as usize)
            {
                let slot = id.0 + FIRST_NET;
                sim.names.insert(port.name.clone(), slot);
                if matches!(port.dir, PortDir::Input | PortDir::InOut) {
                    sim.inputs
                        .insert(port.name.clone(), (slot, mask(net.width)));
                }
            }
        }
        sim.optimize(netlist);
        // Again: fusion adds slots and ops. This check is what `settle`'s unchecked reads rely on.
        check_slots(&mut sim.ops, sim.slots.len())?;
        #[cfg(feature = "jit")]
        if jit {
            sim.jit = crate::turbo_jit::JitProgram::compile(&sim).map(std::sync::Arc::new);
        }
        #[cfg(not(feature = "jit"))]
        let _ = jit;
        sim.eval();
        Ok(sim)
    }

    /// Returns `true` when this simulator is running native code compiled via Cranelift JIT.
    pub fn is_jit(&self) -> bool {
        #[cfg(feature = "jit")]
        {
            self.jit.is_some()
        }
        #[cfg(not(feature = "jit"))]
        {
            false
        }
    }

    /// Name of the active execution backend (`"cranelift-jit"` or `"interpreter"`).
    pub fn backend_name(&self) -> &'static str {
        if self.is_jit() {
            "cranelift-jit"
        } else {
            "interpreter"
        }
    }

    #[cfg(test)]
    pub(crate) fn into_interpreter(self) -> Self {
        #[cfg(feature = "jit")]
        {
            let mut s = self;
            s.jit = None;
            s
        }
        #[cfg(not(feature = "jit"))]
        {
            self
        }
    }

    /// Compile-time rewrites on the levelized ops: alias propagation, mux-tree fusion, and
    /// dead-logic elimination.
    fn optimize(&mut self, netlist: &Netlist) {
        let mut width = Vec::with_capacity(FIRST_NET as usize + netlist.nets.len());
        width.extend([1usize, 1, 64]);
        width.extend(netlist.nets.iter().map(|net| net.width.max(1)));
        let mut ops = std::mem::take(&mut self.ops);
        self.propagate_aliases(&mut ops, &width);
        let ops = self.fuse_mux_trees(ops, &width);
        self.ops = self.eliminate_dead_logic(ops);
    }

    /// Turn wide-enough `Buf`s into slot aliases and rewrite every slot reference in ops,
    /// registers, SRAMs, the CPU bus, and observable names.
    fn propagate_aliases(&mut self, ops: &mut Vec<Op>, width: &[usize]) {
        let mut alias: Vec<u32> = (0..self.slots.len() as u32).collect();
        ops.retain(|op| match *op {
            Op::Buf { a, out, om } if om & mask(width[a as usize]) == mask(width[a as usize]) => {
                alias[out as usize] = alias[a as usize];
                false
            }
            _ => true,
        });
        let remap = |s: &mut u32| *s = alias[*s as usize];
        for op in ops {
            op.visit_slots(&mut |s, _| remap(s));
        }
        for d in &mut self.dffs {
            [&mut d.d, &mut d.en, &mut d.rst, &mut d.rst_n]
                .into_iter()
                .for_each(remap);
        }
        for w in &mut self.sram_writes {
            [&mut w.we, &mut w.addr, &mut w.din]
                .into_iter()
                .for_each(remap);
        }
        if let Some(p) = &mut self.bus {
            [
                &mut p.imem_addr,
                &mut p.dmem_addr,
                &mut p.dmem_wdata,
                &mut p.dmem_wmask,
                &mut p.dmem_we,
            ]
            .into_iter()
            .for_each(remap);
        }
        self.names.values_mut().for_each(remap);
    }

    /// Fuse trees of 2-way muxes selected by bits of the same net (such as register-file reads)
    /// into a single table-lookup [`Op::Mux`]. Inner muxes stay if another op reads them;
    /// [`Self::eliminate_dead_logic`] drops unused ones afterwards.
    fn fuse_mux_trees(&mut self, mut ops: Vec<Op>, width: &[usize]) -> Vec<Op> {
        let mut producer = vec![usize::MAX; self.slots.len()];
        for (i, op) in ops.iter_mut().enumerate() {
            op.visit_slots(&mut |s, is_out| {
                if is_out {
                    producer[*s as usize] = i;
                }
            });
        }
        // `(base, k)` when `sel` is bit `k` of net `base`.
        let bit_of = |sel: u32| match ops.get(producer[sel as usize])? {
            Op::Slice { a, lo, om: 1, .. } => Some((*a, *lo)),
            _ => None,
        };
        let mut absorbed = vec![false; ops.len()];
        let mut fused: Vec<Option<(Option<Op>, Op)>> = vec![None; ops.len()];
        for r in (0..ops.len()).rev() {
            let Op::Mux2 { sel, out, om, .. } = ops[r] else {
                continue;
            };
            let Some((base, _)) = bit_of(sel).filter(|_| !absorbed[r]) else {
                continue;
            };
            // A tree node: (op index, select bit, slot when 0, slot when 1).
            let node = |slot: u32| match ops.get(producer[slot as usize])? {
                &Op::Mux2 {
                    sel, a, b, om: o, ..
                } if o == om => {
                    let (nb, k) = bit_of(sel)?;
                    (nb == base).then_some((producer[slot as usize], k, a, b))
                }
                _ => None,
            };
            let (mut inner, mut lo, mut hi, mut stack) = (Vec::new(), u32::MAX, 0, vec![out]);
            // A 6-bit tree has at most 63 nodes; stop early on anything bigger (or shared).
            while let Some(slot) = stack.pop().filter(|_| inner.len() < 64) {
                if let Some((i, k, a, b)) = node(slot) {
                    inner.push(i);
                    (lo, hi) = (lo.min(k), hi.max(k));
                    stack.extend([a, b]);
                }
            }
            let span = hi - lo + 1;
            if !(2..64).contains(&inner.len()) || span > 6 {
                continue;
            }
            let table: Box<[u32]> = (0..1u64 << span)
                .map(|v| {
                    let mut slot = out;
                    while let Some((_, k, a, b)) = node(slot) {
                        slot = if v >> (k - lo) & 1 == 1 { b } else { a };
                    }
                    slot
                })
                .collect();
            let (idx, slice) = if lo == 0 && width[base as usize] <= span as usize {
                (base, None)
            } else {
                let idx = self.slots.len() as u32;
                self.slots.push(0);
                self.init.push(0);
                let om = mask(span as usize);
                (
                    idx,
                    Some(Op::Slice {
                        a: base,
                        lo,
                        out: idx,
                        om,
                    }),
                )
            };
            for i in inner {
                absorbed[i] = true;
            }
            let mux = Op::Mux {
                sel: idx,
                table,
                out,
                om,
            };
            fused[r] = Some((slice, mux));
        }
        ops.into_iter()
            .zip(fused)
            .flat_map(|(op, f)| match f {
                Some((slice, mux)) => [slice, Some(mux)],
                None => [None, Some(op)],
            })
            .flatten()
            .collect()
    }

    /// Walk ops backwards and keep only those whose outputs feed observable names, Dffs,
    /// SRAM writes, or the CPU bus.
    fn eliminate_dead_logic(&self, ops: Vec<Op>) -> Vec<Op> {
        let mut live = vec![false; self.slots.len()];
        let mut mark = |s: u32| live[s as usize] = true;
        self.names.values().for_each(|&s| mark(s));
        for d in &self.dffs {
            [d.d, d.en, d.rst, d.rst_n].into_iter().for_each(&mut mark);
        }
        for w in &self.sram_writes {
            [w.we, w.addr, w.din].into_iter().for_each(&mut mark);
        }
        if let Some(p) = self.bus {
            [
                p.imem_addr,
                p.dmem_addr,
                p.dmem_wdata,
                p.dmem_wmask,
                p.dmem_we,
            ]
            .into_iter()
            .for_each(&mut mark);
        }
        let mut kept: Vec<Op> = Vec::with_capacity(ops.len());
        for mut op in ops.into_iter().rev() {
            let mut used = false;
            op.visit_slots(&mut |s, is_out| used |= is_out && live[*s as usize]);
            if used {
                op.visit_slots(&mut |s, is_out| {
                    if !is_out {
                        live[*s as usize] = true;
                    }
                });
                kept.push(op);
            }
        }
        kept.reverse();
        kept
    }

    /// Drive an input (or inout) port; the value is truncated to the port width. Returns `false`
    /// if there is no such input port.
    pub fn set_input(&mut self, port: &str, value: u64) -> bool {
        match self.inputs.get(port) {
            Some(&(slot, m)) => {
                self.slots[slot as usize] = value & m;
                true
            }
            None => false,
        }
    }

    /// Current value of a port or net by name (e.g. `pc`, `x[5]`). Synthesizer temporaries
    /// (`__…`) aren't readable. A net that is a plain copy of another (`assign imem_addr = pc`)
    /// shares its slot, so after a clock edge a copy of a register reads the register's new
    /// value while other combinational nets still show pre-edge values until the next settle.
    pub fn get(&self, net_or_port: &str) -> Option<u64> {
        self.names.get(net_or_port).map(|&s| self.slots[s as usize])
    }

    pub fn cycle(&self) -> u64 {
        self.cycle
    }

    /// Settle combinational logic: one pass over the levelized ops. In CPU mode the bus inputs
    /// keep their last values (no bus is attached).
    pub fn eval(&mut self) {
        #[cfg(feature = "jit")]
        if let Some(jit) = &self.jit {
            let slots = &mut self.slots;
            with_mem_ptrs(&mut self.mems, |ptrs| jit.eval(slots, ptrs));
            return;
        }
        self.settle::<dyn MemoryBus>(None);
    }

    /// Clock the CPU for up to `cycles` cycles against `bus`; returns the cycles run, stopping
    /// early once `bus.halted()`. Each cycle settles once (fetch and load included), stores if
    /// `dmem_we`, commits the edge, then `bus.tick()`. Combinational nets read through
    /// [`get`](Self::get) afterwards are from before the last edge, except plain copies of a
    /// register (e.g. `imem_addr = pc`), which show its new value. Returns 0 unless the sim
    /// came from [`compile_cpu`](Self::compile_cpu).
    pub fn run_cpu<B: MemoryBus>(&mut self, bus: &mut B, cycles: u64) -> u64 {
        let Some(p) = self.bus else {
            return 0;
        };
        #[cfg(feature = "jit")]
        if let Some(jit) = &self.jit {
            if cycles == 0 || bus.halted().is_some() {
                return 0;
            }
            let slots = &mut self.slots;
            let ran = with_mem_ptrs(&mut self.mems, |ptrs| jit.run_cpu(slots, ptrs, bus, cycles));
            self.cycle += ran;
            return ran;
        }
        for n in 0..cycles {
            if bus.halted().is_some() {
                return n;
            }
            self.settle(Some(&mut *bus));
            let s = &self.slots;
            if s[p.dmem_we as usize] & 1 == 1 {
                bus.write32(
                    s[p.dmem_addr as usize] as u32 & !3,
                    s[p.dmem_wdata as usize] as u32,
                    s[p.dmem_wmask as usize] as u8,
                );
            }
            self.commit();
            bus.tick();
        }
        cycles
    }

    /// Back to power-on state (Dff reset values, SRAM zeroed), then 2 cycles with `rst = 1`.
    /// No bus is attached during reset: fetches and loads read 0 and stores are dropped.
    pub fn reset_cpu(&mut self) {
        self.slots.copy_from_slice(&self.init);
        for m in &mut self.mems {
            m.fill(0);
        }
        self.set_input("rst", 1);
        for _ in 0..2 {
            self.tick();
        }
        self.set_input("rst", 0);
        self.eval();
        self.cycle = 0;
    }

    fn settle<B: MemoryBus + ?Sized>(&mut self, mut bus: Option<&mut B>) {
        let s = &mut self.slots;
        let n = s.len();
        // Every slot read or written below (`v!` and the table/part lookups) is an index that
        // `check_slots` proved `< slots.len()` when the sim was built; `slots` never changes
        // length afterwards, so the bounds checks would never fire.
        macro_rules! v {
            ($i:expr) => {
                *{
                    let i = *$i as usize;
                    debug_assert!(i < n);
                    // SAFETY: see above.
                    unsafe { s.get_unchecked_mut(i) }
                }
            };
        }
        for op in &self.ops {
            match op {
                Op::Buf { a, out, om } => v!(out) = v!(a) & om,
                Op::Not { a, out, om } => v!(out) = !v!(a) & om,
                Op::And { a, b, out, om } => v!(out) = v!(a) & v!(b) & om,
                Op::Or { a, b, out, om } => v!(out) = (v!(a) | v!(b)) & om,
                Op::Xor { a, b, out, om } => v!(out) = (v!(a) ^ v!(b)) & om,
                Op::Nand { a, b, out, om } => v!(out) = !(v!(a) & v!(b)) & om,
                Op::Nor { a, b, out, om } => v!(out) = !(v!(a) | v!(b)) & om,
                Op::Xnor { a, b, out, om } => v!(out) = !(v!(a) ^ v!(b)) & om,
                Op::TriBuf {
                    a,
                    en,
                    out,
                    om,
                    off,
                } => {
                    v!(out) = if v!(en) & 1 == 1 { v!(a) & om } else { *off };
                }
                Op::Mux2 { sel, a, b, out, om } => {
                    // Branch-free (the select is data, so a branch would mispredict): `x` is
                    // `a` or `b` for a 0/1 select. The compare then pins `pick` to exactly `a`
                    // or `b` (both checked by `check_slots`) whatever the select holds. Masking
                    // the select instead measured ~25% slower on the reference CPU.
                    let x = *a ^ ((*a ^ *b) & (v!(sel) as u32).wrapping_neg());
                    let pick = if x == *a { *a } else { *b };
                    v!(out) = v!(&pick) & om;
                }
                Op::Mux {
                    sel,
                    table,
                    out,
                    om,
                } => {
                    let i = v!(sel);
                    v!(out) = if i < table.len() as u64 {
                        v!(&table[i as usize]) & om
                    } else {
                        0
                    };
                }
                Op::Add {
                    a,
                    b,
                    cin,
                    w,
                    out,
                    om,
                    cout,
                } => {
                    let m = mask(*w as usize) as u128;
                    let sum = (v!(a) as u128 & m) + (v!(b) as u128 & m) + (v!(cin) & 1) as u128;
                    v!(out) = sum as u64 & om;
                    v!(cout) = (sum >> *w) as u64 & 1;
                }
                Op::Add2 { a, b, out, om } => v!(out) = v!(a).wrapping_add(v!(b)) & om,
                Op::Sub { a, b, out, om } => v!(out) = v!(a).wrapping_sub(v!(b)) & om,
                Op::Mul { a, b, out, om } => v!(out) = v!(a).wrapping_mul(v!(b)) & om,
                Op::DivRem {
                    a,
                    b,
                    w,
                    signed,
                    div,
                    out,
                    om,
                } => {
                    v!(out) = div_rem(v!(a), v!(b), *w, *signed, *div) & om;
                }
                Op::Shl { a, b, w, out, om } => {
                    let sh = v!(b);
                    v!(out) = if sh < *w as u64 {
                        (v!(a) << sh) & om
                    } else {
                        0
                    };
                }
                Op::Shr {
                    a,
                    b,
                    w,
                    m,
                    out,
                    om,
                } => {
                    let sh = v!(b);
                    v!(out) = if sh < *w as u64 {
                        ((v!(a) & m) >> sh) & om
                    } else {
                        0
                    };
                }
                Op::Sar { a, b, w, out, om } => {
                    let sh = v!(b).min(63);
                    v!(out) = (sx(v!(a), *w) >> sh) as u64 & om;
                }
                Op::Eq { a, b, m, out } => v!(out) = u64::from((v!(a) & m) == (v!(b) & m)),
                Op::Lt { a, b, w, out } => v!(out) = u64::from(sx(v!(a), *w) < sx(v!(b), *w)),
                Op::Ltu { a, b, m, out } => v!(out) = u64::from((v!(a) & m) < (v!(b) & m)),
                Op::Slice { a, lo, out, om } => v!(out) = (v!(a) >> lo) & om,
                Op::Concat { parts, out, om } => {
                    let mut acc = 0;
                    for (p, mul) in parts.iter() {
                        acc |= v!(p).wrapping_mul(*mul);
                    }
                    v!(out) = acc & om;
                }
                Op::Rom {
                    addr,
                    data,
                    out,
                    om,
                } => {
                    v!(out) = usize::try_from(v!(addr))
                        .ok()
                        .and_then(|i| data.get(i))
                        .map_or(0, |&d| d & om);
                }
                Op::SramRead { addr, mem, out, om } => {
                    let mem = &self.mems[*mem as usize];
                    v!(out) = mem[(v!(addr) % mem.len() as u64) as usize] & om;
                }
                Op::Latch { en, d, out, om } => {
                    if v!(en) & 1 == 1 {
                        v!(out) = v!(d) & om;
                    }
                }
                Op::AsyncReset {
                    rst,
                    rst_n,
                    q,
                    value,
                } => {
                    if v!(rst) & 1 == 1 || v!(rst_n) & 1 == 0 {
                        v!(q) = *value;
                    }
                }
                Op::Qn { q, out, om } => v!(out) = !v!(q) & om,
                Op::BusRead { addr, out } => {
                    if let Some(bus) = bus.as_deref_mut() {
                        v!(out) = u64::from(bus.read32(v!(addr) as u32 & !3));
                    }
                }
            }
        }
    }

    /// Settle, then clock every Dff and SRAM once (all sample before any commits). Register
    /// outputs change immediately; logic fed by them updates on the next [`eval`](Self::eval).
    pub fn tick(&mut self) {
        self.eval();
        self.commit();
    }

    /// The clock edge on already-settled values.
    fn commit(&mut self) {
        #[cfg(feature = "jit")]
        if let Some(jit) = &self.jit {
            let slots = &mut self.slots;
            with_mem_ptrs(&mut self.mems, |ptrs| jit.commit(slots, ptrs));
            self.cycle += 1;
            return;
        }
        let s = &self.slots;
        for w in &self.sram_writes {
            if s[w.we as usize] & 1 == 1 {
                let mem = &mut self.mems[w.mem as usize];
                let i = (s[w.addr as usize] % mem.len() as u64) as usize;
                mem[i] = s[w.din as usize] & w.wm;
            }
        }
        for (d, next) in self.dffs.iter().zip(&mut self.dff_next) {
            *next = if reset_asserted(s, d.rst, d.rst_n) {
                d.reset
            } else if s[d.en as usize] & 1 == 1 {
                s[d.d as usize] & d.om
            } else {
                s[d.q as usize]
            };
        }
        for (d, &next) in self.dffs.iter().zip(&self.dff_next) {
            self.slots[d.q as usize] = next;
        }
        self.cycle += 1;
    }
}

/// An op plus the slots it reads and writes, before levelization.
struct Pending {
    op: Op,
    ins: Vec<u32>,
    outs: Vec<u32>,
}

struct Builder<'a> {
    netlist: &'a Netlist,
    slots: Vec<u64>,
    pending: Vec<Pending>,
    dffs: Vec<DffCommit>,
    sram_writes: Vec<SramWrite>,
    mems: Vec<Vec<u64>>,
}

impl<'a> Builder<'a> {
    fn new(netlist: &'a Netlist) -> Self {
        let mut slots = vec![0, 1, 0];
        // Undriven nets resolve to their pull (Z without a lone pull-up reads 0).
        slots.extend(netlist.nets.iter().map(|n| {
            if n.pullup && !n.pulldown {
                mask(n.width)
            } else {
                0
            }
        }));
        Self {
            netlist,
            slots,
            pending: Vec::new(),
            dffs: Vec::new(),
            sram_writes: Vec::new(),
            mems: Vec::new(),
        }
    }

    /// Slot and width of a net (out-of-range ids have neither).
    fn net(&self, id: NetId) -> Option<(u32, usize)> {
        self.netlist
            .nets
            .get(id.0 as usize)
            .map(|n| (id.0 + FIRST_NET, n.width.max(1)))
    }

    /// Width of the net in `slot` (the constant slots are 1 bit).
    fn slot_width(&self, slot: u32) -> usize {
        slot.checked_sub(FIRST_NET)
            .and_then(|i| self.netlist.nets.get(i as usize))
            .map_or(1, |n| n.width.max(1))
    }

    /// First input pin present among `names` (the engine's `read_pin_val` fallback order).
    fn pin(&self, cell: &Cell, names: &[&str]) -> Option<u32> {
        let id = names.iter().find_map(|n| cell.inputs.get(*n))?;
        self.net(*id).map(|(s, _)| s)
    }

    fn nth_input(&self, cell: &Cell, n: usize) -> Option<u32> {
        cell.inputs
            .values()
            .nth(n)
            .and_then(|&id| self.net(id))
            .map(|(s, _)| s)
    }

    fn get_a(&self, cell: &Cell) -> u32 {
        self.pin(cell, &["a", "in", "in0", "d0", "x"])
            .or_else(|| self.nth_input(cell, 0))
            .unwrap_or(ZERO)
    }

    fn get_b(&self, cell: &Cell) -> u32 {
        self.pin(cell, &["b", "in1", "d1", "y"])
            .or_else(|| self.nth_input(cell, 1))
            .unwrap_or(ZERO)
    }

    /// First output pin present among `names`, else the first output; with its net width.
    fn out(&self, cell: &Cell, names: &[&str]) -> Option<(u32, usize)> {
        let id = names
            .iter()
            .find_map(|n| cell.outputs.get(*n))
            .or_else(|| cell.outputs.values().next())?;
        self.net(*id)
    }

    fn push(&mut self, op: Op, ins: &[u32], outs: &[u32]) {
        self.pending.push(Pending {
            op,
            ins: ins.to_vec(),
            outs: outs.to_vec(),
        });
    }

    fn cell(&mut self, cell: &Cell) {
        let w = cell.width.max(1);
        let single = self.out(cell, &["y", "out", "q"]);
        // Output slot and mask for a single-output cell whose result is `vw` bits wide.
        let so = |vw: usize| single.map(|(o, nw)| (o, mask(vw.min(nw))));
        let (a, b) = (self.get_a(cell), self.get_b(cell));
        let bin = |f: fn(u32, u32, u32, u64) -> Op| so(w).map(|(out, om)| (f(a, b, out, om), out));
        let bitwise = match cell.kind {
            CellKind::And => bin(|a, b, out, om| Op::And { a, b, out, om }),
            CellKind::Or => bin(|a, b, out, om| Op::Or { a, b, out, om }),
            CellKind::Xor => bin(|a, b, out, om| Op::Xor { a, b, out, om }),
            CellKind::Nand => bin(|a, b, out, om| Op::Nand { a, b, out, om }),
            CellKind::Nor => bin(|a, b, out, om| Op::Nor { a, b, out, om }),
            CellKind::Xnor => bin(|a, b, out, om| Op::Xnor { a, b, out, om }),
            CellKind::Sub => bin(|a, b, out, om| Op::Sub { a, b, out, om }),
            CellKind::Mul => bin(|a, b, out, om| Op::Mul { a, b, out, om }),
            _ => None,
        };
        if let Some((op, out)) = bitwise {
            return self.push(op, &[a, b], &[out]);
        }
        let w32 = w as u32;
        match &cell.kind {
            CellKind::Const(v) => {
                if let Some((out, om)) = so(w) {
                    self.slots[out as usize] = two_state(v) & om;
                }
            }
            CellKind::Not | CellKind::Buf => {
                if let Some((out, om)) = so(w) {
                    let op = if cell.kind == CellKind::Not {
                        Op::Not { a, out, om }
                    } else {
                        Op::Buf { a, out, om }
                    };
                    self.push(op, &[a], &[out]);
                }
            }
            CellKind::TriBuf => {
                if let Some((out, om)) = so(w) {
                    let en = self.pin(cell, &["en", "oe", "e"]).unwrap_or(ZERO);
                    let net = &self.netlist.nets[(out - FIRST_NET) as usize];
                    let off = if net.pullup && !net.pulldown { om } else { 0 };
                    self.push(
                        Op::TriBuf {
                            a,
                            en,
                            out,
                            om,
                            off,
                        },
                        &[a, en],
                        &[out],
                    );
                }
            }
            CellKind::Mux { .. } => {
                if let Some((out, om)) = so(w) {
                    let sel = self.pin(cell, &["sel", "s"]).unwrap_or(ZERO);
                    // ponytail: select values above 65535 read 0 even if a `d{n}` pin exists.
                    let max = cell
                        .inputs
                        .keys()
                        .filter_map(|k| {
                            k.strip_prefix('d')
                                .or_else(|| k.strip_prefix("in"))?
                                .parse::<usize>()
                                .ok()
                        })
                        .filter(|&n| n < 1 << 16)
                        .max()
                        .unwrap_or(0);
                    let table: Box<[u32]> = (0..=max.max(1))
                        .map(|i| {
                            self.pin(cell, &[format!("d{i}").as_str(), format!("in{i}").as_str()])
                                .unwrap_or(match i {
                                    0 => a,
                                    1 => b,
                                    _ => ZERO,
                                })
                        })
                        .collect();
                    let mut ins = table.to_vec();
                    ins.push(sel);
                    let op = match *table {
                        [a, b] if self.slot_width(sel) == 1 => Op::Mux2 { sel, a, b, out, om },
                        _ => Op::Mux {
                            sel,
                            table,
                            out,
                            om,
                        },
                    };
                    self.push(op, &ins, &[out]);
                }
            }
            CellKind::Add => {
                if let Some((out, nw)) = self.out(cell, &["sum", "y", "out"]) {
                    let cin = self.pin(cell, &["cin", "ci", "c_in"]).unwrap_or(ZERO);
                    let cout = ["cout", "co", "c_out"]
                        .iter()
                        .find_map(|n| cell.outputs.get(*n))
                        .and_then(|&id| self.net(id))
                        .map_or(SINK, |(s, _)| s);
                    let om = mask(w.min(nw));
                    let op = if cin == ZERO && cout == SINK {
                        Op::Add2 { a, b, out, om }
                    } else {
                        Op::Add {
                            a,
                            b,
                            cin,
                            w: w32,
                            out,
                            om,
                            cout,
                        }
                    };
                    self.push(op, &[a, b, cin], &[out, cout]);
                }
            }
            CellKind::Div | CellKind::DivU | CellKind::Rem | CellKind::RemU => {
                if let Some((out, om)) = so(w) {
                    let signed = matches!(cell.kind, CellKind::Div | CellKind::Rem);
                    let div = matches!(cell.kind, CellKind::Div | CellKind::DivU);
                    self.push(
                        Op::DivRem {
                            a,
                            b,
                            w: w32,
                            signed,
                            div,
                            out,
                            om,
                        },
                        &[a, b],
                        &[out],
                    );
                }
            }
            CellKind::Shl | CellKind::Shr | CellKind::Sar => {
                if let Some((out, om)) = so(w) {
                    let op = match cell.kind {
                        CellKind::Shl => Op::Shl {
                            a,
                            b,
                            w: w32,
                            out,
                            om,
                        },
                        CellKind::Shr => Op::Shr {
                            a,
                            b,
                            w: w32,
                            m: mask(w),
                            out,
                            om,
                        },
                        _ => Op::Sar {
                            a,
                            b,
                            w: w32,
                            out,
                            om,
                        },
                    };
                    self.push(op, &[a, b], &[out]);
                }
            }
            CellKind::Eq | CellKind::Lt | CellKind::Ltu => {
                if let Some((out, _)) = single {
                    let op = match cell.kind {
                        CellKind::Eq => Op::Eq {
                            a,
                            b,
                            m: mask(w),
                            out,
                        },
                        CellKind::Lt => Op::Lt { a, b, w: w32, out },
                        _ => Op::Ltu {
                            a,
                            b,
                            m: mask(w),
                            out,
                        },
                    };
                    self.push(op, &[a, b], &[out]);
                }
            }
            CellKind::Split { ranges } => {
                for (i, &(msb, lsb)) in ranges.iter().enumerate() {
                    let id = cell
                        .outputs
                        .get(&format!("out{i}"))
                        .or_else(|| cell.outputs.get(&format!("y{i}")))
                        .or_else(|| cell.outputs.values().nth(i));
                    if let Some((out, nw)) = id.and_then(|&id| self.net(id)) {
                        let (hi, lo) = (msb.max(lsb), msb.min(lsb));
                        let om = mask((hi - lo + 1).min(nw));
                        // Bits past 63 are always 0.
                        match u32::try_from(lo) {
                            Ok(lo) if lo < 64 => {
                                self.push(Op::Slice { a, lo, out, om }, &[a], &[out])
                            }
                            _ => self.push(Op::Buf { a: ZERO, out, om }, &[ZERO], &[out]),
                        }
                    }
                }
            }
            CellKind::Concat => {
                let ids: Vec<NetId> = match (cell.inputs.get("hi"), cell.inputs.get("lo")) {
                    (Some(&hi), Some(&lo)) => vec![hi, lo],
                    _ => cell.inputs.values().copied().collect(),
                };
                let mut parts: Vec<(u32, u64)> = Vec::new();
                let mut shift = 0;
                for (slot, nw) in ids.iter().rev().filter_map(|&id| self.net(id)) {
                    if shift < 64 {
                        match parts.iter_mut().find(|p| p.0 == slot) {
                            Some(p) => p.1 = p.1.wrapping_add(1 << shift),
                            None => parts.push((slot, 1 << shift)),
                        }
                    }
                    shift += nw;
                }
                if let Some((out, om)) = so(shift) {
                    let ins: Vec<u32> = parts.iter().map(|p| p.0).collect();
                    self.push(
                        Op::Concat {
                            parts: parts.into(),
                            out,
                            om,
                        },
                        &ins,
                        &[out],
                    );
                }
            }
            CellKind::Rom { width, data } => {
                if let Some((out, om)) = so((*width).max(1)) {
                    let addr = self.pin(cell, &["addr", "a"]).unwrap_or(ZERO);
                    self.push(
                        Op::Rom {
                            addr,
                            data: data.clone().into(),
                            out,
                            om,
                        },
                        &[addr],
                        &[out],
                    );
                }
            }
            CellKind::Dlatch => {
                if let Some((out, om)) = self.out(cell, &["q"]).map(|(o, nw)| (o, mask(w.min(nw))))
                {
                    let en = self.pin(cell, &["en", "e", "g", "clk"]).unwrap_or(ZERO);
                    let d = self.pin(cell, &["d", "in", "a"]).unwrap_or(ZERO);
                    self.slots[out as usize] = 0;
                    self.push(Op::Latch { en, d, out, om }, &[en, d], &[out]);
                }
            }
            CellKind::Dff {
                async_reset,
                reset_value,
            } => {
                let Some((q, nw)) = self.out(cell, &["q"]) else {
                    return;
                };
                let om = mask(w.min(nw));
                let reset = two_state(reset_value) & om;
                let rst = self.pin(cell, &["rst", "reset"]).unwrap_or(ZERO);
                let rst_n = self.pin(cell, &["rst_n", "reset_n"]).unwrap_or(ONE);
                self.slots[q as usize] = reset;
                if *async_reset {
                    self.push(
                        Op::AsyncReset {
                            rst,
                            rst_n,
                            q,
                            value: reset,
                        },
                        &[rst, rst_n],
                        &[q],
                    );
                }
                let qn = ["q_n", "qn"]
                    .iter()
                    .find_map(|n| cell.outputs.get(*n))
                    .and_then(|&id| self.net(id));
                if let Some((out, qnw)) = qn.filter(|&(o, _)| o != q) {
                    self.push(
                        Op::Qn {
                            q,
                            out,
                            om: mask(w.min(qnw)),
                        },
                        &[q],
                        &[out],
                    );
                }
                let d = self.pin(cell, &["d", "in", "a"]).unwrap_or(ZERO);
                let en = self.pin(cell, &["en", "ce"]).unwrap_or(ONE);
                self.dffs.push(DffCommit {
                    d,
                    en,
                    rst,
                    rst_n,
                    q,
                    om,
                    reset,
                });
            }
            CellKind::Sram { depth, width } => {
                let mem = self.mems.len() as u32;
                self.mems.push(vec![0; (*depth).max(1)]);
                let wm = mask((*width).max(1));
                if let Some((out, nw)) = self.out(cell, &["dout", "q", "rdata"]) {
                    let addr = self.pin(cell, &["addr", "raddr", "a"]).unwrap_or(ZERO);
                    self.push(
                        Op::SramRead {
                            addr,
                            mem,
                            out,
                            om: wm & mask(nw),
                        },
                        &[addr],
                        &[out],
                    );
                }
                if let (Some(we), Some(addr)) = (
                    self.pin(cell, &["we", "wen", "wr_en"]),
                    self.pin(cell, &["addr", "waddr", "a"]),
                ) {
                    let din = self.pin(cell, &["din", "d", "wdata"]).unwrap_or(ZERO);
                    self.sram_writes.push(SramWrite {
                        we,
                        addr,
                        din,
                        mem,
                        wm,
                    });
                }
            }
            // Pulls are already folded into the nets' initial values; unsupported kinds were
            // rejected before building.
            _ => {}
        }
    }

    /// Order ops so every op runs after the producers of its inputs (Kahn's algorithm).
    fn levelize(&mut self) -> Result<Vec<Op>, Vec<Diagnostic>> {
        let n = self.pending.len();
        let mut producer = vec![usize::MAX; self.slots.len()];
        for (i, p) in self.pending.iter().enumerate() {
            for &o in p.outs.iter().filter(|&&o| o >= FIRST_NET) {
                producer[o as usize] = i;
            }
        }
        let mut indeg = vec![0usize; n];
        let mut users = vec![Vec::new(); n];
        for (i, p) in self.pending.iter().enumerate() {
            for &x in &p.ins {
                let src = producer[x as usize];
                if src != usize::MAX {
                    users[src].push(i);
                    indeg[i] += 1;
                }
            }
        }
        let mut queue: VecDeque<usize> = (0..n).filter(|&i| indeg[i] == 0).collect();
        let mut order = Vec::with_capacity(n);
        while let Some(i) = queue.pop_front() {
            order.push(i);
            for &u in &users[i] {
                indeg[u] -= 1;
                if indeg[u] == 0 {
                    queue.push_back(u);
                }
            }
        }
        if order.len() < n {
            let names = self.find_cycle_nets(&indeg, &producer);
            let msg = if names.is_empty() {
                "combinational loop detected".to_string()
            } else {
                format!(
                    "combinational loop through {}",
                    names
                        .iter()
                        .map(|n| format!("`{n}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            return Err(vec![
                err("TURBO-E1", msg).with_hint("Break the loop with a register (Dff)."),
            ]);
        }
        let mut pending: Vec<Option<Op>> = std::mem::take(&mut self.pending)
            .into_iter()
            .map(|p| Some(p.op))
            .collect();
        Ok(order
            .into_iter()
            .filter_map(|i| pending[i].take())
            .collect())
    }

    /// Walk backwards through unscheduled ops (`indeg > 0`) to isolate an elementary cycle,
    /// returning the net names on that cycle rather than downstream dependents.
    fn find_cycle_nets(&self, indeg: &[usize], producer: &[usize]) -> Vec<&str> {
        let Some(mut cur) = (0..self.pending.len()).find(|&i| indeg[i] > 0) else {
            return Vec::new();
        };
        let mut pos: HashMap<usize, usize> = HashMap::new();
        let mut path: Vec<(usize, u32)> = Vec::new();
        let cycle_start = loop {
            if let Some(&idx) = pos.get(&cur) {
                break idx;
            }
            pos.insert(cur, path.len());
            let next = self.pending[cur]
                .ins
                .iter()
                .copied()
                .find_map(|x| {
                    let src = producer[x as usize];
                    (src != usize::MAX && indeg[src] > 0).then_some((src, x))
                });
            let Some((src, slot)) = next else {
                break 0;
            };
            path.push((cur, slot));
            cur = src;
        };
        let mut all_names: Vec<&str> = Vec::new();
        let mut seen = HashSet::new();
        for &(_, slot) in &path[cycle_start..] {
            if let Some(idx) = slot.checked_sub(FIRST_NET)
                && let Some(net) = self.netlist.nets.get(idx as usize)
            {
                let name = net.name.as_str();
                if seen.insert(name) {
                    all_names.push(name);
                }
            }
        }
        let named: Vec<&str> = all_names
            .iter()
            .copied()
            .filter(|n| !n.starts_with("__"))
            .collect();
        let mut out = if named.is_empty() { all_names } else { named };
        out.truncate(5);
        out
    }
}

/// Flatten [`CellKind::CustomInst`] cells by inlining each referenced component's netlist
/// against `library`. Preserves top-level `ports`, `port_nets`, and original net indices.
fn flatten_custom_insts<'a>(
    netlist: &'a Netlist,
    library: &ComponentLibrary,
) -> Result<Cow<'a, Netlist>, Vec<Diagnostic>> {
    if !netlist
        .cells
        .iter()
        .any(|c| matches!(c.kind, CellKind::CustomInst { .. }))
    {
        return Ok(Cow::Borrowed(netlist));
    }
    let mut visiting = Vec::new();
    flatten_inner(netlist, library, &mut visiting).map(Cow::Owned)
}

fn flatten_inner(
    netlist: &Netlist,
    library: &ComponentLibrary,
    visiting: &mut Vec<(String, u32)>,
) -> Result<Netlist, Vec<Diagnostic>> {
    let mut flat = Netlist {
        module_name: netlist.module_name.clone(),
        ports: netlist.ports.clone(),
        nets: netlist.nets.clone(),
        port_nets: netlist.port_nets.clone(),
        cells: Vec::new(),
    };
    let mut used_names: HashSet<String> = netlist.cells.iter().map(|c| c.name.clone()).collect();
    let mut errs = Vec::new();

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

        let Some(def) = library.get_by_id(component_id, *version) else {
            errs.push(err(
                "TURBO-E3",
                format!(
                    "cell `{}` ({:?}) isn't supported by turbo",
                    cell.name, cell.kind
                ),
            ));
            continue;
        };
        let key = (component_id.clone(), *version);
        if visiting.contains(&key) {
            errs.push(err(
                "TURBO-E3",
                format!(
                    "recursive custom component `{}@v{}` on cell `{}`",
                    component_id, version, cell.name
                ),
            ));
            continue;
        }

        visiting.push(key);
        let sub = match flatten_inner(&def.netlist, library, visiting) {
            Ok(s) => s,
            Err(mut sub_errs) => {
                visiting.pop();
                errs.append(&mut sub_errs);
                continue;
            }
        };
        visiting.pop();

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
            let remap_map = |m: &std::collections::BTreeMap<String, NetId>| {
                m.iter()
                    .filter_map(|(k, &v)| sub_net_map.get(v.0 as usize).map(|&n| (k.clone(), n)))
                    .collect()
            };
            flat.add_cell(
                format!("{prefix}/{}", sub_cell.name),
                sub_cell.kind.clone(),
                sub_cell.width,
                remap_map(&sub_cell.inputs),
                remap_map(&sub_cell.outputs),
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
                || (matches!(port.dir, PortDir::InOut) && !sub_driven[sub_net.0 as usize]);
            let drive_out = matches!(port.dir, PortDir::Output)
                || (matches!(port.dir, PortDir::InOut) && sub_driven[sub_net.0 as usize]);
            if drive_in && let Some(&parent_in) = cell.inputs.get(&port.name) {
                flat.add_cell(
                    format!("{prefix}/__in_{}", port.name),
                    CellKind::Buf,
                    w,
                    std::collections::BTreeMap::from([("a".into(), parent_in)]),
                    std::collections::BTreeMap::from([("y".into(), mapped_sub)]),
                );
            }
            if drive_out && let Some(&parent_out) = cell.outputs.get(&port.name) {
                flat.add_cell(
                    format!("{prefix}/__out_{}", port.name),
                    CellKind::Buf,
                    w,
                    std::collections::BTreeMap::from([("a".into(), mapped_sub)]),
                    std::collections::BTreeMap::from([("y".into(), parent_out)]),
                );
            }
        }
    }

    if errs.is_empty() {
        Ok(flat)
    } else {
        Err(errs)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{DoomMachine, MemoryBus, SimEngine};
    use bitlevel_core::{CellKind, LogicVec, NetId, PortDef, PortDir};

    fn synth(src: &str) -> Netlist {
        let opts = bitlevel_hdl::SynthOptions {
            lower_arithmetic_to_gates: false,
            run_linter: false,
        };
        let res = bitlevel_hdl::synthesize_verilog_with_options("", src, opts);
        res.netlist
            .unwrap_or_else(|| panic!("synthesis failed: {:?}", res.diagnostics))
    }

    /// A "CPU" that stores each instruction word to the console until it fetches a 0, then
    /// stores 0 to the halt port. The store data comes straight from `imem_data`, so it only
    /// works if the fetch is scheduled before the store logic in the same cycle.
    pub(crate) fn tiny_cpu() -> Netlist {
        synth(
            r#"
            module tiny(input clk, input rst, input [31:0] imem_data, input [31:0] dmem_rdata,
                        output [31:0] imem_addr, output [31:0] dmem_addr,
                        output [31:0] dmem_wdata, output [3:0] dmem_wmask, output dmem_we);
                reg [31:0] pc;
                always @(posedge clk) begin
                    if (rst) pc <= 32'd0;
                    else pc <= pc + 32'd4;
                end
                assign imem_addr = pc;
                assign dmem_we = 1'b1;
                assign dmem_addr = (imem_data == 32'd0) ? 32'h30000014 : 32'h30000000;
                assign dmem_wdata = imem_data;
                assign dmem_wmask = 4'hF;
            endmodule
            "#,
        )
    }

    /// `Mux2` must read `a` or `b` even if its select slot holds more than one bit (which the
    /// public API never stores), so its unchecked read stays on a checked slot.
    #[test]
    fn mux2_reads_only_its_inputs_whatever_the_select() {
        let nl = synth(
            "module m(input s, input [7:0] a, input [7:0] p, input [7:0] q, input [7:0] b,
                      output [7:0] y, output [7:0] z);
                 assign y = s ? b : a;
                 assign z = p ^ q;
             endmodule",
        );
        let mut sim = TurboSim::compile(&nl).unwrap_or_else(|d| panic!("{d:?}"));
        let sel = sim
            .ops
            .iter()
            .find_map(|op| match op {
                Op::Mux2 { sel, .. } => Some(*sel),
                _ => None,
            })
            .expect("a Mux2");
        // `a` and `b` sit 3 slots apart, so an unmasked select would pick `p` or `q` (0x33).
        for (port, v) in [("a", 0x11), ("b", 0x22), ("p", 0x33), ("q", 0x33)] {
            assert!(sim.set_input(port, v));
        }
        for (raw, want) in [(0, 0x11), (1, 0x22)] {
            sim.slots[sel as usize] = raw;
            sim.eval();
            assert_eq!(sim.get("y"), Some(want), "select {raw}");
        }
        for raw in [2, 3, 0xFFFF_FFFE, u64::MAX - 1] {
            sim.slots[sel as usize] = raw;
            sim.eval();
            let y = sim.get("y");
            assert!(
                y == Some(0x11) || y == Some(0x22),
                "select {raw:#x} read {y:?}"
            );
        }
    }

    #[test]
    fn out_of_range_slots_are_rejected() {
        let mut ops = vec![Op::Buf {
            a: FIRST_NET,
            out: FIRST_NET + 1,
            om: 1,
        }];
        assert!(check_slots(&mut ops, FIRST_NET as usize + 2).is_ok());
        let errs = check_slots(&mut ops, FIRST_NET as usize + 1).expect_err("slot past the end");
        assert_eq!(errs[0].code, "TURBO-E6");
    }

    /// A register-file read (a tree of 2-way muxes on the bits of `sel`) becomes one table
    /// lookup, the `Buf` behind `y_copy` becomes an alias, and both still match the engine.
    #[test]
    fn mux_tree_fuses_and_named_nets_stay_readable() {
        let nl = synth(
            r#"
            module rf(input clk, input [2:0] sel, input [7:0] d, input we,
                      output [7:0] y, output [7:0] y2);
                reg [7:0] r [0:7];
                wire [7:0] y_copy = r[sel];
                always @(posedge clk) if (we) r[sel] <= d;
                assign y = y_copy;
                assign y2 = r[sel ^ 3'd5];
            endmodule
            "#,
        );
        let sim = TurboSim::compile(&nl).unwrap_or_else(|d| panic!("{d:?}"));
        let tables = sim
            .ops
            .iter()
            .filter(|op| matches!(op, Op::Mux { table, .. } if table.len() == 8))
            .count();
        assert_eq!(tables, 2, "{:#?}", sim.ops);
        assert!(!sim.ops.iter().any(|op| matches!(op, Op::Buf { .. })));
        assert!(sim.get("y_copy").is_some() && sim.get("r[5]").is_some());
        assert!(assert_matches_engine(&nl, 200, 7) > 100);
    }

    #[test]
    fn bus_ports_are_checked() {
        let nl = synth(
            r#"
            module bad(input clk, input rst, input [31:0] imem_data, input [31:0] dmem_rdata,
                       output [7:0] imem_addr, output [31:0] dmem_addr,
                       output [31:0] dmem_wdata, output dmem_we);
                assign imem_addr = 8'd0;
                assign dmem_addr = dmem_rdata;
                assign dmem_wdata = imem_data;
                assign dmem_we = rst;
            endmodule
            "#,
        );
        let errs = TurboSim::compile_cpu(&nl).expect_err("bad ports must be rejected");
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert_eq!(errs[0].code, "TURBO-E10");
        assert!(
            errs[0].message.contains("dmem_wmask"),
            "{}",
            errs[0].message
        );
        assert!(errs[0].message.contains("imem_addr"), "{}", errs[0].message);
    }

    #[test]
    fn turbo_cpu_drives_the_bus() {
        let mut sim = TurboSim::compile_cpu(&tiny_cpu()).unwrap_or_else(|d| panic!("{d:?}"));
        sim.reset_cpu();
        let mut m = DoomMachine::new(&[b'H', 0, 0, 0, b'i', 0, 0, 0, 0, 0, 0, 0]);
        let ran = sim.run_cpu(&mut m, 100);
        assert_eq!(m.console(), "Hi");
        assert_eq!(m.halted(), Some(0));
        assert_eq!(ran, 3, "stops on the cycle that halts");
        assert_eq!(m.cycles(), 3, "one bus tick per cycle");
        assert_eq!(m.unmapped_writes(), 0, "no stores leak out of reset");
    }

    fn cell(
        nl: &mut Netlist,
        kind: CellKind,
        w: usize,
        ins: &[(&str, NetId)],
        outs: &[(&str, NetId)],
    ) {
        let map = |v: &[(&str, NetId)]| v.iter().map(|&(k, n)| (k.to_string(), n)).collect();
        nl.add_cell(format!("c{}", nl.cells.len()), kind, w, map(ins), map(outs));
    }

    fn codes(nl: &Netlist) -> Vec<String> {
        match TurboSim::compile(nl) {
            Ok(_) => Vec::new(),
            Err(d) => d.into_iter().map(|d| d.code).collect(),
        }
    }

    #[test]
    fn rejects_unsupported_netlists() {
        let ring = {
            let mut nl = Netlist::new("ring");
            let (a, b) = (nl.add_net("a", 1), nl.add_net("b", 1));
            cell(&mut nl, CellKind::Not, 1, &[("a", a)], &[("y", b)]);
            cell(&mut nl, CellKind::Not, 1, &[("a", b)], &[("y", a)]);
            nl
        };
        let wide = {
            let mut nl = Netlist::new("wide");
            let a = nl.add_port(PortDef::input("a", 65));
            let y = nl.add_port(PortDef::output("y", 65));
            cell(&mut nl, CellKind::Buf, 65, &[("a", a)], &[("y", y)]);
            nl
        };
        let cpu = {
            let mut nl = Netlist::new("cpu");
            let clk = nl.add_port(PortDef::input("clk", 1));
            let pc = nl.add_port(PortDef::output("pc", 16));
            cell(
                &mut nl,
                CellKind::Bl16Core { pipelined: false },
                16,
                &[("clk", clk)],
                &[("pc", pc)],
            );
            nl
        };
        let custom = {
            let mut nl = Netlist::new("custom");
            let a = nl.add_port(PortDef::input("a", 1));
            let y = nl.add_port(PortDef::output("y", 1));
            let kind = CellKind::CustomInst {
                component_id: "x".into(),
                version: 1,
            };
            cell(&mut nl, kind, 1, &[("a", a)], &[("y", y)]);
            nl
        };
        let pio = {
            let mut nl = Netlist::new("pio");
            let uo = nl.add_port(PortDef::output("uo_out", 8));
            let kind = CellKind::BitPioCore {
                core_index: 0,
                sm_count: 1,
                fifo_depth: 4,
            };
            cell(&mut nl, kind, 8, &[], &[("uo_out", uo)]);
            nl
        };
        let shared_bus = {
            let mut nl = Netlist::new("bus");
            let (a, b, e) = (
                nl.add_port(PortDef::input("a", 1)),
                nl.add_port(PortDef::input("b", 1)),
                nl.add_port(PortDef::input("e", 1)),
            );
            let y = nl.add_port(PortDef::output("y", 1));
            cell(
                &mut nl,
                CellKind::TriBuf,
                1,
                &[("a", a), ("en", e)],
                &[("y", y)],
            );
            cell(
                &mut nl,
                CellKind::TriBuf,
                1,
                &[("a", b), ("en", e)],
                &[("y", y)],
            );
            nl
        };
        let derived_clock = {
            let mut nl = Netlist::new("gated");
            let clk = nl.add_port(PortDef::input("clk", 1));
            let nclk = nl.add_net("nclk", 1);
            let q = nl.add_port(PortDef::output("q", 1));
            cell(&mut nl, CellKind::Not, 1, &[("a", clk)], &[("y", nclk)]);
            let dff = CellKind::Dff {
                async_reset: false,
                reset_value: LogicVec::zeros(1),
            };
            cell(&mut nl, dff, 1, &[("clk", nclk), ("d", q)], &[("q", q)]);
            nl
        };
        for (nl, code) in [
            (ring, "TURBO-E1"),
            (wide, "TURBO-E2"),
            (cpu, "TURBO-E3"),
            (custom, "TURBO-E3"),
            (pio, "TURBO-E3"),
            (shared_bus, "TURBO-E4"),
            (derived_clock, "TURBO-E5"),
        ] {
            let got = codes(&nl);
            assert!(
                got.iter().any(|c| c == code),
                "{}: expected {code}, got {got:?}",
                nl.module_name
            );
            assert!(
                got.iter().all(|c| c.starts_with("TURBO-E")),
                "{}: {got:?}",
                nl.module_name
            );
        }
    }

    /// A register inside a submodule is clocked by the top `clk` through the instance's port.
    #[test]
    fn submodule_registers_run_on_the_top_clock() {
        let src = "module counter(input clk, output [3:0] q);
                     reg [3:0] r; always @(posedge clk) r <= r + 4'd1; assign q = r;
                   endmodule
                   module top(input clk, output [3:0] q);
                     counter c(.clk(clk), .q(q));
                   endmodule";
        let nl = bitlevel_hdl::synthesize_verilog_with_options(
            "top",
            src,
            bitlevel_hdl::SynthOptions {
                lower_arithmetic_to_gates: false,
                run_linter: true,
            },
        )
        .netlist
        .unwrap();
        let mut sim = TurboSim::compile(&nl).unwrap_or_else(|e| panic!("{e:#?}"));
        for _ in 0..3 {
            sim.tick();
        }
        sim.eval();
        assert_eq!(sim.get("q"), Some(3));
    }

    /// Hand-built netlist with cells the Verilog reference ICs don't produce (Sram, Rom, Dlatch,
    /// Dff `q_n`/`en`/async `rst_n`, Split, 4-way Mux, Add `cout`, signed Div/Rem/Sar/Lt).
    #[test]
    fn matches_engine_on_hand_built_cells() {
        let mut nl = Netlist::new("mix");
        let clk = nl.add_port(PortDef::input("clk", 1));
        let a = nl.add_port(PortDef::input("a", 8));
        let b = nl.add_port(PortDef::input("b", 8));
        let sel = nl.add_port(PortDef::input("sel", 2));
        let en = nl.add_port(PortDef::input("en", 1));
        let we = nl.add_port(PortDef::input("we", 1));
        let rst_n = nl.add_port(PortDef::input("rst_n", 1));
        let out = |nl: &mut Netlist, name: &str, w| nl.add_port(PortDef::output(name, w));
        let (sum, c, m, swap) = (
            out(&mut nl, "sum", 8),
            out(&mut nl, "c", 1),
            out(&mut nl, "m", 8),
            out(&mut nl, "swap", 8),
        );
        let (q, r, sar, lt) = (
            out(&mut nl, "q", 8),
            out(&mut nl, "r", 8),
            out(&mut nl, "sar", 8),
            out(&mut nl, "lt", 1),
        );
        let (rom, mem, lat) = (
            out(&mut nl, "rom", 8),
            out(&mut nl, "mem", 8),
            out(&mut nl, "lat", 8),
        );
        let (reg, regn) = (out(&mut nl, "reg", 8), out(&mut nl, "regn", 8));
        let (hi, lo) = (nl.add_net("hi", 4), nl.add_net("lo", 4));

        cell(
            &mut nl,
            CellKind::Add,
            8,
            &[("a", a), ("b", b)],
            &[("sum", sum), ("cout", c)],
        );
        cell(
            &mut nl,
            CellKind::Mux { select_bits: 2 },
            8,
            &[("sel", sel), ("d0", a), ("d1", b), ("d2", sum)],
            &[("y", m)],
        );
        cell(
            &mut nl,
            CellKind::Split {
                ranges: vec![(7, 4), (3, 0)],
            },
            8,
            &[("a", sum)],
            &[("out0", hi), ("out1", lo)],
        );
        cell(
            &mut nl,
            CellKind::Concat,
            8,
            &[("in000", lo), ("in001", hi)],
            &[("y", swap)],
        );
        cell(
            &mut nl,
            CellKind::DivU,
            8,
            &[("a", a), ("b", b)],
            &[("y", q)],
        );
        cell(
            &mut nl,
            CellKind::Rem,
            8,
            &[("a", a), ("b", b)],
            &[("y", r)],
        );
        cell(
            &mut nl,
            CellKind::Sar,
            8,
            &[("a", a), ("b", b)],
            &[("y", sar)],
        );
        cell(
            &mut nl,
            CellKind::Lt,
            8,
            &[("a", a), ("b", b)],
            &[("y", lt)],
        );
        let data = (0..16u64).map(|i| i * 37 + 5).collect();
        cell(
            &mut nl,
            CellKind::Rom { width: 8, data },
            8,
            &[("addr", lo)],
            &[("y", rom)],
        );
        cell(
            &mut nl,
            CellKind::Sram { depth: 4, width: 8 },
            8,
            &[("clk", clk), ("addr", sel), ("we", we), ("din", a)],
            &[("dout", mem)],
        );
        cell(
            &mut nl,
            CellKind::Dlatch,
            8,
            &[("en", en), ("d", b)],
            &[("q", lat)],
        );
        let dff = CellKind::Dff {
            async_reset: true,
            reset_value: LogicVec::from_u64(0x5A, 8),
        };
        cell(
            &mut nl,
            dff,
            8,
            &[("clk", clk), ("d", sum), ("en", en), ("rst_n", rst_n)],
            &[("q", reg), ("q_n", regn)],
        );
        // Sync reset on a plain Dff, a 2-way mux falling back to its `a`/`b` pins, a TriBuf.
        let (sreg, m2, tb) = (
            out(&mut nl, "sreg", 8),
            out(&mut nl, "m2", 8),
            out(&mut nl, "tb", 8),
        );
        cell(
            &mut nl,
            CellKind::TriBuf,
            8,
            &[("a", a), ("en", we)],
            &[("y", tb)],
        );
        let dff = CellKind::Dff {
            async_reset: false,
            reset_value: LogicVec::from_u64(0x33, 8),
        };
        cell(
            &mut nl,
            dff,
            8,
            &[("clk", clk), ("d", b), ("rst", we)],
            &[("q", sreg)],
        );
        cell(
            &mut nl,
            CellKind::Mux { select_bits: 1 },
            8,
            &[("sel", en), ("a", a), ("b", b)],
            &[("y", m2)],
        );

        let compared = assert_matches_engine(&nl, 300, 0xC0FFEE);
        assert!(compared > 1000, "only {compared} known values compared");
    }

    #[test]
    fn comb_loop_reports_cycle_nets_not_downstream_nets() {
        let mut nl = Netlist::new("loop_with_downstream");
        let x = nl.add_port(PortDef::input("x", 1));
        let downstream = nl.add_port(PortDef::output("downstream", 1));
        let a = nl.add_net("loop_a", 1);
        let b = nl.add_net("loop_b", 1);
        // Downstream cell added before the loop cells to ensure Kahn's order would otherwise list it.
        cell(&mut nl, CellKind::And, 1, &[("a", a), ("b", x)], &[("y", downstream)]);
        cell(&mut nl, CellKind::Not, 1, &[("a", b)], &[("y", a)]);
        cell(&mut nl, CellKind::Not, 1, &[("a", a)], &[("y", b)]);
        let errs = TurboSim::compile(&nl).expect_err("loop must fail");
        assert_eq!(errs[0].code, "TURBO-E1");
        assert!(errs[0].message.contains("loop_a") && errs[0].message.contains("loop_b"), "{}", errs[0].message);
        assert!(!errs[0].message.contains("downstream"), "{}", errs[0].message);
    }

    #[test]
    fn e4_hint_mentions_inout_and_tribuf_when_applicable() {
        let mut inout_nl = Netlist::new("inout_bus");
        let io = inout_nl.add_port(PortDef::inout("io", 1, false, false));
        let a = inout_nl.add_port(PortDef::input("a", 1));
        let en = inout_nl.add_port(PortDef::input("en", 1));
        cell(&mut inout_nl, CellKind::TriBuf, 1, &[("a", a), ("en", en)], &[("y", io)]);
        let errs = TurboSim::compile(&inout_nl).expect_err("inout + TriBuf rejected");
        assert_eq!(errs[0].code, "TURBO-E4");
        assert!(errs[0].message.contains("inout"), "{}", errs[0].message);
        assert!(errs[0].hint.as_deref().unwrap_or("").contains("inout"), "{:?}", errs[0].hint);

        let mut tri_nl = Netlist::new("tri_bus");
        let a = tri_nl.add_port(PortDef::input("a", 1));
        let b = tri_nl.add_port(PortDef::input("b", 1));
        let en = tri_nl.add_port(PortDef::input("en", 1));
        let y = tri_nl.add_port(PortDef::output("y", 1));
        cell(&mut tri_nl, CellKind::TriBuf, 1, &[("a", a), ("en", en)], &[("y", y)]);
        cell(&mut tri_nl, CellKind::TriBuf, 1, &[("a", b), ("en", en)], &[("y", y)]);
        let errs = TurboSim::compile(&tri_nl).expect_err("shared TriBuf rejected");
        assert_eq!(errs[0].code, "TURBO-E4");
        assert!(errs[0].hint.as_deref().unwrap_or("").contains("TriBuf"), "{:?}", errs[0].hint);
    }

    #[test]
    fn undriven_rst_n_emits_warning_while_driven_or_pulled_up_does_not() {
        let mut nl = Netlist::new("undriven_rst_n");
        let clk = nl.add_port(PortDef::input("clk", 1));
        let d = nl.add_port(PortDef::input("d", 1));
        let rst_n = nl.add_net("rst_n", 1);
        let q = nl.add_port(PortDef::output("q", 1));
        let dff = CellKind::Dff {
            async_reset: true,
            reset_value: LogicVec::zeros(1),
        };
        cell(&mut nl, dff.clone(), 1, &[("clk", clk), ("d", d), ("rst_n", rst_n)], &[("q", q)]);
        let sim = TurboSim::compile(&nl).unwrap();
        assert_eq!(sim.warnings().len(), 1);
        assert_eq!(sim.warnings()[0].code, "TURBO-W1");

        // Adding a pull-up suppresses the warning.
        nl.nets[rst_n.0 as usize].pullup = true;
        let sim_pu = TurboSim::compile(&nl).unwrap();
        assert!(sim_pu.warnings().is_empty(), "{:?}", sim_pu.warnings());
    }

    #[test]
    fn custom_inst_flattening_matches_engine_comb_seq_and_nested() {
        use bitlevel_core::{CellMetrics, ComponentRef, CustomComponentDef};
        use std::collections::BTreeMap;

        // Leaf component 1: combinational 8-bit adder with passthrough `a_copy = a`.
        let adder_nl = synth(
            "module leaf_add(input [7:0] a, input [7:0] b, output [7:0] sum, output [7:0] a_copy);
                 assign sum = a + b;
                 assign a_copy = a;
             endmodule",
        );
        // Leaf component 2: sequential 8-bit accumulator with reset and enable.
        let acc_nl = synth(
            "module leaf_acc(input clk, input rst, input en, input [7:0] d, output reg [7:0] q);
                 always @(posedge clk) begin
                     if (rst) q <= 8'd0;
                     else if (en) q <= q + d;
                 end
             endmodule",
        );
        // Mid component: nests leaf_add + leaf_acc.
        let mut mid_nl = Netlist::new("mid_stage");
        let m_clk = mid_nl.add_port(PortDef::input("clk", 1));
        let m_rst = mid_nl.add_port(PortDef::input("rst", 1));
        let m_en = mid_nl.add_port(PortDef::input("en", 1));
        let m_a = mid_nl.add_port(PortDef::input("a", 8));
        let m_b = mid_nl.add_port(PortDef::input("b", 8));
        let m_q = mid_nl.add_port(PortDef::output("q", 8));
        let m_s = mid_nl.add_net("sum_net", 8);
        let m_copy = mid_nl.add_net("copy_net", 8);
        mid_nl.add_cell(
            "u_add",
            CellKind::CustomInst { component_id: "LEAF_ADD".into(), version: 1 },
            8,
            BTreeMap::from([("a".into(), m_a), ("b".into(), m_b)]),
            BTreeMap::from([("sum".into(), m_s), ("a_copy".into(), m_copy)]),
        );
        mid_nl.add_cell(
            "u_acc",
            CellKind::CustomInst { component_id: "LEAF_ACC".into(), version: 1 },
            8,
            BTreeMap::from([("clk".into(), m_clk), ("rst".into(), m_rst), ("en".into(), m_en), ("d".into(), m_s)]),
            BTreeMap::from([("q".into(), m_q)]),
        );

        let mut lib = ComponentLibrary::new();
        for (id, nl) in [("LEAF_ADD", adder_nl), ("LEAF_ACC", acc_nl), ("MID_STAGE", mid_nl)] {
            lib.register(CustomComponentDef {
                component_ref: ComponentRef::new(id, 1),
                display_name: id.into(),
                description: id.into(),
                is_reference_library: false,
                ports: nl.ports.clone(),
                metrics: CellMetrics::estimate_from_netlist(&nl),
                netlist: nl,
                schematic: None,
            });
        }

        // Top-level circuit instantiating two MID_STAGE@v1 blocks in series.
        let mut top = Netlist::new("top_hier");
        let clk = top.add_port(PortDef::input("clk", 1));
        let rst = top.add_port(PortDef::input("rst", 1));
        let en = top.add_port(PortDef::input("en", 1));
        let a = top.add_port(PortDef::input("a", 8));
        let b = top.add_port(PortDef::input("b", 8));
        let q0 = top.add_port(PortDef::output("q0", 8));
        let q1 = top.add_port(PortDef::output("q1", 8));
        top.add_cell(
            "s0",
            CellKind::CustomInst { component_id: "MID_STAGE".into(), version: 1 },
            8,
            BTreeMap::from([("clk".into(), clk), ("rst".into(), rst), ("en".into(), en), ("a".into(), a), ("b".into(), b)]),
            BTreeMap::from([("q".into(), q0)]),
        );
        top.add_cell(
            "s1",
            CellKind::CustomInst { component_id: "MID_STAGE".into(), version: 1 },
            8,
            BTreeMap::from([("clk".into(), clk), ("rst".into(), rst), ("en".into(), en), ("a".into(), q0), ("b".into(), b)]),
            BTreeMap::from([("q".into(), q1)]),
        );

        let mut turbo = TurboSim::compile_with_library(&top, &lib).unwrap_or_else(|d| panic!("{d:#?}"));
        let mut engine = SimEngine::with_library(top.clone(), &lib, crate::SimConfig::default());
        let mut seed = 0x1234_5678_9ABC_DEF0u64;
        for cyc in 0..100 {
            for p in top.ports.iter().filter(|p| p.dir == PortDir::Input && p.name != "clk") {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let v = if cyc == 0 && p.name == "rst" {
                    1
                } else if cyc > 0 && p.name == "rst" {
                    0
                } else {
                    seed & mask(p.width)
                };
                engine.set_input(&p.name, LogicVec::from_u64(v, p.width));
                assert!(turbo.set_input(&p.name, v));
            }
            engine.set_input("clk", LogicVec::from_bit(LogicBit::Zero));
            engine.tick();
            engine.set_input("clk", LogicVec::from_bit(LogicBit::One));
            engine.tick();
            turbo.tick();
            turbo.eval();
            for (name, ev) in engine.outputs_map() {
                if let Some(ev) = ev.to_u64() {
                    assert_eq!(turbo.get(&name), Some(ev), "cycle {cyc} port `{name}`");
                }
            }
        }
    }

    #[test]
    fn recursive_custom_inst_is_rejected_cleanly() {
        use bitlevel_core::{CellMetrics, ComponentRef, CustomComponentDef};
        use std::collections::BTreeMap;

        let mut self_nl = Netlist::new("rec");
        let a = self_nl.add_port(PortDef::input("a", 1));
        let y = self_nl.add_port(PortDef::output("y", 1));
        self_nl.add_cell(
            "inner",
            CellKind::CustomInst { component_id: "REC".into(), version: 1 },
            1,
            BTreeMap::from([("a".into(), a)]),
            BTreeMap::from([("y".into(), y)]),
        );
        let mut lib = ComponentLibrary::new();
        lib.register(CustomComponentDef {
            component_ref: ComponentRef::new("REC", 1),
            display_name: "REC".into(),
            description: "recursive".into(),
            is_reference_library: false,
            ports: self_nl.ports.clone(),
            metrics: CellMetrics::estimate_from_netlist(&self_nl),
            netlist: self_nl.clone(),
            schematic: None,
        });
        let errs = TurboSim::compile_with_library(&self_nl, &lib).expect_err("recursion must error");
        assert_eq!(errs[0].code, "TURBO-E3");
        assert!(errs[0].message.contains("recursive"), "{}", errs[0].message);
    }

    #[test]
    fn custom_inst_propagates_undriven_clk_and_rst_n_through_bufs() {
        use bitlevel_core::{CellMetrics, ComponentRef, CustomComponentDef};
        use std::collections::BTreeMap;

        let mut leaf = Netlist::new("leaf_dff");
        let l_clk = leaf.add_port(PortDef::input("clk", 1));
        let l_rst_n = leaf.add_port(PortDef::input("rst_n", 1));
        let l_d = leaf.add_port(PortDef::input("d", 1));
        let l_q = leaf.add_port(PortDef::output("q", 1));
        cell(
            &mut leaf,
            CellKind::Dff {
                async_reset: true,
                reset_value: LogicVec::zeros(1),
            },
            1,
            &[("clk", l_clk), ("rst_n", l_rst_n), ("d", l_d)],
            &[("q", l_q)],
        );

        let mut lib = ComponentLibrary::new();
        lib.register(CustomComponentDef {
            component_ref: ComponentRef::new("LEAF_DFF", 1),
            display_name: "LEAF_DFF".into(),
            description: "leaf".into(),
            is_reference_library: false,
            ports: leaf.ports.clone(),
            metrics: CellMetrics::estimate_from_netlist(&leaf),
            netlist: leaf,
            schematic: None,
        });

        // Wire CustomInst clk and rst_n to undriven top-level nets:
        // - undriven clk must NOT emit TURBO-E5 (consistent with top-level undriven clk),
        // - undriven rst_n MUST emit TURBO-W1 (not masked by flattening Buf).
        let mut top = Netlist::new("top_undriven");
        let u_clk = top.add_net("u_clk", 1);
        let u_rst_n = top.add_net("u_rst_n", 1);
        let d = top.add_port(PortDef::input("d", 1));
        let q = top.add_port(PortDef::output("q", 1));
        top.add_cell(
            "inst0",
            CellKind::CustomInst {
                component_id: "LEAF_DFF".into(),
                version: 1,
            },
            1,
            BTreeMap::from([("clk".into(), u_clk), ("rst_n".into(), u_rst_n), ("d".into(), d)]),
            BTreeMap::from([("q".into(), q)]),
        );
        let sim = TurboSim::compile_with_library(&top, &lib).unwrap_or_else(|e| panic!("{e:#?}"));
        assert!(
            sim.warnings().iter().any(|w| w.code == "TURBO-W1" && w.message.contains("u_rst_n")),
            "{:?}",
            sim.warnings()
        );
    }

    /// Drive both simulators with the same seeded 2-state inputs (never `clk`: the engine then
    /// ticks every cycle, like turbo) and compare every output the engine knows fully.
    /// Returns how many values were compared.
    fn assert_matches_engine(nl: &Netlist, cycles: usize, mut seed: u64) -> usize {
        let mut turbo = TurboSim::compile(nl).unwrap_or_else(|d| panic!("{d:?}"));
        let mut engine = SimEngine::new(nl.clone());
        let mut compared = 0;
        for cyc in 0..cycles {
            for p in nl
                .ports
                .iter()
                .filter(|p| p.dir == PortDir::Input && p.name != "clk")
            {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let v = seed & (u64::MAX >> (64 - p.width));
                engine.set_input(&p.name, LogicVec::from_u64(v, p.width));
                assert!(turbo.set_input(&p.name, v));
            }
            for phase in ["settle", "tick"] {
                if phase == "settle" {
                    engine.eval_comb();
                    turbo.eval();
                } else {
                    engine.tick();
                    turbo.tick();
                    turbo.eval();
                }
                for (name, ev) in engine.outputs_map() {
                    if let Some(ev) = ev.to_u64() {
                        assert_eq!(
                            turbo.get(&name),
                            Some(ev),
                            "{}: `{name}` at cycle {cyc} ({phase})",
                            nl.module_name
                        );
                        compared += 1;
                    }
                }
            }
        }
        assert_eq!(turbo.cycle(), cycles as u64);
        compared
    }

    fn assert_jit_matches_interpreter(
        jit: &mut TurboSim,
        interp: &mut TurboSim,
        inputs: &[(&str, usize)],
        cycles: usize,
        mut seed: u64,
    ) {
        let mut names: Vec<String> = jit.names.keys().cloned().collect();
        names.sort();
        for cyc in 0..cycles {
            for &(port, w) in inputs {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                // Occasionally force edge values (0, 1, all-ones, MIN_SIGNED) to hit div/shift corners.
                let v = match cyc % 11 {
                    0 => 0,
                    1 => 1,
                    2 => mask(w),
                    3 => 1u64 << (w - 1),
                    _ => seed & mask(w),
                };
                assert!(jit.set_input(port, v));
                assert!(interp.set_input(port, v));
            }
            jit.eval();
            interp.eval();
            for name in &names {
                assert_eq!(
                    jit.get(name),
                    interp.get(name),
                    "eval mismatch on `{name}` at cycle {cyc}"
                );
            }
            jit.tick();
            interp.tick();
            for name in &names {
                assert_eq!(
                    jit.get(name),
                    interp.get(name),
                    "tick mismatch on `{name}` at cycle {cyc}"
                );
            }
        }
        assert_eq!(jit.cycle(), interp.cycle());
    }

    #[test]
    fn jit_matches_interpreter_on_all_ops_and_widths() {
        for w in [1usize, 8, 16, 32, 64] {
            let mut nl = Netlist::new(format!("all_ops_{w}"));
            let clk = nl.add_port(PortDef::input("clk", 1));
            let a = nl.add_port(PortDef::input("a", w));
            let b = nl.add_port(PortDef::input("b", w));
            let sel4 = nl.add_port(PortDef::input("sel4", 4));
            let en = nl.add_port(PortDef::input("en", 1));
            let cin = nl.add_port(PortDef::input("cin", 1));
            let rst = nl.add_port(PortDef::input("rst", 1));
            let rst_n = nl.add_port(PortDef::input("rst_n", 1));

            let out = |nl: &mut Netlist, name: &str, width| nl.add_port(PortDef::output(name, width));
            let o_buf = out(&mut nl, "o_buf", w);
            let o_not = out(&mut nl, "o_not", w);
            let o_and = out(&mut nl, "o_and", w);
            let o_or = out(&mut nl, "o_or", w);
            let o_xor = out(&mut nl, "o_xor", w);
            let o_nand = out(&mut nl, "o_nand", w);
            let o_nor = out(&mut nl, "o_nor", w);
            let o_xnor = out(&mut nl, "o_xnor", w);
            let o_tri = out(&mut nl, "o_tri", w);
            let o_mux2 = out(&mut nl, "o_mux2", w);
            let o_mux3 = out(&mut nl, "o_mux3", w);
            let o_mux12 = out(&mut nl, "o_mux12", w);
            let o_add2 = out(&mut nl, "o_add2", w);
            let o_add = out(&mut nl, "o_add", w);
            let o_cout = out(&mut nl, "o_cout", 1);
            let o_sub = out(&mut nl, "o_sub", w);
            let o_mul = out(&mut nl, "o_mul", w);
            let o_div = out(&mut nl, "o_div", w);
            let o_divu = out(&mut nl, "o_divu", w);
            let o_rem = out(&mut nl, "o_rem", w);
            let o_remu = out(&mut nl, "o_remu", w);
            let o_shl = out(&mut nl, "o_shl", w);
            let o_shr = out(&mut nl, "o_shr", w);
            let o_sar = out(&mut nl, "o_sar", w);
            let o_eq = out(&mut nl, "o_eq", 1);
            let o_lt = out(&mut nl, "o_lt", 1);
            let o_ltu = out(&mut nl, "o_ltu", 1);
            let o_slice = out(&mut nl, "o_slice", 1);
            let o_concat = out(&mut nl, "o_concat", w);
            let o_rom = out(&mut nl, "o_rom", w);
            let o_sram_np2 = out(&mut nl, "o_sram_np2", w);
            let o_sram_p2 = out(&mut nl, "o_sram_p2", w);
            let o_latch = out(&mut nl, "o_latch", w);
            let o_dff0 = out(&mut nl, "o_dff0", w);
            let o_dff0_n = out(&mut nl, "o_dff0_n", w);
            let o_dff1 = out(&mut nl, "o_dff1", w);

            cell(&mut nl, CellKind::Buf, w, &[("a", a)], &[("y", o_buf)]);
            cell(&mut nl, CellKind::Not, w, &[("a", a)], &[("y", o_not)]);
            cell(&mut nl, CellKind::And, w, &[("a", a), ("b", b)], &[("y", o_and)]);
            cell(&mut nl, CellKind::Or, w, &[("a", a), ("b", b)], &[("y", o_or)]);
            cell(&mut nl, CellKind::Xor, w, &[("a", a), ("b", b)], &[("y", o_xor)]);
            cell(&mut nl, CellKind::Nand, w, &[("a", a), ("b", b)], &[("y", o_nand)]);
            cell(&mut nl, CellKind::Nor, w, &[("a", a), ("b", b)], &[("y", o_nor)]);
            cell(&mut nl, CellKind::Xnor, w, &[("a", a), ("b", b)], &[("y", o_xnor)]);
            cell(&mut nl, CellKind::TriBuf, w, &[("a", a), ("en", en)], &[("y", o_tri)]);
            cell(&mut nl, CellKind::Mux { select_bits: 1 }, w, &[("sel", en), ("a", a), ("b", b)], &[("y", o_mux2)]);
            cell(&mut nl, CellKind::Mux { select_bits: 2 }, w, &[("sel", sel4), ("d0", a), ("d1", b), ("d2", o_xor)], &[("y", o_mux3)]);
            cell(
                &mut nl,
                CellKind::Mux { select_bits: 4 },
                w,
                &[
                    ("sel", sel4),
                    ("d0", a), ("d1", b), ("d2", o_and), ("d3", o_or),
                    ("d4", o_xor), ("d5", o_not), ("d6", o_sub), ("d7", o_add2),
                    ("d8", o_mul), ("d9", o_nand), ("d10", o_nor), ("d11", o_xnor),
                ],
                &[("y", o_mux12)],
            );
            cell(&mut nl, CellKind::Add, w, &[("a", a), ("b", b)], &[("sum", o_add2)]);
            cell(&mut nl, CellKind::Add, w, &[("a", a), ("b", b), ("cin", cin)], &[("sum", o_add), ("cout", o_cout)]);
            cell(&mut nl, CellKind::Sub, w, &[("a", a), ("b", b)], &[("y", o_sub)]);
            cell(&mut nl, CellKind::Mul, w, &[("a", a), ("b", b)], &[("y", o_mul)]);
            cell(&mut nl, CellKind::Div, w, &[("a", a), ("b", b)], &[("y", o_div)]);
            cell(&mut nl, CellKind::DivU, w, &[("a", a), ("b", b)], &[("y", o_divu)]);
            cell(&mut nl, CellKind::Rem, w, &[("a", a), ("b", b)], &[("y", o_rem)]);
            cell(&mut nl, CellKind::RemU, w, &[("a", a), ("b", b)], &[("y", o_remu)]);
            cell(&mut nl, CellKind::Shl, w, &[("a", a), ("b", b)], &[("y", o_shl)]);
            cell(&mut nl, CellKind::Shr, w, &[("a", a), ("b", b)], &[("y", o_shr)]);
            cell(&mut nl, CellKind::Sar, w, &[("a", a), ("b", b)], &[("y", o_sar)]);
            cell(&mut nl, CellKind::Eq, w, &[("a", a), ("b", b)], &[("y", o_eq)]);
            cell(&mut nl, CellKind::Lt, w, &[("a", a), ("b", b)], &[("y", o_lt)]);
            cell(&mut nl, CellKind::Ltu, w, &[("a", a), ("b", b)], &[("y", o_ltu)]);
            cell(&mut nl, CellKind::Split { ranges: vec![(w - 1, w - 1)] }, w, &[("a", a)], &[("out0", o_slice)]);
            if w == 1 {
                cell(&mut nl, CellKind::Concat, 1, &[("in000", o_slice)], &[("y", o_concat)]);
            } else {
                // Replicate MSB bit across top half + keep o_slice at bit 0 (tests multi-shift Concat `mul`).
                let half = w / 2;
                let mut args: Vec<(&str, NetId)> = Vec::new();
                let keys: Vec<String> = (0..=half).map(|i| format!("in{i:03}")).collect();
                for k in &keys[..half] {
                    args.push((k.as_str(), o_slice));
                }
                args.push((keys[half].as_str(), o_slice));
                cell(&mut nl, CellKind::Concat, w, &args, &[("y", o_concat)]);
            }
            let rom_data: Vec<u64> = (0..10u64).map(|i| i.wrapping_mul(0x9E37_79B9_7F4A_7C15)).collect();
            cell(&mut nl, CellKind::Rom { width: w, data: rom_data }, w, &[("addr", sel4)], &[("y", o_rom)]);
            cell(&mut nl, CellKind::Sram { depth: 5, width: w }, w, &[("clk", clk), ("addr", sel4), ("we", en), ("din", a)], &[("dout", o_sram_np2)]);
            cell(&mut nl, CellKind::Sram { depth: 8, width: w }, w, &[("clk", clk), ("addr", sel4), ("we", en), ("din", b)], &[("dout", o_sram_p2)]);
            cell(&mut nl, CellKind::Dlatch, w, &[("en", en), ("d", o_add)], &[("q", o_latch)]);
            cell(
                &mut nl,
                CellKind::Dff { async_reset: true, reset_value: LogicVec::from_u64(0xA5A5_5A5A_1234_5678, w) },
                w,
                &[("clk", clk), ("d", o_add), ("en", en), ("rst_n", rst_n)],
                &[("q", o_dff0), ("q_n", o_dff0_n)],
            );
            // Second Dff sampling first Dff's `q` to verify simultaneous non-blocking edge semantics.
            cell(
                &mut nl,
                CellKind::Dff { async_reset: false, reset_value: LogicVec::zeros(w) },
                w,
                &[("clk", clk), ("d", o_dff0), ("rst", rst)],
                &[("q", o_dff1)],
            );

            let mut jit = TurboSim::compile(&nl).unwrap_or_else(|d| panic!("{d:#?}"));
            #[cfg(feature = "jit")]
            assert!(jit.is_jit(), "width {w} should compile to JIT");
            let mut interp = jit.clone().into_interpreter();
            assert!(!interp.is_jit());
            assert_eq!(interp.backend_name(), "interpreter");

            assert_jit_matches_interpreter(
                &mut jit,
                &mut interp,
                &[("a", w), ("b", w), ("sel4", 4), ("en", 1), ("cin", 1), ("rst", 1), ("rst_n", 1)],
                200,
                0xBAD_C0FFE_u64 ^ (w as u64),
            );
        }
    }

    #[test]
    fn jit_handles_width64_signed_div_overflow_and_clone_send() {
        let mut nl = Netlist::new("div64_edge");
        let a = nl.add_port(PortDef::input("a", 64));
        let b = nl.add_port(PortDef::input("b", 64));
        let q = nl.add_port(PortDef::output("q", 64));
        let r = nl.add_port(PortDef::output("r", 64));
        let qu = nl.add_port(PortDef::output("qu", 64));
        let ru = nl.add_port(PortDef::output("ru", 64));
        cell(&mut nl, CellKind::Div, 64, &[("a", a), ("b", b)], &[("y", q)]);
        cell(&mut nl, CellKind::Rem, 64, &[("a", a), ("b", b)], &[("y", r)]);
        cell(&mut nl, CellKind::DivU, 64, &[("a", a), ("b", b)], &[("y", qu)]);
        cell(&mut nl, CellKind::RemU, 64, &[("a", a), ("b", b)], &[("y", ru)]);

        let mut jit = TurboSim::compile(&nl).unwrap();
        let mut interp = jit.clone().into_interpreter();
        let corners = [
            (i64::MIN as u64, u64::MAX), // MIN / -1
            (i64::MIN as u64, 0),        // MIN / 0
            (0, 0),
            (u64::MAX, 0),
            (u64::MAX, 2),
            ((-123456789i64) as u64, 97),
        ];
        for &(av, bv) in &corners {
            jit.set_input("a", av);
            jit.set_input("b", bv);
            interp.set_input("a", av);
            interp.set_input("b", bv);
            jit.eval();
            interp.eval();
            for p in ["q", "r", "qu", "ru"] {
                assert_eq!(jit.get(p), interp.get(p), "corner ({av:#x}, {bv:#x}) port {p}");
            }
        }

        // Verify Clone independence + Send across threads.
        let mut clone_b = jit.clone();
        let handle = std::thread::spawn(move || {
            clone_b.set_input("a", 100);
            clone_b.set_input("b", 7);
            clone_b.eval();
            (clone_b.get("q"), clone_b.get("r"))
        });
        jit.set_input("a", 99);
        jit.set_input("b", 5);
        jit.eval();
        assert_eq!((jit.get("q"), jit.get("r")), (Some(19), Some(4)));
        assert_eq!(handle.join().unwrap(), (Some(14), Some(2)));
    }

    #[test]
    fn jit_matches_interpreter_on_reference_cpu_doom_boot() {
        const REFERENCE_CPU: &str = include_str!("../../../assets/doom/reference_cpu.v");
        let opts = bitlevel_hdl::SynthOptions {
            lower_arithmetic_to_gates: false,
            run_linter: true,
        };
        let nl = bitlevel_hdl::synthesize_verilog_with_options("rv32_core", REFERENCE_CPU, opts)
            .netlist
            .unwrap();
        let mut jit = TurboSim::compile_cpu(&nl).unwrap();
        let mut interp = jit.clone().into_interpreter();

        let cart = crate::rv32_kit::doom_cartridge();
        let mut m_jit = DoomMachine::new(cart);
        let mut m_int = DoomMachine::new(cart);
        jit.reset_cpu();
        interp.reset_cpu();

        let c_jit = jit.run_cpu(&mut m_jit, 2_000_000);
        let c_int = interp.run_cpu(&mut m_int, 2_000_000);
        assert_eq!(c_jit, c_int);
        assert_eq!(jit.cycle(), interp.cycle());
        assert_eq!(m_jit.halted(), m_int.halted());
        assert_eq!(m_jit.console(), m_int.console());
        assert_eq!(m_jit.framebuffer(), m_int.framebuffer());
        assert_eq!(jit.get("pc"), interp.get("pc"));
        assert_eq!(jit.get("imem_addr"), interp.get("imem_addr"));
    }

    #[test]
    fn jit_matches_interpreter_on_sram_custom_inst_cpu_and_edge_cases() {
        use bitlevel_core::{CellMetrics, ComponentRef, CustomComponentDef};
        use std::collections::BTreeMap;

        // Custom component: 32-bit saturating/xor combiner used inside a tiny SRAM CPU.
        let helper_nl = synth(
            "module mix32(input [31:0] a, input [31:0] b, output [31:0] y);
                 assign y = (a + b) ^ 32'h0000_0055;
             endmodule",
        );
        let mut lib = ComponentLibrary::new();
        lib.register(CustomComponentDef {
            component_ref: ComponentRef::new("MIX32", 1),
            display_name: "MIX32".into(),
            description: "mix32".into(),
            is_reference_library: false,
            ports: helper_nl.ports.clone(),
            metrics: CellMetrics::estimate_from_netlist(&helper_nl),
            netlist: helper_nl,
            schematic: None,
        });

        // Build a CPU with SRAM (depth 6) + CustomInst (MIX32@v1) + Dff pc:
        // Cycle 0..5: reads imem_data, writes mix(imem_data, dmem_rdata) to SRAM[pc>>2] and to bus
        // (console when imem_data != 0, halt when imem_data == 0), while outputting previous SRAM word.
        let mut cpu = Netlist::new("sram_custom_cpu");
        let clk = cpu.add_port(PortDef::input("clk", 1));
        let rst = cpu.add_port(PortDef::input("rst", 1));
        let imem_data = cpu.add_port(PortDef::input("imem_data", 32));
        let dmem_rdata = cpu.add_port(PortDef::input("dmem_rdata", 32));
        let imem_addr = cpu.add_port(PortDef::output("imem_addr", 32));
        let dmem_addr = cpu.add_port(PortDef::output("dmem_addr", 32));
        let dmem_wdata = cpu.add_port(PortDef::output("dmem_wdata", 32));
        let dmem_wmask = cpu.add_port(PortDef::output("dmem_wmask", 4));
        let dmem_we = cpu.add_port(PortDef::output("dmem_we", 1));

        let pc = cpu.add_net("pc", 32);
        let pc_next = cpu.add_net("pc_next", 32);
        let four = cpu.add_net("four", 32);
        let zero32 = cpu.add_net("zero32", 32);
        let is_halt = cpu.add_net("is_halt", 1);
        let addr_console = cpu.add_net("addr_console", 32);
        let addr_halt = cpu.add_net("addr_halt", 32);
        let not_rst = cpu.add_net("not_rst", 1);
        let mix_out = cpu.add_net("mix_out", 32);
        let sram_idx = cpu.add_net("sram_idx", 3);
        let sram_dout = cpu.add_net("sram_dout", 32);

        cell(&mut cpu, CellKind::Const(LogicVec::from_u64(4, 32)), 32, &[], &[("y", four)]);
        cell(&mut cpu, CellKind::Const(LogicVec::zeros(32)), 32, &[], &[("y", zero32)]);
        cell(&mut cpu, CellKind::Const(LogicVec::from_u64(0x3000_0000, 32)), 32, &[], &[("y", addr_console)]);
        cell(&mut cpu, CellKind::Const(LogicVec::from_u64(0x3000_0014, 32)), 32, &[], &[("y", addr_halt)]);
        cell(&mut cpu, CellKind::Const(LogicVec::from_u64(0xF, 4)), 4, &[], &[("y", dmem_wmask)]);
        cell(&mut cpu, CellKind::Buf, 32, &[("a", pc)], &[("y", imem_addr)]);
        cell(&mut cpu, CellKind::Add, 32, &[("a", pc), ("b", four)], &[("sum", pc_next)]);
        cell(
            &mut cpu,
            CellKind::Dff { async_reset: false, reset_value: LogicVec::zeros(32) },
            32,
            &[("clk", clk), ("d", pc_next), ("rst", rst)],
            &[("q", pc)],
        );
        cell(&mut cpu, CellKind::Not, 1, &[("a", rst)], &[("y", not_rst)]);
        cell(&mut cpu, CellKind::Buf, 1, &[("a", not_rst)], &[("y", dmem_we)]);
        cell(&mut cpu, CellKind::Eq, 32, &[("a", imem_data), ("b", zero32)], &[("y", is_halt)]);
        cell(
            &mut cpu,
            CellKind::Mux { select_bits: 1 },
            32,
            &[("sel", is_halt), ("a", addr_console), ("b", addr_halt)],
            &[("y", dmem_addr)],
        );
        cpu.add_cell(
            "u_mix",
            CellKind::CustomInst { component_id: "MIX32".into(), version: 1 },
            32,
            BTreeMap::from([("a".into(), imem_data), ("b".into(), dmem_rdata)]),
            BTreeMap::from([("y".into(), mix_out)]),
        );
        cell(&mut cpu, CellKind::Split { ranges: vec![(4, 2)] }, 32, &[("a", pc)], &[("out0", sram_idx)]);
        cell(
            &mut cpu,
            CellKind::Sram { depth: 6, width: 32 },
            32,
            &[("clk", clk), ("addr", sram_idx), ("we", not_rst), ("din", mix_out)],
            &[("dout", sram_dout)],
        );
        cell(&mut cpu, CellKind::Xor, 32, &[("a", mix_out), ("b", sram_dout)], &[("y", dmem_wdata)]);

        let mut jit = TurboSim::compile_cpu_with_library(&cpu, &lib).unwrap();
        let mut interp = jit.clone().into_interpreter();

        let prog: Vec<u8> = [0x10u32, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x00]
            .into_iter()
            .flat_map(|w| w.to_le_bytes())
            .collect();
        let mut m_jit = DoomMachine::new(&prog);
        let mut m_int = DoomMachine::new(&prog);
        jit.reset_cpu();
        interp.reset_cpu();

        // 1. cycles == 0 must return 0 and do nothing.
        assert_eq!(jit.run_cpu(&mut m_jit, 0), 0);
        assert_eq!(interp.run_cpu(&mut m_int, 0), 0);
        assert_eq!(m_jit.cycles(), 0);

        // 2. Step 3 cycles, inspect state, then run to halt.
        assert_eq!(jit.run_cpu(&mut m_jit, 3), 3);
        assert_eq!(interp.run_cpu(&mut m_int, 3), 3);
        assert_eq!(jit.get("pc"), interp.get("pc"));
        assert_eq!(jit.get("sram_dout"), interp.get("sram_dout"));

        let c_jit = jit.run_cpu(&mut m_jit, 100);
        let c_int = interp.run_cpu(&mut m_int, 100);
        assert_eq!(c_jit, c_int);
        assert_eq!(jit.cycle(), interp.cycle());
        assert_eq!(m_jit.halted(), m_int.halted());
        assert_eq!(m_jit.console(), m_int.console());

        // 3. Pre-halted bus returns 0 immediately without advancing cycles.
        assert_eq!(jit.run_cpu(&mut m_jit, 10), 0);
        assert_eq!(interp.run_cpu(&mut m_int, 10), 0);
        assert_eq!(jit.cycle(), interp.cycle());

        // 4. Subsequent eval() settles identically on both backends.
        jit.eval();
        interp.eval();
        for name in ["pc", "imem_addr", "dmem_addr", "dmem_wdata", "sram_dout"] {
            assert_eq!(jit.get(name), interp.get(name), "post-run eval `{name}`");
        }
    }
}
