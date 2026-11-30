# cpp-serialize-probes

Role: reproduces limitations that are still open.

Each file in `cases/` is one consumer translation unit: it includes `cases/pre.inc` (textual includes, a
byte-dump helper and counters that show whether a user's pair ran) and, for some cases, `cases/types.inc` or
`cases/k_types.inc`, then encodes or decodes a value or checks a concept. `run.sh` compiles each at `-O0`
against the CMake build, links it with `libsrpc.a`, runs it and prints one line per case; a compile error is a
result too, reported as clang's first error.

| Group | Backs | Cases |
|---|---|---|
| K132 | [K132](../../../srpc-book.md#k132), a type used before its pair is declared cannot later go in a canonical container | `o_*` (early call, early query, early `std::vector` or `std::tuple`, then a late `rusty::Vec` or tuple; decode mirrors; the pointer-like `late::H` through `SerializeAdapter`), `late_dec` |
| K133 | [K133](../../../srpc-book.md#k133), an explicit template argument converts the payload first | `pos1` (u8 of 300, i32 of `true`, u8 of an unscoped enum with its own pair), `e_*` (i32 of 3.9, double of 1.5f, i32 of an enum lvalue, u8 of a scoped enum, `Pt`), `expl_exact` |
| K134 | [K134](../../../srpc-book.md#k134), `rusty::HashSet`/`HashMap` in a consumer are not the types SRPC's impls cover | `hash2`, `h_*`, `hs_diag`, `hs_nostdport` (default spelling), `hs_compat*`, `hm_compat_*` (the hasher spelled out), `fdset`; `hs_compat_enc` and `hm_compat_enc` again at `-O2 -g` |
| K139 | [K139](../../../srpc-book.md#k139), the adapter concepts admit classes nothing serializes; the STL key check rejects maps that decode | `k_concepts`, `k_D_direct`, `k_vecD_adapter`, `dd*`, `d_*` (a class derived from `srpc::Deserialize`), `k_lmap_*`, `k_hmap_dec`, `k_rvec_lmap_*`, `k_removed` (control) |
| K142 | [K142](../../../srpc-book.md#k142), the adapter header keeps its own hand-written list of the canonical generic impls (measured for one listed shape) | `catchall_rvec2` (a catch-all pair with a deduced `auto` return type, the shape the entry describes), `ca_ctl_rvec` (a catch-all pair that returns `void`); both are also in the K143 group, where `run.sh` runs and logs them |
| K143 | [K143](../../../srpc-book.md#k143), an unconstrained `serialize` template in the element's namespace takes over STL containers | `ca_*` (the element, `rusty::Vec`, `rusty::BTreeSet`/`BTreeMap`, tuple; `std::vector`, `std::map`, `std::pair`; a consumer's `rusty::HashSet`/`HashMap`), `catchall_*` |

Result on this tree: every group shows what its entry says. K132: an early direct call writes `0500`, then a
`rusty::Vec<late::Q>` fails with `no matching function for call to 'serialize'` (also after an early
`std::vector`, an early `has_Serialize` query, and for a later tuple; the decode mirror fails the same way); a
late-only `rusty::Vec` writes `010500`; `SerializeAdapter<late::H>` after the pair writes `0100000002000000`.
K133: `2c`, `01000000`, `03000000`, `000000000000f83f`, one byte `02` for the unscoped enum and four bytes for
its lvalue with the pair not called, a compile error for the scoped one, and `03000000` and the pair's
`0100000002000000` for an exact argument. K134: both concepts are 0 for the default spellings and clang notes
"could not match 'std_port::hash::compat::DefaultHasher' against 'std_port::hash::random::RandomState'"; with
the hasher spelled out a three-element set decodes from 13 bytes, `{5}` encodes `0105000000`, `"xy"`
`01027879`, `1: "ab"` `0101000000026162`, at `-O0` and at `-O2 -g`; `srpc::FdSet` is not
`rusty::HashSet<int32_t>`. K139: `has_Serialize` 0 and `serialize_adapter_supported` 1 for `D` and
`std::vector<D>`, whose calls do not compile; for a `srpc::Deserialize`-derived class the adapter concept is 1
for the class and a `std::pair`, 0 for `std::vector` and `std::map`; both maps decode 9 bytes and keep the
entry while their concepts are 0, and a `rusty::Vec` of the ordered map does not decode. K143: `std::vector`,
`std::map` and `std::pair` of the element fail with `no member named 'save_to'` (decode: `load_from`) while
the concepts say 1; the element writes `0700`, `rusty::Vec`/`BTreeSet` `010700`, `BTreeMap` `01010000000700`,
tuple `070000000000`; a consumer's `rusty::HashSet<R>` (concept 1) and `rusty::HashMap<int32_t, R>` fail with
`no member named 'save_to'`. K142: with `rusty::Vec` on the header's list, a `rusty::Vec<R>` whose element's
namespace has a catch-all pair encodes as `010700` with the pair called once for the element: with the deduced
return type (`catchall_rvec2`) and with a `void` one (`ca_ctl_rvec`). What an unlisted shape would do is not
measured; the entry reads it from the header.
