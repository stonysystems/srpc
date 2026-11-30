#!/usr/bin/env bash
# K162: in generated C++, a borrow or Drop temporary taken in an if-let, match or
# while-let head is released before the arm runs.
#   scrutinee.rs   S1-S12, built twice: by rustc --edition 2021 (rust_main.rs) and by
#                  the pinned transpiler, whose module Clang compiles in C++23 mode
#                  (cpp_main.cc); each scenario prints one line per language
#   rangefor.cc    S13, hand-written C++: a range-for in the emitter's two spellings
#                  holds its borrow; the same initializer hoisted into a statement drops it
#   scan_heads.py  the survey of base/ misc/ reactor/ rpc/, with scan_control.rs as its
#                  positive control
# A verdict line follows each scenario: PASS when both languages print what K162 says
# they print (a difference where it reports one, the same line where it does not).
# Needs rustc, python3 and timeout on PATH, the built transpiler (CMake target
# build_rusty_cpp_transpiler), third-party/rusty-cpp's headers and a configured CMake build
# ($SRPC_BUILD, default <repo>/build) for its C++ compiler and link flags; no SRPC module
# or library is used. A finished build adds the comparison with its generated modules.
# The transpiler runs `cargo metadata` on the nearest Cargo.toml above its input, so with
# the default $OUT (<repo>/target/...) it also needs cargo and the root's dependencies in
# Cargo's cache; KL_OUT outside any Cargo project avoids that.
# Exit status: 0 when every verdict is PASS, 1 when one is FAIL, 2 when a prerequisite
# is missing. Usage: run.sh
set -uo pipefail
source "$(dirname "$0")/../_lib/common.sh"
HERE=$(cd "$(dirname "$0")" && pwd)
TX=$REPO/third-party/rusty-cpp/target/release/rusty-cpp-transpiler
INC=$REPO/third-party/rusty-cpp/include
CACHE=$BUILD/CMakeCache.txt
if [[ ! -x $TX ]]; then
  echo "need the built transpiler $TX (cmake --build <build> --target build_rusty_cpp_transpiler)" >&2
  exit 2
fi
if [[ ! -f $INC/rusty/rusty.hpp ]]; then
  echo "need third-party/rusty-cpp initialized in $REPO (git submodule update --init --recursive)" >&2
  exit 2
fi
if [[ ! -f $CACHE ]]; then
  echo "need a configured CMake build of this tree in $BUILD for its C++ compiler (set SRPC_BUILD)" >&2
  exit 2
fi
for tool in rustc python3 timeout; do
  if ! command -v "$tool" > /dev/null; then
    echo "need $tool on PATH" >&2
    exit 2
  fi
done
# The transpiler's input is a copy in $OUT. Like the transpiler (nearest_cargo_manifest),
# look for the nearest Cargo.toml above it: when there is one, the transpiler runs
# `cargo metadata --all-features` on that manifest before it transpiles.
MANIFEST_ABOVE=
d=$OUT
while :; do
  if [[ -f $d/Cargo.toml ]]; then MANIFEST_ABOVE=$d/Cargo.toml; break; fi
  [[ $d == / ]] && break
  d=$(dirname "$d")
done
if [[ -n $MANIFEST_ABOVE ]] && ! command -v cargo > /dev/null; then
  echo "need cargo on PATH: the transpiler reads $MANIFEST_ABOVE (or set KL_OUT outside any Cargo project)" >&2
  exit 2
fi
# kl_cxx_setup is not used: it requires libsrpc.a and the module map, and cxx_compile and
# cxx_link compile against SRPC's modules and link libsrpc.a. The compiler and the link
# flags are read from the cache with the same sed expressions.
CXX=${CXX:-$(sed -n 's/^CMAKE_CXX_COMPILER:[A-Z]*=//p' "$CACHE")}
CXX_LINK_FLAGS=$(sed -n 's/^CMAKE_EXE_LINKER_FLAGS:[A-Z]*=//p' "$CACHE")
# The one-off probe's flags: the C++23 mode and RUSTY_PORTABLE_INTRINSICS of the
# transpiler's own crate builds, libc++ and rusty-cpp's headers.
FL=(-std=c++23 -stdlib=libc++ -march=native -DRUSTY_PORTABLE_INTRINSICS=1 -I"$INC" -O1 -g)

