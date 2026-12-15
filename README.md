# BitLevel

**BitLevel** is a native desktop hardware engineering studio and gamified learning environment built in pure **Rust** and **[GPUI](https://gpui.rs/)**. Inspired by *Turing Complete* and programmable ASIC protocol-emulation challenges (such as Tiny Tapeout / IHP 130nm 32K-cell tapeouts), BitLevel guides learners continuously from a single NAND gate to synthesizable Verilog RTL, a custom 16-bit RISC CPU, an assembler and Tiny-C compiler, and a cycle-exact ASIC protocol emulator — with **zero external EDA binaries required**.

---

## Key Features

- **86-Level, 6-Tier Engineering Campaign**
  - **62 Core Spine levels** + **18 Side-Quests & Stretch Bosses** + **6 Fast-Track Placement Trials** (`T1-SKIP`–`T6-SKIP`) so experienced engineers can test out of foundational tiers while beginners get full scaffolding.
  - **4-Tier Progressive Hint System** (*Concept Primer* → *Socratic Prompt* → *Blueprint Skeleton* → *Worked Solution* + one-click *Apply Reference Solution*) — never leaves learners stuck.
  - **25 Verified Reference Library ICs** (from `NOT` and `ALU8` to `FIFO_8x8`, `BL16_CPU`, `BITPIO_CORE`, and `PROTOCOL_ASIC_TOP`), plus **3 Sandbox Labs** (*Logic & RTL*, *BL-16 Computer*, *Tiny Tapeout ASIC*) and a *Free Explore (Unlock All)* toggle.
  - **Medals, XP & Crash-Safe Persistence**: Bronze, Silver, Gold, and Silicon efficiency medals scored on gate count, critical-path delay, cycles, and standard-cell budget, saved atomically to local storage.

- **Anodized Silicon Bench UI & Vector Hardware Canvas**
  - Full-bleed matte graphite PCB board (85%+ viewport) with a minimal 38px top bar, progressive disclosure, and an interactive **Constellation Map** campaign view (`Cmd+M`).
  - Pure GPUI vector **ANSI curved logic gates** (`AND`/`NAND`, `OR`/`NOR`, `XOR`/`XNOR`, `NOT`/`BUF`/`TRIBUF`, `MUX2`), tactile clickable rocker `INPUT` switches, 3-layer glowing dome LED `OUTPUT`/`PROBE` lamps, crystal `CLK` oscillators, and Pin-1 notched DIP IC chips with gold lead pins.
  - Progressive floating **drag-and-drop vector component dock** (only unlocked gates shown), live snapping placement ghost, smooth trackpad pan / pinch-to-zoom, dual drag-or-click Manhattan wiring, animated active signal pulses, and live **Schematic ↔ Verilog RTL Mirror**.
  - **Tactile Hardware Toys & Live LED Truth Table**: clickable compact LED truth table strip (click any row to drive live inputs) plus progressive hardware output displays — dual-digit **7-Segment LEDs**, **16×16 RGB Pixel Screen**, and **Phosphor Serial CRT** terminal.
  - Package custom circuits into immutable versioned ICs (`IC@v1`, `IC@v2`) with single-step drag undo/redo.

- **Built-In VIM Modal Code Editor (Split / Float / Full) & External Sync**
  - Toggle the syntax-highlighted Tree-sitter code editor (`Cmd+B`) in **Split**, **Float**, or **Full** layout modes for **Verilog RTL (`.v`)**, **BL-16 Assembly (`.asm`)**, **BitPIO Assembly (`.pio`)**, and **Tiny-C (`.c`)**.
  - Optional built-in **VIM modal engine** (`Normal`, `Insert`, `Visual`, and `:w`/`:q`/`:wq` `Command` modes with `hjkl`, `w`/`b`/`e`, `gg`/`G`, `dd`/`yy`/`p`/`x`, `u`/`Ctrl+r`).
  - **3-Pane Transparent Compiler View**: edit Tiny-C and watch live Three-Address IR and PC-annotated BL-16 Assembly update side by side with source-line mapping.
  - **One-Click "Open in Zed"** (also supports VS Code and `$EDITOR`): mirrors active level source files to disk and hot-reloads + recompiles immediately on save via `notify` with hash-based echo suppression.

- **Self-Contained Verilog Synthesizer, Hardware Linter, STA/CDC & Mutation Testing**
  - Built-in Rust Verilog-2005 / SystemVerilog-subset lexer, parser, linter, and gate-level synthesizer (`assign`, `always_comb`, `always_ff`, `if`/`case`, `for` loops, parameterized submodules, tri-state buses, adders, comparators, barrel shifters).
  - Real hardware diagnostics for inferred latches, blocking/non-blocking hazards, width mismatches, multi-driver contention, static timing setup/hold analysis, and 2-FF clock-domain crossing checks.
  - Automated fault-injection mutation testing scores testbench thoroughness against stuck-at-0, stuck-at-1, inverted-gate, and swapped-branch mutants.

- **Multi-Channel Logic Analyzer & Wire-Level Protocol Decoders**
  - Interactive oscilloscope with 1-bit square waves, multi-bit hex/bin/ASCII bus bands, time-travel cycle scrubbing (`seek_cycle`), and **IEEE VCD export**.
  - Decodes live wire waveforms for **UART**, **SPI (Modes 0–3)**, **I2C (open-drain + clock stretching)**, **PS/2**, **JTAG**, **CAN**, **PWM**, **WS2812B**, and **Mystery Manchester** protocols directly in the waveform overlay.

- **Tiny Tapeout IHP 130nm Silicon Floorplan & Tapeout Exporter**
  - Live **8×4 (32-tile, 32,000 standard-cell)** die floorplan visualizer with `ui_in`/`uo_out`/`uio` bond pads and area-budget gauge.
  - Deterministic structural `NetlistHash` enforces the single-netlist multi-firmware ASIC rule: one fixed RTL hardware image running UART, SPI, I2C, and Mystery protocols via firmware swap on the 9-instruction cycle-exact **BitPIO** core.
  - One-click **Export Tiny Tapeout Bundle** writes `tt_um_bitlevel_asic.v`, a ready-to-run `test.py` cocotb testbench, and `info.yaml`.

---

## 6-Tier Learning Progression

| Tier | Focus | Core Topics & Capstone |
| :--- | :--- | :--- |
| **Tier 1** | **Combinational Logic** | NAND primitives, basic gates, Boolean minimization & K-maps, MUX/decoders, adders, shifters, 8-bit ALU |
| **Tier 2** | **Sequential Logic & Timing** | SR/D latches, D flip-flops, registers, counters, register file, setup/hold timing, Moore/Mealy FSMs, 2-FF CDC sync, synchronous FIFO |
| **Tier 3** | **Verilog RTL Bridge** | Schematic ↔ Verilog mirror, structural & behavioral RTL, latch/hazard linting, parameterized modules, mutation-scored testbenches, 16-bit RTL datapath |
| **Tier 4** | **CPU Architecture (`BL-16`)** | Phased 16-bit RISC datapath assembly, custom ISA opcode slots, single-cycle vs. 3-stage pipelined execution (forwarding, stalls, branch flush), cache concepts |
| **Tier 5** | **Assembly & Tiny-C** | Two-pass BL-16 assembler, stack frames & recursion, MMIO & interrupts, Tiny-C → IR → ASM transparent compiler |
| **Tier 6** | **ASIC Protocol Emulator** | 9-instruction cycle-exact `BitPIO` core (`.side()`, `[delay]`, OSR/ISR, TX/RX FIFOs, open-drain `pindirs`), single-netlist UART/SPI/I2C/Mystery verification, stretch bosses (PS/2, JTAG, CAN, USB-LS, 10M Ethernet), 32K-cell Tiny Tapeout export |

---

## Workspace Architecture

BitLevel is organized as a 6-crate Rust 2024 workspace separating pure simulation/compiler crates from the native GPUI desktop application:

| Crate | Purpose | Key Responsibilities |
| :--- | :--- | :--- |
| `crates/bitlevel-core` | Shared IR & Domain Model | 4-state `LogicBit`/`LogicVec`, canonical `Netlist` IR, deterministic `NetlistHash`, `SchematicGraph` & versioned `IC@vN`, `CellMetrics` (32K-cell budget), unified `Diagnostic`, `Bl16`/`BitPio` ISA encodings, `WaveformTrace` + VCD export, `Level`/`PlayerProgress` types |
| `crates/bitlevel-sim` | Simulation & Protocol Engine | Compiled levelized 4-state `SimEngine` with O(1) time-travel snapshots, schematic DRC compiler, STA setup/hold & CDC analyzer, `Bl16Cpu` (single-cycle + 3-stage pipelined), cycle-exact `BitPioMachine`, wire-level protocol decoders & fixtures, unified verification harness |
| `crates/bitlevel-hdl` | Verilog Frontend & Synthesizer | Self-contained Verilog-2005/SV-subset lexer, parser, hardware linter, gate-level synthesizer, bidirectional `Schematic`/`Netlist` → Verilog emitter, mutation fault injector, Tiny Tapeout bundle exporter |
| `crates/bitlevel-asm` | Assembler & Tiny-C Compiler | Two-pass BL-16 RISC assembler/disassembler with custom ISA remapping, BitPIO timing ISA assembler + reference protocol firmware, transparent Tiny-C → Three-Address IR → BL-16 compiler with line-span maps |
| `crates/bitlevel-curriculum` | Campaign & Progress Store | 86-level declarative 6-tier campaign catalog, 4-tier progressive hints, 25 Reference Library ICs, Fast-Track placement trials, 3 sandbox presets, crash-safe atomic JSON `ProgressStore` |
| `crates/bitlevel-ui` | Native GPUI Desktop App | `bitlevel` binary built on `gpui-kit`, Anodized Silicon Bench UI, vector ANSI `gate_shapes` & drag-and-drop `schematic_canvas`, built-in `vim_editor` + Split/Float Tree-sitter `code_editor`, live LED `truth_table_strip`, `hardware_displays` (7-Seg, 16×16 RGB, Serial CRT), `campaign_map` Constellation Map, `waveform_view` oscilloscope, `inspector_panel`, and `asic_floorplan` |

---

## Building, Testing & Running

### Prerequisites

- **Rust toolchain** (Edition 2024; verified on `rustc 1.98+`)
- **macOS**: Xcode Command Line Tools with Metal toolchain (`xcrun metal`) for GPUI rendering
- *(Optional)* **Zed** or **VS Code** installed for one-click external-editor live sync

### Run the Full Test Suite

```bash
cargo test --workspace
```

### Launch BitLevel

```bash
# Development build (optimized GPUI & simulation crates for responsive interaction)
cargo run -p bitlevel-ui

# Full release build
cargo run --release -p bitlevel-ui

# Jump directly into a specific view, level, or sandbox
cargo run -p bitlevel-ui -- --view campaign
cargo run -p bitlevel-ui -- --view workbench --level T1-01
cargo run -p bitlevel-ui -- --view asic --level T6-01
cargo run -p bitlevel-ui -- --sandbox 0
```

#### CLI Launch Options

| Flag | Values | Description |
| :--- | :--- | :--- |
| `--view` | `campaign`, `workbench`, `asic` | Open directly in the Campaign Tech-Tree, Workbench, or ASIC Die Floorplan |
| `--level` | `<id>` (e.g., `T1-01`, `T6-01`) | Load a specific campaign level on startup |
| `--sandbox` | `0`, `1`, `2` | Launch directly into Logic & RTL (`0`), BL-16 Computer (`1`), or Tiny Tapeout ASIC (`2`) Sandbox |

### Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Cmd+Enter` | Verify & Submit current level |
| `Cmd+B` / `Cmd+K` | Toggle Split / Float Code Editor (with optional VIM mode) |
| `Cmd+M` / `Cmd+1` | Open Constellation Campaign Map |
| `Cmd+2` / `Cmd+3` | Switch to Workbench / ASIC Die pop-out |
| `Cmd+W` | Toggle Logic Analyzer Waveform Oscilloscope |
| `?` / `Cmd+/` | Toggle Guide & 4-tier Hints pop-out |
| `Cmd+E` | Open active source file in Zed (or configured external editor) |
| `Cmd+Z` / `Cmd+Shift+Z` | Undo / Redo schematic edits (when not typing in a code editor) |
| `Space` | Step simulation clock by 1 cycle (when not typing in a code editor) |
| `Esc` | Dismiss active pop-out, float editor, banner, or wiring drag |

### Lint Check

```bash
cargo clippy --workspace --all-targets -- -D warnings
```

---

## License

Dual-licensed under **Apache-2.0** or **MIT** at your option.
