# Doom on your own CPU — design

Date: 2026-12-15 · Status: awaiting final approval

## Intent

"Doom runs on X" is the oldest joke in hardware. BitLevel's version: **the 1993 Doom runs on a
32-bit CPU the player designed inside BitLevel.** It is the campaign's finale and the proof of
what the game teaches: from a NAND gate to a machine that runs a real game.

Reference point the user showed: Turing Complete's community build, where a player-built 32-bit
CPU (MIPS-style decoder) runs `doomgeneric` at ~6.5 MHz simulated, with a 320×200 screen and a
text console on the board. We do the same thing with our own UI and a guided path to it.

**It only counts if the player's CPU executes every instruction.** No native Doom fallback.

## Goals

1. A player can design an RV32IM CPU (in Verilog or on the board), plug it into the **Doom
   machine** on the board, load their own `DOOM1.WAD`/`DOOM.WAD`, and play Doom slowly but
   recognisably (target ~1 frame/s, goal 2–4 frames/s on an Apple-silicon Mac; see the speed
   bar in §4).
2. **Sandbox challenge** ("Run Doom") available first: spec + test kit + Doom cartridge.
3. **Tier 7 campaign** ("The 32-bit Machine"), guided like Tier 1 (debrief, objective, steps,
   concept cards), ending in mission 7.10 "DOOM".
4. A reference RV32IM CPU written in BitLevel Verilog proves the chain works end to end (it is
   the hidden reference solution for 7.10 and the README screenshot).

## Non-goals

- Doom 64, Doom II-specific features, sound, music, networking, savegames (stubbed).
- Requiring a pipelined CPU. A single-cycle core is enough and is what Tier 7 teaches.
- Making gate-level (all-NAND) CPUs fast. They will run, slowly; the UI says so.
- A JIT. The fast simulator is an interpreter; Cranelift JIT is the upgrade path if too slow.
- Shipping any id Software data. The player supplies the WAD.

## Anti-goals (a failure even if it "works")

- Doom executing natively in Rust, or the machine doing CPU work (e.g. a hidden memcpy
  accelerator). The machine only provides memory and I/O.
- A CPU check so lenient that a broken CPU "passes" then hangs in Doom with no clue why.
- Breaking the existing teaching simulator or any existing level.

## Constraints and facts found

- Netlists already support word-level cells (`Add`, `Sub`, `Mul`, `Shl/Shr/Sar`, `Mux`, `Eq`,
  `Lt/Ltu`, `Split/Concat`, `Dff`, `Sram`, `Rom`, `CustomInst`). Verilog synthesis already emits
  word-level cells (`SynthOptions`). So a 32-bit CPU is representable today.
- The current `SimEngine` is a teaching simulator: 4-state `LogicVec = Vec<LogicBit>`, pin lookup
  by string, per-tick allocation, waveform recording and snapshots. Estimated <100k cycles/s on
  a CPU-sized design. Doom needs ~1.5M cycles per frame (from the reference screenshot:
  173M ticks at frame 106 including boot). So a second simulator is required.
- Verilog parser accepts unpacked arrays (`reg [31:0] x [0:31]`) but synthesis does not lower
  them. A register file needs this.
