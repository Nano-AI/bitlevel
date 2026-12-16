# TBD — logged, not scheduled

Logged 2026-12-15 at the user's request ("just log this for now, we aren't changing this").
Nothing here is being worked on. Branch: `feat/doom` (not merged, not pushed).

## From the user's screenshots (Doom sandbox built from nodes)

1. **Things un-render when zoomed out.** Node contents (buttons, text, port labels, file names)
   disappear below zoom thresholds (`BUTTONS_MIN_ZOOM`, minimum text sizes). The user wants
   **everything to stay visible** at every zoom — scale it down, never hide it.
2. **Inconsistent scale.** Canvas-painted content (Screen framebuffer, wires, node frames) and
   GPUI overlays (Verilog editor node, Terminal text, properties card, Control buttons) scale
   differently with zoom. Zoomed in, the Terminal title is huge while its text stays small;
   zoomed out, the editor text and card stay large. One scale rule for everything on the board.
3. **Terminal node:** its `data[8]` / `we` pin labels overlap the console text.
4. **Truncated node titles:** `Cartridge · 0x1000_000`, `Timer · 0x3000_0`,
   `Keyboard · 0x3000_000` are cut off.
5. **Wire width labels** (`[32b]`) pile up and overlap each other and wires near the Memory bus.
6. **Memory bus node** has an empty body; wires enter it awkwardly.
7. **Properties card** is clipped at the window edge when zoomed in, and covers wires/nodes.
8. **Editor node** soft-wraps long lines (the dashed section comments break across lines), which
   makes code hard to read at node width.
9. **Control node** has a lot of empty space; "Check my CPU" sits alone on its own row.
10. The status line says **"Free bench: build anything."** in the Doom sandbox (wrong copy).
11. The "Reference CPU loaded. Press Run." toast overlaps the bottom toolbar.
12. **Keyboard node should show the key being pressed**: today it shows "–". Show the key name
    and its code (e.g. `A · 0x61`, and the Doom key code when wired to the machine).
13. Keyboard node shows both a bus pin and a gate-level `key[8]` pin — confusing which to use.

14. **Synthesized CPU circuit drawing is messy** (screenshot of DIVU/DIV/EQ/MUX chips):
    - each chip shows its name twice (`DIVU` and `DIVU32`) and the two overlap;
    - pin labels collide with the title (`y[32]` over `DIVU`, `b[32]` over `DIVU32`);
    - wires run straight through/under chips and through each other in dense vertical columns;
    - `[32b]` width labels sit on top of wires and each other.

## Feature ideas (logged)

- **Copy-pasteable functions**: select a group of parts/wires and copy-paste it as a unit, so
  logic is easy to duplicate and tweak.
- **Reusable references (live instances)**: turn a group into a named "function" (a component);
  place many instances of it; editing the definition updates every instance. Building block:
  the existing `CustomComponent` / `CellKind::CustomInst` used by the Reference ICs — this would
  add user-defined components, an "edit definition" view, and propagation to all instances.
  (Turbo currently rejects `CustomInst`; it would need flattening there.)

## Not done (stopped by the user)

- Task 13: README "it runs Doom" section + screenshot.
- Final whole-branch review and triage of the minors below; merge to `main`.
- Cranelift JIT backend for turbo (target ~5–10 MHz, Turing Complete parity).
- Phase 2: Tier 7 "The 32-bit Machine" campaign (10 guided missions ending in Doom).
- Building the CPU on the board (not just Verilog) in the Doom sandbox (Tier 7 material).
- Fast run: fully freeze the CPU circuit view while running (needs the canvas as its own cached view).

## Known bugs / risks

- `app.rs` `capture_escape` reads board UI state from a key handler → debug-build assertion can
  panic on Esc.
- Undo/redo don't reset `setting_edit` in the controller → a stale redo can overwrite a newer
  device-address edit.
- Escape action bindings may pre-empt the note/card Escape handlers (check in the app).
- Projects saved on this branch after Task 12 that contain a Control node no longer load
  (`Control { halt }` format change; unreleased).
- `SystemBoard` drop joins the runner thread inside render (up to ~100 ms stall).
- A gate-wired Keyboard on a board that also has a Memory bus sends keys to the runner.
- An emptied Doom board reloads the preset layer on reopen.
- Runner chunks sized in cycles when Fast run is off (slow CPUs delay Pause).
- Kit results are not cleared when the CPU changes; last `RenderImage` not dropped on leave.
- Lockstep checker: one `max_cycles` budget for model instructions and CPU cycles (multi-cycle
  CPUs report a misleading "stopped before storing"); timer drift for multi-cycle CPUs; extra CPU
  stores after the model halts give no divergence sentence.
- Test kit `jump.S` assumes `t2 == 0` at start (add `li t2, 0`).
- Doom libc: `fseek` past EOF underflows `fread`; `%p` padding; `__divdi3` sign for `d == 0`;
  `tools/doom/build.sh` hard-codes the LLVM path and doesn't record the clang version.

## Code quality / cleanup

- `controller.rs` grew ~600 lines (selection, device settings, terminals) → extract a module.
- Duplicated mappings: device prefix in `place_component` vs `short_dock_glyph`;
  `is_panel_kind` vs `classify_silhouette`.
- Stale properties-card fields after undo; `terminal_text` kept for deleted nodes;
  `edit_setting` clones the schematic per keystroke; `rebuild_board` clones the circuit per drag
  step.
- `turbo.rs` `optimize()` is ~175 lines (split into alias / fuse / dead-logic passes).
- `DoomMachine::with_map` panics on an invalid map (add `try_with_map`).
- Synth: `resize_net` inside the array write loop; silent `None` on index synth failure; arrays
  not starting at index 0 mis-index silently; signedness detection is conservative.
- Turbo diagnostics wording (E4 inout hint, comb-loop message lists downstream nets); undriven
  `rst_n` warning.
- RV32 model: misaligned PC silently aligned; disassembler accepts illegal encodings.
- Pre-existing clippy warnings: `doom_machine.rs:153`, `rv32.rs:181`, `asic_floorplan.rs:282`,
  `schematic_canvas.rs:762`.
- Test gaps: div cells only 32-bit; array tests (E231, `[N-1:0]`, const index); backward taken
  branches only `bne`/`blt`; old-format project JSON with `InputPort.key`; turbo benchmark has no
  threshold warning.

Full per-task history: `.superpowers/sdd/2026-12-15-doom-phase1/progress.md` (local, git-ignored).
