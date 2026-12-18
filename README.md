<p align="center">
  <img src="./assets/readme/hero.svg" width="100%" alt="BitLevel: build a computer from one NAND gate, with every step explained in plain words">
</p>

<p align="center">
  <img src="./assets/readme/cpu.png" width="100%" alt="Mission 5.10: a tiny operating system written in C, compiled for the CPU you built, after 256 cycles with its registers and execution trace showing">
</p>

BitLevel is a free desktop game about how computers actually work. You start with one NAND gate and
a small machine on a circuit board (a rocket silo, a cargo hatch, an airlock), wire switches into it,
and watch it react. Mission by mission, the parts you build become adders, memory, a CPU of your own,
an assembler, a small C compiler, and finally a chip design that fits real silicon.

It is for anyone curious about the layer under the code: CS, computer engineering, electrical
engineering and math students, or nobody in particular. No prior hardware knowledge needed.

## What a mission looks like

<table>
  <tr>
    <td width="50%"><img src="./assets/readme/concept.png" alt="Concept card: the mission in plain words, the goal rewritten as logic, and a truth table to predict"></td>
    <td width="50%"><img src="./assets/readme/success.png" alt="Mission 6.07 passed: UART console works, with a medal and a next-mission button"></td>
  </tr>
  <tr>
    <td><b>Learn one idea.</b> Each mission opens with what you're trying to do, the goal sentence
    rewritten into logic step by step, and a truth table you can predict before building.</td>
    <td><b>Build, test, see why it matters.</b> A step card guides you on the board, the machine reacts
    live, and passing the test tells you where this circuit lives in a real CPU.</td>
  </tr>
</table>

<p align="center">
  <img src="./assets/readme/hardware.png" width="100%" alt="Mission 4.10: Verilog for a cache tag checker, synthesized live into a comparator and an AND gate wired into the machine, passing 3 of 3 checks">
</p>
<p align="center"><sub>Write Verilog on the left, get real gates on the right. Mission 4.10 builds the hit check of a CPU cache.</sub></p>

## Why it's different

- **The goal is on the board.** Every mission's machine is a part of the circuit. Your outputs wire
  straight into it, so you see the consequence of each wire the moment you connect it.
- **It teaches the translation, not just the answer.** Goals like *"lit unless both keys are turned"*
  are rewritten into `NOT (KEY 1 AND KEY 2)` and then into gates, with a phrasebook for
  *unless*, *either*, *neither*, *only when*.
- **Build once, reuse everywhere.** Select a group of gates on the board and turn it into a
  reusable custom IC (`Custom ICs` tray), place as many live instances as you need, and edit its
  definition once to update every instance on the board.
- **Help that scales with you.** Four hint levels per mission: the idea, a question, a faded ghost
  of a working circuit on the board, and a full walkthrough. Warm-up missions sit before the big jumps.
- **Share what you build.** Save any board and its code as a `.bitlevel` file, or copy a share code
  and paste it into a chat. Friends open it with one keystroke.
- **Real engineering underneath.** A 4-state logic simulator with a Cranelift JIT turbo backend
  (about 20 MHz on the reference RV32IM CPU), a Verilog synthesizer, 16-bit and
  32-bit CPUs, assemblers, and a Tiny-C compiler — all in Rust, with no external EDA tools.

## It Runs Doom

Build your own 32-bit RISC-V (`RV32IM`) CPU — either in BitLevel's Verilog or wired directly on
the board using reusable live-instance components — check every instruction in lockstep against the
built-in RV32IM reference model and 10-program compliance kit, then boot real 1993 **Doom**
(`doomgeneric`, compiled to a flat RV32IM binary) on a live modular hardware board (`MemoryBus`, `RAM`,
`Cartridge`, `Screen`, `Terminal`, `Keyboard`, `Timer`, `Speaker`, `Control`, and `Editor`). Under
the Cranelift JIT turbo simulator (`TurboSim`), the reference CPU circuit runs at about **20 MHz**,
around 5 frames/s of gameplay.

![Doom's E1M1 demo, drawn by the reference RV32IM CPU circuit on BitLevel's machine](assets/readme/doom.png)

*Frame 320 of Doom's attract demo, rendered by the reference CPU circuit itself (981M simulated
cycles) and read straight off the machine's `Screen`. By this frame the `Speaker` had already received 276
sound events.*

- **Sound.** The `Speaker` is an 8-channel sample player on the memory bus. Doom's sound backend
  hands it each effect from the WAD (8-bit, 11 kHz), and the app mixes the channels in stereo
  through your speakers. Music isn't supported yet (it needs an FM synth).
- **Turbo.** Once your CPU passes **Check my CPU**, **Turbo** runs the RV32IM spec it was checked
  against in its place, paced in real time, so Doom plays at full speed (35+ frames/s). The
  readout says *Turbo* whenever the spec, not your circuit, is running.

