#!/usr/bin/env bash
# Decoding untrusted counts and lengths (release build; every case is a child process
# with a deadline, and the parent kills a child whose VmRSS passes 768 MiB):
#   run-p1 <exps>   K67: a set or map of String keeps decoding to the advertised count
#                   after one invalid UTF-8 element; also Vec<String> at 2^20 and 2^22
#   run-p2          K68: a length prefix sizes the allocation before any byte arrives
#   run-p3 2^30     K67: the same 7-byte argument stalls a real server's poll thread
#                   (fast and fiber dispatch), with a ping from another client waiting
#   run-p3vec       K68: a Vec<String> argument of length -1, 2^62 or 2^40 ends the server
# Usage: run.sh [phase args...]   (default: all four phases, p1 at 2^20..2^30)
set -uo pipefail
source "$(dirname "$0")/../_lib/common.sh"
cd "$(dirname "$0")"
cargo build --locked --offline --quiet --release || exit 1
BIN=$CARGO_TARGET_DIR/release/decode_loop
{
if [[ $# -gt 0 ]]; then "$BIN" "$@"; exit; fi
"$BIN" run-p1 2^20 2^22 2^24 2^26 2^28 2^30
"$BIN" run-p2
"$BIN" run-p3 2^30
"$BIN" run-p3vec
} 2>&1 | kl_scrub | tee "$OUT/run.log"
