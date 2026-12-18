#!/bin/sh
# Rebuilds assets/doom/doom.bin: doomgeneric (third_party, GPL-2.0) + the BitLevel platform layer
# and libc, for RV32IM, as a flat image loaded at address 0. Run from anywhere.
set -e
cd "$(dirname "$0")/../.."
if [ -z "${LLVM:-}" ]; then
  for d in /opt/homebrew/opt/llvm/bin /usr/local/opt/llvm/bin; do
    if [ -x "$d/clang" ] && [ -x "$d/llvm-objcopy" ]; then
      LLVM=$d
      break
    fi
  done
  if [ -z "${LLVM:-}" ] && command -v llvm-objcopy >/dev/null 2>&1; then
    d=$(dirname "$(command -v llvm-objcopy)")
    if [ -x "$d/clang" ]; then
      LLVM=$d
    fi
  fi
fi
if [ -z "${LLVM:-}" ] || [ ! -x "$LLVM/clang" ] || [ ! -x "$LLVM/llvm-objcopy" ]; then
  echo "error: LLVM toolchain (clang, llvm-objcopy, lld) not found; set LLVM=/path/to/llvm/bin" >&2
  exit 1
fi
CLANG_VERSION=$("$LLVM/clang" --version | head -n 1)
echo "Using $CLANG_VERSION ($LLVM)"
DG=third_party/doomgeneric/doomgeneric
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
CC="$LLVM/clang"
CFLAGS="--target=riscv32-unknown-elf -march=rv32im -mabi=ilp32 -mno-relax -O2
  -nostdlibinc -Itools/doom/libc -Itools/doom/sdlstub -I$DG -DDOOMGENERIC_RESX=320 -DDOOMGENERIC_RESY=200
  -DFEATURE_SOUND
  -fno-unwind-tables -fno-asynchronous-unwind-tables -ffunction-sections -fdata-sections"
# The Makefile's source list, minus the X11 platform file.
SRCS="dummy am_map doomdef doomstat dstrings d_event d_items d_iwad d_loop d_main d_mode d_net
  f_finale f_wipe g_game hu_lib hu_stuff info i_cdmus i_endoom i_joystick i_scale i_sound
  i_system i_timer memio m_argv m_bbox m_cheat m_config m_controls m_fixed m_menu m_misc
  m_random p_ceilng p_doors p_enemy p_floor p_inter p_lights p_map p_maputl p_mobj p_plats
  p_pspr p_saveg p_setup p_sight p_spec p_switch p_telept p_tick p_user r_bsp r_data r_draw
  r_main r_plane r_segs r_sky r_things sha1 sounds statdump st_lib st_stuff s_sound tables
  v_video wi_stuff w_checksum w_file w_main w_wad z_zone w_file_stdc i_input i_video
  doomgeneric"
for s in $SRCS; do
  "$CC" $CFLAGS -w -c "$DG/$s.c" -o "$tmp/$s.o"
done
"$CC" $CFLAGS -Wall -Werror -c tools/doom/doomgeneric_bitlevel.c -o "$tmp/platform.o"
for s in libc rt; do
  "$CC" $CFLAGS -ffreestanding -Wall -Werror -c "tools/doom/libc/$s.c" -o "$tmp/$s.o"
done
# Soft-float helpers for Doom's few float expressions (LLVM compiler-rt, Apache-2.0 WITH LLVM-exception).
for s in addsf3 comparedf2 divsf3 mulsf3 extendsfdf2 fixsfsi fixdfsi floatsisf fp_mode; do
  "$CC" $CFLAGS -ffreestanding -w -c "third_party/compiler-rt-builtins/$s.c" -o "$tmp/crt_$s.o"
done
"$CC" $CFLAGS -nostdlib -fuse-ld=lld -Wl,--gc-sections -T tools/rv32/common.ld -o "$tmp/doom.elf" \
  tools/rv32/crt0.S "$tmp"/*.o
mkdir -p assets/doom
"$LLVM/llvm-objcopy" -O binary "$tmp/doom.elf" assets/doom/doom.bin
printf '%s\n' "$CLANG_VERSION" > assets/doom/doom.version
"$LLVM/llvm-size" "$tmp/doom.elf"
