# scrutinee-temporaries

Role: reproduces a limitation that is still open.

Backs: [K162](../../../srpc-book.md#k162), in generated C++ a borrow or lock taken in an `if let`, `match`
or `while let` head is released before the arm runs. S1-S12 and S13 back the measured sentences of the
entry; the survey backs its statement that SRPC's only guard-producing heads are the two `for` loops in
`WaitAll`.

Files:
- `scrutinee.rs`: S1-S12, one Rust file built twice. Each scenario reports through
  `probe_note(scenario, event)`: the arm tries to borrow the cell again (`try_borrow_mut()`, or
  `try_borrow()` in S5 and S11), and the result is `held` (the borrow from the head is still alive) or
  `released`; `v=<n>` is a value read, `arm` and `drop` are the order of the arm and of the `Drop`
  temporary's destructor.
- `rust_main.rs`: the Rust driver (`#[path]`-includes `scrutinee.rs`, prints each note).
- `cpp_main.cc`: the C++ driver (imports the generated module `scrutinee_probe`, prints each note).
- `rangefor.cc`: S13, hand-written C++ with the range-for spellings the emitter uses for
  `reactor/reactor.rs:771` and `:779`, and a control that hoists the same initializer into a statement.
- `scan_heads.py`: the textual survey of the `if let`, `while let`, `match`, `let`-`else` and `for` heads,
  `scan_control.rs`: its positive control (text only, never compiled).
- `run.sh`, `current.log`.

How `run.sh` builds the scenarios:
- Rust: `rustc --edition 2021 -O rust_main.rs`, with the `rustc` on `PATH` (the checkout has no
  `rust-toolchain` file; 1.97.1 was used). The Rust side is not a Cargo crate and has no `srpc`
  dependency. Edition 2021 is the edition of `srpc` and of Lion's crates, and the scoping K162 describes.
- C++: `rusty-cpp-transpiler scrutinee.rs -m scrutinee_probe` on a copy in `$OUT`, then the build's
  `clang++` with `-std=c++23 -stdlib=libc++ -march=native -DRUSTY_PORTABLE_INTRINSICS=1 -O1 -g` and
  `-I third-party/rusty-cpp/include`: `--precompile` the module, compile the `.pcm`, compile `cpp_main.cc`
  with `-fmodule-file=`, link with the cache's `CMAKE_EXE_LINKER_FLAGS`. These are the flags of the one-off
  probes the entry was measured with (C++23 and `RUSTY_PORTABLE_INTRINSICS` are those of the transpiler's
  own crate builds). The C++ build needs only rusty-cpp's headers: no SRPC module, no library archive.
  The transpile step can need Cargo, though: given a file with a `Cargo.toml` above it, the transpiler
  first runs `cargo metadata --all-features` on the nearest one (read from its source,
  `nearest_cargo_manifest`). The program directory is always under the checkout's `Cargo.toml`, so
  `run.sh` transpiles the copy in `$OUT`; the default `$OUT`, under `<repo>/target/`, is still under it,
  and the build section of the log says which case the run was.
- `_lib/common.sh`'s `kl_cxx_setup` is not used: it requires `libsrpc.a` and the battery module map,
  `cxx_compile` compiles with SRPC's module map and flags, and `cxx_link` links `libsrpc.a`. `run.sh` reads
  `CMAKE_CXX_COMPILER` (or `CXX`) and `CMAKE_EXE_LINKER_FLAGS` from `$BUILD/CMakeCache.txt` with the same
  `sed` expressions.
- The `.pcm` (about 40 MB) and the objects are deleted after linking; the generated `.cppm`, the three
  binaries and the logs stay in `$OUT`.

Needs (`run.sh` exits 2 when one is missing, except Cargo's cache):
- `rustc`, `python3` and `timeout` on `PATH`;
- the built transpiler at `third-party/rusty-cpp/target/release/rusty-cpp-transpiler` (CMake target
  `build_rusty_cpp_transpiler`) and `third-party/rusty-cpp` initialized;
- a configured CMake build (`$SRPC_BUILD`, default `<repo>/build`) for its compiler. `current.log` comes
  from a finished build: its section "the same heads in this build's generated modules" reads the build's
  `goal0-crate-cpp/`. A configured-only build gives the same verdicts and prints that section as skipped;
- with the default output directory: `cargo` on `PATH` and the root's dependencies in Cargo's cache
  (`cargo fetch --locked` at the checkout's root, as the CMake build already requires), because the
  transpiler runs `cargo metadata` on the root `Cargo.toml`. With an empty cache and offline Cargo the
  transpile fails and S1-S12 FAIL. Set `KL_OUT` to a directory outside any Cargo project to avoid that;
  `current.log` was made that way.

| S | Head (the arm or the else block borrows the cell again) | Rust | C++ |
|---|---|---|---|
| 1 | `if let Some(f) = r.borrow_mut().as_mut()` | held | released |
| 2 | the same head, `else` branch (the cell holds `None`) | held | released |
| 3 | `match r.borrow().as_ref()`, arm `Some(v)` | v=3 held | v=3 released |
| 4 | `while let Some(x) = q.borrow_mut().take()` | v=2 held | v=2 released |
| 5 | control, the pattern binds the guard: `if let Ok(mut g) = r.try_borrow_mut()` | held | held |
| 6 | `let Some(v) = other.borrow().as_ref().copied() else` | released | released |
| 7 | `for e in self.events_.borrow().iter()` in a method | v=3 held | v=3 held |
| 8 | the `for` of S7 in a trait impl, called, then called through `dyn` | v=4 held v=4 held | the same |
| 9 | Drop ledger: `if let Some(v) = mk(9).get()`, `mk` returns a `Drop` type | arm drop | drop arm |
| 10 | Drop ledger: `match mk(10).get()` | arm drop | drop arm |
| 11 | `if let Some(f) = r.borrow_mut().get_mut(&k)`, arm `*f \|= 1` | held v=1 | released v=1 |
| 12 | `if let Some((_, b, _)) = c.borrow().as_ref()` | v=6 held | v=6 released |
| 13 | hand-written range-for: member form, UFCS form, hoisted statement | - | held held released |

S11 is the head of `lion-reactor/src/readiness.rs:51`, `:59`, `:79` and `:87` inside `LocalKey::with`; its
`v=1` is read after the `if let` and shows that the write landed in both languages. S12 is the head of
`lion-executor/src/tls.rs:216`. S7 and S8 are the shape of `reactor/reactor.rs:771` and `:779`. A verdict
line follows each scenario: PASS when both lines are exactly what the table says, so a difference where
K162 reports one, and the same line where it reports none; anything else, or a build or run failure, is a
FAIL and makes `run.sh` exit 1.

The survey runs `scan_heads.py` over every `.rs` file in `base/`, `misc/`, `reactor/` and `rpc/`. A head is
guard-producing when its text calls `.lock(`, `.try_lock(`, `.borrow(`, `.borrow_mut(`, `.try_borrow(`,
`.try_borrow_mut(`, `.read(`, `.write(`, `.get_reply(` (`rpc/client.rs`'s accessor that returns a
`MutexGuard`) or a bare `lock(`. Comments, strings and `#[cfg(test)]` and `#[test]` items are masked or
marked first. Its verdict is PASS when every guard-producing head outside test code is a `for`, and only
when `find` exited 0, listed at least one file and the scanner exited 0 and counted at least one head, so
a missing or empty tree is a FAIL, not a vacuous PASS. The control `scan_control.rs` seeds eight heads (a
multi-line `if let`, an `else if let`, a `match` inside a closure, a `let`-`else`, a `while let`, a `for`,
an `RwLock` read and Lion's free `lock()`), a string, a comment, a guard-free head and one head in a test
module.

Result on this tree: as in K162, every verdict PASS and exit status 0. In Rust the borrow from the head
of an `if let` (S1, S11, S12), its `else` (S2), a `match` (S3) and a `while let` (S4) is still held in the
arm; in the generated C++ it is released. Binding the guard in the pattern (S5) and a `for` loop (S7, S8)
hold it in both languages; `let`-`else` (S6) releases it in both. A `Drop` temporary in an `if let` or
`match` head is dropped after the arm in Rust and before it in C++ (S9, S10). In hand-written C++
(`__cplusplus` 202302), the range-for keeps its borrow in the member and the UFCS spelling and drops it
when the initializer is hoisted into a statement (S13). The emitted heads have the shapes of the build's
generated ones: `r.borrow_mut()->get_mut(...)` at `lion_reactor.cppm:4698`, `:4707`, `:4728` and `:4737`, the
`c.borrow()` head at `lion_executor.cppm:4993` and the two `for` spellings at `srpc.reactor.cppm:7891`,
`:7900`, `:9347` and `:9357`. Only the argument differs: S11's `get_mut(&k)` is emitted as `get_mut(k)`
(the probe's `Table::get_mut`), Lion's as `get_mut(&resource_id._0)` (a `HashMap`). The survey counts 212
heads outside test code (126 `if let`, 41 `match`, 45 `for`, no `while let` or `let`-`else`) in 37 files, 2
of them guard-producing, both `for` loops, at `reactor/reactor.rs:771` and `:779`; the control reports its
eight heads, nothing else and one test head.
Checked once while packaging, not by `run.sh`: with S1's guard bound to a named local first (`let mut g =
r.borrow_mut(); if let Some(f) = g.as_mut()`), the C++ line became `held`, S1 failed and `run.sh` exited 1.
Also checked once, in a scratch copy of the layout (this program, `_lib/`, a link to `third-party/`, this
build): without `base/` `misc/` `reactor/` `rpc/` the survey FAILed (find exit 1, 0 files, 0 heads); without
`rpc/` alone it FAILed on find's exit status (15 files, 75 heads); without `python3` or `timeout` on `PATH`
`run.sh` exited 2. With the root's `Cargo.toml`, `Cargo.lock`, `build.rs`, `src/lib.rs` and the canonical
directories copied in and `KL_OUT` unset, the warm cache (offline) gave this log except the transpiler-input
line, and a byte-identical module (its `transpile.log` shows Cargo's target listing, this run's does not);
without `cargo` on `PATH` `run.sh` exited 2; an empty `CARGO_HOME` with `CARGO_NET_OFFLINE=true` failed
the transpile ("you are in the offline mode"), FAILed S1-S12 and exited 1. With `SRPC_BUILD` naming a
directory that holds only this build's `CMakeCache.txt`, the comparison section printed "skipped" and every
verdict PASSed.

Not covered:
- A `Mutex` or `RwLock` guard. Calling `try_lock` on a `std::mutex` the calling thread already holds is
  undefined behaviour in C++, so the probe cannot ask a lock what it asks a `RefCell`. The entry's sentence
  about `m.lock().unwrap()` follows from the same lowering and is not measured.
- Lion itself. The Lion heads are reproduced by shape: `Table::get_mut` stands in for the `HashMap` of
  `readiness.rs`, because a single-file transpile cannot import the transpiler's container ports (the first
  one-off, with a `HashMap` and a `Vec`, failed with "module 'vec_port.vec' not found"). Lion is not built
  or run here, and its sources are not surveyed; the log shows the generated Lion heads from the build for
  comparison.
- The owning-temporary variant (`if let Some(x) = make().as_ref()`, a dangling reference in C++).
  The entry's eight single-line chained heads in SRPC were read from source; the survey does not
  list them.
- Drop temporaries that are not guards in SRPC's heads (the shape of S9 and S10): the survey matches only
  the guard calls listed above.
- The UFCS spelling `rusty::borrow(self_.events_)` of `srpc.reactor.cppm:9347` and `:9357` is covered only
  by the hand-written `rangefor.cc`; the single-file transpile emits the member form for S8's trait impl.
- Other compilers, modes and transpilers: only Clang 22.1.8 in C++23 mode (rusty-cpp's headers use the
  C++23 `std::byteswap`) and only the transpiler at `94baa1d9`. Edition 2024, which ends an `if let`
  scrutinee's temporaries before `else`, is not built. No sanitizer build: the one-off probes were also
  built with AddressSanitizer and UndefinedBehaviorSanitizer, and each printed what its plain build did.