- No `Div`/`Rem` cell exists; RV32M needs DIV/DIVU/REM/REMU.
- Toolchain: Homebrew LLVM (`/opt/homebrew/opt/llvm/bin/clang`) has the RISC-V target; `lld` is
  not installed (`brew install lld` needed once, on the developer's machine only).
- BitLevel is MIT/Apache-2.0. Doom source (`doomgeneric`) is GPL-2.0.

## Approaches considered

**A. Sandbox first, then Tier 7 on top (chosen — the user delegated the choice).** Build the
shared foundation (fast simulator, Doom machine, cartridge, reference CPU) and ship it as a
sandbox challenge, then layer ten guided missions. Gets to "Doom on a player CPU" soonest and
every Tier 7 mission reuses the same machine and checks.

B. Campaign tier only. Same foundation, but nothing is playable until all ten missions exist.
Slower to the payoff; no reason to hide the challenge from advanced players.

C. Sandbox only. Cheapest, but the user said a campaign ending "would be kind of crazy"; it is
the better story and the better teaching.

Fast-simulator options: (1) **flat 2-state op-list interpreter** (chosen: simple, no new heavy
deps, ~1–3 MHz expected); (2) Cranelift JIT (5–20× faster, large dependency, later if needed);
(3) generate C/Rust and compile at runtime (needs a compiler on the player's machine: rejected).

## Design

### 1. ISA: RV32IM

Base RV32I (no CSRs, no interrupts, `FENCE` = no-op, `ECALL`/`EBREAK` = halt with a code) plus the
M extension. Compiled with `clang --target=riscv32 -march=rv32im -mabi=ilp32`. RISC-V because
clang targets it out of the box and it is what is taught today; MIPS would need a GCC build.

### 2. The CPU ↔ machine bus (what the player's CPU must expose)

Harvard-style ports into one shared memory, combinational reads, writes on the rising edge. This
lets a single-cycle CPU work and is the easiest thing to teach.

```
input  clk, rst
output [31:0] imem_addr      input [31:0] imem_data      // instruction fetch (word aligned)
output [31:0] dmem_addr      input [31:0] dmem_rdata     // data (word aligned address,
output [31:0] dmem_wdata     output [3:0] dmem_wmask      //  byte lanes via wmask)
output        dmem_we
```

Loads read the aligned word and the CPU extracts bytes/halves itself (taught in mission 7.06).
Misaligned word/half accesses are not required (the cartridge is compiled to avoid them).

### 3. The Doom machine (a board device, DESIGN.md rule 7)

Implemented natively in Rust, outside the player's netlist; the player's CPU wires into its
ports on the board like any other mission machine. Memory map:

| Range | What |
|---|---|
| `0x0000_0000–0x00FF_FFFF` | 16 MB RAM (program loaded at 0, stack at top) |
| `0x1000_0000–…` | Cartridge ROM: the WAD bytes, read-only |
| `0x2000_0000` | Framebuffer, 320×200 × 32-bit XRGB (256 KB) |
| `0x3000_0000` | Console: write a byte to print |
| `0x3000_0004` | Keyboard: read the oldest key event without removing it (0 = none; bit 8 = pressed, low byte = Doom key code); write anything to pop it. All reads are side-effect free because a CPU may drive `dmem_addr` on non-load cycles |
| `0x3000_0008` | Timer: milliseconds of *virtual* time = cycles ÷ (nominal clock ÷ 1000) |
| `0x3000_000C` | Frame flip: write anything → UI presents the framebuffer |
| `0x3000_0010` | WAD size in bytes (read) |
| `0x3000_0014` | Halt: write an exit code |

Virtual time keeps runs deterministic and testable; the nominal clock is a builder call
(suggest 1 MHz so game speed roughly tracks real speed at our target simulation rate).

### 4. Fast simulator ("turbo"), new `bitlevel-sim::turbo`

- Compiles a `Netlist` (flattening `CustomInst`) into: a `Vec<u64>` of value slots (nets ≤64 bits),
  a levelized list of ops with resolved slot indices, a DFF commit list, and SRAMs as `Vec<u64>`.
- 2-state: X/Z become 0. Unsupported in turbo (clear diagnostic): nets >64 bits, `TriBuf`
  contention, `Bl16Core`, `BitPioCore`, combinational loops.
- Adds `Div`/`DivU`/`Rem`/`RemU` cells (implementer call: `*`, `/`, `%` in Verilog are allowed,
  like real synthesis tools allow them; 7.07 teaches RISC-V's edge cases, with building a
  shift-subtract divider as an optional bonus) to `CellKind` (also in the teaching simulator and synth,
  RISC-V divide-by-zero semantics).
- The Doom machine is evaluated between combinational settle and clock edge each cycle: it
  reads `imem_addr`/`dmem_*` slots and writes `imem_data`/`dmem_rdata` slots, then the
  combinational logic depending on read data settles. Requires the netlist split into "before
  memory read" and "after memory read" levels; builder decides the exact scheduling (e.g. two
  passes, or levelize with the machine as a node).
- Runs on a background thread in chunks (e.g. 100k cycles), publishing framebuffer + console +
  stats (MHz, frames/s, instructions retired if exposed) to the UI.
- Correctness: differential test against `SimEngine` on existing level reference netlists with
  random stimulus (2-state inputs), plus the RV32 test kit below.
- Speed bar (implementer call): Phase 1 ships if the reference CPU reaches ≥1M cycles/s in
  release on Apple silicon, even if that is under 1 frame/s. Measure RV32 cycles per frame early
  with the golden model (§6) instead of trusting the 1.5M MIPS figure. Below 0.5M cycles/s, stop
  and profile/fuse ops; a Cranelift JIT is a separate follow-up project, not part of Phase 1.
- Turbo runs the **word-level** netlist (`lower_arithmetic_to_gates: false`), not the
  gate-lowered one the current verify path uses. Gate-built CPUs still run, slowly.
- Readback (implementer call): when paused, turbo exposes PC, the 32 registers (if the player
  names them per the bus spec) and any net value by name, shown in an inspector. No waveform
  trace in Phase 1.

### 5. Verilog additions

- Lower unpacked arrays to `Sram` (sync write, async read for register files) or to DFF banks +
  mux; builder's call, but a 32×32 register file must simulate fast in turbo.
- Support whatever the reference CPU needs that synth lacks today (found while writing it).

### 6. Test kit (the "is my CPU correct?" check)

`tools/rv32-tests/`: small RISC-V programs (assembly + C, built with clang) covering every
RV32IM instruction, edge cases (x0 writes, sign extension, shifts by 31, div by zero, overflow),
and byte/half stores. Each ends by writing a pass/fail code to the halt register and prints the
failing instruction's name on the console. Built binaries are committed; Tier 7 missions and the
sandbox challenge run the relevant subset. A failure tells the player which instruction is wrong.

**Golden model (implementer call):** a native RV32IM instruction-set model in Rust runs in
lockstep with the player's CPU *only as a checker*: it never drives the machine, never executes
for the player, and is used to report "your CPU and RISC-V disagree at PC 0x…, instruction
`sltu x5,x6,x7`: expected x5=1, got 0". This does not violate the anti-goal, which is about who
does the work, not who checks it.

### 7. Doom cartridge

`third_party/doomgeneric/` (GPL-2.0, its own LICENSE and a README noting the licence boundary:
the cartridge is a separate program run by the emulated CPU, not linked into BitLevel) plus a
BitLevel platform file (`doomgeneric_bitlevel.c`) using the MMIO above, and a minimal libc
(`tools/doom/libc/`: string/memory, `printf` family, `malloc`/`free`, file ops over the cartridge
ROM, `strcasecmp`, `atoi`, `exit`; save/config writes are no-ops). `tools/doom/build.sh` produces
`assets/doom/doom.bin` (flat binary loaded at 0), which is committed so players need no
toolchain. Reproducible: pinned doomgeneric commit, documented clang version.

### 8. UI

- The Doom machine on the board: screen (320×200 scaled to fit, integer scale where possible),
  console panel beside it, ports on its left edge for the CPU bus. Flat style per DESIGN.md.
- Controls: Run / Pause / Reset, "Load WAD…" (file picker + drop), speed readout (MHz, frame/s).
- Keyboard goes to Doom while the screen has focus (arrows, Ctrl fire, Space use, Enter, Esc,
  number keys); focus ring shows it; Esc-to-leave must not conflict (builder: pick a release key
  such as clicking outside or ⌘-Esc, and show it on the screen).
- The WAD path is remembered locally; the WAD is never copied into projects or share codes.
- Board integration (implementer call): the Doom machine is the first board device that
  *drives* CPU inputs and owns the clock, so the device contract gains input-driving ports.
  It runs only in turbo. Tier 7 missions 7.01–7.06 use the teaching simulator with small test
  memories for single-stepping; the memory/console model is one Rust type shared by both.

### 8b. Keyboard part for any circuit (added 2026-12-15 at the user's request)

"A hardware interaction thing you can hook up to the user's keyboard." A new port role,
`Keyboard`: an 8-bit input port named `kbd` that carries the ASCII code of the key currently
held (0 = none). Added to the Logic sandbox and the Verilog studio presets. The board draws it as
a small keyboard device; while the board has focus, real key presses drive it (implementer
call: last-pressed key wins, release → 0, modifiers ignored). Shares the key-capture code with
the Doom machine.

### 8c. Your own I/O on the CPU (added 2026-12-15 at the user's request)

"You should be able to bind your own stuff to the CPU, like input/output." Besides the fixed bus
ports, any extra top-level port on the player's CPU module becomes a live board device, also
while turbo runs: `led*` → lamps, `sw*` → switches, `btn*` → buttons, `hex*` → 7-segment
digits, `kbd` (8-bit) → the real keyboard (§8b), anything else → a numeric readout (outputs) or a
settable value (inputs). The player maps them into the address space with their own decoder in
Verilog (e.g. a store to `0x4000_0000` drives `led`). The Doom machine's own devices keep the
fixed map (the cartridge is compiled against it), shown on the board as the "Doom layout".

### 8d. Everything is a node (user request 2026-12-15, clarified — supersedes the side panel)

The user: "add a terminal display on the grid and a screen display on the grid so it doesn't
occupy a whole panel… I'm not asking you to make the CPU one big node, I'm saying move the editor
and turn it into a node. Doom machine or not, I want all of this to be turned into nodes."

- **The CPU stays a visible circuit** on the board (the synthesized gates, as Verilog missions
  already draw them).
- **The code editor is a node**: a draggable, resizable editor on the grid next to the circuit it
  produces; no fixed editor panel in this layout.
- **The machine is split into device nodes**, each its own part on the grid:
  `Memory bus` hub (the CPU's bus ports wire into it), `RAM` (16 MB), `Cartridge` (WAD ROM, its own
  Load WAD… button), `Screen` (framebuffer drawn inside the node), `Terminal` (console text),
  `Keyboard` (real keys while selected), `Timer`, and `Control` (Run/Pause, Reset, Fast run,
  Check my CPU, MHz/frames readout, stall line).
- Each device wires to the Memory bus hub with one bus wire and shows its fixed address range
  (e.g. `Screen · 0x2000_0000`). A device that isn't placed/wired is not mapped (reads 0).
- **Every sandbox** has these parts in its parts bay, not only Doom. The Doom preset is the same
  parts pre-placed and pre-wired with the reference map.
- Extra CPU ports (§8c) wire to ordinary port nodes (lamps, switches, 7-segment) on the grid.
- Keyboard and Terminal also work on gate-level boards: Keyboard = 8-bit source (held key
  ASCII, §8b); Terminal = sink `data[7:0]` + `we` appending a character per clock with `we = 1`.

### 8e. Configurable devices, any-file cartridge, key-bound inputs (user request 2026-12-15)

"The terminal, the screen, the cartridge (you can load in files and whatnot and define how that
works)… You can also bind buttons to keyboard actions, e.g. it becomes 1 when you press a key,
so you can just hook up a keyboard emulator."