# name|expected Rust line|expected C++ line ("" = no line in that language)
SCEN=(
  [1]="if-let, the arm borrows the cell again|held|released"
  [2]="if-let, its else borrows the cell again|held|released"
  [3]="match, the arm borrows the cell mutably|v=3 held|v=3 released"
  [4]="while-let, the body borrows the cell again|v=2 held|v=2 released"
  [5]="control: if-let whose pattern binds the guard itself|held|held"
  [6]="let-else, the else block borrows the cell again|released|released"
  [7]="for over a borrow, in a method|v=3 held|v=3 held"
  [8]="for over a borrow, in a trait impl, called directly and through dyn|v=4 held v=4 held|v=4 held v=4 held"
  [9]="Drop ledger: Drop temporary in an if-let head|arm drop|drop arm"
  [10]="Drop ledger: Drop temporary in a match head|arm drop|drop arm"
  [11]="Lion readiness.rs:51 head, r.borrow_mut().get_mut(&k), then the value|held v=1|released v=1"
  [12]="Lion tls.rs:216 head, a tuple pattern over c.borrow().as_ref()|v=6 held|v=6 released"
  [13]="hand-written C++ range-for: member form, UFCS form, hoisted statement||held held released"
)

run_bin() { # <label> <binary> <output file>: run with a deadline; a failure is a FAIL
  timeout 20 "$2" > "$3" 2> "$3.err"
  local rc=$?
  if [[ $rc -ne 0 ]]; then echo "FAIL: $1 exit=$rc $(head -c 300 "$3.err")"; fails=$((fails + 1)); fi
  if ! grep -q '^0 1$' "$3"; then echo "FAIL: $1 did not reach its end marker"; fails=$((fails + 1)); fi
}
# Join each scenario's events, in order, into one line: scenario<TAB>words
lines() {
  awk '$0 ~ /^[0-9]+ [0-9]+$/ && $1 != 0 {
    w = $2 == 0 ? "released" : $2 == 1 ? "held" : $2 == 2 ? "arm" : $2 == 3 ? "drop" \
      : $2 >= 1000 ? "v=" ($2 - 1000) : "event=" $2
    l[$1] = ($1 in l) ? l[$1] " " w : w
  } END { for (k in l) print k "\t" l[k] }' "$1"
}
line_of() { awk -F '\t' -v k="$1" '$1 == k { print $2 }' "$2"; }

