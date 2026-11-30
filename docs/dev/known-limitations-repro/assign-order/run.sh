#!/usr/bin/env bash
# K161: an assignment whose right side lives inside what the left side owns. Every C++
# program is built with -fsanitize=address against the module files, libsrpc.a and
# rusty-cpp archives of an AddressSanitizer build of this tree, and run once per scenario.
#   hand-written C++ (handwritten.cc)
#     vec-self-move stdvec-self-move box-self-move arc-self-copy option-self-move
#     vecdeque-self-move     expected: heap-use-after-free in the left side's operator=
#     vec-temp-first box-temp-first arc-temp-first
#                            controls, the right side moved into a temporary first:
#                            expected: no report, the value printed
#   transpiled Rust (shapes.rs, as module k161_shapes, called by driver.cc)
#     for-vec for-hashmap iflet-box
#                            expected: heap-use-after-free in C++, while the same
#                            shapes.rs built by rustc (oracle.rs) prints 2, 2 and 7
#   census                   destroy-first assignment operators in rusty-cpp's vendored
#                            ports (census.py): expected 14, 7, 5 and 0
# An expected report counts only when it is a heap-use-after-free and the named operator
# is in both the access stack and the "freed by" stack (asan_reduce.py, which also cuts
# the report down for the log). Each scenario ends with a one-line verdict; run.sh exits
# 1 when any verdict is not as expected, 2 when a prerequisite is missing.
#
# Needs an AddressSanitizer build: SRPC_BUILD=<repo>/build-san-address, which
# scripts/run_sanitizer_battery.sh address makes (the default <repo>/build is a Release
# build, and run.sh refuses a build whose SRPC_SANITIZER is not address). The transpiled
# group also needs rustc, cargo (given a file inside the checkout, the transpiler runs
# cargo metadata on the checkout's Cargo.toml) and the built transpiler,
# third-party/rusty-cpp/target/release/rusty-cpp-transpiler (CMake target
# build_rusty_cpp_transpiler; RUSTY_CPP_TRANSPILER names another one).
# Usage: SRPC_BUILD=<repo>/build-san-address run.sh [scenario...]   (default: all)
set -uo pipefail
source "$(dirname "$0")/../_lib/common.sh"
HERE=$(cd "$(dirname "$0")" && pwd)
kl_cxx_setup
san=$(sed -n 's/^SRPC_SANITIZER:[A-Z]*=//p' "$BUILD/CMakeCache.txt")
if [[ $san != address ]]; then
  echo "need an AddressSanitizer build of this tree, $BUILD has SRPC_SANITIZER=${san:-unset}:" \
       "run scripts/run_sanitizer_battery.sh address and set SRPC_BUILD=<repo>/build-san-address" >&2
  exit 2
fi

