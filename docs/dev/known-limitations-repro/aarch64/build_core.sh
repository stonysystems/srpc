#!/usr/bin/env bash
# build_core.sh <outdir>: build core, compiler_builtins and alloc for
# aarch64-unknown-linux-gnu from the installed toolchain's rust-src (rustup component
# rust-src), so a stable x86_64 toolchain can type-check and compile no_std code for
# that target. RUSTC_BOOTSTRAP=1 is set for these rustc processes only. About 30 s.
set -euo pipefail
out=$1; mkdir -p "$out"
SRC=$(rustc --print sysroot)/lib/rustlib/src/rust/library
T=aarch64-unknown-linux-gnu
common=(--edition 2024 --target "$T" -C opt-level=2 -C panic=abort -Zforce-unstable-if-unmarked
        --crate-type rlib --out-dir "$out" -L "dependency=$out")
export RUSTC_BOOTSTRAP=1
rustc "${common[@]}" --crate-name core "$SRC/core/src/lib.rs"
rustc "${common[@]}" --crate-name compiler_builtins --cfg 'feature="compiler-builtins"' \
  --extern core="$out/libcore.rlib" "$SRC/compiler-builtins/compiler-builtins/src/lib.rs"
rustc "${common[@]}" --crate-name alloc --extern core="$out/libcore.rlib" \
  --extern compiler_builtins="$out/libcompiler_builtins.rlib" "$SRC/alloc/src/lib.rs"
ls "$out"