```bash
# Open the Run Doom sandbox preloaded with the worked RV32IM reference CPU
cargo run --release -p bitlevel-ui -- --sandbox 4 --solved

# Or open an empty Run Doom bench (or jump straight to mission 7.10) to build your own CPU
cargo run --release -p bitlevel-ui -- --sandbox 4
cargo run --release -p bitlevel-ui -- --level 7.10
```

Click **Load file…** on the `Cartridge` node to point it at your own shareware or retail
`DOOM1.WAD` (no copyrighted WAD is bundled; without one, the cartridge still boots through
startup on your CPU and prints its missing-IWAD prompt to the `Terminal` node).

## The path

| Tier | You build | You learn |
| :--- | :--- | :--- |
| 1 · Logic | Gates from NAND, adders, a mini ALU | Boolean logic, De Morgan, binary arithmetic |
| 2 · Time | Latches, registers, counters, a FIFO | Clocks, state machines, timing |
| 3 · Verilog | The same circuits as code | Hardware description, synthesis, testbenches |
| 4 · CPU | A 16-bit CPU from your own parts | Datapaths, instruction sets, pipelines |
| 5 · Code | Programs in your CPU's assembly and C | Assemblers, compilers, stacks, interrupts |
| 6 · Silicon | A tiny protocol CPU (UART, SPI, I2C) | Chip floorplans, verification, tapeout |
| 7 · 32-bit Machine | An RV32IM CPU from ALU to multiply/divide, C, and Doom (`7.01`–`7.10`) | 32-bit datapaths, RISC-V ISA, MMIO buses, booting real software |

99 missions across 7 tiers, including side quests and skip tests if you already know a tier.

## Run it

Requires Rust (edition 2024) and, on macOS, the Xcode command line tools.

```bash
git clone https://github.com/Nano-AI/bitlevel.git
cd bitlevel
cargo run --release -p bitlevel-ui
```

Jump straight somewhere:

```bash
cargo run -p bitlevel-ui -- --level 1.01        # the first mission
cargo run -p bitlevel-ui -- --level 7.10        # Doom capstone mission
cargo run -p bitlevel-ui -- --view campaign     # the mission map
cargo run -p bitlevel-ui -- --sandbox 1         # free build: 0 logic, 1 computer, 2 chip, 3 Verilog studio, 4 Run Doom
cargo run -p bitlevel-ui -- --sandbox 4 --solved # Run Doom with the worked RV32IM reference CPU
```

<details>
<summary><b>Keyboard shortcuts</b></summary>

| Keys | Action |
| :--- | :--- |
| `⌘⏎` | Test the circuit |
| `⌘M` | Mission map |
| `⌘1` `⌘2` `⌘3` | Build / Verilog / Firmware (when the mission allows) |
| `⌘B` | Code editor: split, pop out, or full screen (Vim mode optional) |
| `⌘W` · `⌘D` · `⌘I` | Waveform · chip floorplan · CPU inspector (once unlocked) |
| `⌘E` | Open the current file in Zed or your editor, live-synced |
| `⌘/` | Mission brief and hints |
| `⌘Z` / `⇧⌘Z` | Undo / redo on the board |
| `⌘S` · `⌘O` | Save / open a `.bitlevel` project (or drop the file on the window) |
| `⇧⌘C` · `⇧⌘V` | Copy / paste a share code to send a build over chat |
| `Space` | Step the clock |
| `Tab` · `Esc` | Move between buttons · close the top panel |

</details>

<details>
<summary><b>How it's built</b></summary>

A six-crate Rust workspace. The UI is native [GPUI](https://gpui.rs) via `gpui-kit`.

| Crate | Job |
| :--- | :--- |
| `bitlevel-core` | 4-state logic values, netlists, schematics, ISA encodings |
| `bitlevel-sim` | Event-driven simulator, Cranelift JIT turbo backend, CPU and protocol models |
| `bitlevel-hdl` | Verilog lexer, parser, linter and gate-level synthesizer |
| `bitlevel-asm` | BL-16 and BitPIO assemblers, Tiny-C compiler |
| `bitlevel-curriculum` | Missions, guided steps, hints, progress saves |
| `bitlevel-ui` | The game: board, machines, editor, map |

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

UI decisions live in [`DESIGN.md`](./DESIGN.md).

</details>

## Roadmap

- Give the CPU and code tiers the same guided step-by-step treatment as Tier 1 and Tier 7.
- Explore pipelined RV32IM stages, instruction/data caches, and audio peripherals beyond Tier 7.

## License

Dual-licensed under [Apache-2.0](./LICENSE-APACHE) or [MIT](./LICENSE-MIT), at your option. Bundled fonts (Barlow Condensed,
JetBrains Mono) are under the SIL Open Font License.
The Doom cartridge (`assets/doom/doom.bin`) is a separate GPL-2.0 program built from
`third_party/doomgeneric` and run by the emulated CPU; it is not linked into BitLevel (see
`third_party/doomgeneric/README.md`).
