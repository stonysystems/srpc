#!/usr/bin/env bash
# C++ serialization dispatch probes: each case under cases/ is one consumer translation
# unit compiled at -O0 against a finished CMake build ($SRPC_BUILD, default <repo>/build),
# linked with libsrpc.a and run. A case prints the bytes it wrote or consumed and the
# concept values it checked; COMPILE-ERROR with clang's first error is a result too.
# The groups below follow the chapter 17 entries (MANIFEST.md lists what each case shows).
# Usage: run.sh [case...]   (default: every group; JOBS=<n> compiles n cases at once, default 4)
set -uo pipefail
source "$(dirname "$0")/../_lib/common.sh"
HERE=$(cd "$(dirname "$0")" && pwd)
kl_cxx_setup
K132="o_early_only o_ctl_rvec o_early_rvec o_early_stdvec o_earlystdvec_rvec o_query_rvec o_ctl_tuple o_early_tuple o_dec_ctl_rvec o_dec_early_rvec late_dec o_adapter_ctl o_adapter_early"
K133="pos1 e_i32_dbl e_dbl_float e_i32_uep_lv e_u8_sep e_i32_sep_rv e_pt_rv expl_exact"
K134="hash2 h_hs_ser h_hs_de h_hm_ser h_hm_de hs_diag hs_nostdport hs_compat hs_compat_enc hm_compat_enc hm_compat_dec fdset"
K139="k_concepts k_D_direct k_vecD_adapter dd dd_direct dd_refmut d_ref d_single k_lmap_dec k_hmap_dec k_lmap_dead k_rvec_lmap_dec k_rvec_lmap_ser k_removed"
K143="ca_ctl_r ca_ctl_rvec ca_concept ca_stdvec ca_dec_stdvec ca_stdmap ca_stdpair ca_rbts ca_rbtm ca_rhs ca_rhs_ser ca_rhm_ser catchall_auto_R catchall_rvec catchall_rvec2 catchall_void_stdvec"
# K134 also notes that the encoders compile at -O2 -g, against a source comment that
# expects clang to crash on them: these cases are built a second time at -O2 -g.
O2="hs_compat_enc hm_compat_enc"
one() { # <case> [O2]: writes $OUT/<case>.res, or $OUT/<case>.O2.res built at -O2 -g
  local c=$1 tag=$1 opt=(-O0 -g0)
  [[ ${2:-} == O2 ]] && tag=$1.O2 && opt=(-O2 -g)
  local o=$OUT/$tag
  if ! cxx_compile "$HERE/cases/$c.cc" "$o.o" -I"$HERE/cases" -ferror-limit=50 "${opt[@]}" > "$o.err" 2>&1; then
    echo "COMPILE-ERROR: $(grep -m1 'error:' "$o.err" | sed -E 's#^.*error: ##' | cut -c1-240)" > "$o.res"; return; fi
  if ! cxx_link "$o" "$o.o" > "$o.lnk" 2>&1; then
    echo "LINK-ERROR: $(grep -m1 'undefined' "$o.lnk" | cut -c1-200)" > "$o.res"; return; fi
  timeout 20 "$o" > "$o.res" 2>&1; echo "exit=$?" >> "$o.res"
  rm -f "$o" "$o.o"
}
export -f one cxx_compile cxx_link
export HERE OUT CXX BUILD REPO CXX_LINK_FLAGS
export RUSTY_LIBS_STR="${RUSTY_LIBS[*]}"
groups=(K132 K133 K134 K139 K143)
if [[ $# -gt 0 ]]; then cases="$*"; else cases="$K132 $K133 $K134 $K139 $K143"; fi
{ for c in $cases; do echo "$c"; done; [[ $# -eq 0 ]] && for c in $O2; do echo "$c O2"; done; } |
  xargs -P "${JOBS:-4}" -L 1 bash -c 'RUSTY_LIBS=($RUSTY_LIBS_STR); one "$@"' _
{
show() { echo "## $1: $(cat "$OUT/$1.res" | tr '\n' '|' | sed 's/|$//')"; }
if [[ $# -gt 0 ]]; then for c in "$@"; do show "$c"; done; exit; fi
for g in "${groups[@]}"; do
  echo "=== $g"
  for c in ${!g}; do show "$c"; done
  if [[ $g == K134 ]]; then
    for c in $O2; do show "$c.O2"; done
    echo "## hs_diag, clang's note on the generated rusty::HashSet<T> lane: $(grep -h -m1 -o "could not match '[^']*DefaultHasher' against '[^']*'" "$OUT/hs_diag.err")"
  fi
done
true
} 2>&1 | kl_scrub | tee "$OUT/run.log"
