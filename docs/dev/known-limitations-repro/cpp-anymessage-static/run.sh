#!/usr/bin/env bash
# K126: an AnyMessage name registered from a static initializer is gone when main starts.
#   am_static       registration at file scope; the name, read in main, is empty
#   am_readback     the name read back inside the static initializer, then in main
#   am_static_pack  AnyMessage::pack in main after the static registration (aborts)
#   reg_static      control: SerializableRegistry::reg from a static initializer works
# Each program is linked twice: normally, and with srpc.any_message.cppm.o (extracted
# from libsrpc.a) ahead of the program's object ("libfirst"), which changes the order
# of static initialization. Needs a finished CMake build ($SRPC_BUILD, default <repo>/build).
# Usage: run.sh
set -uo pipefail
source "$(dirname "$0")/../_lib/common.sh"
HERE=$(cd "$(dirname "$0")" && pwd)
kl_cxx_setup
(cd "$OUT" && ar x "$BUILD/libsrpc.a" srpc.any_message.cppm.o)
{
for n in am_static am_readback am_static_pack reg_static; do
  if ! cxx_compile "$HERE/$n.cc" "$OUT/$n.o" -O0 > "$OUT/$n.build.log" 2>&1; then
    echo "=== $n: COMPILE FAILED"; grep -m3 'error:' "$OUT/$n.build.log"; continue; fi
  cxx_link "$OUT/$n" "$OUT/$n.o" >> "$OUT/$n.build.log" 2>&1
  cxx_link "$OUT/${n}_libfirst" "$OUT/srpc.any_message.cppm.o" "$OUT/$n.o" >> "$OUT/$n.build.log" 2>&1
  for v in "$n" "${n}_libfirst"; do
    echo "=== $v"
    timeout 20 "$OUT/$v" > "$OUT/$v.out" 2>&1; rc=$?
    grep -v -E '(^|\] )D \[' "$OUT/$v.out" | grep -v -E '^ *[0-9]+ +[/<]|stack trace' | head -8
    echo "exit=$rc"
  done
done
} 2>&1 | kl_scrub | tee "$OUT/run.log"
