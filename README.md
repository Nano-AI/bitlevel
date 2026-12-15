# BitLevel

**BitLevel** is a native desktop hardware engineering studio and campaign built in pure **Rust** and **[GPUI](https://gpui.rs/)**. Taking learners from a single NAND gate to synthesizable Verilog RTL, a custom 16-bit RISC CPU, an assembler and Tiny-C compiler, and a cycle-exact ASIC protocol emulator, BitLevel runs everything locally with zero external EDA binaries required.

---

## Key Features

- **Solder-Mask Flight Bench UI**
  - Bundled **Barlow Condensed** display typography and **JetBrains Mono** technical typography, real directional-light elevation (`BoxShadow` and `linear_gradient` bevels), and backlit rectangular annunciator lamps across the interface.
  - Green-black solder-mask PCB canvas with **45° chamfered copper traces**, copper pads, perimeter drafting rulers, a corner PCB title block, edge-sweep transition animation (zero idle animation frames), smooth trackpad pan, and pinch-to-zoom.
  - Vector **ANSI logic gates** (`AND`/`NAND`, `OR`/`NOR`, `XOR`/`XNOR`, `NOT`/`BUF`/`TRIBUF`, `MUX2`), beveled rocker `INPUT` switches, rectangular backlit annunciator `OUTPUT`/`PROBE` modules, chamfered crystal `CLK` cans, and matte ceramic DIP ICs with gold pins.

- **KSP-Style Hardware Parts Bay**
  - Far-left **56px vertical category rail** (`I/O`, `GATES`, `CHIPS`/`CODE`, `MEM`, `DISP`, `CUST`) paired with a collapsible **240px hardware bay** (`Tab`, responsive flyout on narrow windows).
  - Sculpted **`104×116` 2-column part cards** rendered with the same vector hardware painter as the PCB, hover specification tooltips, locked future-mission preview cards (`OPENS IN X.YY`), drag-and-drop placement with snapping ghost, and double-click placement.
  - Package custom circuits into immutable versioned ICs (`IC@v1`, `IC@v2`) with single-step undo/redo.

- **72px Mission Bar, 300px Interactive Machine Bay & Live Payoff**
  - **72px Avionics Mission Bar** showing the tier mission patch, uppercase mission codename, full goal statement, rectangular checks bar-graph, `BRIEF` flight manual toggle, and `TEST CIRCUIT` trigger.
  - **300px Interactive Machine Bay** featuring **26 live animated contraptions** across all **88 campaign missions** (starting on `1.01` with the Silo Launch Interlock and scaling through docking latches, elevators, arcade scoreboards, 7-segment benches, flight computers, OLED panels, and serial terminals) wired directly to your circuit's live I/O.
  - **Live Circuit Payoff Runs** step your verified circuit through real mission scenarios before awarding Bronze, Silver, Gold, or Silicon medals.
  - **Docked Rectangular Annunciator Test Panel** replaces circular dots with backlit rectangular `0`/`1`/`X`/`Z` lenses, hazard-striped mismatch indicators, and clickable input columns.

- **Verilog → Hardware Mode & Verilog Studio**
  - Built-in topological **`netlist_to_schematic` layout engine** synthesizes Verilog as you type (250ms debounce) and lays out live physical gates, 45° copper traces, and stable node positions across incremental edits.
  - **Bidirectional line ↔ gate highlighting**: moving the cursor in Verilog highlights the synthesized gates on the PCB, and clicking a gate on the PCB jumps to its source span.
  - **Forced-Verilog Tier 3 missions**, **Replay-in-Verilog** unlocked across Tier 1 and Tier 2 missions, and a dedicated **Verilog Studio** sandbox (`--sandbox 3` or from the Campaign Map) with switches, buttons, LEDs, dual 7-segment hex displays, and pixel output.

- **88-Level, 6-Tier Campaign & 4 Sandboxes**
  - **64 Core Spine missions** (Tier 1 includes two warm-ups, `1.02a` OR-from-NAND and `1.05a` two-way chooser), **18 Side-Quests & Stretch Bosses**, and **6 Fast-Track Placement Trials** (`T1-SKIP` to `T6-SKIP`), with a 4-tier hint system (*Concept Primer* → *Socratic Prompt* → *Blueprint Skeleton* → *Worked Solution* + *Apply Reference Solution*).
  - **25 Verified Reference Library ICs** (`NOT`, `ALU8`, `FIFO_8x8`, `BL16_CPU`, `BITPIO_CORE`, `PROTOCOL_ASIC_TOP`, and more), **4 Sandbox Labs** (*Logic & RTL*, *BL-16 Computer*, *Tiny Tapeout ASIC*, *Verilog Studio*), an interactive Campaign Map (`Cmd+M`), and crash-safe atomic persistence.

- **Built-In VIM Modal Code Editor & External Editor Sync**
  - Tree-sitter syntax-highlighted editor (`Cmd+B`) in **Split**, **Float**, or **Full** layouts for **Verilog RTL (`.v`)**, **BL-16 Assembly (`.asm`)**, **BitPIO Assembly (`.pio`)**, and **Tiny-C (`.c`)**.
  - Optional built-in **VIM modal engine** (`Normal`, `Insert`, `Visual`, and `:w`/`:q`/`:wq` `Command` modes) plus a 3-pane **Tiny-C → IR → BL-16 ASM** compiler view.
  - **One-Click "Open in Zed"** (also supports VS Code and `$EDITOR`): mirrors active source files to disk and hot-reloads on save via `notify` with hash-based echo suppression.

- **Self-Contained Verilog Synthesizer, Linter, STA/CDC, Logic Analyzer & Tiny Tapeout Export**
  - Rust Verilog-2005 / SystemVerilog-subset lexer, parser, hardware linter, gate-level synthesizer, source-span attribution, STA setup/hold & 2-FF CDC checks, and mutation fault-injection scoring.
  - Multi-channel **Logic Analyzer** oscilloscope with time-travel scrubbing, **IEEE VCD export**, and wire-level decoders for **UART**, **SPI (Modes 0–3)**, **I2C**, **PS/2**, **JTAG**, **CAN**, **PWM**, **WS2812B**, and **Mystery Manchester**.
  - **Tiny Tapeout IHP 130nm Floorplan** (`8×4` 32-tile, 32,000 standard-cell die visualizer), deterministic single-netlist multi-firmware `NetlistHash` enforcement on the 9-instruction **BitPIO** core, and one-click bundle export (`tt_um_bitlevel_asic.v`, `test.py`, `info.yaml`).

---

## 6-Tier Learning Progression

| Tier | Focus | Core Topics & Capstone |
| :--- | :--- | :--- |
| **Tier 1** | **Combinational Logic** | NAND primitives, basic gates, Boolean minimization & K-maps, MUX/decoders, adders, shifters, 8-bit ALU |
| **Tier 2** | **Sequential Logic & Timing** | SR/D latches, D flip-flops, registers, counters, register file, setup/hold timing, Moore/Mealy FSMs, 2-FF CDC sync, synchronous FIFO |
| **Tier 3** | **Verilog RTL Bridge** | Live Verilog → Hardware synthesis, structural & behavioral RTL, latch/hazard linting, parameterized modules, mutation-scored testbenches, 16-bit RTL datapath |
| **Tier 4** | **CPU Architecture (`BL-16`)** | Phased 16-bit RISC datapath assembly, custom ISA opcode slots, single-cycle vs. 3-stage pipelined execution (forwarding, stalls, branch flush), cache concepts |
| **Tier 5** | **Assembly & Tiny-C** | Two-pass BL-16 assembler, stack frames & recursion, MMIO & interrupts, Tiny-C → IR → ASM transparent compiler |
| **Tier 6** | **ASIC Protocol Emulator** | 9-instruction cycle-exact `BitPIO` core (`.side()`, `[delay]`, OSR/ISR, TX/RX FIFOs, open-drain `pindirs`), single-netlist UART/SPI/I2C/Mystery verification, stretch bosses (PS/2, JTAG, CAN, USB-LS, 10M Ethernet), 32K-cell Tiny Tapeout export |

---

## Workspace Architecture

BitLevel is organized as a 6-crate Rust 2024 workspace separating pure simulation and compiler crates from the native GPUI desktop application:

| Crate | Purpose | Key Responsibilities |
| :--- | :--- | :--- |
| `crates/bitlevel-core` | Shared IR & Domain Model | 4-state `LogicBit`/`LogicVec`, canonical `Netlist` IR, deterministic `NetlistHash`, `SchematicGraph` & versioned `IC@vN`, `CellMetrics` (32K-cell budget), unified `Diagnostic`, `Bl16`/`BitPio` ISA encodings, `WaveformTrace` + VCD export, `Level`/`PlayerProgress` types |
| `crates/bitlevel-sim` | Simulation & Protocol Engine | Compiled levelized 4-state `SimEngine` with O(1) time-travel snapshots, schematic DRC compiler, STA setup/hold & CDC analyzer, `Bl16Cpu` (single-cycle + 3-stage pipelined), cycle-exact `BitPioMachine`, wire-level protocol decoders & fixtures, unified verification harness |
| `crates/bitlevel-hdl` | Verilog Frontend & Synthesizer | Self-contained Verilog-2005/SV-subset lexer, parser, hardware linter, gate-level synthesizer with `cell_spans` attribution, bidirectional `Schematic`/`Netlist` → Verilog emitter, mutation fault injector, Tiny Tapeout bundle exporter |
| `crates/bitlevel-asm` | Assembler & Tiny-C Compiler | Two-pass BL-16 RISC assembler/disassembler with custom ISA remapping, BitPIO timing ISA assembler + reference protocol firmware, transparent Tiny-C → Three-Address IR → BL-16 compiler with line-span maps |
| `crates/bitlevel-curriculum` | Campaign & Progress Store | 88-mission declarative 6-tier campaign catalog (`missions.rs`), 4-tier progressive hints, 25 Reference Library ICs, Fast-Track placement trials, 4 sandbox presets (including Verilog Studio), crash-safe atomic JSON `ProgressStore` |
| `crates/bitlevel-ui` | Native GPUI Desktop App | `bitlevel` binary built on `gpui-kit`, Solder-Mask Flight Bench materials & bundled fonts, 72px `mission_bar`, KSP `parts_bay`, 45° copper `schematic_canvas`, `verilog_layout` engine, 26-machine `contraptions` bay & `payoff` runner, VIM `code_editor`, annunciator `truth_table_strip`, `campaign_map`, `waveform_view`, `inspector_panel`, and `asic_floorplan` |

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

# Jump directly into a specific view, mission, or sandbox
cargo run -p bitlevel-ui -- --view campaign
cargo run -p bitlevel-ui -- --view workbench --level 1.01
cargo run -p bitlevel-ui -- --view workbench --level 3.01
cargo run -p bitlevel-ui -- --view asic --level 6.01
cargo run -p bitlevel-ui -- --sandbox 3
```

#### CLI Launch Options

| Flag | Values | Description |
| :--- | :--- | :--- |
| `--view` | `campaign`, `workbench`, `asic` | Open directly in the Campaign Map, Workbench, or ASIC Die Floorplan |
| `--level` | `<id>` (e.g., `1.01`, `3.01`, `6.01`) | Load a specific campaign mission on startup |
| `--sandbox` | `0`, `1`, `2`, `3` | Launch Logic & RTL (`0`), BL-16 Computer (`1`), Tiny Tapeout ASIC (`2`), or Verilog Studio (`3`) |

### Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Cmd+Enter` | Test & Verify current mission |
| `Cmd+1` / `Cmd+2` / `Cmd+3` | Switch bench mode (`BUILD` / `VERILOG → HARDWARE` / `FIRMWARE`) |
| `Cmd+B` / `Cmd+K` | Toggle Split / Float Code Editor (with optional VIM mode) |
| `Cmd+M` | Toggle Campaign Map |
| `Cmd+W` | Toggle Logic Analyzer Waveform Oscilloscope |
| `Tab` / `Shift+Tab` | Move keyboard focus between buttons (amber ring); `Enter` / `Space` press the focused one. Dialogs keep focus inside until closed |
| `1`–`6` | Jump to Parts Bay category slot (when not typing in code) |
| `?` / `Cmd+/` | Toggle Mission Brief & 4-tier Hint Sheet |
| `Cmd+E` | Open active source file in Zed (or configured external editor) |
| `Cmd+Z` / `Cmd+Shift+Z` | Undo / Redo schematic edits (when not typing in code) |
| `Space` | Step simulation clock by 1 cycle (when not typing in code) |
| `Esc` | Dismiss active overlay, brief sheet, float editor, or wiring drag |

### Lint Check

```bash
cargo clippy --workspace --all-targets -- -D warnings
```

---

## License

Dual-licensed under **Apache-2.0** or **MIT** at your option.
