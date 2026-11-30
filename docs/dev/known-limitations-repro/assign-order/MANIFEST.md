# assign-order

Role: reproduces a limitation that is still open.

Backs: [K161](../../../srpc-book.md#k161), assignment in the vendored ports, the hand-written runtime types
and generated enums still destroys the left side before it reads the right side.

Every scenario assigns a value that lives inside what the left side owns. The C++ programs are built at
`-O2 -g -fsanitize=address` against the module files, `libsrpc.a` and rusty-cpp archives of an
AddressSanitizer build of this tree, and each scenario runs in a process of its own. `run.sh` cuts each
AddressSanitizer report down with `asan_reduce.py` (the full report stays in `<out>/<scenario>.err`) and
ends each scenario with a one-line verdict. An expected report counts only when it is a heap-use-after-free
(UAF below) and the named operator is in both the access stack and the "freed by" stack. A control counts
only when it exits 0, prints the expected line and writes nothing to stderr. `run.sh` exits 1 when any
verdict is not as expected.

Prerequisites: an AddressSanitizer build of this tree, given as `SRPC_BUILD=<repo>/build-san-address`, which
`scripts/run_sanitizer_battery.sh address` makes. The default `<repo>/build` is a Release build: `run.sh`
exits 2 for a build whose `SRPC_SANITIZER` is not `address`. The transpiled group also needs `rustc`, `cargo`
(given a file inside the checkout, the transpiler runs `cargo metadata` on the checkout's `Cargo.toml`) and
the built transpiler, `third-party/rusty-cpp/target/release/rusty-cpp-transpiler` (CMake target
`build_rusty_cpp_transpiler`; `RUSTY_CPP_TRANSPILER` names another binary), or `run.sh` exits 2. That
`cargo metadata` resolves the checkout's dependencies, so Cargo's cache must hold them (`cargo fetch --locked`
at the root, which the CMake build already needs) or the network must be reachable; otherwise the transpile
fails, the three transpiled verdicts FAIL and `run.sh` exits 1. `python3` runs the reducer and the census. The verdicts read symbolized stacks: `run.sh` points ASan at the
`llvm-symbolizer` beside the build's compiler when there is one, and ASan otherwise looks on `PATH`.
Usage: `SRPC_BUILD=<repo>/build-san-address run.sh [scenario...]` (default: every scenario). A full run took
about 40 s here.

Hand-written C++ (`handwritten.cc`), on `rusty::Vec` (`vec_port`), the runtime's `rusty::Box`, `rusty::Arc`,
`rusty::Option` and `rusty::VecDeque`, and libc++'s `std::vector`:

| Scenario | Assignment | Expected | Result on this tree |
|---|---|---|---|
| `vec-self-move` | `v = std::move(v[0].children)` | UAF in `Vec::operator=(Vec&&)` | as expected |
| `vec-temp-first` | the same, right side moved into a temporary | clean, `size=2 first=7` | as expected |
| `stdvec-self-move` | the same on a libc++ `std::vector` | UAF in `vector::operator=` | as expected |
| `box-self-move` | `b = std::move(*b->next)` | UAF in `Box::operator=(Box&&)` | as expected |
| `box-temp-first` | the same, right side moved into a temporary | clean, `value=2` | as expected |
| `arc-self-copy` | `a = *a->next`, `a` the only owner | UAF in `Arc::operator=(const Arc&)` | as expected |
| `arc-temp-first` | the same, right side copied into a temporary | clean, `value=2` | as expected |
| `option-self-move` | the head takes its own `next` | UAF in `Option::operator=` | as expected |
| `vecdeque-self-move` | `q = std::move(q[0].kids)` | UAF in `VecDeque::operator=` | as expected |

Transpiled Rust: `shapes.rs` holds the three functions below. `run.sh` gives it to the pinned transpiler as
module `k161_shapes`, which `driver.cc` calls, and builds it through `oracle.rs` with
`rustc --edition 2021 -O` (the oracle); both build the same inputs.

```rust
for x in v { v = x.kids; return v.len(); }        // for-vec,     v: Vec<Node>
for (_, x) in m { m = x.inner; return m.len(); }  // for-hashmap, m: HashMap<i32, H>
if let Tree::Node(b) = t { t = *b; }              // iflet-box,   t: Tree, then match t
```

| Scenario | rustc | C++, expected | Result on this tree |
|---|---|---|---|
| `for-vec` | prints 2 | UAF in `Vec::operator=(Vec&&)` | as expected |
| `for-hashmap` | prints 2 | UAF in `RawTable::operator=(const RawTable&)` | as expected |
| `iflet-box` | prints 7 | UAF in `std::variant::operator=(variant&&)` | as expected |

Census (`census.py`): every user-written assignment operator in a `.cppm` is classified as destroy-first
(runs `this->~T()` and reads `other` after it), take-first (takes the right side into `_rusty_rhs` first) or
neither. It sees only operators written out with a body; implicit or defaulted ones, and `std::variant`'s
assignment behind a generated enum (which `iflet-box` shows failing), are outside its count, so the 0 for the
generated modules does not cover them.

| Scenario | Destroy-first operators in | Expected | Result on this tree |
|---|---|---|---|
| `census` (ports) | `vec_port`, `btree_port`, `std_port`, `rc_port` | 14, 7, 5, 0 | as expected |
| `census` (generated) | the build's `goal0-crate-cpp` | 0 | as expected |

Files: `handwritten.cc`, `shapes.rs`, `oracle.rs`, `driver.cc`, `census.py`, `asan_reduce.py`, `run.sh`,
`current.log`.

Result on this tree: 16 of 16 verdicts as expected, the same log in three runs. Each operator frees the left
side's storage and then reads the right side from it: `Vec` frees in `~Vec` from `vec_port.vec.cppm:4118` and
reads at `:4119`, `Box` at `box.hpp:354` and `:355`, `Arc` at `arc.hpp:313` and `:314`, `Option` at
`option.hpp:206` and `:208`, `VecDeque` at `vecdeque.hpp:162` and `:165`; libc++'s `std::vector` fails the
same way in `__move_assign`. The temporary-first controls print `size=2 first=7`, `value=2` and `value=2`
with no report. The generated C++ is `for (auto&& x : rusty::for_in(v)) { v = std::move(x.kids);`, the same
loop over `m` with `m = std::move(x.inner)`, and `t = std::move(...)` from the `Box` inside `t`. The rustc
builds print 2, 2 and 7. In C++ the `Vec` loop fails as the hand-written `Vec` does. In the `HashMap` loop
`m = std::move(x.inner)` runs a copy assignment at all three levels (`std_port`'s and hashbrown's `HashMap`,
then `RawTable`); `RawTable`'s (`hashbrown.cppm:6101`) runs `~RawTable`, which frees the table (`:6565`),
and then clones the right side out of it. In the `if let` the implicit `Tree::operator=(Tree&&)` of the
generated enum (a `struct Tree : std::variant<...>`) runs `std::variant`'s move assignment, which destroys
the `Tree_Node` alternative and its `Box` and then builds the new `Tree_Leaf` from the freed `Box`'s content
(`READ of size 4`). Census: `vec_port` 14 destroy-first
operators, 12 of them in modules the build compiles (the two in `vec_port.vec.drain` are not), among them
`Vec`'s copy and move assignment; `btree_port` 7, among them `BTreeMap`'s move assignment; `std_port` 5, all
in `hashbrown`, among them `RawTable`'s copy and move assignment; `rc_port` 0 (7 take-first). The build's
`goal0-crate-cpp` (37 SRPC modules, the `srpc` umbrella and the six Lion modules) has 0 destroy-first and 21
take-first operators.

The transpiler writes two `// UNSUPPORTED: unsupported by-value circular type dependency` notes into the
generated module, for the recursive `Node` and `H` (none for `Tree`). SRPC's gate rejects generated output
that carries such notes; this module is not under the gate, and it compiles and runs as shown.

Not covered:

- The same loop over a `BTreeMap` does not compile. Clang reports "overload resolution selected deleted
  operator '='", with notes that the copy assignment is explicitly deleted (`btree_port.btree.map.cppm:4905`)
  and that the move assignment (`:4906`) is not viable because its argument "would lose const qualifier".
  This was seen once in a scratch run on this tree, not by `run.sh`, so `BTreeMap`'s destroy-first move
  assignment is counted by the census but no scenario reaches it.
- Of the census's destroy-first operators, only `Vec`'s move assignment and `RawTable`'s copy assignment are
  run. `Mutex`, `String`, `HashSet`, `BTreeSet`, `Rc` and the other runtime types were not probed. `Option`
  and `VecDeque` have no temporary-first control, and K161's comparison with `std::shared_ptr` is not
  measured here.
- K161's statement that SRPC has no such site came from a textual search of the canonical sources and the
  generated output, Lion's included. Its scripts are not committed, and this program does not repeat it.
- The census reads only the tree at hand: the counts K161 gives for `9fb12c15` (15 and 6) are not measured.
- Read from source or measured outside `run.sh`, not shown here: that SRPC's generated modules import all
  three ports and use `rusty::Box`, `Arc`, `Option` and `VecDeque`; the `Rc`-chain use-after-free that K131's fix needed (`rc_port` is take-first at this pin and
  no scenario uses `Rc`); `Arc`'s move and `Option`'s copy assignment in the cited ranges of `arc.hpp` and
  `option.hpp` (only `Arc`'s copy and `Option`'s move are run); the `for_in` lines in `slice.hpp` (the log
  shows only that the generated loops call `rusty::for_in`); `HashSet`; the separate SRPC and Lion counts
  (the census gives one 0 for `goal0-crate-cpp` as a whole); and the port history and `REGENERATE.md`
  statements.

Left out of the one-off material: build products; seven more transpiled shapes (moves out of a `Box`,
`mem::take`, a struct assigned from a `Box` it owns) whose one-off logs show clean runs and which back
nothing in K161; a second header-only `Box`/`Arc` probe whose scenarios `handwritten.cc` repeats; the
generated-output searches and their results.
