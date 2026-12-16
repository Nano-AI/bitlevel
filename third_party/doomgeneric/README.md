# doomgeneric (vendored)

Source of the Doom cartridge (`assets/doom/doom.bin`).

- Upstream: https://github.com/ozkl/doomgeneric
- Pinned commit: `e257a09527062bfb986b6e5e0780839b6cbd5b71`
- Licence: GPL-2.0-or-later (see `LICENSE` and the file headers). Copyright id Software,
  Simon Howard and the doomgeneric contributors.

`doomgeneric/` holds the upstream `doomgeneric/*.c` and `*.h` files, unmodified. Left out: the
platform files that need an operating system (`doomgeneric_{allegro,emscripten,linuxvt,sdl,soso,sosox,win,xlib}.c`,
`i_sdlmusic.c`, `i_sdlsound.c`, `i_allegromusic.c`, `i_allegrosound.c`) and the upstream build
files. Sound is off (`FEATURE_SOUND` undefined), so the null sound path is used.

## Licence boundary

Doom is a separate program. `tools/doom/build.sh` compiles it for RV32IM together with the
BitLevel platform layer and C library in `tools/doom/`, the start-up code in `tools/rv32/`, and
a few soft-float helpers from
`third_party/compiler-rt-builtins/` (Apache-2.0 WITH LLVM-exception). The result,
`assets/doom/doom.bin`, is a GPL-2.0-or-later program; this directory, `tools/doom/`, `tools/rv32/` and
`third_party/compiler-rt-builtins/` are its complete source.

BitLevel itself is not linked with it. The emulator only loads the image into the emulated
machine's RAM as data, and the player's emulated CPU runs it. The BitLevel code stays under
Apache-2.0 or MIT.
