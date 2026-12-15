# BitLevel — Design Contract

Single source of truth for the UI. If code and this file disagree, this file wins.

## What this is

A native GPUI (Rust) **game** that teaches digital logic → Verilog → CPU → ASIC. Players are CS / CE / EE /
math students. One mission = one small machine you bring to life by building its circuit.

The loop: **see the machine → learn one idea → do one step → watch the machine react → test → celebrate → next**.

Adjectives: **tactile, calm, legible, alive, earned.** Essence: *"a workbench that teaches."*

## Rules that override everything

1. **The board and the machine are the stars.** Chrome is quiet. If an element is not needed for the
   current step of the current mission, it is not on screen (progressive disclosure, unlocked by missions).
2. **One instruction at a time.** Never show a wall of text. A concept is 1–2 sentences + a picture
   (truth table, gate glyph, waveform). Longer reading lives behind "Learn more".
3. **Every action has a visible consequence** (Scratch principle): flip a switch → wire glows → lamp lights →
   machine moves. Feedback in < 100 ms.
4. **No duplicate controls.** An input is driven in exactly one obvious place (the switch on the board;
   the truth-table column is a shortcut). Remove panels that mirror other panels.
5. **Hardware looks like hardware.** Switches are toggle switches, outputs are lamps/LEDs, gates are ANSI
   gate shapes, chips are DIP packages. No generic labeled rectangles.
6. **Don't punish before the player acted.** Untested outputs show neutral "–", not red `Z`.
7. **The goal lives on the board.** The mission's machine (hatch, rocket, display…) is a device placed
   ON the board. Its terminals are the mission outputs; you wire your circuit straight into it and it reacts
   live. No separate machine panel/tab. (Contract: `board_device.rs`.)
8. **Flat and minimal.** No depth: no drop shadows, inset shadows, bevels, gradients, specular rims or glow
   on any UI chrome (buttons, panels, cards, tabs). No outlines as decoration: separate surfaces by fill
   tone and spacing, not borders. A 1 px line is allowed only where it carries meaning (a divider between
   two working areas, a focus ring). Signal state on the board may use color, but no bloom/glow halos.

## Visual system

Keep the existing palette in `crates/bitlevel-ui/src/theme.rs` (solder-mask board + gunmetal bench +
single amber accent). Strip noise:

- **Type.** Body/UI text: default UI sans, **sentence case**, 13–15 px. `Barlow Condensed` only for the
  mission title and big numerals. `JetBrains Mono` only for signal values, code, and cell counts.
  ALL CAPS only for ≤ 2-word 11 px legends, and sparingly. No text < 11 px.
- **Color.** Amber = the one primary action + current focus. Green (`SIG_ONE`) = logic 1 / pass.
  Copper = logic 0. Red = real error only. Never color as the only signal (pair with shape/text).
- **Surfaces.** Flat fills only, radius ≤ 6 px, no borders/shadows/gradients (rule 8). Floating things
  (cards, popovers) are a slightly lighter flat fill than what's under them. No hazard stripes, title
  blocks, rulers or decorative chrome.
- **Buttons.** Primary = flat amber fill, dark text. Secondary = flat steel fill one step lighter than
  its surface. Ghost = text/icon only, fill appears on hover. Pressed = one step darker. Focus = 2 px amber ring.
- **Icons.** One stroke style (1.5 px, rounded caps), drawn with GPUI paths or the gpui-kit icon set.
  Every icon-only button has a tooltip with its shortcut.
- **Motion.** 120–220 ms ease-out for UI; signal "pulse" along wires when values change; a satisfying
  but short (< 1.2 s) success moment. Respect `theme::reduce_motion()`. No idle animation loops.

## Layout (workbench)

```
┌ top bar (≈52px): ‹ 1.02 › Cargo hatch │ goal sentence │ ●●○ checks │ [Build|Verilog|Firmware]* │ map │ [Test ⌘⏎] ┐
├ parts tray ─┬──────────────────────── board (canvas, full width) ─────────────────────────┤
│ only parts  │ ┌ step card ┐                                                               │
│ unlocked    │ └───────────┘   [switch] KEY 1 ─┐                    ┌──────────────┐        │
│ so far      │                                 ├── your gates ──────●▸ MACHINE    │        │
│             │                 [switch] KEY 2 ─┘                    │ (rocket/hatch │        │
│             │                                                      │  drawn live)  │        │
│             │  zoom/fit (bottom-left)                              └──────────────┘        │
├─────────────┴────────────────────────────────────────────────────────────────────────────┤
│ truth table strip (compact, collapsible)                                                  │
└───────────────────────────────────────────────────────────────────────────────────────────┘
* mode switch only appears when the mission allows more than one mode.
```

Code editor opens as **split** (resizable, beside the board), **float** (pop-out panel over the board), or
**full**. Vim keybindings are a persisted toggle. "Open in Zed" mirrors the file to disk.

## Teaching model (Tier 1 polished first)

- **Concept card** on mission start: title, 1–2 sentences, one picture. "Start building".
- **Step card** on the board: one imperative sentence ("Drag a NAND onto the board"), a tiny glyph,
  a progress dot row. It **advances automatically** when the board satisfies the step.
- **Hint** button on the step card walks the existing 4-tier hint ladder (concept → question → ghost → walkthrough).
- **Unlocks** are announced once ("New part: NOT") and then the part simply appears in the tray.

## GPUI gotchas (learned the hard way)

- `h_flex()` = `flex + flex_row + items_center`. A child that should fill the row's height needs
  `.items_stretch()` on the row or `.h_full()` on itself. This bug made the board render empty.
- Give scroll/flex children `min_w_0()` / `min_h_0()` so they can shrink.

## Slop audit (keep honest)

Before shipping a screen: no wall of text; no duplicate controls; no ALL-CAPS paragraphs; no element
without a job in this mission; every control has hover/active/disabled/focus states; nothing clipped or
truncated at 1440×900 and at the 1080×700 minimum.
