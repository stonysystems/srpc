#!/usr/bin/env bash
# K55: a HALF_OPEN circuit breaker whose probe ends without a success or a transport
# error keeps rejecting with 16. tests/breaker_direct.rs drives CircuitBreaker with
# injected timestamps; tests/client_breaker.rs runs a real Client and Server over the
# in-memory channel and over loopback TCP. Every test asserts the behaviour it shows,
# so a test that FAILS here means the behaviour changed.
# Usage: run.sh [test-name-filter]. The log goes to $OUT/run.log.
set -euo pipefail
source "$(dirname "$0")/../_lib/common.sh"
cd "$(dirname "$0")"
timeout -k 5 600 cargo test --locked --offline -- --nocapture --test-threads=1 "$@" 2>&1 | kl_scrub | tee "$OUT/run.log"
