#!/usr/bin/env bash
# K79: the aarch64 fiber switch does not preserve d8-d15 (and FPCR); x86_64 leaks MXCSR
# and the x87 control word. K28: address parameters are typed *const i8, which is not
# c_char on aarch64.
#
# Part A runs today's reactor/fiber_context_aarch64.S and reactor/srpc_fiber.c bare-metal
# at EL1 under qemu-system-aarch64 (no aarch64 Linux or user-mode qemu needed):
#   fp_real / rust_real   two fibers and the scheduler each hold a double in d8 across
#                         srpc_fiber_resume/srpc_fiber_yield (C bodies / Rust bodies)
#   fp_fixed / rust_fixed control: srpc_fiber.c with fix/v8-v15-clobber.patch applied
#   fpcr_real             a fiber's FPCR rounding mode leaks into the scheduler
#   x86_64 fpenv          native: MXCSR and the x87 control word leak both ways
# Part B type-checks probes against core/alloc built for aarch64-unknown-linux-gnu
# (build_core.sh) and counts the uncast call sites in tests/*_rust.rs and bench/.
#
# Needs: clang and ld.lld (LLVM 22 was used), qemu-system-aarch64, rustc with the
# rust-src component, cc. Set CLANG, LLD or CORE_AARCH64 (a build_core.sh output
# directory) to override; otherwise core is built into $OUT/core-aarch64-linux.
# Usage: run.sh
set -uo pipefail
source "$(dirname "$0")/../_lib/common.sh"
HERE=$(cd "$(dirname "$0")" && pwd)
CLANG=${CLANG:-$(command -v clang-22 || command -v clang)}
LLD=${LLD:-$(command -v ld.lld)}
L=${CORE_AARCH64:-$OUT/core-aarch64-linux}
[[ -f $L/libcore.rlib ]] || "$HERE/build_core.sh" "$L" > "$OUT/build_core.log" 2>&1 || { echo "build_core.sh failed"; exit 1; }
B=$OUT/a_run; mkdir -p "$B"
patch -s -o "$B/srpc_fiber_fixed.c" "$REPO/reactor/srpc_fiber.c" "$HERE/fix/v8-v15-clobber.patch" || exit 1
CF=(--target=aarch64-linux-gnu -O2 -ffreestanding -fno-pic -fno-pie -mstrict-align -fno-stack-protector
    -mno-outline-atomics -nostdinc -isystem "$HERE/stubinc" -isystem "$("$CLANG" -print-resource-dir)/include"
    -I"$REPO/reactor")
