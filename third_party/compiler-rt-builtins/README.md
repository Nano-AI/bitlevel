# compiler-rt builtins (vendored subset)

Soft-float helpers that the Doom cartridge needs on RV32IM (no FPU), copied unmodified from
LLVM compiler-rt, `compiler-rt/lib/builtins/`, tag `llvmorg-23.1.7`
(commit `6532c21545b74e8dbc62183785d397da73e2442e`).

Licence: Apache-2.0 WITH LLVM-exception (see `LICENSE.TXT`). The LLVM exception allows these
to be linked into the GPL Doom cartridge. Only the files the link step needs are kept.
