#!/usr/bin/env bash
# Client scenarios, one process each: c1 (K41), c2a and c2b (K48), c3 (K45), c7 (K69),
# and c4, c5, c6, which back no chapter 17 entry (see MANIFEST.md). c4-cpp is the C++
# half of c4 and needs a finished CMake build ($SRPC_BUILD, default <repo>/build).
# Usage: run.sh [c1 c2a c2b c3 c4 c5 c6 c7 c4-cpp ...]   (default: all)
set -uo pipefail
source "$(dirname "$0")/../_lib/common.sh"
cd "$(dirname "$0")"
cargo build --locked --offline --quiet || exit 1
cases=("$@"); [[ ${#cases[@]} -eq 0 ]] && cases=(c1 c2a c2b c3 c4 c5 c6 c7 c4-cpp)
: > "$OUT/run.log"
for c in "${cases[@]}"; do
  echo "=== $c" | tee -a "$OUT/run.log"
  if [[ $c == c4-cpp ]]; then
    kl_cxx_setup
    cxx_compile cpp/close_callbacks.cc "$OUT/close_callbacks.o" -fno-omit-frame-pointer &&
      cxx_link "$OUT/close_callbacks" "$OUT/close_callbacks.o" || { echo "c4-cpp build failed" | tee -a "$OUT/run.log"; continue; }
    timeout -k 5 60 "$OUT/close_callbacks" 2>&1 | kl_scrub | tee -a "$OUT/run.log"
  else
    timeout -k 5 120 "$CARGO_TARGET_DIR/debug/repro" "$c" 2>&1 | kl_scrub | tee -a "$OUT/run.log"
  fi
  echo "=== $c exit=${PIPESTATUS[0]}" | tee -a "$OUT/run.log"
done