# name|kind|label|operator regex (over asan_reduce.py's shortened names)|expected stdout
SCENARIOS=(
  'vec-self-move|uaf|Vec::operator=(Vec&&)|Vec@vec_port\.vec<\.\.\.>::operator=\(.*&&\)'
  'vec-temp-first|clean||-|vec-temp-first: size=2 first=7'
  'stdvec-self-move|uaf|std::vector::operator=(vector&&)|std::__1::vector<\.\.\.>::operator=\(.*&&\)'
  'box-self-move|uaf|Box::operator=(Box&&)|rusty::Box<\.\.\.>::operator=\(.*&&\)'
  'box-temp-first|clean||-|box-temp-first: value=2'
  'arc-self-copy|uaf|Arc::operator=(const Arc&)|rusty::Arc<\.\.\.>::operator=\(.*const&\)'
  'arc-temp-first|clean||-|arc-temp-first: value=2'
  'option-self-move|uaf|Option::operator=(Option&&)|rusty::Option<\.\.\.>::operator=\(.*&&\)'
  'vecdeque-self-move|uaf|VecDeque::operator=(VecDeque&&)|rusty::VecDeque<\.\.\.>::operator=\(.*&&\)'
  'for-vec|transpiled|Vec::operator=(Vec&&)|Vec@vec_port\.vec<\.\.\.>::operator=\(.*&&\)|for-vec: 2'
  'for-hashmap|transpiled|RawTable::operator=(const RawTable&)|RawTable@hashbrown<\.\.\.>::operator=\(.*const&\)|for-hashmap: 2'
  'iflet-box|transpiled|std::variant::operator=(variant&&)|std::__1::variant<\.\.\.>::operator=\(.*&&\)|iflet-box: 7'
  'census|census'
)
declare -A KIND
for s in "${SCENARIOS[@]}"; do KIND[${s%%|*}]=$(cut -d'|' -f2 <<< "$s"); done
if [[ $# -gt 0 ]]; then
  for s in "$@"; do [[ -n ${KIND[$s]:-} ]] || { echo "unknown scenario '$s'" >&2; exit 2; }; done
  selected=" $* "
else
  selected=" ${!KIND[*]} "
fi
want() { [[ $selected == *" $1 "* ]]; }
need_kind() { local s; for s in "${SCENARIOS[@]}"; do want "${s%%|*}" && [[ $(cut -d'|' -f2 <<< "$s") == "$1" ]] && return 0; done; return 1; }

TRANSPILER=${RUSTY_CPP_TRANSPILER:-$REPO/third-party/rusty-cpp/target/release/rusty-cpp-transpiler}
if need_kind transpiled; then
  if [[ ! -x $TRANSPILER ]]; then
    echo "need the built transpiler $TRANSPILER: cmake --build $BUILD --target build_rusty_cpp_transpiler" >&2
    exit 2
  fi
  command -v rustc > /dev/null || { echo "need rustc on PATH for the Rust oracle" >&2; exit 2; }
  command -v cargo > /dev/null ||
    { echo "need cargo on PATH: the transpiler runs cargo metadata on $REPO/Cargo.toml" >&2; exit 2; }
fi

export ASAN_OPTIONS=detect_leaks=1
SYMBOLIZER=$(dirname "$CXX")/llvm-symbolizer
[[ -x $SYMBOLIZER ]] && export ASAN_SYMBOLIZER_PATH=$SYMBOLIZER

asan_build() { # <name> <source> [extra compile flags...]: $OUT/<name>.o, log in $OUT/<name>.build.log
  local n=$1 src=$2; shift 2
  cxx_compile "$src" "$OUT/$n.o" -fsanitize=address "$@" > "$OUT/$n.build.log" 2>&1
}
build_failed() { # <name>: the first clang or rustc error, its location stripped before the cut
  echo "BUILD FAILED: $1: $(grep -m1 -E 'error(\[E[0-9]+\])?: ' "$OUT/$1.build.log" |
    sed -E 's#^.*(error(\[E[0-9]+\])?: )#\1#' | cut -c1-240)"
}
# run_uaf <scenario> <label> <regex> <binary> <arg>: the expected heap-use-after-free
run_uaf() {
  timeout 60 "$4" "$5" > "$OUT/$1.out" 2> "$OUT/$1.err"; local rc=$?
  [[ -s $OUT/$1.out ]] && sed 's/^/  stdout: /' "$OUT/$1.out"
  python3 -B "$HERE/asan_reduce.py" "$OUT/$1.err" "$rc" "$1" "$2" "$3"
}
# run_clean <scenario> <expected stdout> <binary> <arg>: a run with no report
run_clean() {
  timeout 60 "$3" "$4" > "$OUT/$1.out" 2> "$OUT/$1.err"; local rc=$?
  local got; got=$(cat "$OUT/$1.out")
  echo "  stdout: $got"
  if [[ $rc -eq 0 && $got == "$2" && ! -s $OUT/$1.err ]]; then
    echo "$1: clean, prints \"$got\" (expected)"
  else
    grep -m3 -E 'ERROR|SUMMARY' "$OUT/$1.err" | sed -E 's/^==[0-9]+==//; s/0x[0-9a-f]+/<addr>/g; s/^/  /'
    echo "$1: FAIL: exit $rc, stdout \"$got\", stderr $(wc -l < "$OUT/$1.err") lines; expected exit 0," \
         "\"$2\" and no report"
    return 1
  fi
}

{
fails=0 total=0
verdict() { total=$((total + 1)); [[ $1 -eq 0 ]] || fails=$((fails + 1)); }
echo "compiler: $("$CXX" --version | head -1), -O2 -g -fsanitize=address"
echo "build: $BUILD (SRPC_SANITIZER=$san)"

if need_kind uaf || need_kind clean; then
  echo
  echo "## hand-written C++ (handwritten.cc)"
  hand_ok=1
  { asan_build handwritten "$HERE/handwritten.cc" &&
      cxx_link "$OUT/handwritten" "$OUT/handwritten.o" -- -fsanitize=address >> "$OUT/handwritten.build.log" 2>&1; } ||
    { hand_ok=0; build_failed handwritten; }
  rm -f "$OUT/handwritten.o"
  for s in "${SCENARIOS[@]}"; do
    IFS='|' read -r name kind label regex expect <<< "$s"
    want "$name" || continue
    [[ $kind == uaf || $kind == clean ]] || continue
    echo "=== $name"
    if [[ $hand_ok -eq 0 ]]; then echo "$name: FAIL: not built"; verdict 1; continue; fi
    if [[ $kind == uaf ]]; then run_uaf "$name" "$label" "$regex" "$OUT/handwritten" "$name"
    else run_clean "$name" "$expect" "$OUT/handwritten" "$name"; fi
    verdict $?
  done
fi

if need_kind transpiled; then
  echo
  echo "## transpiled Rust (shapes.rs): rustc and the pinned transpiler"
  echo "transpiler: $("$TRANSPILER" --build-info)"
  echo "rustc: $(rustc --version)"
  trans_ok=1
  if ! "$TRANSPILER" "$HERE/shapes.rs" -o "$OUT/k161_shapes.cppm" -m k161_shapes > "$OUT/transpile.log" 2>&1; then
    trans_ok=0; echo "TRANSPILE FAILED: $(head -3 "$OUT/transpile.log")"
  else
    echo "generated module: $(grep -c '' "$OUT/k161_shapes.cppm") lines, $(grep -c 'UNSUPPORTED' "$OUT/k161_shapes.cppm") UNSUPPORTED notes:"
    grep 'UNSUPPORTED' "$OUT/k161_shapes.cppm" | sed 's/^/  /'
    for f in for_vec for_hashmap iflet_box; do
      echo "generated $f, up to its assignment:"
      sed -n "/^export [a-z0-9_]* $f(.*) {\$/,/^ *[a-z]* = std::move(/p" "$OUT/k161_shapes.cppm" | sed 's/^/  | /'
    done
    if ! asan_build k161_shapes "$OUT/k161_shapes.cppm" -fmodule-output="$OUT/k161_shapes.pcm"; then
      trans_ok=0; build_failed k161_shapes
    elif ! { asan_build driver "$HERE/driver.cc" -fmodule-file=k161_shapes="$OUT/k161_shapes.pcm" &&
             cxx_link "$OUT/driver" "$OUT/driver.o" "$OUT/k161_shapes.o" -- -fsanitize=address \
               >> "$OUT/driver.build.log" 2>&1; }; then
      trans_ok=0; build_failed driver
    fi
    rm -f "$OUT/k161_shapes.pcm" "$OUT/k161_shapes.o" "$OUT/driver.o"
  fi
  oracle_ok=1
  rustc --edition 2021 -O -o "$OUT/oracle" "$HERE/oracle.rs" > "$OUT/oracle.build.log" 2>&1 ||
    { oracle_ok=0; build_failed oracle; }
  for s in "${SCENARIOS[@]}"; do
    IFS='|' read -r name kind label regex expect <<< "$s"
    want "$name" && [[ $kind == transpiled ]] || continue
    echo "=== $name (rustc)"
    if [[ $oracle_ok -eq 0 ]]; then echo "$name (rustc): FAIL: not built"; verdict 1
    else
      timeout 60 "$OUT/oracle" "$name" > "$OUT/$name.rustc.out" 2>&1; rc=$?
      got=$(cat "$OUT/$name.rustc.out"); echo "  stdout: $got"
      if [[ $rc -eq 0 && $got == "$expect" ]]; then echo "$name (rustc): prints \"$got\" (expected)"; verdict 0
      else echo "$name (rustc): FAIL: exit $rc; expected exit 0 and \"$expect\""; verdict 1; fi
    fi
    echo "=== $name (transpiled C++)"
    if [[ $trans_ok -eq 0 ]]; then echo "$name: FAIL: not built"; verdict 1; continue; fi
    run_uaf "$name" "$label" "$regex" "$OUT/driver" "$name"
    verdict $?
  done
fi

if want census; then
  echo
  echo "## census (census.py): assignment operators that run this->~T() before reading other"
  echo "=== vendored ports, third-party/rusty-cpp/transpiled/ ([built]: a module the build compiles)"
  ctmp=$OUT/census.txt
  (cd "$REPO/third-party/rusty-cpp/transpiled" &&
     python3 -B "$HERE/census.py" --modmap "$BUILD/goal0-battery-modules.modmap" vec_port btree_port std_port rc_port) \
    > "$ctmp" 2>&1
  cat "$ctmp"
  echo "=== the build's generated modules, goal0-crate-cpp (37 SRPC, the srpc umbrella, 6 Lion)"
  python3 -B "$HERE/census.py" "$BUILD/goal0-crate-cpp" > "$OUT/census-generated.txt" 2>&1
  grep -v '^take-first' "$OUT/census-generated.txt"
  counts=$(sed -n 's/^TOTAL \([a-z_]*\): destroy-first \([0-9]*\).*/\1 \2/p' "$ctmp" | tr '\n' ' ')
  generated=$(sed -n 's/^TOTAL .*: destroy-first \([0-9]*\),.*/\1/p' "$OUT/census-generated.txt")
  if [[ $counts == "vec_port 14 btree_port 7 std_port 5 rc_port 0 " && $generated == 0 ]]; then
    echo "census: destroy-first operators ${counts% }, generated modules $generated (expected 14, 7, 5, 0 and 0)"
    verdict 0
  else
    echo "census: FAIL: destroy-first operators ${counts% }, generated modules ${generated:-?};" \
         "expected vec_port 14 btree_port 7 std_port 5 rc_port 0, generated 0"
    verdict 1
  fi
fi

echo
echo "## summary: $((total - fails)) of $total verdicts as expected"
[[ $fails -eq 0 ]]
} 2>&1 | kl_scrub | tee "$OUT/run.log"
exit "${PIPESTATUS[0]}"
