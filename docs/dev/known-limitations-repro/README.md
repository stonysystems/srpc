# Programs behind chapter 17's measured entries

Chapter 17 of the Rust book, [Known limitations and improvement opportunities](../../srpc-book.md#17-known-limitations-and-improvement-opportunities),
marks an entry **Measured** when the behaviour was reproduced with a real program. This directory keeps
those programs, so the evidence does not live only in a scratch directory. Each subdirectory holds one
program: its sources, a `MANIFEST.md` (the entries it backs, what each scenario does, and the result on this
tree), a `run.sh`, and `current.log`, the trimmed log of a run against the tree it was committed with.

**K numbers are stable identifiers.** A number is never reused: when an entry is resolved it keeps its
number, and a program here that backed it becomes a fixed-behaviour check or is removed.

**Nothing here is built or run by any gate.** The directory is documentation evidence. It is outside the
canonical directories (`base/`, `misc/`, `reactor/`, `rpc/`), `src/` and `tests/`, so the source gate,
the test inventory, the native-kernel and Rust-source audits and CMake do not see it. Each Rust program is
its own Cargo workspace (an empty `[workspace]` table in its `Cargo.toml`), so the root's `cargo metadata`,
`cargo test --workspace` and `scripts/check_rust_independence.py` do not include it. `assign-order` and
`scrutinee-temporaries` have no `Cargo.toml`: their `run.sh` builds their Rust files with `rustc` alone and
gives them to the pinned transpiler. The C++ programs are compiled only by their own `run.sh`. A change that
breaks one of these programs breaks no build.

## Running a program

```sh
docs/dev/known-limitations-repro/<program>/run.sh
```

- Rust programs depend on this checkout's `srpc` by relative path (`path = "../../../.."`) and keep their
  `Cargo.lock`, so `run.sh` builds with `--locked --offline`. On a cold machine, run `cargo fetch --locked`
  once in the program's directory.
- C++ programs need a finished CMake build of the same tree (`cmake -S . -B build -G Ninja
  -DCMAKE_BUILD_TYPE=Release && cmake --build build`). They compile against its BMIs and module map and link
  `libsrpc.a`, with the compiler and link flags read from `build/CMakeCache.txt` (`-march=native` makes BMIs an
  ABI requirement, so the compiler must be the build's). Set `SRPC_BUILD` for another build directory. They
  also include rusty-cpp's headers from this checkout, so `third-party/rusty-cpp` must be initialized here
  (`git submodule update --init --recursive`), as the CMake build already requires; an export made with
  `git archive` has no submodule contents.
- Two programs compile transpiled Rust and differ from the others. `assign-order` needs the AddressSanitizer
  build that `scripts/run_sanitizer_battery.sh address` makes, named as `SRPC_BUILD=<repo>/build-san-address`:
  with the default Release build it exits 2. `scrutinee-temporaries` takes only the compiler and link flags
  from the build and links no `libsrpc.a`. Both need `rustc` and the built transpiler (CMake target
  `build_rusty_cpp_transpiler`), and the transpiler runs `cargo metadata` on the nearest `Cargo.toml` above
  its input, which is the checkout's root for the default output directory. So Cargo's cache must hold the
  root's dependencies (`cargo fetch --locked` at the root), or, for `scrutinee-temporaries`, `KL_OUT` must
  name a directory outside any Cargo project. Their Rust files do not depend on the `srpc` crate.
- `_lib/common.sh` holds the shared setup. Rust build products go to `CARGO_TARGET_DIR` (default
  `target/known-limitations-repro`). Logs go to `$KL_OUT/<program>/run.log` (default
  `target/known-limitations-repro-out`), and a C++ program puts its objects and binaries next to its log.
  Both defaults are under the git-ignored `target/`. Logs have the program's output directory replaced by
  `<out>`, `CARGO_TARGET_DIR` by `<target>`, a build directory outside the checkout by `<build>`, the
  checkout by `<repo>` and the home directory by `~`.
- To free the space afterwards, run `cargo clean --target-dir target/known-limitations-repro` from the
  checkout's root (or name the `CARGO_TARGET_DIR` you set). It removes the Rust build products and leaves the
  logs, which are kept outside that directory for this reason. The C++ programs' objects and binaries stay in
  `target/known-limitations-repro-out/<program>/` until that directory is deleted, which deletes the
  program's log with them.
- Each `MANIFEST.md` lists what else a program needs (for example `ss`, `qemu-system-aarch64`, or a hard
  `RLIMIT_NOFILE` above 2100) and which scenarios back which entries. Numbers from one run on one host are
  illustrations of a mechanism: timings, race counts and stale-memory values differ from run to run.

## Programs

The role is one of: **open** (the entry is in chapter 17 and the program still shows it on this tree), or
**fixed-behaviour check** (the defect was fixed; the program now shows the fixed behaviour and is kept as a
record of the defect and the fix). The results were measured on 2ed6a1e; the commits between it and the one
that added this directory changed only documentation. `assign-order` and `scrutinee-temporaries` were added
later and measured on fad6fde, at transpiler pin `94baa1d9`.

| Program | Role | Chapter 17 entries | Result on this tree |
|---|---|---|---|
| [accept-emfile](accept-emfile/MANIFEST.md) | open | K2 One hard accept error stops a TCP server from ever accepting again | reproduces: after one `EMFILE` the listener is gone and every later connect gets 111 |
| [aarch64](aarch64/MANIFEST.md) | open | K79 The aarch64 fiber switch does not preserve floating-point registers d8-d15; K28 Address parameters are typed `*const i8`, which is not `c_char` on aarch64 | reproduces: d8 values swap between contexts under qemu, FPCR/MXCSR/x87 leak; E0308 on aarch64; 49 uncast test sites |
| [assign-order](assign-order/MANIFEST.md) | open | K161 Assignment in the vendored ports, the hand-written runtime types and generated enums still destroys the left side before it reads the right side | reproduces: heap-use-after-free under AddressSanitizer in the assignment of `rusty::Vec`, `Box`, `Arc`, `Option` and `VecDeque`, in transpiled `for` loops over a `Vec` and a `HashMap`, and in a generated enum's `std::variant`; destroy-first operators in the ports 14, 7 and 5, in the generated modules 0 |
| [circuit-breaker](circuit-breaker/MANIFEST.md) | open | K55 A half-open circuit breaker locks up when its probe ends without a success or a transport error | reproduces: 19 of 19 tests pass, each asserting the lock-up or its control |
| [client-misc](client-misc/MANIFEST.md) | open | K41 An outstanding async callback can take another request's reply; K45 on_connected runs before Client::connect publishes the new connection; K48 A second `Client::connect` leaves the old connection open and its reconnect loop running; K69 Descriptor sinks and sources abort the process on an I/O error | reproduces all four |
| [client-pool](client-pool/MANIFEST.md) | open | K37 The connection pool closes busy connections because in-flight requests count as failures; K38 ClientPool::get_client holds the pool lock while it reconnects and dials; K43 is_idle underflows on an older timestamp and treats wall-clock time as idle; K57 LEAST_LATENCY sends all pool traffic to one client, and the only latency recorder double-counts | reproduces all four (K38: 34.4 s and 30.3 s blocked) |
| [connect-wait](connect-wait/MANIFEST.md) | fixed-behaviour check (a67fc58) and open | fd >= 1024 connect corruption (fixed, no entry); K12 A signal during the connect wait fails the connect | fixed: correct results from sockets up to 2000 in both lanes, no ASan report; K12 reproduces: `Internal` at 200 ms |
| [cpp-anymessage-static](cpp-anymessage-static/MANIFEST.md) | open | K126 An `AnyMessage` name registered from a static initializer is gone when `main` starts | reproduces: name empty in `main`, `pack` aborts with 134; survives with the module object linked first |
| [cpp-generated-handlers](cpp-generated-handlers/MANIFEST.md) | open | K125 Generated `async` and `defer` handlers get a reference to a request that dies with the wrapper; K127 Generated client proxies ignore reply decode failures; K129 A generated typed future's `resolve()` works only once; K71 Reply decoding hides UTF-8 errors from the client; K95 (C++ half); K1 (its weak-handle remark) | reproduces all of them |
| [cpp-serialize-bridge](cpp-serialize-bridge/MANIFEST.md) | fixed-behaviour check (12b2270) | none: the convertible-type bridge regression from a46d8c6 | fixed: user pairs run on every call shape, rejected types fail to compile, IDL fields round-trip |
| [cpp-serialize-probes](cpp-serialize-probes/MANIFEST.md) | open | K132 A type used before its pair is declared cannot be put in a canonical container later in that translation unit; K133 An explicit template argument converts the payload before an encoding is chosen; K134 `rusty::HashSet` and `rusty::HashMap` in a C++ consumer are not the types SRPC's impls cover; K139 The adapter concepts admit classes that nothing serializes, and the STL key check rejects maps that decode; K142 The adapter header keeps its own hand-written list of the canonical generic impls; K143 An unconstrained `serialize` template in an element type's namespace takes over STL containers of that type | reproduces all six, byte for byte (K142: its one measured shape, a listed `rusty::Vec` that encodes as `010700`) |
| [decode-loop](decode-loop/MANIFEST.md) | open | K67 One bad string makes a set, map or vector decoder spin to the advertised count; K68 Untrusted length prefixes size allocations before any byte arrives | reproduces both (2^30 count: 5.4 s BTreeSet, 32.0 s HashSet, poll thread held 5.5 s) |
| [fiber-driver](fiber-driver/MANIFEST.md) | open | K81 Fibers started on the disk reactor or on a `Reactor::new()` never wake from events, timers or sleeps; K82 Dropping a `FiberPromise` without setting it leaves the waiting fiber parked forever; K85 `run_loop(true, …)` returns as soon as anything it runs creates a fiber on its reactor; K93 `n_active_fibers_` drifts negative; K95 A OneTimeJob submitted again after it has run never runs again, and its poll thread then wakes over 900 times a second | reproduces all five; unchanged by a67fc58's bounded driver turn |
| [malformed-frame](malformed-frame/MANIFEST.md) | open | K21 A truncated request or reply aborts the whole process | reproduces: SIGABRT on both dispatch paths and in the client |
| [retry](retry/MANIFEST.md) | open | K40 request_with_options retries only attempts that time out; K42 A timed-out future is not final: a late reply, a close or the retry coordinator rewrites it; K44 The retry coordinator miscounts in-flight requests and timeouts; K46 RequestOptions::no_timeout() still times out after one second; K47 A timed-out request stays pending, and native Rust cannot release it; K56 Timed-out requests in the offline queue are still sent after reconnect, one copy per retry; K61 Concurrent submissions while disconnected can expire a request the moment it is queued | reproduces all seven (K61: 85 and 24 of 4000, a race) |
| [scrutinee-temporaries](scrutinee-temporaries/MANIFEST.md) | open | K162 In generated C++, a borrow or lock taken in an `if let`, `match` or `while let` head is released before the arm runs | reproduces: a `RefCell` borrow from an `if let`, `else`, `match` or `while let` head is held in the arm in Rust and released in C++, and a `Drop` temporary is dropped before the arm; `for` and `let`-`else` agree; of 212 heads in the canonical sources, the 2 with a guard call are `for` loops |
| [server-lifecycle](server-lifecycle/MANIFEST.md) | open | K1 A server keeps every closed connection, and its buffers, until the Server is dropped; K22 Shutdown never stops dispatch on connections that are already accepted; K26 Repeated or out-of-order lifecycle calls silently skip or repeat shutdown steps; K27 A second `Server::start` orphans the first listener or breaks the server | reproduces all four (K1: 131,545 B per closed connection) |

Each program's `MANIFEST.md` also names the scenarios that back no chapter 17 entry; they are kept because
they share the program and its controls.

## Measured entries with no committed program

| Entry | Why there is no program here |
|---|---|
| K131 In generated C++, every `Rc` leaks its allocation when the last reference goes away | Fixed by `242c964`. It was measured by the in-tree sanitizer battery, not by a separate program: at rusty-cpp `9fb12c15`, `scripts/run_sanitizer_battery.sh address` failed 19 of 35 tests with direct leaks of `rusty::port::rc::RcInner` blocks. At `242c964` the battery passed 35 of 35, and no report in ten further runs named `RcInner`. |
| K54 The C++ parity fixture occasionally leaks a client's channel proxy at exit | Fixed by `ad49b7c`, a test-only change to `tests/runtime_parity_test.cc`; the report was a false one from LeakSanitizer, and K163 records the cause that remains. It was measured by repeating the in-tree `test_runtime_parity` under AddressSanitizer (the battery's `build-san-address` tree), not by a separate program: 26 leaking runs in 800 in a build at an earlier revision of K131's fix, whose generated providers are byte-identical to those of `242c964`, and at `242c964` ten runs of the whole battery failed `test_runtime_parity` twice and `srpc_runtime_parity` once, each with the 48-byte summary. The fix was measured by running the old fixture, built in a scratch directory against the same tree, and the new in-tree binary interleaved: leak reports in 17 of 300 against 0 of 300 with `LSAN_OPTIONS=log_threads=1`, 23 of 800 against 0 of 800 with default options, and 100 of 100 against 0 of 100 when a fixture copy that interposes `shutdown(2)` held the client's close job for 500 ms. At `ad49b7c`, `srpc_runtime_parity` passed 300 of 300 separate runs and the battery 35 of 35. The repetition loops and the fixture copies were scratch programs, not committed. |
| K163 LeakSanitizer does not scan fiber stacks, so an object that only a fiber's frame points to at exit is reported as leaked | Measured with scratch programs that are not committed: the parity fixture as it was before `ad49b7c`, built against the `build-san-address` tree and linked once with a copy of `reactor/srpc_fiber.c` that registers each fiber stack as a LeakSanitizer root region and once with a control that makes the same calls on a static buffer, both ahead of `libsrpc.a`, and the fixture copy that holds the client's close job in `shutdown(2)`. The survey of the battery repeated its in-tree binaries with the battery's environment plus `LSAN_OPTIONS=log_threads=1`; its loops were shell one-offs. |

K12 is labelled "read from source" in the chapter, but `connect-wait` measures it.

## What was left out

From the scratch programs the chapter was measured with, these parts are not committed: build trees,
binaries, objects and `target/` directories; a full mirror of the repository that `aarch64` used to
cross-check its call-site count with `cargo check` (`run.sh` now repeats the count with the same greps); the
static disassembly probes of `aarch64` (the chapter cites the source lines instead); the candidate-fix
variants, Mako exposure scan and importer of the bridge regression (superseded by 12b2270 and its tests in
`tests/serialization_parity_test.cc`); an earlier pass over the serialization probes that a later pass, kept
in `cpp-serialize-probes`, re-verified; and a duplicate-registration `AnyMessage` probe that backs no entry.
