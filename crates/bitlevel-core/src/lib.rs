//! Shared domain types for BitLevel: four-state digital logic, canonical hardware netlists,
//! versioned schematics, ASIC area/timing metrics, ISAs (`BL-16` & `BitPIO`), wire protocols,
//! waveforms, diagnostics, and campaign progression.

pub mod diagnostics;
pub mod isa;
pub mod level;
pub mod logic;
pub mod metrics;
pub mod netlist;
pub mod protocol;
pub mod schematic;

use thiserror::Error;

/// Shared core error type across BitLevel crates.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("invalid bit width {0}: width must be >= 1")]
    InvalidWidth(usize),
    #[error("netlist validation error: {0}")]
    NetlistValidation(String),
    #[error("ISA encoding error: {0}")]
    IsaEncoding(String),
    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),
}

pub use diagnostics::{Diagnostic, Severity, SourceKind, Span};
pub use isa::{
    AssembledProgram, BitPioInSrc, BitPioInstruction, BitPioJmpCond, BitPioMovDst, BitPioMovOp,
    BitPioMovSrc, BitPioOp, BitPioOutDst, BitPioProgram, BitPioSetDst, BitPioWaitSrc, Bl16AluFunc,
    Bl16BranchCond, Bl16Instruction, Bl16Opcode, CustomIsaEntry, CustomIsaTable, ProgramTarget,
    SourceMapEntry,
};
pub use level::{
    HintEntry, HintTier, LevelCompletion, LevelId, LevelMode, LevelTrack, Medal, PlayMode,
    PlayerProgress, TestResult, TestVector, TierId, VerificationReport,
};
pub use logic::{LogicBit, LogicVec};
pub use metrics::{CellMetrics, TINY_TAPEOUT_CELL_BUDGET, TINY_TAPEOUT_COLS, TINY_TAPEOUT_ROWS};
pub use netlist::{Cell, CellId, CellKind, Net, NetId, Netlist, NetlistHash, PinBinding, PortDef, PortDir};
pub use protocol::{ProtocolFrame, ProtocolKind, SignalRadix, WaveformSignal, WaveformTrace, WaveformTransition};
pub use schematic::{
    ComponentId, ComponentRef, CustomComponentDef, DeviceKind, EditorLanguage, NetTunnel, NodeId,
    LAYER_ID_BASE, MEMORY_BUS_CPU_PINS, PinId, PinLayout, SchematicGraph, SchematicNode, SchematicNodeKind, TunnelId, Vec2, Viewport,
    Wire, WireId, keyboard_port_name,
};