Q=(timeout 60 qemu-system-aarch64 -M virt -cpu cortex-a57 -accel tcg -nographic -semihosting -no-reboot -kernel)
{
echo "## part A: aarch64 under qemu-system-aarch64 (bare metal, EL1), today's fiber sources"
( cd "$B" &&
  "$CLANG" "${CF[@]}" -c "$HERE/a_run/start.S" -o start.o && "$CLANG" "${CF[@]}" -c "$HERE/a_run/rt.c" -o rt.o &&
  "$CLANG" "${CF[@]}" -c "$REPO/reactor/fiber_context_aarch64.S" -o ctx.o &&
  "$CLANG" "${CF[@]}" -c "$REPO/reactor/srpc_fiber.c" -o srpc_fiber_real.o &&
  "$CLANG" "${CF[@]}" -c srpc_fiber_fixed.c -o srpc_fiber_fixed.o &&
  for t in fiber_fp_test rust_fp_test fpcr_test; do "$CLANG" "${CF[@]}" -c "$HERE/a_run/$t.c" -o $t.o || exit 1; done &&
  rustc --edition 2024 --crate-type lib --target aarch64-unknown-linux-gnu -C opt-level=2 -C panic=abort \
    -C relocation-model=static --emit=obj -L "dependency=$L" --extern core="$L/libcore.rlib" \
    --extern compiler_builtins="$L/libcompiler_builtins.rlib" -o rust_bodies.o "$HERE/a_run/rust_bodies.rs" &&
  for v in real fixed; do
    "$LLD" -static -nostdlib -T "$HERE/a_run/link.ld" start.o rt.o fiber_fp_test.o srpc_fiber_$v.o ctx.o -o fp_$v.elf &&
    "$LLD" -static -nostdlib -T "$HERE/a_run/link.ld" start.o rt.o rust_fp_test.o rust_bodies.o srpc_fiber_$v.o ctx.o -o rust_$v.elf || exit 1
  done &&
  "$LLD" -static -nostdlib -T "$HERE/a_run/link.ld" start.o rt.o fpcr_test.o srpc_fiber_real.o ctx.o -o fpcr_real.elf ) ||
  echo "part A build failed"
for e in fp_real fp_fixed rust_real rust_fixed fpcr_real; do
  echo "=== $e"; "${Q[@]}" "$B/$e.elf"; echo "qemu exit=$?"
done
echo "=== x86_64 fpenv (native)"
if [[ $(uname -m) == x86_64 ]]; then
  cc -O2 -I"$REPO/reactor" "$HERE/x86_fpenv/fpenv_test.c" "$REPO/reactor/srpc_fiber.c" \
     "$REPO/reactor/fiber_context_x86_64.S" -o "$OUT/fpenv_test" -lm && timeout 20 "$OUT/fpenv_test"; echo "exit=$?"
else echo "skipped: not x86_64"; fi
echo
echo "## part B: K28, c_char on aarch64-unknown-linux-gnu"
echo "today's signatures:"
grep -n -E 'pub (unsafe )?fn start\(|pub fn connect\(' "$REPO/rpc/server.rs" "$REPO/rpc/client.rs" | grep -E 'i8|c_char'
grep -n -E '^pub type c_char|type c_char' "$REPO/rpc/client.rs" | head -2
TB=$OUT/b_typecheck; mkdir -p "$TB"
tc() { # <label> <source> [rustc args...]
  local label=$1 src=$2; shift 2
  rustc --edition 2024 --crate-type lib --emit=metadata --out-dir "$TB" -L "dependency=$L" \
    --extern core="$L/libcore.rlib" --extern compiler_builtins="$L/libcompiler_builtins.rlib" \
    --extern alloc="$L/liballoc.rlib" "$@" "$src" > "$TB/$label.txt" 2>&1
  local rc=$?
  echo "--- $label: exit=$rc; E0308: $(grep -c 'error\[E0308\]' "$TB/$label.txt")"
  grep -E -- '--> |expected `\*const i8`, found' "$TB/$label.txt" | sed -E 's#^.*/##' | head -8
}
A64=(--target aarch64-unknown-linux-gnu)
tc probe_aarch64_uncast "$HERE/b_typecheck/probe.rs" "${A64[@]}"
tc probe_cstring_aarch64_uncast "$HERE/b_typecheck/probe_cstring.rs" "${A64[@]}"
tc probe_aarch64_cast_only "$HERE/b_typecheck/probe.rs" "${A64[@]}" --cfg cast_only
tc probe_cstring_aarch64_cast_only "$HERE/b_typecheck/probe_cstring.rs" "${A64[@]}" --cfg cast_only
tc cchar_aarch64 "$HERE/b_typecheck/cchar.rs" "${A64[@]}"
grep -o 'expected `()`, found `[a-z0-9]*`' "$TB/cchar_aarch64.txt" | head -1 | sed 's/^/    core::ffi::c_char on aarch64-linux: /'
echo "uncast call sites (grep, as measured for the book):"
cd "$REPO"
echo "  tests/*_rust.rs, (connect|start)(...as_ptr()) lines: $(grep -nE '(connect|start)\(.*as_ptr\(\)' tests/*_rust.rs | grep -v -E '\.cast|as \*const' | wc -l)"
echo "    of which .start(: $(grep -nE '(connect|start)\(.*as_ptr\(\)\)' tests/*_rust.rs | grep -v -E '\.cast|as \*const' | wc -l)"
echo "    of which .connect(: $(grep -nE '\.connect\(.*as_ptr\(\)' tests/*_rust.rs | grep -v -E '\.cast|as \*const' | wc -l)"
echo "    c\"...\".as_ptr() literals: $(grep -nE 'c"[^"]*"\.as_ptr\(\)' tests/*_rust.rs | wc -l)"
echo "    files: $(grep -lE '(connect|start)\(.*as_ptr\(\)' tests/*_rust.rs | wc -l)"
echo "    multi-line calls (.connect( or .start( at end of line): $(grep -nE '\.(connect|start)\(\s*$' tests/*_rust.rs bench/src/bin/*.rs | wc -l)"
echo "  bench/src: $(grep -rnE '\.(connect|start)\(.*as_ptr\(\)' bench/src | grep -v -E '\.cast|as \*const' | sed -E 's/^([^:]*:[0-9]+):.*/\1/' | tr '\n' ' ')"
} 2>&1 | kl_scrub | tee "$OUT/run.log"
