#!/usr/bin/env bash
# Request options, retries, timeouts and the offline queue. Each scenario starts a real
# TCP Server and Client on 127.0.0.1 and runs in its own process under a timeout, twice:
#   s1        K40  only attempts that time out are retried
#   s2server  K56  timed-out requests in the offline queue are sent after reconnect
#   s2local        (the same, with a local close instead of a server restart)
#   s3        K42, K47  a timed-out future is rewritten by a late reply; its entry stays
#   s4        K46  RequestOptions::no_timeout() ends after one second
#   s5        K44  the coordinator miscounts in_flight and timed_out
#   s6race    K61  concurrent submitters while disconnected expire fresh requests
#   s6wrap    K61  expire_stale_at on a queue alone
# Usage: run.sh [scenario...]   (default: all of them)
set -uo pipefail
source "$(dirname "$0")/../_lib/common.sh"
cd "$(dirname "$0")"
cargo build --locked --offline --quiet || exit 1
scen=("$@"); [[ ${#scen[@]} -eq 0 ]] && scen=(s1 s2server s2local s3 s4 s5 s6race s6wrap)
for s in "${scen[@]}"; do
  for i in 1 2; do
    echo "=== $s run $i"
    timeout -k 5 120 "$CARGO_TARGET_DIR/debug/retryrepro" "$s" 2>&1 | kl_scrub
    echo "EXIT=${PIPESTATUS[0]}"
  done
done | tee "$OUT/run.log"
