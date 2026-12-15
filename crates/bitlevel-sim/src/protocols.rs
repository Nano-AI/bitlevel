//! Wire-level protocol decoders and interactive bus fixtures for Tier 6 Protocol Emulator ASIC.
//!
//! Supported protocols:
//! - **UART**: configurable cycles-per-bit, 5..=8 data bits, optional even/odd parity, 1–2 stop bits, plus [`UartFixture`]
//! - **SPI**: Modes 0–3 (`CPOL`/`CPHA`), CS/SCLK/MOSI/MISO, MSB/LSB-first, plus [`SpiSlaveFixture`]
//! - **I2C**: Open-drain SDA/SCL with START, REPEATED START, STOP, 7-bit ADDR+R/W, DATA, ACK/NACK,
//!   clock stretching, plus [`I2cSlaveFixture`]
//! - **PS/2**: Bidirectional open-drain 11-bit serial (start, 8 data LSB-first, odd parity, stop)
//! - **JTAG TAP**: IEEE 1149.1 16-state TAP FSM decoding IR & DR shift frames
//! - **CAN**: Dominant/recessive arbitration, bit-destuffing, 11-bit ID, DLC, payload, and CRC-15 check
//! - **PWM**: Period, high-time, and duty-cycle decoder
//! - **WS2812B**: Pulse-width T0H/T1H/RESET decoder producing 24-bit GRB pixel frames
//! - **Mystery Protocol**: Self-clocking Manchester / differential pulse-width framed packet decoder.
//!
//! Every decoder returns `Vec<ProtocolFrame>` directly compatible with `WaveformTrace::protocol_frames`.

use bitlevel_core::{LogicBit, ProtocolFrame, ProtocolKind, WaveformTrace};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

/// Helper to sample a single 1-bit wire (`signal_name[bit_index]`) across `0..trace.total_cycles`.
pub fn sample_bit_stream(trace: &WaveformTrace, signal_name: &str, bit_index: usize) -> Vec<LogicBit> {
    let total = trace.total_cycles as usize;
    let mut out = Vec::with_capacity(total);
    for c in 0..trace.total_cycles {
        let bit = trace
            .value_at(signal_name, c)
            .map(|v| v.get(bit_index))
            .unwrap_or(LogicBit::Z);
        out.push(bit);
    }
    out
}

/// Convert a `LogicBit` to bool treating open-drain `Z` as high (`true`) when `pullup` is set.
#[inline]
fn bit_level(b: LogicBit, pullup: bool) -> Option<bool> {
    match b {
        LogicBit::Zero => Some(false),
        LogicBit::One => Some(true),
        LogicBit::Z if pullup => Some(true),
        _ => None,
    }
}