{
fails=0
echo "# rustc: $(rustc --version)"
echo "# c++: $("$CXX" --version | head -1)"
echo "# transpiler: $("$TX" --build-info)"
echo

echo "## build"
rm -f "$OUT"/{rust_probe,cpp_probe,rangefor,scrutinee_probe.cppm,scrutinee_probe.pcm,scrutinee_probe.o,cpp_main.o}
# Rust side; rustc writes only the binary named by -o.
if rustc --edition 2021 -O -o "$OUT/rust_probe" "$HERE/rust_main.rs" > "$OUT/rustc.log" 2>&1; then
  echo "rustc --edition 2021 -O: ok"
else echo "rustc failed: $(grep -m1 'error' "$OUT/rustc.log")"; fi
# C++ side: transpile a copy, precompile the module, compile it and the driver, link.
# In place, scrutinee.rs always sits under the checkout's Cargo.toml; whether the copy
# does depends on $OUT (MANIFEST_ABOVE), and the default <repo>/target/... still does.
cp "$HERE/scrutinee.rs" "$OUT/scrutinee.rs"
if [[ -n $MANIFEST_ABOVE ]]; then
  echo "transpiler input <out>/scrutinee.rs is under $MANIFEST_ABOVE: the transpiler runs cargo metadata on it"
else
  echo "transpiler input <out>/scrutinee.rs is under no Cargo.toml: no cargo metadata"
fi
if ! "$TX" "$OUT/scrutinee.rs" -m scrutinee_probe -o "$OUT/scrutinee_probe.cppm" > "$OUT/transpile.log" 2>&1; then
  # The first error line names the step; a Cargo failure gives its cause on the last line.
  first=$(grep -m1 -E '^(Error|error)' "$OUT/transpile.log")
  last=$(grep -v '^[[:space:]]*$' "$OUT/transpile.log" | tail -1 | sed 's/^[[:space:]]*//')
  echo "transpile failed: ${first:-$last}"
  if [[ -n $first && $last != "$first" ]]; then echo "  last line of transpile.log: $last"; fi
elif ! { "$CXX" "${FL[@]}" -x c++-module --precompile "$OUT/scrutinee_probe.cppm" -o "$OUT/scrutinee_probe.pcm" &&
         "$CXX" "${FL[@]}" -c "$OUT/scrutinee_probe.pcm" -o "$OUT/scrutinee_probe.o" &&
         "$CXX" "${FL[@]}" -fmodule-file=scrutinee_probe="$OUT/scrutinee_probe.pcm" \
           -c "$HERE/cpp_main.cc" -o "$OUT/cpp_main.o" &&
         # shellcheck disable=SC2086
         "$CXX" $CXX_LINK_FLAGS "$OUT/scrutinee_probe.o" "$OUT/cpp_main.o" -o "$OUT/cpp_probe"
       } > "$OUT/cxx.log" 2>&1; then
  echo "transpile: ok; C++ build of the generated module failed: $(grep -m1 'error' "$OUT/cxx.log")"
else
  echo "transpile: ok; C++ build of the generated module and cpp_main.cc (${FL[*]}): ok"
fi
rm -f "$OUT"/{scrutinee_probe.pcm,scrutinee_probe.o,cpp_main.o} # the .pcm alone is about 40 MB
# shellcheck disable=SC2086
if "$CXX" "${FL[@]}" $CXX_LINK_FLAGS "$HERE/rangefor.cc" -o "$OUT/rangefor" > "$OUT/rangefor.log" 2>&1; then
  echo "rangefor.cc: ok"
else echo "C++ build of rangefor.cc failed: $(grep -m1 'error' "$OUT/rangefor.log")"; fi
: > "$OUT/rust.out"; : > "$OUT/cpp.out"; : > "$OUT/rangefor.out"
[[ -x $OUT/rust_probe ]] && run_bin rust_probe "$OUT/rust_probe" "$OUT/rust.out"
[[ -x $OUT/cpp_probe ]] && run_bin cpp_probe "$OUT/cpp_probe" "$OUT/cpp.out"
[[ -x $OUT/rangefor ]] && run_bin rangefor "$OUT/rangefor" "$OUT/rangefor.out"
grep -h '^# __cplusplus' "$OUT/cpp.out" "$OUT/rangefor.out" | sort -u | sed 's/^# /C++ mode of cpp_probe and rangefor: /'
lines "$OUT/rust.out" > "$OUT/rust.lines"
cat "$OUT/cpp.out" "$OUT/rangefor.out" > "$OUT/cpp.all"
lines "$OUT/cpp.all" > "$OUT/cpp.lines"
echo

echo "## the heads as the transpiler emitted them (scrutinee_probe.cppm)"
grep -n -E '_iflet_scrutinee = |auto&& _m = |auto&& _whilelet = |_let_else_scrutinee_[0-9]+ = |for \(auto&& ' \
  "$OUT/scrutinee_probe.cppm" 2> /dev/null | sed -E 's/^([0-9]+): */\1: /'
echo
echo "## the same heads in this build's generated modules, for comparison"
G=$BUILD/goal0-crate-cpp
if [[ -d $G ]]; then
  grep -n -E 'for \(auto&& e : rusty::for_in\(rusty::iter\((this->events_\.borrow\(\)|rusty::borrow\(self_\.events_\))' \
    "$G/srpc.reactor.cppm" | sed -E 's/^([0-9]+): */srpc.reactor.cppm:\1: /'
  grep -n -E '_iflet_scrutinee = .*(\(c\.borrow\(\)\)|r\.borrow_mut\(\)->get_mut)' \
    "$G/lion-reactor/lion_reactor.cppm" "$G/lion-executor/lion_executor.cppm" | sed -E "s#^$G/[^/]*/##"
else
  echo "skipped: no $G"
fi
echo

echo "## scenarios (held: the cell could not be borrowed again in the arm; v=<n>: a value read)"
for i in "${!SCEN[@]}"; do
  IFS='|' read -r name want_rs want_cpp <<< "${SCEN[$i]}"
  got_rs=$(line_of "$i" "$OUT/rust.lines"); got_cpp=$(line_of "$i" "$OUT/cpp.lines")
  echo "S$i $name"
  [[ $i -ne 13 ]] && echo "  rust: ${got_rs:-(no output)}"
  echo "  c++:  ${got_cpp:-(no output)}"
  if [[ $i -eq 13 ]]; then expect="hand-written C++ only, expected '$want_cpp'"
  elif [[ $want_rs == "$want_cpp" ]]; then expect="K162 expects no difference: '$want_rs' in both"
  else expect="K162 expects a difference: Rust '$want_rs', C++ '$want_cpp'"; fi
  if [[ $got_rs == "$want_rs" && $got_cpp == "$want_cpp" ]]; then echo "  PASS: $expect"
  else echo "  FAIL: $expect"; fails=$((fails + 1)); fi
done
echo

echo "## survey of base/ misc/ reactor/ rpc/ (scan_heads.py)"
# The file list goes through a file, so find's status is kept (pipefail is on); paths
# stay relative to the checkout, as in the rows the scanner prints.
(cd "$REPO" && LC_ALL=C find base misc reactor rpc -name '*.rs' | LC_ALL=C sort) > "$OUT/scan.files" 2>&1
find_rc=$?
files=()
mapfile -t files < <(grep '\.rs$' "$OUT/scan.files")
grep -v '\.rs$' "$OUT/scan.files"
(cd "$REPO" && python3 -I -B "$HERE/scan_heads.py" "${files[@]}") > "$OUT/scan.tsv" 2>&1
scan_rc=$?
cat "$OUT/scan.tsv"
total=$(sed -n 's/^# heads: \([0-9]*\) .*/\1/p' "$OUT/scan.tsv")
affected=$(awk -F '\t' '$4 == "prod" && $3 != "for"' "$OUT/scan.tsv" | wc -l)
expect="K162 expects for loops to be the only guard-producing heads outside test code"
if [[ $find_rc -eq 0 && ${#files[@]} -gt 0 && $scan_rc -eq 0 && ${total:-0} -gt 0 && $affected -eq 0 ]]; then
  echo "PASS: $expect (${#files[@]} files)"
else
  echo "FAIL: $expect (find exit $find_rc, ${#files[@]} files, scanner exit $scan_rc, ${total:-no} heads, $affected others)"
  fails=$((fails + 1))
fi
echo
echo "## scanner positive control (scan_control.rs)"
(cd "$HERE" && python3 -I -B scan_heads.py scan_control.rs) > "$OUT/scan_control.tsv" 2>&1
cut -f2-4 "$OUT/scan_control.tsv" | sed -E 's/\t/ /g'
want=$(grep -n '// HIT' "$HERE/scan_control.rs" | cut -d: -f1 | tr '\n' ' ')
got=$(awk -F '\t' '$4 == "prod" { printf "%s ", $2 }' "$OUT/scan_control.tsv")
tests=$(awk -F '\t' '$4 == "test"' "$OUT/scan_control.tsv" | wc -l)
if [[ $got == "$want" && $tests -eq 1 ]]; then echo "PASS: every HIT line reported, nothing else, one test head"
else echo "FAIL: HIT lines $want; reported $got; test heads $tests"; fails=$((fails + 1)); fi
echo
echo "## $fails FAIL"
exit $((fails > 0))
} 2>&1 | kl_scrub | tee "$OUT/run.log"
exit "${PIPESTATUS[0]}"
