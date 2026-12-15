# BitLevel

**BitLevel** is a native desktop learning environment and engineering game built in **Rust** and **GPUI**. It takes learners from foundational Boolean logic gates all the way to synthesizable Verilog RTL, custom CPU architecture, assembly/C compilation, and cycle-accurate ASIC protocol emulation.

## Learning Progression

1. **Combinational Logic** — Build gates, multiplexers, decoders, adders, and ALUs from NAND primitives while optimizing gate count and propagation delay.
2. **Sequential Logic & Timing** — Design latches, flip-flops, registers, counters, and finite state machines with live timing diagrams.
3. **Verilog RTL Bridge** — Transition between visual schematics and synthesizable Verilog modules, backed by waveform inspection and automated testbenches.
4. **CPU Architecture & Custom ISA** — Assemble a complete programmable processor with datapath, control unit, register file, memory, and pipelining concepts.
5. **Assembly & High-Level Abstraction** — Write programs using a built-in assembler and a tiny C-subset compiler targeting your custom ISA.
6. **ASIC Protocol Emulator** — Build a pin-timing programmable core capable of bit-banging and emulating real hardware protocols (UART, SPI, I2C, and stretch protocols) under realistic area and timing budgets.

## Stack

- **Language:** Rust
- **UI Framework:** [GPUI](https://gpui.rs/)
- **Workflow:** Interactive schematic canvas, live waveform viewer, embedded code editor, and seamless external editor sync.

## Status

Initial repository setup complete. Workspace crates and simulation/UI architecture are under active development.
