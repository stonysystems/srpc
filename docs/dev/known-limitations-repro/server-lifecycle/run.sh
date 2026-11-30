#!/usr/bin/env bash
# Server lifecycle and connection retention (release build; a byte-counting global
# allocator measures the live heap). Each mode runs in its own process:
#   churn <empty|partial|complete> <N> [frame announced] [bytes sent]   K1
#   drain-dispatch                                                      K22
#   second-drain, drain-before-stop, double-graceful                    K26
#   second-start-ephemeral, second-start-same-addr                      K27 (and K2's remark)
# Usage: run.sh [mode args...]   (default: the full list below; peak heap about 0.5 GiB)
set -uo pipefail
source "$(dirname "$0")/../_lib/common.sh"
cd "$(dirname "$0")"
cargo build --locked --offline --quiet --release || exit 1
B=$CARGO_TARGET_DIR/release/srvlife
run() { echo "=== $*"; timeout -k 5 150 "$B" "$@" 2>&1 | kl_scrub; echo "exit=${PIPESTATUS[0]}"; }
{
if [[ $# -gt 0 ]]; then run "$@"; exit; fi
run double-graceful
run drain-dispatch
run second-drain
run drain-before-stop
run second-start-ephemeral
run second-start-same-addr
run churn empty 2000
run churn empty 4000
run churn partial 2000 131072 122880
run churn partial 4000 131072 122880
run churn partial 250 1048576 1024000
run churn partial 500 1048576 1024000
run churn complete 2000 122880 122880
} | tee "$OUT/run.log"
