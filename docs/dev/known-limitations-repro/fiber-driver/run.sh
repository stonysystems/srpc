#!/usr/bin/env bash
# Fibers, events and the PollThread driver: 27 scenarios, each in a child process with
# a 60 s kill deadline, most with a control next to it. Scenario to entry map: see
# MANIFEST.md. Usage: run.sh [all|list|<scenario>]   (default: all)
set -uo pipefail
source "$(dirname "$0")/../_lib/common.sh"
cd "$(dirname "$0")"
cargo build --locked --offline --quiet || exit 1
timeout -k 5 1800 "$CARGO_TARGET_DIR/debug/fiberdriver" "${@:-all}" 2>&1 | kl_scrub | tee "$OUT/run.log"
