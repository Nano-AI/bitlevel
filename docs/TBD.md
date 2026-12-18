# TBD — status after Waves 1–3

Branch: `feat/doom` (not committed by swarm agents, not merged, not pushed).

## Completed in Waves 1–3

### Board visual polish & Doom sandbox UI (`#1`–`#14`)

- [x] **1. Never un-render when zoomed out**: Removed zoom-hiding cutoffs (`BUTTONS_MIN_ZOOM`, minimum text/label hide thresholds) across `schematic_canvas.rs`, `gate_shapes.rs`, `board_overlays.rs`, and `system_board.rs`; lowered `MIN_ZOOM` to `0.15`.
- [x] **2. Unified zoom scale**: Scaled canvas-painted geometry, wire widths, DIP ICs, GPUI overlays (`Editor`, `Textarea` notes, `Input` fields, `Control` buttons, `Terminal` text, properties cards), and dock drag ghosts proportionally with `zoom`.
- [x] **3. Terminal pin/text overlap**: Reserved `TERMINAL_PIN_GUTTER` (`60.0` world units) so `data[8]` / `we` pins stay clear of console output at every zoom.
- [x] **4. Truncated node titles**: Widened default device geometry (`Cartridge`, `Timer`, `Keyboard`) and fitted titles with breathing room so full names and hex addresses are not cut off.
- [x] **5. Wire width labels (`[32b]`) piling up**: Added collision-checked placement and staggered offsets along unobstructed wire segments (`place_bus_pills`).
- [x] **6. Memory bus node**: Replaced the empty body with a vertical 32-bit internal bus backbone bar, lower-left address-map legend, and right-side CPU bus lanes.
- [x] **7. Properties card positioning & clipping**: Strict viewport-margin clamping (`CARD_EDGE_MARGIN = 8.0`) plus side/wire/sibling overlap scoring (`choose_card_origin`).
- [x] **8. Editor node soft-wrap**: Disabled soft-wrapping in the board Verilog editor (`render_vim_wrapped_editor_scaled`) so long lines and section dividers stay aligned.
- [x] **9. Control node layout**: Compacted buttons into balanced rows with `DeviceKind::Control` default world height lowered from `320.0` to `208.0`.
- [x] **10. Doom sandbox status copy**: Replaced `"Free bench: build anything."` with Doom-specific bench copy in `mission_bar.rs`.
- [x] **11. Toast overlap**: Moved status toast above the bottom floating toolbar (`bottom: 68.0`).
- [x] **12. Keyboard node live key readout**: Displays live pressed key name/code and Doom key code when wired to the bus (`–` only when idle).
- [x] **13. Keyboard pin clarity**: Separated the bus port and gate-level `key[8]` output cleanly inside the Keyboard panel.
- [x] **14. Synthesized CPU circuit drawing (`verilog_layout.rs` + `gate_shapes.rs`)**: Single authoritative DIP IC title (`dip_ic_authoritative_title`), dedicated 24-unit header strip above pin row 0 (`y >= 30`), pin/title width sizing, orthogonal obstacle-avoiding channel routing, and staggered `[32b]` labels.

### Reusable components, JIT turbo & Tier 7 campaign

- [x] **Copy-pasteable subcircuits**: Multi-node box/Shift selection with atomic `Cmd+C` / `Cmd+V` preserving internal wires (`GroupClipboard`).
- [x] **Reusable live-instance components**: Select gates/chips on the board -> **Make Component** (`extract_selection_to_component`), cataloged in **Custom ICs** (`parts_bay.rs`), **Rename** + **Edit Definition** in the Properties card (`board_overlays.rs`), `"Editing function: <name>"` top banner (`app.rs`), port **Name** / **Bits** editing, recursive cycle guards (`A -> A` and `A -> B -> A`), live propagation across all parent and nested instances, project export/import persistence, and `TurboSim::compile_cpu_with_library`.
- [x] **Board-built CPUs in Doom sandbox**: Unlocked `BenchMode::Build` in Doom sandbox (`compile_schematic_cpu`, `DoomCommand::StartWithLibrary`, `hosts_system_machine()`, `circuit_rect()`).
- [x] **Fast run frozen canvas**: Cached `CanvasPaintSnapshot` (`FastFreezeKey`) during Fast run so high-speed CPU execution does not re-evaluate UI circuit visuals every tick.
- [x] **Cranelift JIT backend (`crates/bitlevel-sim/src/turbo_jit.rs`)**: Default `jit` feature (`cranelift-* 0.138.1`) with `--no-default-features` bytecode interpreter fallback; about 20 MHz on `reference_cpu.v` with a WAD (measured 2026-12-17; the 23 MHz figure was boot-only).
- [x] **Phase 2 — Tier 7 "The 32-bit Machine" (`crates/bitlevel-core`, `crates/bitlevel-curriculum/src/tier7.rs`)**: `TierId::Tier7Machine32` with 10 guided missions (`7.01` The 32-Bit ALU through `7.10` DOOM) + `T7-SKIP` placement trial (**99** total levels across 7 tiers), full hints, briefs, debriefs, guides, and verified reference solutions.
- [x] **Task 13 (`README.md`)**: Added `"It Runs Doom"`, Tier 7 path entry, reusable custom ICs, and Cranelift JIT summary.

