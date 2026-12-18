//! Four-state digital logic, static timing/CDC, `BL-16` CPU, `BitPIO` pin-timing state machine,
//! wire-level protocol decoders, and unified verification engine for BitLevel.

pub mod cpu;
pub mod doom_machine;
pub mod engine;
pub mod lockstep;
pub mod pio;
pub mod rv32;
pub mod rv32_kit;
pub mod protocols;
pub mod schematic_compile;
pub mod timing;
pub mod turbo;
#[cfg(feature = "jit")]
mod turbo_jit;
pub mod verify;

pub use cpu::{
    default_custom_op, Bl16Cpu, Bl16Snapshot, CpuFlags, CpuMode, CpuStats, CpuStopReason,
    ExWbLatch, IfExLatch, MmioBus, DEFAULT_MMIO_BASE, RAM_SIZE_BYTES,
};
pub use doom_machine::{
    DeviceMap, DoomMachine, MemoryBus, CONSOLE_ADDR, FB_BASE, FB_PIXELS, FRAME_FLIP_ADDR, HALT_ADDR, is_wad,
    KEYBOARD_ADDR, NOMINAL_HZ, RAM_BYTES, ROM_BASE, SOUND_ADDR, SOUND_CHANNELS, SOUND_START, SOUND_STOP,
    SoundEvent, TIMER_MS_ADDR, WAD_SIZE_ADDR,
};
pub use lockstep::{check_cpu, check_cpu_with_budgets, CpuCheck, Divergence, StoreEvent};
pub use engine::{ContentionEvent, SimConfig, SimEngine, SimSnapshot, MAX_SETTLE_ITERS};
pub use pio::{
    decode_bitpio_word, BitPioBlock, BitPioBlockSnapshot, BitPioMachine, PinMapping, PioPinBus,
    PioSmConfig, PioSmSnapshot, ShiftDir,
};
pub use protocols::{
    can_crc15, decode_can, decode_i2c, decode_jtag, decode_mystery, decode_ps2, decode_pwm,
    decode_spi, decode_uart, decode_ws2812b, encode_mystery_packet, sample_bit_stream,
    summarize_protocol_frames, CanConfig, I2cConfig, I2cSlaveFixture, JtagTapState, MysteryConfig,
    MysteryEncoding, PwmConfig, SpiConfig, SpiMode, SpiSlaveFixture, UartConfig, UartFixture,
    UartParity, Ws2812bConfig,
};
pub use schematic_compile::{compile_schematic, ComponentLibrary, SchematicCompileResult};
pub use rv32::{disassemble, Rv32, Rv32Stop};
pub use timing::{
    analyze_timing, cell_delay_model, CdcFinding, CdcStatus, TimingConfig, TimingPathNode,
    TimingReport, TimingViolation, TimingViolationKind,
};
pub use turbo::TurboSim;
pub use verify::{
    verify_bl16_program, verify_pio_protocol, verify_sequential,
    verify_single_netlist_multi_protocol, verify_truth_table, Bl16Expectation, MedalThresholds,
    MultiProtocolRun, PioProtocolDecoder, PioProtocolSpec,
};

/// Backward-compatible alias for [`SimEngine`].
pub type Simulator = SimEngine;
