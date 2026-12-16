#!/bin/sh
# Rebuilds assets/rv32-tests/*.bin from tools/rv32-tests/*.S. Run from anywhere.
set -e
cd "$(dirname "$0")/../.."
LLVM=/opt/homebrew/opt/llvm/bin
OUT=assets/rv32-tests
mkdir -p "$OUT"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
for src in tools/rv32-tests/*.S; do
  g=$(basename "$src" .S)
  $LLVM/clang --target=riscv32-unknown-elf -march=rv32im -mabi=ilp32 -mno-relax \
    -nostdlib -ffreestanding -fuse-ld=lld -Itools/rv32-tests -DGROUP="$g" \
    -T tools/rv32/common.ld -o "$tmp/$g.elf" tools/rv32/crt0.S "$src"
  $LLVM/llvm-objcopy -O binary "$tmp/$g.elf" "$OUT/$g.bin"
done