- **Device settings**: each device node has a base address (and size where it applies) edited in
  its inspector; the node shows its range. The machine's memory map is built from the placed,
  wired devices. The Doom preset uses the reference map from §3 (changing it breaks the
  compiled cartridge, which is the player's choice).
- **Cartridge** loads *any* file (Load file…, or drop), mapped read-only at its base; its size is
  readable at a size-register address the node shows (`size @ addr`), default for the Doom
  preset = `0x3000_0010`. The file path is remembered per project; the bytes
  are never stored in projects or share codes.
- **RAM** has "Load program…" to put any flat `.bin` at its base (default: the Doom cartridge
  program in the Doom preset; empty elsewhere).
- **Key-bound inputs**: any 1-bit input (button/switch port node, or a 1-bit extra CPU input) can
  be bound to a key in its inspector; while the board has focus, holding that key drives it to 1.
  Works on gate-level boards (teaching sim) and on CPU extra ports (turbo). Bound keys show on
  the node as a key cap.

### 8f. Comments on the board (user request 2026-12-15)

A **Note** node: free text placed anywhere on the grid (any sandbox or level), draggable and
resizable, edited in place (double-click), Markdown-free plain text, flat style. Saved in projects
and share codes. Not part of the circuit (ignored by compile/synthesis).

### 8g. Properties and selection (user request 2026-12-15)

"A properties pane that opens when you click on something… they can pop up on the grid… I really
don't want more UI than needed; things should be very intuitive; node selection too."

- **Properties card**, not a permanent pane: clicking a node that has settings opens a small
  card anchored beside it on the grid with only that node's settings (device base address,
  cartridge size register + Load file…, RAM Load program…, key binding for 1-bit inputs, editor
  language). Nodes with no settings (gates, wires) open no card. The card follows the node when
  dragging/panning; Esc or a click on empty grid closes it. Flat, small, keyboard-reachable.
