#!/usr/bin/env bash
# Fixed-behaviour check for 12b2270 ("serializable: keep convertible C++ types off
# canonical impls in the bridges"). Before that commit, an unscoped enumeration or a
# class with a non-explicit operator int that carries the user's own 1-byte serialize/
# deserialize pair was encoded by a canonical lane (4 or 8 bytes) and decoded by the
# user's pair (1 byte), so the stream desynchronized; bool, char, float, const char*
# and string literals encoded silently. On a tree with the fix:
#   cases/       every case either runs the user's overload (USER-OVERLOAD in the
#                classification) or fails to compile, as before the regression
#   user_rt      every row is IN-SYNC with user_serialize_called=1
#   idl_rt, idl_reply   an IDL struct field of such a type round-trips
#   pos_rt, str_raw     positive controls: canonical types still round-trip byte for byte
# Needs a finished CMake build ($SRPC_BUILD, default <repo>/build). Usage: run.sh
set -uo pipefail
source "$(dirname "$0")/../_lib/common.sh"
HERE=$(cd "$(dirname "$0")" && pwd)
kl_cxx_setup
NM=${NM:-$(dirname "$CXX")/llvm-nm}; export NM
C=$OUT/cases; mkdir -p "$C"
G=$OUT/gen; mkdir -p "$G"; cp "$HERE/idl/enumrec.rpc" "$HERE/idl/enumrec.h" "$G/"
{
python3 -B -c 'import sys; sys.path.insert(0, sys.argv[1]); from simplerpcgen.rpcgen import rpcgen; rpcgen(sys.argv[2], ["cpp"])' \
  "$REPO/pylib" "$G/enumrec.rpc"
if cmp -s "$G/enumrec.h" "$HERE/idl/enumrec.h"; then echo "generator: enumrec.h unchanged"; else echo "generator: enumrec.h CHANGED (using the regenerated one)"; fi
echo "=== cases (each case encodes one value; -O0 keeps the instantiations visible to nm)"
for f in "$HERE"/cases/*.cc; do
  c=$(basename "$f" .cc)
  rm -f "$C/$c.o" "$C/$c.run"
  if cxx_compile "$f" "$C/$c.o" -O0 -g0 -ferror-limit=50 > "$C/$c.err" 2>&1; then
    cxx_link "$C/$c" "$C/$c.o" > "$C/$c.lnk" 2>&1 && timeout 20 "$C/$c" > "$C/$c.run" 2>&1
  else rm -f "$C/$c.o"; fi
done
python3 -I "$HERE/classify.py" "$C"
for p in "src/user_rt" "src/pos_rt" "src/str_raw" "idl/idl_rt" "idl/idl_reply"; do
  n=$(basename "$p")
  echo "=== $n"
  if cxx_compile "$HERE/$p.cc" "$OUT/$n.o" -O0 -I"$G" -I"$BUILD/bench-include" > "$OUT/$n.err" 2>&1 &&
     cxx_link "$OUT/$n" "$OUT/$n.o" > "$OUT/$n.lnk" 2>&1; then
    timeout 20 "$OUT/$n"; echo "exit=$?"
  else echo "BUILD FAILED: $(grep -m1 'error:' "$OUT/$n.err")"; fi
done
} 2>&1 | kl_scrub | tee "$OUT/run.log"
