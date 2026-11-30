#!/usr/bin/env bash
# ClientPool scenarios, each in its own process under a kill timeout:
#   s1 <fast> <held> <released> [pipelined]   K37: in-flight requests count as failures
#   s2 <err|ok> <n>                           K37: application-error replies count too
#   s3 <closed|failed|control>                K38: get_client holds the pool lock while it reconnects
#   s4, s4b                                   K57: LEAST_LATENCY and the latency recorder
#   s5a, s5b, s5c                             K43: is_idle with an epoch timestamp, or an older one
# s5b and s5c run in both the dev profile (overflow checks on) and release.
# Usage: run.sh [debug|release <scenario> [args...]]   (default: the full matrix below)
set -uo pipefail
source "$(dirname "$0")/../_lib/common.sh"
cd "$(dirname "$0")"
cargo build --locked --offline --quiet || exit 1
cargo build --locked --offline --quiet --release || exit 1
run1() { # <profile> <timeout_s> <scenario> [args...]
  local prof=$1 to=$2; shift 2
  local start end st
  echo "=== $prof $*"
  start=$(date +%s.%N)
  timeout -s KILL "$to" "$CARGO_TARGET_DIR/$prof/poolrepro" "$@" 2>&1 | kl_scrub
  st=${PIPESTATUS[0]}
  end=$(date +%s.%N)
  echo "EXIT_STATUS=$st WALL=$(awk "BEGIN{printf \"%.2f\", $end - $start}")s"
}
{
if [[ $# -gt 0 ]]; then run1 "$1" 110 "${@:2}"; exit; fi
run1 debug 60 s1 0 26 0
run1 debug 60 s1 10 16 0
run1 debug 60 s1 15 21 0
run1 debug 60 s1 26 0 0 1
run1 debug 60 s1 0 26 1
run1 debug 60 s1 0 9 0
run1 debug 60 s1 10 9 0
run1 debug 60 s2 err 26
run1 debug 60 s2 err 10
run1 debug 60 s2 ok 26
run1 debug 110 s3 control
run1 debug 110 s3 closed
run1 debug 110 s3 failed
run1 debug 60 s4
run1 debug 60 s4b
run1 debug 60 s5a
run1 debug 60 s5b
run1 debug 60 s5c
run1 release 60 s5b
run1 release 60 s5c
} | tee "$OUT/run.log"
