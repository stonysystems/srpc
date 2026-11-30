#!/usr/bin/env bash
# K21: a truncated request or reply aborts the whole process. A driver runs each case in
# a child process with a bounded wait: a real srpc Server on 127.0.0.1:0 fed by a raw
# TcpStream (claims 1-3), a real srpc Client answered by a raw TcpListener (claim 4), the
# same requests over the in-memory channel (claim 5), and an isolated BinaryReadArchive
# check. Every case has a well-formed control.
# Usage: run.sh [1|2|3|4|5]   (default: all; debug build; RELEASE=1 for release)
set -uo pipefail
source "$(dirname "$0")/../_lib/common.sh"
cd "$(dirname "$0")"
prof=debug; flag=()
[[ ${RELEASE:-0} == 1 ]] && prof=release && flag=(--release)
cargo build --locked --offline --quiet "${flag[@]}" || exit 1
timeout -k 5 900 "$CARGO_TARGET_DIR/$prof/malformed" drive "$@" 2>&1 | kl_scrub | tee "$OUT/run.log"
