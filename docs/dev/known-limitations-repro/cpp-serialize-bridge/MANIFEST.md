# cpp-serialize-bridge

Role: fixed-behaviour check for 12b2270 ("serializable: keep convertible C++ types off canonical impls in
the bridges"). Chapter 17 carries no entry for this defect.

The regression it documents came with the rusty-cpp bump in a46d8c6: an unscoped enumeration, with or
without a fixed underlying type, or a class with a non-explicit `operator int`, that carries the user's own
1-byte `serialize`/`deserialize` pair was encoded by a canonical lane (4 or 8 bytes) and decoded by the
user's pair (1 byte), in all three call shapes and through IDL-generated struct fields, so the stream
desynchronized; `bool`, `char`, `float`, `const char*` and string literals, which did not compile before,
encoded silently. 12b2270 fixed it in `misc/serializable_adapters.hpp`, and
`tests/serialization_parity_test.cc` now pins it.

Files: `cases/*.cc` (36 one-value encoders: user-pair types, types with no pair, and controls, each as an
rvalue, a non-const lvalue and a const lvalue) with `src/case_head.inc`; `classify.py` (lists which serialize
path each `-O0` object instantiated, from `llvm-nm -C`); `src/user_rt.cc` (round trips of the user-pair
types); `idl/enumrec.rpc`, its generated `idl/enumrec.h`, `idl/idl_rt.cc` and `idl/idl_reply.cc` (an IDL struct
field of such a type, in the request and the reply shape); `src/pos_rt.cc`, `src/str_raw.cc` (positive
controls); `run.sh`; `current.log`.

Result on this tree: fixed. Every user-pair case runs the user's overload and writes 1 byte; `bool`, `char`,
`float`, a bare unscoped enum, the C-string cases and the literal fail to compile again, as before the
regression (the `long long` and `intptr_t` controls fail to compile in every version); every
`user_rt` row is `IN-SYNC` with the user's pair called; the IDL struct round-trips in 5 bytes in both shapes;
the canonical types round-trip byte for byte. Before the fix, the same program showed 4- or 8-byte encodes
with `user_serialize_called=0`, `DESYNC` rows and an 8-byte IDL struct decoded as `CORRUPTED`.