- **Selection**: hover → light outline; click → strong outline (+ card); drag a node → move;
  drag on empty grid → box select; Shift-click → add/remove; Delete/Backspace → remove
  selection; double-click → the node's main action (edit Note text, focus Editor, Cartridge
  Load file…). Esc clears the selection.
- Any existing always-visible inspector content for these nodes moves into the card.

### 9. Tier 7 — "The 32-bit Machine" (campaign finale, after 6.10)

Guided like Tier 1: debrief, plain objective, steps, concept card, checks via turbo + test kit.
Verilog is the main medium (a board build is allowed).

1. 7.01 A 32-bit ALU (add, sub, and/or/xor, shifts, compares)
2. 7.02 Thirty-two registers (x0 always zero)
3. 7.03 Reading instructions: decoder + immediates
4. 7.04 First light: a single-cycle core running ADDI/ADD/LUI
5. 7.05 Making decisions: branches and jumps
6. 7.06 Talking to memory: loads and stores with byte lanes
7. 7.07 Multiply and divide (M extension)
8. 7.08 The test kit: pass every RV32IM test
9. 7.09 Hello from C: a C program prints on the console
10. 7.10 DOOM

Each mission's check runs the part (or the whole core) against targeted programs; 7.08 runs the
full kit; 7.10 succeeds when Doom presents its first in-game frame with the player's CPU.