// ============================================================================
// 1. UART Decoder & Interactive Fixture
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UartParity {
    #[default]
    None,
    Even,
    Odd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UartConfig {
    /// System clock cycles per UART bit period (e.g., `8` or `16`).
    pub cycles_per_bit: usize,
    /// Number of data bits per frame (typically `8`).
    pub data_bits: u8,
    pub parity: UartParity,
    /// Number of stop bits (`1` or `2`).
    pub stop_bits: u8,
}

impl Default for UartConfig {
    fn default() -> Self {
        Self {
            cycles_per_bit: 8,
            data_bits: 8,
            parity: UartParity::None,
            stop_bits: 1,
        }
    }
}

/// Decode UART frames (START, LSB-first DATA, optional PARITY, STOP) from a sampled bit stream.
pub fn decode_uart(line: &[LogicBit], config: UartConfig) -> Vec<ProtocolFrame> {
    let mut frames = Vec::new();
    let cpb = config.cycles_per_bit.max(1);
    let data_bits = config.data_bits.clamp(5, 8) as usize;
    let has_parity = config.parity != UartParity::None;
    let stop_bits = config.stop_bits.clamp(1, 2) as usize;

    let mut i = 0usize;
    let mut prev_high = true;

    while i < line.len() {
        let cur = bit_level(line[i], true).unwrap_or(false);
        // Detect falling edge into START bit (`1 -> 0`)
        if prev_high && !cur {
            let start_cycle = i as u64;
            let sample_at = |bit_idx: usize| -> Option<bool> {
                let pos = i + bit_idx * cpb + (cpb / 2);
                line.get(pos).and_then(|&b| bit_level(b, true))
            };

            // Verify start bit center is still low
            if sample_at(0) != Some(false) {
                prev_high = cur;
                i += 1;
                continue;
            }

            let mut byte = 0u8;
            let mut valid = true;
            let mut err_reason: Option<String> = None;

            for b in 0..data_bits {
                match sample_at(1 + b) {
                    Some(true) => byte |= 1 << b,
                    Some(false) => {}
                    None => {
                        valid = false;
                        err_reason = Some(format!("Unknown bit value at data bit {b}"));
                    }
                }
            }

            let mut next_bit_idx = 1 + data_bits;
            if has_parity {
                let ones = byte.count_ones() as u8;
                let expected_parity = match config.parity {
                    UartParity::Even => (ones % 2) == 1,
                    UartParity::Odd => (ones % 2) == 0,
                    UartParity::None => false,
                };
                match sample_at(next_bit_idx) {
                    Some(p) if p == expected_parity => {}
                    Some(_) => {
                        valid = false;
                        err_reason = Some("UART parity error".into());
                    }
                    None => {
                        valid = false;
                        err_reason = Some("Unknown UART parity bit".into());
                    }
                }
                next_bit_idx += 1;
            }

            for s in 0..stop_bits {
                if sample_at(next_bit_idx + s) != Some(true) {
                    valid = false;
                    err_reason.get_or_insert_with(|| "UART framing error (stop bit low)".into());
                }
            }

            let total_bits = next_bit_idx + stop_bits;
            let end_cycle = (i + total_bits * cpb).min(line.len()) as u64;
            let ascii_hint = if (0x20..=0x7E).contains(&byte) {
                format!(" '{}'", byte as char)
            } else {
                String::new()
            };
            frames.push(ProtocolFrame {
                protocol: ProtocolKind::Uart,
                start_cycle,
                end_cycle,
                label: if valid {
                    format!("UART 0x{byte:02X}{ascii_hint}")
                } else {
                    format!("UART ERR 0x{byte:02X}")
                },
                payload_bytes: vec![byte],
                is_error: !valid,
                error_reason: err_reason,
            });

            // Advance to end of stop bit center so back-to-back frames sync cleanly
            i = (i + (total_bits - 1) * cpb + (cpb / 2) + 1).min(line.len());
            prev_high = true;
            continue;
        }
        prev_high = cur;
        i += 1;
    }

    frames
}

/// Interactive UART wire fixture: serializes queued TX bytes onto an ASIC RX pin and
/// captures incoming bits from an ASIC TX pin.
#[derive(Debug, Clone)]
pub struct UartFixture {
    pub config: UartConfig,
    /// Pre-serialized bit timeline to drive onto the target's RX pin (one entry per cycle).
    pub tx_bit_queue: VecDeque<LogicBit>,
    /// Captured samples from the target's TX pin.
    pub rx_samples: Vec<LogicBit>,
}

impl UartFixture {
    pub fn new(config: UartConfig) -> Self {
        Self {
            config,
            tx_bit_queue: VecDeque::new(),
            rx_samples: Vec::new(),
        }
    }

    /// Enqueue idle-high cycles before or between frames.
    pub fn push_idle(&mut self, cycles: usize) {
        for _ in 0..cycles {
            self.tx_bit_queue.push_back(LogicBit::One);
        }
    }

    /// Enqueue a UART byte (START + data + optional parity + STOP) onto `tx_bit_queue`.
    pub fn send_byte(&mut self, byte: u8) {
        let cpb = self.config.cycles_per_bit.max(1);
        let push_bit = |q: &mut VecDeque<LogicBit>, level: bool| {
            let b = LogicBit::from_bool(level);
            for _ in 0..cpb {
                q.push_back(b);
            }
        };
        // Start bit (0)
        push_bit(&mut self.tx_bit_queue, false);
        // Data bits (LSB first)
        for bit in 0..self.config.data_bits.clamp(5, 8) {
            push_bit(&mut self.tx_bit_queue, ((byte >> bit) & 1) != 0);
        }
        // Optional parity
        if self.config.parity != UartParity::None {
            let ones = byte.count_ones() as u8;
            let p = match self.config.parity {
                UartParity::Even => (ones % 2) == 1,
                UartParity::Odd => (ones % 2) == 0,
                UartParity::None => false,
            };
            push_bit(&mut self.tx_bit_queue, p);
        }
        // Stop bit(s) (1)
        for _ in 0..self.config.stop_bits.clamp(1, 2) {
            push_bit(&mut self.tx_bit_queue, true);
        }
    }

    /// Pop the next cycle's bit to drive onto the DUT's RX pin (defaults to idle `1`).
    pub fn next_rx_pin(&mut self) -> LogicBit {
        self.tx_bit_queue.pop_front().unwrap_or(LogicBit::One)
    }

    /// Sample one cycle of the DUT's TX pin.
    pub fn sample_tx_pin(&mut self, bit: LogicBit) {
        self.rx_samples.push(bit);
    }

    /// Decode all UART frames received from the DUT's TX pin.
    pub fn decode_received(&self) -> Vec<ProtocolFrame> {
        decode_uart(&self.rx_samples, self.config)
    }
}

// ============================================================================
// 2. SPI Decoder (Modes 0–3) & Interactive Slave Fixture
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SpiMode {
    /// CPOL=0, CPHA=0: idle low, sample rising, shift falling.
    #[default]
    Mode0,
    /// CPOL=0, CPHA=1: idle low, shift rising, sample falling.
    Mode1,
    /// CPOL=1, CPHA=0: idle high, sample falling, shift rising.
    Mode2,
    /// CPOL=1, CPHA=1: idle high, shift falling, sample rising.
    Mode3,
}

impl SpiMode {
    pub const fn cpol(self) -> bool {
        matches!(self, Self::Mode2 | Self::Mode3)
    }

    pub const fn cpha(self) -> bool {
        matches!(self, Self::Mode1 | Self::Mode3)
    }

    /// Returns `true` if data is sampled on the rising edge of SCLK.
    pub const fn sample_on_rising(self) -> bool {
        // Mode 0 (0,0) -> rising, Mode 1 (0,1) -> falling, Mode 2 (1,0) -> falling, Mode 3 (1,1) -> rising
        self.cpol() == self.cpha()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpiConfig {
    pub mode: SpiMode,
    pub msb_first: bool,
    pub cs_active_low: bool,
    pub bits_per_word: u8,
}

impl Default for SpiConfig {
    fn default() -> Self {
        Self {
            mode: SpiMode::Mode0,
            msb_first: true,
            cs_active_low: true,
            bits_per_word: 8,
        }
    }
}

/// Decode SPI full-duplex frames from `cs`, `sclk`, `mosi`, and optional `miso` bit streams.
pub fn decode_spi(
    cs: &[LogicBit],
    sclk: &[LogicBit],
    mosi: &[LogicBit],
    miso: Option<&[LogicBit]>,
    config: SpiConfig,
) -> Vec<ProtocolFrame> {
    let len = cs.len().min(sclk.len()).min(mosi.len());
    let mut frames = Vec::new();
    let sample_rising = config.mode.sample_on_rising();
    let bpw = config.bits_per_word.clamp(1, 8) as usize;

    let mut active = false;
    let mut frame_start = 0u64;
    let mut mosi_bytes = Vec::new();
    let mut miso_bytes = Vec::new();
    let mut cur_mosi = 0u8;
    let mut cur_miso = 0u8;
    let mut bit_count = 0usize;
    let mut prev_sclk = config.mode.cpol();

    for i in 0..len {
        let cs_lvl = bit_level(cs[i], true).unwrap_or(true);
        let selected = if config.cs_active_low { !cs_lvl } else { cs_lvl };
        let cur_sclk = bit_level(sclk[i], false).unwrap_or(config.mode.cpol());

        if selected && !active {
            active = true;
            frame_start = i as u64;
            mosi_bytes.clear();
            miso_bytes.clear();
            cur_mosi = 0;
            cur_miso = 0;
            bit_count = 0;
        } else if !selected && active {
            if !mosi_bytes.is_empty() || bit_count > 0 {
                let incomplete = bit_count != 0;
                let hex: Vec<String> = mosi_bytes.iter().map(|b| format!("{b:02X}")).collect();
                let label = if let Some(_) = miso {
                    let mhex: Vec<String> = miso_bytes.iter().map(|b| format!("{b:02X}")).collect();
                    format!("SPI MOSI:[{}] MISO:[{}]", hex.join(" "), mhex.join(" "))
                } else {
                    format!("SPI [{}]", hex.join(" "))
                };
                frames.push(ProtocolFrame {
                    protocol: ProtocolKind::Spi,
                    start_cycle: frame_start,
                    end_cycle: i as u64,
                    label,
                    payload_bytes: mosi_bytes.clone(),
                    is_error: incomplete,
                    error_reason: if incomplete {
                        Some(format!("Truncated SPI transfer ({bit_count}/{bpw} bits)"))
                    } else {
                        None
                    },
                });
            }
            active = false;
        }

        if active {
            let edge = if sample_rising {
                !prev_sclk && cur_sclk
            } else {
                prev_sclk && !cur_sclk
            };
            if edge {
                let mosi_bit = bit_level(mosi[i], false).unwrap_or(false);
                let miso_bit = miso
                    .and_then(|m| m.get(i))
                    .and_then(|&b| bit_level(b, false))
                    .unwrap_or(false);

                if config.msb_first {
                    cur_mosi = (cur_mosi << 1) | u8::from(mosi_bit);
                    cur_miso = (cur_miso << 1) | u8::from(miso_bit);
                } else {
                    cur_mosi |= u8::from(mosi_bit) << bit_count;
                    cur_miso |= u8::from(miso_bit) << bit_count;
                }
                bit_count += 1;
                if bit_count == bpw {
                    mosi_bytes.push(cur_mosi);
                    miso_bytes.push(cur_miso);
                    cur_mosi = 0;
                    cur_miso = 0;
                    bit_count = 0;
                }
            }
        }
        prev_sclk = cur_sclk;
    }

    // Flush still-active frame at end of capture
    if active && !mosi_bytes.is_empty() {
        let hex: Vec<String> = mosi_bytes.iter().map(|b| format!("{b:02X}")).collect();
        frames.push(ProtocolFrame {
            protocol: ProtocolKind::Spi,
            start_cycle: frame_start,
            end_cycle: len as u64,
            label: format!("SPI [{}]", hex.join(" ")),
            payload_bytes: mosi_bytes,
            is_error: bit_count != 0,
            error_reason: if bit_count != 0 {
                Some("Unfinished SPI byte at end of trace".into())
            } else {
                None
            },
        });
    }

    frames
}

/// Interactive SPI Slave fixture: shifts queued response bytes out on `MISO` while
/// capturing incoming `MOSI` bytes according to `SpiMode`.
#[derive(Debug, Clone)]
pub struct SpiSlaveFixture {
    pub config: SpiConfig,
    pub tx_queue: VecDeque<u8>,
    pub rx_bytes: Vec<u8>,
    cur_tx: u8,
    cur_rx: u8,
    bit_idx: u8,
    prev_sclk: bool,
    selected: bool,
}

impl SpiSlaveFixture {
    pub fn new(config: SpiConfig) -> Self {
        Self {
            config,
            tx_queue: VecDeque::new(),
            rx_bytes: Vec::new(),
            cur_tx: 0,
            cur_rx: 0,
            bit_idx: 0,
            prev_sclk: config.mode.cpol(),
            selected: false,
        }
    }

    pub fn push_response(&mut self, byte: u8) {
        self.tx_queue.push_back(byte);
    }

    /// Advance one cycle given `(cs, sclk, mosi)` and return the driven `MISO` bit.
    pub fn tick(&mut self, cs: LogicBit, sclk: LogicBit, mosi: LogicBit) -> LogicBit {
        let cs_lvl = bit_level(cs, true).unwrap_or(true);
        let sel = if self.config.cs_active_low { !cs_lvl } else { cs_lvl };
        let clk = bit_level(sclk, false).unwrap_or(self.config.mode.cpol());

        if !sel {
            self.selected = false;
            self.bit_idx = 0;
            self.prev_sclk = clk;
            return LogicBit::Z;
        }

        if !self.selected {
            self.selected = true;
            self.cur_tx = self.tx_queue.pop_front().unwrap_or(0xFF);
            self.cur_rx = 0;
            self.bit_idx = 0;
        }

        let sample_rising = self.config.mode.sample_on_rising();
        let sample_edge = if sample_rising {
            !self.prev_sclk && clk
        } else {
            self.prev_sclk && !clk
        };
        let out_bit = if self.config.msb_first {
            ((self.cur_tx >> (7 - (self.bit_idx & 7))) & 1) != 0
        } else {
            ((self.cur_tx >> (self.bit_idx & 7)) & 1) != 0
        };

        if sample_edge {
            let m = bit_level(mosi, false).unwrap_or(false);
            if self.config.msb_first {
                self.cur_rx = (self.cur_rx << 1) | u8::from(m);
            } else {
                self.cur_rx |= u8::from(m) << self.bit_idx;
            }
            self.bit_idx += 1;
            if self.bit_idx >= self.config.bits_per_word.clamp(1, 8) {
                self.rx_bytes.push(self.cur_rx);
                self.cur_rx = 0;
                self.bit_idx = 0;
                self.cur_tx = self.tx_queue.pop_front().unwrap_or(0xFF);
            }
        }

        self.prev_sclk = clk;
        LogicBit::from_bool(out_bit)
    }
}

// ============================================================================
// 3. I2C Decoder (Open-Drain + Clock Stretching) & Interactive Slave Fixture
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct I2cConfig {
    /// Treat `Z` as pulled-up `1` (true for open-drain I2C buses).
    pub open_drain_pullup: bool,
}

impl I2cConfig {
    pub const fn open_drain() -> Self {
        Self {
            open_drain_pullup: true,
        }
    }
}

/// Decode I2C START, REPEATED START, 7-bit ADDR+R/W, DATA, ACK/NACK, and STOP frames
/// from open-drain `sda` and `scl` streams. Clock stretching (SCL held low arbitrarily long)
/// is naturally handled because sampling occurs purely on SCL rising edges.
pub fn decode_i2c(sda: &[LogicBit], scl: &[LogicBit], config: I2cConfig) -> Vec<ProtocolFrame> {
    let len = sda.len().min(scl.len());
    let mut frames = Vec::new();
    let pullup = config.open_drain_pullup;

    let mut in_txn = false;
    let mut expect_addr = true;
    let mut cur_byte = 0u8;
    let mut bit_idx = 0usize;
    let mut elem_start = 0u64;
    let mut prev_sda = true;
    let mut prev_scl = true;

    for i in 0..len {
        let cur_sda = bit_level(sda[i], pullup).unwrap_or(true);
        let cur_scl = bit_level(scl[i], pullup).unwrap_or(true);

        // START or REPEATED START: SDA falling while SCL stays high
        if prev_scl && cur_scl && prev_sda && !cur_sda {
            let label = if in_txn { "I2C Sr" } else { "I2C START" };
            frames.push(ProtocolFrame {
                protocol: ProtocolKind::I2c,
                start_cycle: i as u64,
                end_cycle: (i + 1) as u64,
                label: label.into(),
                payload_bytes: Vec::new(),
                is_error: false,
                error_reason: None,
            });
            in_txn = true;
            expect_addr = true;
            cur_byte = 0;
            bit_idx = 0;
            elem_start = (i + 1) as u64;
            prev_sda = cur_sda;
            prev_scl = cur_scl;
            continue;
        }

        // STOP: SDA rising while SCL stays high
        if prev_scl && cur_scl && !prev_sda && cur_sda && in_txn {
            frames.push(ProtocolFrame {
                protocol: ProtocolKind::I2c,
                start_cycle: i as u64,
                end_cycle: (i + 1) as u64,
                label: "I2C STOP".into(),
                payload_bytes: Vec::new(),
                is_error: false,
                error_reason: None,
            });
            in_txn = false;
            expect_addr = true;
            bit_idx = 0;
            prev_sda = cur_sda;
            prev_scl = cur_scl;
            continue;
        }

        // Rising edge of SCL samples data or ACK/NACK bit
        if in_txn && !prev_scl && cur_scl {
            if bit_idx == 0 {
                elem_start = i as u64;
            }
            if bit_idx < 8 {
                cur_byte = (cur_byte << 1) | u8::from(cur_sda);
                bit_idx += 1;
            } else {
                // 9th clock = ACK (SDA=0) or NACK (SDA=1)
                let ack = !cur_sda;
                let ack_str = if ack { "ACK" } else { "NACK" };
                let label = if expect_addr {
                    let addr7 = cur_byte >> 1;
                    let rw = if (cur_byte & 1) != 0 { "R" } else { "W" };
                    expect_addr = false;
                    format!("I2C ADDR 0x{addr7:02X} {rw} {ack_str}")
                } else {
                    format!("I2C DATA 0x{cur_byte:02X} {ack_str}")
                };
                frames.push(ProtocolFrame {
                    protocol: ProtocolKind::I2c,
                    start_cycle: elem_start,
                    end_cycle: (i + 1) as u64,
                    label,
                    payload_bytes: vec![cur_byte],
                    is_error: false,
                    error_reason: None,
                });
                cur_byte = 0;
                bit_idx = 0;
            }
        }

        prev_sda = cur_sda;
        prev_scl = cur_scl;
    }

    frames
}

/// Interactive open-drain I2C Slave fixture supporting 7-bit addressing, register writes/reads,
/// ACK/NACK generation, and optional **clock stretching** (holding SCL low for `stretch_cycles`).
#[derive(Debug, Clone)]
pub struct I2cSlaveFixture {
    pub address: u8,
    pub stretch_cycles: u32,
    pub received_bytes: Vec<u8>,
    pub tx_queue: VecDeque<u8>,
    state: I2cSlaveState,
    bit_idx: u8,
    shift_reg: u8,
    is_read: bool,
    stretch_remaining: u32,
    drive_sda_low: bool,
    drive_scl_low: bool,
    prev_sda: bool,
    prev_scl: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum I2cSlaveState {
    Idle,
    RxAddr,
    AckAddr,
    RxData,
    AckData,
    TxData,
    RxMasterAck,
}

impl I2cSlaveFixture {
    pub fn new(address_7bit: u8) -> Self {
        Self {
            address: address_7bit & 0x7F,
            stretch_cycles: 0,
            received_bytes: Vec::new(),
            tx_queue: VecDeque::new(),
            state: I2cSlaveState::Idle,
            bit_idx: 0,
            shift_reg: 0,
            is_read: false,
            stretch_remaining: 0,
            drive_sda_low: false,
            drive_scl_low: false,
            prev_sda: true,
            prev_scl: true,
        }
    }

    pub fn with_clock_stretch(mut self, cycles: u32) -> Self {
        self.stretch_cycles = cycles;
        self
    }

    pub fn push_tx_byte(&mut self, byte: u8) {
        self.tx_queue.push_back(byte);
    }

    /// Step the open-drain slave one cycle.
    /// Input: resolved `(sda, scl)` on the wire.
    /// Output: `(slave_sda_drive, slave_scl_drive)` where `Zero` pulls the bus low and `Z` releases it.
    pub fn tick(&mut self, bus_sda: LogicBit, bus_scl: LogicBit) -> (LogicBit, LogicBit) {
        let sda = bit_level(bus_sda, true).unwrap_or(true);
        let scl = bit_level(bus_scl, true).unwrap_or(true);

        // Handle active clock stretch hold
        if self.stretch_remaining > 0 {
            self.stretch_remaining -= 1;
            self.drive_scl_low = self.stretch_remaining > 0;
            self.prev_sda = sda;
            self.prev_scl = scl;
            return (
                if self.drive_sda_low { LogicBit::Zero } else { LogicBit::Z },
                if self.drive_scl_low { LogicBit::Zero } else { LogicBit::Z },
            );
        }

        // START / REPEATED START
        if self.prev_scl && scl && self.prev_sda && !sda {
            self.state = I2cSlaveState::RxAddr;
            self.bit_idx = 0;
            self.shift_reg = 0;
            self.drive_sda_low = false;
            self.drive_scl_low = false;
        } else if self.prev_scl && scl && !self.prev_sda && sda {
            // STOP
            self.state = I2cSlaveState::Idle;
            self.drive_sda_low = false;
            self.drive_scl_low = false;
        } else if !self.prev_scl && scl {
            // Rising SCL edge: sample master data
            match self.state {
                I2cSlaveState::RxAddr => {
                    self.shift_reg = (self.shift_reg << 1) | u8::from(sda);
                    self.bit_idx += 1;
                }
                I2cSlaveState::RxData => {
                    self.shift_reg = (self.shift_reg << 1) | u8::from(sda);
                    self.bit_idx += 1;
                }
                I2cSlaveState::TxData => {
                    self.bit_idx += 1;
                }
                I2cSlaveState::RxMasterAck => {
                    if sda {
                        // Master NACKed -> done reading
                        self.state = I2cSlaveState::Idle;
                    }
                }
                _ => {}
            }
        } else if self.prev_scl && !scl {
            // Falling SCL edge: update slave outputs / transition states
            match self.state {
                I2cSlaveState::RxAddr if self.bit_idx == 8 => {
                    let addr7 = self.shift_reg >> 1;
                    self.is_read = (self.shift_reg & 1) != 0;
                    if addr7 == self.address {
                        self.drive_sda_low = true; // ACK!
                        self.state = I2cSlaveState::AckAddr;
                        if self.stretch_cycles > 0 {
                            self.stretch_remaining = self.stretch_cycles;
                            self.drive_scl_low = true;
                        }
                    } else {
                        self.drive_sda_low = false;
                        self.state = I2cSlaveState::Idle;
                    }
                }
                I2cSlaveState::AckAddr => {
                    self.bit_idx = 0;
                    if self.is_read {
                        self.shift_reg = self.tx_queue.pop_front().unwrap_or(0xFF);
                        self.drive_sda_low = (self.shift_reg & 0x80) == 0;
                        self.state = I2cSlaveState::TxData;
                    } else {
                        self.drive_sda_low = false;
                        self.shift_reg = 0;
                        self.state = I2cSlaveState::RxData;
                    }
                }
                I2cSlaveState::RxData if self.bit_idx == 8 => {
                    self.received_bytes.push(self.shift_reg);
                    self.drive_sda_low = true; // ACK received byte
                    self.state = I2cSlaveState::AckData;
                    if self.stretch_cycles > 0 {
                        self.stretch_remaining = self.stretch_cycles;
                        self.drive_scl_low = true;
                    }
                }
                I2cSlaveState::AckData => {
                    self.drive_sda_low = false;
                    self.bit_idx = 0;
                    self.shift_reg = 0;
                    self.state = I2cSlaveState::RxData;
                }
                I2cSlaveState::TxData => {
                    if self.bit_idx == 8 {
                        self.drive_sda_low = false;
                        self.state = I2cSlaveState::RxMasterAck;
                    } else {
                        let bit = (self.shift_reg >> (7 - self.bit_idx)) & 1;
                        self.drive_sda_low = bit == 0;
                    }
                }
                I2cSlaveState::RxMasterAck => {
                    self.bit_idx = 0;
                    self.shift_reg = self.tx_queue.pop_front().unwrap_or(0xFF);
                    self.drive_sda_low = (self.shift_reg & 0x80) == 0;
                    self.state = I2cSlaveState::TxData;
                }
                _ => {}
            }
        }

        self.prev_sda = sda;
        self.prev_scl = scl;
        (
            if self.drive_sda_low { LogicBit::Zero } else { LogicBit::Z },
            if self.drive_scl_low { LogicBit::Zero } else { LogicBit::Z },
        )
    }
}

// ============================================================================
// 4. PS/2 Keyboard/Mouse Protocol Decoder
// ============================================================================

/// Decode 11-bit PS/2 frames (`START=0`, 8 data bits LSB-first, odd parity, `STOP=1`)
/// sampled on falling edges of `clk`.
pub fn decode_ps2(clk: &[LogicBit], data: &[LogicBit]) -> Vec<ProtocolFrame> {
    let len = clk.len().min(data.len());
    let mut frames = Vec::new();
    let mut prev_clk = true;
    let mut bits = Vec::with_capacity(11);
    let mut start_cycle = 0u64;

    for i in 0..len {
        let cur_clk = bit_level(clk[i], true).unwrap_or(true);
        let cur_data = bit_level(data[i], true).unwrap_or(true);

        if prev_clk && !cur_clk {
            if bits.is_empty() {
                if cur_data {
                    // Ignore spurious falling edges while idle high
                    prev_clk = cur_clk;
                    continue;
                }
                start_cycle = i as u64;
            }
            bits.push(cur_data);
            if bits.len() == 11 {
                let start_ok = !bits[0];
                let mut byte = 0u8;
                for b in 0..8 {
                    if bits[1 + b] {
                        byte |= 1 << b;
                    }
                }
                let parity_bit = bits[9];
                let stop_ok = bits[10];
                let total_ones = byte.count_ones() + u32::from(parity_bit);
                let parity_ok = (total_ones % 2) == 1;
                let ok = start_ok && parity_ok && stop_ok;
                let reason = if !ok {
                    Some(format!(
                        "PS/2 frame error (start_ok={start_ok}, odd_parity_ok={parity_ok}, stop_ok={stop_ok})"
                    ))
                } else {
                    None
                };
                frames.push(ProtocolFrame {
                    protocol: ProtocolKind::Ps2,
                    start_cycle,
                    end_cycle: (i + 1) as u64,
                    label: format!("PS/2 0x{byte:02X}"),
                    payload_bytes: vec![byte],
                    is_error: !ok,
                    error_reason: reason,
                });
                bits.clear();
            }
        }
        prev_clk = cur_clk;
    }

    frames
}

// ============================================================================
// 5. JTAG IEEE 1149.1 16-State TAP Controller Decoder
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum JtagTapState {
    TestLogicReset,
    RunTestIdle,
    SelectDrScan,
    CaptureDr,
    ShiftDr,
    Exit1Dr,
    PauseDr,
    Exit2Dr,
    UpdateDr,
    SelectIrScan,
    CaptureIr,
    ShiftIr,
    Exit1Ir,
    PauseIr,
    Exit2Ir,
    UpdateIr,
}

impl JtagTapState {
    pub const fn next(self, tms: bool) -> Self {
        use JtagTapState::*;
        match (self, tms) {
            (TestLogicReset, false) => RunTestIdle,
            (TestLogicReset, true) => TestLogicReset,
            (RunTestIdle, false) => RunTestIdle,
            (RunTestIdle, true) => SelectDrScan,
            (SelectDrScan, false) => CaptureDr,
            (SelectDrScan, true) => SelectIrScan,
            (CaptureDr, false) => ShiftDr,
            (CaptureDr, true) => Exit1Dr,
            (ShiftDr, false) => ShiftDr,
            (ShiftDr, true) => Exit1Dr,
            (Exit1Dr, false) => PauseDr,
            (Exit1Dr, true) => UpdateDr,
            (PauseDr, false) => PauseDr,
            (PauseDr, true) => Exit2Dr,
            (Exit2Dr, false) => ShiftDr,
            (Exit2Dr, true) => UpdateDr,
            (UpdateDr, false) => RunTestIdle,
            (UpdateDr, true) => SelectDrScan,
            (SelectIrScan, false) => CaptureIr,
            (SelectIrScan, true) => TestLogicReset,
            (CaptureIr, false) => ShiftIr,
            (CaptureIr, true) => Exit1Ir,
            (ShiftIr, false) => ShiftIr,
            (ShiftIr, true) => Exit1Ir,
            (Exit1Ir, false) => PauseIr,
            (Exit1Ir, true) => UpdateIr,
            (PauseIr, false) => PauseIr,
            (PauseIr, true) => Exit2Ir,
            (Exit2Ir, false) => ShiftIr,
            (Exit2Ir, true) => UpdateIr,
            (UpdateIr, false) => RunTestIdle,
            (UpdateIr, true) => SelectDrScan,
        }
    }
}

/// Decode JTAG TAP `IR` and `DR` shifts across rising edges of `tck`.
pub fn decode_jtag(
    tck: &[LogicBit],
    tms: &[LogicBit],
    tdi: &[LogicBit],
    tdo: Option<&[LogicBit]>,
) -> Vec<ProtocolFrame> {
    let len = tck.len().min(tms.len()).min(tdi.len());
    let mut frames = Vec::new();
    let mut state = JtagTapState::TestLogicReset;
    let mut prev_tck = false;

    let mut shift_bits_tdi: Vec<bool> = Vec::new();
    let mut shift_bits_tdo: Vec<bool> = Vec::new();
    let mut shift_start = 0u64;
    let mut shift_kind = "";

    for i in 0..len {
        let cur_tck = bit_level(tck[i], false).unwrap_or(false);
        if !prev_tck && cur_tck {
            let tms_val = bit_level(tms[i], true).unwrap_or(true);
            let tdi_val = bit_level(tdi[i], false).unwrap_or(false);
            let tdo_val = tdo
                .and_then(|s| s.get(i))
                .and_then(|&b| bit_level(b, false))
                .unwrap_or(false);

            // Sample TDI/TDO while in ShiftIr or ShiftDr (LSB first per IEEE 1149.1)
            if matches!(state, JtagTapState::ShiftIr | JtagTapState::ShiftDr) {
                if shift_bits_tdi.is_empty() {
                    shift_start = i as u64;
                    shift_kind = if state == JtagTapState::ShiftIr {
                        "IR"
                    } else {
                        "DR"
                    };
                }
                shift_bits_tdi.push(tdi_val);
                shift_bits_tdo.push(tdo_val);
            }

            let next_state = state.next(tms_val);

            if matches!(next_state, JtagTapState::UpdateIr | JtagTapState::UpdateDr)
                && !shift_bits_tdi.is_empty()
            {
                let bytes = pack_lsb_bits_to_bytes(&shift_bits_tdi);
                let hex: Vec<String> = bytes.iter().rev().map(|b| format!("{b:02X}")).collect();
                let tdo_note = if tdo.is_some() {
                    let ob = pack_lsb_bits_to_bytes(&shift_bits_tdo);
                    let ohex: Vec<String> = ob.iter().rev().map(|b| format!("{b:02X}")).collect();
                    format!(" TDO:0x{}", ohex.join(""))
                } else {
                    String::new()
                };
                frames.push(ProtocolFrame {
                    protocol: ProtocolKind::Jtag,
                    start_cycle: shift_start,
                    end_cycle: (i + 1) as u64,
                    label: format!(
                        "JTAG {}({}b) TDI:0x{}{}",
                        shift_kind,
                        shift_bits_tdi.len(),
                        hex.join(""),
                        tdo_note
                    ),
                    payload_bytes: bytes,
                    is_error: false,
                    error_reason: None,
                });
                shift_bits_tdi.clear();
                shift_bits_tdo.clear();
            } else if next_state == JtagTapState::TestLogicReset {
                shift_bits_tdi.clear();
                shift_bits_tdo.clear();
            }

            state = next_state;
        }
        prev_tck = cur_tck;
    }

    frames
}

fn pack_lsb_bits_to_bytes(bits: &[bool]) -> Vec<u8> {
    let mut out = vec![0u8; bits.len().div_ceil(8)];
    for (idx, &b) in bits.iter().enumerate() {
        if b {
            out[idx / 8] |= 1 << (idx % 8);
        }
    }
    out
}

// ============================================================================
// 6. CAN 2.0A Standard Frame Decoder (with Bit-Destuffing & CRC-15)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanConfig {
    pub cycles_per_bit: usize,
}

impl Default for CanConfig {
    fn default() -> Self {
        Self { cycles_per_bit: 8 }
    }
}

/// Compute CAN 15-bit CRC polynomial `0x4599` over raw destuffed bits.
pub fn can_crc15(bits: &[bool]) -> u16 {
    let mut crc: u16 = 0;
    for &b in bits {
        let nxt = b ^ (((crc >> 14) & 1) != 0);
        crc = (crc << 1) & 0x7FFF;
        if nxt {
            crc ^= 0x4599;
        }
    }
    crc
}

/// Decode CAN 2.0A frames (SOF, 11-bit ID, RTR, IDE, r0, 4-bit DLC, 0..=8 data bytes, 15-bit CRC)
/// including ISO 11898 bit-destuffing (discarding opposite bit after 5 identical consecutive bits).
pub fn decode_can(bus: &[LogicBit], config: CanConfig) -> Vec<ProtocolFrame> {
    let mut frames = Vec::new();
    let cpb = config.cycles_per_bit.max(1);
    let mut i = 0usize;
    let mut prev_high = true;

    while i < bus.len() {
        let cur = bit_level(bus[i], true).unwrap_or(true);
        // SOF is a dominant (0) bit after recessive (1) idle
        if prev_high && !cur {
            let start_cycle = i as u64;
            let mut destuffed: Vec<bool> = Vec::new();
            let mut raw_idx = 0usize;
            let mut same_run = 0usize;
            let mut last_bit = false;
            let mut expect_stuff = false;
            let mut stuff_err = false;

            // Sample header + max payload + CRC (destuffing applies from SOF through CRC field)
            let mut target_bits = 1 + 11 + 1 + 1 + 1 + 4 + 15; // before DLC known
            let mut dlc_known = false;
            let mut dlc = 0usize;

            while destuffed.len() < target_bits {
                let sample_pos = i + raw_idx * cpb + (cpb / 2);
                if sample_pos >= bus.len() {
                    break;
                }
                let bit = bit_level(bus[sample_pos], true).unwrap_or(true);
                raw_idx += 1;

                if expect_stuff {
                    if bit == last_bit {
                        stuff_err = true;
                    }
                    // Stuff bit counts as the start of the new polarity run
                    last_bit = bit;
                    same_run = 1;
                    expect_stuff = false;
                    continue;
                }

                destuffed.push(bit);
                if destuffed.len() == 1 {
                    last_bit = bit;
                    same_run = 1;
                } else if bit == last_bit {
                    same_run += 1;
                } else {
                    last_bit = bit;
                    same_run = 1;
                }
                if same_run == 5 {
                    expect_stuff = true;
                }

                if !dlc_known && destuffed.len() == 19 {
                    dlc = ((usize::from(destuffed[15])) << 3)
                        | ((usize::from(destuffed[16])) << 2)
                        | ((usize::from(destuffed[17])) << 1)
                        | usize::from(destuffed[18]);
                    dlc = dlc.min(8);
                    dlc_known = true;
                    target_bits = 19 + dlc * 8 + 15;
                }
            }

            if dlc_known && destuffed.len() >= target_bits {
                let mut id = 0u16;
                for &b in &destuffed[1..12] {
                    id = (id << 1) | u16::from(b);
                }
                let mut payload = Vec::with_capacity(dlc);
                for byte_i in 0..dlc {
                    let mut val = 0u8;
                    for bit_i in 0..8 {
                        val = (val << 1) | u8::from(destuffed[19 + byte_i * 8 + bit_i]);
                    }
                    payload.push(val);
                }
                let crc_start = 19 + dlc * 8;
                let mut rx_crc = 0u16;
                for &b in &destuffed[crc_start..crc_start + 15] {
                    rx_crc = (rx_crc << 1) | u16::from(b);
                }
                let calc_crc = can_crc15(&destuffed[..crc_start]);
                let crc_ok = rx_crc == calc_crc;
                let ok = crc_ok && !stuff_err;
                let end_cycle = (i + (raw_idx + 10) * cpb).min(bus.len()) as u64;
                frames.push(ProtocolFrame {
                    protocol: ProtocolKind::Can,
                    start_cycle,
                    end_cycle,
                    label: format!(
                        "CAN ID:0x{id:03X} DLC:{dlc} {}",
                        if ok { "CRC:OK" } else { "CRC:ERR" }
                    ),
                    payload_bytes: payload,
                    is_error: !ok,
                    error_reason: if !ok {
                        Some(format!(
                            "CAN error (crc_ok={crc_ok} rx=0x{rx_crc:04X} calc=0x{calc_crc:04X}, stuff_err={stuff_err})"
                        ))
                    } else {
                        None
                    },
                });
                i = end_cycle as usize;
                prev_high = true;
                continue;
            }
        }
        prev_high = cur;
        i += 1;
    }

    frames
}

// ============================================================================
// 7. PWM Duty-Cycle Decoder
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PwmConfig {
    /// Minimum period in cycles to ignore glitches.
    pub min_period_cycles: usize,
}

/// Decode PWM periods, measuring high-time, total period, and duty percentage (0..=100) per cycle.
pub fn decode_pwm(line: &[LogicBit], config: PwmConfig) -> Vec<ProtocolFrame> {
    let mut frames = Vec::new();
    let min_p = config.min_period_cycles.max(2);

    let mut prev = bit_level(line.first().copied().unwrap_or(LogicBit::Zero), false).unwrap_or(false);
    let mut rise_cycle: Option<usize> = None;
    let mut fall_cycle: Option<usize> = None;

    for (i, &b) in line.iter().enumerate().skip(1) {
        let cur = bit_level(b, false).unwrap_or(false);
        if !prev && cur {
            if let (Some(r), Some(f)) = (rise_cycle, fall_cycle) {
                let period = i - r;
                let high = f - r;
                if period >= min_p {
                    let duty_pct = ((high as f64 / period as f64) * 100.0).round() as u8;
                    frames.push(ProtocolFrame {
                        protocol: ProtocolKind::Pwm,
                        start_cycle: r as u64,
                        end_cycle: i as u64,
                        label: format!("PWM {duty_pct}% ({high}/{period})"),
                        payload_bytes: vec![duty_pct],
                        is_error: false,
                        error_reason: None,
                    });
                }
            }
            rise_cycle = Some(i);
            fall_cycle = None;
        } else if prev && !cur && rise_cycle.is_some() && fall_cycle.is_none() {
            fall_cycle = Some(i);
        }
        prev = cur;
    }

    frames
}

// ============================================================================
// 8. WS2812B Smart-LED 24-bit GRB Pulse-Width Decoder
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ws2812bConfig {
    /// High pulse threshold in cycles: pulses `>= threshold` decode as `1`, shorter decode as `0`.
    pub t1h_threshold_cycles: usize,
    /// Low duration in cycles indicating LED latch/reset between pixel bursts.
    pub reset_low_cycles: usize,
}

impl Default for Ws2812bConfig {
    fn default() -> Self {
        Self {
            t1h_threshold_cycles: 6,
            reset_low_cycles: 40,
        }
    }
}

/// Decode WS2812B 24-bit GRB LED pixel frames from high-pulse durations.
pub fn decode_ws2812b(line: &[LogicBit], config: Ws2812bConfig) -> Vec<ProtocolFrame> {
    let mut frames = Vec::new();
    let mut bits: Vec<bool> = Vec::new();
    let mut pixel_start = 0u64;
    let mut high_run = 0usize;
    let mut low_run = 0usize;

    for (i, &b) in line.iter().enumerate() {
        let lvl = bit_level(b, false).unwrap_or(false);
        if lvl {
            if high_run == 0 && bits.is_empty() {
                pixel_start = i as u64;
            }
            high_run += 1;
            low_run = 0;
        } else {
            if high_run > 0 {
                let bit = high_run >= config.t1h_threshold_cycles;
                bits.push(bit);
                high_run = 0;
                if bits.len() == 24 {
                    let g = bits_msb_to_u8(&bits[0..8]);
                    let r = bits_msb_to_u8(&bits[8..16]);
                    let bl = bits_msb_to_u8(&bits[16..24]);
                    frames.push(ProtocolFrame {
                        protocol: ProtocolKind::Ws2812b,
                        start_cycle: pixel_start,
                        end_cycle: (i + 1) as u64,
                        label: format!("WS2812B GRB(#{r:02X}{g:02X}{bl:02X})"),
                        payload_bytes: vec![g, r, bl],
                        is_error: false,
                        error_reason: None,
                    });
                    bits.clear();
                }
            }
            low_run += 1;
            if low_run >= config.reset_low_cycles && !bits.is_empty() {
                bits.clear();
            }
        }
    }

    frames
}

fn bits_msb_to_u8(bits: &[bool]) -> u8 {
    let mut v = 0u8;
    for &b in bits {
        v = (v << 1) | u8::from(b);
    }
    v
}

// ============================================================================
// 9. Tier 6 Capstone Mystery Protocol Decoder (Manchester / Differential)
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MysteryEncoding {
    /// IEEE 802.3 Manchester: `0` = High->Low mid-bit transition, `1` = Low->High mid-bit transition.
    #[default]
    ManchesterIeee,
    /// Thomas Manchester: `0` = Low->High, `1` = High->Low.
    ManchesterThomas,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MysteryConfig {
    pub encoding: MysteryEncoding,
    /// Half-bit period in cycles (full bit cell = `2 * half_bit_cycles`).
    pub half_bit_cycles: usize,
    /// Expected 8-bit sync preamble byte (e.g. `0xA5`).
    pub sync_byte: u8,
    /// Expected payload byte count following `sync_byte`.
    pub payload_len: usize,
    /// If true, expect a trailing XOR checksum byte covering `payload`.
    pub has_xor_checksum: bool,
}

impl Default for MysteryConfig {
    fn default() -> Self {
        Self {
            encoding: MysteryEncoding::ManchesterIeee,
            half_bit_cycles: 4,
            sync_byte: 0xA5,
            payload_len: 1,
            has_xor_checksum: true,
        }
    }
}

/// Encode a Mystery Manchester packet into a `Vec<LogicBit>` (useful for fixtures and tests).
pub fn encode_mystery_packet(payload: &[u8], config: MysteryConfig) -> Vec<LogicBit> {
    let mut bytes = Vec::with_capacity(1 + payload.len() + usize::from(config.has_xor_checksum));
    bytes.push(config.sync_byte);
    bytes.extend_from_slice(payload);
    if config.has_xor_checksum {
        let csum = payload.iter().fold(0u8, |acc, &b| acc ^ b);
        bytes.push(csum);
    }

    let hb = config.half_bit_cycles.max(1);
    let mut out = Vec::new();
    for byte in bytes {
        for shift in (0..8).rev() {
            let bit = ((byte >> shift) & 1) != 0;
            let (first, second) = match (config.encoding, bit) {
                (MysteryEncoding::ManchesterIeee, false) => (LogicBit::One, LogicBit::Zero),
                (MysteryEncoding::ManchesterIeee, true) => (LogicBit::Zero, LogicBit::One),
                (MysteryEncoding::ManchesterThomas, false) => (LogicBit::Zero, LogicBit::One),
                (MysteryEncoding::ManchesterThomas, true) => (LogicBit::One, LogicBit::Zero),
            };
            for _ in 0..hb {
                out.push(first);
            }
            for _ in 0..hb {
                out.push(second);
            }
        }
    }
    out
}

/// Decode Tier 6 Mystery Protocol Manchester-encoded framed packets (`sync_byte + payload + optional XOR checksum`).
pub fn decode_mystery(line: &[LogicBit], config: MysteryConfig) -> Vec<ProtocolFrame> {
    let mut frames = Vec::new();
    let hb = config.half_bit_cycles.max(1);
    let full = hb * 2;
    let total_bytes = 1 + config.payload_len + usize::from(config.has_xor_checksum);
    let total_bits = total_bytes * 8;
    let packet_cycles = total_bits * full;

    if line.len() < packet_cycles {
        return frames;
    }

    let mut pos = 0usize;
    while pos + packet_cycles <= line.len() {
        // Try decoding 8-bit sync word starting at `pos`
        let mut sync_bits = [false; 8];
        let mut valid_manchester = true;

        for b in 0..8 {
            let first = line[pos + b * full + hb / 2];
            let second = line[pos + b * full + hb + hb / 2];
            match decode_manchester_pair(first, second, config.encoding) {
                Some(v) => sync_bits[b] = v,
                None => {
                    valid_manchester = false;
                    break;
                }
            }
        }

        if valid_manchester && bits_msb_to_u8(&sync_bits) == config.sync_byte {
            let mut decoded_bytes = Vec::with_capacity(total_bytes);
            decoded_bytes.push(config.sync_byte);
            let mut ok = true;

            for byte_idx in 1..total_bytes {
                let mut byte_bits = [false; 8];
                for b in 0..8 {
                    let bit_num = byte_idx * 8 + b;
                    let first = line[pos + bit_num * full + hb / 2];
                    let second = line[pos + bit_num * full + hb + hb / 2];
                    match decode_manchester_pair(first, second, config.encoding) {
                        Some(v) => byte_bits[b] = v,
                        None => {
                            ok = false;
                            break;
                        }
                    }
                }
                if !ok {
                    break;
                }
                decoded_bytes.push(bits_msb_to_u8(&byte_bits));
            }

            if ok {
                let payload = decoded_bytes[1..1 + config.payload_len].to_vec();
                let mut err_reason = None;
                let mut csum_ok = true;
                if config.has_xor_checksum {
                    let expected = payload.iter().fold(0u8, |acc, &x| acc ^ x);
                    let got = *decoded_bytes.last().unwrap();
                    if got != expected {
                        csum_ok = false;
                        err_reason = Some(format!(
                            "Mystery checksum mismatch: expected 0x{expected:02X}, got 0x{got:02X}"
                        ));
                    }
                }
                let hex: Vec<String> = payload.iter().map(|b| format!("{b:02X}")).collect();
                frames.push(ProtocolFrame {
                    protocol: ProtocolKind::Mystery,
                    start_cycle: pos as u64,
                    end_cycle: (pos + packet_cycles) as u64,
                    label: format!("MYSTERY [{}]", hex.join(" ")),
                    payload_bytes: payload,
                    is_error: !csum_ok,
                    error_reason: err_reason,
                });
                pos += packet_cycles;
                continue;
            }
        }

        pos += 1;
    }

    frames
}

fn decode_manchester_pair(
    first: LogicBit,
    second: LogicBit,
    encoding: MysteryEncoding,
) -> Option<bool> {
    let a = bit_level(first, false)?;
    let b = bit_level(second, false)?;
    if a == b {
        return None; // Manchester violation (no mid-bit transition)
    }
    match encoding {
        MysteryEncoding::ManchesterIeee => Some(!a && b),
        MysteryEncoding::ManchesterThomas => Some(a && !b),
    }
}

/// Convenience summary map of decoded frame counts per [`ProtocolKind`].
pub fn summarize_protocol_frames(frames: &[ProtocolFrame]) -> BTreeMap<ProtocolKind, usize> {
    let mut counts = BTreeMap::new();
    for f in frames {
        *counts.entry(f.protocol).or_default() += 1;
    }
    counts
}