### Review, performance and sound (2026-12-17)

- [x] Code review fixes: Doom-boot check no longer freezes the UI, kit checks skip the JIT compile, editing a nested component republishes its parents.
- [x] Board perf: snapshot cache hits while panning, one rebuild per drag move, no per-frame wire rescans, shared component library.
- [x] Doom: frames publish as drawn (was ≤4/s); **Turbo** runs the RV32IM model in real time once the CPU passes the kit (~76 frames/s measured).
- [x] Screen fills its node at every zoom; editor gutter scales with zoom (code folding off).
- [x] **Speaker** device (8-channel sample player at `0x3000_0100`), Doom sound backend, `cpal` audio output; README screenshot.

### Code quality, reliability & simulator/HDL fixes completed

- [x] **UI & controller architecture**: Extracted `controller_board.rs` and `controller_bus_tests.rs`; deduplicated `is_panel_kind` and `node_label_prefix` into `gate_shapes.rs`; eliminated per-keystroke/per-drag full schematic clones (`edit_setting`, `board_layer::append_layer`).
- [x] **Board & runner fixes**: Legacy `Control` JSON compatibility (`upgrade_legacy_control_nodes`), legacy `InputPort.key` JSON migration test, non-blocking `DoomRunner::drop`, 16 ms time-budgeted non-fast runner chunks (`SLOW_CHUNK_BUDGET`), clearing kit results on CPU change, `window.drop_image` on leave, `capture_escape` focus restoration (`board_canvas_focus`), `end_setting_edit` on undo/redo, stale card fields (`undo_epoch`), `terminal_text` cleanup on delete, gate-wired Keyboard isolation (`keyboard_wired_to_bus`), and emptied Doom board reopening empty (`emptied_doom_board_reopens_empty`).
- [x] **Simulator, HDL, lockstep & Doom toolchain**: Lockstep `check_cpu_with_budgets` + timer drift + extra-store diagnostics; `tools/rv32-tests/jump.S` (`li t2, 0`), `div.S` numbering, and backward branch tests; Doom libc (`fseek`/`fread`/`%p`/`__divdi3`) and `tools/doom/build.sh` LLVM auto-detect + compiler version logging; `turbo.rs` `optimize()` pass split + `TURBO-E1`/`E4`/`W1` diagnostics; `DoomMachine::try_with_map`; RV32 misaligned PC trap & strict disassembler; HDL synth non-zero array base, `resize_net` hoisting, `HDL-E232`, `expr_is_signed`, `< 32`-bit div and non-zero-base array tests.
- [x] **Clippy cleanup**: Cleared all pre-existing clippy warnings across `bitlevel-core`, `bitlevel-sim`, `bitlevel-hdl`, `bitlevel-curriculum`, and `bitlevel-ui` (`--all-targets -- -D warnings`).

## Still open

- **Visual items #1–#14 not yet checked in the running app** (only build/tests verified them).
- **Doom music**: needs an FM (OPL) synth; sound effects only for now.
- **Sound level**: a gate-level Speaker input (square-wave tone from a counter + comparator, after Tier 2 PWM).
- **Opt-in `BITLEVEL_DOOM_WAD` test run**: End-to-end ignored framebuffer test (`BITLEVEL_DOOM_WAD=/path/to/DOOM1.WAD`) requires a user-supplied WAD.
- **Branch review & merge**: Final whole-branch review and merge `feat/doom` to `main` (and push only when user approves).
