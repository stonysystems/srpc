# SRPC from C++

This companion covers the generated C++23 library: translation, builds, service
code generation, application code and C++ API spellings. The
[main SRPC book](srpc-book.md) teaches the native Rust library and its runtime.

C++ uses the same canonical Rust algorithms through generated modules, plus the
rusty-cpp C++ runtime and compatibility headers. The native Cargo library does not
need those inputs. C++ API exports and native Rust visibility can differ; use the
Rust book and `cargo doc` when writing Rust applications.

## Contents

1. [Translation and building](#1-translation-and-building)
2. [Service definition and code generation](#2-service-definition-and-code-generation)
3. [C++ service and client walkthrough](#3-c-service-and-client-walkthrough)
4. [C++ API reference](#4-c-api-reference)
5. [Ownership and translation checks](#5-ownership-and-translation-checks)
6. [Runtime APIs in C++](#6-runtime-apis-in-c)
7. [C++ client bindings](#7-c-client-bindings)
8. [C++ server bindings](#8-c-server-bindings)
9. [C++ serialization](#9-c-serialization)
10. [C++ reliability configuration](#10-c-reliability-configuration)
11. [Threading and synchronization in C++](#11-threading-and-synchronization-in-c)
12. [C++ performance and historical measurements](#12-c-performance-and-historical-measurements)
13. [C++ pitfalls and best practices](#13-c-pitfalls-and-best-practices)
14. [Troubleshooting generated C++](#14-troubleshooting-generated-c)

Known limitations of the implementation, including those of the generated C++
surface and the IDL generator, are listed in
[chapter 17 of the main book](srpc-book.md#17-known-limitations-and-improvement-opportunities).
References of the form K*n* in this companion point to entries there.

---

## 1. Translation and building

The pinned transpiler emits the C++ library from the canonical Rust crate.
This chapter explains the translation inputs and checks; the native Rust runtime
is described in the [main book](srpc-book.md).

### The translation

The pinned `rusty-cpp` transpiler reads the whole crate in one invocation and
emits one C++23 module interface unit per canonical file: `rpc/client.rs`
becomes `srpc.client.cppm`, exporting `namespace srpc` declarations whose
spellings are the historical C++ API. The mapping is source-to-source and
deliberately conservative:

- Types map through the `rusty` runtime: `Vec<T>` to `rusty::Vec<T>`, `Arc` /
  `Rc` / `Box` / `Option` / `Result` to their `rusty::` ports, closures to
  `rusty::Function` or lambdas at the call site.
- `async fn f(..) -> T` becomes a C++ coroutine returning `rusty::Task<T>`;
  `.await` becomes `co_await`, `return` becomes `co_return` ([C++ fibers](#fibers-and-coroutines-in-c)).
- `thread_local!` becomes `inline thread_local rusty::LocalKey<T>`, with the
  closure-only `.with()` accessor lowering through the ordinary method-call
  path ([reactor ownership](#reactor-ownership-in-c)).
- A trait other than a `cpp_marker_trait` marker becomes an abstract C++ class of
  the same name, which is also the type behind `dyn Trait`: `SinkBase` in
  `srpc.serializable` is an abstract class, and `SinkProxy`, `Box<dyn SinkBase>` in Rust, is `rusty::Box<SinkBase>`. Free-function
  dispatch comes with it: a namespace `SinkBase_` whose `SinkBase_::write_bytes(x, p, n)`
  forwards to an overload in `SinkBase_::impl_`, and a concept `has_SinkBase<U>`.
  A plain implementor gets an `impl_` overload for each trait method and an
  `impls_SinkBase<T>` specialization, the marker the concept tests. An implementor
  can instead derive from the trait's class: the transpiler does this by default
  where its checks allow it, and `cpp_inherit` requests it. `BorrowedSink<T>`
  (marked `cpp_inherit`) derives from `SinkBase`, satisfies `has_SinkBase` by
  derivation and is reached through its virtual member. Derivation alone satisfies
  the concept only for the seven traits that also get a `has_tier1_` concept:
  `Job`, `SinkBase`, `SourceBase`, `SerializablePayload` and the three
  `Channel*Base` traits. An impl marked `cpp_no_inherit` opts out and keeps the
  plain form, as `BufferSink`, `BufferSource`, `FdSink` and `FdSource` do. Every
  non-marker trait also gets three wrapper templates that present another value as
  its class: `SinkBaseAdapter<U>` owns the value, `SinkBaseAdapterRefMut<U>` holds a
  mutable reference, and `SinkBaseAdapterRef<U>` holds a const reference, so its
  `write_bytes` throws `std::logic_error`. `Serialize` gets the same class, `Serialize_` namespace, `has_Serialize` concept and
  per-impl `Serialize_::impl_` overloads (`v32` is a plain struct reached through
  one); [C++ serialization](#9-c-serialization) covers how user types take part.
- Rust names that collide with C++ keywords are mangled predictably:
  `Server::new` emits as `new_`, `this_fiber::r#yield` as `yield()`.

The same invocation also emits six modules from the Lion crates that `srpc`
depends on, at the Lion commit `Cargo.toml` pins: `lion_executor_spec`,
`lion_slab`, `lion_timer_wheel`, `lion_reactor`, `lion_executor` and `lion_net`,
each in a namespace of the same name. Much of Lion's executable code sits inside
`verus! { }` blocks beside its specs and proofs, and the rest is plain Rust; the
transpiler's `--verus-exec` mode erases the specs and proofs with
Verus's own erasure pass, run in the separately built `rusty-cpp-verus-erase`
helper, and transpiles what is left. The Lion modules are generated from the
pinned, unmodified Lion sources and are not canonical SRPC modules. They compile
in the same file set as SRPC's modules and land in `libsrpc.a`, so C++ consumers
link one archive. `srpc.epoll_wrapper`, `srpc.reactor` and `srpc.tcp_channel`
`export import` the Lion modules they use (`lion_reactor`, `lion_executor` and
`lion_net` between them), and those Lion modules `export import` the Lion modules
they depend on, so a file that includes `srpc.hpp`, which imports `srpc.reactor`
and `srpc.tcp_channel`, sees all six Lion namespaces.

Some C++ contracts use inert `#[cfg_attr(any(), ...)]` attributes.
Rustc ignores them because `any()` is false; the emitter reads them as directives. Examples include `cpp_namespace(::janus)` for [generated events](#generated-event-apis),
`cpp_noexcept` and `cpp_abi`. The pinned transpiler accepts only the `cpp_*`
directive names it implements and fails the transpile on any other `cpp_*` name
inside an inert carrier, so a misspelling after the `cpp_` prefix is an error, not
a silent no-op; the transpiler cannot notice a deleted directive or a mistyped
prefix. A new directive family needs transpiler support first. The native ABI binding audit
also pins every `cpp_native_type` declaration in `scripts/native-abi-bindings.json`.
[CLAUDE.md](../CLAUDE.md) records how many attributes of each family the canonical
sources carry. The mirror form
`#[cfg_attr(not(any()), derive(...))]` is the opposite tool: derives rustc
applies that the emitter must not see, which is how a C++ `operator==` can be
deliberately withheld while the Rust side keeps `PartialEq`.

Handwritten native code and headers are limited to the files that
`scripts/native-kernels.json` inventories and pins by hash: the nine C sources of the shared native manifest and
the architecture-selected fiber context-switch assembly, their C declaration
headers, two import shims (`srpc.hpp` and `std_compat.hpp`, see
[the umbrella header](#what-the-umbrella-header-gives-you)), and two trait-dispatch
headers that `srpc.serializable` includes, `misc/serializable_support.hpp` in its
global module fragment and `misc/serializable_adapters.hpp` in an exported epilogue.
The inventory's role for the trait-dispatch headers is C++ ADL and erased-trait
forwarding with no serialization algorithm; [C++ serialization](#9-c-serialization)
covers what they let C++ types do. Canonical Rust owns runtime and protocol
decisions. A neighboring header does not supply a second implementation. The Rust
book's [native kernel](srpc-book.md#the-native-kernel) section and
[permitted adapters and native kernels](canonical-rust-runtime.md#permitted-adapters-and-native-kernels)
describe the boundary in more detail.

### What the gates hold

The normal CMake `ALL` build includes the source and dual-compile gates.

The **source gate** (`srpc_goal0_source_gate`) runs the test-inventory checks, the
DSL census, the extraction check, contract negative controls, the canonical Rust
AST audit, native source and ABI-binding checks, the Cargo independence check,
Cargo tests and doctests, and clippy with warnings denied. A new clippy warning
breaks the C++ build. Do not clear one with `cargo clippy --fix` over `base/`,
`misc/`, `reactor/` or `rpc/`: a lint's rewrite can change the emitted C++, which
is why `#[allow(clippy::...)]` attributes there pin some spellings (`rpc/client.rs`
records the measured cases). The gate depends on the transpiler and its
`rusty-cpp-verus-erase` helper, because the extraction check runs the transpiler
and the contract tests transpile the whole crate under `--verus-exec`.

The extraction check (`scripts/extract_srpc_rust.py --check`) requires `src/lib.rs`
to match `rust-modules.toml`. It also holds the transpiler to its pin: the
`rusty-cpp` gitlink and the submodule's HEAD must be the pinned commit with no
tracked local changes, and the built transpiler must report that commit and a
clean build. The Verus erasure the transpiler vendors must come from the Verus
commit that `Cargo.lock` resolves for Lion, with the same `verus_builtin_macros`
version, so a Lion pin bump that moves Verus fails here until the transpiler
re-vendors the erasure.

The Cargo independence check (`scripts/check_rust_independence.py`) holds `srpc`'s
production dependencies to an exact allowlist: `lion-reactor`, `lion-executor` and
`lion-net`, as git dependencies on Lion's repository at one pinned `rev` with
`default-features = false`, plus the Lion crates and erased Verus library they
bring, and Verus's two proc-macros with their build-time closure from crates.io and
Verus's parser crates. Any other production dependency fails, as does a `[patch]`
or `[replace]` table. Dev-dependencies are outside the allowlist, so a crates.io one
such as `proptest` passes, but `Cargo.lock` may hold no git package other than the
allowlisted Lion crates and Verus's. The crates mio, flume, tokio, socket2,
futures-task and pin-project-lite must not appear in the normal dependency tree.
The check verifies that Cargo's checkout of Lion is the pinned tree byte for byte. It then runs tests and doctests offline,
with `RUSTFLAGS=-Dwarnings`, in a copied tree that holds only the Cargo inputs, canonical
Rust, tests and the C/assembly kernel. The copy resolves Lion from the same Cargo
cache and builds with `CXX=/bin/false` and no C++ runtime, transpiler or facade
package.

The **dual-compile gate** (`srpc_goal0_dual_compile`) is the ABI oracle. It
recompiles every generated module into its own object and links one importer
program twice. One executable uses the fresh objects placed ahead of `libsrpc.a`;
the other uses the archive alone. The gate runs both and compares per-module
`nm` strong-symbol sets against the reviewed inventory in
`scripts/check_srpc_crate_mode.py`. It checks Lion's six generated modules as a
separate inventory: each one's imports, its strong symbols in both its fresh object
and `libsrpc.a`, and which SRPC modules may re-export a Lion module.
Changes to that inventory require a measured, explained delta. Passing Cargo
tests does not establish C++ behavior. Verify changes in both lanes and update
the expected ABI only when the measured public contracts change.

Byte digests of the generated C++ are advisory only; symbol sets, import lists
and the zero-hand-slot requirement, in Lion's modules as in SRPC's, are mandatory.
Unsupported-lowering markers fail the gate, but their absence does not prove
faithful translation. Compile
tests must instantiate the relevant templates, and runtime tests must check the
resulting behavior. The ABI/import checks and paired runtime fixtures provide
bounded evidence; they do not prove equivalence for every input or interleaving.

No proof covers the generated C++ of SRPC or Lion: SRPC's Verus contracts and
Lion's proofs are about Rust source. SRPC's claim about Lion is identity with the
pinned commit, with Lion's own CI as the proof of record, and Lion's liveness
theorem covers only spawned stackless tasks, under stated assumptions, so SRPC is
not verified live. The Rust book's
[checking Rust contracts](srpc-book.md#checking-rust-contracts) and
[Lion's verified runtime](srpc-book.md#lions-verified-runtime) give the proved scope.

Both gates are custom targets with no declared outputs, so a build that includes
them runs them in full every time. The `srpc` library depends on the source gate:
building any target that depends on `srpc`, a single test executable or `rpcbench`
included, reruns the Cargo tests, clippy, the contract tests' whole-crate transpile
and the independence check, which compiles its copied tree, dependencies included, in a
fresh target directory. `ctest -L srpc` runs the Cargo tests and the independence
check again, as `srpc_goal0_cargo` and `srpc_rust_independence`. ([K146](srpc-book.md#k146))

Two ctest entries guard this book's text: `srpc_docs_snippet_lint` checks that
every `cpp` fence carries exactly one known tag, and `test_rpc_docs_symbols`
requires or forbids a list of strings, API spellings and caveat sentences, across
both books. Neither compiles the examples; chapter 5's
[testing translated ownership](#testing-translated-ownership) describes how to
syntax-check the `srpc-compile*` ones by hand.

### Standard adapters, from the C++ side

The transpiler maps Rust std values, ownership types, synchronization, futures and
wakers to the C++ runtime. Explicit compiler mappings preserve the established C++
callback and container interfaces where their representation differs from Rust.
The transpiler reads three such input files at the repository root:
`rust-type-map.toml` gives the exact C++ spelling of named Rust types and aliases,
`module-preambles.toml` lists the C++ includes a module needs (the native C
headers among them), and `cpp-module-index.toml` records the C++ module, namespace
and callable signatures of selected SRPC and `rusty` symbols.
These mappings and C++ headers are inputs only to the generated C++ lane. Cargo uses
the standard Rust implementations directly. SRPC scheduling, events, archives and
protocol policy stay in canonical Rust.

The canonical AST audit rejects missing runtime bodies and checks empty or
constant-returning functions against a reviewed inventory. Native source and ABI
audits check the shared C/assembly kernel and its declarations. The Cargo independence
check admits only the pinned Lion dependencies and builds a copy without the C++
inputs ([what the gates hold](#what-the-gates-hold)).
These checks complement behavioral tests; they do not establish equivalent behavior
for every input or execution schedule.

### Building the C++ library

Use Linux, Clang 22 or newer with libc++, CMake 4.3 or 4.4, Ninja, a Rust toolchain
with clippy, Python 3.11+ and ripgrep. `CMakeLists.txt` declares
`cmake_minimum_required(VERSION 3.30)`, but it turns on CMake's `import std`
support for its C++ targets (`CMAKE_CXX_MODULE_STD`), which the C++ tests use.
That support is experimental and is switched on by a version-specific value;
`CMakeLists.txt` picks one of two such values by CMake version, one for 4.4 and
later and one for anything older; CMake 4.4 recognizes the first and CMake 4.3
the second.
CMake builds the pinned transpiler and, in a separate Cargo invocation, its
`rusty-cpp-verus-erase` helper from the `rusty-cpp` submodule, and uses them to
generate the production modules.

Lion is not a submodule: Cargo fetches its crates at the commit `Cargo.toml` pins,
for the Rust tests and the module generation alike. Several gate steps run Cargo
with `--offline` and never fetch: the independence check, and the source audit's
AST scanner, which builds against its own lockfile. Warm Cargo's cache once with
network access, one fetch per lockfile, after initializing the submodules:

```sh
git submodule update --init --recursive
cargo fetch --locked                                                       # SRPC, with Lion at its pinned rev
(cd third-party/rusty-cpp && cargo fetch --locked)                         # transpiler and verus-erase helper
cargo fetch --locked --manifest-path scripts/rust_source_audit/Cargo.toml  # the source audit's scanner
```

`scripts/run_rpc_echo_bench.sh`, and `scripts/run_microbench.sh` in its compare
mode, also build offline, against `bench/Cargo.lock`, and need a fourth fetch: `cargo fetch --locked --manifest-path bench/Cargo.toml`. Then
configure, build and test:

```sh
cmake -S . -B build -G Ninja -DCMAKE_BUILD_TYPE=Release
cmake --build build --parallel 4
ctest --test-dir build -L srpc --output-on-failure
```

GoogleTest is required when `BUILD_TESTING=ON`; configuration fails if it is missing.
Inspect the configured inventory with `ctest --test-dir build -N -L srpc`.
The `srpc` label excludes vendored tests whose executables are outside the default
build.

The library uses C++ named modules with `-std=gnu++23`, libc++ and `-march=native`.
Consumers must use compatible flags and the build's module map. See
[build wiring](#build-wiring) for downstream integration and its current limitations.

The C++ code generator in `pylib/` is a separate tool for application service
headers. It does not implement the SRPC runtime or run as part of Cargo.

### What the umbrella header gives you

`srpc.hpp` is the header nearly every consumer includes. It is a textual `#include`
chain followed by a hand-maintained list of `import srpc.*;` lines, in that order. libc++
rejects the reverse and fails with ODR errors inside its own internals, which is also why
`std_compat.hpp` exists to do the same for the `std` module. At the very bottom it
declares the one alias the library ships:

```cpp srpc-no-compile
namespace base = srpc;
```

The umbrella makes the names of the modules it imports visible, and with them the
`lion_*` modules that `srpc.reactor` and `srpc.tcp_channel` re-export, but not the
`rusty::` vocabulary types. It includes only `<memory>`, `<queue>` and `<stack>`
and imports no `rusty` module, and the generated modules include the rusty headers
only in their global module fragments, whose declarations importers do not see. A
file that spells `rusty::Arc`, `rusty::Box`, `rusty::Option` or another `rusty::`
type includes the rusty headers itself, most of them at once through
`<rusty/rusty.hpp>` or individual ones. No header declares `rusty::Rc` or
`rusty::Vec`: those names come only from the `rusty` module, which a file that
needs them imports after `srpc.hpp`. The
in-tree tests put the includes before `srpc.hpp`: `tests/bench_future.cc` includes
individual rusty headers, then `srpc.hpp`, then imports `std` and `rusty`. With
`<rusty/rusty.hpp>` the order is:

```cpp srpc-no-compile
#include <rusty/rusty.hpp>
#include "srpc.hpp"
import rusty;
```

Generated IDL headers include `<rusty/async.hpp>`, `<rusty/arc.hpp>`,
`<rusty/box.hpp>` and `<rusty/result.hpp>` themselves, right after `srpc.hpp`.

The import list is hand-maintained: nothing generates it or compares it with
`rust-modules.toml`, so a new module is not added to it automatically. Its bytes
are pinned in `scripts/native-kernels.json`, like those of `std_compat.hpp`, so
any edit fails the source gate until the new hash is reviewed and recorded. Eight
modules are deliberately commented out of it: `srpc.circuit_breaker`, `srpc.connection_metrics`,
`srpc.epoll_wrapper`, `srpc.heartbeat`, `srpc.internal_protocol`, `srpc.load_balancer`,
`srpc.reconnect_policy` and `srpc.request_options`. Each comment describes the omission as a build-time optimization for a module
unused by consumers. The repository does not measure that build-time cost.
Measure the effect when changing the import list. Four more modules are not named
in it at all: `srpc.any_message`, `srpc.callback_wrapper`, `srpc.inmemory_channel`
and `srpc.serializable_envelope`.

To name a type from one of those modules, such as `ConnectionMetrics` or
`RequestOptions`, import its module explicitly after including `srpc.hpp`:

```cpp srpc-no-compile
#include "srpc.hpp"
import srpc.connection_metrics;
import srpc.request_options;
```

The transpiler also emits a root module, `srpc` (`srpc.cppm`), that
`export import`s every canonical module, but production does not build it: only
the dual-compile gate compiles it, in temporary storage. There is no
`import srpc;`; include `srpc.hpp` and import any other module by name. ([K141](srpc-book.md#k141))

Finally, a simple-rpc name that SRPC does not have: there is no `Marshal` class. Binary
serialization is `srpc::Serialize_::serialize` / `Deserialize_::deserialize` over
`BinaryWriteArchive` and `BinaryReadArchive`, which you build from proxies. [C++ serialization](#9-c-serialization)
covers it.

---


## 2. Service definition and code generation

The `.rpc` generator emits C++ and, on request, a Python stub for the external
`simplerpc` package, which this repository does not contain
([running the generator](#running-the-generator)). Its typed service classes do not
implement the dispatch-level `Service` trait that a [Rust service](srpc-book.md#9-rpc-server)
implements directly: `reg_service_typed` wraps each one in a shim that implements it.
There is no Rust service code generator yet.

You do not write the C++ lane's wire code by hand. You describe a service in a small
`.rpc` file, run a Python generator over it, and get back a single C++ header
containing a typed server base class and a typed client proxy. This chapter is about that file, that
generator, and exactly what comes out the other end.

The fullest worked example in the tree is `tests/benchmark_service.rpc`, its committed
output `tests/benchmark_service.h`, and the twelve out-of-line handlers in
`tests/benchmark_service.cc`. The optional `rpcbench` CMake target compiles the header
and handlers. Generation remains a separate, manual step. [The walkthrough](#3-c-service-and-client-walkthrough)
uses the smaller `Demo` service below for a complete server and client walkthrough.

### The service definition language

A `.rpc` file is an optional namespace declaration, then any number of struct and
service declarations:

```text
namespace demo

struct point3 {
    double x;
    double y;
    double z;
};

abstract service Demo {
    sayhi(string hi);
    sum(i32 a, i32 b, i32 c | i32 result);
    fast dot_prod(point3 p1, point3 p2 | double v);
    defer slow_echo(string msg | string echoed);
};
```

The namespace may be qualified, as in `namespace demo::inner`. It wraps the
generated structs and service classes. The `%%` sections described below sit
outside it. Structs become plain C++ structs with serialize/deserialize functions
attached; you can use one as a field of another struct and as a parameter type anywhere.

Declaration order matters for structs only. The generator writes every struct, in
source order, before any service class, so a service may come anywhere among the
declarations and name any struct. Structs are never reordered: declare a struct before
any struct that uses it as a field, or the generated header names a type that is not
yet declared and does not compile.

Inside a service, each line is one method: an optional dispatch attribute, the method
name, and a parenthesized signature whose input and output parameter lists are separated
by `|`. The `|` is optional, so a method may have inputs only (`sayhi`), outputs only
(`nop( | i32 status)`), or neither. Parameter *names* are optional too. `fast nop(string)`
is legal, and the generator invents a name for you (see below).

Four rules about types and names are worth knowing before you write anything:

**Integers must carry an explicit size.** The type keywords are `i8`, `i16`, `i32`,
`i64`, and the varint-encoded `v32` and `v64`; they become `srpc::i8` … `srpc::v64` in
the generated header. Writing `bool`, `int`, `unsigned` or `long` is a hard parse error
whose message tells you to use a sized type instead. What the wire needs is a width that
does not vary by platform the way C++ `int` and `long` do: fixed for `i8` … `i64`, which
travel as raw native-endian bytes, and variable-length for `v32`/`v64`. None of the
type keywords is unsigned, but `uint8_t` … `uint64_t` pass through as ordinary symbols
(see the pass-through rule below) and have codecs in both directions. There is no `bool` codec at all; carry
a flag in an `i8`, as the benchmark's `prime` does. Note that `v32`/`v64` come out as the
`srpc::v32` / `srpc::v64` wrapper structs rather than arithmetic types, so you read and
write them with `.get()` and `.set()`. They have no converting constructor, so
`srpc::v32 x = 5;` does not compile; build one with `srpc::v32::new_(5)` or
`srpc::v32{5}`.

**Eight names get a `std::` prefix for free.** `pair`, `string`, `map`, `list`, `set`,
`vector`, `unordered_map` and `unordered_set` are rewritten to `std::pair`,
`std::string`, and so on. Templates nest, so `map<i32, vector<string>>` becomes
`std::map<srpc::i32, std::vector<std::string>>`.

**Every other name passes through untouched.** That is how `point3` above works, and how
you reach your own types, including qualified names like `::mylib::Blob`. Floating-point
types are in this bucket: `double` and `float` are not keywords, they are just symbols
the generator copies verbatim. Only `double` has a codec: `misc/serializable.rs`
implements `f64` and no `f32`, and nothing else supplies a `float` serialize/deserialize
pair, so a `float` field parses fine and then yields a header that does not compile. Use
`double`.

**Method and parameter names in `__NAME__` form are rejected.** The generator reserves
that shape for the glue it emits (`__reg_to__`, `__dispatch__`, the per-method wrappers),
and raises rather than let you collide with it. That is its only name check. Keywords
are recognized only where the grammar expects one. Where a name may also come, the
scanner takes the longest match, so `integer` and `asyncfoo` parse as ordinary symbols
even though `int` and `async` are keywords; at the start of a declaration, where only a
keyword may come, a keyword prefix is split off, so `servicefoo` reads as `service foo`.
A parameter named `async` or a struct field named `service` is just a name. The
collision that bites is a method name. In method position the six dispatch attributes
win over a name spelled the same way, so a method named `raw`, `fast`, `prefix`,
`fiber`, `defer` or `async` with no attribute in front of it is read as that attribute,
and the parse then fails looking for the name. After an explicit attribute only a name
can follow, so `defer async(...)` declares a `defer` method named `async`. Names are copied into the output as written,
so a name must also be a valid C++ identifier (a parameter called `int` parses). If you also emit the
Python stub, method, input parameter and struct names must be valid Python names too: a
method called `from` yields a stub that does not parse.

Two lexical quirks round it out. Semicolons are ignored entirely, so use them or don't.
Comments run from `//` to end of line, but they must not be empty: a line containing
exactly `//` matches no token and is a syntax error. Expect no polish from the error
reporting. The first line of a parse error reads `<f.0>:LINE:COL:` (the digit counts
the generator's earlier parses in the same Python process) followed by a
`Trying to find ...` message or, for `bool`, `int`, `unsigned` or `long`, the
sized-integer message; yapps then dies inside its own error printer with an unrelated
`TypeError`. Read the first line and ignore the traceback. The `__NAME__` check is the
exception: it raises a plain Python `Exception`, so its message is the last line of an
ordinary traceback. LINE counts from the start of the text handed
to the parser, so with a `%%` header section (below) it counts from the line after the
first marker: add the number of lines up to and including that marker to find the line
in the file.

### Splicing raw C++ into the header

If the generated header needs a `using namespace`, a forward declaration or other
code of your own, you supply it with `%%` section markers. The rule is easy to get wrong, so
state it precisely: the generator counts lines that consist of *exactly* `%%`, with
nothing else on the line, not even leading or trailing spaces. (CRLF line endings are
fine: the file is read in text mode, which turns them into plain newlines first.)

With two such lines, the generator copies everything above the first marker
into the generated header right after the `#include` lines it writes itself,
parses the middle region as IDL, and copies everything below the second marker
to the bottom of the header. That is the layout `tests/benchmark_service.rpc` uses.
The first of those includes is `srpc/srpc.hpp`, so your header section follows
its module imports; textual headers belong in the consuming `.cc`, as
[running the generator](#running-the-generator) explains.

With **one** marker there is no header section: the text above it is parsed as IDL and
the text below it becomes the footer. With none, or with three or more, the whole file
is handed to the parser.

A marker that misses the rule can fail without any error. The parser treats any `%%` it
meets between declarations as the end of its input and never checks what follows, so a
near-miss marker, or a third one, can leave it reading only the text before the first
`%%` outside a comment. When that text holds nothing but comments, as the header section of
`tests/benchmark_service.rpc` does, the generator exits successfully and writes a header
with no service class and no id enum, and the method ids the old header stored are gone
(see [RPC method ids](#rpc-method-ids-and-how-to-not-break-the-wire)). With real C++
such as a `using` line above that `%%`, the parse fails before anything is written. In the
one-marker layout a near-miss marker leaves the IDL intact but silently drops the footer. Diff
the regenerated header before you commit it; if its id enum has vanished, restore the
old header before you run the generator again.

Both spliced regions land outside the generated namespace. The header text goes
above the opening brace and the footer below the closing one, as `tests/benchmark_service.h`
shows. So code you splice in is at global scope (or wherever your own `namespace` block
puts it), not in `demo`. That matters most for hand-written `serialize`/`deserialize`
pairs: a pair at global scope for a type declared inside `namespace demo` is invisible
to the ADL dispatch of [C++ serialization](#9-c-serialization). Either declare the type in the header section too, so
both sit at global scope, or wrap the pair in your own `namespace demo { ... }`.

```text
// this lands after the generated header's own #include lines
using namespace srpc;
%%

namespace demo
service Demo { ... };

%%
// this lands at the bottom of the generated header
```

### Choosing how each method is dispatched

The keyword in front of a method name decides how the server runs your handler and,
consequently, what signature the generated virtual has.

| Attribute | Generated handler signature | How it runs |
| --- | --- | --- |
| *(none)* | `rusty::Result<Resp, srpc::i32> m(const Req&) const` | in a fiber the server spawns per request; may suspend through SRPC fiber APIs |
| `fast` / `prefix` | same | inline on the thread that delivers the frame, no fiber |
| `defer` | `void m(const Req&, Resp& resp, srpc::DeferredReply defer) const` | in a fiber; you reply whenever you like |
| `fiber` | `rusty::Result<Resp, srpc::i32> m(const Req&) const` | in a fiber inside the request fiber (see the caveat below) |
| `async` | `rusty::Task<rusty::Result<Resp, srpc::i32>> m(const Req&) const` | entered inline on the thread that delivers the frame, then resumed as a stackless coroutine |
| `raw` | `void m(rusty::Box<srpc::Request>, srpc::WeakServerConnection) const` | in a fiber; you decode and reply yourself, as the [manual service](#generated-services-and-manual-services) of chapter 8 does |

The mechanism behind the table has two halves. The generated `__reg_to__` registers each
method id with the server through either `reg_fast_rpc` (for `fast`, `prefix` and
`async`) or `reg_rpc` (for everything else). Then the server's connection dispatch, in
`rpc/server.rs`, checks whether the incoming id is in the fast set: if it is, the handler
is invoked inline; if it is not, the server spawns a fiber on the current thread's
reactor and runs the dispatch there so the handler is free to yield. Both happen on
whichever thread delivers the frame. Over TCP that is the server's `PollThread`, the
poll thread this section refers to. The in-memory channel delivers synchronously on the
thread that sends the request, so in an in-memory setup fast and `async` handlers run on
that client thread, and the request fiber is created there too. A request fiber or `async`
handler that suspends there resumes only when that thread runs its reactor loop, which a
caller blocked in a future wait does not do, so the call normally ends at its timeout
(see the [Rust request/response flow](srpc-book.md#requestresponse-flow)).

`fast` and `prefix` are the same attribute. The grammar maps the `fast`
keyword onto `prefix`. A `fast` handler is the cheapest option, but there is no fiber
under it to yield from, so it must not block: if it does, every connection on that poll
thread stalls. Every poll of an `async` handler also runs on that worker and must
return promptly. Default fiber dispatch permits cooperative SRPC waits and sleeps;
ordinary blocking I/O, thread sleep and RPC future waits still block the OS worker,
so a handler that waits on a nested RPC whose client uses the handler's own
`PollThread` waits until that call times out ([chapter 11](#generated-ownership-types)).

A `defer` handler receives a `srpc::DeferredReply` by value and a reference to a
response struct. Fill in the response and call `defer.reply()` or
`defer.reply_error(code)` when the answer is ready. The handle replies at most
once: only the first call to either method can send, and any later call logs and does
nothing. Dropping the handle without replying leaves the caller waiting for a reply
or timeout. Keep the handle on its supported execution thread.

The generated wrapper decodes the typed request into a local variable and passes
your handler a `const Req&` to it. Nothing keeps that local alive once the wrapper
returns, which for `defer` is as soon as your handler returns: a callback that
keeps the reference and reads it later reads a dead stack slot. Copy the request
fields a deferred callback needs, and retain or move the reply handle. ([K125](srpc-book.md#k125))
The reply handle's writer captures shared ownership of the response
struct, so that response remains alive while the writer is retained. Finish
writing it before replying, and do not access it after the reply consumes the
writer unless another owner keeps it alive.

An `async` handler is a C++20 coroutine returning `rusty::Task<...>`; finish it with
`co_return`. The generated wrapper calls it, then hands the task to
`srpc::reactor_spawn_stackless_task_with_result` on the current reactor with a completion
callback that upgrades the weak connection handle and sends the reply.

The async wrapper also decodes its typed request into a local and passes a
`const Req&`, and here the natural way to write a handler runs into it. The reactor
polls the task immediately, but the wrapper returns at the coroutine's first
suspension, and the coroutine frame holds only the reference. Any read of `req` after
that first suspension reads the wrapper's dead stack slot, which later work reuses, so
it can silently return another request's data. Copy the input fields you need into
coroutine locals before the first suspension. ([K125](srpc-book.md#k125)) Retaining the
raw RPC request for reply delivery does not retain this separate typed local. The
wrappers in [benchmark_service.h](../tests/benchmark_service.h) show both lifetime
boundaries.

The `fiber` attribute adds a second fiber. It registers on the ordinary path,
so the server has already created a request fiber when the generated wrapper
spawns the inner one. ([K135](srpc-book.md#k135)) Worse, that wrapper names `Fiber::create_run`
unqualified, so the generated header compiles only where that name already finds
`srpc::Fiber`, as it does after a `using namespace srpc;`; splice one into your `%%`
header section. ([K135](srpc-book.md#k135)) The plain
default already gives you a fiber; prefer it.

`abstract` is a *service-level* keyword: `abstract service Demo { ... }` makes every
generated handler pure virtual, which is what you want whenever you plan to subclass the
generated class, because then the compiler will not let you forget a method. If you want
just one method pure, leave the service concrete and put a trailing `= 0` on that method
instead:

```text
service Demo {
    sum(i32 a, i32 b | i32 result) = 0;   // pure
    sayhi(string hi);                     // declared, you define it out of line
};
```

Be aware of the trap on the other side of that choice: for a non-`abstract` service, the
generated virtuals are declared but never defined. Under the Itanium C++ ABI the first
virtual not marked `= 0` is the class's key function, so the class's vtable and typeinfo
are emitted only in the translation unit that defines that function. Until one does,
subclassing fails at link time even when you override everything, and the vtable
emitted there refers to every virtual not marked `= 0`. Define all of them out of line
in a `.cc`, as `tests/benchmark_service.cc` does for the non-abstract `BenchmarkService`.

### Running the generator

There is no `bin/rpcgen` in this repo. Import the generator with `pylib/` on the Python
path, as `tests/rpcgen_typed_structs_test.py` does:

```sh
PYTHONPATH=/path/to/srpc/pylib python3 -c \
  "from simplerpcgen.rpcgen import rpcgen; rpcgen('demo.rpc', ['cpp'])"
```

That writes `demo.h` next to `demo.rpc`. Pass `['cpp', 'python']` to also emit `demo.py`,
a stub written for the legacy `simplerpc` Python bindings. Those bindings wrapped the older
`rrr` runtime and are not part of this repository, so SRPC has no Python runtime: the
stub's `from simplerpc.marshal import Marshal` fails with `ModuleNotFoundError`, and
nothing checks the stub against the current wire format.

`rpcgen` takes a third keyword argument, `archive`, which defaults to `True`. It controls
whether `serialize` / `deserialize` functions and their `BinaryWriteArchive` /
`BinaryReadArchive` operators are emitted next to each IDL struct and each generated
request and response struct. Leave it on. The generated wrappers and proxies do not call
the request and response structs' functions; they encode and decode field by field through
`srpc::Serialize_::serialize` and `srpc::Deserialize_::deserialize`. For a field whose
type is an IDL struct, such as `point3`, those calls need the struct's generated pair, so
without `archive` a method that takes or returns an IDL struct does not compile. Every
header committed here was generated with it on.

Generation is not part of the build. Run it by hand and commit the output, the way
`tests/benchmark_service.h` is committed here. The generator's own check is not part of
the build either. CMake and CTest do not register `tests/rpcgen_typed_structs_test.py`, so
run it by hand with `python3 tests/rpcgen_typed_structs_test.py --repo .`. It generates a
fixture into a temporary directory and checks the header's text without compiling it.
`tests/rpcgen_compile_test.py` names `.rpc` inputs from the upstream Mako tree
(`src/deptran/` and `src/srpc/tests/`) that this checkout does not have. No target in the default build
compiles a generated header. The only in-tree compile of one is the `rpcbench` target,
which is `EXCLUDE_FROM_ALL` and compiles the committed `tests/benchmark_service.h`, so a
change to `tests/benchmark_service.rpc` or the generator reaches it only once that header is
regenerated. After changing SRPC's C++ API or regenerating the header, build it explicitly
with `cmake --build build --target rpcbench`. ([K144](srpc-book.md#k144))

The generated header opens with `#include "srpc/srpc.hpp"`. Supply an include directory
whose `srpc/` entry points to this repository. For the `rpcbench` target, CMake
configuration creates `build/bench-include/srpc` as a symlink to the source tree, and the
target adds `build/bench-include` to its include path. Keep the generated include intact
and use the same arrangement for your application; [build wiring](#build-wiring) covers
the other consumer settings.

After `srpc.hpp` the header includes `<rusty/async.hpp>`, `<rusty/arc.hpp>`,
`<rusty/box.hpp>`, `<rusty/result.hpp>`, `<errno.h>` and `<memory>`, and only then copies
in the `%%` header section. That section therefore lands after the module imports at the
end of `srpc.hpp`. Put the textual headers your application needs in the consuming `.cc`,
before the generated header, as `tests/benchmark_service.cc` does with `<std_compat.hpp>`
and `<math.h>`; [build wiring](#build-wiring) gives the ordering rule.

### RPC method ids, and how to not break the wire

Each method gets an id from `random.randint(0x10000000, 0x70000000)`. Random ids are only
tolerable because the generator stabilizes them: before writing the header, it *reads the
header it is about to overwrite* (the `.h` with the same stem, next to the `.rpc`),
scrapes the `enum` of ids back out of it, and reuses any id whose `Service.METHOD` key it
recognizes, that is, the service name plus the uppercased method name. New methods get
fresh ids drawn to avoid collisions with the ones already in use. The generator prints
nothing about which ids it reused and which it drew.

The scrape is a line match against the generator's own output: `class <Svc>Service {`
with the brace on that line, `enum {` alone on its line, and one `NAME = 0x...,` entry
per line. Any line in another layout, for example after a formatter has rewritten the
header, is skipped without a warning, and the ids it no longer yields are redrawn: one id
for a changed entry line, every id of the service for a changed `class` or `enum {` line.
After a changed `class` line the scrape also files that service's entries under the
service above it in the header, which then takes those ids for its methods of the same
name. The header is the only id store. The `.py`
stub is never read back, so a Python-only run draws ids for new methods that no header
records; generate C++ in the same run. The generator truncates the header when it opens
it, before writing anything, so a run that stops partway through writing leaves a partial header, and
the next run redraws every id that header no longer holds. ([K128](srpc-book.md#k128))

Each of the following breaks wire compatibility, and neither the generator nor the build
reports it:

**Never regenerate without the old header.** If `<stem>.h` is not next to the `.rpc`
when the generator runs, because the directory is clean or the `.rpc` was renamed or
moved, there is nothing to scrape, and every id changes. Nothing fails loudly; the server
simply answers error 2 (`ENOENT`, the server's no-such-handler code) to every call from a
peer built against the old header. Reformatting or hand-editing the header has the same
effect on every id whose lines no longer match.

**Renaming a method or a service reassigns ids.** The scrape is keyed on
`Service.METHOD`, so a renamed method looks exactly like a new method, and a renamed
service draws new ids for all of its methods. Plan for it the way you would plan any
wire-breaking change.

**Changing a method's inputs or outputs keeps its id.** Peers built against the old and
the new signature still reach each other, and nothing on the wire says which layout a
payload uses. Decoding reads the fields it expects, in order. A payload shorter than that
is a short read, and the decode panics instead of producing an error reply. On a TCP
server that panic aborts the server process, whether the generated wrapper decodes
inline or in a request fiber; on the client it is thrown from `resolve()` (see
[the generated client proxy](#the-generated-client-proxy)). Extra trailing bytes are
ignored, and a field whose type changed to another of the same size is reinterpreted
without complaint. Give a changed signature a new method name.

The malformed-request check in the generated wrappers, which replies error 22 through
`srpc::reject_malformed_request`, catches little of this. It fires only when the archive
has recorded a failure, and the only failure SRPC's own decoders record is invalid UTF-8
decoded into a `rusty::String`. IDL `string` is `std::string`, whose decoder accepts any bytes,
and a short read panics before the check runs.

**Never regenerate `pylib/simplerpcgen/rpcgen.py` from `rpcgen.g`.** `rpcgen.py` is the
live generator and has been hand-edited since it was produced by yapps. `rpcgen.g` is a
stale grammar whose epilogue predates all of this: it has no `load_existing_rpc_codes`, no
`existing_codes` argument, and no `archive` flag. Regenerating would quietly drop the id
stabilization described above. There is no vendored yapps compiler;
`pylib/yapps/` contains only its runtime.

### What the generated header contains

For each service you get two classes, `<Svc>Service` and `<Svc>Proxy`, and everything
generated for the service is a member of one of them. `<Svc>Service` holds the request
and response structs, the id `enum`, registration, dispatch, the wrappers and the
virtuals described below. `<Svc>Proxy` holds a `using` alias for each request and
response struct, the call methods, and one `<method>TypedFuture` class per non-`raw`
method, so the future class for `sum` is `demo::DemoProxy::sumTypedFuture`. IDL
`struct`s belong to neither class; they sit directly in the namespace, as `demo::point3`.

Per method, the generator synthesizes one request struct and one response struct from the
input and output lists. The name is `Rpc` + the method name split on `_` with each part
capitalized + `Request`/`Response`. So `dot_prod` gives `RpcDotProdRequest` and
`RpcDotProdResponse`, and `slow_echo` gives `RpcSlowEchoRequest` / `RpcSlowEchoResponse`.
Fields take their names from the IDL parameter names; unnamed parameters fall back to
`in_0`, `in_1`, … and `out_0`, `out_1`, … by position. A method with no outputs
still gets an empty response struct.

Alongside the structs, `<Svc>Service` carries an `enum` of the method ids (uppercased
method names: `SUM`, `DOT_PROD`), the `__reg_to__` registration function, the
`__dispatch__` switch, one private `__<method>__wrapper__` per non-`raw` method that does
the decoding and replying, and the typed virtual for you to override.

For `sum` above, inside `class DemoService`, that is:

```cpp srpc-no-compile
struct RpcSumRequest {
    srpc::i32 a;
    srpc::i32 b;
    srpc::i32 c;
};
struct RpcSumResponse {
    srpc::i32 result;
};

enum {
    SAYHI = 0x1234abcd,   // the real values are random draws in
    SUM   = 0x5678ef01,   // [0x10000000, 0x70000000], stable across regenerations
    // ...
};

// typed service signatures
virtual rusty::Result<RpcSumResponse, srpc::i32> sum(const RpcSumRequest& req) const = 0;
```

The structs are nested, so from outside the class they are spelled
`DemoService::RpcSumRequest`. A bare `demo::RpcSumRequest` does not exist. `DemoProxy`
re-exports each of them with a `using`, which is why client code says
`DemoProxy::RpcSumRequest`.

The generated service class has **no base class**. It does not inherit
`srpc::Service`; that interface is satisfied by a type-erasure shim the server wraps you
in. Register with `reg_service_typed`, not `reg_service`:

```cpp srpc-no-compile
svr.reg_service_typed(rusty::make_box<MyDemoService>());
```

### Implementing the server side

Inherit from the generated class and override the typed virtuals. Return `::Ok(resp)` with
the response filled in, or `::Err(code)` with a nonzero error code; the generated wrapper
does all the serialization and sends the reply. Every generated handler virtual is
`const`; its override must be too. The [complete Demo implementation](#the-service)
in [the walkthrough](#3-c-service-and-client-walkthrough) defines all four pure virtuals, including `sayhi` and the deferred reply.

An `Err` reply carries the code and no payload, in the same field the transport uses for
its own codes, so pick application codes that are neither 0 nor in the
[error codes](#error-codes) table. `Err(0)` sends an empty reply marked as success, and
the caller's `resolve()` for a method with outputs then throws on the short read. A code
from the table reaches the caller through `resolve()` exactly as the transport's own
error would, and 32, 101, 103, 104, 107, 110, 111 and 113 also count as failures toward
the client's circuit breaker when one is enabled. For 110,
`raw_future()->get_timeout_type()` tells a 110 that your handler sent from a local wait that expired: it is
`srpc::TimeoutType::RESPONSE_TIMEOUT` (a name that needs `import srpc.request_options;`)
only in that case. A request that expires in the client's offline request queue also
completes with 110 on Linux, and its type stays `NONE`.

An `async` method is written as a coroutine on the same class:

```cpp srpc-no-compile
rusty::Task<rusty::Result<BenchmarkService::RpcAsyncNopResponse, srpc::i32>>
BenchmarkService::async_nop(const RpcAsyncNopRequest& req) const {
    (void)req;
    co_return rusty::Result<RpcAsyncNopResponse, srpc::i32>::Ok(RpcAsyncNopResponse{});
}
```

### The generated client proxy

`<Svc>Proxy` holds a plain, non-owning `srpc::Client*` and gives every non-`raw` method
three things: a blocking call, an `async_` call, and a per-method future wrapper class
named `<method>TypedFuture`. This name uses the raw IDL method name, so `dot_prod`
yields `dot_prodTypedFuture`. `rusty::Arc<srpc::Client>::get()` returns
`const srpc::Client*`, but the constructor takes a non-const pointer, which is why the
example below needs a `const_cast`; the proxy calls only `Client`'s `const` request
methods through it. Keep the `Arc` alive for as long as the proxy is in use. ([K136](srpc-book.md#k136))

```cpp srpc-no-compile
// Context: cl is a connected rusty::Arc<srpc::Client>; using namespace demo.
DemoProxy demo(const_cast<srpc::Client*>(cl.get()));

DemoProxy::RpcSumRequest req;
req.a = 1; req.b = 2; req.c = 3;

// Blocking: async_sum(...).unwrap().resolve(), collapsed into one call.
auto result = demo.sum(req);
if (result.is_ok()) {
    printf("1 + 2 + 3 = %d\n", result.unwrap().result);
}

// Non-blocking: get the typed future back immediately.
auto fu = demo.async_sum(req);   // rusty::Result<DemoProxy::sumTypedFuture, srpc::i32>
if (fu.is_ok()) {
    auto typed = fu.unwrap();
    // ... issue more calls, do other work ...
    auto resolved = typed.resolve();
    if (resolved.is_ok()) {
        printf("result = %d\n", resolved.unwrap().result);
    }
}
```

`async_<method>` takes an optional second argument, a `srpc::FutureAttr`, which is where a
completion callback goes if you would rather be notified than poll. The typed future
exposes `ready()`, `wait()`, `get_error_code()`, `raw_future()` and `resolve()`; `resolve()`
checks the error code first and returns `Err(code)` without decoding if it is nonzero.

With code 0, `resolve()` decodes the output fields from the reply in order and returns
`Ok`; it does not check the archive's failure flag. Decoding consumes the reply, so call
`resolve()` once per future. ([K129](srpc-book.md#k129)) A reply shorter than the encoded output fields, or a
`resolve()` of a method with outputs after one that decoded, is a short read: the decode panics, and `resolve()`
throws `rusty::panic::AnyException` on the calling thread. If a field's decoder records
an error, the fields after it are skipped (a skipped scalar holds an indeterminate value),
and the result is still `Ok`. ([K127](srpc-book.md#k127)) Of SRPC's decoders only the `rusty::String` one records an
error, for invalid UTF-8, and it clears that string. A `rusty::String` output field does
not compile, because `resolve()` copies the response struct and `rusty::String` cannot be
copied, so this takes a field of a user type whose `deserialize` decodes through a
`rusty::String`.

There is no `await_<method>` method, and the typed future is not awaitable.
The generator emits no client-side `co_await` support. `rusty::Task` appears only
in the *server* handler signature for `async` methods.

The `async_` prefix can produce a name another method already has.
`tests/benchmark_service.rpc` declares both `nop` and `async_nop`, so `BenchmarkProxy` has
two `async_nop` overloads: the one taking a `RpcNopRequest` sends `NOP` and returns a typed
future, and the one taking a `RpcAsyncNopRequest` is the blocking call for `ASYNC_NOP`.
Only the request type tells them apart, so avoid such a pair of names in a new service.

The blocking form uses the underlying future's default wait budget of one second,
counted from when the wait starts. If the reply has not arrived by then, `resolve()` and
`get_error_code()` report error `110`, and `wait()` returns without it. For a longer
wait, use the async proxy's `raw_future()`, set its `RequestOptions::timeout_ms`, and
call `wait_with_options()` before resolving. A `timeout_ms` of 0 does not mean unbounded
here: `wait_with_options()` then falls back to the one-second wait. An ordinary future
accepts these options; request attempt deadlines and retries are separate client
policies. `RequestOptions` needs the import shown under
[request options](#request-options):

```cpp srpc-no-compile
auto fu = demo.async_sum(req);
if (fu.is_ok()) {
    auto typed = fu.unwrap();
    auto options = srpc::RequestOptions::defaults();
    options.timeout_ms = 5000;
    typed.raw_future()->set_options(options);
    typed.raw_future()->wait_with_options();   // the first wait on this future
    auto resolved = typed.resolve();
}
```

Set the budget before anything else waits on the future. The first wait that expires
marks the future timed out for good: later waits, including `wait_with_options()` with a
larger budget, return at once, `ready()` never becomes true, and the `FutureAttr`
callback never runs, even when the reply does arrive. A late reply still replaces the
error code and fills the reply buffer, so what `resolve()` returns after a timeout
depends on timing.

### Raw methods keep the old shape

A `raw` handler receives the undecoded `srpc::Request` and a weak connection
handle, then performs its own reading and replying. The generator still emits
request and response structs for the method, but the raw interfaces do not use them.
The `__dispatch__` of chapter 8's [manual service](#generated-services-and-manual-services)
receives the same request and connection handle and shows the steps: decode through a
`srpc::BinaryReadArchive`, call `srpc::reject_malformed_request` if `failed()` is set, and
reply through the upgraded connection.

The proxy side of a `raw` method is the one place in the generated code where the old
pointer-out-parameter style survives. Inputs are passed by const reference, outputs are
passed as pointers, and the sync form returns a bare `srpc::i32` error code rather than a
`rusty::Result`:

```cpp srpc-no-compile
// For the IDL line:  raw fetch(i64 key | string val);
srpc::FutureResult async_fetch(const srpc::i64& key,
                               const srpc::FutureAttr& attr = srpc::FutureAttr());
srpc::i32 fetch(const srpc::i64& key, std::string* val);
```

Like `resolve()`, the sync form decodes its outputs only when the error code is 0, and it
returns 0 without checking the archive's failure flag.

Every non-`raw` handler and proxy call uses one request struct and one response
struct. Those interfaces have no pointer out-parameters.

---


## 3. C++ service and client walkthrough

This walkthrough uses the four-method `Demo` service from
[the service definition](#the-service-definition-language): `sayhi`, `sum`, `dot_prod` and
`slow_echo`. Save that IDL as `demo.rpc`, then [run the generator](#running-the-generator)
to produce `demo.h`. Keep the generated header when regenerating, because it stores
the stable RPC method IDs. The examples below are separate application files that
require that header; the generic book snippet checker does not generate it.
No target in the default build and no CTest test compiles generator output; the
one that does, `rpcbench`, is outside `ALL` and must be built explicitly
([running the generator](#running-the-generator)). ([K144](srpc-book.md#k144))

### The service

Put the implementation in `demo_service.hpp`. Generated request and response types
are nested in `DemoService`; the subclass can name them directly. The `abstract`
service requires all four overrides, each with the generated `const` qualifier.

```cpp srpc-no-compile
// Application header: requires the generated demo.h.
#pragma once
#include <cstdio>
#include "demo.h"

class MyDemoService : public demo::DemoService {
public:
    rusty::Result<RpcSayhiResponse, srpc::i32> sayhi(const RpcSayhiRequest& req) const override {
        std::printf("%s\n", req.hi.c_str());
        return rusty::Result<RpcSayhiResponse, srpc::i32>::Ok(RpcSayhiResponse{});
    }

    rusty::Result<RpcSumResponse, srpc::i32> sum(const RpcSumRequest& req) const override {
        RpcSumResponse resp{};
        resp.result = req.a + req.b + req.c;
        return rusty::Result<RpcSumResponse, srpc::i32>::Ok(resp);
    }

    rusty::Result<RpcDotProdResponse, srpc::i32> dot_prod(const RpcDotProdRequest& req) const override {
        RpcDotProdResponse resp{};
        resp.v = req.p1.x * req.p2.x + req.p1.y * req.p2.y + req.p1.z * req.p2.z;
        return rusty::Result<RpcDotProdResponse, srpc::i32>::Ok(resp);
    }

    void slow_echo(const RpcSlowEchoRequest& req, RpcSlowEchoResponse& resp,
                   srpc::DeferredReply defer) const override {
        resp.echoed = req.msg;
        defer.reply();
    }
};
```

Return `::Ok(resp)` and the generated wrapper serializes and replies with error
code 0; return `::Err(code)` and it replies with your code and an empty body.
Pass a nonzero code: [implementing the server side](#implementing-the-server-side)
explains what `::Err(0)` and the transport's own codes do to the caller, and
[the generated client proxy](#the-generated-client-proxy) what `resolve()` does
when a reply does not decode. ([K127](srpc-book.md#k127))
For a deferred reply, fill in the response and call `reply()` or `reply_error(code)`.
Either fires at most once. Dropping the handle without replying leaves the caller
waiting until its deadline. [Dispatch modes](#choosing-how-each-method-is-dispatched)
explains when each handler runs and which ones can suspend cooperatively.
Ordinary blocking operations stop the OS worker under every dispatch mode.

### Starting the server

Save this as `demo_server.cc`. A server needs a poll thread and service registration
before it starts listening. `reg_service_typed` wraps the generated class, which does
not inherit the low-level `srpc::Service` interface.

```cpp srpc-no-compile
// Application translation unit: requires demo_service.hpp and generated demo.h.
#include "demo_service.hpp"

int main() {
    auto poll = srpc::PollThread::create();
    {
        auto svr = srpc::Server::new_(rusty::Some(poll));
        svr.reg_service_typed(rusty::make_box<MyDemoService>());

        const char* addr = "127.0.0.1:8848";
        if (svr.start(reinterpret_cast<const int8_t*>(addr)) != 0) {
            return 1;
        }

        // A coordinated control thread may call svr.do_shutdown().
        // Without one, this waits until the process is stopped externally.
        svr.wait_for_shutdown();
        svr.graceful_shutdown(30000); // Run lifecycle changes on the owning thread.
    } // Destroy the server and close accepted connections before the poll thread.
    poll->shutdown();
    return 0;
}
```

`start()` returns 0 on success and -1 on failure. Its address argument is
`const int8_t*`, hence the cast. TCP is installed automatically, and it accepts
only a numeric IPv4 `a.b.c.d:port`: for a host name such as `localhost:8848` or
an IPv6 address, `start()` returns -1 and `Client::connect()` returns 22. Bind to
port `0` and call `get_bound_port()` if the OS should choose the port. The example
passes its own poll thread so that it controls the shutdown order;
`Server::new_(rusty::None)` instead creates a poll thread that the server owns.

Register hooks before waiting. A coordinated control thread can call `do_shutdown()`
while keeping the server alive; after the wait returns, the owning thread performs
`graceful_shutdown()`, as above. These owner-thread calls illustrate the hook and
drain budget:

```cpp srpc-no-compile
// Owner-thread lifecycle fragment: install hooks before waiting, then drain on exit.
svr.add_shutdown_hook([]() { /* release resources that no handler uses */ });
svr.graceful_shutdown(30000);
```

The timeout is in milliseconds. `graceful_shutdown()` closes the listener, waits up
to that budget for pending requests to finish, runs the hooks in registration order
and releases `wait_for_shutdown()`. It neither stops dispatch on connections that
were already accepted nor checks whether the drain finished, so write hooks that
tolerate handlers that are still running. ([K22](srpc-book.md#k22)) Server destruction closes
accepted connections. Close clients first, destroy the server, then shut down the
poll thread. [Server lifecycle](#lifecycle-and-replies) describes the drain, how to
check its result, and the thread restrictions.

### Connecting the client

Save this as `demo_client.cc`. The proxy borrows the client, so keep its owner alive
for every call.

```cpp srpc-no-compile
// Application translation unit: requires the generated demo.h.
#include <cstdio>
#include "demo.h"

int main() {
    auto poll = srpc::PollThread::create();
    auto client = srpc::Client::create(poll);
    const char* addr = "127.0.0.1:8848";
    if (client->connect(reinterpret_cast<const int8_t*>(addr), true) != 0) {
        client->close();
        poll->shutdown();
        return 1;
    }

    demo::DemoProxy proxy(const_cast<srpc::Client*>(client.get()));
    demo::DemoProxy::RpcSumRequest req{};
    req.a = 1; req.b = 2; req.c = 3;

    auto result = proxy.sum(req);
    if (result.is_ok()) {
        std::printf("1 + 2 + 3 = %d\n", result.unwrap().result);
    } else {
        std::printf("RPC error: %d\n", result.unwrap_err());
    }

    client->close();
    poll->shutdown();
    return 0;
}
```

`rusty::Arc<T>::get()` returns `const T*`; the generated proxy constructor takes
`Client*`, which accounts for the cast. The proxy calls only `Client::request`, a
`const` member, so the cast is safe. ([K136](srpc-book.md#k136)) `connect()` returns 0 on success
and an error code otherwise. Its second argument is a client-mode flag that the
client stores but never reads, so `true` and `false` behave the same. Run the
server and client in separate terminals. The successful reply prints `1 + 2 + 3 = 6`.

The blocking call has the same one-second limit as the underlying future. Common
errors are 107 `ENOTCONN`, 110 `ETIMEDOUT`, 16 `EBUSY` for an open circuit breaker,
and 2 `ENOENT` for an unknown RPC method. [Error codes](#error-codes) covers the full
set.

Every non-raw method also has an `async_<method>` form. The [generated proxy example](#the-generated-client-proxy)
shows issuing calls before resolving their typed futures, along with `ready()`,
`wait()`, `get_error_code()`, `raw_future()` and callback support through `FutureAttr`,
and how to give a future more than the default one second before anything waits on it.
Request attempt and retry
policy is configured separately with `Client::request_with_options`; use
`demo::DemoService::SUM` and serialize all three request fields. Chapter 13's
[generated proxies use blocking RPC futures](#generated-proxies-use-blocking-rpc-futures)
shows that call and keeps the caller's wait apart from the attempt policy.

Further client setup is covered where each policy is explained:

- [Reconnect, heartbeat and circuit breaker configuration](#10-c-reliability-configuration),
  including buffering after `connect`. Heartbeat configuration alone does not schedule probes.
- [Connection callbacks](#registering-lifecycle-callbacks) and [live metrics](#reading-connection-metrics).
- [ClientPool](#clientpool) for selecting a connection to each server address.
- [In-memory transport](#an-in-memory-channel-factory) for synchronous tests
  with one shared switchboard, plus drop and send-error injection.

### Build wiring

There is no `install()` target or CMake package config. Downstream consumption uses
`add_subdirectory`, but SRPC still has top-level build assumptions. This is the
starting configuration, not a tested standalone consumer project. Keep the settings
above `project()` in that position: CMake reads the `import std` gate and the libc++
flag when it detects the C++ toolchain, which happens at your `project()` call,
before SRPC's own copy of these settings runs.

```cmake
cmake_minimum_required(VERSION 3.30)

# Adapted from the top of SRPC's CMakeLists.txt. The import-std gate value
# depends on the CMake version; recheck it there when you update SRPC. With
# a Homebrew LLVM, SRPC also adds its lib directory (-L, -Wl,-rpath) to the
# linker INIT flags; copy that too.
if(CMAKE_VERSION VERSION_GREATER_EQUAL 4.4)
    set(CMAKE_EXPERIMENTAL_CXX_IMPORT_STD
        "f35a9ac6-8463-4d38-8eec-5d6008153e7d")
else()
    set(CMAKE_EXPERIMENTAL_CXX_IMPORT_STD
        "451f2fe2-a8a2-47c3-bc32-94786d8fc91b")
endif()
set(CMAKE_CXX_FLAGS_INIT "-stdlib=libc++")
set(CMAKE_EXE_LINKER_FLAGS_INIT "-stdlib=libc++")
set(CMAKE_SHARED_LINKER_FLAGS_INIT "-stdlib=libc++")

project(demo LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 23)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS ON)
set(CMAKE_CXX_MODULE_STD ON)
add_compile_options($<$<COMPILE_LANGUAGE:CXX>:-stdlib=libc++>)
add_link_options(-stdlib=libc++ -lc++abi)

add_subdirectory(srpc)

add_executable(demo_server demo_server.cc)
target_link_libraries(demo_server srpc)
add_executable(demo_client demo_client.cc)
target_link_libraries(demo_client srpc)
```

Use Clang 22 or newer with libc++, and select it for your own project, for example
with `-DCMAKE_CXX_COMPILER=clang++-22 -DCMAKE_C_COMPILER=clang-22`. SRPC searches
for Clang 22 only for a compiler that is not defined yet. Under `add_subdirectory`
your C++ compiler is already chosen, and SRPC's configure stops with "SRPC requires
Clang 22 or newer" if it is not Clang 22 or newer. The sketch enables only C++, so
unless you also set `CMAKE_C_COMPILER`, SRPC searches for its C compiler
(`clang-22` on `PATH`, or a Clang in a Homebrew `llvm@22` directory) and stops with
the same message if it finds none. The directory-level standard-library settings
must also apply to your consumer. The [build prerequisites](#building-the-c-library) apply to a consumer
build too: configuring requires `cargo`, `bash` and Python 3, and your CMake must
recognize the `import std` gate value that the sketch selects for it. The sketch's
`cmake_minimum_required(VERSION 3.30)` copies SRPC's declared minimum, which does
not ensure that: CMake 3.31.6, for example, recognizes neither value.

Every build of a target that links `srpc` first reruns SRPC's source gate
([what the gates hold](#what-the-gates-hold)). That needs clippy, `rg` and the Cargo
cache warmed as in [building the C++ library](#building-the-c-library): the gate's
offline steps never fetch, so network access during the build does not replace
that cache. The gate's Cargo tests need a hard `RLIMIT_NOFILE` of at least 1401: a
connect test in `rpc/tcp_channel.rs` opens descriptor 1400 and fails, rather than
skips, under a lower hard limit.

The `srpc` target exports its include paths and, as `PUBLIC` compile options,
`SRPC_CXXFLAGS`: `-w -Wreturn-type -MD -MP -DRUSTYCPP_DISABLE_ARC_LOG -DREUSE_FIBER
-O2 -g -fno-omit-frame-pointer -march=native`. Every source file of a target that
links `srpc` compiles with them. Target options follow the configuration's flags
on the compile line, so this `-O2` overrides a Release build's `-O3` in your own
files, and `-w` silences their warnings. Supply the generated header's
`srpc/srpc.hpp` include path as described in
[running the generator](#running-the-generator).

The gate targets are in `ALL` and some paths use `CMAKE_BINARY_DIR`, so an unadjusted
parent project can run gates against the wrong build directory. The module-map rule
has the same problem: it reads `${CMAKE_BINARY_DIR}/CMakeFiles/srpc.dir/CXXModules.json`,
which is not srpc's target directory when SRPC is a subdirectory. SRPC's
`CMakeLists.txt` records that under CMake 4.4.0 a target whose link closure holds
both `srpc` and the rusty-cpp port targets (linking `srpc` brings them in) stops
with "Disagreement of the location of the 'std' module", and that CMake 4.3.4 makes
no such split. SRPC's own module consumers avoid the error with an explicit module
map, and the in-tree `rpcbench` target
shows the recipe: `CXX_SCAN_FOR_MODULES OFF` and `CXX_MODULE_STD OFF` on the target,
the map passed as a source-level `COMPILE_OPTIONS "@<map>"` with `OBJECT_DEPENDS`
on it, and `add_dependencies` on `srpc_battery_modmap`, whose rule runs
`scripts/emit_module_map.py`. Use those settings when adapting this sketch.

Put textual `#include`s before `import std;`. libc++ rejects headers introduced after
the module import. Keep the producer and consumer target flags consistent:
`-march=native` is required for module compatibility, and a build tree cannot be
copied between machines with incompatible CPU features.

C++ and Rust endpoints share the frame and RPC envelope formats. Applications must
also agree on method ids, field order, payload types and native-endian encoding.
The historical cross-language matrix ran C++ and Rust clients, with one and eight
threads each, against both the C++ and the Rust server;
[the recorded results](#historical-rust-and-cross-language-results-2026-08-31) are
measurements of the commit recorded there.

### Migrating from simple-rpc

The IDL is largely familiar, but application code and build wiring change:

| Earlier interface | Current SRPC interface |
| --- | --- |
| `rrr::` | `srpc::`; the shipped convenience alias is `namespace base = srpc;` |
| `sum(a, b, c, &result)` | A request struct and `rusty::Result<Response, srpc::i32>`; service methods are `const` |
| Hand-decoded handlers | The `raw` attribute retains manual decoding and its proxy's pointer-output form; `defer` uses a response reference |
| `bin/rpcgen` | Import the generator from `pylib/simplerpcgen` with Python |
| Legacy service registration | `reg_service_typed(rusty::make_box<T>())` for generated classes |
| Implicit runtime setup | Give clients and servers a `PollThread`; C++ address parameters use `const int8_t*` |
| waf | CMake and Ninja with Clang 22+ and libc++ |

Choose `abstract service` when subclassing. For a concrete generated service, define
its virtual methods out of line, as `tests/benchmark_service.cc` does. The Python
generator can also emit a stub for the legacy `simplerpc` Python bindings, which are
not part of this repository, so the stub cannot be imported; see
[running the generator](#running-the-generator).

---

## 4. C++ API reference

This is a selected C++ declaration reference for the generated `srpc.*` modules.
Native Rust callers should use the [Rust API guide](srpc-book.md#16-rust-api-and-verification)
and `cargo doc`; exported C++ names and native Rust visibility are not interchangeable.

These declarations describe the generated C++ APIs from canonical Rust in
`base/`, `misc/`, `reactor/` and `rpc/`. Check the current sources and generated
modules when a declaration disagrees with the implementation. For behavior, see
[events](#generated-event-apis), [the protocol](#protocol-and-transport-access-from-c),
[clients](#7-c-client-bindings), [servers](#8-c-server-bindings),
[reliability configuration](#10-c-reliability-configuration),
[service generation](#2-service-definition-and-code-generation) and
[error codes](#error-codes).
Every block below is tagged `srpc-no-compile`: these are signatures to read, not fragments
the snippet harness builds.

Names are C++ spellings. Rust `Self::new` becomes `new_` in C++ where `new` is reserved,
which is why you write `Server::new_(...)`. Ownership types come from `rusty`:
`rusty::Arc<T>`, `rusty::Rc<T>`, `rusty::Box<T>`, `rusty::Option<T>` (`rusty::Some(x)`,
`rusty::None`), `rusty::Result<T, E>`, `rusty::Function<Sig>`. A `Box<dyn Trait>` is
`rusty::Box<Trait>`. A crate trait such as `Job` lowers to an abstract class `Job`, which
is the `dyn Job` type, and a namespace `Job_` that holds the trait's dispatch functions.
Membership is the `impls_Job<T>` marker, tested by the `has_Job` concept; for `Job`,
`SinkBase`, `SourceBase`, `SerializablePayload` and the three `Channel*Base` traits,
deriving from the class also satisfies the concept.

A Rust `Vec<T>` is `rusty::Vec<T>`, not `std::vector<T>`, except where an explicit type
mapping keeps the STL spelling: `frame_codec_encode_into` takes `std::vector<uint8_t>&`,
`FrameCursor` is `rusty::io::Cursor<std::vector<uint8_t>>`, and
`RandomGenerator::weighted_select` takes `RandWeightVec`, which is `std::vector<double>`.
`rusty::Vec` does not convert to `std::vector`, so build a `std::vector` for these.

Runtime signatures use C integer types such as `int32_t`, `uint64_t` and
`int8_t`, plus `size_t` for sizes. The `srpc::` integer aliases (`srpc::i8`, `srpc::i16`,
`srpc::i32`, `srpc::i64`, and only those four) exist for the *generated* IDL code, which is
why handler signatures out of `pylib` are spelled `srpc::i32` while `Client::connect` is
spelled `int8_t`. They are the same types.

`srpc.hpp` pulls in most of what follows. Eight modules carry an explicit
"trimmed from consumer umbrella" comment in `srpc.hpp` and must be imported by name if you
need their types: `srpc.circuit_breaker`, `srpc.connection_metrics`, `srpc.epoll_wrapper`,
`srpc.heartbeat`, `srpc.internal_protocol`, `srpc.load_balancer`, `srpc.reconnect_policy`,
`srpc.request_options`. Six of them define types that `srpc.client`'s own API uses:
`CircuitBreakerConfig` and `CircuitState`, `ConnectionMetrics`, `HeartbeatConfig`,
`LoadBalancingStrategy` (in `PoolConfig`), `ReconnectPolicy`, and `RequestOptions` and
`TimeoutType`. `srpc.client` imports those modules without re-exporting them, so code that
names one of these types needs the matching import even after `#include "srpc.hpp"`. ([K137](srpc-book.md#k137)) The commented-out list is hand-maintained: the native-kernel gate pins the
bytes of `srpc.hpp`, but nothing checks which modules it ought to import.
Four more modules are not in the umbrella at all, not even as comments, and also need naming:
`srpc.inmemory_channel` (where `make_inmemory_factory_proxy` below lives),
`srpc.any_message`,
`srpc.serializable_envelope` and `srpc.callback_wrapper`.

### Client

`Client` is always held through an `Arc`, and it is a thin front for a `ClientConnection`
that only exists after a successful `connect`.

```cpp srpc-no-compile
class Client {
    static rusty::Arc<Client> create(rusty::Arc<PollThread> poll_thread);

    // Connection lifecycle. With the default TCP transport `addr` is a numeric
    // IPv4 "a.b.c.d:port" (no host names, no IPv6); anything else returns 22.
    // The bool is recorded but changes nothing; the pool passes true.
    int32_t connect(const int8_t* addr, bool client) const;
    void close() const;
    // Both run the whole ReconnectPolicy schedule on the calling thread,
    // sleeping between attempts. See below.
    int32_t reconnect(OnReconnectCompleteCallbackFn on_complete) const;
    bool try_reconnect_if_needed() const;

    // Issuing requests. write_fn is any callable taking BinaryWriteArchive&.
    template<class F>
    rusty::Result<rusty::Arc<Future>, int32_t>
        request(int32_t rpc_id, const FutureAttr& attr, F write_fn) const;

    template<class F>
    rusty::Result<rusty::Arc<Future>, int32_t>
        request_with_options(int32_t rpc_id, const RequestOptions& options, F write_fn) const;

    template<class F>
    rusty::Result<rusty::Unit, int32_t>
        request_async(int32_t rpc_id, F write_fn, AsyncReplyCallback on_reply) const;

    // State.
    bool connected() const;
    bool has_connection() const;
    ConnectionState connection_state() const;
    bool is_reconnecting() const;
    bool validate_connection() const;
    uint64_t server_instance_id() const;
    // current_time_ms must come from srpc::clientconn_monotonic_ms_now().
    bool is_idle(uint64_t idle_ms, uint64_t current_time_ms) const;

    // The live connection, if any.
    rusty::Option<rusty::Arc<ClientConnection>> connection() const;

    // Pending-request bookkeeping. pending_request_count() is the offline
    // queue's depth, not the number of outstanding futures.
    size_t pending_request_count() const;
    void clear_pending_requests(int32_t error_code) const;
    void handle_free(int64_t xid) const;

    // Configuration. These four are staged on the Client and applied to the
    // new connection at every connect(); they also update a live connection.
    void set_keepalive(const KeepaliveConfig& config) const;
    void set_heartbeat(const HeartbeatConfig& config) const;
    void set_circuit_breaker(const CircuitBreakerConfig& config) const;
    void set_reconnect_policy(const ReconnectPolicy& policy) const;
    // Live connection only, and reset by the next successful connect():
    // call it again after each one.
    void set_buffering_config(const BufferingConfig& config) const;
    // Staged, but the next connect() takes it, even one that fails.
    // A null Box is ignored.
    void set_channel_factory(NullableChannelFactoryProxy factory) const;

    KeepaliveConfig keepalive_config() const;
    HeartbeatConfig heartbeat_config() const;
    CircuitBreakerConfig circuit_breaker_config() const;
    CircuitState circuit_breaker_state() const;

    // Connection-event callbacks. The add_on_* lists belong to the Client and
    // carry over to every connection it creates.
    void add_on_connected(OnConnectedCallbackFn cb) const;
    void add_on_disconnected(OnConnectedCallbackFn cb) const;
    void add_on_reconnecting(OnConnectedCallbackFn cb) const;
    void add_on_reconnected(OnReconnectedCallbackFn cb) const;
    void add_on_error(OnErrorCallbackFn cb) const;
    void clear_connection_callbacks() const;
    // Live connection only, and reset by the next successful connect():
    // call it again after each one.
    void set_on_server_restart(OnServerRestartCallbackFn cb) const;

    // Shared live counters, retained by the Client through close and reconnect.
    const ConnectionMetrics& metrics() const;

    // Exported to C++ but without effect (they are private in Rust):
    void pause() const;                  // does not pause requests or I/O
    void resume() const;
    rusty::String host() const;          // always empty
    void set_timeout(uint64_t v) const;  // not a request timeout
    // Likewise set_client_mode, set_time and set_rpc_id. These setters change
    // only what client_mode(), time(), timeout() and rpc_id() return.
};
```

`request` takes exactly three arguments. A method with no input parameters
still passes an empty lambda,
which is what the generator emits. `connect` and `Server::start` take `const int8_t*`, so
call sites write `reinterpret_cast<const int8_t*>(addr)`. `metrics()` returns a reference
to shared live counters. [C++ client bindings](#7-c-client-bindings) works through the client API.

Every `connect()` builds a new `ClientConnection` and, if the dial succeeds, swaps it in
for the old one. The swap does not close the old connection: with TCP its socket stays
open, and an automatic reconnect it was running keeps dialing the old address and firing
this client's callbacks. Call `close()` before connecting a client to another server
([Rust client chapter](srpc-book.md#creating-a-client-and-connecting)). The four staged
settings and the `add_on_*` callbacks carry over to the new connection.
The channel factory does not: `connect()` takes the staged factory before it dials, so a
failed `connect()` uses it up too, and a later `connect()` with nothing staged installs
TCP. Stage the factory again before each `connect()`. Buffering and the restart callback
start from their defaults on every new connection. Buffering is on by default
(`DisconnectBehavior::QUEUE`, 1000 requests, 30 s TTL). Re-apply `set_buffering_config`
and `set_on_server_restart` after every successful `connect()`; before the first one,
both calls do nothing. ([K58](srpc-book.md#k58)) `reconnect()` keeps the same connection, so it keeps
both settings.

`pause()`, `resume()` and `host()` are private in Rust; generated C++ exports them as
public members. `pause()` sets a flag that only the heartbeat-probe path reads, and nothing
calls that path, so pausing stops neither requests nor I/O. `host()` returns a field that
nothing assigns. Keep the address you passed to `connect()` yourself.

`reconnect()` and `try_reconnect_if_needed()` do all of their work on the calling thread.
`reconnect()` dials once. While the connection's `ReconnectPolicy` allows another retry, it
sleeps the next back-off delay and dials again. It returns on success, when the retries run
out, or when `close()` cancels the attempt; a cancellation takes effect only once the
current sleep ends. The default policy (`ReconnectPolicy::new_()`, which is
also `conservative()`) allows five retries after nominal delays of 1, 2, 4, 8 and 16
seconds, each scaled by a jitter factor between 0.5 and 1.5. That is a nominal 31 s of
sleep (roughly 15 to 47 s after jitter), plus up to the TCP factory's 5-second connect
timeout for each of the six dials.
`aggressive()` sets `max_retries` to 0, which means unlimited, so against a peer that stays
down the call keeps retrying until `close()` cancels it. With `auto_reconnect` false it
makes a single attempt. The `on_reconnecting`, `on_connected` and `on_reconnected` callbacks
and `on_complete` run on the same thread.

`reconnect()` returns 0 on success. It returns 16 when another attempt is already running,
including a call from that attempt's `on_reconnecting` or `on_error` callbacks. It returns
22 when no address is remembered or the connection is not in `NEW`, `DISCONNECTED` or
`FAILED`, so it returns 22 while still connected. `Client::reconnect` returns 107 when the
client has no connection. It returns 125 when `close()` cancels the attempt, or when an
`on_connected` or `on_reconnected` callback closes the connection the attempt just
established; `on_complete` runs last and cannot change the result.
Otherwise it returns the last attempt's error. `try_reconnect_if_needed()`
returns `true` at once when connected. In `FAILED` or `DISCONNECTED` it calls
`reconnect()` and reports whether that returned 0; in any other state it returns `false`.
Do not call either from a poll thread, which is where reply callbacks run, or from a
connection callback: the thread stays blocked for the whole schedule. The automatic
reconnect that follows a transport failure, when `auto_reconnect` is set, runs on a
thread of its own.

### ClientConnection

Reached with `client->connection()`, which returns an `Option`. This is where the live
state is.

```cpp srpc-no-compile
class ClientConnection {
    const ConnectionMetrics& metrics() const; // the same counters as Client::metrics()

    bool connected() const;
    ConnectionState connection_state() const;
    bool is_closed() const;
    bool is_reconnecting() const;
    rusty::String host() const;           // always empty, as on Client
    uint64_t server_instance_id() const;

    size_t pending_future_count() const;  // outstanding Futures
    size_t pending_request_count() const; // offline queue depth
    size_t replay_pending_requests() const; // see below

    // Private in Rust. A positive timeout (microseconds) waits for the
    // channel to admit the frame and needs a running fiber; see below.
    template<class F>
    rusty::Result<rusty::Arc<Future>, int32_t>
        request_with_admission(int32_t rpc_id, const FutureAttr& attr,
                               uint64_t admission_timeout_us, F write_fn) const;

    // Activity times are srpc::clientconn_monotonic_ms_now() milliseconds.
    uint64_t last_activity_time() const;
    void update_last_activity(uint64_t current_time_ms) const;
    bool is_idle(uint64_t idle_ms, uint64_t current_time_ms) const;

    ReconnectPolicy reconnect_policy() const;
    BufferingConfig buffering_config() const;
    CircuitState circuit_breaker_state() const;
};
```

`replay_pending_requests()` sends unexpired queued bodies through the active channel
and returns the number sent. Successful reconnect invokes it automatically. Keepalive
settings reach the socket through the channel's `set_keepalive`; see [Channel layer](#channel-layer).

`request_with_admission` is private in Rust; generated C++ exports it as a public member
template, and `Client` has no counterpart. With `admission_timeout_us` 0 it makes one
attempt, as `request` does, and any send failure, `WouldBlock` included, returns `Err(5)`.
With a positive timeout it serializes the request once and offers the frame to the channel.
While the channel refuses it with `ChannelError::WouldBlock`, as a TCP connection does while
its outbound buffer holds its high-water amount (4 MiB by default), the call puts the
calling fiber to sleep for 1 ms, or for what remains of the timeout if that is less, and
offers the same bytes again, until an attempt finds the timeout used up. Only `WouldBlock`
is retried: a frame the channel has accepted is never sent again, and any other channel
error ends the wait. In this form only failures before
the request is published return `Err`: 22 when no fiber is running, 16 when the circuit
breaker rejects it, and 107 when the connection is down or its channel is closed. This form
never uses the offline queue, so it returns 107 while disconnected even with buffering on. Once
the request is published the call returns `Ok`, and the future carries the outcome: the
reply, 11 when the channel still refuses the frame at the timeout, 5 for any other channel
error, or 107 when the connection closes during the wait. A future that gets 11 or 5 is
complete before the call returns, and its `FutureAttr` callback has already run on the
calling fiber. ([K49](srpc-book.md#k49)) The pauses are fiber sleeps, so the wait advances only while
something drains the fiber's reactor, as a poll thread's driver does; a fiber on the disk reactor or
on a `Reactor::new_()` reactor never wakes from them. ([K81](srpc-book.md#k81)) Keep the `Arc` that
`client->connection()` returned alive for the whole call.

The connection stamps its activity time with `srpc::clientconn_monotonic_ms_now()`,
SRPC's monotonic millisecond clock, when it connects and on every request sent or reply
received. `is_idle` returns `false` before the first stamp. After that it computes
`current_time_ms - last_activity_time()` in unsigned arithmetic and compares the result
with `idle_ms`, so `current_time_ms` must come from the same clock. A wall-clock reading
makes every connection look idle. A reading older than the latest stamp wraps the
subtraction, which also reports idle; a Rust build with overflow checks panics instead.
The pool's idle sweeps close the clients `is_idle` reports, apart from the
`min_connections` each address keeps. ([K43](srpc-book.md#k43))

### Future

```cpp srpc-no-compile
class Future {
    static rusty::Arc<Future> create(int64_t xid, FutureAttr attr); // attr by value

    bool ready() const;
    void wait() const;              // uses the default one-second timeout
    void timed_wait(double sec) const;
    bool wait_with_options() const; // uses this future's RequestOptions
    bool timed_out() const;

    int32_t get_error_code() const;               // also waits
    rusty::MutexGuard<ReplyBuffer> get_reply() const; // also waits
    int64_t get_xid() const;

    RequestOptions get_options() const;
    void set_options(const RequestOptions& opts) const;
    TimeoutType get_timeout_type() const;
    uint16_t get_retry_count() const;
    bool should_retry() const;

    bool add_completion_callback(rusty::Function<void()> callback) const;

    static void safe_release(rusty::Arc<Future> fu); // consumes and releases one Arc owner
};
```

Each blocking `wait()` uses a default one-second budget. `get_error_code()` and
`get_reply()` also wait while the future is pending. C++ additionally exports
`timed_wait(seconds)`; `wait_with_options()` uses a nonzero
`RequestOptions::timeout_ms` and falls back to the default otherwise. These methods
block the OS thread. They do not yield an SRPC fiber.

Expiry sets error `110` and marks the future timed out for good: every later wait
on it, `wait_with_options()` with a larger budget included, returns at once. Expiry
does not remove the pending request. A late reply can
replace the stored error and body without making that timed-out future ready.
Treat a reported timeout as that wait's outcome rather than expecting later
inspection to recover normal success. The [Rust timeout discussion](srpc-book.md#timeouts-and-retries)
separates wait budgets from attempt deadlines and retries.

Until a late reply or the connection's teardown removes it, the timed-out request also
still counts in `pending_future_count()` and in `metrics().in_flight_requests()`, which
`LEAST_CONNECTIONS` reads. After abandoning a request, call
`client->handle_free(fu->get_xid())`. That removes the entry and releases its in-flight
count, but the request still counts as sent and not completed in the success rate that
the pool's health check reads. ([K47](srpc-book.md#k47))

`get_reply()` hands back a `MutexGuard<ReplyBuffer>`. Keep the guard alive for the
whole decode and release it before callbacks or waits that need the same reply lock.

`FutureAttr` carries one field, a completion callback, and default-constructs to empty. The
generated proxy passes a default-constructed one.

### ClientPool

```cpp srpc-no-compile
class ClientPool {
    static ClientPool new_(rusty::Option<rusty::Arc<PollThread>> poll_thread,
                           PoolConfig config);

    rusty::Option<rusty::Arc<Client>> get_client(std::string_view addr) const;

    void set_pool_config(PoolConfig config) const;
    PoolConfig pool_config() const;

    size_t total_client_count() const;
    size_t address_count() const;
    size_t get_healthy_client_count(std::string_view addr) const;

    size_t remove_unhealthy_clients(std::string_view addr) const;
    size_t remove_all_unhealthy() const;
    // current_time_ms must come from srpc::clientconn_monotonic_ms_now().
    size_t close_idle_clients(std::string_view addr, uint64_t current_time_ms) const;
    size_t close_all_idle(uint64_t current_time_ms) const;

    bool is_client_healthy(const rusty::Arc<Client>& client) const;
};
```

The factory asserts `min_connections > 0` and `max_connections >= min_connections`, and
creates its own `PollThread` when handed `rusty::None`. Destroying the pool closes every
cached client and then shuts down the pool's `PollThread` and joins it, whether the pool
created that worker or you passed it in with `rusty::Some`. Do not hand the pool a worker
that a `Server` or other clients still use.

`get_client(addr)` holds the pool's client-cache lock for its whole run. Other
`get_client` calls, for any address, and the counts, the removals, the idle sweeps and
the destructor wait for that lock; only `pool_config()`, `set_pool_config()` and
`is_client_healthy()`, which take the separate configuration lock, do not. The first
request for an address dials `min_connections` clients, each with a synchronous
`Client::connect`, and returns one picked at random, or `rusty::None` if any dial fails.
The pool never grows an address past `min_connections`; only the factory's assertion
reads `max_connections`. Later requests start at the strategy's pick and return the first
client that is connected and healthy. A client in `FAILED` or `DISCONNECTED` state gets
`try_reconnect_if_needed()`, which runs the whole reconnect schedule described under
[Client](#client) with the cache lock held. If no client is
usable, the pool closes them all, dials `min_connections` new ones and picks one at
random, whatever the strategy. Keep `get_client` off poll threads and latency-sensitive
paths.

A client is healthy when health checking is disabled, or when it is connected and has
either sent fewer than `min_requests_for_health` requests or completed at least
`unhealthy_threshold_percent` of those it sent (`requests_completed * 100 /
requests_sent`). `PoolConfig::defaults()` uses 10 requests, 50% and the `RANDOM`
strategy. Every request that has not completed counts against the client, whether it is
still in flight, failed, timed out or was abandoned. `remove_unhealthy_clients`,
`remove_all_unhealthy` and both idle sweeps keep at least `min_connections` clients per
address. Because the pool dials exactly `min_connections` clients for an address, they
close nothing unless `set_pool_config()` has lowered `min_connections` since that
address was dialed. The idle sweeps also do nothing when `idle_timeout_ms` is 0. Pass the sweeps
`srpc::clientconn_monotonic_ms_now()`, for example
`pool.close_all_idle(srpc::clientconn_monotonic_ms_now())`; see
[ClientConnection](#clientconnection) for why another clock closes active clients.

`LEAST_CONNECTIONS` reads the live `metrics().in_flight_requests()` counter. No code path
records latency samples, so `avg_latency_us()` stays 0 and `LEAST_LATENCY` sends every
pick to one client: index 0 while no client has completed a request, then the first
client in cache order that has completed any. ([K57](srpc-book.md#k57)) Do not feed samples through
`metrics().record_request_completed_with_latency(...)` on a live client. That call also
counts a completion and releases an in-flight slot, both of which the reply path has
already done, so the success rate and the in-flight count go wrong. See
[reliability configuration](#10-c-reliability-configuration) and
[performance](#12-c-performance-and-historical-measurements).

### Server

`Server` is used by value, not through an `Arc`.

```cpp srpc-no-compile
class Server {
    // With rusty::None the server creates a PollThread of its own.
    static Server new_(rusty::Option<rusty::Arc<PollThread>> poll_thread);

    // Registration. reg_service_typed is the one you want for a generated service.
    template<class T> void reg_service_typed(rusty::Box<T> svc);
    void reg_service(rusty::Box<Service> svc);
    void reg_service_proxy(ServiceProxy proxy);
    int32_t reg_rpc(int32_t rpc_id, size_t svc_index);
    int32_t reg_fast_rpc(int32_t rpc_id, size_t svc_index);
    void unreg(int32_t rpc_id);

    // Transport. Call set_channel_factory before start() to override TCP.
    void set_channel_factory(NullableChannelFactoryProxy factory);
    bool is_channel_factory_bound() const;

    // 0 on success, -1 on failure. With TCP, bind_addr is a numeric IPv4 "a.b.c.d:port".
    int32_t start(const int8_t* bind_addr);
    // -1 before a successful start(), or if the bound address cannot be parsed.
    int32_t get_bound_port() const;
    // The bind string exactly as passed to start(); panics unless the last
    // start() succeeded.
    rusty::String addr() const;

    // Shutdown. kDefaultDrainTimeoutMs is 30000.
    void stop_accepting();
    bool drain(uint64_t timeout_ms) const;
    void graceful_shutdown(uint64_t drain_timeout_ms);
    void do_shutdown() const;
    void wait_for_shutdown() const;
    void add_shutdown_hook(ShutdownHook hook) const;
    ShutdownPhase phase() const;

    // Bookkeeping. increment_pending() and decrement_pending() adjust the pending
    // count by hand for work the server cannot see; the calls must balance.
    int32_t pending_request_count() const;
    void increment_pending() const;
    void decrement_pending() const;
    size_t service_count() const;
    uint64_t instance_id() const;
    void set_drop_heartbeat_replies(bool drop_replies) const;
    bool drop_heartbeat_replies() const;

    template<class F> void for_each_service(F callback) const; // panics unless the last start() succeeded
};
```

Generated service classes have **no base class**. Register one with
`reg_service_typed(rusty::make_box<MyService>())`; the adapter that wraps it is
`ServiceBoxShim<T>`. `reg_service` takes a `Box<dyn Service>` and is not what you want for a
generated class. There is no `add_service` and no `stop()`. `reg_rpc` and `reg_fast_rpc`
return 17 for an ID that is already registered, but the three `reg_service*` calls drop the
result of the service's `__reg_to__` and store the service anyway, so a collision is not
reported to the caller; see [Registration collisions](#registration-collisions).

`start()` freezes the pending registrations into an immutable `RpcServiceContext`,
auto-installs a `TcpFactory` if none is bound, creates and wires the listener, and binds.
Registrations made after `start()` do not reach the running listener. `start()` has no
already-started guard; [Server lifecycle](#lifecycle-and-replies) describes what a second
call does. Because `addr()` echoes the bind string,
use `get_bound_port()` to learn the port after binding to port 0.

`graceful_shutdown(ms)` calls `stop_accepting()`, then `drain(ms)`, ignores whether the
drain finished, sets `CLOSING`, runs every shutdown hook, calls `do_shutdown()` and sets
`STOPPED`. Called on a running server, it moves through
`RUNNING -> STOP_ACCEPTING -> DRAINING -> CLOSING -> STOPPED`
(`ShutdownPhase`, with `shutdown_phase_to_string`). The individual calls do not guard
against being repeated or called out of order. ([K26](srpc-book.md#k26))

- `stop_accepting()` acts only in `RUNNING`. It is the only call that closes the listener
  before the `Server` is destroyed; `graceful_shutdown()` closes it by calling
  `stop_accepting()`.
- `drain()` called in `RUNNING` moves straight to `DRAINING` and leaves the listener open,
  so new connections are still accepted and served. A later `stop_accepting()` then does
  nothing, and the listener stays open until the `Server` is destroyed. Call
  `stop_accepting()` first.
- `drain()` waits only when the phase is `RUNNING` or `STOP_ACCEPTING`. A second
  `drain()`, or the drain inside `graceful_shutdown()` after your own timed-out drain,
  returns at once and only reports whether the pending count is zero, so the hooks can
  run while requests are still in flight.
- Each `graceful_shutdown()` call runs the whole hook list again. Destroying the `Server`
  runs no hooks.

`drain()` polls the pending count in 1 ms sleeps on the calling thread.
[Server lifecycle](#lifecycle-and-replies) covers teardown order and which thread runs
these calls. Destroying the `Server` closes already-accepted connections.

### Service and dispatch

```cpp srpc-no-compile
// The interface the server dispatches through. Generated service classes do not
// derive from it: reg_service_typed wraps one in ServiceBoxShim<T>, which does.
class Service {
    virtual int32_t __reg_to__(Server& server, size_t svc_index) = 0;
    virtual void __dispatch__(int32_t rpc_id, rusty::Box<Request> req,
                                   WeakServerConnection sconn) const = 0;
};

// One in-flight request. `src` is the cursor over the argument bytes.
struct Request {
    rusty::Vec<uint8_t> body;
    BufferSource src;
    int64_t xid;
    // Attached by dispatch right after it reads the xid. Counts this request in
    // Server::pending_request_count() until the Request is destroyed.
    rusty::Option<rusty::Box<PendingRequestGuard>> pending_guard;

    // Dispatch's attach step: if no guard is attached and `counter` is not
    // null, increments it and stores the guard that decrements it.
    void attach_pending_guard(const rusty::Arc<rusty::sync::atomic::AtomicI32>& counter);
};
```

Because the guard lives inside the `Request`, a `raw` or `defer` handler that keeps its
`rusty::Box<Request>` (or its `DeferredReply`) alive keeps that request counted, and
`drain()` keeps waiting for it until its timeout.

`Service` also declares a virtual `noexcept(false)` destructor and protected
constructors and assignments. `srpc.server` further exports `impls_Service`,
`has_Service`, a `Service_` namespace of forwarders and the `ServiceAdapter`,
`ServiceAdapterRef` and `ServiceAdapterRefMut` templates. They are the emitter's
trait-dispatch plumbing, not API to call; register services as [Server](#server)
describes.

The generated `<Svc>Service` class
declares the handlers you implement. Their shape depends on the dispatch attribute in the `.rpc` file; the
grammar accepts six (`prefix`, `fast`, `raw`, `fiber`, `defer`, `async`) plus the unattributed
default. [Service definitions](#2-service-definition-and-code-generation) explains what each one costs.

| Attribute | Generated handler signature |
| --- | --- |
| *(none)* | `rusty::Result<Rpc<M>Response, srpc::i32> m(const Rpc<M>Request&) const` |
| `fast` / `prefix` | same, but registered with `reg_fast_rpc` and dispatched inline on the poll thread |
| `defer` | `void m(const Rpc<M>Request&, Rpc<M>Response& resp, srpc::DeferredReply defer) const` |
| `fiber` | same as *(none)*, but the wrapper calls it inside a `Fiber::create_run`; see the extra fiber cost in [dispatch modes](#choosing-how-each-method-is-dispatched) |
| `async` | `rusty::Task<rusty::Result<Rpc<M>Response, srpc::i32>> m(const Rpc<M>Request&) const` |
| `raw` | `void m(rusty::Box<srpc::Request>, srpc::WeakServerConnection) const` |

The `Rpc<M>Request` / `Rpc<M>Response` structs are **members** of `<Svc>Service` and are
re-exported into `<Svc>Proxy` with `using`. Pointer out-parameters survive only on a `raw`
method's proxy.

### DeferredReply

```cpp srpc-no-compile
class DeferredReply {
    void reply();                   // send the filled-in response
    void reply_error(int32_t code); // send a header-only error reply
};
```

The handle sends at most one reply. `reply()` and `reply_error()` use the same one-shot
slot, so after either one, any further call to either is logged at WARN and ignored. The
slot is used up even when the connection has already gone; that reply is dropped.
Dropping the handle without replying runs its cleanup callback and sends nothing, so the
caller never gets a reply; its call ends at its own timeout or when the connection
closes. ([K29](srpc-book.md#k29)) The handle owns the
`Request`, so the request and its count in `pending_request_count()` live until the handle
is destroyed, even after it has replied. There is also a `run_async` taking a callable,
but it offloads nothing: the body invokes the callable on the calling thread and
returns 0. [Reply lifecycle](#lifecycle-and-replies) has the rest.

### Reactor

The canonical Rust runtime uses `thread_local!` storage. The transpiler maps it to
C++ thread-local storage; native Rust tests exercise the same reactor ownership
rules. Both accessors below return thread-confined `Rc` handles.

```cpp srpc-no-compile
class Reactor {
    static rusty::Rc<Reactor> get_reactor();
    static rusty::Rc<Reactor> get_disk_reactor();

    rusty::Rc<Fiber> create_run_fiber(rusty::Function<void()> func) const;
    void continue_fiber(const rusty::Rc<Fiber>& fiber) const;
    void register_fiber(const rusty::Rc<Fiber>& fiber) const;
    void recycle(rusty::Rc<Fiber>& fiber) const;

    void run_loop(bool infinite, bool do_check_timeout) const;
    void prune_finished_events() const;
    void display_waiting_ev() const;

    size_t register_stackless_poller(rusty::Function<bool(rusty::Context&)> poller) const;
    void enqueue_stackless_task(size_t idx) const;
    bool process_stackless_tasks() const;
};
```

`run_loop` takes two booleans, not one. It asserts that it is running on the thread the
reactor was created on. On a `PollThread`'s worker thread, until its driver stops, the
reactor `get_reactor()` returns is the one the driver drains, and there `run_loop` makes one pass
whatever `infinite` says; a pass that found work asks the driver for another turn, which
the driver takes after yielding to its Lion runtime. The exception is the driver's last
poll after `shutdown()`, where it repeats passes itself, without yielding, until one
finds nothing ready. On a reactor no driver drains (on a thread with no `PollThread`,
the disk reactor, or one built with `Reactor::new_()`), `run_loop(false, true)` repeats
its passes until one finds nothing ready.

`create_run_fiber` runs the new fiber at once, until its first suspension or its end, so
a fiber that never suspends has finished when the call returns; `Fiber::create_run` does
the same on the calling thread's reactor. On a reactor no driver drains, the call then
runs `run_loop(false, true)` once before it returns, so it can also resume other fibers
whose events are ready (including ones readied during that loop), serve expired
deadlines and poll stackless tasks, all inside the call. On the reactor a `PollThread`'s
driver drains, it runs no loop: what the new fiber made ready is served by a later
`run_loop` pass of the driver, and a call made outside the driver, such as a server's
reader task starting a handler fiber, wakes the driver.

`display_waiting_ev` logs, at INFO, the lengths of `waiting_events_` and
`composite_events_`. Those queues hold only waits taken off the event's owner thread, so
it normally logs zeros while fibers are parked. The exported template
`event_wake_report<WakeDomain>()` returns an `EventWakeReport` with the calling thread's
wake state: `ready_queued`, `live_deadlines`, `deadline_entries`, `composite_children`,
`parent_links` and `armed_pings`. Its type parameter is a tag the counters do not use;
the generated code spells such a tag `rusty::Unit`, an alias of `std::tuple<>`, so
`srpc::event_wake_report<std::tuple<>>()` works.

### Fiber and this_fiber

```cpp srpc-no-compile
class Fiber {
    template<class F> static rusty::Rc<Fiber> create_run(F func);
    static rusty::Option<rusty::Rc<Fiber>> current_fiber();
    static void sleep(uint64_t microseconds);

    void run() const;
    void yield_() const;
    void continue_() const;
    bool finished() const;
};

namespace this_fiber {
    uint64_t get_id();                         // 0 outside fiber context
    rusty::Option<rusty::Rc<Fiber>> current();
    bool in_fiber_context();
    void yield();                              // no-op outside a fiber
    void sleep_us(uint64_t microseconds);
    void sleep_ms(uint64_t milliseconds);
    void sleep_s(uint64_t seconds);
    void sleep_until_us(uint64_t abs_time_us); // past deadlines return at once
}
```

`sleep_until_us` compares its deadline with `srpc::Time::now(true)`, which reads
`CLOCK_MONOTONIC` in microseconds; build deadlines from that. A wall-clock value, from
`std::chrono::system_clock` or from `Time::now(false)` (a coarse clock counted from the
Unix epoch), lies decades ahead, and the fiber effectively never wakes
([Rust fiber API](srpc-book.md#the-fiber-api)).

Fibers are stackful. Every fiber stack is `kDefaultStackBytes`, a fixed 1 MiB; no API or
build option changes it. The stack is `mmap`'d with one extra page below it,
`mprotect`ed `PROT_NONE` as a guard, and switched by
`reactor/fiber_context_{x86_64,aarch64}.S`. An overrun is trapped only when it touches
that one guard page: deep recursion then faults with SIGSEGV, which by default kills the
process, but a single frame larger than a page, such as one with a big local array, is not
guaranteed to touch it. Keep large buffers on the heap. The field order of
`srpc_fiber_ctx` in `reactor/srpc_fiber.h` *is* the ABI contract with that assembly.

### Events

There is no `Event` base class in the C++ surface and no `create_sp_event<T>` template.
Events are concrete types built by **named free functions**, and the methods are lowercase.

```cpp srpc-no-compile
rusty::Arc<IntEvent> create_sp_int_event(int32_t target);
rusty::Arc<TimeoutEvent> create_sp_timeout_event(uint64_t wait_us);
rusty::Arc<NeverEvent> create_sp_never_event();
rusty::Arc<WaitAny> create_sp_waitany(rusty::Arc<EventPollable> a,
                                      rusty::Arc<EventPollable> b);
rusty::Arc<WaitAll> create_sp_waitall();
rusty::Arc<WaitAll> create_sp_waitall_from(const rusty::Vec<rusty::Arc<EventPollable>>& evs);
template<class T> rusty::Arc<BoxEvent<T>> create_sp_box_event();

// The N-of-M primitive lives in global namespace ::janus, not in srpc.
namespace janus {
    rusty::Arc<QuorumEvent> create_sp_quorum_event(int32_t n_total, int32_t quorum);
}
```

The common surface, from the `EventPollable` interface plus each type's own methods:

```cpp srpc-no-compile
bool test() const;
bool is_ready() const;
uint64_t wakeup_time() const;
bool prunable() const;
void set_prunable(bool v) const;

// Status is reachable two ways: the EventPollable methods, and the public field
// they read through.
EventStatus status() const;                 // == status_.get()
void set_status(EventStatus s) const;       // == status_.set(s)
rusty::Cell<EventStatus> status_;     // public field on every concrete event

// IntEvent, BoxEvent, WaitAny, WaitAll, TimeoutEvent, QuorumEvent
void wait() const;
// IntEvent, BoxEvent, NeverEvent, WaitAny, WaitAll, QuorumEvent (not TimeoutEvent)
void wait_timeout(uint64_t timeout_us) const;

int32_t IntEvent::get() const;
int32_t IntEvent::set(int32_t n) const;
template<class T> T BoxEvent<T>::get() const;
template<class T> void BoxEvent<T>::set(const T& c) const;
template<class T> void BoxEvent<T>::clear() const;
void WaitAll::add_event(rusty::Arc<EventPollable> ev) const;

void janus::QuorumEvent::vote_yes() const;
void janus::QuorumEvent::vote_no() const;
bool janus::QuorumEvent::yes() const;
bool janus::QuorumEvent::no() const;
void janus::QuorumEvent::add_xid(uint16_t site, int64_t xid) const;
void janus::QuorumEvent::remove_xid(uint16_t site) const;
void janus::QuorumEvent::finalize(uint64_t timeout, QuorumFinalizeFn f) const;
```

`TimeoutEvent::wait()` waits until the deadline the event fixed at creation, `wait_us`
after `create_sp_timeout_event`, and there is no
`TimeoutEvent::wait_timeout`; `NeverEvent` has only `wait_timeout`. `wait_timeout`
returns nothing, and a timeout of 0 means no deadline. After a timed wait resumes,
`status()` is `EventStatus::TIMEOUT` if the deadline passed while the event was still not
ready, and `EventStatus::DONE` if the event became ready. `wakeup_time()` returns the
`Time::now(true)` deadline of the most recent wait that suspended on the event, and 0 when
that wait was untimed or no wait has suspended on it. A `TimeoutEvent`'s own deadline,
fixed at creation, is its public field `wakeup_time_`.

There is no `WaitN` or `NEvent`; `QuorumEvent` is the N-of-M primitive. The `::janus`
placement is a hard ABI contract. `srpc::QuorumEvent` and `srpc::janus::QuorumEvent` mangle
differently and are not substitutes.

`FiberPromise<T>` / `FiberFuture<T>` in `srpc.future` wrap a `BoxEvent<T>`:
`make_promise<T>()` returns the pair, `make_ready_future<T>(value)` returns a satisfied one,
and `FiberFuture<T>::wait_for(timeout_us)` treats a zero timeout as "wait forever".

### PollThread

```cpp srpc-no-compile
class PollThread {
    static rusty::Arc<PollThread> create(); // spawns exactly one OS thread

    void add_proxy(PollableProxy poll) const;
    void remove_fd(int32_t fd) const;
    void request_close(int32_t fd) const;
    void update_mode(int32_t fd, int32_t new_mode) const;
    void add(rusty::Arc<Job> job) const;
    bool is_current_thread() const;
    int32_t get_remove_count() const;
    void shutdown() const;          // idempotent; skips self-join
    ~PollThread() noexcept(false);  // calls shutdown()
};
```

`PollableProxy` is `rusty::Box<PollableBase>` from `srpc.pollable_proxy`.

Registration, removal, close, mode-update and job methods post commands through
an mpsc channel to the poll thread. They return before its driver applies the command.
If the send fails, `update_mode` logs
`PollThread::update_mode: send failed! Channel disconnected?` at ERROR;
the other methods discard that failure.
`get_remove_count()` reads an atomic count of accepted `remove_fd` commands. It includes
unregistered descriptors and excludes commands rejected after shutdown.
`is_current_thread()` is true only on this worker's own thread while its runtime accepts
work: in the driver, a job, a fiber the driver resumes, or one of the runtime's tasks.
Use it to decide whether runtime-bound state, such as a `spawn_local` task, can be created
in place or must go through `add(job)`. Destroying the last handle runs `shutdown()`,
which joins the worker unless it runs on that worker.

### Channel layer

`rpc/channel.rs` is the transport facade. TCP (`srpc.tcp_channel`) and in-memory
(`srpc.inmemory_channel`) implement it; `FiberChannel` is not an implementation but an
adapter that turns callback delivery into a fiber-blocking `recv_frame()`.

```cpp srpc-no-compile
enum class ChannelError {
    None = 0, WouldBlock, ConnectionRefused, ConnectionReset, Timeout,
    AddressInUse, AddressInvalid, PermissionDenied, TooManyOpenFiles, Internal,
};
std::string_view channel_error_to_string(ChannelError error);

struct ChannelFrame { const uint8_t* payload; size_t size; };

class ChannelConnectionBase {
    virtual ChannelError send_frame(const ChannelFrame& frame) const = 0;
    virtual void flush() const = 0;
    virtual void close() const = 0;
    virtual bool is_closed() const = 0;
    virtual rusty::String peer_address() const = 0;
    virtual bool set_keepalive(bool enabled, int32_t idle_sec, int32_t interval_sec,
                               int32_t count) const { return false; }
    virtual void set_on_frame(OnFrameCallback cb) = 0;
    virtual void set_on_closed(OnClosedCallback cb) = 0;
    virtual void set_on_error(OnErrorCallback cb) = 0;
};

class ChannelListenerBase {
    virtual ChannelError listen(std::string_view address) = 0;
    virtual void close() = 0;
    virtual bool is_closed() const = 0;
    virtual rusty::String local_address() const = 0;
    virtual void set_on_accept(OnAcceptCallback cb) = 0;
    virtual void set_on_error(OnErrorCallback cb) = 0;
};

struct ConnectResult {
    rusty::Option<ChannelConnectionProxy> connection;
    ChannelError error;
};

class ChannelFactoryBase {
    virtual ConnectResult connect(std::string_view address) = 0;
    virtual rusty::Option<ChannelListenerProxy> make_listener() = 0;
    virtual rusty::String backend_name() const = 0;
};
```

`set_keepalive` is the one connection virtual with a default, which returns `false`
(unsupported). `Client` applies its `KeepaliveConfig` through it when it binds a
connection and again on `Client::set_keepalive`, and ignores the result, so on a
transport that does not override it keepalive settings silently do nothing. The TCP
connection overrides it: disabling clears `SO_KEEPALIVE`; enabling sets `SO_KEEPALIVE`
and then tries all of `TCP_KEEPIDLE`, `TCP_KEEPINTVL` and `TCP_KEEPCNT`, returning
`false` if any of them fails or the socket is closed. The in-memory transport keeps the
default.

`FiberChannel::new_(proxy)` leaves the connection's callbacks unbound; call
`bind_callbacks()` before the first `recv_frame()`, or no frame or close ever reaches it.
`recv_frame()` suspends the calling fiber until a frame arrives or the channel closes,
and returns an empty `rusty::Option` only after the queue has drained and the channel
has closed. Only one fiber may receive at a time. Each frame is copied into an
`OwnedFrame` on an unbounded queue, `on_error` reports are ignored (a fatal error also
arrives as a close), and
destroying the wrapper detaches all three callbacks.

The handle typedefs are `ChannelConnectionProxy`, `ChannelListenerProxy` and
`ChannelFactoryProxy`: `rusty::Box<ChannelConnectionBase>`,
`rusty::Box<ChannelListenerBase>` and `rusty::Box<ChannelFactoryBase>`.
`NullableChannelConnectionProxy` and `NullableChannelFactoryProxy` are the same `Box`
types, with a null `Box` meaning absent: `OnAcceptCallback` receives the former, and
`set_channel_factory` takes the latter and ignores a null one. `ConnectResult::connection`
and `make_listener()` use `rusty::Option` instead.

To install a non-default transport, build the factory and pass it to
`set_channel_factory` *before* `connect` / `start`:
`make_tcp_factory_proxy(rusty::Arc<TcpFactory>)` or
`make_inmemory_factory_proxy(rusty::Arc<InMemoryFactory>)`.
The latter needs `import srpc.inmemory_channel;`, which the umbrella does not supply.
`Client::connect` consumes the staged factory; a later `connect` with nothing staged
installs a default TCP factory again.

A `TcpFactory` dials on the thread that calls its `connect`: a non-blocking `connect(2)`,
then one `poll(2)` wait for `POLLOUT` of up to its connect timeout, 5000 ms by default.
`Client::connect` therefore blocks its caller for up to that long; called from a handler, fiber or job on a
`PollThread`, it stalls every connection on that worker. `set_connect_timeout_ms(int32_t)`
is non-const and an `Arc`'s `->` gives only `const` access, so set the timeout on the factory
value before wrapping it. With `poll` and `client` as in
[Creating a client and connecting](#creating-a-client-and-connecting), in a file that
also includes `<rusty/arc.hpp>` before `srpc.hpp`:

```cpp srpc-no-compile
auto tcp = srpc::TcpFactory::new_(poll.clone()); // the client's own PollThread
tcp.set_connect_timeout_ms(2000);
client->set_channel_factory(srpc::make_tcp_factory_proxy(
    rusty::Arc<srpc::TcpFactory>::new_(std::move(tcp))));
int32_t error = client->connect(
    reinterpret_cast<const int8_t*>("127.0.0.1:8848"), true);
```

`Client::connect` reports a connect timeout as 107, not 110, and a self-connect (the
socket's local endpoint equals the target) as 111. `EHOSTUNREACH`, `ENETUNREACH` and
`EADDRNOTAVAIL` become `AddressInvalid`, so 22. With a timeout of 0 or less, every
connect that does not complete at once fails with 107. A signal handled by the dialing
thread during the wait fails the dial with 107; the
[Rust client chapter](srpc-book.md#creating-a-client-and-connecting) describes it.

### Framing and wire format

```cpp srpc-no-compile
// srpc.frame_codec
constexpr size_t kFrameHeaderSize = 4;
constexpr int32_t kMaxFramePayloadSize = 64 * 1024 * 1024;

enum class FrameDecodeStatus { NeedMoreBytes = 0, Complete = 1, Malformed = 2 };

// srpc.internal_protocol (not in the srpc.hpp umbrella)
constexpr int32_t kInternalHeartbeatRpcId = INT32_MIN;
constexpr uint32_t kResponseHeaderExtFlag = 0x80000000;
constexpr uint32_t kResponseSizeMask = 0x7fffffff;

bool response_has_extended_header(int32_t encoded_size);
int32_t response_payload_size(int32_t encoded_size);
int32_t encode_response_size(int32_t payload_size, bool extended_header);
```

The header is 4 bytes, **native-endian**: bit 31 is the extended-header flag, bits 0 through 30 the
payload size. A request body is `v64 xid` (a varint of 1 through 9 bytes) then `i32 rpc_id` (fixed four
bytes) then the arguments. A reply body is `v64 xid`, `v32 error_code`,
`v64 server_instance_id`, then the payload. The [Rust protocol chapter](srpc-book.md#7-rpc-protocol) walks the format byte by byte,
including why the extended flag is vestigial.

### Serialization

There is no `Marshal` class. Serialization goes through two free-function dispatchers over
an archive:

```cpp srpc-no-compile
// The two dispatchers the generated code calls. deserialize returns without
// reading anything while ar.failed() is true.
template<class T> void srpc::Serialize_::serialize(const T& value, BinaryWriteArchive& ar);
template<class T> void srpc::Deserialize_::deserialize(T& value, BinaryReadArchive& ar);

// Archives hold a type-erased proxy over a sink or source.
struct BinaryWriteArchive { SinkProxy sink_; };
struct BinaryReadArchive {
    SourceProxy source_;
    DecodeError error_;                 // DecodeError::None = 0, InvalidUtf8 = 1
    static BinaryReadArchive new_(SourceProxy source);
    DecodeError error() const;
    bool failed() const;                // error_ != DecodeError::None
};

// Concrete backings: plain aggregates with public fields.
struct BufferSink { rusty::Vec<uint8_t> bytes; };
struct BufferSource {
    const uint8_t* data_;
    size_t len_;
    size_t pos_;
    static BufferSource new_(const uint8_t* data, size_t len); // pos_ = 0
    size_t pos() const;
    size_t remaining() const;
    bool eof() const;
};
struct FdSink   { int32_t fd_; static FdSink new_(int32_t fd);   int32_t fd() const; };
struct FdSource { int32_t fd_; static FdSource new_(int32_t fd); int32_t fd() const; };

// Proxy factories.
SinkProxy make_sink_proxy_buffer(BufferSink* sink);
SourceProxy make_source_proxy_buffer(BufferSource* source);
SinkProxy make_sink_proxy_fd(FdSink* sink);
SourceProxy make_source_proxy_fd(FdSource* source);
```

`BufferSource(p, n)` and `BinaryReadArchive ar(srpc::make_source_proxy_buffer(&src))` also
compile. Both are C++20 parenthesized aggregate initialization, which starts `pos_` at 0
and `error_` at `DecodeError::None`; the generated code uses the second form. A proxy is a
move-only `rusty::Box`, so pass it as a temporary, as here, or with `std::move`.

`failed()` is not a general malformed-input flag. Of SRPC's decoders, only the `rusty::String`
decoder sets it, when the bytes are not valid UTF-8; IDL `string` is `std::string`, whose decoder accepts any
bytes. Every built-in decoder reads exactly the bytes it needs, and a short read is a verification
failure: it prints a stack trace to stderr and throws `rusty::panic::AnyException` on the
decoding thread. A request that a peer cuts short inside its xid or its typed arguments is
therefore not answered: a TCP server decodes it on the poll thread, and the panic there
aborts the whole server process. A reply whose header is cut short, an empty one included,
does the same to a TCP client, whose reader task decodes it on its poll thread. ([K21](srpc-book.md#k21))
Decoded lengths are trusted, so a string is resized to its advertised length before its
bytes are read.

There is no bare `make_source_proxy`. Building a read archive over a reply looks like the
generated `resolve()`, which checks the error code before it decodes:

```cpp srpc-no-compile
if (fu->get_error_code() == 0) {
    auto guard = fu->get_reply();
    srpc::BinaryReadArchive ar(srpc::make_source_proxy_buffer(&guard->src));
    srpc::Deserialize_::deserialize(resp.field, ar);
} else {
    // An error reply or a timeout: there is no reply body to decode.
}
```

Keep the check; `get_error_code()` itself waits for the reply, up to the future's one-second
limit. The error replies that the server, generated handlers and `reply_error` send carry
no body, and a future that timed out without a reply has an empty reply buffer, so decoding
either is a short read and throws. An error reply with code 0, from a handler's `Err(0)` or
`reply_error(0)`, passes the check with that empty body, so error codes must be nonzero.
The archive reads through the future's own cursor, `guard->src`, and advances it: a future's
reply can be decoded once, and a second decode starts at the end and throws the same way.

`Serialize_::serialize` and `Deserialize_::deserialize` pick the encoding by type. A type
with a canonical impl uses the canonical encoding: the fixed-width integers, `double`,
`v32`, `v64`, `rusty::String`, and `rusty::Vec`, `rusty::BTreeSet`, `rusty::BTreeMap` and
two-element `std::tuple`s, whose elements can be any serializable type. Any other type uses the `serialize` /
`deserialize` pair that argument-dependent lookup finds in its own namespace or the
archive's, in both directions. That is how a user type joins the protocol, and how SRPC's
own overloads cover `std::string` and the STL containers. The generated markers
`has_Serialize<T>` and `has_Deserialize<T>` are true for a type that is serializable in
that direction by either route. A type with neither does not compile, and neither does one
that only converts to a canonical type, such as `bool`, `float` or an unscoped enumeration
without a pair. The generator emits the pair for each struct in a `.rpc` file; declare a hand-written
pair before the type, or anything containing it, is first serialized, deserialized or tested
with `has_Serialize`/`has_Deserialize`. Call the dispatchers without explicit template
arguments, which convert the value first. Canonical impls are emitted as overloads in
`Serialize_::impl_` and `Deserialize_::impl_` that take an `impl_::tag` first argument;
they are not an entry point. [C++ serialization](#9-c-serialization) gives the full rule.

### Configuration structs and their defaults

All eight are plain aggregates with static factory functions. Where a `defaults()` exists it
is an alias for `new_()`; `KeepaliveConfig` and `ReconnectPolicy` have no `defaults()` at
all, so spell those `KeepaliveConfig::new_()` and `ReconnectPolicy::new_()`.
`RequestOptions`, `HeartbeatConfig`, `CircuitBreakerConfig` and `ReconnectPolicy` come from
modules the umbrella trims (`srpc.request_options`, `srpc.heartbeat`, `srpc.circuit_breaker`,
`srpc.reconnect_policy`), so import those by name.
A fresh `Client` stages its own defaults, described in
[reliability configuration](#10-c-reliability-configuration) and the
[Rust configuration table](srpc-book.md#what-is-staged-and-what-is-not).

```cpp srpc-no-compile
struct RequestOptions {        // srpc.request_options
    uint64_t timeout_ms;       // 1000
    uint64_t total_timeout_ms; // 0 = unlimited
    uint16_t max_retries;      // 0
    uint16_t base_delay_ms;    // 50
    uint16_t max_delay_ms;     // 5000
    float jitter_factor;       // 0.1
    bool idempotent;           // false

    static RequestOptions defaults();
    static RequestOptions with_retry(uint16_t max_retries, uint64_t timeout_ms);
    static RequestOptions idempotent_retry(uint16_t max_retries);
    static RequestOptions no_timeout(); // timeout_ms = 0, which still waits at most 1 s (see below)
    static RequestOptions fast();       // 100ms, 2 retries, 10/100 ms backoff, idempotent
    static RequestOptions patient();    // 10s / 60s total, 5 retries, 500/10000 ms backoff, idempotent

    bool can_retry(uint16_t current_retry_count) const;
    uint64_t calculate_delay_ms(uint16_t attempt) const;
    bool is_total_timeout_exceeded(uint64_t elapsed_ms) const;
    uint64_t remaining_time_ms(uint64_t elapsed_ms) const;
};
```

`can_retry` is `idempotent && current_retry_count < max_retries`. Both conditions must hold,
and `request_with_options` forces `max_retries = 0` on a non-idempotent request. `defaults()`
leaves `idempotent` false; the four presets other than `no_timeout()` set it true.

`request_with_options` consults `can_retry` only after an attempt's wait times out. An
attempt that completes ends the chain with its code, whatever it is: an application error,
2, 22, or 107 from a connection that closed under it. An error from submitting an attempt
(16, 107, 5, or 11 from the offline queue) ends the chain at once. ([K40](srpc-book.md#k40)) Between
attempts the coordinator sleeps `calculate_delay_ms(n)` for retry `n`, counting from 0:
`base_delay_ms * 2^n`, capped at `max_delay_ms`, then moved up or down by at most
`jitter_factor / 2` of itself. With `total_timeout_ms` set, each attempt's timeout is capped
at the time remaining, and a sleep that would reach the total ends the chain with 110 and
`TimeoutType::TOTAL_TIMEOUT`.

While the connection is down and buffering is on (the default), each attempt is parked in
the offline queue, and an attempt that times out stays there. After a reconnect every parked
copy still within its TTL is sent, so the server can run the operation once per attempt,
after the caller has already seen 110. ([K56](srpc-book.md#k56))

`no_timeout()` does not remove the limit. A zero `timeout_ms` with no `total_timeout_ms`
falls back to the future's fixed one-second wait, so an attempt made with this preset that
gets no reply within about a second ends with 110 and `RESPONSE_TIMEOUT`, and with
`max_retries = 0` that is final. ([K46](srpc-book.md#k46))

The future that `request_with_options` returns has the same fixed one-second `wait()`,
`get_error_code()` and `get_reply()`, whatever the options. Its own options carry
`timeout_ms = 0`, so its `wait_with_options()` waits one second too. To wait for a longer
chain, such as one made with `patient()`, call `set_options` on it with a real `timeout_ms`
and then `wait_with_options()`, before any other wait: once one wait on the future times
out, every later wait on it returns at once.

```cpp srpc-no-compile
struct PoolConfig {                       // defaults()   aggressive()  conservative()
    int32_t min_connections;              // 1            2             1
    int32_t max_connections;              // 4            8             2
    uint64_t idle_timeout_ms;             // 300000       60000         600000
    bool health_check_enabled;            // true; no_health_check() is defaults() with false
    uint64_t unhealthy_threshold_percent; // 50 / 70 / 30
    uint64_t min_requests_for_health;     // 10 / 5 / 20
    LoadBalancingStrategy load_balancing; // RANDOM
};

struct BufferingConfig {         // defaults()
    DisconnectBehavior behavior; // QUEUE   (or FAIL_FAST)
    size_t max_pending;          // 1000
    uint32_t default_ttl_ms;     // 30000
    OverflowStrategy overflow;   // DROP_OLDEST
    bool enabled;                // true    (disabled() flips both)

    RequestQueueConfig to_queue_config() const;
};

struct KeepaliveConfig {  // new_()      aggressive()  relaxed()
    bool enabled;         // true        true          true
    int32_t idle_sec;     // 60          10            60
    int32_t interval_sec; // 10          2             10
    int32_t count;        // 5           3             5
};                        // also disabled(); no defaults()

struct HeartbeatConfig {  // defaults()  aggressive()  relaxed()
    bool enabled;         // true        true          true
    uint32_t interval_ms; // 10000       5000          30000
    uint32_t timeout_ms;  // 5000        2000          15000
    uint32_t max_missed;  // 3           2             5
};                        // also disabled(): false / 0 / 0 / 0

struct CircuitBreakerConfig {   // defaults()  sensitive()  relaxed()
    uint32_t failure_threshold; // 5           3            10
    uint32_t success_threshold; // 3           5            2
    uint32_t timeout_ms;        // 30000       60000        15000
    bool enabled;               // true        true         true
};                              // also disabled(): 0 / 0 / 0 / false

struct ReconnectPolicy {       // new_(); conservative() is the same values.
    bool auto_reconnect;       // true    aggressive(): true / 0 / 100 / 5000 / 1.5 / true
    uint32_t max_retries;      // 5       no_retry():   false / 0 / 0 / 0 / 1.0 / false
    uint32_t initial_delay_ms; // 1000
    uint32_t max_delay_ms;     // 30000
    double backoff_multiplier; // 2.0
    bool jitter_enabled;       // true
};                             // no defaults(); with auto_reconnect, max_retries = 0 means unlimited

struct RequestQueueConfig {             // defaults()   small()      large()
    size_t max_size;                    // 1000         10           10000
    uint32_t default_ttl_ms;            // 30000        5000         60000
    OverflowStrategy overflow_strategy; // DROP_OLDEST  DROP_OLDEST  DROP_OLDEST
    bool enabled;                       // true         true         true
};                                      // also disabled(): max_size 0, enabled false
```

Two more configs, which neither the client nor the server uses, share one shape (`ttl_ms`,
`max_entries`, `enabled`) and the factories `defaults()`, `small()`, `large()` and
`disabled()`: `IdempotencyConfig` in `srpc.idempotency` (defaults 60000, 10000, true) and
`CompletionTrackerConfig` in `srpc.completion_tracker` (60000, 100000, true). The umbrella
imports both modules.

### Enumerations

The blocks below give the value names and their numeric assignments, which is what you need
to read a log line or a stored code. They are not a transcription of the emitted
declaration. At use sites the values are spelled `Type::VALUE`.

```cpp srpc-no-compile
enum class ConnectionState { NEW=0, CONNECTING, CONNECTED, DISCONNECTING, DISCONNECTED, FAILED };
enum class CircuitState { CLOSED=0, OPEN, HALF_OPEN };
enum class ShutdownPhase { RUNNING, STOP_ACCEPTING, DRAINING, CLOSING, STOPPED };
enum class EventStatus { INIT=0, WAIT, READY, DONE, TIMEOUT, DEBUG };
enum class FiberStatus { INIT=0, STARTED, PAUSED, RESUMED, FINISHED, FINALIZING, RECYCLED };
enum class TimeoutType { NONE=0, CONNECT_TIMEOUT, REQUEST_TIMEOUT, RESPONSE_TIMEOUT, TOTAL_TIMEOUT };
enum class OverflowStrategy { DROP_OLDEST=0, DROP_NEWEST, FAIL_FAST };
enum class DisconnectBehavior { QUEUE, FAIL_FAST };
enum class LoadBalancingStrategy { RANDOM=0, ROUND_ROBIN, LEAST_CONNECTIONS, LEAST_LATENCY };
enum class ServerConnStatus { CONNECTED, CLOSED };
namespace janus {   // global ::janus, not srpc::janus; there is no value 2
enum class QuorumPolicy { DEFAULT=0, ALL_NO=1, COMMITTED_SHORT=3, ALWAYS_READY=4 };
}
```

Six of these have a `*_to_string` free function: `connection_state_to_string`,
`circuit_state_to_string`, `shutdown_phase_to_string`, `timeout_type_to_string`,
`overflow_strategy_to_string` and `load_balancing_strategy_to_string`. `EventStatus`,
`FiberStatus`, `DisconnectBehavior`, `ServerConnStatus` and `QuorumPolicy` have none; there
is no `event_status_to_string` to call. The channel and framing enums have their own:
`channel_error_to_string` and `frame_decode_status_to_string`. `CircuitState`,
`TimeoutType` and `LoadBalancingStrategy`, with their `*_to_string` functions, live in
modules the umbrella trims (`srpc.circuit_breaker`, `srpc.request_options`,
`srpc.load_balancer`), so they need the same named imports as the configuration structs.

### Error codes

Two numbering schemes live side by side. `Future::get_error_code()` and
generated proxies return errno-style integers, including application reply codes.
The client exports `CLIENT_ERR_*` constants from `rpc/client.rs`. The server
exports `SERVER_ERR_NO_ENTRY` from `rpc/server.rs`; its invalid-argument and
duplicate-registration constants remain private in canonical Rust. The [Rust protocol](srpc-book.md#7-rpc-protocol) and [troubleshooting](srpc-book.md#15-troubleshooting) chapters explain what each code means in context and what to do
about it.

| Value | Constant | |
| --- | --- | --- |
| 0 | - | success |
| 2 | `SERVER_ERR_NO_ENTRY` | no handler registered for that rpc id |
| 5 | `CLIENT_ERR_IO` | send failed at the channel layer |
| 11 | `CLIENT_ERR_AGAIN` / `CLIENT_ERR_WOULD_BLOCK` / `CLIENT_REQUEST_QUEUE_REJECTED_ERROR` | the offline queue refusing an incoming request or evicting an older one; also set on the future that [`ClientConnection::request_with_admission`](#clientconnection) returns when the channel still refuses the frame with `WouldBlock` at the end of the admission wait. SRPC builds only on Linux; the generated module's `#if defined(__APPLE__)` branch, which would make `CLIENT_REQUEST_QUEUE_REJECTED_ERROR` 35, is vestigial |
| 16 | `CLIENT_ERR_BUSY` | circuit breaker open, async slot occupied, or a reconnect already in progress |
| 17 | *(server-side `EEXIST`)* | returned by `reg_rpc` or `reg_fast_rpc` for a duplicate id |
| 22 | `CLIENT_ERR_INVALID_ARGUMENT` | client: connect or reconnect from a state that does not allow it, no channel factory, or an invalid address, and `request_with_admission` with a positive timeout called outside a fiber. Server reply: the request holds an xid but fewer than 4 bytes for the rpc id, or a generated wrapper found `failed()` set after decoding the arguments. An empty request frame is dropped without a reply, and a request cut short inside its xid or arguments aborts a TCP server (see [Serialization](#serialization)) ([K21](srpc-book.md#k21)) |
| 32 | `CLIENT_ERR_BROKEN_PIPE` | never produced by SRPC; a reply that carries it counts as a circuit-breaker failure |
| 101 | `CLIENT_ERR_NETWORK_UNREACHABLE` | never produced by SRPC; a reply that carries it counts as a circuit-breaker failure |
| 103 | `CLIENT_ERR_CONNECTION_ABORTED` | queued requests completed when `set_buffering_config` clears a non-empty offline queue |
| 104 | `CLIENT_ERR_CONNECTION_RESET` | SRPC never completes a future with it, though a reply that carries it counts as a circuit-breaker failure. SRPC produces it only to report an unexpected close of the channel to the connection-error callback, as `RpcError::CONNECTION_RESET` |
| 107 | `CLIENT_ERR_NOT_CONNECTED` | no connection, or the channel is closed; in-flight and queued futures also complete with it when the connection closes. Also returned by connect or reconnect for a failed dial that is not 111 or 22, including a connect timeout |
| 110 | `CLIENT_ERR_TIMED_OUT` | a future wait or request attempt timed out, or a queued request outlived its TTL |
| 111 | `CLIENT_ERR_CONNECTION_REFUSED` | returned by connect or reconnect when the peer refuses the connection |
| 113 | `CLIENT_ERR_HOST_UNREACHABLE` | never produced by SRPC; a reply that carries it counts as a circuit-breaker failure |
| 125 | `CLIENT_ERR_CANCELED` | returned by connect or reconnect when the attempt was superseded, closed or aborted |

**`RpcError`** in `srpc.errors` is a separate, categorized enumeration used by the
connection-error callback (`add_on_error`) and by `clientconn_map_system_error`. It does not
appear in a future's error code. SRPC passes the callback only four values:
`NOT_CONNECTED`, `CONNECTION_REFUSED`, `CONNECTION_RESET` (an unexpected close) and `INVALID_ARGUMENT` (303). Nothing in SRPC produces a `PROTOCOL`
value (200–299): an unknown rpc id reaches the client as the integer 2, which
`clientconn_map_system_error` maps to `UNKNOWN_ERROR`.

```cpp srpc-no-compile
enum class RpcError {
    OK = 0,
    // 100–199 connection
    NOT_CONNECTED = 100, CONNECTION_REFUSED, CONNECTION_RESET,
    NETWORK_UNREACHABLE, HOST_UNREACHABLE, CONNECTION_CLOSED, CIRCUIT_OPEN,
    // 200–299 protocol
    INVALID_MESSAGE = 200, UNKNOWN_RPC_ID, MARSHALLING_ERROR,
    VERSION_MISMATCH, CHECKSUM_ERROR,
    // 300–399 application
    RPC_FAILED = 300, SERVICE_UNAVAILABLE, PERMISSION_DENIED,
    INVALID_ARGUMENT, NOT_FOUND, ALREADY_EXISTS,
    // 400–499 timeout
    CONNECT_TIMEOUT = 400, REQUEST_TIMEOUT, RESPONSE_TIMEOUT,
    IDLE_TIMEOUT, HEARTBEAT_TIMEOUT,
    // 500+ internal
    UNKNOWN_ERROR = 500, OUT_OF_MEMORY, INVALID_STATE, INTERNAL_ERROR,
};

enum class RpcErrorCategory { NONE=0, CONNECTION, PROTOCOL, APPLICATION, TIMEOUT, INTERNAL };

std::string_view rpc_error_to_string(RpcError err);
std::string_view rpc_error_category_to_string(RpcErrorCategory cat);
RpcErrorCategory get_error_category(RpcError err);
bool is_connection_error(RpcError err); // 100–199
bool is_timeout_error(RpcError err);    // 400–499
bool is_retryable_error(RpcError err);
```

`is_retryable_error` is an explicit list, not a range: `CONNECTION_RESET`,
`NETWORK_UNREACHABLE`, `HOST_UNREACHABLE`, `CONNECT_TIMEOUT`, `REQUEST_TIMEOUT`,
`RESPONSE_TIMEOUT` and `SERVICE_UNAVAILABLE`. The request path does not consult
it; callers can use it for their own policy.

---


## 5. Ownership and translation checks

### Rust checks and generated behavior

The canonical source is checked by rustc. Before CMake accepts generated C++, the
source gate runs Rust tests, clippy, source ownership checks and the native binding
audits; [What the gates hold](#what-the-gates-hold) describes both gates. Those
checks establish source contracts; generated C++ also needs compilation, ABI checks
and runtime tests to establish that it implements them. The `srpc_runtime_parity`
test runs the same runtime scenario in a Cargo-built Rust test and in a C++
program built on the generated modules (`test_runtime_parity`), and requires both
transcripts to match one expected record.

Generated providers, SRPC's and Lion's, compile with `-w`, so a warning that
points at a lowering error stays hidden;
[Build settings for C++ measurements](#build-settings-for-c-measurements) says what
to do when a generated module misbehaves at run time.

The compiler lowers ordinary Rust owners, borrowed values and callbacks into C++
types and moves. Explicit mappings preserve selected C++ interfaces whose
representation differs from Rust, including nullable callbacks and STL containers.
The [facade-retirement record](dev/facade-and-runtime-remaining.md) describes the
reviewed adapter boundaries and their acceptance before the Lion runtime. The
result notes in the [Lion runtime plan](dev/lion-runtime-plan.md) and the
[Lion TCP plan](dev/lion-tcp-plan.md) record the acceptance of the current runtime.

### The ownership types you actually hold

| C++ type | Role |
| --- | --- |
| `rusty::Box<T>` | Unique ownership, including a service passed to `reg_service_typed` and an owned request |
| `rusty::Arc<T>` | Shared ownership; the contained type still determines which operations may cross threads |
| `rusty::Rc<T>` | Shared ownership on one thread, used by reactors, fibers, the poll driver and its registrations, and TCP transports; dropping the last `Rc` destroys the value, and the allocation is freed once no `Weak` is left either |
| `rusty::sync::Weak<T>` / `rusty::rc::Weak<T>` | Non-owning references that may expire, paired with `rusty::Arc` and `rusty::Rc` respectively; there is no plain `rusty::Weak`. `WeakServerConnection` is `rusty::sync::Weak<ServerConnection>`, and its `upgrade()` returns `rusty::Option<rusty::Arc<ServerConnection>>` |
| `rusty::Option<T>` | Optional values such as a client's current connection |
| `rusty::Result<T, E>` | Results that require a success or failure decision |

[Generated ownership types](#generated-ownership-types) in chapter 11 adds the
thread rules for the same wrappers.

Two exported aliases keep a nullable C++ owner instead of `rusty::Option`.
`NullableChannelFactoryProxy` and `NullableChannelConnectionProxy` (Rust
`Option<Box<dyn ...>>`) are the same `rusty::Box` types as `ChannelFactoryProxy`
and `ChannelConnectionProxy`, and an empty box stands for none. Pass a box, not
`rusty::Option`. `set_channel_factory` on `Server` and `Client` returns without
effect when the box is empty, and an `OnAcceptCallback` receives a
`NullableChannelConnectionProxy`, so test it with `static_cast<bool>(...)` before
use.

A `rusty::Arc<T>` does not by itself authorize simultaneous calls from multiple
threads, and a `const` C++ method can modify interior state. Follow the
canonical type's synchronization and lifecycle contract, rather than inferring it
from the pointer wrapper or the method qualifier. `Client` is synchronized, so
one `rusty::Arc<Client>` may be called from several threads at once.

Check optional connections before reading their metrics:

```cpp srpc-no-compile
// Context: cl is a live Client owner.
auto conn = cl->connection();
if (conn.is_some()) {
    printf("%lu\n", conn.unwrap()->metrics().requests_sent());
}
```

Weak references avoid cycles between callbacks, connections and their owners.
An upgrade fails only when no strong owner remains, which is not the same as the
connection being closed. A `Server` holds a strong owner for every accepted
connection until the `Server` is destroyed, so a `WeakServerConnection` keeps
upgrading after its connection closes. A successful upgrade keeps the connection
object alive for the call; it does not prove the transport can still send.
`reply` returns `void`, and a reply on a closed connection is dropped with no log
line and no error reaching the caller. Check `is_closed()` or `connected()` on
the upgraded connection when the difference matters. An open TCP connection also
refuses a reply, which is then dropped the same way, when its outbound buffer
already holds its high-water amount (4 MiB by default) or when the reply exceeds
the 64 MiB frame limit; the caller's call then ends only at its own timeout or
when the connection closes. `DeferredReply::reply()`
logs "Connection closed before reply sent" only when the upgrade itself fails.
Deferred callbacks must retain the owners they need and tolerate an expired peer.

### Mutation and thread ownership

Canonical Rust distinguishes thread-local `Cell`/`RefCell` state from synchronized
state. Services use a shared dispatch receiver and satisfy `Send + Sync`.
Connections, request queues, futures and reliability managers use mutexes, atomic
fields or synchronized wrappers where concurrent access is supported. Nothing in
the generated C++ checks a service's `Send + Sync` bound: a C++ service whose
`const` dispatch mutates state must synchronize that state itself
([chapter 11](#11-threading-and-synchronization-in-c)).

The reactor's fibers and events stay on their owning thread. A paused stackful
handler can overlap another handler on that same reactor, so application locks or
exclusive borrows must not survive a cooperative suspension if another handler
needs them. Ordinary OS-blocking operations remain blocking even inside a fiber.

Native FFI, raw archive pointers and context switching retain explicit lifetime
preconditions. Rust's unsafe-code allowances do not prove these preconditions, and
C++ callers must honor them too.

### Compiler metadata and ABI

Attributes under `#[cfg_attr(any(), ...)]` are inactive for rustc and interpreted by
the transpiler. They describe C++ contracts such as ABI spellings, namespace choices,
exception specifications, ownership mappings and inheritance. Removing one may
leave Cargo green while changing the generated library.

Inheritance changes a type's C++ layout. By default, when the trait and the impl
meet the transpiler's tier-1 rules, a type that implements one of the crate's
traits inherits that trait's C++ interface class, and with it a vtable pointer.
`cpp_inherit` asks for that base explicitly where C++ code relies on it, such as
the `Arc<OneTimeJob>` to `Arc<Job>` upcast. `cpp_no_inherit` opts an impl out:
`BufferSink`, `BufferSource`, `FdSink` and `FdSource` use it, so they stay plain
structs that C++ callers construct directly, as in `BufferSource(p, n)`, and
`Future` carries no extra vtable pointer through its reply buffer. The boxed
sink and source proxies hold `BorrowedSink` and `BorrowedSource`, which inherit
`SinkBase` and `SourceBase`.

The opposite form, `#[cfg_attr(not(any()), ...)]`, can supply Rust-only derives.
Read the current metadata and [CLAUDE.md](../CLAUDE.md) when changing a canonical
source. The source and ABI inventories require measured, reviewed changes.

There is no remaining inline Rust DSL implementation carrier. SRPC's 37 module
providers are generated from the canonical `.rs` files. The same transpiler run
generates six providers from the pinned Lion crates (`lion_executor_spec`,
`lion_slab`, `lion_timer_wheel`, `lion_reactor`, `lion_executor` and `lion_net`).
They compile in the same file set into `libsrpc.a`, and the dual-compile gate
checks their symbols and imports against a separate inventory. Handwritten
compatibility headers forward or adapt the C++ boundary.

### The legacy borrow-check target

`ENABLE_BORROW_CHECKING` remains a CMake option, but its old list of handwritten C++
carriers is empty. The `borrow_check_srpc` target therefore reports no configured
files. ([K156](srpc-book.md#k156)) Enabling it does not add analysis of the canonical Rust or
the generated modules. Rust compilation and the translation/runtime checks described above are
the active checks.

### Testing translated ownership

The runtime tests cover callback lifetimes, cancellation, suspended receivers,
connection close, shared state and retained wakers. The sanitizer configurations
instrument the C++ build, including its runtime and generated modules. They do not
instrument a separately launched Cargo binary.

`scripts/run_sanitizer_battery.sh` builds and runs the runtime battery in a
separate configuration per sanitizer. Under `address` it turns on leak detection
with `scripts/lsan_suppressions.txt`, which holds no suppressions, so any leak
report fails the run. The native fiber switch (`reactor/srpc_fiber.c` and the
`fiber_context_*.S` assembly) calls no sanitizer fiber hooks such as
`__sanitizer_start_switch_fiber`, so the sanitizers cannot fully validate code
running on custom fiber stacks. ([K163](srpc-book.md#k163)) A passing battery is bounded evidence for the
transpiler and Lion pins it ran at, not a proof of leak or race freedom. The
[Lion runtime plan](dev/lion-runtime-plan.md) and the
[Lion TCP plan](dev/lion-tcp-plan.md) record the battery results with the pins
they used; after a pin bump, run the battery again.

Every C++ code fence in this book carries exactly one tag. The compile tags
(`srpc-compile`, `srpc-compile-client`, `srpc-compile-server` and
`srpc-compile-codegen`) mark snippets that `tests/rpc_docs_snippet_compile_test.py`
can wrap in a profile preamble and syntax-check with `clang++ -fsyntax-only`
against the battery module map. A tagged snippet is a function body, not a file:
the harness places it inside a function, after standard and Rusty C++ includes,
`srpc.hpp`, imports of six of the modules that `srpc.hpp` leaves out (chapter 4
lists them), `using namespace srpc;` and, for the client, server and codegen
profiles, stand-in declarations such as `client`. A copy in your own file needs
the same context. `srpc-no-compile` marks fences the harness never compiles.
CTest registers only the tag lint, `srpc_docs_snippet_lint`, which runs the
script with `--lint-only`; no build gate compiles the tagged snippets. To check
them, build the `srpc_battery_modmap` target and run
`python3 tests/rpc_docs_snippet_compile_test.py --build-dir build`. When the Rusty
C++ headers, a Clang driver or the module map is missing, the script prints a
`SKIP` line and exits 0, so read its output rather than its exit status.

Both books are also guarded by `test_rpc_docs_symbols` (CTest labels `docs` and
`srpc`). It requires certain API spellings and sentences to appear verbatim in
one of the two books and rejects a list of stale spellings. A change to a guarded
sentence must change `tests/rpc_docs_symbols_test.cc` in the same edit.

---

---

## 6. Runtime APIs in C++

### Fibers and coroutines in C++

The [Rust book's fiber chapter](srpc-book.md#3-fibers) describes scheduling,
stack ownership, explicit continuation, and teardown. Those behaviors also apply
to the generated C++ library. This chapter covers the consumer spellings and
coroutine integration. `srpc.hpp` alone does not make `rusty::` names visible,
so a file that uses a fragment below that spells one includes the rusty headers
before `srpc.hpp` and imports `rusty` after it, as
[What the umbrella header gives you](#what-the-umbrella-header-gives-you) shows.

#### Fiber and reactor names

`#include "srpc.hpp"` exposes the generated `srpc::Fiber`, `srpc::Reactor`, and
`srpc::this_fiber` declarations. Their module owners are `srpc.reactor` and
`srpc.fiber`. A Rust `Rc<Fiber>` becomes the runtime's `rusty::Rc<Fiber>` handle,
and the Rust raw identifier `this_fiber::r#yield()` becomes
`srpc::this_fiber::yield()`. Plain yield still requires an explicit
continuation; it does not enqueue the fiber for automatic resumption.

C++ ownership wrappers do not make a local reactor or event safe to use from
another thread. A `set()`, `vote_*()` or `test()` made on a thread other than the
event's owner marks the event `READY` but does not queue a fiber waiting on the
owner thread, so that waiter resumes only at its deadline, if it has one. To wake a fiber waiting
on an event from another thread, run the change on the owner thread (for
example, as a job submitted to the owner's `PollThread`), or use an `EventPing`
ticket. A copied `Waker` reaches only a stackless task, not a fiber blocked in
an event wait.

Any thread may create the ping, but the owner thread arms it before its fiber
waits, because `event_ping_arm` records the event in that thread's wake state.
The ping functions are templates whose wake-domain parameter cannot be deduced;
C++ spells it `std::tuple<>` (`rusty::Unit`). `event_ping_arm` deduces its event type. This
fragment follows `tests/test_reactor_extended.cc`; `ev` is the owner's
`rusty::Arc<IntEvent>`, and as in that test its predicate (`state_.test_`)
reads an atomic flag that the publisher sets.

```cpp srpc-no-compile
// Owner thread, before a fiber waits on ev:
auto ping = srpc::event_ping_new<std::tuple<>>();
srpc::event_ping_arm(ping, ev);

// Publisher thread: store the state the event's predicate reads, then ping.
srpc::event_ping<std::tuple<>>(ping);

// Owner thread, after the wait:
srpc::event_ping_disarm<std::tuple<>>(ping);
```

The ping only queues the ticket and, if the owner thread runs a `PollThread`,
wakes its driver. The owner's
next `run_loop` pass tests the armed event and resumes a ready waiter there; a
manually driven reactor serves it on its next `run_loop` call. The publisher
changes only the state the event's predicate reads and does not call `set()`,
because once a foreign `set()` has marked the event `READY`, the owner's test
no longer queues it. The [Rust event chapter](srpc-book.md#5-event-system)
describes the protocol.

#### The native context layout

The native C fiber engine is shared by both builds. Its context layout must
match the assembly offsets and, in the Rust build, the `#[repr(C)]` mirrors of
`srpc_fiber_ctx` and `srpc_fiber` in `reactor/reactor.rs`; generated C++ uses
the header's types directly. The
[Rust fiber chapter](srpc-book.md#implementation-the-c-engine-and-the-assembly)
lists what a layout change must edit. This excerpt is the x86_64 branch of
`srpc_fiber_ctx` from `reactor/srpc_fiber.h`, shown for engine maintenance
rather than application code. In the header these fields sit under
`#if defined(__x86_64__)` without offset comments; the comments are added here.

```c
typedef struct srpc_fiber_ctx {
    void* rsp;       /* offset 0 */
    void* rip;       /* offset 8 */
    uintptr_t rbx;   /* offset 16 */
    uintptr_t rbp;   /* offset 24 */
    uintptr_t r12;   /* offset 32 */
    uintptr_t r13;   /* offset 40 */
    uintptr_t r14;   /* offset 48 */
    uintptr_t r15;   /* offset 56 */
} srpc_fiber_ctx;
```

The header gives `fiber_swap_context` C linkage for C++ consumers. The aarch64
layout has thirteen words for `sp`, `pc`, `x19` through `x28`, and `fp`.
Canonical Rust supplies the entry callback in both builds; generated C++ does
not own a separate stack allocator or context-switch engine.

Neither switch saves floating-point state. On aarch64, `fiber_swap_context`
does not save or restore `d8`–`d15`, which AAPCS64 makes callee-saved, so a
fiber, or the code that resumed it, that keeps a floating-point value in one of
those registers across a switch (a yield, sleep or event wait in the fiber, or
the `create_run`, `continue_fiber` or `run_loop` call that resumes it) can find
another context's value there afterwards. On both architectures the floating-point control state
(MXCSR and the x87 control word on x86_64, FPCR on aarch64) belongs to the
thread rather than to each fiber, so a rounding-mode change made in one context
is seen by the others. ([K79](srpc-book.md#k79))

#### Generated async handlers

A canonical Rust future becomes `rusty::Task<T>` in generated C++. Rust `.await`
becomes `co_await`, and task completion uses `co_return`. The IDL `async` attribute
produces a handler with this shape. This is a signature illustration; the method
and request/response names stand for generated service declarations.

```cpp srpc-no-compile
virtual rusty::Task<rusty::Result<RpcMethodResponse, srpc::i32>>
method(const RpcMethodRequest& req) const;
```

The generated dispatcher registers the method on the fast path, invokes it on
the delivering thread, and passes the returned task to
`reactor_spawn_stackless_task_with_result`. Its completion callback upgrades the
weak server connection and replies. Const qualification belongs to the generated
virtual contract, including the out-of-class definition.

This definition fragment requires the generated benchmark service declaration
and its response type; it illustrates the coroutine return expression.

```cpp srpc-no-compile
rusty::Task<rusty::Result<BenchmarkService::RpcAsyncNopResponse, srpc::i32>>
BenchmarkService::async_nop(const RpcAsyncNopRequest& req) const {
    (void)req;
    co_return rusty::Result<RpcAsyncNopResponse, srpc::i32>::Ok(
        RpcAsyncNopResponse{});
}
```

Spawning polls the task once inline. A task that completes immediately also runs
its completion callback inline. Before the first suspension, an async handler
has the same nonblocking requirement as a fast handler. `req` refers to the
wrapper's local typed request, which is destroyed when the wrapper returns after
that first suspension, so copy what the coroutine needs into its own locals
before it first suspends (see
[Choosing how each method is dispatched](#choosing-how-each-method-is-dispatched)).

On a `PollThread`, a task still pending after the inline poll becomes a task on
that thread's Lion runtime. If the poll thread shuts down while the task is
suspended, the task and its completion callback are destroyed without running,
so no reply is sent, and SRPC logs an ERROR line for each task it cancels.

An exception must not escape an async handler. `rusty::Task` handles an
unhandled exception by calling `std::terminate()`, and that includes a
canonical panic, which generated C++ lowers to a thrown exception
(`std::runtime_error`, `std::logic_error` for a failed `assert!` that has a
message, or
`rusty::panic::AnyException` for `std::panic::panic_any`, which a failed
runtime check uses). Catch failures inside the coroutine
and `co_return` an `Err` holding an error code; the dispatcher sends that code
as the reply's error.

SRPC does not provide ready-made coroutine awaiters for its event types. The
simplest way to wait for a condition of your own is `rusty::future::poll_fn`,
which turns a callable taking `rusty::Context&` into a task that `co_await`
polls until it returns ready. In this fragment, `condition_ready`, `read_value`
and `stash_waker` stand for the application's own state.

```cpp srpc-no-compile
int value = co_await rusty::future::poll_fn(
    [&](rusty::Context& cx) -> rusty::Poll<int> {
        if (condition_ready()) {
            return rusty::Poll<int>::ready_with(read_value());
        }
        stash_waker(cx.waker->clone());  // woken later, from any thread
        return rusty::Poll<int>::pending();
    });
```

The callable runs on every poll, so it re-checks the condition itself. A
hand-written C++ awaiter instead obtains the current poll context through
`rusty::current_context()`, copies the `Waker`, and wakes that copy when its
condition becomes ready. A poll of the enclosing task resumes its innermost
suspended coroutine whether or not that coroutine's awaiter is ready, so after
a hand-written awaiter returns, the coroutine must re-check its condition and
await again if it does not hold yet. Never retain an alias to the reactor's
temporary `Context`. A copied waker can outlive task completion or owner
teardown safely, but a completed or cancelled task will not resume again.

### Reactor ownership in C++

The generated reactor thread-local storage follows canonical `thread_local!`
state. Each thread calling `Reactor::get_reactor()` gets its own scheduler.
`PollThread` is the shared command handle; its worker thread runs the Lion runtime
whose driver task owns the poll loop and drives that thread's local reactor.
`run_loop(false, true)` drives ready tasks, events, and deadlines on the owner thread.
It does not perform socket polling by itself.

On a poll thread the driver drains the reactor that `Reactor::get_reactor()`
returns in turns. A turn takes the queued commands, starts the ready jobs and
runs one `run_loop` pass; while work is pending, the driver then wakes itself and
yields to the Lion runtime, so descriptor readiness and the TCP tasks are served
between turns. The exception is the turn that takes a shutdown: it repeats
`run_loop` passes inside the same poll, without yielding and without taking
further commands or jobs, while a pass leaves work pending ([K98](srpc-book.md#k98)).
On that reactor a `run_loop` call runs one pass whatever its
`infinite` argument, and `Fiber::create_run` and `create_run_fiber` run the new
fiber to its first suspension or its end and return without calling `run_loop`,
leaving what the fiber made ready to the driver. On a thread with no
`PollThread`, on the disk reactor and on a `Reactor::new_()` reactor,
`run_loop(false, true)` repeats until a pass finds nothing ready, and
`create_run_fiber` calls it once before it returns, as `Fiber::create_run` does
on a thread with no `PollThread`.

The common scheduling details, event queues, timer limitations, and fiber reuse
rules are in the [Rust reactor chapter](srpc-book.md#4-the-reactor-pattern).
Calling an API through a C++ wrapper does not remove those owner-thread rules.

### Generated event APIs

The Rust `EventPollable` trait becomes the generated abstract base for concrete
events. Use the named free factories, such as `create_sp_int_event`,
`create_sp_timeout_event`, and `create_sp_waitall`; there is no generic
`Reactor::create_sp_event<T>()` constructor. Factories initialize weak-self and
reactor registration state that aggregate construction would omit.

`BoxEvent<T>` requires default construction and copying in C++, matching Rust's
`Default + Clone` bounds. `get()` copies the value and `clear()` resets it.
`FiberPromise<T>` and `FiberFuture<T>` use that same state and are separate from
`rusty::Task<T>` coroutines. Create a pair with `make_promise<T>()`, or start
from `FiberPromise<T>::default_()`. Unlike Rust's `Default`, a C++
`FiberPromise<T>{}` or default-initialized `FiberPromise<T>` has no state:
`set_value` on it throws `std::logic_error`, and the future its `get_future()`
returns throws from `get()` and returns `false` from `wait_for()`. The promise
allows one future retrieval and one value assignment; in C++ a second of either
throws `std::logic_error`.

`FiberFuture<T>::get()` and `wait_for()` suspend the calling fiber while the value
is unset, so call them from a fiber, such as a default or `fiber` handler. Outside
a fiber the wait fails a runtime check that panics. Inside an async handler that
panic ends the process as described under
[Generated async handlers](#generated-async-handlers). In a fast handler on a
`PollThread` it ends the process as well, because a poll-thread task aborts when
its poll unwinds.

#### The quorum namespace is global janus

The quorum types are exported in the global `::janus` namespace:
`janus::QuorumPolicy`, `janus::QuorumEvent`, and `janus::QuorumEventWrapper`.
The associated factory is `janus::create_sp_quorum_event`. Their module owner
remains `srpc.reactor`; their namespace is not nested inside `srpc`.

This placement is an ABI contract. `srpc::QuorumEvent` or
`srpc::janus::QuorumEvent` would have different symbols and RTTI. Canonical source
uses inert `cpp_namespace(::janus)` markers on three types and five free
functions to preserve it. Ordinary event types remain in `srpc`.

Quorum voting, cleanup snapshots, timeout policy, and single-waiter limitations
are shared runtime behavior. See the [Rust event chapter](srpc-book.md#5-event-system)
for those details. `SharedIntEvent` methods are non-const and require exclusive
access across a suspended wait; C++ references do not provide a synchronization
mechanism for it. Its predicate `wait` has the same limits as in Rust: `set`
re-tests that waiter only when the new value is at least 1, and a `wait` that
suspends leaves its waiter in `events_`.

### Polling interfaces in C++

`srpc.hpp` includes reactor and pollable-proxy declarations but omits the
`srpc.epoll_wrapper` module. Naming `PollMode`, `PollReady`, or `SrpcEpollBackend`
requires an explicit import. This file-scope include fragment is illustrative;
the consumer also needs the project's configured module map and compiler flags.

```cpp srpc-no-compile
#include "srpc.hpp"
import srpc.epoll_wrapper;
```

A poll thread stores each `add_proxy` registration as a `PollableProxy`, emitted as
`rusty::Box<PollableBase>`, and runs a task per registration that calls its
`handle_read`, `handle_write`, `check_pending_write_update`, `is_closed` and `close`
operations. It never calls `handle_error`: an error or hang-up wakes the read side,
so `handle_read` sees it as a failed `recv` or end of file. The TCP transport does
not register through this interface; its connections and listeners run their own
reader, writer and accept tasks over the generated `lion_net` module's
`TcpStream` and `TcpListener`, which `srpc.tcp_channel` re-exports.

`srpc.reactor` re-exports the generated `lion_executor` and `lion_reactor`
modules, `srpc.tcp_channel` re-exports `lion_executor` and `lion_net`, and those
re-export `lion_executor_spec`, `lion_slab` and `lion_timer_wheel` in turn. A
`srpc.hpp` consumer therefore sees all six `lion_*` namespaces, and its module
map must resolve all six Lion BMIs. The Lion providers belong to `srpc`'s module
file set and their objects are in `libsrpc.a`, so the module map that
`scripts/emit_module_map.py` writes from `srpc`'s own build includes them. SRPC
uses these namespaces internally: the structures and helpers in
`srpc.reactor` and `srpc.tcp_channel` that hold or take Lion objects are not
exported. A program that builds its own Lion runtime must pass an OS backend,
such as `SrpcEpollBackend`, to `lion_executor::RuntimeBuilder::os_backend`;
this build of Lion has no default backend, so `Runtime::new_()` returns an
error of kind `Unsupported`.

#### Typed shared adapters

The generated `PollableArcShim<T>` forwards the pollable operations to an owned
`rusty::Arc<T>`. `make_pollable_proxy_from_typed_arc` constructs it. C++ can
instantiate that template structurally for a type with the required methods;
the canonical Rust helper instead has a private trait bound and is not an
extension trait for downstream Rust implementations.

The shim calls the methods through `rusty::Arc<T>::operator->`, which yields a
`const T*`, so `T` must declare all nine as const member functions: `fd()`,
`poll_mode()`, `content_size()`, `handle_read()`, `handle_write()`,
`handle_error()`, `close()`, `check_pending_write_update()` and `is_closed()`.
That includes the five that `PollableBase` declares non-const, and the two the
poll thread never calls, `content_size()` and `handle_error()`. State that a
method changes must be `mutable` and synchronized, with an atomic or a mutex,
because other threads holding the same `Arc` can read it while the poll thread
runs the methods. `CountingPollable` in
`tests/rpc_pollable_proxy_facade_test.cc` shows the shape: const hooks over
`mutable` state. Its counters are plain `mutable` integers, which suffices only
because that test calls the hooks from one thread.

The shared owner must retain its registered native descriptor. A logical close
that drops or replaces a descriptor slot needs a separate registration lease,
as the TCP transport tasks keep one. An `Arc` to the transport object alone does
not guarantee the interior descriptor remains alive.

#### Jobs

Rust's `Job` trait becomes an abstract class with `Ready`, `Work`, and `Done`
virtuals. They are mutable operations. C++ implementers must preserve the same
exclusive worker execution contract as an `unsafe impl Job` in Rust. A class
that derives from `Job`, as `OneTimeJob` does, converts to `rusty::Arc<Job>` as
the same object. `srpc.misc`, the module that defines `Job` and `OneTimeJob`,
also exports a `Job_::` namespace of free functions,
the `impls_Job` marker template, the `has_Job` and `has_tier1_Job` concepts, and
the `JobAdapter<U>`, `JobAdapterRef<U>` and `JobAdapterRefMut<U>` wrappers;
converting an `Arc` of a type that does not derive from `Job` wraps it in a new
`JobAdapter` object, which reaches that type through `rusty::Arc`'s const
`operator*`, so its hooks must be callable on a const object.
`JobAdapterRef<U>` cannot run a job, because all three hooks are mutable and
each of its overrides throws `std::logic_error`.

`OneTimeJob::new_` takes an owned callback and returns a job that starts ready.
Its `Work()` clears the ready flag before calling the callback and sets the done
flag afterwards, and nothing sets the ready flag again, so a `OneTimeJob` runs
its callback at most once in its lifetime, however often it is submitted.
Create a new one for each run. Submitting one that has already run does not run
it again: it stays queued with `Ready()` false, and while any job waits the
driver re-checks it about every millisecond, waking an otherwise idle poll
thread until the job is removed or the thread shuts down. ([K95](srpc-book.md#k95)) A second
submission of an `Arc` that is still queued is ignored. The worker never uses
`Done()` to reschedule a job.

In C++, `OneTimeJob`'s `done_`, `ready_` and `func_` are public fields, and the
class also has a defaulted default constructor and a fieldwise constructor.
Build it only through `new_`: `OneTimeJob{}` has `ready_` false and an empty
callback, so it never runs, and `OneTimeJob j;` leaves both flags
indeterminate. Do not write the fields after submission; the worker mutates
them through its exclusive dispatch. This submission follows
`tests/client_replay_test.cc`; `poll_thread` is a `rusty::Arc<PollThread>`, and
like that test the file includes `<rusty/arc.hpp>` and uses `using namespace srpc;`.

```cpp srpc-no-compile
auto job = rusty::Arc<OneTimeJob>::new_(OneTimeJob::new_([] {
    // Runs once, in a fiber on the poll thread.
}));
rusty::Arc<Job> submitted = job;  // keep it if the job may be removed later
poll_thread->add(submitted);
```

The driver keeps submitted jobs in a queue, in submission order and keyed by
shared object identity, and starts each ready job in its own stackful fiber in
that order. `PollThread` has no job-removal method; the only route is to send,
on the handle's public `sender_`, a `PollCommand_RemoveJob` holding the same
`rusty::Arc<Job>` that was submitted. Unlike `add`, a send on `sender_` does not
wake the driver, so the removal is applied on the driver's next turn, which
comes within about a millisecond while the job is still queued. ([K99](srpc-book.md#k99))
When the poll thread shuts down, jobs that are ready in its final turn still
start; a job whose `Ready()` is still false is dropped without running. The full
epoll error policy, command ordering, and descriptor-lifetime rules are in the
[Rust I/O chapter](srpc-book.md#6-io-layer-polling-and-connections).

### Protocol and transport access from C++

The [Rust protocol chapter](srpc-book.md#7-rpc-protocol) specifies the common
wire format, frame-size limit, instance IDs, sparse integers, and current
callback-slot limitation. C++ peers use the same native-endian encoding.

The generated proxy writes arguments through `Client::request` and decodes a
successful response through its typed resolver. It checks the response error
before reading return values. Dispatcher wrappers route replies through the
same canonical `sconn_reply` encoder, including deferred and coroutine replies.

#### Generated method IDs

`rpcgen` initially assigns method IDs in `[0x10000000, 0x70000000]` and stores them
in the generated service declaration. On regeneration it reads the existing
header and reuses those IDs. Keep that generated header under version control;
deleting it before regeneration can silently assign incompatible IDs, and
[RPC method ids, and how to not break the wire](#rpc-method-ids-and-how-to-not-break-the-wire)
in chapter 2 lists the other changes that do. The
reserved internal heartbeat ID, `i32::MIN`, lies outside the generator's range.

#### An in-memory channel factory

The in-memory transport is not included by the umbrella, so import
`srpc.inmemory_channel` explicitly. Both endpoints must run in the same process
and share one switchboard. Register the service, then install the factories
before starting or connecting.

This contextual setup fragment requires an existing `Server svr` and owned
client handle `cl`, in a file that includes `<rusty/arc.hpp>` before `srpc.hpp`.
Put the import at file scope and the remaining setup inside
the function that owns them. The separate-process server/client walkthrough
cannot share this switchboard.

```cpp srpc-no-compile
import srpc.inmemory_channel;
using namespace srpc;

auto switchboard = rusty::Arc<InMemorySwitchboard>::new_(InMemorySwitchboard::new_());
auto make_factory = [&]() {
    auto factory = rusty::Arc<InMemoryFactory>::new_(
        InMemoryFactory::new_(switchboard.clone()));
    return make_inmemory_factory_proxy(std::move(factory));
};

svr.set_channel_factory(make_factory());
svr.start(reinterpret_cast<const int8_t*>("inmemory://demo"));
cl->set_channel_factory(make_factory());
cl->connect(reinterpret_cast<const int8_t*>("inmemory://demo"), true);
```

The exact address string selects the listener; no URI scheme is parsed.
Delivery is synchronous and transports complete RPC bodies, so this setup does
not test TCP fragmentation or epoll scheduling. Each frame is delivered on the
thread that sends it, so a fast handler runs on the client's sending thread,
not on the server's poll thread, as the
[Rust request/response flow](srpc-book.md#requestresponse-flow) notes.

The fault-injection helpers described in the
[Rust protocol chapter](srpc-book.md#the-in-memory-transport-for-tests)
(`inmemory_channel_inject_drop_next_sends`,
`inmemory_channel_inject_duplicate_next_sends`,
`inmemory_channel_inject_send_error` and
`inmemory_channel_clear_fault_injection`) take a concrete
`const InMemoryChannel&`. The factory setup above cannot reach one: each
connection it makes is a type-erased `ChannelConnectionProxy` owned by the
client or server. Inject on a raw pair from `make_channel_pair_for_testing`
instead, or write a factory that keeps the client-side
`rusty::Arc<InMemoryChannel>` that `inmemory_listener_accept_for_connect`
returns inside a `rusty::Option`.

```cpp srpc-no-compile
auto [a, b] = make_channel_pair_for_testing("pair://a", "pair://b");
// a's next three sends report success but are not delivered.
inmemory_channel_inject_drop_next_sends(*a, 3);
```

Each inject call sets its count rather than adding to it, and a send rejected
because either side is closed still uses up one armed count.

#### Header and module exposure

`srpc.internal_protocol` needs an explicit import when used directly.
`srpc.hpp` imports `srpc.frame_codec`, which makes `kFrameHeaderSize`,
`kMaxFramePayloadSize`, `FrameHeader`, and `FrameDecodeStatus` visible through
the umbrella. Preserve the project's include-before-`import std` order and
configured module map when combining textual headers and modules.

---

## 7. C++ client bindings

The main book's client chapter describes request, timeout, retry, queue, and teardown behavior. The generated C++ bindings use the same canonical request paths, with C++ handle and callback spellings.

`srpc.hpp` imports `srpc.client`. Add `import srpc.request_options;` when naming request options and `import srpc.load_balancer;` when naming load-balancing strategies. `ClientPool` applies the strategy in `PoolConfig::load_balancing` itself, so pool users need only that enum from `srpc.load_balancer`. Keep textual includes before module imports, as described in the build chapter. `srpc.hpp` does not make `rusty::` names visible: a file that names `rusty::Arc` or another rusty type itself includes the rusty headers it needs, such as `<rusty/arc.hpp>`, before `srpc.hpp` and imports the `rusty` module after it, as chapter 1 describes. A generated service header already includes `<rusty/arc.hpp>`, `<rusty/box.hpp>`, `<rusty/result.hpp>` and `<rusty/async.hpp>`.

### Creating a client and connecting

The raw address pointer is `const int8_t*`. C++ string literals need a cast:

```cpp srpc-no-compile
#include "srpc.hpp"

int main() {
    auto poll = srpc::PollThread::create();
    {
        auto client = srpc::Client::create(poll.clone());
        int32_t error = client->connect(
            reinterpret_cast<const int8_t*>("127.0.0.1:8848"), true);
        if (error == 0) {
            // Issue requests.
            client->close();
        }
    }
    poll->shutdown();
}
```

A successful connect returns zero. With the default TCP factory, the failures are 111 (`CLIENT_ERR_CONNECTION_REFUSED`) for a refused connection, 22 (`CLIENT_ERR_INVALID_ARGUMENT`) for an address that is not a numeric IPv4 `host:port` (so `localhost:8848` and IPv6 addresses fail this way) and also when the kernel reports the host or network unreachable or the address unavailable, and 107 (`CLIENT_ERR_NOT_CONNECTED`) for any other connection failure, including a connect timeout. The default factory dials on the calling thread, so `connect` blocks it for up to the factory's 5000 ms connect timeout; chapter 4's [Channel layer](#channel-layer) shows how to install a `TcpFactory` with another timeout. 125 (`CLIENT_ERR_CANCELED`) means the new connection was closed or replaced before `connect` finished, including while the connected callbacks ran; the client does not install it. The second argument is a legacy client-role flag: `connect` records it, but no code path acts on it, so it does not change behavior. Pass `true`. Preserve the close-before-worker-shutdown ordering from the main book.

The client is a `rusty::Arc<Client>`, and `connection()` returns `rusty::Option<rusty::Arc<ClientConnection>>`. Empty options must be checked before unwrapping. The client's state is synchronized, so application threads and reply callbacks may share one handle.

### Requests and typed futures

The ordinary method is `request(rpc_id, attr, write_fn)`, including for methods without arguments. Use an empty lambda for an empty argument body. The result is `rusty::Result<rusty::Arc<Future>, srpc::i32>`.

This function expects a method with one `i64` input and one `i64` result:

```cpp srpc-no-compile
#include "srpc.hpp"

void call_i64(const srpc::Client& client, int32_t method, int64_t argument) {
    auto submitted = client.request(method, srpc::FutureAttr{},
        [argument](srpc::BinaryWriteArchive& archive) {
            srpc::Serialize_::serialize(argument, archive);
        });
    if (submitted.is_err()) {
        return;
    }
    auto future = submitted.unwrap();
    if (future->get_error_code() != 0) {
        return;
    }
    int64_t answer = 0;
    srpc::deserialize_from(future->get_reply(), answer);
}
```

The generated typed proxy and typed future wrap these same operations. A typed future's `wait()`, `get_error_code()`, and `resolve()` still reach the underlying future's blocking wait. They do not create a cooperative wait or remove the one-second default.

`get_reply()` returns a guard by value. `deserialize_from` consumes it; each call advances the reply cursor. Do not bind a borrowed reference to a temporary guard, or retain a guard while blocking elsewhere. Decode only after `get_error_code()` returned 0, and decode exactly the reply's fields in wire order. `deserialize_from` has no error result: reading past the end of the reply, including reading anything from the empty reply of a timed-out or torn-down future, is a verification failure that panics. In generated C++ the panic throws `rusty::panic::AnyException`; inside a callback that runs on a poll thread it aborts the process.

The generated C++ class exposes methods that remain private in native Rust, including transaction-ID access (`get_xid()`) and `timed_wait`. A C++ caller that has the transaction ID can use `client.handle_free(xid)` to remove a pending map entry after abandoning a request. A timeout itself does not remove it. Every member of the generated client structs is public, including internals that applications should not call: `Future::notify_ready`, `set_timeout_type` and `increment_retry_count`, the `ClientConnection` members ending in `_for_test` or `_for_testing`, and `Client::set_timeout`, `set_time`, `set_rpc_id` and `set_client_mode`. `Client::set_timeout` in particular stores a value that only `timeout()` returns and no request or wait uses, so every future still waits one second by default. For another budget, call `timed_wait(seconds)`, or `set_options` followed by `wait_with_options()`.

`ClientConnection::request_with_admission` is also private in native Rust and public in generated C++; neither `Client` nor a generated proxy calls it. Where `request()` fails a frame the channel refuses with `WouldBlock`, it waits, given a positive admission timeout, for the channel to admit the frame. The TCP channel refuses with `WouldBlock` while the connection's outbound buffer holds at least its high-water amount (4 MiB by default), and `request()` then returns `Err(5)` at once.

```cpp srpc-no-compile
// A member of srpc::ClientConnection; reach it through client->connection().
template<typename F>
FutureResult request_with_admission(int32_t rpc_id, const FutureAttr& attr,
                                    uint64_t admission_timeout_us, F write_fn) const;
```

With `admission_timeout_us` 0 the call is exactly `ClientConnection::request`. A positive timeout needs a running fiber: outside one the call returns `Err(22)` before it encodes anything. It also bypasses the disconnected request queue, so while the connection is down it returns `Err(107)` whatever the buffering configuration. Its other `Err` results are `request()`'s: 16 when the circuit breaker refuses the request, and 107 when the channel is closed or the connection closes or is replaced before the request is registered. Once the checks before encoding pass, `write_fn` runs once; the future is then registered, unless the connection has closed or been replaced meanwhile (the 107 above, returned after `write_fn` ran), and the encoded frame is offered to the channel. After each `WouldBlock` the call checks its deadline, `admission_timeout_us` microseconds from the first offer, then sleeps the calling fiber for the rest of that budget or 1 ms, whichever is less, and offers the same bytes again. Any answer other than `WouldBlock` ends the loop. A refused offer leaves nothing in the channel (TCP refuses before it appends any bytes), and a frame the channel accepts is never offered again. Unlike `request()`, a send failure after registration returns `Ok` with the error on the future: 11 (`CLIENT_ERR_AGAIN`) when the frame is still refused at the deadline, 5 (`CLIENT_ERR_IO`) for any other send error, or 107 when `close()` or a lost connection takes the request during the wait. When the call completes the future itself, the attribute callback runs on the calling fiber before the call returns. The sleeps are fiber sleeps on the thread's own reactor, so the call returns on time only on a fiber of that reactor while a `PollThread` or a `run_loop` caller drives it. ([K81](srpc-book.md#k81)) Only admission waits cooperatively: the returned future's `wait()` and `get_reply()` still block as described above. Keep the `ClientConnection` handle for the whole call, and hold no lock across it.

### Request options

Import the module explicitly. Attempt options and the caller's coordinator wait budget are separate:

```cpp srpc-no-compile
#include "srpc.hpp"
import srpc.request_options;

void retry_call(const srpc::Client& client, int32_t method, int64_t key) {
    auto options = srpc::RequestOptions::with_retry(2, 250);
    options.total_timeout_ms = 2000;
    auto submitted = client.request_with_options(method, options,
        [key](srpc::BinaryWriteArchive& archive) {
            srpc::Serialize_::serialize(key, archive);
        });
    if (submitted.is_ok()) {
        auto future = submitted.unwrap();
        auto caller_wait = options;
        caller_wait.timeout_ms = 2500;
        future->set_options(caller_wait);
        future->wait_with_options();
    }
}
```

`request_with_options` returns `Err` (107) only when `connection()` is empty, which is the case only before the first successful `connect`; `close()` does not empty it. Otherwise it starts a coordinator on its own thread and returns that coordinator's future, which reports every later outcome, including errors from submitting an attempt. After waiting, read the outcome from `get_error_code()`: `wait_with_options()` returns false after a timeout, and also when the coordinator ended on a 107 or 11 submission error, which it records as a connect or request timeout. If the caller's own wait expires first, the coordinator keeps running and can still overwrite the future's error code, so give the caller a larger budget than the chain, as the example does; chapter 10's [Retry options and the caller's wait](#retry-options-and-the-callers-wait) lists every outcome.

Retries need `options.idempotent`, which `with_retry` sets; for options that are not idempotent the coordinator treats `max_retries` as zero. Only an attempt whose response wait times out is retried; any other outcome, including a reply that carries an error code and every submission error, ends the chain with that code, as chapter 10's list shows. The coordinator does not consult `is_retryable_error`. ([K40](srpc-book.md#k40)) Request-level retries do not automatically use the separate idempotency utility.

### Being notified instead of waiting

C++ exposes the callback-taking `FutureAttr` form. The callback receives an owning future handle:

```cpp srpc-no-compile
#include <rusty/arc.hpp>  // declares rusty::Arc, named below
#include "srpc.hpp"
import rusty;

void call_with_completion(const srpc::Client& client, int32_t method) {
    srpc::FutureAttr attr{srpc::FutureCallback::from_callable(
        [](rusty::Arc<srpc::Future> future) {
            if (future->get_error_code() == 0) {
                int32_t value = 0;
                srpc::deserialize_from(future->get_reply(), value);
            }
        })};
    auto submitted = client.request(method, attr,
        [](srpc::BinaryWriteArchive&) {});
    if (submitted.is_err()) {
        // Not sent: handle the error code here.
    }
}
```

When `request()` returns `Err`, handle the error at the call site. Most rejections never reach the callback. Two do: when the disconnected request queue rejects the request (11 on Linux), the callback also runs with that code, and a teardown that races the submission, such as `close()` or a lost connection, can run it with 107 while `request()` returns 5.

The callback runs on whichever thread completes the future. For a reply over TCP, that is the client's poll thread, inside the connection's reader task, so keep the callback short: a slow callback delays everything else on that thread, and a panic in it aborts the process. When the peer closes the connection or the transport fails, every pending future completes with 107 on the poll thread as well. `client->close()`, and the `Client` destructor, which calls `close()`, complete every pending future with 107 synchronously on the caller's thread, running their callbacks before `close()` returns; do not call `close()` while holding a lock that a callback takes. A request held in the disconnected request queue completes with the queue's error (110 when it expires, 11 when it is evicted on overflow, on Linux) on the thread that submits another request or replays the queue; `clear_pending_requests(code)`, and `set_buffering_config`, which discards queued requests with 103, complete them on the caller's thread. The future returned by `request_with_options` completes on its coordinator thread. `Client::request_with_options` attaches no attribute callback; the public `ClientConnection::request_with_options` takes one, and skips it when the coordinator ends on a timeout or on a 107 or 11 submission error.

The attribute callback does not run at all once a wait on the same future has timed out. `wait()`, `get_error_code()` and `get_reply()` wait one second, and when that expires the future is marked timed out for good, so a later reply or teardown no longer reaches the callback. Do not combine the callback with a blocking wait on the same future that can expire. The additional `add_completion_callback` form runs before the attribute callback, and it still runs after such a timeout, while the future reports not ready. It rejects registration once the future is ready or timed out, so installing it after submission races completion.

The callback-taking `FutureAttr` form and `add_completion_callback` are not public in native Rust. Rust applications use `request_async` for callback-based completion.

`request_async` accepts the generated callable alias directly, with signature `void(int32_t, const uint8_t*, size_t)`. It retains the same 16,384 callback slots, borrowed payload lifetime, and absence of retry, buffering, and timeout support described in the main book. Its callback runs on the poll thread for a TCP reply or a lost connection, and `close()` or the `Client` destructor calls every pending one with `(107, nullptr, 0)` on the caller's thread.

### Client pool and generated proxies

`ClientPool::new_(optional_poll, config)` returns a value. Both arguments are required; use `.` for its methods. The pool shuts down even a caller-supplied worker when destroyed.

The following is a contextual fragment for a translation unit that already includes its generated `demo.h` and owns `poll`:

```cpp srpc-no-compile
// Put this import at file scope, after textual includes.
import srpc.load_balancer;

// In a function:
auto config = srpc::PoolConfig::defaults();
config.min_connections = 2;  // clients the pool opens per address
config.load_balancing = srpc::LoadBalancingStrategy::ROUND_ROBIN;
auto pool = srpc::ClientPool::new_(rusty::Some(poll.clone()), config);
auto selected = pool.get_client("127.0.0.1:8848");
if (selected.is_some()) {
    auto client = selected.unwrap();
    demo::DemoProxy proxy(const_cast<srpc::Client*>(client.get()));
    // Keep client owned throughout every use of this borrowing proxy.
}
```

On a miss, the pool opens exactly `min_connections` clients for the address and never grows toward `max_connections`. With the default of one client, the strategy has nothing to choose between.

The generated proxy constructor takes a non-const `srpc::Client*`, although the proxy calls only the `const` method `request`. `rusty::Arc::get()` returns `const Client*`, hence the `const_cast`. The proxy borrows that pointer and does not extend the client's lifetime. ([K136](srpc-book.md#k136)) Selection and health semantics, including the missing automatic latency samples, are covered in the main book.

---

## 8. C++ server bindings

### Generated services and manual services

The C++ IDL generator emits a service class with virtual application handlers, a non-const registration method, and a const dispatch method. It does not derive that generated class from `srpc::Service`. Register its owned implementation with `reg_service_typed(rusty::make_box<MyService>())`. That call wraps the box in `srpc::ServiceBoxShim<T>`, which implements `srpc::Service` by forwarding `__reg_to__` and `__dispatch__` to your class.

Handler overrides must retain the generated `const` qualification. [Choosing how each method is dispatched](#choosing-how-each-method-is-dispatched) lists the method modes, and [What the generated header contains](#what-the-generated-header-contains) shows part of a generated class; `tests/benchmark_service.h` is a complete generated header. Native Rust instead implements the actual `Service: Send + Sync` trait.

A hand-written C++ service can inherit `srpc::Service` and supply both methods itself. This one registers a single method that echoes its `i32` argument:

```cpp srpc-no-compile
#include <rusty/arc.hpp>
#include <rusty/box.hpp>
#include <rusty/option.hpp>
#include "srpc.hpp"
import rusty;

struct ManualService : srpc::Service {
    static constexpr int32_t kEcho = 0x10000001;

    int32_t __reg_to__(srpc::Server& server, size_t index) override {
        return server.reg_rpc(kEcho, index);
    }

    void __dispatch__(
        int32_t rpc_id,
        rusty::Box<srpc::Request> request,
        srpc::WeakServerConnection connection) const override {
        (void)rpc_id;  // kEcho is the only ID this service registers.
        int32_t value = 0;
        srpc::BinaryReadArchive args(srpc::make_source_proxy_buffer(&request->src));
        srpc::Deserialize_::deserialize(value, args);
        if (args.failed()) {
            srpc::reject_malformed_request(*request, connection);
            return;
        }
        auto live = connection.upgrade();
        if (live.is_some()) {
            live.unwrap()->reply(*request, 0, [value](srpc::BinaryWriteArchive& out) {
                srpc::Serialize_::serialize(value, out);
            });
        }
    }
};
```

Register it before `start` with `server.reg_service(rusty::make_box<ManualService>())`. `__reg_to__` claims each method ID with `reg_rpc`, which runs `__dispatch__` in a new fiber per request, or with `reg_fast_rpc`, which runs it inline on the poll thread, where it must not block. The decode, `failed()` and `reject_malformed_request` steps are the ones the generated wrappers use; `reject_malformed_request` sends a header-only reply with error 22. `failed()` reports only invalid UTF-8 decoded into a `rusty::String`. A request with too few argument bytes does not set it: the read fails an internal `verify` check and panics instead. The dispatch path does not catch that panic, so on a TCP server it ends the server process, for a fiber method and for a fast method alike; [Assertion failures in generated C++](#assertion-failures-in-generated-c) says how.

The server dispatches through shared `const` access to each service and holds no mutable borrow across a handler, so a handler suspended in a fiber does not keep other requests out of the same service. Handlers synchronize their own mutable state and must release application locks before a fiber suspends.

### Registration collisions

The generator chooses method IDs in `0x10000000` through `0x70000000` and reuses IDs from the previous generated header. Preserve that header when stable IDs matter; chapter 2's [RPC method ids, and how to not break the wire](#rpc-method-ids-and-how-to-not-break-the-wire) lists what else reassigns IDs. IDs are kept distinct only within one generator run, so two separately generated headers can contain the same ID.

`reg_rpc` and `reg_fast_rpc` return 17 when the ID is already registered. On the first nonzero result, the generated `__reg_to__` jumps to a rollback that calls `unreg` for every method ID of the service, including the ID that just collided and any IDs it never reached. `unreg` does not check which service owns an ID, so the rollback also removes mappings that an earlier service registered successfully. ([K23](srpc-book.md#k23)) Registering the same generated service twice shows the full effect: the second `__reg_to__` fails on its first ID, its rollback removes every ID of the first registration, and each method of that service then answers error 2 (`ENOENT`) while `service_count()` still counts both copies. `reg_service`, `reg_service_typed` and `reg_service_proxy` discard the value `__reg_to__` returns, log nothing, and store the service anyway. ([K23](srpc-book.md#k23)) A method that unexpectedly returns error 2, with a "no handler for rpc_id" warning in the log (logged only the first time each ID misses in the process), can therefore be a registration collision. This rollback is part of the generated `__reg_to__`; a hand-written `__reg_to__` controls its own registration logic.

### Lifecycle and replies

Construct a server with `Server::new_(rusty::Some(poll.clone()))`. Register services, then call `start` once. Its address parameter is `const int8_t*`, so cast the address as for a client.

`start` returns -1 on failure, and what survives depends on where it failed. A null address fails before anything is consumed, so the registrations remain; registering the same services again would collide with them as described above. A failure to create the listener or to bind happens after `start` has moved the registrations into a new service context, which it then discards: `service_count()` returns 0 and `addr()` panics. Constructing a new `Server` is the retry that is correct in every case; re-register on the same server only when `service_count()` is 0.

`start` has no already-started guard. A second call freezes whatever was registered since the first call into a new context. If it binds, it replaces the stored listener without closing the first one, and `stop_accepting` and the destructor close only the new listener. The first listener goes on serving the old context until the `Server` is destroyed and holds its port until the `PollThread` shuts down. If the second bind fails, `start` returns -1 and clears the published context: `addr()` and `for_each_service()` then panic, the services registered between the two calls are lost, and the first listener keeps serving until `stop_accepting` or the destructor closes it. ([K27](srpc-book.md#k27))

Pass an explicit millisecond argument to `drain` and `graceful_shutdown`. `kDefaultDrainTimeoutMs` is 30,000; the C++ methods do not supply a default argument.

`drain(timeout_ms)` blocks the calling thread, sleeping about a millisecond between checks, until no request is pending or the timeout passes, and returns whether the count reached zero. A request counts as pending from the moment its transaction ID is parsed until its `Request` box is destroyed. Neither `drain` nor `graceful_shutdown` stops dispatch on connections that are already accepted. `stop_accepting` closes only the listener, so requests that keep arriving on open connections are dispatched, answered and counted as pending during the drain, and they are still served after `graceful_shutdown` returns. ([K22](srpc-book.md#k22)) Under steady traffic from connected clients, a drain can therefore run to its timeout. `graceful_shutdown` also ignores the drain result: it runs the shutdown hooks and reaches `STOPPED` even when the drain timed out with handlers still running.

When the outcome matters, call `stop_accepting()` and then `drain()` yourself and check the result. Keep that order: `stop_accepting` does nothing once the phase has left `RUNNING`, so after a `drain` that ran first, neither `stop_accepting` nor `graceful_shutdown` closes the listener. A `drain` after an earlier drain does not wait again; it only reports whether the count is zero at that moment. Do not call `drain` from a handler: the handler's own request is still pending, so the poll thread blocks until the timeout.

Destroying the `Server` closes every accepted connection and queues the listener's close as a job on its `PollThread`, so the poll thread must outlive the server: close clients, destroy the server, then call `poll->shutdown()`. Run `start`, `stop_accepting`, `drain` and `graceful_shutdown` on the thread that owns the `Server`. [Shutdown and native synchronization](#shutdown-and-native-synchronization) describes the one cross-thread handshake, `do_shutdown` with `wait_for_shutdown`.

`ServerReplyFn` lowers to `rusty::Function<void(BinaryWriteArchive&)>`. For `ServerConnection::reply`, a populated callable writes a body and `srpc::ServerReplyFn{}` makes a header-only reply. For example, this function reports an error when the weak connection is still upgradeable:

```cpp srpc-no-compile
#include "srpc.hpp"

void reply_error(
    const srpc::Request& request,
    const srpc::WeakServerConnection& weak,
    int32_t error) {
    auto connection = weak.upgrade();
    if (connection.is_some()) {
        connection.unwrap()->reply(request, error, srpc::ServerReplyFn{});
    }
}
```

`DeferredReply::new_` takes its writer as the same callable type, but there an empty callable means the reply was already sent: `reply()` and `reply_error()` each log a warning and send nothing. A deferred reply without a body needs a writer that writes nothing, such as `[](srpc::BinaryWriteArchive&) {}`. The generated deferred wrappers always pass a non-empty writer.

Generated deferred handlers own their request through `DeferredReply`. `reply()` or `reply_error(code)` sends at most once; a later call logs a warning and sends nothing. Destroying the handle runs its cleanup callback, but if neither method was called it sends nothing, and the call ends only at the caller's own timeout or when the connection closes. ([K29](srpc-book.md#k29)) Call `reply_error` on every path that abandons a request. Sending does not destroy the handle or release its pending-request guard, so keep completed deferred handles short-lived so that drain can finish.

C++ callable erasure does not enforce Rust's `Send` constraints. Do not use that difference to move a fiber-local deferred reply across execution threads. `run_async` on the reply and on the connection runs the callable inline on the calling thread and returns 0; it does not provide a worker pool. The connection form returns 22 for an empty callable. `DeferredReply::run_async` does not check, and calling an empty `rusty::Function` aborts the process.

---

## 9. C++ serialization

The native chapter covers the wire format, descriptor behavior, length limits, and registry semantics. C++ adds open-ended ADL dispatch and standard-library container adapters.

### Archives and primitive dispatch

`srpc.hpp` imports `srpc.serializable`. The C++ ADL support and the STL adapters are compiled into that module, so there is no serialization header to include. `srpc.hpp` itself textually includes only `<memory>`, `<queue>` and `<stack>`, so include the standard header of every container you name, such as `<map>`, `<list>`, `<set>`, `<unordered_map>` or `<unordered_set>`, before `srpc.hpp`. A borrowed memory archive uses the named proxy constructors:

```cpp srpc-no-compile
#include "srpc.hpp"

void round_trip() {
    srpc::BufferSink sink{};
    {
        srpc::BinaryWriteArchive archive(srpc::make_sink_proxy_buffer(&sink));
        srpc::Serialize_::serialize(int32_t{42}, archive);
    }
    srpc::BufferSource source =
        srpc::BufferSource::new_(sink.bytes.data(), sink.bytes.size());
    int32_t value = 0;
    {
        srpc::BinaryReadArchive archive(srpc::make_source_proxy_buffer(&source));
        srpc::Deserialize_::deserialize(value, archive);
    }
}
```

The proxies borrow. Keep their targets unmoved and live, and leave the source's backing bytes unchanged until the archive dies. `FdSink::new_(fd)` and `FdSource::new_(fd)` also borrow their descriptor. They perform unbuffered leaf I/O.

For another byte interface, derive a class from `srpc::SinkBase` and override `void write_bytes(const uint8_t* p, size_t n)`, or from `srpc::SourceBase` and override `size_t read_bytes(uint8_t* p, size_t n)`. A `rusty::Box` of that class converts to `SinkProxy` (`rusty::Box<SinkBase>`) or `SourceProxy`. `write_bytes` returns no status, so the archive never checks a write; an exception it throws propagates out of `Serialize_::serialize`. Each read a decoder makes is a single `read_bytes` call, and a count below `n` fails as a truncated read, so a source must supply all `n` bytes unless its input has ended.

Use `srpc::Serialize_::serialize(value, archive)` and `srpc::Deserialize_::deserialize(value, archive)` for primitive and container values. Generated struct stream operators do not provide a generic `archive << primitive` interface.

Let the dispatchers deduce the type. An explicit template argument converts the value before any encoding is chosen: `srpc::Serialize_::serialize<uint8_t>(int32_t{300}, archive)` writes the single byte `0x2c`, `srpc::Serialize_::serialize<int32_t>(true, archive)` compiles and writes four bytes, and `srpc::Serialize_::serialize<uint8_t>(e, archive)` on an unscoped enumeration with its own pair writes the converted integer without calling that pair. ([K133](srpc-book.md#k133))

### C++ container support

| C++ type | Encoding |
|---|---|
| Fixed-width integers `int8_t` … `int64_t`, `uint8_t` … `uint64_t` | Raw native-endian bytes |
| `double` | Eight host-representation bytes |
| `srpc::v32`, `srpc::v64` | Signed SparseInt ([`v32` and `v64`](srpc-book.md#v32-and-v64)) |
| `std::string` | `v64` byte length, then the bytes; decoding accepts any bytes |
| `rusty::String` | Same encoding; decoding requires valid UTF-8 |
| `std::string_view` | Same encoding, write side only |
| `std::pair<A, B>` | First field followed by second |
| `std::tuple<A, B>` | Same as `std::pair` |
| `std::vector`, `std::list`, `std::set`, `std::unordered_set` | `v64` count, then the values |
| `std::map`, `std::unordered_map` | `v64` count, then key/value pairs |
| `rusty::Vec`, `rusty::BTreeSet`, `rusty::BTreeMap` | Matching canonical collection encoding |

A canonical encoding is one the canonical Rust trait provides: the fixed-width integers, `double`, `srpc::v32`/`srpc::v64`, `rusty::String`, and the `rusty::` collections and two-element `std::tuple`. The elements of every container, pair and tuple in the table can be any type that `Serialize_::serialize` and `Deserialize_::deserialize` accept (decoding a collection also needs default-constructible elements and, for a set or map, ordered or hashable keys), so a `rusty::Vec<std::string>`, a `rusty::Vec` of your own type and a `std::vector` of it all work. A container of a type that is not accepted, such as `std::vector<bool>`, is not accepted either. An STL container is written by the `serialize` that argument-dependent lookup finds for the container itself, so an unconstrained `serialize` template in the element type's namespace is called for the container too; constrain such a template to the types it handles. ([K143](srpc-book.md#k143))

C++ decoders default-construct collection elements and clear the destination. STL map decoders keep the first value for a duplicate key; the `rusty::BTreeMap` and `rusty::HashMap` decoders, in C++ as in native Rust, keep the last. Do not depend on a duplicate-key payload producing the same map in both container families. ([K76](srpc-book.md#k76))

`std::string` and `rusty::String` share an encoding but not a decoder. The `rusty::String` decoder, like native Rust's `String`, rejects invalid UTF-8: it clears the destination, records `DecodeError::InvalidUtf8` on the archive, and later `Deserialize_::deserialize` calls on that archive return without reading, although one given a `std::string` directly still empties it. `failed()` reports only this error; check it after decoding. The `std::string` decoder accepts any bytes. IDL `string` fields are generated as `std::string`, so a generated C++ service does not reject a `string` argument for invalid UTF-8, while a Rust peer that decodes the same bytes into `String` records `InvalidUtf8`. Put binary data in a `std::string` only when every peer decodes it as bytes; the main book's [failure model](srpc-book.md#failure-model) covers the native side.

There is no decoder for `std::string_view`. `bool`, `char`, `float`, `long long` and `unsigned long long` (distinct types from `int64_t` and `uint64_t` on LP64 Linux), and pointers, including `const char*` and string literals, have no encoding, and none of them compiles in either direction, although most of them convert implicitly to a type that has one. Convert the value explicitly to a fixed-width integer, `double` or `std::string`, and decode that same type. An enumeration needs its own `serialize`/`deserialize` pair, described below, or an explicit cast. Unordered iteration is not a stable encoded ordering.

In a consumer translation unit, `has_Serialize` and `has_Deserialize` are false for a `rusty::HashSet<T>` or `rusty::HashMap<K, V>`, and neither `Serialize_::serialize` nor `Deserialize_::deserialize` compiles for one: the `rusty::HashSet<T>` and `rusty::HashMap<K, V>` that `import rusty;` provides default the hasher to `RandomState`, while SRPC's generated impls cover the hasher its own modules use, so they are different types. ([K134](srpc-book.md#k134)) No registered C++ test exercises those impls. Choose ordered runtime containers or STL containers for that C++ use. Native Rust `HashMap` and `HashSet` encoding is supported and tested.

`srpc::Serialize` and `srpc::Deserialize` are type-erased interfaces. `SerializeAdapter<T>`, `SerializeAdapterRef<T>` and `SerializeAdapterRefMut<T>`, and their `Deserialize` counterparts, implement them over an owned value, a const reference and a mutable reference; no client or server API requires them. The concepts `srpc::serialize_adapter_supported<T>` and `srpc::deserialize_adapter_supported<T>` are the adapters' declared support contract. `serialize_adapter_supported<T>` holds whenever `srpc::has_Serialize<T>` does, and `deserialize_adapter_supported<T>` whenever `srpc::has_Deserialize<T>` does, so both hold for `Point3` below and for STL containers of it. Both also hold for a class derived from the interface and for STL pairs, maps and sequences of such classes (for decoding a map or sequence, the elements must also be default-constructible and the keys ordered or hashable). ([K139](srpc-book.md#k139)) An owning `SerializeAdapter<U>` or `DeserializeAdapter<U>` dereferences a pointer-like `U`, one with `operator->` and `operator*`, only when `U` itself is not serializable in that direction: a handle with its own pair is written by that pair, and a `rusty::Arc<int32_t>` is written as its `int32_t`. So an adapter template can still instantiate for a type the concepts reject. A `DeserializeAdapterRef` holds a const reference and cannot decode. Its `deserialize` calls `std::abort` for `std::string` and for the STL pairs and containers that satisfy the concept, and throws `std::logic_error` for every other type.

### Your own C++ types

Put a free `serialize` and `deserialize` pair in the type's namespace:

```cpp srpc-no-compile
#include "srpc.hpp"

namespace geometry {
struct Point3 {
    double x{};
    double y{};
    double z{};
};

inline void serialize(const Point3& value, srpc::BinaryWriteArchive& archive) {
    srpc::Serialize_::serialize(value.x, archive);
    srpc::Serialize_::serialize(value.y, archive);
    srpc::Serialize_::serialize(value.z, archive);
}

inline void deserialize(Point3& value, srpc::BinaryReadArchive& archive) {
    srpc::Deserialize_::deserialize(value.x, archive);
    srpc::Deserialize_::deserialize(value.y, archive);
    srpc::Deserialize_::deserialize(value.z, archive);
}
}
```

`Serialize_::serialize` and `Deserialize_::deserialize` choose an encoding by type. A type with a canonical encoding, as listed above, uses it. Any other type is serializable when argument-dependent lookup finds a callable `serialize(const T&, srpc::BinaryWriteArchive&)` for it, and deserializable when it finds a callable `deserialize(T&, srpc::BinaryReadArchive&)`; the value is then written or read by whichever overload that lookup picks, in both directions. SRPC's own pairs serve `std::string`, `std::string_view` (write only), STL pairs, maps and sequences whose elements are serializable, `AnyMessage` and envelopes; your pairs serve your types. That lookup is a dependent unqualified call behind an ordinary-lookup poison declaration, so the overload must be in the value's namespace or the archive's namespace. Hidden friends also work, and are how the generator handles request/response structs nested in a service class. The overload may be reached through an implicit conversion or a base class: a class derived from `Point3` is written by `Point3`'s pair, and a class with `operator std::string` is written as a string. A conversion that yields a temporary serves only encoding, because `deserialize` takes a non-const reference: the class with `operator std::string`, or an unscoped enumeration written through the pair of a class it converts to, encodes but does not decode. `srpc::has_Serialize<T>` and `srpc::has_Deserialize<T>` report whether a type is serializable in each direction, by either route.

A type with neither does not compile, and the error appears at instantiation. A conversion to a type with a canonical encoding does not count, because the canonical encodings are not found by that lookup: `bool`, `char`, `float`, and an unscoped enumeration or a class whose only route is a conversion to an integer, such as `operator int`, are rejected, whether the value is an rvalue or a const or non-const lvalue. A canonical collection or `std::tuple` of serializable elements always uses its canonical encoding, even when you declare an overload of your own for it, such as `serialize(const rusty::Vec<Point3>&, srpc::BinaryWriteArchive&)`; that overload is not called.

Declare a type's pair before the type, or anything that contains it, is first serialized, deserialized or tested with `has_Serialize`/`has_Deserialize` in a translation unit; generator output does, because it emits each struct's pair right after the struct. What `has_Serialize` and `has_Deserialize` report for the type is fixed at that first use. A type whose pair is declared later still encodes and decodes on its own, but a later `rusty::` collection or `std::tuple` of it does not compile in that translation unit, and a later owning `SerializeAdapter` of a pointer-like type writes its pointee instead of calling the type's pair. ([K132](srpc-book.md#k132)) Declare the pair the same way in every translation unit: a program in which either concept gives a different answer for one type at two points is ill-formed, with no diagnostic required.

The generator emits these free functions and small stream-operator forwarders for IDL structs. For a custom type in an IDL header section, declare both the type and its functions together. That section is emitted at global scope, outside the IDL's namespace. A global overload for a type declared only inside `namespace demo` will not become visible through ADL.

### Dynamic payloads

A C++ payload supplies `save`, `load`, and `kind` members and is default-constructible. The erased holder records its type for checked recovery:

```cpp srpc-no-compile
#include <rusty/arc.hpp>
#include <rusty/box.hpp>
#include <rusty/option.hpp>
#include <string>
#include "srpc.hpp"

struct GraphPayload {
    static constexpr int32_t kKind = 60;
    int32_t node_count{0};
    std::string label;

    void save(srpc::BinaryWriteArchive& archive) const {
        srpc::Serialize_::serialize(node_count, archive);
        srpc::Serialize_::serialize(label, archive);
    }
    void load(srpc::BinaryReadArchive& archive) {
        srpc::Deserialize_::deserialize(node_count, archive);
        srpc::Deserialize_::deserialize(label, archive);
    }
    int32_t kind() const { return kKind; }
};

static int registered_graph =
    srpc::SerializableRegistry::reg<GraphPayload>(GraphPayload::kKind);
```

Registration takes an explicit kind and returns zero, which permits static-initialization registration. Registering a kind again replaces its factory. Missing kinds panic on creation; [Decode failures and panics](#decode-failures-and-panics) says what a panic is in C++. The helper base `Serializable<KIND>` supplies `kind()` and `static_kind()`; its kind must be nonzero. Application payloads need not inherit that base.

Do not derive a class from `srpc::SerializableBase`, the erased holder interface, and do not store such an object in an `AnyMessage` or return one from a registry factory. The Rust trait is sealed so that SRPC's own payload holder is its only implementation; the C++ class is not, and typed unpacking trusts an object's `payload_type_id()` and then casts the object to that holder.

Import `srpc.any_message` or `srpc.serializable_envelope` explicitly; neither is in the umbrella. Those C++ types have ADL serialization helpers, unlike their native Rust types, which require explicit `save` and `load` calls. Decode them through `Deserialize_::deserialize`, which skips them once the archive has failed; an envelope's own `load` does not check `failed()` and reads a kind from wherever the stream stands.

This contextual fragment assumes `GraphPayload` above, including its `rusty` includes. Through `srpc.hpp` alone, `rusty::Arc` is reachable but its name is not visible, so spelling it needs `<rusty/arc.hpp>` ([What the umbrella header gives you](#what-the-umbrella-header-gives-you)):

```cpp srpc-no-compile
// File scope, after textual includes:
import srpc.any_message;

// In a function, before the first pack or load:
srpc::reg_any_message_as<GraphPayload>("demo.GraphPayload");
GraphPayload payload;
payload.node_count = 42;
auto message = srpc::AnyMessage::pack<GraphPayload>(
    rusty::Arc<GraphPayload>::make(payload));
auto recovered = message.unpack<GraphPayload>();
if (recovered.is_some()) {
    auto shared = std::move(recovered).unwrap();
}
```

Name aliases and unchecked `pack_as` have the same type-checking caveats as the native implementation. Check the unpacking result. As natively, saving an `AnyMessage` without a payload succeeds and writes only the name, and the receiver cannot decode those bytes correctly; build messages with `pack` or `pack_as`. The main book also describes why registry factories must return fresh ownership for loading.

For a typed numeric envelope, specialize the C++ membership marker in `namespace srpc`:

```cpp srpc-no-compile
// Context: GraphPayload is defined above. Import at file scope.
import srpc.serializable_envelope;

struct MyCommands {};
namespace srpc {
template <>
struct PayloadMember<MyCommands, GraphPayload> {
    static constexpr bool value = true;
    static constexpr int32_t KIND = GraphPayload::kKind;
};
}
using MyEnvelope = srpc::SerializableEnvelope<MyCommands>;
```

`pack<T>(value)` copies, `pack_aliased<T>(arc)` shares, `unpack<T>()` returns a nullable raw pointer, and `unpack_shared<T>()` and the free function `srpc::marshallable_cast<T>(envelope)` return an optional owning handle. The compile-time marker controls typed operations; loading still consults the global numeric registry without validating set membership. The encoded kind comes from the payload, not the marker constant. Keep all three kind declarations consistent.

Create an empty envelope with `MyEnvelope{}`. A local `MyEnvelope envelope;` leaves its public `kind_` field uninitialized. `clone()` shares the payload rather than copying it, and `==` compares holder identity, not payload contents: two envelopes are equal only when both are empty or both share one holder. Saving an empty envelope panics.

### Decode failures and panics

A panic in generated C++ is a thrown C++ exception. A failed verification prints a stack trace to stderr and throws `rusty::panic::AnyException`, which derives from `std::runtime_error`. In serialization that covers:

- a truncated read (`BinaryReadArchive::read_or_abort` throws, despite its name);
- an unknown numeric kind, in `SerializableRegistry::create` or while loading an envelope;
- an unknown type name while loading an `AnyMessage`;
- an `AnyMessage` name that is already registered, or `AnyMessage::pack<T>` for a type with no registered name;
- saving an empty envelope.

Loading into a holder whose payload has another owner, an `Arc` or a `Weak`, fails an `unwrap` and throws a plain `std::runtime_error`. An `FdSink` or `FdSource` I/O error other than `EINTR`, or an `FdSink` write that returns zero, calls `std::abort`, which cannot be caught. An `FdSource` that reaches end of file returns a short read, which then fails as a truncated read. Invalid UTF-8 in a `rusty::String` does not throw; it is recorded on the archive, as described above. SRPC's request and reply dispatch does not catch these exceptions; chapter 4's [Serialization](#serialization) section says what a truncated request or reply does to a TCP server or client, and [Assertion failures in generated C++](#assertion-failures-in-generated-c) says where such an exception ends.

An exception that escapes the initializer of a namespace-scope static calls `std::terminate`. Unlike numeric registration, `reg_any_message_as` throws on a duplicate name, so an `AnyMessage` registration line in a header included by two translation units terminates the program at startup. A single static `AnyMessage` registration does not work either: in a program that links `libsrpc.a` after its own objects, as a CMake target that links `srpc` does, the name registry of `srpc.any_message` is initialized after the program's static initializers, and that initialization empties it. A name registered from a static initializer is then missing when `main` starts, and `AnyMessage::pack` for its type panics. ([K126](srpc-book.md#k126)) A numeric registration made from a static initializer is kept. Register each `AnyMessage` name once, at run time, before the first `pack` or load, as in the example above.

---

## 10. C++ reliability configuration

The reliability behavior is documented in the main book's [Reliability features](srpc-book.md#11-reliability-features) chapter. This chapter covers the C++ spellings and the parts of the contract that are specific to C++. These additional modules must be imported when their types are named:

```cpp srpc-no-compile
#include "srpc.hpp"
import srpc.reconnect_policy;
import srpc.circuit_breaker;
import srpc.heartbeat;
import srpc.connection_metrics;
import srpc.load_balancer;
import srpc.request_options;
```

`srpc.connection_state`, `srpc.errors`, and `srpc.request_queue` are already in the umbrella. `BufferingConfig`, `DisconnectBehavior`, `KeepaliveConfig`, and `PoolConfig` belong to `srpc.client`.

Rust constructors named `new` are spelled `new_` in C++. Setters take the config by const reference without Rust's explicit borrow syntax. The fields and presets of every config struct are listed in [Configuration structs and their defaults](#configuration-structs-and-their-defaults). A new `Client` starts with these settings:

| Setting | Initial value | Held by | Setter |
|---|---|---|---|
| Reconnect policy | `ReconnectPolicy::conservative()`, the same values as `new_()`: automatic reconnect on, five retries | `Client`, staged | `set_reconnect_policy` |
| TCP keepalive | `KeepaliveConfig::new_()`: enabled, applied as TCP socket options when the channel binds | `Client`, staged | `set_keepalive` |
| Heartbeat | `HeartbeatConfig::disabled()` | `Client`, staged | `set_heartbeat` |
| Circuit breaker | `CircuitBreakerConfig::disabled()` | `Client`, staged | `set_circuit_breaker` |
| Buffering | `BufferingConfig::defaults()`: enabled, `QUEUE`, 1000 requests, 30 s TTL | each connection | `set_buffering_config` |
| Server-restart callback | none | each connection | `set_on_server_restart` |

The four staged setters store the value on the `Client` and also update a live connection. Every `connect()` applies the stored values to the connection it creates, so they can be set before or after connecting. Buffering and the restart callback have no staged copy. Their `Client` setters do nothing until a `connect()` has returned 0, and each explicit `connect()` creates a new connection with default buffering and no restart callback, so set both again after every `connect()` that returns 0. `reconnect()`, `try_reconnect_if_needed()` and automatic reconnect reuse the connection and keep them. Do not set them from `on_connected`: during an explicit `connect()` it runs before the new connection is published, so on a first connect the call does nothing and on a later one it configures the connection that is being replaced. ([K58](srpc-book.md#k58))

---

### Checked request and reliability examples

No build gate compiles the `srpc-compile*` fences in this section; chapter 5 describes how to syntax-check them by hand with `tests/rpc_docs_snippet_compile_test.py`.

These function-body examples use the imports below. In examples with a `client` variable, it is a non-null `const srpc::Client*` whose owning `rusty::Arc<srpc::Client>` remains alive throughout the call. The request example also assumes an application RPC ID named `RPC_METHOD_ID` and an `int32_t arg1` argument.

```cpp srpc-no-compile
#include "srpc.hpp"
import srpc.circuit_breaker;
import srpc.connection_metrics;
import srpc.heartbeat;
import srpc.reconnect_policy;
import srpc.request_options;
```

#### Retry options and the caller's wait

This fragment calls an already connected client. The operation must be safe to repeat before setting `idempotent`; without it the coordinator forces `max_retries` to zero. The caller's wait budget covers the attempt chain, here four 500 ms attempts plus backoff; the coordinator retains its own copy of the attempt options.

```cpp srpc-compile-client
auto options = srpc::RequestOptions::defaults();
options.timeout_ms = 500;
options.max_retries = 3;
options.idempotent = true;

auto submitted = client->request_with_options(RPC_METHOD_ID, options,
    [arg1](srpc::BinaryWriteArchive& archive) {
        srpc::Serialize_::serialize(arg1, archive);
    });
if (submitted.is_ok()) {
    auto future = submitted.unwrap();
    auto caller_wait = options;
    caller_wait.timeout_ms = 5000;
    future->set_options(caller_wait);
    if (future->wait_with_options()) {
        auto retries = future->get_retry_count();
        auto error = future->get_error_code();
        (void)retries;
        (void)error;
    }
}
```

Only an attempt whose own wait times out is retried. ([K40](srpc-book.md#k40)) Every other outcome ends the chain at once:

- a reply, whatever its error code, including an application code or a 104 or 110 that the handler sent;
- an attempt that the client fails itself, such as 107 when a transport failure drains pending requests, or 110 when the offline queue expires it;
- a submission error: 16 (circuit open), 5 (dispatch failure), 107 (not connected and not queued, for example with buffering disabled) or 11 (rejected by the offline queue).

`wait_with_options()` returns true when the chain ended with a completed attempt, whatever its error code, or with submission error 16 or 5, so check `get_error_code()` before reading the reply. It returns false when the caller's own budget expired, when the last attempt timed out or the total budget ran out (`get_timeout_type()` is `RESPONSE_TIMEOUT` or `TOTAL_TIMEOUT`), or when submission failed with 107 (`CONNECT_TIMEOUT`) or 11 (`REQUEST_TIMEOUT`).

A false return caused by the caller's own budget does not stop the coordinator. It keeps running and still writes its result into the same future: the final error code (0 on success), the retry count, the reply when that code is 0, and, when the chain ends without a completed attempt, the timeout type. A read made after the false return can therefore contradict it, so treat the false return itself as the outcome. ([K42](srpc-book.md#k42))

If the connection is down while the chain runs and buffering is in its default `QUEUE` mode, each attempt waits in the offline queue. Abandoning a timed-out attempt touches only the pending-reply map, so its queued copy stays. A successful reconnect within the queue's TTL sends every remaining copy, and the server can run the operation once per attempt after the caller has already seen a timeout. The same holds for a single attempt and for a plain `request()` whose wait expired. ([K56](srpc-book.md#k56))

#### Staged and live connection settings

The example stages the first four settings, then configures the connection that `connect()` has just created. `BufferingConfig::disabled()` makes a request issued while disconnected fail at once with 107 instead of waiting in the offline queue. Replacing the buffering config fails every request already in the offline queue with 103.

```cpp srpc-compile-client
client->set_reconnect_policy(srpc::ReconnectPolicy::conservative());
client->set_keepalive(srpc::KeepaliveConfig::aggressive());
client->set_heartbeat(srpc::HeartbeatConfig::defaults());
client->set_circuit_breaker(srpc::CircuitBreakerConfig::defaults());

int32_t error = client->connect(
    reinterpret_cast<const int8_t*>("127.0.0.1:8080"), true);
if (error == 0) {
    // Per-connection settings: repeat them after every successful connect().
    client->set_buffering_config(srpc::BufferingConfig::disabled());
    client->set_on_server_restart([](uint64_t old_id, uint64_t new_id) {
        // The server instance ID changed from old_id to new_id.
        (void)old_id;
        (void)new_id;
    });
}
```

The restart callback takes the old and new `uint64_t` server instance IDs. It runs on the thread that decodes the reply, which for TCP is the poll thread. Unlike the lifecycle callbacks below, it is not exception-guarded, so do not let an exception escape it. Passing `nullptr` to `set_on_server_restart` removes it.

#### Reconnect policy

A zero retry limit means unlimited reconnect attempts. Jitter applies after the delay cap and multiplies the delay by a factor in [0.5, 1.5], so a sampled delay can reach 1.5 times `max_delay_ms`.

```cpp srpc-compile
auto policy = srpc::ReconnectPolicy::new_();
policy.auto_reconnect = true;
policy.max_retries = 10;
policy.initial_delay_ms = 100;
policy.max_delay_ms = 30000;
policy.backoff_multiplier = 2.0;
policy.jitter_enabled = true;
```

#### Circuit-breaker thresholds

This configuration opens after five failures with no successful reply in between. `timeout_ms` is how long the breaker stays open before it admits a half-open probe. In half-open state it admits one probe at a time, closes after two successful probes, and reopens when a probe fails with one of the counted codes described below.

```cpp srpc-compile
auto breaker = srpc::CircuitBreakerConfig::defaults();
breaker.failure_threshold = 5;
breaker.success_threshold = 2;
breaker.timeout_ms = 5000;
```

Only the connection and timeout codes listed under [Circuit breaker](srpc-book.md#circuit-breaker) count as failures, and only when a reply carries one, including a code the handler returned, or when a request is refused with 107 at submission. These are not counted: a client-side wait timeout, the 107 that teardown gives to pending requests, a failed reconnect dial, and a request that waits in the offline queue or is expired, evicted or drained from it (once replayed, its reply counts like any other). A request the breaker rejects gets 16. `set_circuit_breaker` resets the current connection's breaker to `CLOSED` with zero counts, even with an unchanged config, and a `connect()` that returns 0 replaces the connection with one whose breaker starts `CLOSED`; a failed `connect()` leaves the old connection and its breaker in place. Reconnect does not reset the breaker.

A half-open probe that ends without a success or a counted failure, for example with a reply code that is not counted, by expiring or being dropped in the offline queue, or with a timeout after which no reply is matched to it, records nothing. The probe slot stays taken, and the breaker rejects every request with 16 until a reply to an earlier request records a success or a counted failure, or `set_circuit_breaker` or a successful `connect()` resets it.

#### Heartbeat settings

These fields configure the heartbeat state machine, but the client never schedules heartbeat probes. Heartbeat settings therefore produce no probes and no silent-peer timeout; see [Heartbeat / keep-alive](srpc-book.md#heartbeat--keep-alive). The emitted `ClientConnection` struct has no access specifiers, so `check_pending_write_update()`, which holds the probe logic and is private in the canonical Rust, appears as a public C++ member. Nothing in the library calls it, and it is not a supported way to drive heartbeats.

```cpp srpc-compile
auto heartbeat = srpc::HeartbeatConfig::defaults();
heartbeat.interval_ms = 5000;
heartbeat.timeout_ms = 2000;
heartbeat.max_missed = 2;
```

#### Reading connection metrics

`client->metrics()` returns the counters that the client shares with every connection it creates, so the reference is valid before `connect()` and across reconnects for as long as the `Client` is alive. These atomic reads are not a transactional snapshot.

```cpp srpc-compile-client
const srpc::ConnectionMetrics& metrics = client->metrics();
auto sent = metrics.requests_sent();
auto completed = metrics.requests_completed();
auto failed = metrics.requests_failed();
auto in_flight = metrics.in_flight_requests();
auto bytes_out = metrics.bytes_sent();
auto bytes_in = metrics.bytes_received();
auto reconnects = metrics.reconnect_count();
auto success_percent = metrics.success_rate_percent();
auto queue_drops = metrics.queue_dropped_requests();
auto circuit_rejections = metrics.circuit_open_rejections();
auto circuit_opens = metrics.circuit_open_transitions();
(void)sent;
(void)completed;
(void)failed;
(void)in_flight;
(void)bytes_out;
(void)bytes_in;
(void)reconnects;
(void)success_percent;
(void)queue_drops;
(void)circuit_rejections;
(void)circuit_opens;
```

`requests_sent()` counts attempts, not calls: each attempt handed to the channel adds one, including each retry, and a request that waited in the offline queue adds one when it is replayed. When [`ClientConnection::request_with_admission`](#clientconnection) offers one frame to the channel repeatedly because the channel answers `WouldBlock`, that frame adds one in all, whether or not the channel accepts it in the end. `success_rate_percent()` is completed requests times 100 divided by `requests_sent()`, and 100 before anything has been sent. The request path records no latency samples, so `avg_latency_us()`, `min_latency_us()` and `max_latency_us()` read 0.

`in_flight_requests()` can under-report. A `request_with_options` chain that ends in a timeout or in a submission error (16, 5, 107 or 11) releases its count one extra time. The counter stops at zero; when other requests on the same client are in flight, the extra decrement removes one of their counts. `LEAST_CONNECTIONS` selection in `LoadBalancer` and `ClientPool` reads this counter. ([K44](srpc-book.md#k44))

#### Registering lifecycle callbacks

Callbacks accumulate; registering one does not replace earlier ones. In C++ the contract is:

- `add_on_connected`, `add_on_disconnected`, `add_on_reconnecting`, `add_on_reconnected` and `add_on_error` take a `rusty::Function<... const>`, which accepts only a callable that can be invoked through a const reference. A `mutable` lambda does not compile, and a by-value capture is const inside the call; keep changing state outside the lambda, capture a pointer or reference to it, and synchronize it with an atomic or a mutex.
- They can run on the thread that calls `connect()`, `reconnect()` or `try_reconnect_if_needed()`, on the poll thread (after a user `close()` or a transport failure), or on the detached thread that runs automatic reconnect. Rust's `Send + Sync` bounds have no C++ spelling, but the captures must still be thread-safe. Keep the callbacks short.
- An exception that escapes one of these callbacks is caught and discarded.
- `on_connected` runs after every successful `connect()` and after every successful reconnect. A user close of a connected client still invokes `on_disconnected`; it does not imply an unexpected failure.
- Captures must remain valid until `clear_connection_callbacks()` has returned. It removes every registration and waits for invocations already running, so calling it from one of these callbacks never returns.

```cpp srpc-compile-client
client->add_on_connected([]() {
    // Connect or successful reconnect.
});
client->add_on_disconnected([]() {
    // Inspect the application's shutdown state before starting failover.
});
client->add_on_error([](srpc::RpcError error, std::string_view message) {
    // Record the classification and copy message if it must be retained.
    (void)error;
    (void)message;
});
client->add_on_reconnecting([]() {
    // The reconnect loop is starting.
});
client->add_on_reconnected([](bool success) {
    // False covers exhausted or cancelled attempts.
    (void)success;
});
```

---

## 11. Threading and synchronization in C++

The runtime rules are the same as in the
[Rust book](srpc-book.md#12-threading-and-synchronization). Each `PollThread`
has one OS worker. Fibers and stackless tasks run cooperatively on that worker.
Ordinary blocking I/O, thread sleep and RPC future waits still stop the
worker. Changing a service method from `fast` to ordinary dispatch enables
SRPC fiber suspension; it does not make arbitrary blocking operations yield.

### Generated ownership types

Chapter 5 lists the ownership wrappers in
[The ownership types you actually hold](#the-ownership-types-you-actually-hold).
Across threads, `rusty::Arc<T>` shares only the lifetime: the payload still
needs a thread-safe access contract. `rusty::Rc<T>` and `rusty::rc::Weak<T>`,
which reactors and fibers use, stay on their owning thread.

Generated C++ does not enforce Rust's `Send` and `Sync`: a lambda that
captures a handle, or a `std::thread` that receives one, compiles whether or
not the handle may cross threads. The SRPC handles follow these rules:

| Value | Ownership and access |
| --- | --- |
| `rusty::Arc<srpc::PollThread>` | Share across threads to submit worker commands. A command takes effect later, on the worker; see [PollThread](#pollthread). |
| `rusty::Arc<srpc::Client>` | Share across threads, including with reply callbacks. |
| `srpc::Server` | Owning thread only, apart from the shutdown handshake below. |
| `rusty::Arc<srpc::ClientConnection>`, `rusty::Arc<srpc::ServerConnection>` | Shared connection owners synchronize transport slots and mutable connection state. |
| `rusty::Arc<srpc::Future>` | Shared completion state behind mutexes and a condition variable. Every wait blocks the calling OS thread. |
| `rusty::Rc<srpc::Reactor>`, `rusty::Rc<srpc::Fiber>` | Owner-thread values. |
| Reactor events | Owner-thread values, even though their factories return `rusty::Arc`. |
| `srpc::WeakServerConnection` | `rusty::sync::Weak<srpc::ServerConnection>`. Upgrade it before replying and handle `None`. The `Server` owns every accepted connection until it is destroyed, so an upgrade can succeed after the connection has closed. |

`Client::create` returns an `Arc` that may be shared across threads. The
canonical Rust `Client` is `Send + Sync`: its connection slot is a mutex, never
held across a call into the connection, and its staged settings and scalar
fields are synchronized. Application threads and reply callbacks on the poll thread
may therefore call one client at once, as rpcbench's pipeline does. Clients may
share a poll worker or use separate workers; the choice determines scheduling
and CPU use.

It also decides whether a nested call can complete. A handler or reply callback
that waits on a `Future` (`wait`, `get_error_code`, `get_reply` or
`wait_with_options`) blocks its poll worker until the wait returns. Over TCP,
if that future's client uses the same `PollThread`, both sending the request
and delivering the reply need the blocked worker, so the wait ends only at its
timeout, one second by default, with error 110 (`CLIENT_ERR_TIMED_OUT`). A
client on another `PollThread` can complete the call, unless the server it
calls also runs on the blocked worker, but the handler's worker stays blocked
for the whole round trip. Use a
[completion callback](#being-notified-instead-of-waiting) or a `defer` handler
instead of waiting.

Services have const-callable dispatch and must synchronize mutable shared
state. The shared context owns boxed services and immutable routing tables.
It does not hold an exclusive service borrow across a suspended handler.

`Reactor::get_reactor()` and `get_disk_reactor()` use real thread-local
storage. The second accessor returns a separate reactor on the same thread,
and only the first serves that thread's events, timers and pings. A fiber
started on the disk reactor, or on a reactor built with `Reactor::new_()`, that
waits on an event that is not yet ready, or sleeps, is not resumed when the
event fires or the timer expires; only an explicit `continue_fiber` on that
reactor resumes it. On a thread whose `get_reactor()` reactor has no live
fiber, `create_run_fiber` on another reactor instead fails a verification check
as it starts a new fiber, which throws to the caller; when that reactor reuses a
pooled fiber, the check fails inside the fiber, where nothing in SRPC catches
the exception. ([K81](srpc-book.md#k81))

Do not move reactor handles, fibers or events across threads. A change made
on a thread other than the event's owner, such as a `set()`, can mark the event
ready but queues no wake: an untimed waiter is never resumed, and a timed
waiter resumes only at its deadline. To signal an owner from another thread,
submit a job to the owner's `PollThread` with `add` and change the event inside
the job, or, for an `IntEvent` whose predicate reads state that other threads
publish, use an event ping. Chapter 6's
[Fiber and reactor names](#fiber-and-reactor-names) shows the ping in C++, and
the [Rust event chapter](srpc-book.md#which-events-the-loop-tests) describes
that protocol.

C++ runtime tests reset thread-local state between independent test cases
with the following test-only operations, as
`tests/reactor_stackless_battery.cc` does. `rusty::None` comes from
`<rusty/option.hpp>`, which that file includes before `srpc.hpp`, as
[chapter 1](#what-the-umbrella-header-gives-you) describes. The third line
drops a disk reactor, which would otherwise carry over into the next test case:

```cpp srpc-no-compile
srpc::sp_running_fiber_th_.with([](auto& slot) { *slot.borrow_mut() = rusty::None; });
srpc::sp_reactor_th_.with([](auto& slot) { *slot.borrow_mut() = rusty::None; });
srpc::sp_disk_reactor_th_.with([](auto& slot) { *slot.borrow_mut() = rusty::None; });
```

Application code should not clear a live reactor's thread-local slots.

A stackless task's waker may be copied to, and woken from, any thread; the
task still runs on its owning thread. If the task belongs to the
`get_reactor()` reactor of a thread that runs a `PollThread`, the wake goes
through that thread's Lion runtime, and a wake from another thread uses the
runtime's cross-thread queue and the epoll backend's eventfd. Otherwise the
wake submits a ticket to the reactor's synchronized queue, and the owner takes
it on that reactor's next `run_loop` pass. Reactor teardown closes wake
admission. `PollThread` shutdown drops the stackless tasks still on its
runtime, logs each one at ERROR and destroys its future and any completion
callback on the poll thread; later wakes run nothing.

### Shutdown and native synchronization

`do_shutdown()` and `wait_for_shutdown()` share a mutex and condition
variable. `do_shutdown()` only sets the shutdown flag and wakes the waiters; it
does not stop the listener, drain requests or run hooks. `wait_for_shutdown()`
waits for that flag with no timeout. A control thread may call `do_shutdown()`
while the owning thread waits, if the server stays alive at a fixed address
from before the control thread can reach it until both calls return. A C++
`Server` is move-constructible and move-assignable, and moving it while another
thread can reach it leaves that thread with a moved-from object: its
`do_shutdown()` cannot release the waiter and may crash. After the wait, the
owning thread performs the actual shutdown, as in the
[server walkthrough](#starting-the-server):

```cpp srpc-no-compile
// Control thread, while the owning thread keeps svr alive and in place:
svr.do_shutdown();

// Owning thread:
svr.wait_for_shutdown();
svr.graceful_shutdown(30000); // stop accepting, drain for up to 30 s, run hooks
```

This does not make other `Server` methods thread-safe. Run `stop_accepting`,
`drain` and `graceful_shutdown` on the owning thread, and never on the server's
own poll worker: not in a handler, callback or job. `drain` sleeps in
one-millisecond steps until no request is in flight, and over TCP the requests
it waits for, including the request of a handler that calls it, can finish only
on that worker. There, with any request in flight, it returns `false`: at once
if the server has already begun draining, otherwise after sleeping for its
whole timeout.
Although `drain` is a `const` method in C++, it writes the server's
unsynchronized shutdown phase. Do not call any of these operations, or
`do_shutdown()`, from a signal handler, and do not lock a mutex there: signal
the owner only through operations that are safe in a signal handler. The
server side of `tests/rpcbench.cc` does not follow this rule: its signal
handler logs, then locks and signals a pthread mutex and condition variable. ([K152](srpc-book.md#k152))

For application synchronization, use `std::atomic`, `std::mutex`, standard
lock guards and condition variables. SRPC's `SpinLock` has only `lock()` and
`unlock()`, with no guard type of its own; `std::lock_guard<srpc::SpinLock>`
can hold one. `lock()` and `unlock()` are both `const` members, so a `const` reference can lock it
too. Create it with
`srpc::SpinLock::new_()`. A C++ `SpinLock` is copyable, and a copy of a held
lock starts out held, so never copy one that may be in use. When contended,
`lock()` spins for up to 1000 CPU-pause iterations while the lock stays held,
then retries with a 50-microsecond OS sleep after each failed attempt.
`unlock()` does not check which thread holds the lock. Never hold it across a
fiber suspension.

The checked pthread wrappers are exported in namespace `srpc` and operate on
storage owned by the caller:

```cpp srpc-no-compile
pthread_mutex_t m;
pthread_cond_t c;
bool ready = false; // guarded by m
srpc::Pthread_mutex_init(&m, nullptr);
srpc::Pthread_cond_init(&c, nullptr);

// Waiting thread:
srpc::Pthread_mutex_lock(&m);
while (!ready) {
    srpc::Pthread_cond_wait(&c, &m);
}
srpc::Pthread_mutex_unlock(&m);

// Waking thread, an ordinary thread rather than a signal handler:
srpc::Pthread_mutex_lock(&m);
ready = true;
srpc::Pthread_cond_signal(&c);
srpc::Pthread_mutex_unlock(&m);

// Once no thread uses them:
srpc::Pthread_cond_destroy(&c);
srpc::Pthread_mutex_destroy(&m);
```

Pair initialization and destruction. The wrappers cover mutex, condition
variable and pthread spin-lock operations and verify the native return code.
They do not return an error for the caller to handle: a nonzero return prints
a stack trace to stderr and throws `rusty::panic::AnyException`, a
`std::runtime_error` whose message reads `verify failed at <file>, line <n>`.
Do not call them where an exception cannot propagate, such as a destructor.
`cpu_pause()` is also exported for native spin loops.

SRPC's other verification failures and panics are also thrown as C++
exceptions, because SRPC's build does not define rusty-cpp's
`RUSTY_PANIC_ABORT` switch. On a `PollThread` worker, an exception that
escapes one of the worker's tasks, including one thrown by a fast handler,
which over TCP runs inside the connection's reader task, aborts the process
after a FATAL log line. Nothing in SRPC catches an exception that leaves a
fiber body, which is where the worker runs each job's `Work()` and each
stackful handler.
[Chapter 14](#14-troubleshooting-generated-c) lists the exception types and
where each one ends.

---

## 12. C++ performance and historical measurements

### Run the checked-in throughput driver

The `rpcbench` target builds `tests/rpcbench.cc` and
`tests/benchmark_service.cc`. It is excluded from the default build and is
not registered with CTest. After configuring the C++ build:

```sh
cmake --build build --parallel 4 --target rpcbench
scripts/run_rpcbench.sh build/rpcbench before-my-change
```

`rpcbench` links `srpc`, and the `srpc` target depends on the source gate, so
even this single-target build runs the Rust tests and clippy first (see
[What the gates hold](#what-the-gates-hold)). CMake supplies the module map
and `build/bench-include/srpc` include symlink. Keep the generated benchmark
header when regenerating its IDL; the generator recovers method IDs from that
header.

The script runs three trials per default mode, starting a new server for
each trial, and prints one `avg_qps` line per trial. Default modes are
`fast`, `fiber`, `defer` and `async`. `fast_vec` requires vector payload mode
and is excluded by default because it measures a different workload.
Environment variables override the defaults: `RPCBENCH_MODES`,
`RPCBENCH_TRIALS` (3), `RPCBENCH_PORT` (18848), `RPCBENCH_N` (10 seconds),
`RPCBENCH_B` (10 bytes), `RPCBENCH_T` (8 client threads), `RPCBENCH_O`
(1,000), `RPCBENCH_V` (64, passed only to `fast_vec`), and `RPCBENCH_E` (2)
and `RPCBENCH_W` (16), passed as `-e` and `-w`. See
[run_rpcbench.sh](../scripts/run_rpcbench.sh) for the full configuration.
Read the trial spread before interpreting a difference.

The executable uses `-s <addr>` to serve and `-c <addr>` to drive load.
`-m` selects the method mode, `-n` the duration in seconds, `-t` client
threads, `-o` outstanding requests per client thread and `-b` the string
payload bytes. `-v <n>` sets the vector length for `fast_vec`. A positive
`-v` with any other mode makes rpcbench exit, and `fast_vec` needs a positive
`-v`: without one the client sends a length of zero, the server handler's
`verify(req.n > 0)` fails and the server process terminates. Without `-m`,
the mode is `fast_vec` when `-v` is positive, `fast` with `-f`, and `fiber`
otherwise. The usage text still lists `-a`, but the option string omits it,
so `getopt` reports it as an invalid option and rpcbench carries on without
it.

`-e` and `-w` come from the upstream rrr benchmark, where they sized the poll
manager and a worker thread pool. In SRPC they are parsed and logged only. The
server always runs one `Server` on one `PollThread`, and it did so at every
revision recorded below. The harness still passes `-e 2 -w 16` to both
processes and prints them on its parameter line. ([K152](srpc-book.md#k152))

Each of the `-t` client threads creates its own `PollThread`, `Client` and
connection and issues `-o` requests through `request_async`. Each successful
reply callback, which runs on that client's poll thread, issues the next
request. `-t 8 -o 1000` therefore keeps eight connections and 8,000 requests
in flight against one server poll thread. Each client thread counts the
`request_async` calls that return `Ok`. A stat thread samples the total once
a second for `-n` seconds, skips samples until the total is nonzero, uses the
first nonzero sample as a baseline, and prints `avg qps`, the mean of the
per-second differences. Because the loop is closed, sends track replies in
steady state. A reply with a nonzero error code, or a send that fails, is not
re-issued. Each error therefore shrinks that thread's window for the rest of
the run, and rpcbench neither counts nor prints errors. ([K152](srpc-book.md#k152))

The modes call different methods of `tests/benchmark_service.rpc`, and not
all of them carry the `-b` string:

| Mode | Method | Server dispatch | Request / reply | `-b` applies |
| --- | --- | --- | --- | --- |
| `fast` | `fast_nop` | `reg_fast_rpc`, inline in the server's TCP reader task | `string` / empty | yes |
| `fiber` | `nop` | `reg_rpc`, one stackful fiber per request | `string` / empty | yes |
| `defer` | `deferred_echo` | `reg_rpc` fiber; the handler sets the result and calls `defer.reply()` before it returns | `i32` (always 1) / `i32` | no |
| `async` | `async_nop` | `reg_fast_rpc`; the wrapper spawns a stackless task that completes on its first, inline poll | `string` / empty | yes |
| `fast_vec` | `fast_vec` | `reg_fast_rpc`, inline | `i32` (the `-v` value) / `vector<i64>` of that length | no |

The `defer` row thus measures fiber dispatch plus `DeferredReply` bookkeeping
on an `i32` request and reply (the handler returns twice the value), not a
reply deferred to a later event. The `async` row measures creating the
coroutine task, a wake target and a `Waker`, and one inline poll; the task
never suspends, so it is never handed to Lion's executor.

`bench/` holds two Rust-lane benchmarks that need no C++ build; the Rust
book's [performance chapter](srpc-book.md#13-performance-tuning) shows how to
run both. The default binary times the leaf codecs. The second binary,
`rpc_echo`, sends one fast-handler `i64` echo RPC over
loopback TCP between two `PollThread`s in one process, through the public
`Server`/`Client` API. Each run prints one `RPC_ECHO` line: throughput with
`RPC_ECHO_WINDOW` (default 64) requests in flight from one thread, the
process's CPU time per request, and the p50/p90/p99 round trip with one
request in flight. `rpc_echo` covers only the fast dispatch path. It is not the
external Rust driver behind the historical Rust results below, although it
measures the same `i64` echo shape.

### Most recent recorded runs

The latest recorded rpcbench and `rpc_echo` results were taken during the
Lion migration: item S8 of the [runtime plan](dev/lion-runtime-plan.md)
(2026-10-01, tree `0970f45`) and item L5 of the
[TCP plan](dev/lion-tcp-plan.md) (2026-10-05). Both ran all five rpcbench
modes with the harness's default parameters, interleaved the builds, rotated
their order on every trial, and took six trials per cell. L5's after tree,
`22d8e7f`, with the TCP transport on lion-net, recorded these
medians and ranges in one sitting with a one-minute load average between 5.8
and 28.5:

| Mode | Median qps | Range |
| --- | ---: | --- |
| `fast` | 1,141k | 1,121k to 1,162k |
| `fiber` | 641k | 614k to 651k |
| `defer` | 631k | 617k to 639k |
| `async` | 737k | 713k to 754k |
| `fast_vec` | 366k | 359k to 370k |

In the same record, `rpc_echo` at `22d8e7f` measured a one-in-flight round
trip of 74.8 µs median and 300 µs p99, and 242k qps with 64 requests in
flight.

S8 ran a binary built from the main checkout on 2026-09-07 alongside
`0970f45` in one sitting. Against that binary, `fast` fell about 9%, `fiber`
about 11%, `defer` about 10%, and `async` about 22% (969k to 751k qps). The
record places the loss before the move to Lion. Bisecting with the `fast`
and `async` modes, it finds two steps between `c8f5305` and `99f625d`. At
`624c083` the client's CPU per request roughly doubled, from extra locks,
clock reads and circuit-breaker bookkeeping on the request path. A later step
raised `async` server CPU per request by about 29%, and the record attributes
most of that, by profile, to the stackless spawn setup: a shared wake target
and a `Waker`, created for every `async_nop` even though its task completes
on its first poll. Lion itself cost nothing measurable except about 2.5% in
`defer` mode.

No rpcbench run on a tree after `22d8e7f` is recorded. The transpiler pin
bumps in `5924d1d` and `242c964` change the generated C++ of SRPC's and Lion's
providers.
The poll-thread driver also differs from the one in both recorded trees: each
turn runs one `run_loop` pass and, when that pass found work, yields to Lion
and wakes itself for another turn, and a handler fiber that the server's
reader task starts, as it does for every `fiber` and `defer` request, wakes
the driver for a turn instead of draining the reactor before `create_run`
returns. These figures are therefore not a measurement of the current build.

### Historical C++ throughput, 2026-08-29

These results were recorded at commit `24e9246` on an AMD EPYC 7702P with
64 cores and 128 threads, Linux 6.8.0, Clang 22.1.8, `-O2 -march=native`
and load average about 1.3. Both endpoints ran on the same host. Each mode
called the method that the mode table under
[Run the checked-in throughput driver](#run-the-checked-in-throughput-driver)
lists, with a 10-byte string where `-b` applies (`defer` sends an `i32`), in
ten-second trials, three trials per mode.
Values are the mean of client-reported `avg qps`.

| Mode | Mean qps | Spread |
| --- | ---: | --- |
| `fast` | 1,188,955 | ±1.9% |
| `async` | 995,920 | ±4.8% |
| `defer` | 753,513 | ±0.7% |
| `fiber` | 737,705 | ±3.6% |

Recorded commands:

```sh
rpcbench -s 127.0.0.1:18848 -m <mode> -e 2 -w 16
rpcbench -c 127.0.0.1:18848 -m <mode> -n 10 -b 10 -e 2 -o 1000 -w 16 -t 8
```

For these near-empty handlers, inline dispatch avoided the fiber cost; `defer`
and `fiber` both dispatched on a stackful fiber. These numbers predate later
runtime and ownership repairs. Later figures are under
[Most recent recorded runs](#most-recent-recorded-runs).

### Historical Rust and cross-language results, 2026-08-31

The following results were recorded on the same EPYC host with
rustc 1.97.1, `-C opt-level=3 -C target-cpu=native` and thin LTO. The Rust
driver was named `rust-inmemory-bench` and lived outside the repository.
The tables preserve the recorded observations; the missing driver prevents
reproducing their exact setup from this checkout alone. The section also
records results measured in the days after the heading's date; the mode
comparison near its end is dated where it appears.

An `i64` echo used the real request and reply encoding and three trials:

| Metric | Mean | Spread |
| --- | ---: | --- |
| TCP loopback, one driver thread, 1,000 outstanding | 286,935 op/s | ±3.0% |
| TCP loopback, 100 outstanding | 233,242 op/s | ±1.8% |
| TCP loopback, one outstanding | 1.12 ms/op | ±1.2% |
| Synchronous in-memory round trip | 818,500 op/s | ±0.6% |
| Wire serialization in both directions | 62 ns/op | ±2.2% |

A C++ comparison with one client thread, `-m fast -o 1000 -t 1`, recorded
344,231 qps ±0.7%. The recorded Rust value was about 83% of it. This was a
different client topology from the eight-thread C++ table above.

The cross-language matrix at commit `aa73202`, load average 1.4 to 2.2,
used `fast_nop`, id `0x4b921bd9`, with a 10-byte string argument, an empty
reply and 1,000 outstanding requests per client thread. Three trials were
recorded per cell. The C++ client executable was reused against both servers.
Both servers ran one poll thread; the C++ server's `-e 2 -w 16` configured
nothing.

| Aggregate op/s | C++ server, one poll thread | Rust server, one poll thread |
| --- | ---: | ---: |
| C++ client, one thread | 371,760 | 478,764 |
| C++ client, eight threads | 1,233,742 | 2,223,421 |
| Rust client, one thread | 252,126 | 329,601 |
| Rust client, eight threads | 1,111,099 | 1,952,013 |

The recorded eight-thread server swap gave the Rust server about 180% of
the C++ server's throughput. The Rust client used `Arc<Future>` while
rpcbench used `request_async`, so the client rows did not exercise identical
client bookkeeping. The pure-Rust cell was about 158% of the pure-C++ cell.

The accompanying historical profile attributed costs to the generated C++
runtime's erased hash comparison, mutex calls, reference-count helpers and
allocator use. It recorded both servers spending 20% to 30% of samples in
allocation and vector growth. A 64-byte initial serialization-sink capacity
was reported to improve the C++ eight-thread server by 6.5% and Rust cells
by 4% to 8%. That seeding is in the current code: the client's request,
queued-request, retry-payload and heartbeat sinks start at
`srpc::kRequestSinkInitialCapacity` (module `srpc.client`) and the server's
reply sink at `srpc::kReplySinkInitialCapacity` (`srpc.server`), both
exported constants of 64 bytes. The other attributions are observations from
that revision and profiling session, not measured explanations for current
performance. The sequential TCP result was attributed to the worker's roughly
one-millisecond polling cadence. That cadence belonged to the pre-Lion worker
loop, since deleted. The current poll thread is woken by each source of work;
only a job whose `Ready()` is false is re-checked on a one-millisecond timer.
The `rpc_echo` one-in-flight figure under
[Most recent recorded runs](#most-recent-recorded-runs) is the most recent
recorded counterpart of the 1.12 ms row.

A further mode comparison used eight client threads and 1,000 outstanding
requests per thread. It was measured on 2026-09-02 and recorded in commit
`77058c7`, with the rpcbench C++ client driving both servers and three
trials per cell:

| Mode | C++ server op/s | Rust server op/s | Recorded ratio |
| --- | ---: | ---: | ---: |
| `fast` | 1,410,825 | 2,381,806 | 169% |
| `fiber` | 816,758 | 1,123,166 | 138% |
| `defer` | 806,244 | 1,062,478 | 132% |
| `async`, unequal dispatch | 1,076,875 | 2,331,930 | 217% |

The async row is not a valid like-for-like comparison. Its Rust server
executed the handler inline without running the task state machine. The
recorded correction with a real Rust task was 1,197,856 op/s against the
same C++ value of 1,076,875, about 111%.

The tables come from different sittings, some at different revisions, and the
same configuration moves between them. The eight-thread C++-client,
C++-server `fast` cell reads 1,188,955, 1,233,742 and 1,410,825 qps, up to
about 19% apart, and the one-thread cell reads 344,231 and 371,760. Compare
cells only within one table.

The same historical record also lists about 72,000 fiber calls/s without fiber
reuse and a later two-server smoke run at 831,000 plus 847,000 qps. The
external driver's source and complete run records are not in this checkout,
so these values remain historical context. The older process-global TLS
limitation described in that record no longer applies: the current
reactor uses real `thread_local!`, and maintained Rust tests run independent
reactors on different threads.

### Build settings for C++ measurements

Current CMake `SRPC_CXXFLAGS` inherit `BENCH_CXXFLAGS`:

```text
-w -Wreturn-type -MD -MP -DRUSTYCPP_DISABLE_ARC_LOG -DREUSE_FIBER
-O2 -g -fno-omit-frame-pointer -march=native
```

CMake places the build type's flags before these. With
`-DCMAKE_BUILD_TYPE=Release` the providers compile with `-O3 -DNDEBUG`
followed by this list, so the later `-O2` wins and `NDEBUG` is defined.
Release, RelWithDebInfo and MinSizeRel all define `NDEBUG`. A Debug build, or
one with no build type, does not, which enables the `assert()` checks in the
rusty runtime headers (for example on `Arc` access) and changes the measured
code. Changing the build type does not remove the explicitly supplied target
flags. Vendored runtime ports use their own optimization settings. Record the
build type and both flag sets when reporting measurements.

The library keeps debug information and frame pointers for profiling.
`-DREUSE_FIBER` reaches the C fiber kernel, and the reactor recycles finished
fibers only when it is defined; without it every request dispatched on a
fiber creates a new fiber and stack.

`-w` turns off every warning, including the `-Wreturn-type` that follows it in
the list. The flags are exported `PUBLIC`, so every target that links `srpc`,
the C++ test programs and `rpcbench` included, also compiles its own sources
with warnings off, and no SRPC gate turns a warning in generated code into an
error. ([K147](srpc-book.md#k147)) When a generated module misbehaves at run time, recompile
that provider without `-w` before suspecting the canonical Rust;
[CMake and CTest commands](#cmake-and-ctest-commands) in chapter 14 describes
how.

`-march=native` must agree between module providers and importers. A BMI
compiled for one target-feature set can be rejected by an importer using
another. Rebuild on a different CPU instead of moving an existing build tree.

The main Rust book describes the current request costs, fiber reuse,
poll-thread model, wait budgets, frame bounds and reliability settings.
Those mechanisms apply to generated C++ too. Benchmark hypotheses include
using fast registration for small nonblocking handlers, choosing callback
requests where their limitations are acceptable, avoiding a detached retry
thread for every hot-path call, and distributing work across poll threads.
The checked-in driver can measure only the client side of that last
hypothesis, through `-t`, because its server runs one `PollThread`. Measure
the affected dispatch mode and workload after each change.

---

## 13. C++ pitfalls and best practices

### Generated proxies use blocking RPC futures

A typed proxy's synchronous result eventually calls the RPC future's
blocking getters. Each default blocking wait has a one-second budget,
starting when the wait begins. It is not a deadline fixed at request
creation. The wait blocks the OS thread, including when invoked inside an
SRPC fiber.

```cpp srpc-no-compile
auto result = demo.sum(req);
if (result.is_err() && result.unwrap_err() == 110) {
    // The wait expired; the server may still execute or reply.
}
```

A wait that expires with 110 does not settle the future. A reply that
arrives later still overwrites its error code and fills its reply while
`ready()` stays false, so a second `resolve()` on a kept typed future can
return `Ok`; treat the first 110 as the outcome. An ordinary future's
request, once sent, also stays in the connection's pending table until a
reply arrives, the connection closes, or you pass its xid to
`Client::handle_free`. ([K42](srpc-book.md#k42))

An ordinary future can use `set_options` and `wait_with_options` for a longer
wait without enabling retries. If using `request_with_options`, remember
that the returned coordinator's initial wait budget is zero, which falls
back to the one-second wait. Set the caller's budget too. Here `cl` and
`req` are the connected client and the filled `DemoProxy::RpcSumRequest`
from [the generated client proxy](#the-generated-client-proxy), and the file
imports `srpc.request_options`:

```cpp srpc-no-compile
auto opts = srpc::RequestOptions::defaults();
opts.timeout_ms = 500;

auto fu = cl->request_with_options(demo::DemoService::SUM, opts,
    [&](srpc::BinaryWriteArchive& m) {
        srpc::Serialize_::serialize(req.a, m);
        srpc::Serialize_::serialize(req.b, m);
        srpc::Serialize_::serialize(req.c, m);
    });
if (fu.is_ok()) {
    auto f = fu.unwrap();
    auto wait_opts = opts;
    wait_opts.timeout_ms = 5000;
    f->set_options(wait_opts);
    f->wait_with_options();
}
```

`request_with_options` returns `Err(107)` while the client holds no
connection, that is, until a `connect` succeeds, so check `is_ok()` before
`unwrap()`. After that it returns the coordinator even while disconnected,
and a failed attempt shows up in the coordinator's error code. The body
callback must write every request field in IDL order, as the generated
proxy does. A body that ends early does not get an error reply: the
server's generated
wrapper panics while decoding the missing field and the server process
aborts. ([K21](srpc-book.md#k21)) The caller's pending request then fails with 107 when the
connection drops.

A local timeout does not cancel the server operation. The callback method
`request_async` has no timeout and a fixed slot table whose reply lookup
does not check the full xid. These limitations are described in the Rust
book's client and pitfalls chapters.

### Dispatch mode does not change blocking system calls

The IDL keywords `fast` and `prefix` register an inline handler. `async`
handlers also use fast registration and run a task on the poll worker.
Every coroutine resume must avoid ordinary blocking work. Default methods
use stackful fibers; SRPC event waits and fiber sleeps can suspend them,
but mutex contention, blocking I/O and synchronous RPC waits still block
the OS worker. Offload blocking work and arrange completion explicitly.

### Apply configuration to the intended connection

The client keeps keepalive, heartbeat, circuit-breaker and reconnect
settings, set before or after `connect`, and applies them to every connection
it creates. Install a custom channel factory before connecting. Each
`connect` consumes the installed factory, so a later `connect` uses TCP
unless you install one again. Buffering and the server-restart callback
are the exceptions: neither has a staged copy, and their setters reach only
the current connection. ([K58](srpc-book.md#k58)) Set both after every `connect` that
returns 0, as below. The opening of
[C++ reliability configuration](#10-c-reliability-configuration) gives each
setting's initial value and when its setter takes effect.

```cpp srpc-no-compile
// Context: chapter 10's imports, using namespace srpc, and poll and addr in scope.
auto cl = Client::create(poll);
cl->set_reconnect_policy(ReconnectPolicy::conservative());
cl->set_heartbeat(HeartbeatConfig::defaults());
cl->set_circuit_breaker(CircuitBreakerConfig::defaults());
if (cl->connect(reinterpret_cast<const int8_t*>(addr), true) == 0) {
    cl->set_buffering_config(BufferingConfig::disabled());
    cl->set_on_server_restart([](uint64_t old_id, uint64_t new_id) {
        // React to the server's new instance id.
    });
}
```

Retries require an idempotency assertion:

```cpp srpc-no-compile
// Context: import srpc.request_options; and using namespace srpc.
auto opts = RequestOptions::defaults();
opts.max_retries = 3;
opts.idempotent = true;
```

The coordinator disables retries when `idempotent` is false, and it retries only
an attempt whose wait times out: a reply with any error code, a teardown's 107 or
a submission error ends the request at once. It replays the
same argument bytes, so the server may process a request more than once.
Application error codes matching transport errno values can also affect
the circuit breaker.

### Subclass an abstract generated service

For an `abstract` service, or an IDL method with `= 0`, the generator emits
pure virtual methods. Without that declaration it emits virtual declarations
whose definitions must exist elsewhere. Merely overriding them in a subclass
does not supply them: the base class's vtable and typeinfo are never emitted,
so the link fails with undefined references. Chapter 2's
[Choosing how each method is dispatched](#choosing-how-each-method-is-dispatched)
explains the key-function rule.

Either mark the service abstract or define the generated methods out of
line, as `tests/benchmark_service.cc` does. Match the current const-qualified
signatures. Register implementations with
`reg_service_typed(rusty::make_box<T>())` before starting the server.

### Event and lifetime rules still apply

Use one fresh ordinary event per wait cycle, on its owning reactor thread.
Never hold a borrow guard or a lock across a fiber suspension. Use
`this_fiber::sleep_*` to suspend a fiber; `std::this_thread::sleep_for` and
`Time::sleep` block the OS thread. A zero fiber sleep returns immediately.
The event factories are free functions; quorum types and their factories live
in global `::janus` in generated C++, while other event factories live in
`srpc`.

Keep borrowed reply storage and request bodies alive for their decoders.
Copy a callback's raw payload before retaining it. Inspect `Option` results
and weak upgrades rather than treating generated shared handles as nullable
raw pointers.

---

## 14. Troubleshooting generated C++

The Rust book's [troubleshooting chapter](srpc-book.md#15-troubleshooting)
covers the error-code, framing, connection and shutdown diagnostics of the
common runtime. Start there for protocol failures. This chapter covers C++
build and consumer details.

### Logging from C++

The logger is the `srpc.logging` module, generated from `base/logging.rs`. It
defaults to DEBUG and writes each line synchronously to stdout, flushing after
every line. Set the maximum enabled level in code with `Log::set_level`; there
is no log-level environment setting. The levels are `Log::FATAL` 0, `ERROR` 1,
`WARN` 2, `INFO` 3 and `DEBUG` 4. A message is printed when its level is at
most `Log::level_now()`, so `Log::set_level(-1)` silences all five levels.

The exported entry point takes one preformatted message:
`log_line(int32_t level, int32_t line, const int8_t* file, std::string_view msg)`.

```cpp srpc-compile
srpc::Log::set_level(srpc::Log::INFO);  // DEBUG lines are dropped
srpc::log_line(srpc::Log::WARN, __LINE__,
               reinterpret_cast<const int8_t*>(__FILE__), "replica is lagging");
srpc::log_line(srpc::Log::INFO, 0, nullptr, "no source location");  // <unknown>:0
```

`file` is `const int8_t*`, so `__FILE__` needs the cast. It must be null or
point to a NUL-terminated path that stays valid for the call. A null file and
line 0 print as `<unknown>:0`; SRPC's own messages pass no location, so they
all print that way.

Pass only levels 0 through 4. A level above `Log::DEBUG` fails an assertion
inside `log_line` (see the next section), and a negative level is printed with
the tag `?`. At `Log::FATAL`, `log_line` only logs; it does not end the
process.

The variadic `Log_debug`, `Log_info`, `Log_warn`, `Log_error` and `Log_fatal`
helpers are inline function templates in the consumer-side header
`tests/srpc_log.h`, not exported SRPC module functions. Include `srpc.hpp`
before it. Every helper passes no location. `Log_debug`, `Log_info`,
`Log_warn` and `Log_error` check the level before they format with
`std::format`; `Log_fatal` formats without that check, calls `log_line`
(which still filters by level) and then calls `::abort()`.
Copy that pattern or call `log_line` with a preformatted string. The
header's opening comment describes the logging implementation as an
inline-Rust DSL; the implementation is the canonical module `base/logging.rs`,
and the templates themselves match the `srpc.logging` API.

Setting the environment variable `MAKO_ASYNC_PROFILE` to a non-empty value that
does not start with `0` makes the reactor's drain log INFO messages beginning
`[async-prof]`, at most once a second on each thread, with process-wide
counters for the `Reactor`'s own stackless-task executor. The variable is read
once per process and does not change the log level.

### Assertion failures in generated C++

A failed SRPC assertion (`verify_at`, or a module's own verifier) writes a
native stack trace to stderr and then panics
with the message `verify failed at <file>, line <n>`. In generated C++ the
location usually names a line of a generated provider,
`goal0-crate-cpp/srpc.<module>.cppm` in the build directory, rather than the
canonical `.rs` file; open that file to find the canonical function. A
module's local verifier, such as the reactor's, reports its own line for every
check it makes, so use the stack trace to find the failing call. The client's
verifier reports the fixed path `rpc/client.rs` and line zero.

SRPC's build does not define `RUSTY_PANIC_ABORT`, so a panic in generated C++
is a thrown C++ exception, not an immediate abort. A failed SRPC assertion
throws `rusty::panic::AnyException`, which derives from `std::runtime_error`.
Most other panics, including a Rust `assert!` without a message, go through
`rusty::panic::do_panic` and throw `std::runtime_error`; a Rust `assert!` that
carries a message throws `std::logic_error`. All of these derive from
`std::exception`. Where the exception
ends depends on where it was thrown:

- On a poll thread, every task (the driver, the TCP reader, writer and accept
  tasks, `add_proxy` adapters and spawned stackless tasks) aborts the process
  when its poll unwinds, after logging FATAL `[PollThread] a task on the poll
  thread panicked; aborting, as the poll thread always has`. That line goes
  through the level filter like any other, so after `Log::set_level(-1)` the
  process aborts without it. Over TCP, a fast
  handler runs inside the reader task's poll, so an exception it throws ends
  the process. It is never sent back to the caller as an RPC error.
- An exception that leaves the body of a coroutine returning `rusty::Task`,
  such as an `async` handler, never unwinds out of a poll: the coroutine's
  `unhandled_exception()` calls `std::terminate()`, so the process ends on
  any thread, without the `[PollThread]` line.
- SRPC's own threads catch an escaping exception and call `std::abort()`
  without a log line: the poll thread's OS thread outside its tasks, the
  client's auto-reconnect workers and the thread that coordinates a
  `request_with_options` call.
- A client connection callback registered with `add_on_connected`,
  `add_on_disconnected`, `add_on_error`, `add_on_reconnecting` or
  `add_on_reconnected` runs inside a catch, so an exception it throws is
  discarded without a log line.
- A stackful handler, like any other fiber body, runs on its fiber's own
  stack, and nothing in SRPC catches an exception that leaves the fiber body.
  In one measured run, a failed assertion while a stackful handler decoded its
  request ended the server through libc++abi's
  `terminating due to uncaught exception` and SIGABRT, without the
  `[PollThread]` line. Keep exceptions inside the handler.
- A shutdown hook that throws is caught; `graceful_shutdown` logs it at ERROR
  and runs the remaining hooks.
- On a thread your code owns, outside a fiber and outside a coroutine, the
  exception propagates like any other C++ exception.

The Rust book's [assertion entry](srpc-book.md#an-assertion-reports-an-ownership-error)
lists the common reactor causes.

### Service and shutdown failures

For an unknown RPC id, compare the generated client and server headers.
Regenerate over the existing header to preserve IDs. Deleting the old header
before generation lets the random-ID generator assign new wire IDs.
Register services before `start`, which publishes their routing context.

A stalled poll worker affects all of its connections. Inspect inline
handlers, coroutine resumes, callbacks and fiber code for blocking calls.
An ordinary fiber handler can still block the worker on a synchronous RPC
wait. Longer timeouts do not repair that scheduling dependency.

Shutdown hooks run under the hook-list mutex, so registering another hook
inside a hook deadlocks. Run lifecycle operations on the owning thread,
outside a request handler and outside a signal handler. Close clients,
destroy the server and then shut down the poll thread. A shutdown initiated
on the poll worker skips the join, so the worker may outlive that call.

### CMake and CTest commands

Use the configured inventory to choose a suite. Chain the build and the tests
with `&&`: CTest runs whatever executable is on disk, so after a failed build
it would test stale binaries.

```sh
cmake -S . -B build -G Ninja -DCMAKE_BUILD_TYPE=Release
cmake --build build --parallel 4 && ctest --test-dir build -L srpc --output-on-failure
ctest --test-dir build -N -L srpc
ctest --test-dir build -R '^test_fiber$' --output-on-failure
./build/test_fiber --gtest_filter='FiberTest.SleepUsZero'
```

Three runtime-battery targets are plain programs that do not accept GoogleTest
filters: `test_reactor_minimal`, `test_native_policy` and `test_runtime_parity`.
So is the C smoke test `srpc_goal0_rand_kernel_smoke`, which CTest also runs
under `-L srpc`.
`test_fiber` and the other GoogleTest suites accept `--gtest_filter`.
`CMakeLists.txt` explicitly lists built test sources; a historical file in
`tests/` does not establish that a target exists or uses the current API. The
[coverage inventory](test-coverage.md) checks every C++ test source's
disposition and registration. Missing GoogleTest fails configuration unless
`BUILD_TESTING=OFF` explicitly disables test acceptance. Select tests with
`-L srpc` or a `-R` pattern: the vendored rusty-cpp tests are registered too,
but their executables are not in the default build, so a bare `ctest` reports
them as `Not Run` and exits non-zero.

The `srpc` library depends on the source gate, `srpc_goal0_source_gate`, so
building any target that links `srpc`, `test_fiber` included, first runs the
inventory and DSL checks, the extraction check, the contract tests, the
audits, `RUSTFLAGS=-Dwarnings cargo test`, `cargo test --doc` and
`cargo clippy -- -D warnings`. A Rust test, doctest or clippy failure therefore
appears as a failed C++ build before the `srpc` library compiles. So does a
missing `rg` (the DSL check needs ripgrep) or a Cargo cache that was never
warmed, since the source audit and the independence check run Cargo
`--offline`. A hard `RLIMIT_NOFILE` (`ulimit -Hn`) below 1401 fails the gate
too: the Rust unit test `connect_wait_accepts_a_descriptor_above_fd_setsize`
in `rpc/tcp_channel.rs` connects on a descriptor numbered 1400 or higher, and
it fails rather than skips when the hard limit cannot hold one. To rerun the
gate alone, use `cmake --build build --target srpc_goal0_source_gate`.
[What the gates hold](#what-the-gates-hold) describes both gates.

Sanitizers need a separate build tree, and the battery script creates it:

```sh
scripts/run_sanitizer_battery.sh address   # or thread, undefined
```

The script configures its own Release tree, `build-san-<mode>`, with
`-DSRPC_SANITIZER=<mode>`. It builds only `srpc_runtime_battery`, so the source
gate runs as a dependency of `srpc` and the dual-compile ABI gate does not. It
then runs `ctest -L runtime_battery` in that tree with
`ASAN_OPTIONS=detect_leaks=1` and the LSan suppressions in
`scripts/lsan_suppressions.txt`. Build only the battery in a sanitized tree:
sanitizer instrumentation can change the symbols an object defines, and the
dual-compile gate, which the default `ALL` target runs, requires exact strong
symbol sets.

The library's exported flags include debug information and frame pointers, so
tools such as `gdb ./build/test_fiber` can inspect frames without removing the
release configuration. The same flags begin with `-w`, which hides every
warning in SRPC's and Lion's generated providers. When a generated module
misbehaves at run time, recompile that provider without `-w`, for example with
`-Werror=return-stack-address`, before suspecting the canonical Rust. That
warning reports a function or lambda that returns a reference to a local, a
defect that compiles silently under `-w`. Remove `-w` itself: Clang's `-w`
overrides a `-Werror=` flag in either order, so a flag added beside it
reports nothing.
[Build settings for C++ measurements](#build-settings-for-c-measurements)
lists the full flags.

A BMI target-feature mismatch fails with `precompiled file '…' was compiled
with the target feature '…' but the current translation unit is not`. It
requires consistent module and importer flags (`-march=native` on both sides)
and a fresh build tree on the machine that uses it. A pure module consumer
whose link closure mixes `srpc` with the rusty port targets can instead fail
with CMake's `Disagreement of the location of the 'std' module`;
[Build wiring](#build-wiring) points to the `CXX_SCAN_FOR_MODULES OFF`,
`CXX_MODULE_STD OFF` and module-map recipe. An SRPC name that is undeclared
after `#include "srpc.hpp"` may live in a module the umbrella leaves out; see
[What the umbrella header gives you](#what-the-umbrella-header-gives-you). A
payload type serializes with its canonical encoding when it has one and with
its own `serialize`/`deserialize` pair in both directions otherwise; a type
with neither does not compile, and neither does a `rusty::` collection or
`std::tuple` of a type serialized, deserialized or tested with
`has_Serialize`/`has_Deserialize` earlier in the translation unit than its
pair is declared. [Your own C++ types](#your-own-c-types) gives the rule.

For a canonical source change, Cargo tests alone do not establish C++ ABI or
runtime behavior. Three checks cover different things. `srpc_goal0_source_gate`
runs the canonical-source checks, the ownership audits, the Cargo tests and
clippy. `srpc_goal0_dual_compile` recompiles every generated provider and
compares its strong symbols and imports with the expectations in
`scripts/check_srpc_crate_mode.py`.
The `srpc_runtime_parity` test runs the Rust test `runtime_parity_transcript`
and the C++ program `test_runtime_parity`. Each must print one transcript equal
to a fixed contract: timer order and suspension, a respected deadline, a wait
still pending before a foreign-thread wake, that wake completing on the owner
thread with value 7, an RPC reply of 42, error 0 on success and error 2 for a
missing method. The two transcripts must also be equal:

```sh
ctest --test-dir build -R '^srpc_runtime_parity$' --output-on-failure
```

Like the other paired fixtures, it is bounded evidence, not proof of
equivalence for every input or interleaving
([What the gates hold](#what-the-gates-hold)).

---
