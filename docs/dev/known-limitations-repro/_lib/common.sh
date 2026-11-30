# Sourced by every program's run.sh. Nothing here is run by a gate.
#
# Sets:
#   REPO              the SRPC checkout (four levels above each program directory)
#   OUT               where the program writes its logs, and a C++ program its objects
#                     and binaries: $KL_OUT/<program>, default
#                     $REPO/target/known-limitations-repro-out/<program> (git-ignored)
#   CARGO_TARGET_DIR  default $REPO/target/known-limitations-repro, shared by every
#                     Rust program so srpc and Lion are compiled once
#   BUILD             a finished CMake build of this tree (default $REPO/build), used by
#                     the C++ programs for its BMIs, module map and libsrpc.a
# and, for the C++ programs, the functions cxx_compile and cxx_link.
#
# OUT is a sibling of CARGO_TARGET_DIR, not inside it. Cargo writes CACHEDIR.TAG only
# into a target directory it creates itself, and `cargo clean --target-dir` refuses a
# directory without one; with CARGO_TARGET_DIR set instead, `cargo clean` removes the
# whole directory, logs included.

KL_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
REPO=$(cd "$KL_DIR/../../.." && pwd)
PROGRAM=$(basename "$(cd "$(dirname "${BASH_SOURCE[1]}")" && pwd)")
: "${CARGO_TARGET_DIR:=$REPO/target/known-limitations-repro}"
export CARGO_TARGET_DIR
# Creating the default OUT creates the checkout's target/ when there is none yet; tag
# it as cargo would have, so the root build's target directory still carries the tag.
if [[ -z ${KL_OUT:-} && ! -e $REPO/target ]]; then
  mkdir -p "$REPO/target" &&
    printf '%s\n' 'Signature: 8a477f597d28d172789f06886806bc55' \
      '# This file is a cache directory tag, written as cargo writes it.' \
      '# For information about cache directory tags see https://bford.info/cachedir/' \
      > "$REPO/target/CACHEDIR.TAG"
fi
OUT=${KL_OUT:-$REPO/target/known-limitations-repro-out}/$PROGRAM
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
BUILD=${SRPC_BUILD:-$REPO/build}
[[ -d $BUILD ]] && BUILD=$(cd "$BUILD" && pwd)

# Print a log with absolute paths replaced, so a log can be compared across machines:
# the program's OUT, CARGO_TARGET_DIR, a build outside the checkout (SRPC_BUILD; its
# paths are compiled into the generated modules' messages), the checkout, and the home
# directory. A longer path goes first where one can be a prefix of another, and a build
# inside the checkout stays <repo>/build, as in the committed logs.
kl_scrub() {
  local rules=(-e "s#$OUT#<out>#g" -e "s#$CARGO_TARGET_DIR#<target>#g")
  [[ $BUILD == "$REPO"/* ]] || rules+=(-e "s#$BUILD#<build>#g")
  rules+=(-e "s#$REPO#<repo>#g" -e "s#$HOME#~#g")
  sed "${rules[@]}"
}

# The C++ toolchain is the one the CMake build used: the importer must use the same
# compiler and flags as the BMIs it loads (-march=native is an ABI requirement).
kl_cxx_setup() {
  local cache="$BUILD/CMakeCache.txt"
  if [[ ! -f "$cache" || ! -f "$BUILD/libsrpc.a" || ! -f "$BUILD/goal0-battery-modules.modmap" ]]; then
    echo "need a finished CMake build of this tree in $BUILD (set SRPC_BUILD)" >&2
    exit 2
  fi
  # cxx_compile includes rusty-cpp's headers from this checkout, as the CMake build does.
  if [[ ! -f $REPO/third-party/rusty-cpp/include/rusty/arc.hpp ]]; then
    echo "need third-party/rusty-cpp initialized in $REPO (git submodule update --init --recursive)" >&2
    exit 2
  fi
  CXX=${CXX:-$(sed -n 's/^CMAKE_CXX_COMPILER:[A-Z]*=//p' "$cache")}
  CC=${CC:-$(sed -n 's/^CMAKE_C_COMPILER:[A-Z]*=//p' "$cache")}
  CXX_LINK_FLAGS=$(sed -n 's/^CMAKE_EXE_LINKER_FLAGS:[A-Z]*=//p' "$cache")
  RUSTY_LIBS=()
  local lib
  for lib in rusty rusty_async std_port std_port_hashbrown btree_port rc_port binary_heap_port \
             vec_deque_port linked_list_port cell_port string_port arc_port vec_port; do
    RUSTY_LIBS+=("$BUILD/third-party/rusty-cpp/lib$lib.a")
  done
}

# cxx_compile <source> <object> [extra flags...]: compile one importer TU against the
# build's BMIs. Extra flags come after the defaults, so -O0 or -fsanitize=address
# given there wins.
cxx_compile() {
  local src=$1 obj=$2; shift 2
  "$CXX" -stdlib=libc++ -std=gnu++23 -w -DRUSTYCPP_DISABLE_ARC_LOG -DREUSE_FIBER -march=native \
    -I"$REPO" -I"$REPO/tests" -I"$REPO/third-party/rusty-cpp/include" \
    @"$BUILD/goal0-battery-modules.modmap" -O2 -g -fno-omit-frame-pointer "$@" -c "$src" -o "$obj"
}

# cxx_link <output> <objects...> [-- extra flags...]: link against libsrpc.a and the
# rusty-cpp runtime archives.
cxx_link() {
  local out=$1; shift
  local objs=() extra=()
  while [[ $# -gt 0 && $1 != -- ]]; do objs+=("$1"); shift; done
  [[ ${1:-} == -- ]] && shift && extra=("$@")
  # shellcheck disable=SC2086
  "$CXX" $CXX_LINK_FLAGS "${extra[@]}" -lc++abi "${objs[@]}" -o "$out" \
    "$BUILD/libsrpc.a" -lpthread "${RUSTY_LIBS[@]}" -lpthread
}
