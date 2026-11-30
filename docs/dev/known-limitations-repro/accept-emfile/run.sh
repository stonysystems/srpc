#!/usr/bin/env bash
# K2: one EMFILE from accept4 closes the TCP listener for good.
# Usage: run.sh [control|dip-no-connect|emfile ...]   (default: all three)
# Needs `ss` (iproute2) on PATH. The log goes to $OUT/run.log (see ../_lib/common.sh).
set -euo pipefail
source "$(dirname "$0")/../_lib/common.sh"
cd "$(dirname "$0")"
cargo build --locked --offline --quiet
timeout -k 5 300 "$CARGO_TARGET_DIR/debug/accept_emfile" "$@" 2>&1 | kl_scrub | tee "$OUT/run.log"
