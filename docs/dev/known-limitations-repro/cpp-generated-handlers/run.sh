#!/usr/bin/env bash
# Generated C++ service code: programs built from cdc.rpc against a finished CMake build
# ($SRPC_BUILD, default <repo>/build), each scenario in its own process over loopback TCP.
#   t_decode 3-errzero, rs_compile, t_decode 3-utf8-user    K127
#   t_decode 3-twice                                        K129
#   t_async / t_async_asan (AddressSanitizer)               K125
#   raw_sync, raw_compile, typed_compile                    K71
#   t_extra job-readd                                       K95 (the C++ half)
#   t_weak                                                  K1 (a WeakServerConnection still upgrades)
#   t_decode 1-*, t_short, t_extra attr-*                   no chapter 17 entry (see MANIFEST.md)
# Each .h is the generator's output for the .rpc of the same name; the script
# regenerates them with today's pylib/simplerpcgen (the ids are kept by scraping the
# copied header, as the generator does) and reports whether the output changed.
# Usage: run.sh
set -uo pipefail
source "$(dirname "$0")/../_lib/common.sh"
HERE=$(cd "$(dirname "$0")" && pwd)
kl_cxx_setup
G=$OUT/gen; mkdir -p "$G"
cp "$HERE"/*.rpc "$HERE"/*.h "$HERE"/common.hpp "$G"/
build() { # <name> <source> [extra flags...]
  local n=$1 src=$2; shift 2
  cxx_compile "$HERE/$src" "$OUT/$n.o" -I"$G" -I"$BUILD/bench-include" -DNDEBUG "$@" > "$OUT/$n.build.log" 2>&1 &&
    cxx_link "$OUT/$n" "$OUT/$n.o" -- "$@" >> "$OUT/$n.build.log" 2>&1
}
run() { # <tag> <command...>: stdout is srpc's log sink plus the program's lines; stderr has traces
  local tag=$1; shift
  echo "=== $tag"
  timeout 60 "$@" > "$OUT/$tag.out" 2> "$OUT/$tag.err"; local rc=$?
  grep -v -E '(^|\] )D \[' "$OUT/$tag.out"
  grep -E 'ERROR: AddressSanitizer|SUMMARY|READ of|WRITE of|is located|verify failed|terminate|AnyException|Aborted|panic' "$OUT/$tag.err" | head -6
  echo "rc=$rc"
}
{
for f in cdc cdcrs rawrs typedrs; do
  python3 -B -c 'import sys; sys.path.insert(0, sys.argv[1]); from simplerpcgen.rpcgen import rpcgen; rpcgen(sys.argv[2], ["cpp"])' \
    "$REPO/pylib" "$G/$f.rpc"
  if cmp -s "$G/$f.h" "$HERE/$f.h"; then echo "generator: $f.h unchanged"; else echo "generator: $f.h CHANGED (using the regenerated one)"; fi
done
for p in "t_decode t_decode.cc" "t_decode_pat t_decode.cc -ftrivial-auto-var-init=pattern" "t_short t_short.cc" \
         "t_async t_async.cc" "t_async_asan t_async.cc -fsanitize=address" "asanprobe asanprobe.cc -fsanitize=address" \
         "t_weak t_weak.cc" "t_extra t_extra.cc" "raw_sync raw_sync.cc"; do
  # shellcheck disable=SC2086
  build $p || { echo "BUILD FAILED: $p"; tail -5 "$OUT/${p%% *}.build.log"; }
done
echo "=== rs_compile (an IDL rusty::String output on a non-raw method; expected to fail to compile)"
if build rs_compile rs_compile.cc; then echo "rs_compile: compiled"; else
  echo "rs_compile: compile failed: $(grep -m1 'error:' "$OUT/rs_compile.build.log" | sed 's/.*error: //')"; fi
for n in raw_compile typed_compile; do
  echo "=== $n (raw_compile is expected to compile; typed_compile, the same outputs on a non-raw method, is not)"
  if build $n $n.cc; then echo "$n: compiled"; else
    echo "$n: compile failed: $(grep -m1 'error:' "$OUT/$n.build.log" | sed 's/.*error: //')"; fi
done
run raw_sync "$OUT/raw_sync"
for sc in 1-good 1-err 1-err-nocatch 1-timeout 1-timeout-nocatch 3-errzero 3-twice 3-utf8-std 3-utf8-user; do
  run "decode_$sc" "$OUT/t_decode" "$sc"
done
run decode_pat_3-utf8-user "$OUT/t_decode_pat" 3-utf8-user
for sc in control book plain fast; do run "short_$sc" "$OUT/t_short" "$sc" "$OUT/short_${sc}_server.log"; done
run asanprobe "$OUT/asanprobe"
for sc in async async-copyonly defer; do
  run "async_$sc" "$OUT/t_async" "$sc"
  ASAN_OPTIONS=detect_leaks=0 run "async_asan_$sc" "$OUT/t_async_asan" "$sc"
done
run weak "$OUT/t_weak"
for sc in job-readd attr-close attr-timeout; do run "extra_$sc" "$OUT/t_extra" "$sc"; done
} 2>&1 | kl_scrub | tee "$OUT/run.log"