No WAD (implementer call): the app points to the free shareware `DOOM1.WAD`. A player without
any WAD still completes 7.10 when the cartridge boots through Doom's whole startup on their CPU
and correctly reports the missing game file; loading a WAD then plays it.

### 10. Phasing

- **Phase 1 — foundation + sandbox challenge:** turbo sim, Div/Rem cells, Verilog arrays,
  Doom machine + UI, test kit, cartridge, reference CPU, "Run Doom" sandbox entry. Done when
  Doom is playable on the reference CPU in the app and README shows it.
- **Phase 2 — Tier 7 campaign:** missions 7.01–7.10 with guides, debriefs, checks, campaign map.

### 11. Testing

- Turbo vs teaching simulator differential tests; turbo unit tests per cell kind.
- Reference CPU passes the whole RV32IM kit under turbo (CI, no WAD needed).
- Doom boot test: without a WAD the cartridge boots and prints its "no IWAD" error on the console
  (proves libc + CPU + machine). With `BITLEVEL_DOOM_WAD` set, an ignored-by-default test runs to
  the first frame and checks the framebuffer is non-blank.
- Performance benchmark test reports MHz (not a CI gate).

## Decided by the user

- It only counts on a player-designed CPU.
- The 1993 Doom ("whichever one people port the most"); the user supplies the WAD.
- Campaign ending and sandbox challenge both fine; implementer's judgment → Approach A.
- GPL: commit doomgeneric source under `third_party/` with its GPL-2.0 licence, plus the prebuilt
  `assets/doom/doom.bin`, so releases ship the cartridge (approved 2026-12-15).

## Left to the builder (marked as implementer calls)

ISA = RV32IM, bus shape, memory map, virtual-time nominal clock, turbo scheduling details,
array lowering strategy, libc scope, key mapping and focus-release key, mission wording.

## Risks

- **Speed.** Interpreted turbo may land at 0.5–1 MHz for a word-level core → ~1 frame per
  1–3 s. Mitigations: dead-logic removal, op fusion, then Cranelift. Gate-level CPUs will be far
  slower; the UI shows MHz so the player sees why.
- **Synth output size.** Case statements may synthesize into many bit-level muxes; the reference
  CPU's cell count must be watched.
- **Licence.** Keep doomgeneric isolated under `third_party/` with GPL text; README states it.
