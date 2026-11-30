#!/usr/bin/env bash
# The TCP connect wait, srpc_tcp_wait_writable_once in rpc/srpc_connect.c.
#
# Part 1, fixed-behaviour check (a67fc58, "connect: srpc_tcp_wait_writable_once waits
# with poll(), not select()"): before that commit, FD_SET on a socket numbered 1024 or
# more wrote past the stack fd_set and select() rewrote the caller's stack. These cases
# connect from sockets numbered up to 2000 and must all report a correct result:
#   c/harness.c     calls the C leaf directly, x86_64 only (an asm shim checks that
#                   rbx and rbp survive the call); built from today's rpc/srpc_connect.c
#                   with build.rs's flags, again under AddressSanitizer, and linked
#                   against the object inside $BUILD/libsrpc.a when a build exists
#   factory/client  the Rust lane: TcpFactory::connect and Client::connect
#   native_policy   the C++ lane: $BUILD/test_native_policy run by c/fill_exec.c with
#                   its descriptors pushed up to N
# Part 2, K12 (a signal during the connect wait fails the connect): `eintr signal`
# sends SIGUSR1 (handler installed with SA_RESTART) to the connecting thread 200 ms
# into a 2000 ms wait on a full-backlog listener; `eintr nosignal` is the control.
#
# Needs a hard RLIMIT_NOFILE above 2100, cc (gcc) and, for the C++ lane, a finished
# CMake build ($SRPC_BUILD, default <repo>/build). Usage: run.sh
set -uo pipefail
source "$(dirname "$0")/../_lib/common.sh"
HERE=$(cd "$(dirname "$0")" && pwd)
cd "$HERE"
cargo build --locked --offline --quiet --release || exit 1
status_of() { # <exit status> -> text
  if [[ $1 -gt 128 ]]; then echo "signal=SIG$(kill -l $(($1 - 128)) 2>/dev/null)(status $1)"; else echo "exit=$1"; fi
}
case1() { # <label> <command...>: one process, 30 s kill deadline, informative lines only
  local label=$1; shift
  local out st
  out=$(timeout -s KILL 30 "$@" 2>&1); st=$?
  printf '[%s] %s\n' "$label" "$(status_of $st)"
  printf '%s\n' "$out" | grep -E 'RESULT|RPC|SIGNAL|ERROR: AddressSanitizer|SUMMARY|\*\*\*|panick|passed|ignored|failed' | grep -v PollThread | head -6
}
FDS=(10 1023 1030 1100 1160 1230 1370 2000)
{
echo "## part 1a: C harness on the C leaf"
B=$OUT/bin; mkdir -p "$B"
if [[ $(uname -m) == x86_64 ]]; then
  cc -std=gnu11 -O2 -g -fPIC -DREUSE_FIBER -I"$REPO" -c "$REPO/rpc/srpc_connect.c" -o "$B/srpc_connect_buildrs.o"
  cc -O0 -g c/harness.c "$B/srpc_connect_buildrs.o" -o "$B/h_gcc_buildrs"
  cc -std=gnu11 -O1 -g -fno-omit-frame-pointer -fsanitize=address -DREUSE_FIBER -I"$REPO" \
     c/harness.c "$REPO/rpc/srpc_connect.c" -o "$B/h_asan_gcc"
  bins=(h_gcc_buildrs h_asan_gcc)
  if [[ -f $BUILD/libsrpc.a ]]; then
    ar p "$BUILD/libsrpc.a" srpc_connect.c.o > "$B/srpc_connect_cmake.o"
    cc -O0 -g c/harness.c "$B/srpc_connect_cmake.o" -o "$B/h_clang_cmake"
    bins+=(h_clang_cmake)
  fi
  for b in "${bins[@]}"; do
    for fd in "${FDS[@]}"; do case1 "$b $fd 1200 accepting devnull" "$B/$b" "$fd" 1200 accepting devnull; done
    for fd in 10 1100 2000; do case1 "$b $fd 1200 fullbacklog devnull" "$B/$b" "$fd" 1200 fullbacklog devnull; done
  done
else
  echo "skipped: the harness's register check is x86_64 assembly"
fi
echo
echo "## part 1b: Rust lane, release"
for fd in 0 "${FDS[@]}"; do
  case1 "factory $fd 1200 accepting devnull" "$CARGO_TARGET_DIR/release/connsel" factory "$fd" 1200 accepting devnull
done
for fd in 0 1100 2000; do
  case1 "factory $fd 1200 fullbacklog devnull" "$CARGO_TARGET_DIR/release/connsel" factory "$fd" 1200 fullbacklog devnull
  case1 "factory $fd 1200 fullbacklog piperd" "$CARGO_TARGET_DIR/release/connsel" factory "$fd" 1200 fullbacklog piperd
done
for fd in 0 1023 1100 1230 2000; do case1 "client $fd" "$CARGO_TARGET_DIR/release/connsel" client "$fd"; done
echo
echo "## part 1c: C++ lane, test_native_policy with its descriptors pushed up"
if [[ -x $BUILD/test_native_policy ]]; then
  cc -O2 c/fill_exec.c -o "$B/fill_exec"
  for n in 0 1030 1100 1160 1230 1300 1370; do
    (cd "$OUT" && case1 "native_policy N=$n" "$B/fill_exec" "$n" "$BUILD/test_native_policy")
  done
else
  echo "skipped: no $BUILD/test_native_policy"
fi
echo
echo "## part 2: K12, a signal during the connect wait"
case1 "eintr nosignal 2000" "$CARGO_TARGET_DIR/release/connsel" eintr nosignal 2000
case1 "eintr signal 2000" "$CARGO_TARGET_DIR/release/connsel" eintr signal 2000
} 2>&1 | kl_scrub | tee "$OUT/run.log"
