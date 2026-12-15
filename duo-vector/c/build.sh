#!/bin/sh
# Build vec.c with the Xuantie GCC (toolchain/ in the repo root, see README).
set -e
cd "$(dirname "$0")"
CC=../../toolchain/host-tools/gcc/riscv64-linux-musl-x86_64/bin/riscv64-unknown-linux-musl-gcc
COMMON="-O3 -static -mabi=lp64d"
$CC $COMMON -march=rv64gc                          -o vec-scalar      vec.c
$CC $COMMON -march=rv64gcv0p7_xthead               -o vec-vector      vec.c
# Float sums may only be reordered (vectorized) when allowed to:
$CC $COMMON -march=rv64gcv0p7_xthead -ffast-math   -o vec-vector-fast vec.c
$CC $COMMON -march=rv64gcv0p7_xthead -DUSE_INTRIN  -o vec-intrin      vec.c
ls -l vec-scalar vec-vector vec-vector-fast vec-intrin
