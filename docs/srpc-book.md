# The sRPC book

sRPC is an RPC library written in Rust. This book starts with a working Rust
service and client, then explains the runtime, protocol and public APIs used by
native Cargo applications. The Rust library uses Rust std, the
[Lion](https://github.com/stonysystems/lion) async runtime (three pinned crates)
and a small C/assembly kernel.

The [C++ companion](srpc-cpp-book.md) covers translation, CMake builds, service
code generation and C++ application APIs. Those tools are a separate way to use
the canonical Rust implementation.

## Contents

1. [Getting started](#1-getting-started)
2. [Architecture](#2-architecture)
3. [Fibers](#3-fibers)
4. [The reactor pattern](#4-the-reactor-pattern)
5. [Event system](#5-event-system)
6. [I/O layer: polling and connections](#6-io-layer-polling-and-connections)
7. [RPC protocol](#7-rpc-protocol)
8. [RPC client](#8-rpc-client)
9. [RPC server](#9-rpc-server)
10. [Serialization](#10-serialization)
11. [Reliability features](#11-reliability-features)
12. [Threading and synchronization](#12-threading-and-synchronization)
13. [Performance tuning](#13-performance-tuning)
14. [Pitfalls and best practices](#14-pitfalls-and-best-practices)
15. [Troubleshooting](#15-troubleshooting)
16. [Rust API and verification](#16-rust-api-and-verification)
17. [Known limitations and improvement opportunities](#17-known-limitations-and-improvement-opportunities)

---

## 1. Getting started

sRPC is a Rust RPC library. Applications implement services, serialize requests and
use clients through the `srpc` crate. The runtime uses Lion's executor, I/O
reactor and timer wheel, running over an epoll backend that sRPC supplies. On top
of them sRPC provides TCP and in-memory transports, stackful fibers and events,
support for standard Rust futures, and request reliability policies. Chapter 2
describes how the work is divided.

The library is built from Rust std, Lion's runtime crates (which bring Verus's
erased `vstd` library) and a small C/assembly kernel for native operations and
fiber context switching. Cargo builds it without the C++ runtime, transpiler or
submodules. The [C++ companion](srpc-cpp-book.md) describes a separate consumer of
the same Rust implementation, including its service generator and typed proxies.

### Scope and requirements

sRPC targets Linux on x86_64 and aarch64; `build.rs` stops with an error on any
other operating system or architecture. Install a Rust toolchain, a C compiler and
an archiver. The test commands below need at least Rust 1.87:
`tests/tcp_transport_rust.rs` calls `usize::is_multiple_of`, stable since 1.87,
and the locked development dependencies (`proptest` among them) declare 1.85.
`Cargo.toml` declares no `rust-version` of its own, and the repository names no
tested minimum toolchain. `cargo test --locked --workspace --all-targets` also
needs a hard `RLIMIT_NOFILE` of at least 1401: the unit test
`native_connect_tests::connect_wait_accepts_a_descriptor_above_fd_setsize` in
`rpc/tcp_channel.rs` connects through descriptor 1400, raises the soft limit
itself when it is lower, and fails rather than skips when the hard limit cannot
hold that descriptor. The clippy command also needs a Clippy that knows every
lint the sources allow by name, such as `clippy::manual_is_multiple_of` in
`base/misc.rs`: under `-D warnings` an unknown lint name is an error. `build.rs`
uses `CC` and `AR` when set, otherwise `cc` and `ar`, and selects the fiber
assembly for the target architecture. The native build currently assumes those
tools produce code for the Cargo target.

On aarch64 Linux, `core::ffi::c_char` is `u8`, but `Server::start` and
`Client::connect` take the address as `*const i8`. This book's examples therefore
pass `address.as_ptr().cast()`, which type-checks on both architectures. Several of
the repository's own Rust test files pass the pointer uncast, so
`cargo test --all-targets` does not type-check on aarch64 ([K28](#k28)). The aarch64
fiber context switch also does not save `d8`–`d15`, floating-point registers that
the calling convention makes callee-saved; chapter 3 describes the consequence.

The root Cargo package's only production dependencies are the Lion crates
`lion-reactor`, `lion-executor` and `lion-net`, git dependencies on Lion's
repository pinned to one commit and built with default features off, which leaves
out Lion's `mio` feature. They bring the other Lion crates and Verus's erased `vstd`
library from Verus's git repository. Its property tests use `proptest` as a
development dependency. The library is consumed from a checkout; `Cargo.toml`
currently sets `publish = false`.

### Building and testing sRPC

```sh
git clone https://github.com/stonysystems/srpc
cd srpc
cargo test --locked --workspace --all-targets
cargo test --locked --workspace --doc
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo doc --locked --no-deps --open
```

These commands need no submodule. The first build fetches Lion from Lion's git
repository at the pinned commit, `vstd` and its macro crates from Verus's git
repository, and crates.io crates for those macros and for the `proptest`
development dependency; after that Cargo also works offline. For an application
beside the checkout, create a Cargo project and add a path dependency:

```sh
cargo new ../hello-srpc
```

In `hello-srpc/Cargo.toml`:

```toml
[dependencies]
srpc = { path = "../srpc" }
```

`bench/` and `verify/` are separate Cargo workspaces. The regular test command does
not run benchmarks or Verus; the performance and verification sections give their
commands. Tests and documentation checks run locally; this repository has no CI.

### The shape of a service

A Rust service implements `srpc::server::Service`. Registration associates an RPC id
with a dispatch mode. Dispatch reads the arguments and supplies a writer for the
reply. Choose ids as part of your protocol and keep client and server definitions in
agreement.

The following complete `src/main.rs` performs an RPC without opening a network
port. Both endpoints use factories backed by one in-memory switchboard. It exercises
the real client, service dispatch and serialization code.

```rust
use std::ffi::CString;
use std::sync::Arc;

use srpc::client::{deserialize_from, Client, FutureAttr};
use srpc::inmemory_channel::{make_inmemory_factory_proxy, InMemoryFactory, InMemorySwitchboard};
use srpc::reactor::PollThread;
use srpc::serializable::{BinaryReadArchive, BinaryWriteArchive, Deserialize, Serialize};
use srpc::server::{Request, Server, ServerReplyFn, Service, WeakServerConnection};

const DOUBLE: i32 = 0x00E0_0042;

struct DoubleService;

impl Service for DoubleService {
    fn __reg_to__(&mut self, server: &mut Server, service_index: usize) -> i32 {
        server.reg_fast_rpc(DOUBLE, service_index)
    }

    fn __dispatch__(&self, rpc_id: i32, mut req: Box<Request>, connection: WeakServerConnection) {
        assert_eq!(rpc_id, DOUBLE);
        // Decoding past the end of the body panics, so check the length first.
        if req.src.remaining() < std::mem::size_of::<i64>() {
            srpc::server::reject_malformed_request(&req, &connection);
            return;
        }
        let mut value = 0_i64;
        {
            // SAFETY: the boxed request owns this source for the entire read.
            let mut reader = BinaryReadArchive::new(unsafe {
                srpc::serializable::make_source_proxy_buffer(&raw mut req.src)
            });
            Deserialize::deserialize(&mut value, &mut reader);
        }

        if let Some(connection) = connection.upgrade() {
            let writer: ServerReplyFn = Some(Box::new(move |out: &mut BinaryWriteArchive| {
                Serialize::serialize(&(value * 2), out);
            }));
            connection.reply(&req, 0, writer);
        }
    }
}

fn main() {
    let switchboard = Arc::new(InMemorySwitchboard::new());
    let address = CString::new("inmemory://double").unwrap();
    let server_poll = PollThread::create();
    let client_poll = PollThread::create();

    let mut server = Server::new(Some(server_poll.clone()));
    server.set_channel_factory(Some(make_inmemory_factory_proxy(Arc::new(
        InMemoryFactory::new(switchboard.clone()),
    ))));
    server.reg_service(Box::new(DoubleService));
    // SAFETY: address is NUL-terminated ASCII and remains alive for the call.
    assert_eq!(unsafe { server.start(address.as_ptr().cast()) }, 0);

    let client = Client::create(client_poll.clone());
    client.set_channel_factory(Some(make_inmemory_factory_proxy(Arc::new(
        InMemoryFactory::new(switchboard),
    ))));
    assert_eq!(client.connect(address.as_ptr().cast(), true), 0);

    let reply = client.request(DOUBLE, &FutureAttr::default(), |out| {
        Serialize::serialize(&21_i64, out);
    }).expect("request accepted");
    reply.wait();
    assert_eq!(reply.get_error_code(), 0);
    let mut doubled = 0_i64;
    deserialize_from(reply.get_reply(), &mut doubled);
    assert_eq!(doubled, 42);
    println!("double(21) = {doubled}");

    client.close();
    drop(client);
    server.graceful_shutdown(1_000);
    drop(server);
    client_poll.shutdown();
    server_poll.shutdown();
}
```

Run it with `cargo run --manifest-path ../hello-srpc/Cargo.toml` from the sRPC
checkout. The expected output includes `double(21) = 42`. Nothing in the build
compiles this book's examples ([K148](#k148)). The maintained
[in-memory round-trip tests](../tests/rpc_roundtrip_inmemory_rust.rs) exercise the
same path, an unknown RPC id, and a request rejected for invalid UTF-8.

`Server::start` is `unsafe` because it reads the address through a raw pointer up
to its NUL. It also treats those bytes as UTF-8 without checking them, so the
address must be valid UTF-8, which an ASCII address always is ([K24](#k24)).
`Client::connect` also reads the address through the raw pointer up to its NUL,
replacing any invalid UTF-8 with U+FFFD, but is not marked `unsafe`; the pointer
must still be null or point to a NUL-terminated string readable for the whole
call ([K39](#k39)).

The handler checks the body length before decoding because the decoder does not
report a short body. `BinaryReadArchive::failed()` reports only invalid UTF-8 in a
complete `String`; a value of any type that runs past the end of the body panics
in the decoder. Over TCP a decoding panic happens on a `PollThread`, which aborts
the whole process, and a panic in a `reg_rpc` handler's fiber aborts the process
on any transport. With the in-memory transport a `reg_fast_rpc` handler's panic
unwinds into the thread that sent the request. A handler cannot guard the message
header: a TCP server aborts when a request body ends inside the xid, and a TCP
client aborts when a reply body ends before its header is complete ([K21](#k21)).
Chapter 10 describes the decoding failure model, including a length prefix too
large to allocate.

`reg_fast_rpc` dispatches inline on the delivering thread. A handler on that path
must finish without blocking. `reg_rpc` gives the handler a stackful fiber on the
delivering thread's reactor. With the in-memory transport that thread is the
sender, here `main`, so a `reg_rpc` handler that waits on an event resumes only
when `main` runs `Reactor::run_loop`, which it cannot do while blocked in
`reply.wait()` (chapters 12 and 14). Both registration calls return 17 for an id that is
already registered, but `Server::reg_service` ignores the value `__reg_to__`
returns, so a collision is silent ([K23](#k23)). The server chapter explains dispatch
choices, registration and deferred replies.

The callback is `Some(Box::new(...))` because `ServerReplyFn` is an optional owned
writer. The service has a shared `&self` dispatch receiver and must satisfy
`Send + Sync`. Synchronize mutable application state instead of treating dispatch
as an exclusive borrow of the service.

The in-memory transport delivers inline and does not reproduce TCP stream framing
or asynchronous network timing. Use the TCP and runtime tests as well when changing
transport behavior.

### Navigating the Rust API

Import types from their modules, for example `srpc::client::Client`,
`srpc::server::Service` and `srpc::reactor::PollThread`. `src/lib.rs`, generated
from `rust-modules.toml`, declares one flat module per canonical source file and
re-exports nothing at the crate root. The `base/`, `misc/`, `reactor/` and `rpc/`
directories do not appear in module paths: `rpc/client.rs` is `srpc::client`.

Application state uses ordinary Rust ownership: `Arc`, `Rc`, `Box`, `Option`,
closures and standard futures. The RPC surface has the same shape as the generated
C++ API, as the example shows. Calls return `i32` status codes rather than typed
errors: `Server::start` returns 0 or -1, and client operations return errno-style
codes that chapter 15 lists. Error callbacks registered with
`Client::add_on_error` receive an `RpcError` instead. A request returns
`Result<Arc<Future>, i32>`, addresses are raw C-string pointers, and a
hand-written dispatcher reads its arguments through the `unsafe`
`make_source_proxy_buffer`.

An `Arc<T>` does not make `T` thread-safe. `Client` is `Send + Sync`, so one
`Arc<Client>` may be used from several threads; reactor events and fibers, by
contrast, stay on their creating thread.

There are three different future mechanisms:

| Type | What drives it |
| --- | --- |
| `srpc::client::Future` | RPC reply delivery; its blocking waits use an OS condition variable |
| `srpc::future::FiberFuture<T>` | A promise resolved while a stackful fiber yields to its reactor |
| `std::future::Future` | An inline first poll in the reactor's spawn call; after that, Lion's executor when it was spawned on the `get_reactor()` reactor of a `PollThread` whose driver is running, otherwise that reactor's own executor, pumped by its `run_loop` (chapter 3) |

Calling `.wait()` on an RPC future blocks the calling OS thread. It is not an
`.await` operation and cannot make progress if that same thread must deliver the
reply. The client and reactor chapters explain these differences in detail.

---

## 2. Architecture

### The crate and its modules

The production library is one Cargo crate. Its Rust modules live in `base/`,
`misc/`, `reactor/` and `rpc/`; `src/lib.rs` includes them with `#[path]` declarations.
The source layout groups responsibilities without creating separate Rust crates.

| Area | Main responsibilities |
| --- | --- |
| `base/` | Numeric and timing helpers, logging, diagnostics and synchronization helpers |
| `misc/` | Serialization, payload containers, statistics and randomness |
| `reactor/` | The `PollThread` driver and the epoll backend its Lion runtime runs on, stackful fibers, events, fiber futures and standard-future scheduling |
| `rpc/` | Services, clients, transports, wire framing, request policies and connection state |

`Client`, `ClientConnection`, `ClientPool` and the RPC `Future` are all in
`rpc/client.rs`, exposed as `srpc::client`. `Reactor`, `Fiber`, `PollThread` and the
event types are in `reactor/reactor.rs`, exposed as `srpc::reactor`. The separate
`srpc::future` module contains fiber promises and futures.

The reactor uses the transport-facing `PollableBase` contract from
`rpc/pollable_proxy.rs`. Directory names therefore do not define a strict dependency
hierarchy. Read module imports and trait bounds when changing ownership across a
boundary.

### Runtime ownership

```mermaid
flowchart TD
    App["Rust application: Service and Client"] --> RPC["RPC dispatch, serialization and reliability"]
    RPC --> TCP["TCP transport"]
    RPC --> Memory["In-memory transport"]
    Memory --> Inline["Peer callback on the sending thread"]
    TCP --> Poll["PollThread: Lion runtime over epoll"]
    Poll --> Lion["Lion tasks: TCP reader, writer and accept tasks, pending standard futures"]
    Poll --> Reactor["Thread-local Reactor: fibers and events"]
    Lion --> Native["Native C/assembly kernel"]
    Reactor --> Native
```

A `PollThread` owns a worker thread that services commands and I/O. That thread
runs a Lion runtime over sRPC's epoll backend: the executor and I/O reactor come
from the pinned `lion-executor` and `lion-reactor` crates, the timer wheel from the
`lion-timer-wheel` crate they depend on, and the TCP stream and listener types from
`lion-net` (Chapter 4). TCP connections and listeners run on that runtime as reader,
writer and accept tasks. A standard future spawned on the thread's `get_reactor()`
reactor that is still pending after its first, inline poll also becomes a Lion task
there. On a thread with no `PollThread`, on a `PollThread` whose driver has stopped,
or on another reactor such as `get_disk_reactor()`'s, the `Reactor`'s own stackless
executor holds pending futures instead, and they progress only when that thread
runs that reactor's `run_loop`.

Each worker has its own thread-local reactor, which keeps that thread's fibers and
events; the worker's driver task drains it, one `run_loop` pass per turn. When that
pass found work, or a wake arrived during the turn, the driver wakes itself and
yields to the Lion runtime before the next turn, so Lion's other tasks and its
descriptor polling keep running while fibers keep waking each other. Only its last
turn, after `shutdown()`, repeats passes without yielding. Commands cross that boundary through
synchronized queues; the reactor's fibers and events do not move to the submitting
thread.

A server freezes service registration before dispatch. Its shared service context
owns boxed `Service` implementations, whose `Send + Sync` bounds and shared dispatch
receiver let the implementation synchronize application state explicitly. With TCP,
one server currently uses one dispatch poll thread. The `Server` configuration and lifecycle
handle is not itself a freely shared Rust value.

Clients retain shared connections and RPC futures. The `Client` handle itself is
`Send + Sync`: its connection slot and staged configuration are behind mutexes and its
scalars are atomics, so a reply callback on the poll thread may issue the next request
through the same handle. Connection state, future completion and reliability managers
use their own synchronization. Keep the
properties of these types separate when designing a multithreaded application.

### The path of one request

1. The application calls `Client::request`, `request_with_options` or
   `request_async`, supplying a method id and an argument writer.
2. The client connection checks admission and request policy, assigns a transaction
   id, and serializes `v64 xid | i32 rpc_id | arguments`.
3. TCP adds the frame header and sends the bytes. The receiving TCP channel handles
   partial reads and reconstructs complete frames. An in-memory connection looks up
   its listener in a shared switchboard (bind address to listener) only when it
   connects. Each send then copies the body and calls the peer's frame callback
   synchronously on the sending thread, with no frame header.
4. The server selects the registered service and dispatch mode. A fast method runs
   inline on the thread that delivers the frame; any other method starts a fiber on
   that thread's reactor. That thread is the server's poll thread for TCP and the
   sending thread for the in-memory transport. The `Service` implementation decodes
   arguments and replies through a live connection.
5. The reply carries `v64 xid | v32 error | v64 server_instance_id | payload`.
   Client delivery first takes the `request_async` callback in slot `xid % 16384`, if
   one is installed, and looks up the xid in the pending-future map only when that
   slot is empty. A slot does not record its callback's xid, so an outstanding
   `request_async` callback can take the reply meant for a future-based request
   (chapter 8, "Fire and forget: `request_async`"). ([K41](#k41))

Request completion, timeout, close and retry can race. The client chapter describes
which object owns each stage and how replay relates to the caller's wait budget.
The wire protocol chapter describes the framing and native-endian encoding limits.

### The native kernel

Cargo compiles the nine C sources listed in
[native-kernel-sources.txt](../scripts/native-kernel-sources.txt), plus the selected
architecture's fiber assembly, and links them as `libsrpc_native.a`. They provide
native OS/resource operations, clock and entropy access, platform layouts, stack
allocation and context switching.

Scheduling decisions, events, serialization, framing and RPC policies remain Rust
code. A native binding is not a second implementation of those policies. The
[ownership notes](canonical-rust-runtime.md) record the boundary in more detail. The
[native binding inventory](../scripts/native-abi-bindings.json) pins the Rust
declarations of the types laid out as C types (the pthread types, `FILE`,
`srpc_fiber_ctx` and `srpc_fiber`), each with its C type and owning header. It
does not cover the Rust `extern "C"` function declarations, and no inventory pins
those against the C sources. ([K119](#k119))

Unsafe contracts are concentrated at raw archive pointers, native handles, FFI and
context switching. Standard Rust ownership still applies on either side of a safe
wrapper; each unsafe operation needs its documented lifetime and ownership
preconditions to hold. In the API an application ordinarily uses, these contracts
appear at items such as these, each with a `# Safety` section in its source:
`Server::start`, an `unsafe fn` that reads a raw C-string address;
`make_source_proxy_buffer` and `make_sink_proxy_buffer`, the `unsafe fn`s that wrap
a raw `BufferSource` or `BufferSink` pointer for an archive (a hand-written `Service`
handler reads its request body through the first); the unsafe `Job` trait; and, for
a custom transport, the unsafe `ChannelListenerBase` trait and
`ChannelConnectionBase::send_frame`, an `unsafe fn` that reads a raw payload pointer
and size. `Client::connect` is an exception among the methods an application calls
directly: it reads the same kind of raw C-string address as `Server::start`, but it
is a safe `fn`, so the compiler does not hold the caller to the requirement that the
pointer be null or a NUL-terminated string readable for the whole call. ([K39](#k39))
A `request_async` reply callback receives its payload as a raw pointer and length,
which it reads with its own `unsafe` code while the callback runs.

### Finding code and tests

| Path | What to read there |
| --- | --- |
| `src/lib.rs` | Public module index, generated from `rust-modules.toml` |
| `base/`, `misc/`, `reactor/`, `rpc/` | Canonical library implementation |
| `build.rs` | Cargo's native C/assembly build |
| `tests/*_rust.rs` | Rust integration and property tests |
| `tests/helpers/` | Crate-internal test modules that `reactor/reactor.rs` and `rpc/tcp_channel.rs` include under `cfg(test)` |
| `bench/` | Separate Cargo package: leaf-codec microbenchmarks (`src/main.rs`) and the `rpc_echo` TCP round-trip benchmark (`src/bin/rpc_echo.rs`, run by `scripts/run_rpc_echo_bench.sh`) |
| `verify/` | Separate Verus verification package |
| `scripts/` | Source/native audits, benchmark commands and verification entry points |

Changes to `src/lib.rs` come from `scripts/extract_srpc_rust.py`; edit the module
manifest and canonical sources instead of adding an alternative implementation
under `src/`.

The repository also contains C++ headers, generation metadata and CMake targets for
the optional translated library. They are explained in the
[C++ companion](srpc-cpp-book.md). Cargo does not load them. Contributors changing
canonical code must validate both consumers as described in [CLAUDE.md](../CLAUDE.md).

---

## 3. Fibers

A fiber lets a handler suspend in the middle of an ordinary function and resume
with its local variables intact. sRPC uses stackful fibers for handlers that need
to wait on an sRPC event, a fiber sleep or a `FiberChannel` receive. Waiting for
the reply to another RPC is not one of these: the client `Future` blocks the OS
thread even inside a fiber (see "Where fibers come from in the RPC path"). Each
fiber has its own stack, but fibers on one reactor share one operating-system
thread and run cooperatively.

`srpc::reactor::{Fiber, Reactor}` contains the scheduler and fiber handles.
`srpc::fiber::this_fiber` provides operations on the currently running fiber.
The same reactor also polls standard Rust futures, described later in this chapter.

### Why fibers instead of threads

A suspended fiber leaves its worker free to handle other requests. Creating one
operating-system thread for every waiting request would instead leave scheduling
and a much larger population of threads to the kernel. Every sRPC fiber stack
is `kDefaultStackBytes`, a fixed 1 MiB, plus one guard page; no API or build
option changes the size. Pages of the mapping become resident only when the
fiber touches them. A fiber that overruns its stack, through deep recursion or
large local arrays, faults on the guard page with SIGSEGV, which by default
kills the process; keep large buffers on the heap.

| Property | Operating-system thread | sRPC fiber |
|----------|-------------------------|------------|
| Scheduling | The kernel can preempt it | Runs until it yields, waits, or returns |
| Parallel execution | Can run on another CPU | Shares its reactor's thread |
| Waiting | A blocking call blocks this thread | An sRPC fiber wait suspends this fiber |
| State shared with peers | Usually needs synchronization | Can use `Cell` and `RefCell` on the same thread |
| Stack | Allocated by the thread runtime | Native fiber stack, a fixed 1 MiB |

A blocking socket call, `std::thread::sleep`, or a long computation still blocks
the entire reactor thread. Use the fiber sleep helpers for a delay inside a
fiber. Move blocking work to a separate thread, and arrange an owner-thread
notification when it finishes.

### Sharing state within one reactor

Use `Rc<Cell<T>>` for small copyable values and `Rc<RefCell<T>>` for compound
state shared by local fibers. Release every `RefCell` borrow before a suspension
point. Another fiber may access that state before the first one resumes.

This complete example runs two fibers on the calling thread. Both finish before
`create_run` returns, so the result is immediately available.

```rust
use srpc::reactor::Fiber;
use std::cell::Cell;
use std::rc::Rc;

fn main() {
    let count = Rc::new(Cell::new(0));
    for _ in 0..2 {
        let count = count.clone();
        Fiber::create_run(move || count.set(count.get() + 1));
    }
    assert_eq!(count.get(), 2);
}
```

Cooperative scheduling does not relax Rust's aliasing rules. Do not keep an
exclusive borrow of shared state across a call that can suspend or run other
fibers, such as an event wait, a fiber sleep or `create_run` (see below). A
retained `RefMut` will make a competing borrow panic; constructing another
mutable reference with a raw pointer can instead cause undefined behavior.

A panic that propagates out of a fiber body aborts the whole process. The body
runs below `fiber_task_entry_thunk`, the `extern "C"` function the native engine
enters on the fiber stack, and a panic cannot unwind through it. That covers a
failed `RefCell` borrow, an `unwrap`, an assertion and a failed sRPC verify
alike: the code that created or resumed the fiber never sees the panic.

### The fiber API

`Fiber::create_run` takes an `FnMut() + 'static` closure and returns `Rc<Fiber>`.
Move owned values or cloned handles into the closure. The `'static` bound prevents
it from borrowing a local variable that may disappear while the fiber is paused.

| Operation | Behavior |
|-----------|----------|
| `Fiber::create_run(body)` | Run the body immediately until its first suspension or completion, then, on a thread without a running `PollThread`, call `run_loop(false, true)` once |
| `Fiber::current_fiber()` | Return `Option<Rc<Fiber>>` for this thread's running fiber |
| `fiber.finished()` | Report whether the body has finished or its fiber has been recycled |
| `reactor.continue_fiber(&fiber)` | Resume a fiber suspended in `r#yield()`; not for a sleeping, waiting or finished fiber (see below) |
| `this_fiber::current()` | Return the current fiber, or `None` |
| `this_fiber::get_id()` | Return its local ID, or zero outside a fiber |
| `this_fiber::in_fiber_context()` | Distinguish running inside a fiber from ordinary thread code |
| `this_fiber::r#yield()` | Suspend until the owner explicitly resumes the fiber; a no-op outside a fiber |
| `this_fiber::sleep_us(us)` | Suspend for a relative delay in microseconds |
| `this_fiber::sleep_ms(ms)` / `sleep_s(seconds)` | Convert to microseconds and sleep |
| `this_fiber::sleep_until_us(deadline)` | Sleep until an absolute `Time::now(true)` deadline |

`yield` is a Rust keyword, so the function uses the raw identifier `r#yield`.
Fiber IDs begin at zero on each thread. The first fiber's ID can therefore equal
the value returned outside fiber context. Test `in_fiber_context()` or `current()`
when that distinction matters. IDs are not a process-wide identity, and a reused
fiber receives a fresh ID.

A positive sleep requires fiber context; outside a fiber it fails an sRPC
verify, which panics, unless the delay has already elapsed by the time the wait
begins. Zero-duration sleeps and deadlines that have already passed return
immediately. The millisecond and second helpers use wrapping multiplication, so
keep their arguments within the microsecond range.
`Fiber::sleep(us)` is another entry point for the relative microsecond sleep.

Build an absolute deadline from `srpc::basetypes::Time::now(true)`, which reads
`CLOCK_MONOTONIC` in microseconds and is the clock that `sleep_until_us` and
timed event waits measure against. The flag selects the clock, not just its
precision: `Time::now(false)` reads a coarse wall clock counted from the Unix
epoch, so a deadline built from it lies decades in the future and the fiber
effectively never wakes. ([K106](#k106))

### `create_run` runs the body immediately

`create_run` enters the new body at once and runs it until its first suspension
or its end, on every thread. On a thread without a running `PollThread` it then
calls `run_loop(false, true)` on its reactor before it returns. That call
repeats its drain until a pass finds nothing ready, so other fibers whose events
are ready, expired timers and ready stackless tasks can all run inside the call.
The new body, and on such a thread the drain, are why `create_run` counts as a
suspension point for `RefCell` borrows. The drain also sets the reactor's
`looping_` flag to false, as every `run_loop(false, ...)` call does, so a fiber
created by code running inside `run_loop(true, ...)` on the same reactor makes
that loop return at its next idle pass (chapter 4).

On a poll thread, while its Lion runtime runs, `create_run` runs no drain. It
returns once the body suspends or finishes, and fibers the body made ready,
like any other fiber whose event is ready or whose timer has expired, resume in
a later pass of the driver's `run_loop` (chapter 4). A call from another task on
the runtime, such as a TCP reader task starting a handler fiber, wakes the
driver for that pass. A `create_run` made after a `shutdown()` has ended the
driver's last turn, but before the runtime's loop returns, runs no drain either,
and no driver pass follows (chapter 12).

During the drain on a thread without a running `PollThread`, the thread's
running-fiber slot still names the new fiber, which by then is suspended or
already recycled. Code the drain runs outside any
fiber, such as a stackless task's poll, therefore sees `in_fiber_context()`
return true and `current()` and `get_id()` report that fiber, and a
`this_fiber::r#yield()` there panics instead of doing nothing. ([K88](#k88))

A plain yield does not put a fiber on an automatic runnable queue. Keep the
returned handle and resume it when your own scheduling condition is satisfied.
The reactor's `run_loop` wakes event waiters and ready futures; it does not resume
an arbitrary fiber that only called `r#yield()`.

```rust
use srpc::fiber::this_fiber;
use srpc::reactor::{Fiber, Reactor};
use std::cell::RefCell;
use std::rc::Rc;

fn main() {
    let reactor = Reactor::get_reactor();
    let trace = Rc::new(RefCell::new(Vec::new()));
    let inside = trace.clone();
    let fiber = Fiber::create_run(move || {
        inside.borrow_mut().push(1);
        this_fiber::r#yield();
        inside.borrow_mut().push(3);
    });
    assert_eq!(&*trace.borrow(), &[1]);
    trace.borrow_mut().push(2);
    reactor.continue_fiber(&fiber);
    assert!(fiber.finished());
    assert_eq!(&*trace.borrow(), &[1, 2, 3]);
}
```

Each temporary borrow in this example ends at its semicolon, before the yield.
For production code, an event wait usually expresses the condition more clearly
than a bare yield and a separately stored fiber handle.

Use `continue_fiber` only on a fiber suspended in `r#yield()`. A fiber that is
sleeping or waiting on an event is `PAUSED` too, and `continue_fiber` resumes it
just the same: the wait returns at once without re-checking its event, and the
event stays armed with that fiber recorded as its waiter. When the event later
becomes ready or times out, the loop can still treat the fiber as its waiter.
If a body is suspended on that fiber by then, the loop resumes it from whatever
suspension it is in, which after reuse can belong to an unrelated body; if the
fiber is running at that moment, the loop's sRPC verify panics, and because that
loop is then running on a fiber stack, the process aborts. On a finished or
recycled fiber, `continue_fiber` fails an sRPC verify, which panics.

### Lifecycle

The public `FiberStatus` values describe the scheduler's state transitions.
Fiber reuse is a build flag, `REUSE_FIBER`, and both checked-in builds (Cargo's
`build.rs` and CMake) set it, so the table describes a library with reuse on.

| State | Meaning |
|-------|---------|
| `INIT` | Allocated, not yet entered |
| `STARTED` | Running a body for the first time on a newly allocated fiber |
| `PAUSED` | Suspended on the fiber stack: in `r#yield()`, a fiber sleep or an event wait |
| `RESUMED` | Running after a continuation; a new body on a pooled fiber also starts in this state |
| `FINISHED` | The body returned. Transient: the fiber becomes `RECYCLED` before `create_run` or `continue_fiber` returns |
| `RECYCLED` | In the reuse pool, or taken from it for a new body that has not been entered yet |
| `FINALIZING` | Defined, but no sRPC code sets it; it is not a stack-unwinding cancellation mechanism |

Through the managed API a caller therefore never sees `FINISHED`. Test
`fiber.finished()`, which is true for both `FINISHED` and `RECYCLED`, instead of
comparing the status with `FINISHED`.

The reactor owns its active fiber registry and restores the previously running
fiber after a nested `create_run` or continuation. Reuse recycles the `Fiber`
object itself, not only its stack. Once a body finishes, the `Rc<Fiber>` that
`create_run` returned goes into the thread's pool, and a later `create_run` on
that thread takes it out again (the pool hands out the most recently finished
fiber first), with a fresh ID and the new body. A handle kept from the
earlier call then names the new task: `finished()` turns false again while that
body runs or is suspended, and `continue_fiber` on it resumes the unrelated
body. On a thread without a running `PollThread`, the handle can name a later
body even before `create_run` returns: if the body finishes at once, its fiber
is already back in the pool when `create_run` runs its drain, and a fiber
resumed there that calls `create_run`
can take it, so `finished()` on the returned handle can be false although your
body has finished. To learn that a body has finished, have the body record it
itself, for example in a `Cell` flag or by setting an event, and never use the
handle as a durable task identity.

The pool has no size limit and never frees a fiber it holds. The thread keeps
as many fiber stacks as it ever had unfinished fibers at once, and they stay
mapped, with every page a body touched still resident, until the reactor is
dropped, normally at thread exit. ([K86](#k86))

### Abandoning a paused fiber

Dropping the handle returned by `create_run` does not cancel the task. The
reactor's registry also holds the fiber, so a registered event or deadline can
still wake it. A fiber suspended in `r#yield()` is on no event or ready queue,
though, and only a retained handle can resume it. Drop that handle and the
fiber, its 1 MiB stack and everything on that stack are never freed.

Tearing down the owner does not reclaim suspended fibers either. A suspended
fiber's own stack holds a strong reference to its `Fiber`, so when the reactor
drops its registry, the fiber, its task storage and its stack mapping leak.
That stack is never unmapped, and no frame on it is unwound, so local guards and
other values there never get their `Drop` calls. A fiber suspended in an event
wait or a fiber sleep also holds references to the thread's `Reactor` on its
stack, so that reactor is never dropped when the thread exits, including a
`PollThread`'s worker thread at shutdown. `FINALIZING` and the finalization flag
do not change any of this. Finish outstanding work, or arrange for waiting
fibers to resume and return, before tearing down the owner.

### Where fibers come from in the RPC path

A service registers an ordinary handler with `Server::reg_rpc`. Dispatch then
starts a fiber for that request with `create_run`, so the handler can suspend on
sRPC events and fiber sleeps while other work on its thread proceeds. A handler
registered with `reg_fast_rpc` runs inline in the transport's frame callback.
With TCP, that callback runs on the poll thread. A fast handler must return
promptly or start work that can complete later.

Because every `reg_rpc` handler is a fiber body, a panic in one aborts the
server process; a client in another process gets no error reply, only a closed
connection. With TCP a panicking fast handler aborts the process as well: it
runs inside the connection's reader task, and every task on a `PollThread`
aborts the process if its poll unwinds.

Nothing limits how many request fibers can be suspended at once. A request that
finds no pooled fiber maps a new 1 MiB stack, and if that `mmap`, or the
`mprotect` that sets up its guard page, fails, the engine calls `abort()`. A
flood of requests to a handler that waits can therefore exhaust the process's
mappings or memory and kill the server. ([K80](#k80))

A fiber handler cannot wait cooperatively for a nested RPC. The client
`Future`'s `wait`, `get_error_code`, `get_reply` and `wait_with_options` block
the OS thread on a condition variable, inside a fiber or not, so nothing else on
that poll thread runs until the wait returns. With TCP, if the nested call's
`Client` uses the handler's own `PollThread`, both the request's send and the
reply's delivery need that blocked thread, so the wait can only end at its
timeout, one second by default, with error 110. A client on another `PollThread`
can complete the call, but the handler's poll thread stays blocked for the whole
round trip. Arrange asynchronous completion instead: chapter 8 describes
`request_async`, and chapter 9, under "Replying", how a handler defers its reply.

### Implementation: the C engine and the assembly

Canonical Rust owns scheduling, closures, event state, and task lifetimes. The
small native engine in `reactor/srpc_fiber.{h,c}` owns the stack mapping and saved
registers. Rust supplies an entry callback that the engine invokes on the fiber
stack. `fiber_context_x86_64.S` and `fiber_context_aarch64.S` perform the register
switch for the supported Linux targets.

The register layout is shared by three definitions that must agree byte for
byte: the C header, the two `.S` files, and the `#[repr(C)]` mirrors of
`srpc_fiber_ctx` and `srpc_fiber` in `reactor/reactor.rs`. The Rust lane
allocates `srpc_fiber` inside its own task storage and the C engine writes into
it; generated C++ uses the header's types directly. The x86_64 context has eight
machine words: `rsp`, `rip`, `rbx`, `rbp`, and `r12` through `r15`, at offsets 0
through 56. The aarch64 context has thirteen: `sp`, `pc`, `x19` through `x28`,
and `fp`, at offsets 0 through 96. A layout change means editing all three,
updating the layout test in `tests/reactor_rust.rs`, which checks the Rust
mirror against fixed word counts rather than against the header, and reviewing
the pinned entries again: `scripts/native-kernels.json` pins the header and the
`.S` files, and `scripts/native-abi-bindings.json` pins the Rust mirrors.

Neither switch saves floating-point state. On aarch64, `fiber_swap_context` does
not save or restore `d8`–`d15`, which AAPCS64 makes callee-saved and which
compiled code uses to keep floating-point values across calls. A fiber, or the
code that resumed it, that keeps a floating-point value in one of those
registers across a switch (a yield, sleep or event wait, or a `create_run`,
`continue_fiber` or `run_loop` call) can find another context's value there
afterwards, with no error. On both architectures the floating-point control
state (MXCSR and the x87 control word on x86_64, FPCR on aarch64) belongs to the
thread rather than to each fiber, so a rounding-mode change made in one context
is seen by the others. ([K79](#k79))

On x86_64 the switch saves a local resume label and returns through the saved
stack. On aarch64 it saves the caller's link register as the resume PC. Stack
allocation uses `mmap` and places an inaccessible guard page at the low end.
The initial stack is aligned to 16 bytes, with the x86_64 entry adjustment needed
for its calling convention. Allocation and guard-page setup failures abort.
On the managed path the Rust entry callback never returns: it loops, running a
body, recording completion itself (`FiberStatus::FINISHED`) and yielding back,
so a pooled fiber's stack can run the next body. The trampoline's own
completion path, which marks the C state finished when the callback returns, is
not reached. The engine cannot unwind a suspended Rust stack.

Native task storage must stay at a stable address while a context refers to it.
Use the managed `Fiber::create_run` path; the low-level engine structs and entry
functions are implementation details. The native kernel also provides thread-ID
and fiber-reuse configuration queries; the reuse query reports whether the
library was compiled with fiber reuse (see "Lifecycle"). Ordinary Rust
collections and ownership remain in the Rust library.

### Standard futures and stackless tasks

The reactor can drive a normal Rust `Future`, including an `async` block that
captures `Rc` state. It does not require the task or its output to be `Send`.
`reactor_spawn_stackless_task_with_result` accepts a
`Pin<Box<dyn Future<Output = T>>>` and an `FnMut(T) + 'static` completion callback.
`Box::pin` creates the pinned task; `T` only needs to be `'static`. A future
with no output can go to `reactor_spawn_stackless_task_impl(&reactor, task)`
instead, which takes a `TaskVoid` (`Pin<Box<dyn Future<Output = ()>>>`) and no
callback.

This complete example deliberately returns `Pending` once and wakes itself.
It is adapted from `tests/stackless_wake_pump_rust.rs`.

```rust
use srpc::reactor::{reactor_spawn_stackless_task_with_result, Reactor};
use std::cell::Cell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};

struct PendingOnce(bool);

impl Future for PendingOnce {
    type Output = i64;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<i64> {
        if self.0 {
            Poll::Ready(7)
        } else {
            self.0 = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    }
}

fn main() {
    let reactor = Reactor::get_reactor();
    let result = Rc::new(Cell::new(None));
    let completed = result.clone();
    reactor_spawn_stackless_task_with_result(
        &reactor,
        Box::pin(async { PendingOnce(false).await * 2 }),
        move |value| completed.set(Some(value)),
    );
    assert_eq!(result.get(), None);
    reactor.run_loop(false, true);
    assert_eq!(result.get(), Some(14));
}
```

Spawn polls once inline. If that poll completes, the completion callback runs
inside the spawn call and no parked task remains. Otherwise the task is kept and
polled again when its waker fires. On a thread with no `PollThread`, as in this
example, the reactor retains it, and a wake during the initial poll is retained
too, as this example requires. On a `PollThread`, while its driver runs, a task
spawned on the thread's `get_reactor()` reactor becomes a task on that thread's
Lion runtime instead; one spawned on another reactor, such as `get_disk_reactor()`'s, stays
in that reactor's own executor, and only that reactor's `run_loop` polls it
again (chapter 4). The callback runs after releasing the reactor's mutable
borrow of the completed task, so it can submit more work.

Spawn and future polling belong to the owner thread. A cloned standard `Waker`
can cross threads. For a task its reactor retains, the wake records a request
in synchronized storage, and the owner drains that queue during `run_loop`. For
a task on a `PollThread`'s Lion runtime, the wake goes to that runtime, whose
cross-thread queue and the epoll backend's eventfd bring it back to that
thread. Neither moves the future or the reactor to the waking thread. Copy
`cx.waker()` with `clone()` when registering a notification; never retain a
reference to the temporary `Context`.

sRPC does not supply a ready-made standard `Future` adapter for its events.
A future's `poll` must return promptly instead of using a stackful event wait.
Likewise, an `async` body runs synchronously until its first pending `.await`.
Blocking there blocks the worker just as it would in a fast handler.

When the reactor is dropped, at its thread's exit, it cancels the tasks parked
in its own executor and closes wake admission; a `PollThread`'s shutdown drops
the tasks left on its Lion runtime in the same way. A cancelled task's
completion callback is never called, because teardown has no value to pass:
the task, the callback and everything they captured are dropped on the owner
thread instead. Anything that waits for the callback therefore needs the task
or the callback to capture something whose `Drop` reports failure, such as the
`Sender` of a channel whose `Receiver` the waiter holds, or it waits forever.
A task still pending after its first poll when teardown has begun is refused
and dropped the same way. Cancellations are counted in
`stackless_cancel_report::<()>()` and logged at ERROR.

A fiber left suspended in an event wait or a fiber sleep keeps the reactor from
being dropped at all (see "Abandoning a paused fiber"). The tasks parked in that
reactor's own executor are then never cancelled, and their captures are never
dropped, so a `Drop`-based failure signal does not fire either.

Retained wakers remain safe to use after completion or owner teardown, but they
cannot make a cancelled task run. See [the async runtime notes](async-runtime.md)
for the wake and cancellation protocol.

### Observability

The reactor exposes fiber counters as public `Cell<i64>` fields. Read them on
the owner thread; they are not synchronized cross-thread metrics.

| Field | Meaning |
|-------|---------|
| `n_created_fibers_` | Fibers allocated with a new stack; taking a fiber from the pool does not count |
| `n_busy_fibers_` | Bodies started and not yet finished, the same count as the `fibers_` registry |
| `n_idle_fibers_` | Finished fibers waiting in the reuse pool |
| `n_active_fibers_` | Not a usable count: every yield and every finished body decrements it, but only `continue_fiber` increments it, so it falls by one for each `create_run` and goes negative |

A rising `n_busy_fibers_` means suspended work is accumulating; a large
`n_idle_fibers_` with a low `n_busy_fibers_` is the pool left over from an
earlier burst. Ignore `n_active_fibers_`; nothing updates `n_active_fibers_2_`,
which stays zero. ([K93](#k93))

Every 1024th newly allocated fiber logs a DEBUG line with the created, busy and
idle counts and the reactor's server id. Fibers taken from the pool do not
count, so with reuse the line tracks peak concurrency, not the number of fibers
run. DEBUG is enabled at the default log level.

Two related diagnostics are described elsewhere: `MAKO_ASYNC_PROFILE` makes the
reactor's own stackless executor log its counters (chapter 15), and
`event_wake_report::<()>()` summarizes the thread's event wake state
(chapter 5).

## 4. The reactor pattern

sRPC separates scheduling from I/O ownership. `Reactor` schedules local fibers
and events, and runs standard futures on a thread without a running
`PollThread`. Each
`PollThread` runs one worker OS thread with its own Lion runtime, which owns the
thread's descriptor readiness registrations and the timer the worker sleeps on.
sRPC's tasks run on that runtime: the driver, which holds the command queue,
the jobs and the `add_proxy` table; one task per `add_proxy` registration; the
TCP transport tasks; and the standard futures spawned on the thread's
`get_reactor()` reactor that did not finish on their first poll. The
`PollThread` value is a shareable handle that sends commands to that thread.
`Reactor` and `PollThread` both live in `srpc::reactor`.

### The reactor

`Reactor::get_reactor()` lazily creates the calling thread's reactor and returns
an `Rc<Reactor>`. Repeated calls on that thread return the same owner. The reactor
records `std::thread::ThreadId` and checks it when running the loop or spawning
stackless tasks. Its `Rc`, `Cell`, and `RefCell` state must remain on that thread.

`Reactor::get_disk_reactor()` returns a second, separate reactor on the same
thread. A `PollThread` worker drives only `get_reactor()`'s reactor, and
obtaining the disk reactor does not start a background disk executor. Only the
`get_reactor()` reactor owns the thread's ready queue, deadline map and ping
ingress, and every event registers with it. The disk reactor, like a reactor
built directly with `Reactor::new()`, has its own fiber registry and stackless
executor but never serves event wakes, timers or pings, and nothing runs it
except its own `run_loop`, which you call directly or through its
`create_run_fiber`. A stackless task spawned on it, even on a poll
thread, is polled after its first poll only from that `run_loop`. Such a reactor cannot
host a fiber that waits. A fiber started with its `create_run_fiber` that waits
on an event that is not yet ready, or sleeps, is never resumed except by an
explicit `continue_fiber`, which belongs on that reactor, whose registry holds
the fiber. When no fiber of the thread's `get_reactor()` reactor is running or
suspended, `create_run_fiber` on such a reactor instead fails an internal
assertion before the body runs. For a new fiber the assertion fails in the
caller and panics there; for a fiber the reactor reuses from its pool it fails
inside that fiber, and the panic aborts the process ([K81](#k81)).

The reactor keeps a registry of fibers and a fiber reuse pool. The Cargo and
CMake builds both enable reuse, and the pool is never trimmed, so its stacks
stay mapped until the reactor is destroyed (Chapter 3, "Lifecycle") ([K86](#k86)).

The reactor also keeps two scanned queues, a waiting queue and a composite
queue. They hold only events waited on from a thread other than their owner,
which only C++ can do. Events waited on their owner thread wake on change
instead: they use a per-thread ready queue, timed waits a per-thread deadline
map, and composites per-thread links from their children (see "Which events the
loop tests" in Chapter 5). On a thread
without a running `PollThread`, the reactor also retains parked future pollers
and a queue of task indices ready to be polled again. On a poll thread, a
future spawned on `get_reactor()`'s reactor that is still pending after its
first poll becomes a Lion task instead. The reactor does not own socket
descriptors or perform `epoll_wait`.

### Running the loop

On a thread without a running `PollThread`, drive the thread's `get_reactor()`
reactor yourself: call `run_loop(false, true)` to process available work and
check deadlines. The arguments are `infinite` and `do_check_timeout`.

A pass polls the ready standard futures of the reactor's own executor, re-tests
the predicate events pinged since
the last pass, re-tests the events in the two scanned queues, optionally serves
the deadlines that have passed, in deadline order, and finally takes the events
that queued themselves when they became ready. It then resumes the fibers of
the events it collected, in that order, so on one pass a timer that expired
resumes before an event that was set earlier and queued. The event's weak fiber
reference must still upgrade to a fiber in this reactor's registry. Normal
readiness becomes `DONE` before the continuation; a timeout stays `TIMEOUT` so
the resumed code can inspect it. The loop repeats while it finds more ready
work, with no budget, except on the reactor a poll thread's driver drains (that
thread's `get_reactor()` reactor). There `run_loop` makes one pass, whatever its
`infinite` argument, and a pass that found work asks for another driver turn.
The driver runs one pass per turn and, after a pass that found work, yields to
Lion and wakes itself, so fibers that keep making each other ready do not hold off the
thread's TCP reader, writer and accept tasks, which run between turns. Only a
driver that a `shutdown()` has stopped repeats passes inside its last poll,
without yielding, until a pass finds no work, so such fibers then keep the
worker, and a `shutdown()` that waits for it, from finishing ([K98](#k98)).

`run_loop(false, true)` does not wait for a future deadline and does not poll
sockets. This complete example supplies an outer loop for a fiber timer.

```rust
use srpc::fiber::this_fiber;
use srpc::reactor::{Fiber, Reactor};
use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

fn main() {
    let reactor = Reactor::get_reactor();
    let done = Rc::new(Cell::new(false));
    let completed = done.clone();
    Fiber::create_run(move || {
        this_fiber::sleep_ms(5);
        completed.set(true);
    });
    let started = Instant::now();
    while !done.get() && started.elapsed() < Duration::from_secs(2) {
        reactor.run_loop(false, true);
        std::thread::yield_now();
    }
    assert!(done.get(), "timer did not complete");
}
```

Setting `do_check_timeout` to false skips the deadline map: neither a
`wait_timeout` deadline nor a `TimeoutEvent` progresses without a pass that
checks deadlines.

`run_loop(true, true)` is not a run-until-stopped loop. On the reactor a poll
thread's driver drains it makes one pass and returns, as described above. On
any other reactor it keeps making passes,
busy-spinning while idle, and returns after a pass that finds no work if
`looping_` is false at that point. Every `run_loop` call sets `looping_` to its
own `infinite` argument, including the `run_loop(false, true)` that ends every
`Fiber::create_run` and every `create_run_fiber` on the same reactor when a
driver does not drain it (see the next section). An
owner-thread callback can stop the loop by clearing `reactor.looping_`, but the
loop also returns at its next idle pass once code it runs has started a fiber
on that reactor, although no code cleared `looping_` explicitly ([K85](#k85)). Use the poll
worker, or your own loop around `run_loop(false, true)` as above, for a
long-lived runtime.

Event factories register their `Arc` with the thread's `get_reactor()` reactor,
which keeps every event in a list whether anything still needs it or not. The
library prunes that list only when an event factory runs, and only once the
list has reached a per-thread high-water mark, initially 64 events. A prune
drops the events that nothing else references, keeps the rest and any event
marked non-prunable, and sets the next mark to twice the retained count plus
64. Dropping your last
handle therefore does not destroy an event: it, and whatever it holds, such as
a `BoxEvent` value or an `IntEvent` predicate's captures, stays allocated until
a later event creation on that thread triggers a prune, or until the reactor is
destroyed ([K87](#k87)). The ready queue also holds a ready event until the
next pass of the thread's `get_reactor()` reactor takes it; deadline entries
hold only weak references.

### `create_run_fiber` runs the body immediately

The lower-level equivalent of `Fiber::create_run` is
`reactor.create_run_fiber(Some(Box::new(body)))`. It takes the explicit optional
boxed callback type and has the same immediate-entry behavior. Prefer
`Fiber::create_run` for ordinary use. It constructs the callback and selects the
current reactor for you: `Fiber::create_run` always uses `Reactor::get_reactor()`,
while `create_run_fiber` uses the reactor it is called on.

Neither call returns as soon as the body suspends, except on the reactor a poll
thread's driver drains (see the end of this section). Once the body first suspends
or finishes, the call runs `run_loop(false, true)` on the fiber's reactor, and only
then restores the previously running fiber and returns. On the `get_reactor()`
reactor of a thread without a running `PollThread`, pinged events, expired
deadlines, queued ready events and ready futures are served inside the call, so
other fibers can resume and run before it returns. Do not hold a `RefCell`
borrow across the call that one of those fibers might take. This drain also
resets `looping_`, as described above. On the reactor a poll thread's driver
drains, the call does not drain: it restores the previously running fiber and
returns as soon as the body has suspended or finished, and the driver serves
whatever the body made ready in a later pass, which the call requests when it
does not run inside the driver's own poll.

### PollThread and its worker thread

`PollThread::create()` starts a native Rust worker thread and returns
`Arc<PollThread>`. Cloning that handle shares the command sender and shutdown
state. It does not expose the worker's reactor for use on another thread.
Dropping the last handle calls `shutdown()`, which stops the worker and joins
it. It skips the join when it runs on the worker itself, and does nothing when
an earlier `shutdown()` call already ran (Chapter 6).

A panic that unwinds out of a job, a request handler, a fiber, a stackless task
or a transport task on the worker thread aborts the whole process, and so does
a failed internal assertion there. `create()` has no error result: the worker
builds its epoll instance, eventfd and Lion runtime on its own thread without
reporting back, and if one of them cannot be created, for example when the
process is out of descriptors, an assertion fails on the worker and the process
aborts ([K97](#k97)).

The worker thread runs a Lion runtime over sRPC's epoll backend. One task on
it, the driver, works in turns. Each turn drains the command channel, applies
the removals those commands requested, runs ready jobs and calls the thread's
own `Reactor::run_loop(false, true)`, which makes one pass there; when that
pass found work, the driver yields to Lion and wakes itself for the next turn.
Chapter 6, "The driver and the pollable adapter", lists the steps. Each TCP connection on the thread is a reader task
and a writer task over one Lion `TcpStream`, and each TCP listener an accept
task over a Lion `TcpListener`; any other pollable registered with `add_proxy`
has a task that waits for its descriptor and calls its readiness callbacks. The
worker does not poll: commands sent through the handle's methods, pings, event
wakes and timer deadlines each wake the driver, a frame queued on an empty
outbound buffer wakes its connection's writer (Chapter 6, "Handing output to
the poll thread", describes when a sender writes the frame itself instead),
readiness on a registered descriptor wakes the task waiting on it, and an idle
worker sleeps until one of these, or another wake of one of its tasks, arrives.
Lion still wakes an idle worker at least every 100 ms; those
wakeups do not run the driver or any other sRPC task. Timers are
millisecond-granular: the driver sleeps until the next deadline rounded up to
a whole millisecond. A job whose `Ready()` is false is re-checked every
millisecond while it waits, because `Job` has no wake. Callbacks and
operating-system scheduling can still delay a wake.

The handle's thread identifier is a native kernel thread ID used to avoid
joining the worker from itself. The reactor's Rust `ThreadId` checks are a
separate owner check. To ask whether code runs on a particular worker, call
`is_current_thread()` on its handle. It is true on that worker while its Lion
runtime runs (in the driver, a job, a fiber the driver resumes, or one of the
runtime's tasks) and false once the runtime's loop has returned at shutdown, so
code on the worker can create state that must live on its Lion runtime in place
instead of posting a job.
`pollworker_is_on_poll_thread()` reports only whether the caller is on some
running poll thread.

### Jobs

`PollThread::add(Arc<dyn Job>)` sends work to the worker. Each time the driver
runs, it tests the pending jobs in submission order. It removes each job whose
`Ready()` returns true from its pending set and starts `Work()` in a fiber of
its own, which runs to its first suspension before the next job is tested. Submitting an
`Arc` that is still pending does nothing, so a job runs at most once per
submission. A job whose `Ready()` is false stays pending and is tested again
on the driver's next turn, which comes within about a millisecond. `Done()`
exists on the trait but the scheduler does not consult it. Jobs that are still
not ready when the worker stops are dropped without running.

A `OneTimeJob` runs once per object: resubmitting the same `Arc` after it has
run never runs it and keeps the worker waking about every millisecond, so
create a new one for each run ([K95](#k95)). Chapter 6, "The job system",
explains this and gives a complete `OneTimeJob` example and the requirements
for custom jobs.

### Per-thread design

Create the reactor inside a spawned thread when it needs an independent scheduler.
Communicate results with channels or synchronized state; return values instead of
returning `Rc<Reactor>`.

```rust
use srpc::reactor::{Fiber, Reactor};
use std::cell::Cell;
use std::rc::Rc;

fn main() {
    let worker = std::thread::spawn(|| {
        let reactor = Reactor::get_reactor();
        let result = Rc::new(Cell::new(0));
        let output = result.clone();
        Fiber::create_run(move || output.set(42));
        reactor.run_loop(false, true);
        result.get()
    });
    assert_eq!(worker.join().unwrap(), 42);
}
```

Here the body finishes inside `create_run`, which has already drained the
reactor once, so the explicit `run_loop` finds no work. It marks where a thread
with waiting fibers keeps driving its reactor.

`Rc<Reactor>`, `Rc<Fiber>`, and the concrete event types are not cross-thread
handles. `Arc<PollThread>`, `Waker` and `Arc<EventPing>` are. Because an event
stays on its owner thread, a publisher on another thread pings an `EventPing`
the owner armed, or posts a job to the owner's `PollThread` (see "Which events
the loop tests" in Chapter 5). The maintained tests `reactor_multithread_rust.rs` and
`stackless_wake_pollthread_rust.rs` exercise independent local schedulers and
foreign-thread wakes respectively.

## 5. Event system

An event records a readiness condition and, while waiting, a weak reference to
one fiber to resume. Construct events through the named functions in
`srpc::reactor`; these register the event with the correct thread-local reactor.
`EventPollable` is the shared trait for readiness and status inspection.

### The event vocabulary

| Factory | Result | Ready when |
|---------|--------|------------|
| `create_sp_int_event(target)` | `Arc<IntEvent>` | Value reaches the target, or its custom predicate succeeds |
| `create_sp_timeout_event(wait_us)` | `Arc<TimeoutEvent>` | The deadline set at creation has passed |
| `create_sp_never_event()` | `Arc<NeverEvent>` | Never by its own condition; use a timed wait |
| `create_sp_box_event::<T>()` | `Arc<BoxEvent<T>>` | A value has been set |
| `create_sp_waitany(a, b)` | `Arc<WaitAny>` | Either of exactly two child conditions is ready |
| `create_sp_waitall()` | `Arc<WaitAll>` | Every added child is ready or done |
| `create_sp_waitall_from(&events)` | `Arc<WaitAll>` | Every child in the supplied vector is ready or done |
| `create_sp_quorum_event(total, quorum)` | `Arc<QuorumEvent>` | Voting policy permits completion |

These are standard `std::sync::Arc` handles, but their contents include local
`Cell`, `RefCell`, and weak fiber state. An `Arc` does not make an event `Send` or
`Sync`. Create, set, and wait on the event on its owning thread. Use a poll-thread
job or a standard waker to deliver work from another thread.

Most events provide `wait()` and `wait_timeout(timeout_us)`. A timeout value of
zero means an indefinite wait. Bring `EventPollable` into scope to call trait
methods such as `status()` or `is_ready()`.

### EventStatus

| Value | Status | Meaning |
|-------|--------|---------|
| 0 | `INIT` | No pending waiter or completion yet |
| 1 | `WAIT` | A fiber is suspended on this event |
| 2 | `READY` | Readiness has been observed; the waiter can resume |
| 3 | `DONE` | Readiness was consumed, or was already true when tested |
| 4 | `TIMEOUT` | The deadline expired; retained for the resumed waiter to inspect |
| 5 | `DEBUG` | Internal diagnostic state |

A wait whose condition is already true returns immediately and marks the event
`DONE`. It need not be called from a fiber in that case. Otherwise the wait must
run inside a fiber: it records that fiber, enters `WAIT`, and suspends.
Setting an event can change `WAIT` to `READY`, but it does not run the waiting
fiber inline. `run_loop` performs the continuation and changes `READY` to `DONE`.

The numeric state is useful for diagnostics, but ordinary code should use the
enum variants and event methods. A timed-out event keeps `TIMEOUT` even if its
condition later becomes true. Check the condition as well when that distinction
matters to the operation.

### IntEvent

An `IntEvent` starts at zero and is ready when `value >= target`. `set(value)`
returns the previous value, updates the value, and tests readiness.

```rust
use srpc::reactor::{create_sp_int_event, EventPollable, EventStatus, Fiber, Reactor};
use std::cell::Cell;
use std::rc::Rc;

fn main() {
    let reactor = Reactor::get_reactor();
    let event = create_sp_int_event(2);
    let finished = Rc::new(Cell::new(false));
    let waiting = event.clone();
    let output = finished.clone();
    Fiber::create_run(move || {
        waiting.wait();
        assert_eq!(waiting.get(), 2);
        output.set(true);
    });
    assert_eq!(event.set(1), 0);
    assert!(!finished.get());
    assert_eq!(event.set(2), 1);
    assert_eq!(event.status(), EventStatus::READY);
    reactor.run_loop(false, true);
    assert!(finished.get());
    assert_eq!(event.status(), EventStatus::DONE);
}
```

A custom readiness predicate is stored in `event.state_.test_` as
`Option<Box<dyn Fn(i32) -> bool>>`. On a fresh event, assign
`Some(Box::new(predicate))` through `borrow_mut()`, then release that borrow
before waiting or setting. This overrides the usual target comparison.
The loop never evaluates the predicate on its own: `set`, `test` or a ping does
(see "Which events the loop tests").
Use it sparingly; named event types make ordinary conditions easier to follow.

### TimeoutEvent

`create_sp_timeout_event(wait_us)` fixes an absolute deadline when the event is
created, using monotonic microseconds from `Time::now(true)`. That deadline is
the public field `wakeup_time_`, and the event is ready once `Time::now(true)`
exceeds it. Its `wait()` waits for that condition. Time spent between creation
and waiting counts toward the delay. `TimeoutEvent` does not have a separate
`wait_timeout` method. The trait method `EventPollable::wakeup_time()` reports
something else, `state_.wakeup_time_`: the deadline of the most recent wait
that suspended on the event, or 0 when that wait was untimed or no wait has
suspended on it. A wait that returns at once leaves the value unchanged.

For a nonzero `wait_us`, `wait()` is itself a timed wait of `wait_us`, counted
from the call. When `wait()` starts later than the creation, the event becomes
ready no later than that deadline and the waiter resumes with status `DONE`.
When it starts in the same microsecond, as it can inside
`this_fiber::sleep_us`, its own deadline falls one microsecond before the event
becomes ready, and a deadline check that runs in that microsecond can resume
the waiter with `TIMEOUT` instead. Do not branch on the status after a
`TimeoutEvent` wait. ([K89](#k89))

For a relative delay in the running fiber, prefer `this_fiber::sleep_us` or its
millisecond helper. A zero-duration fiber sleep is a no-op; a zero-duration
`TimeoutEvent` still follows event readiness and scheduling rules.

### NeverEvent

`create_sp_never_event()` produces a condition that never becomes ready by
itself. `wait_timeout(us)` is useful for a timeout-only wait. Passing zero waits
indefinitely. Inspect `status() == EventStatus::TIMEOUT` after resumption.
Do not use an indefinite never-event wait as cancellation; the paused stack
still needs to finish before reactor teardown.

### BoxEvent<T>: a typed one-shot slot

`BoxEvent<T>` stores one payload with `T: Clone + Default + 'static`. `set(&value)`
clones a value into the slot and tests readiness. `get()` returns a clone.
`clear()` empties the slot and replaces the payload with `T::default()`, but it
does not reset the event's status. Once a value is set, an event that has not
timed out becomes `DONE`, at once when nothing waits and otherwise when the
loop resumes the waiter. `clear()` leaves it `DONE`, so the next `wait()`
returns at once and `get()` yields `T::default()`.
A fresh slot avoids this. To reuse one, call `test()` after `clear()`; it moves
a `DONE` event whose slot is empty back to `INIT`.

```rust
use srpc::reactor::{create_sp_box_event, Fiber, Reactor};
use std::cell::RefCell;
use std::rc::Rc;

fn main() {
    let reactor = Reactor::get_reactor();
    let event = create_sp_box_event::<String>();
    let result = Rc::new(RefCell::new(None));
    let waiting = event.clone();
    let output = result.clone();
    Fiber::create_run(move || {
        waiting.wait();
        *output.borrow_mut() = Some(waiting.get());
    });
    event.set(&"ready".to_owned());
    reactor.run_loop(false, true);
    assert_eq!(result.borrow().as_deref(), Some("ready"));
}
```

`srpc::future::{FiberPromise, FiberFuture}` uses a shared `BoxEvent` internally.
`make_promise::<T>()` returns a promise/future pair; `make_ready_future(value)`
returns an already satisfied future. These are fiber-based waits, distinct from
`std::future::Future` and from the RPC client's response `Future`.

```rust
use srpc::future::make_promise;
use srpc::reactor::{Fiber, Reactor};
use std::cell::Cell;
use std::rc::Rc;

fn main() {
    let reactor = Reactor::get_reactor();
    let (mut promise, mut future) = make_promise::<i64>();
    let result = Rc::new(Cell::new(None));
    let output = result.clone();
    Fiber::create_run(move || output.set(Some(future.get())));
    promise.set_value(&42);
    reactor.run_loop(false, true);
    assert_eq!(result.get(), Some(42));
}
```

Retrieve a promise's future once and set its value once. Repeating either
operation asserts. `FiberFuture::get(&mut self)` waits if needed and clones the
stored value. `wait_for(&mut self, timeout_us)` returns whether a value is ready;
zero waits indefinitely. A default future is invalid, while a default promise
has an event ready to receive a value. `valid()` checks for state without waiting.

Dropping a `FiberPromise` without calling `set_value` does not wake its future.
A fiber waiting in `get()`, or in `wait_for(0)`, stays parked for good, with its
stack and captures, and nothing reports the lost value. Set a value on every
path, error paths included, or wait with `wait_for` and a nonzero timeout. ([K82](#k82))

### WaitAny: either of exactly two

`create_sp_waitany` accepts two `Arc<dyn EventPollable>` handles. Concrete event
`Arc`s coerce to those trait objects at the call. A `WaitAny` is ready when either
child's current `is_ready()` condition is true. Unlike `WaitAll`, it does not
separately count a child's `DONE` status as readiness.

### WaitAll: all of them

`create_sp_waitall()` starts with no children, so it is immediately ready.
Call `add_event` before waiting to add requirements. Alternatively, pass a
`Vec<Arc<dyn EventPollable>>` to `create_sp_waitall_from(&events)`.
Each child must report `is_ready()` or have status `DONE`.

Finish adding children before any of them can become ready. A child that
becomes ready, through `set`, `test` or its own deadline, tests the composites
it belongs to, and a `WaitAll` that nothing waits on yet and whose children so
far are all ready becomes `DONE`. A later `add_event` does not undo that, so
the next `wait()` returns at once although the new child is not ready. ([K84](#k84))
`create_sp_waitall_from` adds every child in one step and avoids the problem.

This complete example waits for two independent conditions. Neither child has
a separate waiter; the composite owns the suspended fiber's wait.

```rust
use srpc::reactor::{create_sp_int_event, create_sp_waitall, Fiber, Reactor};
use std::cell::Cell;
use std::rc::Rc;

fn main() {
    let reactor = Reactor::get_reactor();
    let first = create_sp_int_event(1);
    let second = create_sp_int_event(1);
    let all = create_sp_waitall();
    all.add_event(first.clone());
    all.add_event(second.clone());
    let done = Rc::new(Cell::new(false));
    let output = done.clone();
    Fiber::create_run(move || {
        all.wait();
        output.set(true);
    });
    first.set(1);
    reactor.run_loop(false, true);
    assert!(!done.get());
    second.set(1);
    reactor.run_loop(false, true);
    assert!(done.get());
}
```

### QuorumEvent: voting among replicas

`create_sp_quorum_event(total, quorum)` tracks yes and no votes. Its default
policy succeeds when yes votes reach `quorum`; it rejects when no votes make
that threshold impossible. Check `yes()` and `no()` after the wait to distinguish
the result. Validate application counts so `0 <= quorum <= total` and count
each response only once; the event does not deduplicate replicas. Build quorum
events with this factory, which `QuorumEventWrapper::new` also calls. The public
`quorum_event_make(total, quorum)` skips the reactor setup that factories
perform, and the first `vote_yes`, `vote_no` or `test()` on the event it
returns panics.

```rust
use srpc::reactor::{create_sp_quorum_event, Fiber, Reactor};
use std::cell::Cell;
use std::rc::Rc;

fn main() {
    let reactor = Reactor::get_reactor();
    let quorum = create_sp_quorum_event(3, 2);
    let accepted = Rc::new(Cell::new(false));
    let waiting = quorum.clone();
    let output = accepted.clone();
    Fiber::create_run(move || {
        waiting.wait();
        output.set(waiting.yes());
    });
    quorum.vote_yes();
    quorum.vote_no();
    reactor.run_loop(false, true);
    assert!(!accepted.get());
    quorum.vote_yes();
    reactor.run_loop(false, true);
    assert!(accepted.get());
}
```

The policy is a `Cell<QuorumPolicy>` in `policy_`.

| Policy | Readiness |
|--------|-----------|
| `DEFAULT` | Yes quorum, impossible quorum, or `timeouted_` |
| `ALL_NO` | Yes quorum or every replica voted no; ignores the `timeouted_` flag |
| `COMMITTED_SHORT` | Default readiness, also short-circuiting on `committed_seen_` |
| `ALWAYS_READY` | Immediately ready |

An ordinary `wait_timeout` deadline is separate from `timeouted_` and can still
end an `ALL_NO` wait. sRPC never writes `policy_`, `timeouted_` or
`committed_seen_` after creation, where they start as `DEFAULT`, `false` and
`false`. Application code sets them, for example with
`quorum.policy_.set(QuorumPolicy::ALL_NO)`, and must call `test()` after
changing one while a fiber waits (see "Which events the loop tests"). Fields
such as `highest_term_`, `leader_id_`, `par_id_`, and `id_` are caller-managed
metadata as well. Voting does not assign their values.
`is_slow()` returns and clears the `slow_` flag of the calling thread's reactor
(`Reactor::get_reactor()`). Nothing in sRPC sets that flag, so `is_slow()`
returns false unless application code stores `true` in `slow_`. ([K94](#k94))

`add_xid(site, xid)` and `remove_xid(site)` maintain a site-to-request map for
cleanup. `finalize(timeout_us, callback)` starts a fiber waiting for all replies,
using an internal integer event updated by both voting methods. If it times out,
it calls the supplied `Some(Box::new(...))` callback with a mutable vector of
`(u16, i64)` site/xid pairs. The callback must be present if timeout is possible;
its boolean return is ignored.

That vector is a snapshot taken before the wait, not a fresh list at timeout.
It can include requests that finished in the meantime, so cancellation must
tolerate already completed requests. A zero timeout waits indefinitely for all
replies. `QuorumEventWrapper` forwards the same operations to an owned quorum
event; it does not add a different voting policy.

### SharedIntEvent: the mutable counter API

`SharedIntEvent` contains `value_: i32` and a vector of integer-event waiters,
`events_`. It has no constructor; build it as
`SharedIntEvent { value_: 0, events_: Vec::new() }`. No sRPC module uses it.
`set(&mut self, &value)` returns the old value. `wait_until_gte(&mut self, target,
timeout_us)` returns true on timeout, and false when the value already satisfies
the target or the wait completes normally. Its timeout argument is `i32`; use
nonnegative values. `wait(&mut self, predicate)` takes an
`Option<Box<dyn Fn(i32) -> bool>>` and requires a present predicate. `set`
re-tests a predicate waiter only when the new value is at least 1, and `wait`
never removes its waiter from `events_`, so each predicate wait that suspends
leaves an entry behind. ([K91](#k91))

These methods hold `&mut self` across suspension. That limits their use as a
shared counter in safe Rust. Wrapping the value in `Rc<RefCell<SharedIntEvent>>`
and borrowing it mutably to wait would retain the borrow while another fiber
needs to signal it. Do not copy that pattern. For several local waiters, keep a
separate fresh `IntEvent` for each waiter and signal those through shared event
handles. Custom `IntEvent` predicates also avoid the mutable counter wrapper.

### Which events the loop tests

Every event waited on its owner thread wakes on change: `BoxEvent`, `IntEvent`
with or without a predicate, `QuorumEvent`, `TimeoutEvent`, `NeverEvent`,
`WaitAny` and `WaitAll`. Their `set`, `vote_yes`, `vote_no` and `test` calls
move a waiting event to `READY` and queue it on the owner thread; the next
`run_loop` pass resumes the waiter without testing the event again. The call
itself never resumes the waiter. On a thread with no `PollThread`,
`Fiber::create_run` and `create_run_fiber` end with a `run_loop(false, true)`
call of their own, after the new fiber first suspends or finishes, so creating
a fiber on the thread's `get_reactor()` reactor also resumes waiters already
queued there and serves due deadlines and pings. On a poll thread, while its
Lion runtime runs, they make no such call on that reactor, the one its driver
drains: the new fiber still runs to its first suspension or its end inside the
call, and the queued waiters, deadlines and
pings are left to the driver, which the call wakes unless it runs inside the
driver's own poll. Code that writes such an event's fields directly while a
fiber waits, such as
`n_voted_yes_` or `value_`, must call `test()` afterwards, because the loop does
not look at the event again. Install an `IntEvent` predicate before waiting on
it. Only the owner thread queues the event. A `set` from another thread, which
only C++ can do because events are not `Send` in Rust, marks it `READY` without
waking the waiter. From Rust, deliver the change to the owner thread with a
poll-thread job, or ping a predicate event as described below.

Timers use a per-thread deadline map instead of a scan. Every timed wait, and
every `TimeoutEvent` from its creation, has an entry at its deadline, and a pass
that checks deadlines serves the ones that have passed in deadline order. A
`TimeoutEvent` becomes ready at its own deadline even if nothing waits on it
yet. At a timed wait's deadline the waiter resumes as ready if its event is
ready, even if nothing tested it, and otherwise as `TIMEOUT`. So a timed wait
whose event was set from another thread, or written without `test()`, still
completes, but only at its deadline.

A `WaitAny` or `WaitAll` hears from its children. Each child keeps a list of the
composites it belongs to, and a `set` or `test` that finds the child ready tests
each of them, so a waiting composite becomes `READY` and is queued like any other
event; a child `TimeoutEvent` does this at its deadline. Child changes still do
not resume the composite's fiber directly: the next `run_loop` pass does. As with
a leaf, a child whose fields are written directly needs a `test()` before its
composites see the change.

An `IntEvent` predicate is evaluated only when the event is tested, so whatever
changes the state it reads must say so. On the owner thread, call `set` or
`test`. From another thread, use an `EventPing` ticket. Create it with
`event_ping_new::<()>()` and share it with the publishers. The owner arms it
with the event, `event_ping_arm(&ticket, &event)`, before waiting on it, and
disarms it with `event_ping_disarm::<()>(&ticket)` once the wait is over. A
publisher publishes the state, then calls `event_ping::<()>(&ticket)`.
`event_ping_new`, `event_ping` and `event_ping_disarm` need an explicit type
argument, because their type parameter has no effect and cannot be inferred;
the tests and `FiberChannel` write `::<()>`. The ping only queues the ticket;
the owner's next `run_loop` pass tests the armed event, and a ready one resumes
its waiter there. `event_ping` returns true only when this ping made
the owner's queue of pinged tickets non-empty, which is also when it wakes the
owner's `PollThread` driver, if the owner runs one. It is not a success flag,
and correct code does not depend on it. `FiberChannel`, described below, pings
from its frame and close callbacks this way.

In this complete example another thread publishes the flag that the predicate
reads, and the owner's next pass resumes the waiter.

```rust
use srpc::reactor::{
    create_sp_int_event, event_ping, event_ping_arm, event_ping_disarm, event_ping_new, Fiber,
    Reactor,
};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

fn main() {
    let reactor = Reactor::get_reactor();
    let flag = Arc::new(AtomicBool::new(false));
    let event = create_sp_int_event(1);
    let seen = flag.clone();
    *event.state_.test_.borrow_mut() = Some(Box::new(move |_value: i32| -> bool {
        seen.load(Ordering::Acquire)
    }));
    let ticket = event_ping_new::<()>();
    event_ping_arm(&ticket, &event);

    let done = Rc::new(Cell::new(false));
    let (waiting, output) = (event.clone(), done.clone());
    Fiber::create_run(move || {
        waiting.wait();
        output.set(true);
    });

    let (publish, remote) = (flag.clone(), ticket.clone());
    std::thread::spawn(move || {
        publish.store(true, Ordering::Release);
        event_ping::<()>(&remote);
    })
    .join()
    .unwrap();
    assert!(!done.get());
    reactor.run_loop(false, true);
    assert!(done.get());
    event_ping_disarm::<()>(&ticket);
}
```

The owner must call `run_loop` to serve pings and deadlines and resume ready
fibers. A poll thread's driver does this each time it is woken, one pass per
turn. A pass that finds work requests another turn, and until
`PollThread::shutdown` stops it, the driver returns to Lion between those
turns, even while fibers keep waking each other. A manually driven reactor
must call `Reactor::get_reactor().run_loop(false, true)`
explicitly; the second argument enables the deadline check that timed waits
need. Only that reactor serves the thread's ready queue, deadlines and pings.
The loop of `Reactor::get_disk_reactor()` serves none of them, and a loop
resumes only fibers in its own registry, so wait on events only from fibers
started on the `get_reactor()` reactor. An event waited on a thread other than
the one that created it, which only C++ can do, cannot use its owner's queue
and is still re-tested on every pass of the waiting thread.

`srpc::reactor::event_wake_report::<()>()` returns an `EventWakeReport` of this
thread's wake state: `ready_queued`, `live_deadlines`, `deadline_entries`,
`composite_children`, `parent_links` and `armed_pings`. The maintained tests
`reactor_wake_on_change_rust.rs`, `reactor_deadline_rust.rs`,
`reactor_composite_rust.rs` and `reactor_ping_rust.rs` exercise these
mechanisms.

### FiberChannel: receiving frames in a fiber

`srpc::fiber_channel::FiberChannel` lets a fiber wait for frames from a
callback-driven channel connection. `FiberChannel::new(connection)` leaves the
connection's callbacks unbound; call `bind_callbacks()` before the first
`recv_frame()`, or no frame or close ever reaches it. The bound callbacks may run
on any thread. The frame callback copies each payload into an `OwnedFrame`
(`bytes: Vec<u8>`) on an unbounded queue, the close callback sets a closed flag,
and each then pings the wrapper's ticket; `on_error` reports are ignored.
`recv_frame()` returns the next queued frame without suspending, and returns
`None` only once the queue is empty and the close callback has set the flag.
Otherwise it suspends the calling fiber on an `IntEvent` whose predicate checks
the queue and the flag, and the owner's next `run_loop` pass after a ping
resumes it. An in-memory connection closed from its own end notifies only its
peer, so that close does not end the receive. Only one
fiber may receive at a time, and nothing enforces it: a second receiver re-arms
the shared ticket with its own event, so pings no longer reach the first.
Dropping the wrapper detaches all three callbacks.

### Rules and gotchas

An event supports one pending fiber waiter. Use separate events for independent
waiters. Nothing enforces this. A second `wait()` before the first waiter has
been resumed either replaces the recorded waiter, when the event's condition is
false, or marks the event `DONE` and returns, when it is true. Either way the
first fiber is never resumed, even if its wait had a timeout. ([K83](#k83))

Resume a fiber parked in an event wait only through that event.
`reactor.continue_fiber(&fiber)` on such a fiber makes its `wait()` return while
the event still records it as the waiter. When the event later becomes ready,
or the wait was timed and its deadline passes, the loop resumes the fiber
again, at whatever point it is suspended by then, provided it is in the
reactor's registry at that time. Because the Cargo and CMake builds both enable fiber reuse, that point can lie in a later
body that the reactor started on the same fiber. If the fiber is running at
that moment, a verification check in the loop fails, and the panic aborts the
process because it cannot unwind out of a fiber.
Use `continue_fiber` only for fibers suspended with `this_fiber::r#yield()`. ([K83](#k83))

A second `wait()` on an event already marked `DONE` returns immediately,
even if application code expected a new notification.

`test()` can move a `DONE` event back to `INIT` when its condition becomes false,
but reuse requires careful control of all references and queues. Fresh events are
the simpler default. Do not reset public status fields to force reuse while a
wait or timeout remains registered. Event factories also set internal weak-self
and owner state, so constructing their public fields by hand is not a substitute
for a factory.

Pending waits require fiber context and the owner reactor. Timeout units are
microseconds unless an API explicitly says otherwise. `Arc` ownership keeps the
event alive; it does not authorize cross-thread mutation.

## 6. I/O layer: polling and connections

A poll thread owns each registration until it has unregistered the descriptor.
A `Box<dyn PollableBase>` proxy registered with `add_proxy` can share a
transport's synchronized state, but must retain the native descriptor for the
registration's whole lifetime; the TCP transport's tasks hold a descriptor lease
for the same reason. This separation lets application code close a connection
logically without racing an in-progress epoll operation against descriptor reuse.

| Source | Responsibility |
|--------|----------------|
| `reactor/epoll_wrapper.rs` | `srpc::epoll_wrapper`: `PollMode`, `PollReady`, and `SrpcEpollBackend`, the Lion runtime's epoll backend |
| `reactor/srpc_epoll.c` | One Linux epoll or eventfd syscall per function, for that backend |
| `rpc/pollable_proxy.rs` | `srpc::pollable_proxy::{PollableBase, PollableProxy}` and internal adapters |
| `reactor/reactor.rs` | Poll-thread commands, the Lion driver task, the pollable adapter, and job scheduling |
| `rpc/channel.rs` | `srpc::channel`: the transport traits `Client` and `Server` use |
| `rpc/tcp_channel.rs` | The TCP reader, writer, and accept tasks |
| `base/misc.rs` | `srpc::misc::{Job, OneTimeJob}` |

Most applications use `Client` and `Server` and let their TCP channels register
with a `PollThread`. This chapter explains the lower-level contracts for custom
pollables, for custom transports, and for debugging readiness or close ordering.

### Linux only

The production poller uses Linux epoll. There is no kqueue, IOCP, or portable
polling fallback. The native Rust build supports Linux x86_64 and little-endian
aarch64, which also have the required fiber context-switch assembly.

### Poll modes and readiness bits

`PollMode` and `PollReady` are modules containing `i32` constants.

| Constant | Value | Meaning |
|----------|-------|---------|
| `PollMode::READ` | `0x1` | Call `handle_read` on read readiness |
| `PollMode::WRITE` | `0x2` | Call `handle_write` on write readiness |
| `PollMode::NO_CHANGE` | `-1` | Returned by `handle_write` only after `send(2)` reported `EAGAIN`: the mode is kept and the write readiness is consumed |
| `PollReady::READABLE` | `0x1` | Readable notification |
| `PollReady::WRITABLE` | `0x2` | Writable notification |
| `PollReady::ERROR` | `0x4` | Error, hangup, or peer half-close notification |

Interest and readiness are separate sets of bits. A registration's mode selects
which handlers its task calls; it never reaches epoll, because every `add_proxy`
descriptor is registered for both directions. `poll_mode()` and `update_mode`
take `READ`, `WRITE`, or both; `NO_CHANGE` is meaningful only as
`handle_write`'s result. It has every bit set, so returned by `poll_mode()` or
passed to `update_mode` it is stored as is and turns on both handlers. ([K15](#k15))
`PollReady` names readiness bits for custom code and is not passed to
`PollableBase` handlers.

What `handle_write` returns decides when it runs next:

- After `send(2)` reported `EAGAIN` with output still queued, return
  `NO_CHANGE`. The adapter consumes the write readiness, and `handle_write`
  runs again on the next writable edge.
- Once output is fully flushed, return a mode without `WRITE`, normally `READ`.
  Returning `NO_CHANGE` here consumes readiness that no `EAGAIN` disproved, so
  the next `handle_write` waits for a writable edge that a quiet, still-writable
  socket may not raise for a long time.
- A mode that still includes `WRITE` leaves the write readiness set, so the task
  wakes itself and calls `handle_write` again on its next run, without testing
  the socket, until it returns `NO_CHANGE` or a mode without `WRITE`. Returned
  with nothing left to send, or after `EAGAIN`, it spins on the poll thread.

### The epoll backend

`SrpcEpollBackend` is the operating-system backend of the Lion runtime each
poll thread runs; it implements Lion's `OsBackend` contract over Linux epoll.
Applications do not call it directly. Its rules matter to anyone writing a
pollable, because they are the rules readiness arrives under.

Every registration is edge-triggered and always asks for `EPOLLRDHUP`, plus
`EPOLLIN` and `EPOLLOUT` for the directions its Lion interest names. That
interest is Lion's, not a `PollMode`: an `add_proxy` registration always asks for
both directions. The kernel stores
Lion's registration token in the event's user data, not the descriptor number,
and a wait reports at most 100 events. Readiness maps as in mio: `EPOLLIN` or
`EPOLLPRI` is readable, `EPOLLOUT` writable, and an error or hang-up wakes both
directions. A cross-thread wake is an eventfd registered under a reserved token
that a wait drains and never reports. `EINTR` ends a wait with no events.

Because registrations are edge-triggered, a nonblocking transport must consume
readiness: read or write until `WouldBlock` rather than assuming another edge
will arrive while work remains.

### The native epoll boundary

Canonical Rust chooses interest flags and the reserved token, maps kernel
events to Lion's readiness, and decides what `EINTR` and `EAGAIN` mean.
`reactor/srpc_epoll.c` makes one system call per function and returns its result
or `-errno`; a wait copies each event's token and flags into caller arrays, as
declared in `reactor/srpc_epoll.h`. No native C code owns a reactor queue or
decides which fiber runs next.

### PollableBase and the proxy

`PollableBase: Send` is the trait a poll thread dispatches `add_proxy` registrations through.
`PollableProxy` is its owned type alias, `Box<dyn PollableBase>`. It is a
readiness hook for a descriptor the application owns; it does not connect a
transport to `Client` or `Server` (see
[Transports: the channel traits](#transports-the-channel-traits)).

`add_proxy` registers the descriptor with the poll thread's Lion reactor through
Lion's `AsyncFd` (for both directions, as described above). It never changes
the descriptor's flags, so the descriptor must already be
non-blocking (`O_NONBLOCK`). On a blocking descriptor, a `handle_read` that
drains until `EAGAIN` blocks the poll thread.

| Method | Receiver | Purpose |
|--------|----------|---------|
| `fd()` | `&self` | Registered descriptor, already non-blocking |
| `poll_mode()` | `&self` | Initial mode: `READ`, `WRITE`, or both |
| `content_size()` | `&mut self` | Amount of buffered content; the poll thread never calls it |
| `handle_read()` | `&mut self` | Called on a read edge when the mode includes `READ`. Drain readable data until `EAGAIN`; the poll thread ignores the returned boolean. It may run when nothing is readable (a new registration starts readable on the Lion reactor), so it must tolerate `EAGAIN`. An error or hang-up also arrives here, as a failed `recv` or end of file |
| `handle_write()` | `&mut self` | Called on write readiness when the mode includes `WRITE`. Flush output and return the next mode, or `NO_CHANGE` once `send` reported `EAGAIN` (see above) |
| `handle_error()` | `&mut self` | Not called by the poll thread: an error or hang-up wakes both directions, so `handle_read` sees it when the mode includes `READ`; a write-only registration sees it only as a failed `send`, if its `handle_write` sends |
| `close()` | `&mut self` | Close after the poll thread unregisters |
| `check_pending_write_update()` | `&self` | Report and consume a pending write request. Read each time the registration's task runs, after `handle_read`. A true result replaces the mode with both `READ` and `WRITE`, so a write-only registration also gets read dispatch until `handle_write` returns another mode |
| `is_closed()` | `&self` | Report logical closure. Checked each time the registration's task runs (a proxy already closed when added is rejected); a closed registration is then unregistered, closed, and dropped. Nothing else sweeps it, so to retire a registration from another thread call `request_close` |

To watch your own descriptor on a poll thread, implement `PollableBase` and
transfer a boxed implementation to `add_proxy`. Its `Send` bound permits that
transfer. The proxy must retain its fd until unregistration, even if another
handle closes the descriptor's owner logically. Sharing an `Arc` to an object is
insufficient when a close operation can replace or drop the object's interior
socket owner.

The example below reads one end of a socket pair; the pollable owns the socket,
so the descriptor stays open until the poll thread has unregistered and dropped
it. Its maintained counterpart is the test
`a_custom_pollable_still_runs_through_the_adapter` in
`tests/pollthread_lion_rust.rs`.

```rust
use srpc::epoll_wrapper::PollMode;
use srpc::pollable_proxy::PollableBase;
use srpc::reactor::PollThread;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::mpsc;
use std::time::Duration;

struct ChunkReader {
    stream: UnixStream,
    received: mpsc::Sender<Vec<u8>>,
    closed: bool,
}

impl PollableBase for ChunkReader {
    fn fd(&self) -> i32 {
        self.stream.as_raw_fd()
    }
    fn poll_mode(&self) -> i32 {
        PollMode::READ
    }
    fn content_size(&mut self) -> usize {
        0
    }
    fn handle_read(&mut self) -> bool {
        let mut buffer = [0u8; 256];
        loop {
            match self.stream.read(&mut buffer) {
                Ok(0) => {
                    // End of file: the adapter retires a closed pollable.
                    self.closed = true;
                    return false;
                }
                Ok(n) => {
                    let _ = self.received.send(buffer[..n].to_vec());
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => return true,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => {
                    self.closed = true;
                    return false;
                }
            }
        }
    }
    fn handle_write(&mut self) -> i32 {
        // Nothing to send: keep read dispatch only.
        PollMode::READ
    }
    fn handle_error(&mut self) {}
    fn close(&mut self) {
        self.closed = true;
    }
    fn check_pending_write_update(&self) -> bool {
        false
    }
    fn is_closed(&self) -> bool {
        self.closed
    }
}

fn main() {
    let worker = PollThread::create();
    let (local, mut peer) = UnixStream::pair().unwrap();
    // add_proxy never changes the descriptor's flags.
    local.set_nonblocking(true).unwrap();
    let fd = local.as_raw_fd();
    let (sent, received) = mpsc::channel();
    worker.add_proxy(Box::new(ChunkReader { stream: local, received: sent, closed: false }));
    peer.write_all(b"hello").unwrap();
    let mut got = Vec::new();
    while got.len() < 5 {
        let chunk = received.recv_timeout(Duration::from_secs(2)).unwrap();
        got.extend_from_slice(&chunk);
    }
    assert_eq!(got, b"hello");
    // Unregister, call close(), and drop the pollable on the poll thread.
    worker.request_close(fd);
    worker.shutdown();
}
```

`make_pollable_proxy_from_typed_arc` and `PollableArcShim` are part of the
generated C++ surface, which the C++ book describes. Rust code cannot register a
pollable through them: the function, and the shim's `PollableBase` implementation, require the private
`PollableSharedTarget` trait, which no type implements. Implement `PollableBase`
directly.

### What is actually registered

The TCP runtime does not register pollable proxies; the "TCP pollable proxies"
that the `PollableBase` doc comment mentions name nothing the TCP transport has. ([K18](#k18)) Each connection is a reader
task and a writer task on its PollThread, and each listener an accept task;
they register the socket with the thread's Lion runtime themselves, through
lion-net's `TcpStream` and `TcpListener`, so the only registrations `add_proxy`
sees are an application's own pollables. Neither lion-net type owns the socket
or makes a system call: each poll runs sRPC's own `recv`, `send` or accept step
and reports `EAGAIN` to Lion as `WouldBlock`, and Lion's verified io kernel
(Chapter 16, "Lion's verified runtime") decides whether the task completes or
waits for the next readiness edge. The
two tasks of a connection share its stream, borrowing it only for one such
poll, and frame delivery, errors and closes run after that borrow ends. RPC
`ClientConnection` and `ServerConnection` objects sit
above the channel and do not become epoll registrations merely by having
similarly named methods. In particular, a method on an RPC wrapper is not
automatically a poll-loop hook.

Transport callbacks hand complete payload frames to RPC decoding. The poll
thread owns its proxy and registration tables; channels and application handles
can also own synchronized references to the underlying connection state.

### Transports: the channel traits

`Client` and `Server` reach a transport only through the traits in
`rpc/channel.rs`. A transport implements `ChannelConnectionBase` for a
connection, `ChannelListenerBase` for a server's accept loop, and
`ChannelFactoryBase`, which connects and makes listeners. Install the factory
with `set_channel_factory` on the `Client` or `Server` before `connect` or
`start`. The TCP transport keeps these rules, and `Client` and `Server` rely on
them:

- `send_frame` is `unsafe`. When `frame.size` is nonzero, the caller guarantees
  that `frame.payload` is non-null and readable, and not concurrently mutated,
  for `frame.size` bytes, for the duration of the call only, so a transport
  copies whatever it keeps.
- A `ChannelFrame` passed to `on_frame` is valid only during the callback.
- `on_closed` fires at most once per connection, and `Client` and `Server`
  learn from it that the connection ended. A fatal error is `on_error`
  followed by `on_closed` with the same reason; the peer's end of file is
  `on_closed(ChannelError::None)` with no `on_error`. A local `close()` also
  reports `on_closed(ChannelError::None)` on TCP, while the in-memory transport
  reports it only to the peer; `Client` and `Server` update their own state
  before they close a channel, so they do not depend on hearing their own
  close. One TCP
  exception: an error in an explicit `flush()` call marks the connection
  closed, and the transport task that then retires it reports
  `on_closed(ChannelError::None)` with no `on_error`; neither `Client` nor
  `Server` calls `flush()`. `Client`'s bindings ignore `on_error` and rely on
  the `on_closed` that follows it.
- Callbacks are `Send + Sync` boxed closures, because they cross between
  application threads and the poll thread.
- `set_keepalive` returns `false` unless the transport overrides it.
- `ChannelListenerBase` is an `unsafe trait`: `Server` teardown moves the
  listener into a poll-thread job, so an implementation must keep its storage
  and registered callbacks valid through polling and close.

TCP consumes and drops a frame that arrives while no `on_frame` is installed,
and an in-memory send to a peer with no `on_frame` reports success.

### PollThread: the cross-thread handle

Clone `Arc<PollThread>` to send commands from another thread. Each command
method sends a `PollCommand` on the handle's channel and then wakes the driver;
none edits the poll thread's tables directly.

| Operation | Effect |
|-----------|--------|
| `add_proxy(proxy)` | Transfer an owned pollable proxy to the poll thread |
| `remove_fd(fd)` | Request unregistration without calling `close()` |
| `request_close(fd)` | Request unregistration followed by proxy `close()` |
| `update_mode(fd, mask)` | Request a change to an existing registration |
| `add(job)` | Submit an `Arc<dyn Job>` |
| `shutdown()` | Request stop and join, unless called on the worker itself |
| `get_remove_count()` | Count admitted remove requests, including absent fds |
| `is_current_thread()` | True only on this `PollThread`'s own thread while its runtime accepts work |

`is_current_thread()` tells whether runtime-bound state, such as a Lion
registration or a `spawn_local` task, can be created in place rather than
through a job; the TCP transport uses it to attach a connection directly or by
job, and to decide whether a send comes from another thread. The free function
`pollworker_is_on_poll_thread()` is true on any thread whose poll thread is
running: in its driver, a job, a fiber it resumes, or one of its tasks.

The raw-fd methods require the descriptor to remain owned until the command is
processed. A command names a current registration, not a durable connection
identity. Never retain an old integer fd and later apply it to a replacement
connection.

Shutdown is idempotent. Its first ordinary caller joins the worker; a call made
on the worker itself only requests stop. Later calls return immediately, so do
not use a second call as a join barrier after worker-initiated shutdown. Dropping
the last handle also invokes shutdown. When the driver sees the stop request it
finishes draining the command channel, including commands queued behind it,
applies removals, runs ready jobs and then drives the reactor one pass after
another, without yielding to Lion, until a pass finds nothing ready and no wake
arrived during it; fibers that never stop waking each other keep that drain,
and a joining `shutdown()`, from finishing. Queued jobs
whose `Ready()` is still false are then dropped without `Work` being called.
Commands rejected after worker exit cannot run. Most methods discard the send
error, while `update_mode` logs a disconnected channel. A command the channel
accepts after the driver's final drain of the channel, while the thread is tearing down, is
dropped without running and without a log, and `remove_fd` still counts it. ([K100](#k100)) Submission is therefore not an acknowledgment that work
completed. Use an explicit reply channel when the caller needs one, as in the
job example below.

### The driver and the pollable adapter

The worker thread builds its Lion runtime and runs one driver task on it until
shutdown. Each time it is woken, by a command, a ping, an event wake, a timer
or itself, the driver takes one turn:

1. Drains the command channel.
2. Applies the removals that batch requested.
3. Runs ready jobs in submission order, each in its own fiber; jobs that are not
   ready keep their place.
4. Drives the local reactor with `run_loop(false, true)`. On the reactor the
   driver drains, `run_loop` makes a single pass whatever its `infinite`
   argument, so what the fibers it resumes make ready waits for the next turn.
5. If that pass found work, or a wake arrived during the turn, yields to Lion
   with a wake of its own, so the thread's other tasks, such as TCP reader and
   writer tasks, run between turns even while fibers keep waking each other.
   Otherwise sleeps on a Lion timer until the next event deadline, rounded up
   to whole milliseconds, or until woken; if that deadline has already
   passed, takes another turn at once. While any job waits to become ready,
   the timer is armed for at most 1 ms, because `Job::Ready` has no wake.

Each `add_proxy` registration gets its own task, which waits on the descriptor
through Lion's `AsyncFd`. When the mode includes `READ`, it consumes a read edge
and calls `handle_read`. Then it reads `check_pending_write_update()`, and when
the mode includes `WRITE` and Lion's write readiness is set it calls
`handle_write`, again on each run while the result keeps `WRITE`, until
`handle_write` returns `NO_CHANGE` (which consumes that readiness) or a mode
without `WRITE`. A
registration found closed after either handler leaves the table and is
unregistered, then closed, then dropped. On shutdown every remaining
registration is unregistered and dropped without `close()`; ordinary ownership
drops release whatever resources have no remaining owners. The TCP transport's
tasks are dropped with the runtime the same way, so a TCP connection whose
`PollThread` has shut down is not closed: nothing calls its `close()`, and its
socket stays open for as long as anything else holds the connection. It reports
no `on_closed`: its client is not told that nothing serves the connection any
more, and its pending requests are not failed by a close (Chapter 12 describes
how they end). Close clients and servers before shutting their poll thread down.

Every task on a poll thread aborts the process if its poll unwinds: the driver,
each `add_proxy` task, stackless tasks spawned there, and the TCP reader, writer
and accept tasks hold a `PollTaskUnwindAbort` guard that logs at FATAL and calls
`std::process::abort()`. A panic in a `PollableBase` callback ends the process,
and so does a panic in a TCP connection's `on_frame` callback or in a fast RPC
handler served over TCP, both of which the reader task runs inline. Catch
panics inside handlers that can fail.

### The command channel

`PollCommand` carries `Send` payloads to the worker.

| Command | Worker action |
|---------|---------------|
| `AddPollable` | Reject a negative fd, a closed incoming proxy, a duplicate live registration, and a descriptor the epoll backend refuses; retire a closed old registration before adding a replacement |
| `RemovePollable` | Put a registered fd in the deferred-removal set; ignore an unknown fd |
| `ClosePollable` | Detach, cancel pending removal, unregister, then call `close()` |
| `UpdateMode` | Ignore absent registrations; record the mode and wake the registration's task |
| `AddJob` / `RemoveJob` | Append the job unless the same `Arc` is already queued; remove it by `Arc` identity |
| `Shutdown` | Set the worker's stop flag |

A rejected proxy is dropped on the poll thread without `close()` and without a
log, and nothing tells the caller. The backend refuses, for example, a
descriptor already registered on that poll thread, such as a socket a lion-net
stream holds: `EPOLL_CTL_ADD` fails with `EEXIST`. ([K96](#k96))

`RemovePollable` defers map changes until the command batch has drained. A remove request
that refers to no current registration still counts as admitted if its command
was accepted. `RemoveJob` exists in the command enum, but `PollThread` has no
corresponding convenience method. To withdraw a queued job, send
`PollCommand::RemoveJob { job }` on the handle's public `sender_` field, with the
same `Arc` that was added. Unlike the handle's methods, a direct send does not
wake the driver: the command is applied at the driver's next wake, which comes
within about a millisecond while any job is queued, because of the job re-check
in step 5 above. ([K99](#k99)) Treat the handle's other
public fields (`join_handle_`, `poll_thread_id_bits_`, `shutdown_called_`) as
internal.

TCP logical close shuts down the socket and clears the connection's fd slot.
The connection's transport tasks retain a separate socket owner until they have
unregistered it, as an `add_proxy` proxy must. This prevents a close/reuse race
from turning an epoll operation into an operation on an unrelated newly opened
descriptor.

### Handing output to the poll thread

A send from any thread appends the frame to the connection's outbound buffer
under its mutex. When that append makes the buffer non-empty, it wakes the
connection's writer task directly, through the task's waker, which is kept under
the same mutex; appends to a non-empty buffer need no wake, since the writer is
already draining or waiting for the socket. One case skips the writer: a send
from a thread other than the connection's poll thread that finds the buffer
empty, on a connection whose last `send(2)` is at least `kTcpWriteThroughIdleUs`
(20 microseconds) old, writes the frame itself under the same mutex and wakes
the writer only for bytes the socket did not take. On the poll thread itself,
for example a reply sent from a fast handler, the wake only queues the writer on
that thread, and it runs after the handler's reader task. The writer drains
until the buffer is empty and then waits for the buffer's next empty-to-non-empty
edge; if `send(2)` reports `EAGAIN` first, it waits for write readiness instead.
The write-through send runs on the raw socket under the
buffer's mutex, never through the writer's Lion stream, whose readiness state
belongs to the poll thread. In one poll the reader makes at most 16 reads of up
to 64 KiB and the writer at most 16 drains; each then wakes itself and yields,
so one busy connection cannot starve the thread's other tasks.

`send_frame` refuses some frames at once: `ConnectionReset` on a closed
connection, `Internal` for a payload above the 64 MiB frame limit or a null
payload with a nonzero size, and `WouldBlock` when the outbound buffer has
already reached its high-water mark (4 MiB by default; see Chapter 13).
Otherwise it returns `ChannelError::None` once the frame is queued or written
through. A send error found later, by the writer's drain or on the
write-through path, is not `send_frame`'s return value: it reaches the
application through `on_error` and `on_closed`, from the writer or, for a
write-through error, possibly from the reader at the end of file that follows.

Close and errors reach both tasks: a close from any thread wakes the writer,
and the task that retires the connection wakes the other. A pollable
registered with `add_proxy` turns on write dispatch through `handle_write`'s
result or `check_pending_write_update()` when its task runs; nothing wakes the
task for the latter alone, so from another thread it uses
`PollThread::update_mode`.

### The job system

`Job` is an unsafe trait with `Send + Sync` bounds. Its `Ready`, `Work`, and
`Done` methods all take `&mut self`. An implementation promises that submission
gives the worker exclusive mutable execution of the reachable job state, even
though handles use `Arc`. Do not expose aliases that can mutate that state
concurrently, and do not submit the same job for concurrent execution on several
workers. The compiler's auto-trait checks do not establish this extra invariant.

`OneTimeJob` provides the normal safe constructor. It takes
`Box<dyn FnMut() + Send + Sync>`, starts ready, invokes its callback once, and
records completion. Its fields are private, so callers retaining an `Arc` cannot
mutate them behind the worker.

```rust
use srpc::misc::{Job, OneTimeJob};
use srpc::reactor::PollThread;
use std::sync::{mpsc, Arc};
use std::time::Duration;

fn main() {
    let worker = PollThread::create();
    let (sent, received) = mpsc::channel();
    let job: Arc<dyn Job> = Arc::new(OneTimeJob::new(Box::new(move || {
        sent.send(42).unwrap();
    })));
    worker.add(job);
    let result = received.recv_timeout(Duration::from_secs(2));
    worker.shutdown();
    assert_eq!(result.unwrap(), 42);
}
```

The driver keeps submitted jobs in a queue in submission order. It takes a
ready job off the queue before running `Work` in a new fiber, so ready jobs start
in the order they were submitted; a job that is not ready keeps its place and
is tested again every millisecond while it waits. The driver never calls
`Done()`. Jobs are keyed by `Arc` identity: submitting an `Arc` that is still
queued has no effect, and removal must refer to the same object that was added.

A `OneTimeJob` runs once in its lifetime. `Work` clears its ready flag before
calling the callback, and nothing sets the flag again, so submitting the same
object after it has run never runs it: it stays queued and is re-checked every
millisecond, which keeps the poll thread waking about once per millisecond
until the job is removed or the thread shuts down. ([K95](#k95)) Repeating work
needs a new `OneTimeJob` for each run, or the resubmission of a custom `Job`
whose `Ready()` is true again. Never resubmit a job while its `Work` is still
suspended in its fiber: the driver would call `Ready()` through a second
mutable reference while `Work`'s is still live.

sRPC itself uses `OneTimeJob` to start a TCP connection's reader and writer
tasks, or a listener's accept task, on the poll thread when the connect or
listen runs on another thread, and to close a client's binding and a server's
listener in order on the poll thread. The job orders that work on the owning
poll thread and keeps captured owners alive until the callback returns. The
public helper `clientconn_bind_channel_via_poll_thread`, which `Client` does not
call, also uses one to start a receive fiber. A custom job that waits inside its fiber must obey
the same borrow and teardown rules as any other fiber.

## 7. RPC protocol

The transport carries a complete RPC body. For TCP, it prepends a four-byte
length header and reconstructs complete frames from incoming byte streams.
`Client` and `Server` encode and decode only the bodies. The in-memory transport
can therefore deliver the same bodies directly without a TCP length header.

There is no handshake, magic number, protocol version, or checksum. The first
bytes on a TCP connection are the first frame. Peers must agree on the method
IDs, argument types, reply types, and native byte order before connecting.

### The frame header

The header is one native-endian `i32`, interpreted as bits.

```text
bit 31       extended-header flag, 0x80000000
bits 30..0   payload size in bytes, 0x7fffffff

[encoded_size: 4 bytes][payload: encoded_size & 0x7fffffff bytes]
```

The size excludes the four header bytes. `kFrameHeaderSize` is 4.
`srpc::internal_protocol` provides `encode_response_size`,
`response_payload_size`, and `response_has_extended_header` for that bit layout.
The codec writes `to_ne_bytes()` and reads `from_ne_bytes()`. Its current
supported targets are little-endian; this format cannot connect peers with
different endianness. Nothing checks the byte order at build time. Cargo's build
script checks only the architecture name, so it does not reject a big-endian
`aarch64_be` Linux target, whose frames little-endian peers would misread. ([K159](#k159))

Here is a complete header round trip using the checked codec API.

```rust
use srpc::frame_codec::{
    frame_codec_peek_header, frame_codec_write_header, FrameDecodeStatus, FrameHeader,
};

fn main() {
    let mut bytes = [0u8; 4];
    assert!(frame_codec_write_header(&mut bytes, 12, false));
    let mut header = FrameHeader {
        payload_size: 0,
        extended_header_flag: false,
    };
    assert_eq!(
        frame_codec_peek_header(&bytes, &mut header),
        FrameDecodeStatus::Complete,
    );
    assert_eq!(header.payload_size, 12);
    assert_eq!(header.total_frame_size(), 16);
}
```

The bit helpers in `srpc::internal_protocol`, `frame_codec_write_header`, and
`frame_codec_peek_header` have Verus contracts. The size bound follows from
checked range guards. The byte-level round-trip proof additionally trusts small
native-endian conversion helpers under the supported little-endian target
assumption; [the verification notes](verification.md) describe that boundary.
`FrameStreamReader` and `frame_codec_encode_into` carry no contracts
of their own, although they handle the header only through the contracted
functions. The TCP reader decodes every header through
`frame_codec_peek_header`, so the receive path uses the proved decoder. The live
TCP sender does not use the proved encoder: it builds its header inline (see
"Two encoders, one format" below). ([K7](#k7))

#### The extended-header flag is vestigial

TCP sends every request and reply with the flag set to false. The reader decodes
it into `FrameHeader::extended_header_flag`, then forwards only payload and size
to the RPC callback. Nothing above the codec consults it. It does not negotiate
a short or long reply format: the full reply header below is always present.

#### Two encoders, one format

`frame_codec_write_header` and `frame_codec_encode_into` validate the size and
use `encode_response_size`. The live TCP send function builds the same header
inline instead of calling these helpers. A wire-format change must update both
`rpc/frame_codec.rs` and `rpc/tcp_channel.rs`, with codec tests and real TCP tests.
Passing only a codec round-trip test does not check the live sender.

### kMaxFramePayloadSize, and why it exists

`kMaxFramePayloadSize` is 64 MiB, inclusive. A negative length or a payload
larger than that is rejected by the encode helpers; the decoder also rejects
lengths above the bound. The bound leaves room for the four-byte header within
`i32`, and `FrameHeader::total_frame_size` uses saturating addition.

This bound limits how much a corrupted length can make the reader expect.
Without it, a desynchronized stream could appear to be an enormous incomplete
frame and leave the connection waiting indefinitely. The bound cannot detect
all corruption, because an incorrect length can still fall inside the permitted
range. It is also not a complete memory policy: queued frames and concurrent
connections can consume much more memory than one frame. The TCP transport has
no other inbound limit. Each connection can hold a partial frame of up to
64 MiB with no deadline for the rest to arrive, nothing caps the number of
accepted connections, and the accept task has no per-poll budget: it keeps
accepting until the listen queue is empty, while a connection's reader and
writer tasks yield after 16 operations per poll. ([K5](#k5))

TCP uses the same send limit and returns `ChannelError::Internal` for an
oversized frame. A rejected client request surfaces as `EIO`.

The server's reply path ignores the transport's send result. TCP refuses a
frame when the connection is closed, when the frame is larger than 64 MiB, or
when the connection's outbound buffer already holds its high-water amount
(4 MiB by default; see
[Worker count and transport limits](#worker-count-and-transport-limits)). The
high-water case can arise when the peer reads slowly or when replies are much
larger than their requests. A refused reply is lost with no error reply and no
server log line. After an oversized or high-water refusal the client sees
nothing until its local wait times out, although the server ran the request.
After a close, the client's own teardown completes its pending futures with
`ENOTCONN`. Bounding result sizes avoids only the oversized case. ([K25](#k25))

### FrameDecodeStatus and the stream reader

| Status | Meaning |
|--------|---------|
| `NeedMoreBytes` | Not enough bytes for a header or complete frame |
| `Complete` | A valid header, or a complete frame for `next_frame` |
| `Malformed` | The decoded length is outside the supported range |

`frame_codec_peek_header` only checks the header. It can return `Complete` even
when the body has not arrived. `FrameStreamReader::next_frame` additionally checks
that the entire payload is buffered.

`FrameStreamReader` owns an accumulating byte buffer and cursor. `append` copies
incoming bytes, `next_frame(&mut view)` peeks without consuming,
`consume_frame()` advances past that frame, and `reset()` clears the reader.
`buffered_bytes()` and `empty()` inspect unread content. The buffer is compacted
once the read cursor passes 64 KiB.

The public append operation takes a raw pointer and is unsafe. The source must
remain readable and must not overlap the reader's buffer. A `FrameView` also
holds a raw payload pointer, valid only until the reader is mutated. Copy or
process it before appending, consuming, resetting, or dropping the reader.
The following complete example documents each raw-pointer boundary.

```rust
use srpc::frame_codec::{
    frame_codec_write_header, FrameDecodeStatus, FrameHeader, FrameStreamReader, FrameView,
};

fn main() {
    let mut frame = vec![0u8; 4];
    assert!(frame_codec_write_header(&mut frame, 3, false));
    frame.extend_from_slice(b"abc");
    let mut reader = FrameStreamReader::new();
    // SAFETY: frame owns these bytes and is separate from the reader's storage.
    unsafe { reader.append(frame.as_ptr(), frame.len()) };
    let mut view = FrameView {
        header: FrameHeader { payload_size: 0, extended_header_flag: false },
        payload: std::ptr::null(),
        payload_size: 0,
    };
    assert_eq!(reader.next_frame(&mut view), FrameDecodeStatus::Complete);
    // SAFETY: next_frame returned a complete view; reader is still unchanged.
    let body = unsafe { std::slice::from_raw_parts(view.payload, view.payload_size) };
    assert_eq!(body, b"abc");
    reader.consume_frame();
    assert!(reader.empty());
}
```

TCP repeatedly obtains a frame, invokes `on_frame`, and consumes it until more
bytes are needed. A malformed frame triggers `on_error`, resets inbound state,
and closes the channel. A client connection treats that close as an unexpected
disconnect: outstanding requests fail with `ENOTCONN`, and its reconnect policy
decides whether it reconnects (Chapter 11, "Automatic reconnection").

### Request body

```text
[xid: v64, 1 to 9 bytes][rpc_id: i32, 4 bytes][serialized arguments...]
```

`xid` is the sparse integer wrapper `srpc::basetypes::v64`. `rpc_id` is a fixed
four-byte native-endian integer. `Client::request(rpc_id, &attr, write_fn)` writes
both headers and invokes `write_fn` with a `BinaryWriteArchive` to append the
arguments. The closure is ordinary Rust code using `Serialize::serialize`.
The channel receives the finished body and adds any transport framing.

Xids come from a counter on the client connection. They identify pending work
within that connection, not across all clients or server lifetimes. Do not
use an xid alone as a globally unique request identity.

#### Where rpc_id values come from

A Rust service chooses stable `i32` IDs and registers each one with `reg_rpc`
or `reg_fast_rpc`. The client must use the same ID and serialize the same argument
types in the same order. The server maps an ID to a service index, with a separate
set recording fast dispatch. An unknown ID receives `ENOENT`. A warning is
logged only the first time the process sees that ID: the record of reported IDs
is one process-wide set, shared by every `Server` and never cleared, so later
misses reply without a log line.

When interoperating with an IDL-generated peer, use its generated IDs. The
existing `rpcgen` workflow preserves IDs by reading the previous generated header;
deleting that file before regeneration can assign new IDs and break existing
peers. The companion book describes generator output and compatibility rules.

#### The internal heartbeat id

`kInternalHeartbeatRpcId` is `i32::MIN`. Reserve it for sRPC and do not register
an application method with that value. Registration does not enforce this:
`reg_rpc` and `reg_fast_rpc` accept the value and return 0, but dispatch answers
it as a heartbeat before the service lookup, so that handler is never called. ([K30](#k30)) A heartbeat request contains only xid and rpc_id, and the server
replies to it with error code zero and no payload. A test hook can suppress those replies.

The response decoder treats every inbound reply as evidence of a pong, but
nothing in sRPC sends a heartbeat probe: the wire format and the server's
response exist, and the client method that would schedule a probe has no caller
(Chapter 11, "Heartbeat / keep-alive"). Check the reliability chapter's shipping
status before relying on liveness detection.

### Reply body

```text
[xid: v64][error_code: v32][server_instance_id: v64][serialized return values...]
```

All three header fields are unconditional. `ServerConnection::reply` reaches
`sconn_reply`, which serializes the triple and then invokes the optional
`ServerReplyFn` payload writer. A writer is
`Some(Box::new(move |archive| { /* serialize payload */ }))`; pass `None` when
there is no payload. The client always reads the three headers before exposing
the remaining reply bytes.

Check `Future::get_error_code()` before decoding a result. A successful response
has code zero. The built-in dispatcher sends empty error replies, and service
implementations should define whether any application error carries payload.
There is no flag-controlled short reply format.

Each `Server` creates a nonzero 63-bit instance ID from monotonic time, a random
value, and the process ID. It fits in the signed `v64` wire field. Each client
connection stores the instance ID from every reply it accepts. When the stored
ID is nonzero and a reply carries a different one, the connection invokes the
restart callback registered on it; the first reply only establishes the
baseline. The reply path writes no log line for the change. The reliability
chapter covers registering the callback.

#### The v64 encoding: the retired length-8 form

The historical `0xFE` marker described an eight-byte encoding but the writer
selected the wrong seven payload bytes for values whose magnitude lies between
about `2^48` and `2^55`, negative as well as positive. Values could lose their
low byte while framing remained aligned.

Current `dump64` writes those values with the nine-byte `0xFF` form, which older
readers already understand. It never emits `0xFE`: the encoder writes 1 to 7 or
9 bytes, and the eight-byte form exists only for decoding. `load64` still accepts
the historical encoding, preserving how old bytes decode; it cannot recover a byte
that an old writer discarded. New data round-trips correctly without requiring
an old peer to learn a new encoding. Tests in `basetypes_rust.rs`,
`serializable_rust.rs`, and `wire_roundtrip_proptest_rust.rs` cover the corrected
behavior, and the encoder's never-eight-bytes postcondition and the round trip
for each length are also proved with Verus (chapter 16). This matters for user
`v64` fields as well as protocol IDs.

### Request/response flow

An ordinary Rust call follows this sequence.

1. `Client::request` checks connection and admission state, allocates a pending
   future, and serializes xid, rpc_id, and arguments.
2. The channel sends the body. TCP adds a length header and flushes or queues
   output; an in-memory channel invokes its peer directly.
3. The server receives a complete body, reads its headers, and selects the service.
   Fast methods dispatch inline; ordinary methods start a fiber.
4. `Service::__dispatch__` reads the arguments and calls application code. A
   response writes xid, error code, instance ID, and optional return values.
5. The client verifies the active connection binding, decodes the response header,
   updates reply metrics and restart state, and selects the pending completion.
6. A waiting RPC future becomes ready. Application code checks the error and
   deserializes the payload.

Fast dispatch runs on the thread delivering the frame. That is the poll thread
for TCP and the sending thread for the synchronous in-memory transport. Never
assume a fast handler can block without delaying other work on that thread.
An ordinary (`reg_rpc`) method also starts its fiber on the delivering thread,
in that thread's reactor, and runs it until it first suspends. Under the
in-memory transport the delivering thread is usually an application thread
without a `PollThread`. A handler that replies without suspending works there.
One that waits on an event, a timer, or a fiber sleep resumes only when that
thread runs `run_loop`, which a blocked `Future::wait` does not do, so the
request normally ends at the client's timeout.

A future request can lose its reply to an outstanding `request_async` callback
on the same connection: the response decoder checks the callback slot,
`xid % 16384` (`kAsyncSlotCount`), before the pending-future map and without
comparing xids (Chapter 8, "Fire and forget: `request_async`"). ([K41](#k41))

A reply matching neither a callback slot nor a pending future is discarded
without a log line. That is the expected fate of a reply to a retry attempt the
coordinator has already abandoned. A timeout of an ordinary future does not
cause it: the timed-out future keeps its pending-map entry, so its late reply
still matches and overwrites its error code and reply buffer, although the
future stays unready (see [The one-second wall](#the-one-second-wall) and
[A late reply may have no waiter](#a-late-reply-may-have-no-waiter)).

### Error codes

The reply code is an integer chosen by dispatch or application code.

| Code | Name | Built-in use |
|------|------|--------------|
| 0 | Success | Normal response |
| 2 | `ENOENT` | No registered handler for rpc_id |
| 22 | `EINVAL` | Request has a complete xid but fewer than four bytes for rpc_id; or the service rejected undecodable arguments with `reject_malformed_request` |
| Other | Application-defined | Whatever code the service supplies to its reply |

Other familiar errors commonly arise locally before a request or future succeeds.

| Code | Name | Typical client cause |
|------|------|----------------------|
| 5 | `EIO` | Transport send failure |
| 11 | `EAGAIN` | Offline queue rejected or evicted a request |
| 16 | `EBUSY` | Admission, circuit-breaker, or callback-slot refusal |
| 107 | `ENOTCONN` | No usable connection |
| 110 | `ETIMEDOUT` | A future's local wait deadline or a queued request's TTL expired |

`Future::wait()` waits at most one second (Chapter 8, "The one-second wall"). Connection closure also completes pending futures with `ENOTCONN`.

An application may explicitly send the same integer codes on the wire, so the
number alone does not prove where an error originated. `ChannelError` is a
separate transport enum; the client maps its failures to RPC-level errors.
`srpc::errors::RpcError` adds categorized client errors, with
`get_error_category` and `is_retryable_error` helpers. Codes such as
`NOT_CONNECTED = 100` and `RESPONSE_TIMEOUT = 402` belong to that classification;
the built-in reply encoder does not convert errno-shaped reply codes into it.

#### Malformed bodies

Only a few malformed request shapes are handled without a crash. A zero-length
request has no xid to reply to and is logged and dropped. A request with a
complete xid followed by fewer than four bytes receives error 22. A dispatcher
that finds `BinaryReadArchive::failed()` set after decoding its arguments should
call `reject_malformed_request`, which also replies 22. IDL-generated C++
wrappers do so themselves; a hand-written Rust `__dispatch__` must do it
explicitly, as the [Failure model](#failure-model) explains. `failed()` records
only invalid UTF-8 in a complete string, not missing bytes.

Every other truncation panics in a decoder's exact-read check. That includes a
request whose first byte announces a longer xid than the bytes that follow (a
body of the single byte `0x80` is enough), arguments shorter than the types the
handler decodes, and, on the client, a reply shorter than its xid, error code,
and instance ID header, including an empty reply. Over TCP, and in any `reg_rpc`
handler on any transport, that panic aborts the whole server or client process;
Chapter 10, [Panics and process aborts](#panics-and-process-aborts), describes
each path, including the in-memory transport's. ([K21](#k21))

### The in-memory transport, for tests

`srpc::inmemory_channel` implements the channel traits of chapter 6
([Transports: the channel traits](#transports-the-channel-traits)) with a shared
`InMemorySwitchboard`. An address is an exact string lookup key, not a parsed
network URI. Both endpoints must use factories backed by the same switchboard
in one process. Install them before `Server::start` and `Client::connect`, which
would otherwise choose TCP factories.

This complete example connects a client to an empty server and verifies the
protocol's unknown-method reply. A real service would register before `start`.

```rust
use srpc::client::{Client, FutureAttr};
use srpc::inmemory_channel::{make_inmemory_factory_proxy, InMemoryFactory, InMemorySwitchboard};
use srpc::reactor::PollThread;
use srpc::server::{Server, SERVER_ERR_NO_ENTRY};
use std::ffi::CString;
use std::sync::Arc;

fn main() {
    let network = Arc::new(InMemorySwitchboard::new());
    let address = CString::new("inmemory://protocol-example").unwrap();
    let server_poll = PollThread::create();
    let client_poll = PollThread::create();
    let mut server = Server::new(Some(server_poll.clone()));
    server.set_channel_factory(Some(make_inmemory_factory_proxy(Arc::new(
        InMemoryFactory::new(network.clone()),
    ))));
    // SAFETY: address is NUL-terminated and remains alive throughout this call.
    assert_eq!(unsafe { server.start(address.as_ptr().cast()) }, 0);
    let client = Client::create(client_poll.clone());
    client.set_channel_factory(Some(make_inmemory_factory_proxy(Arc::new(
        InMemoryFactory::new(network),
    ))));
    assert_eq!(client.connect(address.as_ptr().cast(), true), 0);
    let future = client.request(0x1234, &FutureAttr::default(), |_| {}).unwrap();
    assert!(future.ready());
    assert_eq!(future.get_error_code(), SERVER_ERR_NO_ENTRY);

    client.close();
    drop(client);
    drop(server);
    client_poll.shutdown();
    server_poll.shutdown();
}
```

The example passes each address as `address.as_ptr().cast()`, which compiles on
both supported architectures (Chapter 1, "Scope and requirements"). ([K28](#k28))
It also closes the client before dropping the server.
Dropping the server first reaches the client as an unexpected disconnect, and
the default reconnect policy then starts a background reconnect attempt that
keeps the client's connection and its poll thread alive while it runs.

The transport copies each body and invokes the peer's `on_frame` synchronously
on the sending thread, so handlers start there, as
[Request/response flow](#requestresponse-flow) describes. It exercises channel
callbacks, RPC serialization, and dispatch, but it does not exercise TCP
fragmentation, short writes, epoll readiness, or `FrameStreamReader`. It also
differs from TCP in ways a test can observe:

- Closing one half sets only that half's flag, but `is_closed` checks both, so
  it is true on both halves. The close synchronously calls only the peer's
  `on_closed`. TCP's `close` calls the closer's own `on_closed`, and the peer
  learns of the close through end of file on its own poll thread.
- The server's accept callback runs inside the client's `connect`, on the
  connecting thread.
- A send with a null payload and a nonzero size delivers an empty frame, where
  TCP rejects it with `ChannelError::Internal`. ([K16](#k16))

The concrete channel exposes fault-injection helpers for tests:
`inmemory_channel_inject_drop_next_sends`,
`inmemory_channel_inject_duplicate_next_sends`, and
`inmemory_channel_inject_send_error`. Each takes a concrete `&InMemoryChannel`
and affects sends from that half. `InMemoryFactory` gives `Client` and `Server`
only a boxed channel trait object, so these helpers cannot reach a connection
that `connect` or `start` makes through it. Use them on a raw pair from
`make_channel_pair_for_testing(a_address, b_address)`, as
`tests/inmemory_channel_rust.rs` does, or write a factory that calls
`InMemorySwitchboard::find_listener` and `inmemory_listener_accept_for_connect`
itself and keeps the client half that the latter returns before boxing it with
`make_inmemory_channel_proxy`.

A dropped send reports success without delivery; duplication delivers a selected
frame twice; a send error returns the selected `ChannelError`. Each call sets its
count, replacing any earlier one. A send consumes at most one armed count,
chosen in the order drop, send error, duplicate. It consumes that count before
checking for closure, so a send on a closed pair returns `ConnectionReset` and
still uses up the count. `inmemory_channel_clear_fault_injection` resets the
injected behavior for that half.

See `tests/rpc_roundtrip_inmemory_rust.rs` for a registered Rust service and
serialized arguments, and the TCP runtime tests for behavior that needs real
sockets. The synchronous transport is useful for deterministic RPC tests, but
its scheduling is not a substitute for testing the poll worker.

---

## 8. RPC client

The native client API lives in `srpc::client`. It offers three request forms:

| Method | Result | Completion |
|---|---|---|
| `request` | `Result<Arc<Future>, i32>` | Inspect or wait on the returned future |
| `request_with_options` | `Result<Arc<Future>, i32>` | A coordinator applies request timeout and retry options |
| `request_async` | `Result<(), i32>` | An optional boxed callback receives the reply |

An accepted request can still fail later. For `request` and `request_async`, the outer `Result` reports submission failure; a future's error code or the async callback reports the eventual outcome. `request_with_options` returns `Err(107)` only when the client has never connected successfully. Every other submission failure, such as an open circuit breaker (`16`), a disconnected connection with buffering disabled (`107`), a send failure (`5`) or a rejected queue admission (`11`), arrives as the returned future's error code.

`Ok` does not mean that the request was sent. While the connection is down, `request` and each `request_with_options` attempt are parked in the connection's offline queue by default and return `Ok`; only `request_async` never queues. Chapter 11, "Request buffering while disconnected", describes that queue. Request and reply bodies use the serialization traits in Chapter 10.

When the channel refuses a frame with `WouldBlock`, as TCP does once a connection's outbound buffer holds at least its high-water amount, `request` fails at once with `Err(5)` and does not wait for room. `ClientConnection` also has an admission wait, `request_with_admission(rpc_id, attr, admission_timeout_us, write_fn)`. With a positive timeout it must be called on a running fiber (off a fiber it returns `Err(22)`); it keeps the encoded frame and retries the send while the channel answers `WouldBlock` until `admission_timeout_us` microseconds have passed, requesting a fiber sleep of the time left or 1 ms, whichever is less, between attempts. Each sleep ends only when a reactor drain resumes the fiber, so the call can return after the timeout, and does not return while nothing resumes it. That method is private in native Rust, so code outside the crate cannot call it, and `Client` has no wrapper for it. Generated C++ declares it as a public member of `ClientConnection`.

### Creating a client and connecting

A client needs a `PollThread` to run channel work and deferred close jobs. This function creates a TCP client and returns both owners so the caller can shut them down explicitly:

```rust,no_run
use srpc::client::Client;
use srpc::reactor::PollThread;
use std::ffi::CString;
use std::sync::Arc;

fn connect_tcp(address: &str) -> Result<(Arc<Client>, Arc<PollThread>), i32> {
    let address = CString::new(address).map_err(|_| 22)?;
    let poll = PollThread::create();
    let client = Client::create(poll.clone());
    // connect reads this NUL-terminated string during the call.
    let error = client.connect(address.as_ptr().cast(), true);
    if error != 0 {
        drop(client);
        poll.shutdown();
        return Err(error);
    }
    Ok((client, poll))
}

fn main() {
    let (client, poll) = connect_tcp("127.0.0.1:8848").expect("connect");
    // Issue requests here.
    client.close();
    drop(client);
    poll.shutdown();
}
```

`connect` takes a raw C string pointer even in Rust, typed `*const i8` rather than `*const std::ffi::c_char`. On aarch64 Linux `std::ffi::c_char` is `u8`, so pass `address.as_ptr().cast()` as the example does; a bare `as_ptr()` type-checks only on targets where `std::ffi::c_char` is `i8`, such as x86_64. ([K28](#k28)) Keep a valid NUL-terminated string alive throughout the call. The public method is not marked `unsafe`, but that does not remove the pointer's validity requirement. ([K39](#k39)) For an `Arc<Client>`, `srpc::client::clientpool_connect_client(&client, address)` is a safe alternative: it takes a `&str`, appends the NUL itself and passes `true`. The `bool` argument of `connect` is a legacy client-mode flag. It is recorded, but nothing reads it, so it has no effect; pass `true`.

`connect` dials on the calling thread and blocks it until the TCP handshake completes or the factory's connect timeout expires, 5,000 ms by default. Do not call it from a handler, job or fiber on a `PollThread` worker: every connection that worker drives stalls for the duration. To choose another timeout, stage your own TCP factory, constructed with the client's `PollThread` handle, before connecting:

```rust,no_run
use srpc::client::Client;
use srpc::reactor::PollThread;
use srpc::tcp_channel::{make_tcp_factory_proxy, TcpFactory};
use std::sync::Arc;

fn stage_connect_timeout(client: &Client, poll: &Arc<PollThread>, timeout_ms: i32) {
    let mut factory = TcpFactory::new(poll.clone());
    factory.set_connect_timeout_ms(timeout_ms);
    client.set_channel_factory(Some(make_tcp_factory_proxy(Arc::new(factory))));
}
```

The connection keeps the factory it connected with, so its automatic reconnects use the same timeout. A timeout of zero or less makes every dial that does not complete at once fail with `107`.

Connection failures are errno-shaped integers: `111` for a refused connection or a socket that connected to itself; `22` for an unreachable host or network, an `EADDRNOTAVAIL` failure, or an address the TCP factory cannot parse (it accepts only a numeric IPv4 `a.b.c.d:port` and does no name lookup); `125` when the new connection's channel closes before `connect` returns; and `107` for other factory failures, including a connect timeout, which is not reported as `110`.

The TCP factory waits for the handshake with a single `poll()` for writability, which places no limit on the descriptor's number. A non-blocking dial usually returns before the handshake finishes, loopback included, so it takes this path. The wait is not retried after a signal, so a signal handled by the connecting thread during the wait fails the dial with `107`, even under `SA_RESTART`. ([K12](#k12))

The default factory creates TCP channels. Chapter 7, "The in-memory transport, for tests", shows how to install an in-memory factory instead, as does the example in Chapter 1, "The shape of a service". `set_channel_factory(Some(factory))` stages a factory for the next connect; `None` leaves the current selection alone. Connecting consumes that staged selection whether or not the dial succeeds, so stage the factory again before retrying a failed connect. A later explicit connect uses the default factory unless another was staged.

`connect` builds a replacement connection and publishes it only after a successful dial. A failed replacement leaves the previous connection installed. A successful one retires the previous connection without closing its channel: over TCP the old socket, and the server's side of it, stay open until the peer closes it, an I/O error occurs or the `PollThread` shuts down, and dropping the `Client` does not close it. If the retired connection was running its automatic reconnect, that loop keeps dialing the old address, reports through the client's shared connection callbacks and metrics, and on success leaves open a new socket that the client never uses. To move a client to another server, call `close()` before `connect()`. ([K48](#k48))

`close` fails outstanding work before it returns. On the calling thread it completes pending futures with `107`, runs every pending `request_async` callback with `107`, and fails the requests parked in the offline queue. It then queues a close job on the poll thread; the job retains the connection until it runs and closes the channel. Dropping the last `Arc<Client>` calls `close`, so the same callbacks run on that thread, and a replacing `connect` that drops the last reference to the retired connection fails that connection's outstanding work the same way. A callback therefore must not take a lock that a thread calling `close`, dropping the client or connecting may hold. `close` does not wake an automatic reconnect that is sleeping between attempts; that loop stops at its next attempt and then reports `on_reconnected(false)`.

The client keeps its connection handle after `close`. Under the default buffering policy a later `request` on a closed client is therefore queued and returns `Ok` rather than `Err(107)`.

`Client` is `Send + Sync`, so one `Arc<Client>` may be used from several threads at once, including from reply callbacks on the poll thread. Its connection slot is a mutex held only while the handle is cloned out or replaced, and its staged settings and scalar fields are synchronized. `client.connection()` returns an `Option<Arc<ClientConnection>>` after releasing that lock; `ClientConnection` synchronizes its own shared state.

### Issuing a request

Serialize the arguments in the write closure, check the reply error, then decode the returned body. This helper expects a service whose request and response each contain one `i64`:

```rust,no_run
use srpc::client::{deserialize_from, Client, FutureAttr};
use srpc::serializable::Serialize;

fn call_i64(client: &Client, rpc_id: i32, value: i64) -> Result<i64, i32> {
    let future = client.request(rpc_id, &FutureAttr::default(), |archive| {
        value.serialize(archive);
    })?;
    let error = future.get_error_code();
    if error != 0 {
        return Err(error);
    }
    let mut answer = 0_i64;
    deserialize_from(future.get_reply(), &mut answer);
    Ok(answer)
}
```

`Future` here is sRPC's reply object, not an implementation of `std::future::Future`. It has no `.await` operation. The methods that wait use a standard condition variable and block the calling OS thread. Do not call them on a poll worker that must receive the reply, or assume that putting the call inside a stackful fiber makes it cooperative.

`get_reply()` returns a mutex guard over the future's owned reply buffer. `deserialize_from` consumes that guard and advances the buffer's cursor. For a response with several fields, call it once per field in wire order, taking a fresh guard each time. Do not keep a reply guard across another RPC, callback, or suspension. Copy decoded values into your own storage before retaining them elsewhere.

`deserialize_from` does not report decode errors. Each call decodes through a fresh archive and then drops it, so a `String` field whose bytes are not valid UTF-8 comes back empty and the call still returns normally. ([K71](#k71)) A reply shorter than the fields you read panics in the calling thread (Chapter 10, "Failure model"). A future gives no access to the archive. To detect a bad string, decode that field as `Vec<u8>`, which has the same wire layout, and convert it with `String::from_utf8`, as Chapter 10 describes.

### The one-second wall

`wait()` waits for at most one second. `get_error_code()` and `get_reply()` also use that default wait when completion is still pending. This is a duration measured from the blocking call, not an absolute deadline recorded when the request was created.

A timed-out wait latches error `110` and `TimeoutType::RESPONSE_TIMEOUT`. It does not cancel the request. The future of a request that was sent stays in the connection's pending table, where it still counts in `client.metrics().in_flight_requests()` and `ClientConnection::pending_future_count()`, until a reply arrives or the connection is torn down; if the server never replies, the entry stays for the life of the connection. `Client::handle_free(xid)` would remove it, but code outside the crate cannot obtain a future's transaction ID. ([K47](#k47)) A late reply still fills the reply buffer and overwrites the stored error code with the reply's code, usually `0`, and a teardown of the connection overwrites it with `107`; either way the timed-out future remains unready. ([K42](#k42)) A request that was parked in the offline queue is not removed by the timeout either: if the connection reconnects within the queue's TTL, the request is still sent, so the server can run it after the caller has seen `110`, and the same holds for every queued `request_with_options` attempt. ([K56](#k56)) Treat the first timeout as the result of your operation, and do not re-read the error code to learn it: for a future returned by `request`, a `false` from `wait_with_options()` means the future has timed out.

To choose the duration of a blocking wait, set options on the future and call `wait_with_options()`:

```rust,no_run
use srpc::client::{Client, FutureAttr, CLIENT_ERR_TIMED_OUT};
use srpc::request_options::RequestOptions;

fn wait_up_to_five_seconds(client: &Client, rpc_id: i32) -> Result<(), i32> {
    let future = client.request(rpc_id, &FutureAttr::default(), |_| {})?;
    let mut wait_options = RequestOptions::new();
    wait_options.timeout_ms = 5_000;
    future.set_options(&wait_options);
    if !future.wait_with_options() {
        // The wait timed out. A late reply or a teardown can still rewrite the stored code.
        return Err(CLIENT_ERR_TIMED_OUT);
    }
    let error = future.get_error_code();
    if error == 0 { Ok(()) } else { Err(error) }
}
```

A zero `timeout_ms` on the future falls back to the one-second wait; it does not make that wait infinite. `ready()` is a nonblocking query. The lower-level `timed_wait`, `timed_out`, and transaction-ID accessor are private in native Rust. There is no general public future-cancellation method.

### Timeouts and retries

`request_with_options` serializes the arguments once, retains those bytes, and starts a coordinator that submits attempts. The coordinator runs on a detached OS thread of its own, one per call. Its options are public Rust fields:

| Field | Type | Meaning | `RequestOptions::new()` |
|---|---|---|---|
| `timeout_ms` | `u64` | Response wait for each attempt; zero means the remaining total budget when `total_timeout_ms` is set, and otherwise the future's one-second default wait | 1,000 ms |
| `total_timeout_ms` | `u64` | Overall coordinator budget, zero means no total limit | 0 |
| `max_retries` | `u16` | Retries after the first attempt | 0 |
| `base_delay_ms` | `u16` | Delay before the first retry | 50 ms |
| `max_delay_ms` | `u16` | Retry backoff limit before jitter | 5,000 ms |
| `jitter_factor` | `f32` | Random variation in the delay | 0.1 |
| `idempotent` | `bool` | Permission to repeat the operation | false |

The coordinator disables retries when `idempotent` is false. `with_retry`, `idempotent_retry`, `fast`, and `patient` set it to true. Use those presets only when repeating the operation is safe. `no_timeout()` does not remove the limit: it sets both `timeout_ms` and `total_timeout_ms` to zero, so each attempt falls back to the one-second wait, and because the preset allows no retries a request whose reply does not arrive within about a second ends with `110` and `TimeoutType::RESPONSE_TIMEOUT`. ([K46](#k46)) When a request needs a long wait, set a large `timeout_ms` and give the returned future a matching wait, as the example below does.

The `idempotent` flag does not provide server-side deduplication. The public modules `srpc::idempotency` (`IdempotencyKey`, `IdempotencyKeyGenerator`, `IdempotencyCache`) and `srpc::completion_tracker` (`CompletionTracker`) are building blocks that no client or server code calls. A service that wants deduplication must carry a key in its own arguments and consult a cache itself. Start a key generator at a nonzero client ID, because the cache ignores the all-zero key, which is the first key `IdempotencyKeyGenerator::new(0)` returns. An `IdempotencyCache` is `Send` but not `Sync`, so a shared service needs it behind a `Mutex`.

This example gives each attempt 250 ms and the coordinator a two-second total budget. It also gives the caller enough time to wait for that coordinator:

```rust,no_run
use srpc::client::{deserialize_from, Client};
use srpc::request_options::RequestOptions;
use srpc::serializable::Serialize;

fn retry_read(client: &Client, rpc_id: i32, key: i64) -> Result<i64, i32> {
    let mut options = RequestOptions::with_retry(2, 250);
    options.total_timeout_ms = 2_000;
    let future = client.request_with_options(rpc_id, &options, |archive| {
        key.serialize(archive);
    })?;

    // The coordinator has already copied its attempt options.
    let mut caller_wait = RequestOptions::new();
    caller_wait.timeout_ms = 2_500;
    future.set_options(&caller_wait);
    if !future.wait_with_options() {
        // The coordinator ended with a timeout type; get_error_code() and
        // get_timeout_type() say which failure.
        return Err(future.get_error_code());
    }
    let error = future.get_error_code();
    if error != 0 {
        return Err(error);
    }
    let mut answer = 0_i64;
    deserialize_from(future.get_reply(), &mut answer);
    Ok(answer)
}
```

The returned coordinator future initially has a zero timeout, so its default wait still falls back to one second. Changing its options changes the caller's wait; it does not revise the worker's copied attempt policy.

Retries use exponential backoff with jitter. The delay before retry *n*, counting from zero, is `base_delay_ms` doubled *n* times and capped at `max_delay_ms`; jitter then moves it up or down by at most `jitter_factor / 2` of itself, ±5% by default. A total budget clips each attempt's wait to the time remaining, and a backoff that would reach the end of the budget ends the request at once instead of sleeping.

The coordinator retries only when an attempt's response wait times out. An attempt that completes ends the request with its error code, whatever that code is: `0`, an application error, or a transport-looking code such as `104` or `110` that the handler sent. The same holds for an attempt the client fails itself, such as `107` when the connection is torn down after the attempt was sent, and for an error returned when an attempt is submitted. Retries therefore cover slow or lost responses only, and the coordinator does not consult `srpc::errors::is_retryable_error`. ([K40](#k40)) Choose retry policies based on the operation, not merely the error's name. While the connection is down, each attempt waits in the offline queue under the default buffering policy and, if retries remain, is retried when its wait expires. As "The one-second wall" explains, a timed-out queued request is still sent after a reconnect, so with retries the server can run the operation once per attempt.

The returned future reports how the request ended:

| How the request ended | `get_error_code()` | `get_timeout_type()` | `wait_with_options()` |
|---|---|---|---|
| An attempt completed: a reply arrived, or the client failed it (`107` at teardown, or a code from the offline queue) | That code, `0` on success | `NONE` | true |
| The last permitted attempt's wait timed out, including when the total budget ran out during that wait | `110` | `RESPONSE_TIMEOUT` | false |
| The total budget was exhausted before an attempt, or a backoff would reach its end | `110` | `TOTAL_TIMEOUT` | false |
| Submission failed because the connection was gone, or down with buffering disabled or set to `FAIL_FAST` | `107` | `CONNECT_TIMEOUT` | false |
| The offline queue refused the attempt | `11` | `REQUEST_TIMEOUT` | false |
| The circuit breaker was open | `16` | `NONE` | true |
| Sending the attempt failed | `5` | `NONE` | true |

The table assumes the caller's wait outlasts the coordinator, as in the example above. An outcome with a timeout type other than `NONE` marks the future timed out, so it never becomes `ready()` even though the coordinator has finished. Branch on `get_error_code()` and `get_timeout_type()`, not on `ready()`. `get_retry_count()` reports how many retries ran. If the caller's wait expires first, that wait latches `110` and `RESPONSE_TIMEOUT` itself, but the coordinator keeps running and can overwrite them afterwards, the code with `0` if an attempt succeeds after that. Only the `false` from `wait_with_options()` is then reliable; treat it as the request's result (see "The one-second wall").

### Being notified instead of waiting

External native Rust code cannot populate `FutureAttr`'s callback field. That field, its callback-taking constructor, and `Future::add_completion_callback` are private. Use `FutureAttr::default()` for future-based requests, or `request_async` for callback completion. The C++ companion documents the generated C++ callback interface separately.

### Fire and forget: `request_async`

The async reply callback is `Option<Box<dyn FnMut(i32, *const u8, usize) + Send>>`. The integer is the reply error; the pointer and length describe borrowed payload bytes valid only during the callback. Copy them before sending the result to another thread:

```rust,no_run
use srpc::client::Client;
use srpc::serializable::Serialize;
use std::sync::mpsc::Sender;

fn request_owned_reply(
    client: &Client,
    rpc_id: i32,
    argument: i64,
    completed: Sender<Result<Vec<u8>, i32>>,
) -> Result<(), i32> {
    client.request_async(
        rpc_id,
        |archive| argument.serialize(archive),
        Some(Box::new(move |error, bytes, length| {
            let reply = if error != 0 {
                Err(error)
            } else if length == 0 {
                Ok(Vec::new())
            } else {
                // The channel keeps this payload readable during the callback.
                Ok(unsafe { std::slice::from_raw_parts(bytes, length) }.to_vec())
            };
            let _ = completed.send(reply);
        })),
    )
}
```

The callback may run inline for an in-memory channel or on a transport worker, and teardown can run it on an application thread, as described below. Keep it short, and retain only captures allowed by its `Send` bound. An `Arc<Client>` is one, so a callback may issue the next request through the same client.

This path has no request-options coordinator, timeout timer, or disconnected-request buffering. It uses a fixed 16,384-entry callback array indexed by transaction ID modulo that size. An occupied slot, or an open circuit breaker, rejects submission with `16`; a disconnected connection rejects it with `107`; send failure can return `5`. Teardown drains outstanding callbacks with `107`, a null pointer and length `0`, on the thread that performs it: the transport worker when the transport closes the connection, or the application thread that closes the client, drops its last handle or replaces its connection, as "Creating a client and connecting" describes.

The slot does not store the transaction ID, and reply lookup checks the slot for `xid % 16384` before the table of pending futures. Every request on a connection, future-based or not, takes its ID from one counter, so a future-based request issued a multiple of 16,384 IDs after a `request_async` call that is still outstanding maps to the same slot. Its reply, with the future's payload, goes to the callback; the future's wait ends with `110`; and the callback request's own reply later matches nothing and is dropped. ([K41](#k41)) The future-based path matches replies exactly only while the connection has no outstanding `request_async` call; Chapter 14, "Callback requests have no expiry timer", covers the same hazard. Calling the method is also not a guarantee that the peer ran the operation; an accepted request can disappear with the connection.

### Reading metrics

`client.metrics()` returns shared connection metrics that survive connection replacement. For example:

```rust,no_run
use srpc::client::Client;

fn print_request_counts(client: &Client) {
    let metrics = client.metrics();
    println!(
        "sent={}, completed={}, failed={}",
        metrics.requests_sent(),
        metrics.requests_completed(),
        metrics.requests_failed(),
    );
}
```

`requests_completed()` counts only replies with error `0`; a reply carrying any other code counts in `requests_failed()`.
`metrics.in_flight_requests()` reports current tracked work and
`metrics.reconnect_count()` counts successful reconnects.

The retry coordinator can subtract one request from the in-flight count twice: when a request ends in a timeout (once as it releases the last attempt, again as it records the timeout) and when sending an attempt fails. It also subtracts one for a submission error that sent nothing, such as an open circuit breaker. Because the count stops at zero, each extra subtraction hides another request that is still outstanding, so the value can read lower than the real number. ([K44](#k44))

Chapter 11 separates counters the request path updates from fields that require explicit instrumentation. `client.pending_request_count()` counts requests parked in the disconnected queue; `ClientConnection::pending_future_count()` counts pending reply futures.

### `ClientPool`

A pool is a native Rust value that owns clients and a poll-thread handle:

```rust,no_run
use srpc::client::{ClientPool, PoolConfig};

fn main() {
    let pool = ClientPool::new(None, PoolConfig::new());
    if let Some(client) = pool.get_client("127.0.0.1:8848") {
        // `client` is a shared `Arc<Client>`; issue requests through it from any thread.
        // Let the handle drop when done. Do not close it: the pool keeps it cached.
        println!("connected: {}", client.connected());
    }
    // Dropping the pool closes its clients and shuts down its poll thread.
}
```

Passing `None` creates a poll thread. Passing `Some(poll)` reuses that handle, but the pool still shuts it down when dropped. Do not pass a worker that unrelated owners need after the pool dies.

`ClientPool::new` panics unless `min_connections` is positive and `max_connections` is at least as large. `set_pool_config` replaces the configuration without checking those rules, and with a `min_connections` of zero or less the next `get_client` for an uncached address panics while holding the pool lock, which poisons it. ([K50](#k50)) Defaults are a minimum of one, a maximum of four, a five-minute idle timeout, and health checking enabled. The pool opens exactly `min_connections` clients per address, on an address miss and again when it replaces a failed set; `set_pool_config` does not resize a set that already exists. `max_connections` is only validated; the pool never grows toward it. The initial selection policy is `LoadBalancingStrategy::RANDOM`; import it from `srpc::load_balancer` to select another policy.

A pooled client is healthy when it is connected and, once it has sent at least `min_requests_for_health` requests (10 by default), its `success_rate_percent()` is at least `unhealthy_threshold_percent` (50 by default). That rate is the replies with error `0` divided by every request ever sent through the client, counted across reconnects. Requests still in flight, replies with an application error code, retry attempts and requests failed by teardown all count against it. On a client with little history, ten or more requests with fewer than half answered, or a service whose ordinary replies use nonzero codes, therefore makes a working client unhealthy. When no other client for its address qualifies, the next `get_client` then closes and replaces it, as described next. ([K37](#k37)) `client.metrics().reset()` clears every counter, the in-flight count included; raising `min_requests_for_health` or clearing `health_check_enabled` relaxes the check.

`get_client` holds one pool-wide lock for its whole run. Starting at the client the selection policy picks, it returns the first client that is connected and healthy. It reconnects a client in `FAILED` or `DISCONNECTED` state on the spot with `try_reconnect_if_needed`, which runs that client's whole reconnect policy on the calling thread, and on success returns that client without a health check. Under the default policy the reconnect is one immediate dial and up to five more after nominal delays of 1, 2, 4, 8 and 16 seconds, each jittered by 0.5 to 1.5 times, and each dial can take up to the TCP factory's 5-second connect timeout. Under `ReconnectPolicy::aggressive()` it keeps trying while the server stays down. If the client's automatic reconnect already owns the attempt, that call fails at once. When no client qualifies, `get_client` closes every cached client for the address, which fails their outstanding requests and callbacks with `107` even if other callers still hold them, and dials `min_connections` new ones; if a dial fails, it drops the address and returns `None`. Meanwhile every other `get_client`, client count, prune and idle sweep, for any address, waits on that lock. ([K38](#k38)) Because the calling thread can block that long, do not call `get_client` from a poll thread or a reply callback. A pooled client that you closed stays in the cache. A later `get_client` whose search reaches it tries to reconnect it once its close has finished on the poll thread; before that it is `DISCONNECTING`, so the search passes over it and, if no other client qualifies, the whole set is replaced.

Random and round-robin selection use the live pool. Least-connections selection picks the lowest `in_flight_requests()`, which the retry coordinator can undercount (see "Reading metrics"). Least-latency selection reads `avg_latency_us()`, but no request path records a latency sample, so every average is zero. The policy then starts every search at the first client in cache order whose `requests_completed()` is above zero, or at the first client when none is, and that client takes all the traffic while it stays healthy. ([K57](#k57)) Calling `record_request_completed_with_latency` yourself is no remedy: it also counts a completion that the reply path has already counted (Chapter 11, "Connection metrics").

`remove_unhealthy_clients(address)` and `remove_all_unhealthy()` close unhealthy clients, and `close_idle_clients(address, now_ms)` and `close_all_idle(now_ms)` close clients idle for longer than `idle_timeout_ms` (zero turns idle closing off). All four keep at least `min_connections` clients per address, so with the pool at its usual size they close nothing until `set_pool_config` lowers `min_connections`. The idle helpers compare `now_ms` with each connection's last connect, send or receive time, which is recorded in `CLOCK_MONOTONIC` milliseconds. Pass `srpc::client::clientconn_monotonic_ms_now()` read just before the call, never wall-clock time. An epoch timestamp makes every client look idle, busy ones included, and closing them fails their outstanding requests with `107`. A value earlier than a connection's last activity underflows, and even a fresh reading can be earlier when a send or reply on another thread updates that time between the reading and the comparison. With overflow checks, as in the default debug and test profiles, the comparison panics, and inside a pool helper that panic poisons the pool lock, so later pool calls that take it, including the pool's drop, panic as well, and a drop that runs while the first panic is still unwinding aborts the process; without overflow checks it wraps and reports the client idle. ([K43](#k43)) `Client::is_idle(idle_ms, now_ms)` takes the same clock.

### TCP keepalive

`KeepaliveConfig` configures kernel TCP keepalive, independently of the sRPC heartbeat protocol:

```rust,no_run
use srpc::client::{Client, KeepaliveConfig};

fn configure_keepalive(client: &Client) {
    client.set_keepalive(&KeepaliveConfig::aggressive());
}
```

`new()` and `relaxed()` enable keepalive with 60 seconds idle, 10 seconds between probes, and five probes. `aggressive()` uses 10 seconds, two seconds, and three probes. `disabled()` turns it off. A newly created client stages the enabled configuration from `new()`.

The setter applies to an existing TCP channel and is also remembered for a later connection. A non-TCP channel may not support socket keepalive; the client setter returns no per-socket status.

Keepalive is set only on the client's own socket. `Server` has no keepalive setter and applies neither keepalive nor an idle timeout to the connections it accepts, so nothing on the server probes an idle accepted connection. When a client host vanishes without closing its connection (a crash or a network partition), the server does not detect it while that connection is idle. ([K4](#k4))

The native TCP channel owns its descriptor. Code constructing `TcpConnection` directly must transfer an fd with `IntoRawFd`, not pass `AsRawFd` while another owner will also close it. The higher-level client factory handles that transfer for normal use.

---

## 9. RPC server

A native service implements `srpc::server::Service`, registers numeric RPC IDs, decodes each request, and replies through a weak connection handle. The server owns the service after registration.

### Service implementation

This complete service has one RPC, an `i64` input and an `i64` output. It uses ordinary fiber dispatch; changing `reg_rpc` to `reg_fast_rpc` selects inline dispatch.

```rust,no_run
use srpc::serializable::{
    make_source_proxy_buffer, BinaryReadArchive, BinaryWriteArchive,
    Deserialize, Serialize,
};
use srpc::server::{Request, Server, Service, WeakServerConnection};

const DOUBLE_RPC: i32 = 0x00E0_0042;

struct DoubleService;

impl Service for DoubleService {
    fn __reg_to__(&mut self, server: &mut Server, index: usize) -> i32 {
        server.reg_rpc(DOUBLE_RPC, index)
    }

    fn __dispatch__(
        &self,
        rpc_id: i32,
        mut request: Box<Request>,
        connection: WeakServerConnection,
    ) {
        assert_eq!(rpc_id, DOUBLE_RPC);
        // A short i64 read panics instead of reporting an error, so check
        // the argument's length before decoding it.
        if request.src.remaining() < 8 {
            srpc::server::reject_malformed_request(&request, &connection);
            return;
        }
        let mut value = 0_i64;
        {
            // The boxed request keeps its cursor alive and unmoved.
            let mut archive = BinaryReadArchive::new(unsafe {
                make_source_proxy_buffer(&raw mut request.src)
            });
            value.deserialize(&mut archive);
        }
        if let Some(connection) = connection.upgrade() {
            connection.reply(
                &request,
                0,
                Some(Box::new(move |archive: &mut BinaryWriteArchive| {
                    value.wrapping_mul(2).serialize(archive);
                })),
            );
        }
    }
}
```

The request cursor already points after the transaction ID and RPC ID. Drop the borrowed read archive before using the request elsewhere. The request owns the frame-body bytes, so it can remain alive while a handler is suspended.

Decoding trusts the bytes it is given. `BinaryReadArchive::failed()` reports only errors the archive records, and the only one it records is invalid UTF-8 in a `String`. A value that is cut short (a fixed-width integer, a varint, or a string whose length prefix promises more bytes than remain) fails verification and panics instead, and a panic in a handler aborts the process: over TCP always, and on any transport for a `reg_rpc` handler such as this one (see "The dispatch path" below). One truncated request from any peer therefore stops every connection the process serves. ([K21](#k21)) A string or vector decoder also sizes its storage from the length prefix before it reads the contents, so a huge prefix can panic or abort in that allocation ("Untrusted lengths and peers" in Chapter 10). For fixed-width arguments, compare `request.src.remaining()` with their encoded size before decoding, as the example does. When the arguments include a `String`, also check `archive.failed()` after decoding and call `reject_malformed_request`, which replies with error `22`. Neither check protects a truncated string or another variable-length value.

A reply writer is `Some(Box::new(...))`. Use `None` for a reply with no body. The server's writer alias is `Option<Box<dyn FnMut(&mut BinaryWriteArchive)>>`; passing a bare box does not match that signature.

### The service interface

The trait has two methods:

```rust
use srpc::server::{Request, Server, WeakServerConnection};

pub trait Service: Send + Sync {
    fn __reg_to__(&mut self, server: &mut Server, index: usize) -> i32;
    fn __dispatch__(
        &self,
        rpc_id: i32,
        request: Box<Request>,
        connection: WeakServerConnection,
    );
}
```

Application code imports and implements `srpc::server::Service` as above.

Registration borrows the service mutably before dispatch begins. Dispatch takes `&self`, and the service must satisfy `Send + Sync`. Use mutexes or atomics for shared mutable application state. Release a mutex guard before a fiber-aware wait or a reentrant call.

`reg_rpc(id, index)` returns `17` for a duplicate ID; `reg_fast_rpc` also marks a successfully registered ID for inline dispatch. `unreg(id)` removes an ID from the pending registration. Plan any multi-ID rollback so it removes only IDs this registration actually acquired. These calls edit pending tables that `start` freezes into the running server's context, so after `start` they change nothing that dispatch reads, and the duplicate check no longer sees the started IDs.

Neither `reg_rpc` nor `reg_fast_rpc` validates its arguments. Registering the reserved heartbeat ID (`kInternalHeartbeatRpcId`, described under "The dispatch path") returns `0`, but dispatch answers that ID before it looks up services, so the handler never runs. The index is not checked against the service list: pass the index that `__reg_to__` received. A wrong index dispatches to another service, and an index past the end panics when a request arrives. ([K30](#k30))

`Server::reg_service(Box<dyn Service>)` and `reg_service_typed(Box<T>)` take ownership; `reg_service_proxy` is the same operation as `reg_service`. All native forms require a real `Service` implementation. The server's registration wrapper discards the service's return code and still stores the service. If startup must fail on registration collision, check the results in your registration implementation rather than assuming `reg_service` returns an error.

### Server lifecycle

`Server::new(Some(poll))` uses the supplied worker. `None` gives the server a private `PollThread` that no method returns; it shuts down when its last owner is dropped, so the teardown order described below cannot be followed. Pass `Some(poll)` when clients share the worker or the application must decide when it stops.

Register services and choose a channel factory before calling `start`, and call `start` once. Registrations made after `start` stay in the pending tables and never reach the running server. This listener-only example uses an ephemeral TCP port:

```rust,no_run
use srpc::reactor::PollThread;
use srpc::server::Server;
use std::ffi::CString;

fn main() {
    let poll = PollThread::create();
    let mut server = Server::new(Some(poll.clone()));
    // Register application services here, before start.
    let address = CString::new("127.0.0.1:0").unwrap();
    // The NUL-terminated address is live throughout start.
    assert_eq!(unsafe { server.start(address.as_ptr().cast()) }, 0);
    println!("listening on {}", server.get_bound_port());

    // The application controls how long it serves.
    server.graceful_shutdown(5_000);
    drop(server);
    poll.shutdown();
}
```

`start` returns zero on success and `-1` on failure. `addr()` returns the address string passed to `start` (here `127.0.0.1:0`), not the bound address, and it panics when there is no live service context, that is, before start or after a failed start. `get_bound_port()` reports the port the kernel chose for a `:0` TCP listener. It returns `-1` when there is no listener; for an in-memory listener such as `inmemory://name`, whose address has no numeric port, it logs an error and returns `-1`.

Starting moves the registration tables and owned services into an `Arc<RpcServiceContext>`. A start that cannot create or bind its listener discards that context and the services in it, leaving `service_count()` at `0`; register the services again before retrying, or construct a new server. A null address is different: `start` returns `-1` before it takes the registrations, so they stay pending and must not be registered again.

A second `start` after a successful one does not replace the first cleanly. It builds a new context from the pending tables only, so it holds just the services registered since the first start. If its bind succeeds, the first listener is replaced without being closed: it keeps serving the old services until the server is dropped and keeps its port bound until the poll worker shuts down, while `stop_accepting` and drop close only the new listener. If its bind fails, it returns `-1` and leaves the server without a context, so `addr()` and `for_each_service()` panic and the services registered since the first start are lost, while the first listener stays installed and keeps serving the first start's services. ([K27](#k27))

A TCP listener can also stop on its own. An `accept(2)` error other than `EAGAIN`, `EINTR` or `ECONNABORTED` (for example `EMFILE` when the process runs out of descriptors) closes the listener for good. The server logs `srpc::Server: channel listener error <reason>: socket accept failed` at WARN level (the reason reads `Internal` for `EMFILE`), the phase stays `RUNNING`, existing connections keep working, new connections are refused, and `get_bound_port()` still reports the old port. ([K2](#k2)) Recovery means raising the descriptor limit and starting a new server.

Other `Server` accessors:

| Method | Returns or does |
|---|---|
| `phase()` | The current `ShutdownPhase`. |
| `pending_request_count()` | The pending-request counter that `drain` waits on. |
| `increment_pending()`, `decrement_pending()` | Adjust that counter by hand; the calls must balance. |
| `instance_id()` | The nonzero ID this server writes into every reply header. |
| `service_count()` | The services in the started context, or the pending services before start. |
| `for_each_service(f)` | Calls `f` with each started service; panics like `addr()` when there is no context. |
| `set_drop_heartbeat_replies(bool)`, `drop_heartbeat_replies()` | A test switch that suppresses heartbeat replies. |

`srpc::server::kDefaultDrainTimeoutMs` is `30000`. It is only a constant: `drain` and `graceful_shutdown` always take their budget as an argument.

A `ServerConnection` reports `connected()` and `is_closed()`. Its `close()` is idempotent and may run the transport's close callback synchronously. A handler that upgrades its `WeakServerConnection` can call it to close its own connection. The server applies neither TCP keepalive nor an idle timeout to the connections it accepts, so an idle connection whose client host vanished without closing it stays open ("TCP keepalive" in Chapter 8).

`Server` is neither `Send` nor `Sync`: its shutdown phase is a `Cell`, which is not `Sync`, and its shutdown hooks are boxed closures without a `Send` bound. Construct, start, shut down and drop it on one thread. The immutable dispatch context and synchronized `ServerConnection` handles support shared dispatch. A thread-safe connection does not make a containing `Server` safe to share.

### Graceful shutdown

The phases are `RUNNING`, `STOP_ACCEPTING`, `DRAINING`, `CLOSING`, and `STOPPED`. `graceful_shutdown(timeout_ms)` calls `stop_accepting()` and `drain(timeout_ms)`, enters `CLOSING`, runs the shutdown hooks, calls `do_shutdown()`, and enters `STOPPED`.

`stop_accepting()` closes the listener, which refuses new connections only. Connections that were already accepted stay open and keep dispatching new requests through `DRAINING`, `CLOSING` and after `STOPPED`, until the server is dropped, and each of those requests counts as pending. A client that keeps sending can therefore hold `drain` until its budget runs out, and the hooks can run while handlers still execute. ([K22](#k22)) Close or stop the clients first, or drop the server promptly after `graceful_shutdown`, and do not let a hook release state that services still use.

A request counts as pending from transaction-ID parsing until its owned `Request` is dropped. Sending a reply does not release that count if a deferred owner still holds the request. Drop completed deferred replies promptly.

`drain(timeout_ms)` returns whether the counter reached zero. It samples the counter at roughly one-millisecond intervals, sleeping the calling OS thread in between. `graceful_shutdown` continues after the budget even when drain fails. If your policy must distinguish a fully drained server, call `stop_accepting()` and then `drain()` explicitly and inspect the result.

The phase machine makes these calls order-sensitive:

- `stop_accepting()` acts only in `RUNNING`. `drain()` waits only when called in `RUNNING` or `STOP_ACCEPTING`, and it moves the phase to `DRAINING` without closing the listener. Call `stop_accepting()` first: after a `drain()` from `RUNNING`, every later `stop_accepting()`, including the one inside `graceful_shutdown`, does nothing, and the listener stays open until the server is dropped.
- In any later phase, `drain()` returns at once with whether the counter is zero. A drain that timed out cannot be retried, and `graceful_shutdown` after an explicit `stop_accepting()` and `drain()` does not wait again, so if that drain timed out, the hooks run with requests still pending.
- Each `graceful_shutdown` call runs every hook again, so call it once. Dropping the server runs no hooks. ([K26](#k26))

Shutdown hooks, added with `add_shutdown_hook`, are boxed mutable callbacks (`Box<dyn FnMut()>`). They run in registration order while the hook-list mutex is held, so do not register another hook from a hook. A panic in a hook, including a failed verification, is caught and logged at ERROR level, and the remaining hooks still run. A hook that aborts the process cannot be caught.

`do_shutdown()` sets a flag and wakes `wait_for_shutdown()`; it is a notification mechanism, not a substitute for stopping the listener and draining. Because `Server` is neither `Send` nor `Sync`, safe Rust can call `do_shutdown` only on the owner thread, and `wait_for_shutdown()` blocks that same thread on a condition variable. It therefore returns at once if `do_shutdown` or `graceful_shutdown` has already run, and otherwise never returns. ([K35](#k35)) To stop a server from another thread, have the owner block on a channel and call `graceful_shutdown` when a message arrives, as Chapter 12 shows.

The phase reaching `STOPPED` is not the point where all accepted channel owners are necessarily destroyed. Dropping the server closes its connections and queues remaining close work. Closing does not flush: a reply still waiting in a TCP connection's outbound buffer when the connection closes is discarded. A request stops counting as pending when its `Request` is dropped, which can happen before its reply leaves that buffer, so a drain that reached zero does not prove that every reply was written. ([K3](#k3)) A connection that closes while the server is running is not removed from the server's registry: its descriptor is released, but the connection object and the capacity of its buffers stay allocated until the server is dropped, so a long-running server whose clients come and go grows. ([K1](#k1)) Keep the poll worker alive through client and server teardown, then shut it down. Ordinary requests already carry the pending guard; use the manual counter helpers only for work the server cannot see.

### The dispatch path

A received frame is copied into an owned `Request`. An empty body is logged at WARN level and dropped, since it has no transaction ID to answer. Otherwise the server reads the `v64` transaction ID, attaches a pending-request guard, and reads the four-byte RPC ID. A complete transaction ID followed by fewer than four bytes produces error `22`. An unregistered ID produces error `2`, and a warning is logged the first time the process sees that ID.

The transaction-ID read itself is not guarded. A body whose first byte announces a longer varint than the body holds, such as the single byte `0x80`, fails verification and panics before there is an ID to reply to. ([K21](#k21))

A panic during dispatch is never turned into a reply. With TCP it aborts the process, whether it comes from the header decode, a fast handler or a `reg_rpc` handler's fiber; on the in-memory transport a fiber handler's panic still aborts, while a panic in the header decode or in a fast handler unwinds into the thread that sent the frame. "Panics and process aborts" in Chapter 10 traces each path. A TCP server thus trusts its peers' request headers and argument encoding. The transport itself rejects only a frame header that announces more than the 64 MiB frame limit, and it closes that connection rather than aborting.

The heartbeat RPC uses the reserved ID `srpc::internal_protocol::kInternalHeartbeatRpcId` (`i32::MIN`) and receives a header-only reply unless `set_drop_heartbeat_replies(true)` suppresses it for a test. Dispatch answers it before looking up services, so application IDs must avoid it.

A fast RPC calls the service inline on the delivering thread; with TCP that is the reader task on the poll thread. An ordinary RPC enters a local stackful fiber and runs immediately until it completes or reaches a fiber-aware wait. The context owner keeps the service table alive across suspension.

Fast handlers must not suspend. With TCP a fast handler runs outside any fiber, so waiting on an sRPC event that is not yet ready, or a nonzero `this_fiber::sleep_us`, fails verification, which aborts the process. Ordinary handlers still block their OS thread if they call `std::thread::sleep`, blocking I/O, or the RPC future's condition-variable wait. Fiber dispatch does not adapt those operations. A nested RPC from a handler blocks the handler's thread (with TCP, the poll thread) for the whole round trip, and when the nested call's client uses the handler's own `PollThread` it can only end at its timeout; "Where fibers come from in the RPC path" in Chapter 3 explains why.

Stackless dispatch is a handler-side pattern; the server itself has only the inline and fiber paths. Register the ID with `reg_fast_rpc`, decode the arguments into owned values, and spawn the work on `Reactor::get_reactor()` with `reactor_spawn_stackless_task_with_result` (Chapter 3). Move the `Box<Request>` and the `WeakServerConnection` into the completion callback, then upgrade and reply there. The request, and with it the pending count that `drain` waits on, lives until the callback that owns it is dropped.

### Replying

The reply header is `v64 xid | v32 error | v64 server_instance_id`, followed by bytes emitted by the writer. The instance ID combines time, process identity, and randomness; it is a restart hint, not an authenticated identity.

Upgrading `WeakServerConnection` may fail after teardown. Dropping an unsent reply in that case is expected. A successful upgrade keeps the connection object alive for the call; it does not prove the transport can still send. `reply` returns unit and does not propagate the channel's send error to the service, and the server neither logs nor retries a refused frame. Besides refusing every frame on a closed connection, TCP refuses a reply without queuing it when the reply exceeds the frame limit, or when the connection's outbound buffer has already reached its high-water mark (4 MiB by default). The reader keeps dispatching requests meanwhile, so a client that pipelines requests faster than it reads replies loses replies silently and sees only its own timeout. ([K25](#k25))

`ServerConnection::reply` has no once-guard: calling it twice for one request sends two frames with the same xid.

For deferred work, `DeferredReply` owns the request, weak connection, writer, and cleanup callback:

```rust,no_run
use srpc::serializable::{BinaryWriteArchive, Serialize};
use srpc::server::{DeferredReply, Request, WeakServerConnection};

fn prepare_reply(
    request: Box<Request>,
    connection: WeakServerConnection,
    answer: i64,
) -> DeferredReply {
    DeferredReply::new(
        request,
        connection,
        Box::new(move |archive: &mut BinaryWriteArchive| {
            answer.serialize(archive);
        }),
        Box::new(|| {
            // Release application resources here.
        }),
    )
}
```

The constructor takes plain boxed callbacks; it stores the optional state internally. `reply()` sends success once, and `reply_error(code)` sends a header-only error once; after either has run, both methods log a warning and do nothing. Dropping the deferred reply invokes cleanup even if neither send method was called, but it sends nothing. A caller waiting on a future then gets its timeout (error `110`, after one second by default), and a `request_async` callback keeps its slot until the connection closes. ([K29](#k29)) Call `reply_error` on every path that abandons the work.

`DeferredReply` is not `Send`. It owns the request, which is itself not `Send` because its read cursor holds a raw pointer into the body, and its callbacks have no `Send` bounds. The `Box<Request>` passed to `__dispatch__` cannot cross threads either. Keep both on the thread that dispatched the request; with TCP that is the poll thread. To compute on another OS thread, decode the arguments into owned values and send only those. With TCP, keep the reply owner on the poll thread, for example in a `thread_local!` map keyed by a token the handler assigns (transaction IDs are chosen per client, so they can collide across connections), and have the worker return its owned result in a `PollThread::add` job, whose closure must be `Send + Sync`, that looks the owner up and replies. Do not move the deferred reply into `std::thread::spawn`.

The methods named `run_async` on `ServerConnection` and `DeferredReply` execute their callback immediately. They do not create a thread or schedule a fiber. The connection form accepts an optional callback and returns `22` for an empty one; the deferred form takes a plain box.

### Dispatch context and the single-thread contract

The context stores `Vec<Box<dyn Service>>`, with shared dispatch through `&dyn Service`. It does not keep a mutable `RefCell` borrow around a handler. Synchronous reentry and suspended handlers therefore do not conflict with a hidden mutable dispatch borrow.

Thread confinement still applies to the reactor's local fibers, non-`Send` callbacks, deferred replies, and the lifecycle owner. At the other boundary, `Service: Send + Sync` and synchronized connection state enforce real native Rust sharing requirements. Keep those boundaries separate when designing application state.

The maintained Rust tests show these paths in use and are useful examples when adding a service with different lifetime requirements:
[rpc_roundtrip_inmemory_rust.rs](../tests/rpc_roundtrip_inmemory_rust.rs) (inline in-memory dispatch, an unknown ID, invalid-UTF-8 rejection),
[rpc_runtime_rust.rs](../tests/rpc_runtime_rust.rs) (a TCP poll thread serving another request while a fiber handler sleeps),
[rpc_protocol_rust.rs](../tests/rpc_protocol_rust.rs) (unknown-ID, missing-RPC-ID and heartbeat frames),
[server_lifecycle_rust.rs](../tests/server_lifecycle_rust.rs) (hooks, drain and instance IDs),
[server_concurrency_rust.rs](../tests/server_concurrency_rust.rs) (the pending guard, a send that outlives its channel slot, concurrent close, `run_async`),
[rpc_reliability_rust.rs](../tests/rpc_reliability_rust.rs) (`DeferredReply` once semantics),
[client_runtime_ownership_rust.rs](../tests/client_runtime_ownership_rust.rs) (close and reconnect callback ownership), and
[client_reconnect_rust.rs](../tests/client_reconnect_rust.rs) (dropping a server and reconnecting a client to its replacement).

---

## 10. Serialization

sRPC serialization has three parts. A sink or source moves bytes. A `BinaryWriteArchive` or `BinaryReadArchive` holds that byte interface. The native `Serialize` and `Deserialize` traits choose how a value is encoded.

The same traits work with memory buffers, descriptors, and application-defined byte interfaces. The canonical implementations live in `misc/serializable.rs` and are available as `srpc::serializable`.

### Sinks, sources and archives

| Type | Storage |
|---|---|
| `BufferSink` | Owns a public `Vec<u8>` named `bytes` and appends to it |
| `BufferSource` | Holds a borrowed byte pointer, length, and cursor |
| `FdSink` | Writes to a descriptor owned by the caller |
| `FdSource` | Reads from a descriptor owned by the caller |

An archive owns its byte interface as a `SinkProxy` (`Box<dyn SinkBase>`) or a `SourceProxy` (`Box<dyn SourceBase>`). `BinaryWriteArchive` has a single public field, `sink_`, and no constructor, so you build it with a struct literal. `BinaryReadArchive` has a public `source_` and a private decode-error field, so you build it with `BinaryReadArchive::new`. Either accepts a concrete owned implementation through `Box::new`:

```rust
use srpc::serializable::{
    BinaryReadArchive, BinaryWriteArchive, BufferSink, BufferSource,
    Deserialize, Serialize,
};

let mut writer = BinaryWriteArchive {
    sink_: Box::new(BufferSink { bytes: Vec::new() }),
};
42_i32.serialize(&mut writer);

let bytes = 42_i32.to_ne_bytes();
let mut reader = BinaryReadArchive::new(Box::new(BufferSource::new(
    bytes.as_ptr(), bytes.len(),
)));
let mut value = 0_i32;
value.deserialize(&mut reader);
assert_eq!(value, 42);
drop(reader);
```

The writer owns its buffer, but the erased sink interface has no operation to recover that buffer. The reader owns the `BufferSource` cursor; it still borrows `bytes`. Keep the bytes readable and unchanged until the reader is dropped. The compiler does not check this: `BufferSource::new` is a safe function that takes a raw pointer, and the cursor fields `data_`, `len_` and `pos_` are public, so code without `unsafe` can leave a source pointing at freed bytes or give it a `len_` longer than its buffer. Reads trust all three fields, and decoding from such a source can copy from freed memory or past the end of the buffer. A `pos_` past `len_` makes the length subtraction in `read_bytes` panic when overflow checks are on, as in Cargo's default debug profile, and wrap when they are off, as in the release profile, where the read then also copies past the end of the buffer. ([K73](#k73))

For an encode/decode round trip, a scoped borrowed proxy lets you recover the buffer and inspect the source cursor afterward:

```rust
use srpc::serializable::{
    make_sink_proxy_buffer, make_source_proxy_buffer,
    BinaryReadArchive, BinaryWriteArchive, BufferSink, BufferSource,
    Deserialize, Serialize,
};

let mut sink = BufferSink { bytes: Vec::new() };
{
    let mut archive = BinaryWriteArchive {
        // The sink stays alive, unmoved, and exclusively borrowed.
        sink_: unsafe { make_sink_proxy_buffer(&raw mut sink) },
    };
    42_i32.serialize(&mut archive);
}
let mut source = BufferSource::new(sink.bytes.as_ptr(), sink.bytes.len());
let mut answer = 0_i32;
{
    // The cursor and backing bytes outlive this archive.
    let mut archive = BinaryReadArchive::new(unsafe {
        make_source_proxy_buffer(&raw mut source)
    });
    answer.deserialize(&mut archive);
}
assert_eq!(answer, 42);
assert!(source.eof());
```

The four borrowed constructors are `make_sink_proxy_buffer`, `make_source_proxy_buffer`, `make_sink_proxy_fd`, and `make_source_proxy_fd`. Each accepts only the built-in type it names. Their raw pointers must be non-null and stay live, unmoved, and exclusively borrowed for every use of the proxy. Do not inspect or mutate the original sink or cursor through another reference until the archive is dropped. A source's backing byte range has its own lifetime requirement. The safe functions `srpc::client::client_sink_proxy` and `client_source_proxy` wrap the two buffer constructors and take `&mut BufferSink` and `&mut BufferSource`, but the proxy they return does not hold that borrow, so the same rules apply to them.

The Rust tests wrap this round trip in two helpers, `encode` and `decode`, in `tests/serialization_helpers/mod.rs`. The crate does not export them.

Descriptor adapters do not buffer and do not close the descriptor. The descriptor must be in blocking mode and stay open while an archive can use it, and no other I/O may run on it at the same time. Keep a `File` owner alive and lend its raw fd:

```rust,no_run
use srpc::serializable::{BinaryWriteArchive, FdSink, Serialize};
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;

fn save_counter(path: &str, counter: i64) -> io::Result<()> {
    let file = File::create(path)?;
    let mut archive = BinaryWriteArchive {
        sink_: Box::new(FdSink::new(file.as_raw_fd())),
    };
    // A failed write aborts the process, so only File::create's
    // error can reach the caller.
    counter.serialize(&mut archive);
    drop(archive);
    // Dropping file closes the descriptor.
    Ok(())
}
```

`FdSink` retries a write interrupted by `EINTR` and continues after a partial write, and `FdSource` retries `EINTR` and combines partial reads. Any other error, such as `ENOSPC` on a full disk, aborts the process. At end of file `FdSource` returns a short count, and a built-in decoder that receives fewer bytes than a value needs panics with a `verify failed` message. "Descriptor errors" under the Failure model below describes both outcomes.

Each byte run the archive passes to a descriptor adapter costs at least one `write` or `read` system call. Encoding writes every fixed-width value, `v32`, and `v64` in one call. Decoding reads a fixed-width value in one call and a `v32` or `v64` in up to two: the first byte, then the rest. A `String` moves its length as a `v64`, then its bytes, if there are any, in one further call. A vector costs its length plus one call per fixed-width element, so a vector of a thousand integers, or a `Vec<u8>` of a thousand bytes, costs a length write and a thousand element writes. The `unsafe` functions `serialize_bytes` and `deserialize_bytes_with` move a byte run in one call and produce the same wire form as `Vec<u8>`. For larger payloads, encode to a `BufferSink` and write the resulting buffer with your file API.

### Custom sinks and sources

To use another byte interface, implement `SinkBase` or `SourceBase` and box the implementation into the archive, as with the built-in types. Each trait has one method. It is an `unsafe fn` because it receives a raw pointer:

- `SinkBase::write_bytes(&mut self, p: *const u8, n: usize)` receives `n` readable bytes at `p`; `p` may be null when `n` is zero. The method returns nothing, so the archive cannot learn that a write failed. `FdSink` aborts instead.
- `SourceBase::read_bytes(&mut self, p: *mut u8, n: usize) -> usize` copies up to `n` bytes to `p` and returns the count. It must initialize exactly that many bytes and never return more than `n`. A smaller count means the data has ended, and the built-in decoder that asked for the bytes then panics, as with `FdSource` at end of file.

`SinkProxy` and `SourceProxy` are boxes of `'static` trait objects, and the borrowed constructors accept only the built-in types, so a custom sink cannot hold a borrowed reference to where its result goes. Share the result through an owned handle such as `Rc<Cell<_>>` instead. This sink measures an encoding without keeping the bytes:

```rust
use srpc::serializable::{BinaryWriteArchive, Serialize, SinkBase};
use std::cell::Cell;
use std::rc::Rc;

// Counts the encoded size without keeping the bytes.
struct CountingSink {
    total: Rc<Cell<usize>>,
}

impl SinkBase for CountingSink {
    unsafe fn write_bytes(&mut self, _p: *const u8, n: usize) {
        self.total.set(self.total.get() + n);
    }
}

let total = Rc::new(Cell::new(0));
let mut archive = BinaryWriteArchive {
    sink_: Box::new(CountingSink { total: Rc::clone(&total) }),
};
String::from("hello").serialize(&mut archive);
7_i32.serialize(&mut archive);
drop(archive);
// A one-byte v64 length, five bytes of text, four bytes of i32.
assert_eq!(total.get(), 1 + 5 + 4);
```

### Failure model

Decoders return unit, so a decoding problem cannot come back as a return value. Invalid UTF-8 in a `String` is recorded on the archive. A short read or an unknown dynamic payload tag fails a verification instead: `verify_at` prints a native stack trace to stderr and panics with the file and line. That covers a short read in a fixed-width leaf, a truncated `v32` or `v64` (length prefixes included), a `String` or container whose bytes end early, an `AnyMessage` name with no registered factory, and an envelope kind with no registered factory. Where that panic happens decides whether it unwinds to a caller or ends the process, as described below. Lengths too large to allocate have their own outcomes, described under "Untrusted lengths and peers".

The source interfaces use raw byte pointers. A successful compilation does not establish their lifetime or aliasing requirements; the caller must uphold the contracts described above.

#### Recorded errors

The `String` decoder reads the advertised bytes, and if they are not UTF-8 it clears the destination and records `DecodeError::InvalidUtf8` on the `BinaryReadArchive`. `failed()` then returns true and `error()` returns that variant; it is the only failure `DecodeError` has. Later `Deserialize_::deserialize` calls on that archive, and `deserialize_value`, which forwards to it, return without reading or changing their destination.

That skip lives in the `Deserialize_::deserialize` dispatcher, not in the leaf decoders. A direct method call such as `self.x.deserialize(archive)` on an integer, `f64`, `v32` or `v64` reads regardless, and so does `SerializableEnvelope::load`. After a failure the cursor can sit inside a container or an `AnyMessage` payload whose remaining bytes were left unread, so a direct call then decodes unrelated bytes or runs off the end of the input and panics. Inside your own `deserialize` and `load` bodies, decode each field with `Deserialize_::deserialize(&mut self.x, archive)` so that one recorded failure stops the whole value.

A recorded failure does not end a container decode early. `Vec<T>`, the sets, the maps, and the `deserialize_counted` and `deserialize_map_first` helpers keep looping to the element count they read from the wire. In the built-in decoders each further pass decodes nothing and consumes no bytes, but `Vec<T>` still pushes a default element per pass. For a set or map of `String`s, an argument of a few bytes that advertises a count of 2^30 and then a string that is not UTF-8 therefore occupies the decoding thread until the loop ends; on a `PollThread`, every connection that thread serves waits meanwhile. In one measured run, a seven-byte argument of that shape, decoded as a `BTreeSet<String>`, held a server's poll thread for about five and a half seconds before the handler's error-22 reply went out. ([K67](#k67)) A `Vec<String>` of the same shape also reserves capacity for the advertised count and grows by one element per pass, so its memory use grows with the count.

#### Rejecting a malformed request

The IDL generator, rpcgen, has no Rust output, so native Rust services have no generated wrappers. The C++ service wrappers it emits (see the C++ companion) decode the arguments, check `failed()`, and call `reject_malformed_request`, which replies with error `22` (`EINVAL`) before application code runs. That check fires only for a field whose decoder records an error, which among the built-in C++ types means a `rusty::String` or a type that contains one. An IDL `string` field is a `std::string`, which keeps every byte, so a generated C++ service passes invalid UTF-8 to its handler.

A hand-written Rust dispatcher makes the same check itself: decode the arguments through one `BinaryReadArchive`, and call `srpc::server::reject_malformed_request` when `failed()` is true. The check covers invalid UTF-8 only. A truncated argument never sets `failed()`; it panics, with the consequences described next. A dispatcher whose arguments have a fixed encoded size can compare `request.src.remaining()` with that size before decoding and reject a short request itself, as the chapter 9 service example does; that does not cover variable-length arguments or the server's own header decode.

On the client, `deserialize_from` builds a fresh archive for each call and drops it without reporting `failed()`. A reply `String` field that holds invalid UTF-8 comes back empty while the reply's error code still reports success, and a C++ peer's `std::string` can carry such bytes. ([K71](#k71)) To detect it, decode that field as `Vec<u8>`, which has the same wire layout, and convert it with `String::from_utf8`.

#### Panics and process aborts

A decoding panic stays an ordinary, catchable Rust panic only when nothing above it aborts. A decoding panic on any of these paths aborts the whole process:

- Over TCP, the server decodes each request's transaction ID and RPC ID inside the connection's reader task on its `PollThread`, and a fast handler (`reg_fast_rpc`) decodes its arguments in that same poll. A panic there reaches the poll's unwind guard, which logs `[PollThread] a task on the poll thread panicked; aborting, as the poll thread always has` and calls `std::process::abort()`.
- An ordinary handler (`reg_rpc`) runs in a fiber whose entry point is an `extern "C"` function. A panic cannot unwind through it, so Rust aborts the process with `panic in a function that cannot unwind`, on any transport.
- Over TCP, the client decodes each reply header inside its own reader task, under the same guard.

So any peer that can send a frame can end the process. The server's header decode drops an empty body and checks the length of the RPC ID, but not that the transaction ID is complete ("The dispatch path" in Chapter 9), so a one-byte body such as `0x80`, whose first byte announces a two-byte varint, aborts the server before any handler runs. A truncated argument, or an unregistered envelope kind or `AnyMessage` name in a request, also aborts the server, and a reply too short for its header aborts the client. Chapter 15, "A truncated request or reply aborts the process", shows what a truncated request or reply prints. ([K21](#k21))

Neither abort is specific to decoding: any panic in a task on a `PollThread`, which over TCP includes a fast handler, or in a fiber body, which includes every ordinary handler, ends the process the same way.

Over the in-memory channel the receiver decodes on the sending thread, during the send. A header or fast-handler panic then unwinds into the code that sent the frame; if that code is itself a poll-thread task or a fiber body, the process aborts there. An ordinary handler's fiber still aborts the process. Catching such a panic does not restore a clean state: an unknown envelope kind panics while the global kind registry's mutex is held, and every later `SerializableRegistry` call then panics on the poisoned lock.

#### Descriptor errors

`FdSink` and `FdSource` call `std::process::abort()` when `write(2)` or `read(2)` fails with any error other than `EINTR`, and `FdSink` also aborts when `write` returns zero. That includes `EAGAIN` from a non-blocking descriptor and `EPIPE` from a pipe whose reader has gone (a Rust program ignores `SIGPIPE` by default; with the default disposition the signal ends the process before `write` returns). The abort prints no message and no stack trace and cannot be caught, so lend these adapters only blocking descriptors. ([K69](#k69)) End of file is not an error: `FdSource` returns a short count, which the decoder reports as a verification panic.

#### Untrusted lengths and peers

Decoded lengths are trusted. `String` and `Vec<T>` size their storage from the advertised length before reading any byte or element. `String` grows an empty buffer to the full length, zero-filled, so an input of a few bytes that claims a 2^29-byte string makes the decoder allocate and zero-fill 512 MiB before the read fails. `Vec<T>` reserves capacity for the advertised count. A length is converted with `as usize`, so a negative value becomes a count of at least 2^63 and the allocation panics with a capacity overflow, while a size the allocator cannot supply aborts the process instead of panicking. The sets and maps do not reserve; after a recorded failure they loop to the advertised count, as described above. The framing layer's 64 MiB payload limit bounds only the bytes actually sent; do not treat it as a limit on what a decoder allocates. ([K68](#k68))

The TCP transport has no authentication or encryption. Given the decoding behavior in this section, accept connections only from peers you trust not to send malformed frames.

### Supported types

| Native Rust type | Wire form |
|---|---|
| `i8`, `i16`, `i32`, `i64` | 1, 2, 4, or 8 raw native-endian bytes |
| `u8`, `u16`, `u32`, `u64` | 1, 2, 4, or 8 raw native-endian bytes |
| `f64` | Eight bytes in the host representation |
| `v32`, `v64` | Signed SparseInt encoding |
| `String` | `v64` byte length, then UTF-8 bytes |
| `(A, B)` | First value, then second, with no prefix |
| `Vec<T>` | `v64` element count, then the elements |
| `BTreeSet<T>`, `HashSet<T>` | Count, then elements in iteration order |
| `BTreeMap<K, V>`, `HashMap<K, V>` | Count, then alternating keys and values |

Use `Vec<u8>` for arbitrary bytes. Its length-and-bytes encoding matches a string's layout, but `String` rejects invalid UTF-8. `Vec<u8>` goes through the generic element loop, one leaf call per byte. The unsafe helpers `serialize_bytes` and `deserialize_bytes_with` write and read the same length-and-bytes form, moving the bytes in one call, and keep every byte without UTF-8 validation:

```rust
use srpc::serializable::{
    deserialize_bytes_with, serialize_bytes, BinaryReadArchive, BinaryWriteArchive,
};

fn write_blob(blob: &[u8], archive: &mut BinaryWriteArchive) {
    // SAFETY: `blob` holds `blob.len()` readable bytes during the call.
    unsafe { serialize_bytes(blob.as_ptr(), blob.len(), archive) };
}

fn read_blob(archive: &mut BinaryReadArchive) -> Vec<u8> {
    let mut blob: Vec<u8> = Vec::new();
    // SAFETY: after the resize, the vector holds `length` writable bytes.
    unsafe {
        deserialize_bytes_with(
            &mut blob,
            archive,
            |bytes, length| bytes.resize(length, 0),
            |bytes| bytes.as_mut_ptr(),
        );
    }
    blob
}
```

`serialize_bytes(data, length, archive)` needs `length` readable bytes at `data`. `deserialize_bytes_with(state, archive, resize, data)` reads the length, calls `resize(state, length)`, and then needs `data(state)` to expose `length` writable bytes.

Container decoding clears the destination before reading elements. Element types and map keys and values need `Default + Deserialize`, since a decoder constructs each value before filling it. Ordered keys also need `Ord`; hash keys need `Eq + Hash`. Native map decoding uses `insert`, so the last duplicate key wins.

Hash collections have working native serialization and round-trip tests. Their iteration order does not provide a stable encoded byte sequence. Use an ordered collection if the bytes will be hashed or compared.

There are no built-in native implementations for `bool`, `f32`, `usize`, `isize`, borrowed strings, slices, arrays, `Option`, or `LinkedList`. Custom collection adapters can use `serialize_counted` and `deserialize_counted`; the maintained LinkedList test demonstrates that route.

### Shared serialization behavior

Rust tests execute the same canonical primitive, container, archive, registry, and payload-holder code used to generate the C++ library. The wire forms and recovered values must agree where the same value types are supported.

C++ has additional STL and ADL adapters described in the companion. Those adapters do not add native Rust trait implementations. In particular, a C++ type's stream operator or a marker specialization is not a native Rust serialization mechanism.

### `v32` and `v64`

These wrappers are in `srpc::basetypes`. Construct them with `v32::new(value)` or `v64::new(value)`; use `get()` and `set()` to access the number. They are wire wrappers rather than arithmetic types.

The wrappers implement only `Serialize` and `Deserialize`. They have no `Default`, `Clone`, `Copy`, `PartialEq`, `Ord`, `Hash` or `Debug`. So `Vec<v64>` and maps with `v32` or `v64` values serialize but have no built-in decoder, neither wrapper can be a set element or a map key, and a struct that holds one cannot derive `Default` or `Clone`, which `SerializableRegistry::reg` (`Default`) and `SerializableEnvelope::pack` (`Clone`) require. Keep `i32` or `i64` in your own types and wrap at the archive: write with `v64::new(self.n).serialize(archive)`, and decode into a temporary `v64` before copying out `get()`.

SparseInt puts a length prefix in the high bits of the first byte and the value's remaining bytes after it, most significant first. Decoding sign-extends the value.

| Signed range | Bytes |
|---|---|
| `-2^6` through `2^6 - 1` | 1 |
| `-2^13` through `2^13 - 1` | 2 |
| `-2^20` through `2^20 - 1` | 3 |
| `-2^27` through `2^27 - 1` | 4 |
| `-2^34` through `2^34 - 1` | 5 |
| `-2^41` through `2^41 - 1` | 6 |
| `-2^48` through `2^48 - 1` | 7 |
| Remaining `i64` values | 9 |

A `v32` needs at most five bytes. Small magnitudes benefit from the encoding; uniformly distributed 64-bit values usually cost nine bytes instead of the eight used by an `i64`.

For every `i32` value, `v32` and `v64` write the same bytes, so widening a field from `v32` to `v64` keeps the wire format. Narrowing is safe only while every value fits in an `i32`. The `v32` decoder consumes every byte the first byte announces, so framing stays intact, but for an encoding of five or more bytes it keeps only the four bytes after the first. A `v64` value outside the `i32` range therefore decodes to a wrong number, with no error recorded. ([K107](#k107))

The length functions `val_size` and `buf_size` and the 64-bit encoder and decoder carry Verus contracts, with a round-trip proof for each length class the encoder emits (chapter 16). The 32-bit pair that `v32` and envelope kinds use, `SparseInt::dump32` and `load32`, is tested but not verified.

The historical eight-byte `0xFE` rung lost its low byte on write. Writers never emit it; they use the nine-byte `0xFF` encoding for that range. Decoders still accept `0xFE` for old data, but no decoder can recover a byte an old writer dropped. Chapter 7 describes the compatibility limits.

### Your own types

Implement `Serialize` and `Deserialize` in the same field order. This complete example defines a three-coordinate value:

```rust
use srpc::serializable::{
    BinaryReadArchive, BinaryWriteArchive, Deserialize, Deserialize_, Serialize,
};

#[derive(Default)]
struct Point3 {
    x: f64,
    y: f64,
    z: f64,
}

impl Serialize for Point3 {
    fn serialize(&self, archive: &mut BinaryWriteArchive) {
        self.x.serialize(archive);
        self.y.serialize(archive);
        self.z.serialize(archive);
    }
}

impl Deserialize for Point3 {
    fn deserialize(&mut self, archive: &mut BinaryReadArchive) {
        Deserialize_::deserialize(&mut self.x, archive);
        Deserialize_::deserialize(&mut self.y, archive);
        Deserialize_::deserialize(&mut self.z, archive);
    }
}
```

The decoder reads each field through `Deserialize_::deserialize` rather than the field's own `deserialize` method, so that a failure already recorded on the archive stops the whole value, as "Recorded errors" under the Failure model explains. `Deserialize` itself does not require `Default`. The example derives it so a container decoder can create a `Point3`. Add an explicit version field and checked branching when your application must read several schema versions.

### Polymorphic payloads

A `SerializableProxy` is an `Arc<dyn SerializableBase>`. In Rust the base trait is sealed: the library's own payload holder is its only implementation, and the checked downcasts below rely on that. The generated C++ `SerializableBase` is an ordinary abstract class that any C++ class can derive from, and the C++ downcast trusts that object's `payload_type_id()`. ([K130](#k130)) Applications implement `SerializablePayload`, whose methods are `save(&self, ...)`, `load(&mut self, ...)`, and `kind(&self) -> i32`.

`SerializableBase` has no `Send` or `Sync` bound, so a `SerializableProxy`, an `AnyMessage`, and a `SerializableEnvelope` are neither `Send` nor `Sync`. Build and consume them on one thread, and move encoded bytes between threads.

There are two tags available. `AnyMessage` writes a registered string name. `SerializableEnvelope<PayloadSet>` writes a numeric kind. Both expose `save` and `load`, plus module free functions; neither currently implements the native `Serialize` or `Deserialize` trait. Call their methods explicitly when they are fields of your own serialized type.

Once an archive has failed, the stream position can fall behind the schema ("Recorded errors" under the Failure model). `AnyMessage::load` checks `failed()` and returns without a payload. `SerializableEnvelope::load` does not check it and reads a kind from wherever the stream stands, so in your own decoder check `archive.failed()` before calling an envelope's `load`. ([K70](#k70))

The following standalone example defines a payload and round-trips both forms:

```rust
use srpc::any_message::{reg_any_message_as, AnyMessage};
use srpc::serializable::{
    make_sink_proxy_buffer, make_source_proxy_buffer,
    BinaryReadArchive, BinaryWriteArchive, BufferSink, BufferSource,
    Deserialize_, SerializablePayload, SerializableRegistry, Serialize,
};
use srpc::serializable_envelope::{PayloadMember, SerializableEnvelope};
use std::sync::Arc;

fn encode(write: impl FnOnce(&mut BinaryWriteArchive)) -> Vec<u8> {
    let mut sink = BufferSink { bytes: Vec::new() };
    {
        let mut archive = BinaryWriteArchive {
            // The sink is live, unmoved, and exclusively borrowed.
            sink_: unsafe { make_sink_proxy_buffer(&raw mut sink) },
        };
        write(&mut archive);
    }
    sink.bytes
}

fn decode<T>(bytes: &[u8], read: impl FnOnce(&mut BinaryReadArchive) -> T) -> T {
    let mut source = BufferSource::new(bytes.as_ptr(), bytes.len());
    let value = {
        // The source and its immutable bytes outlive the archive.
        let mut archive = BinaryReadArchive::new(unsafe {
            make_source_proxy_buffer(&raw mut source)
        });
        read(&mut archive)
    };
    assert!(source.eof());
    value
}

#[derive(Clone, Default)]
struct Counter {
    value: i32,
}

impl SerializablePayload for Counter {
    fn save(&self, archive: &mut BinaryWriteArchive) {
        self.value.serialize(archive);
    }
    fn load(&mut self, archive: &mut BinaryReadArchive) {
        Deserialize_::deserialize(&mut self.value, archive);
    }
    fn kind(&self) -> i32 {
        61
    }
}

struct Commands;
impl PayloadMember<Commands> for Counter {
    const KIND: i32 = 61;
}

fn main() {
    // Register once during application initialization.
    reg_any_message_as::<Counter>("example.Counter".to_owned());
    SerializableRegistry::reg::<Counter>(61);

    let message = AnyMessage::pack(Arc::new(Counter { value: 42 }));
    let bytes = encode(|archive| message.save(archive));
    let restored = decode(&bytes, |archive| {
        let mut message = AnyMessage::default();
        message.load(archive);
        message
    });
    assert_eq!(restored.unpack::<Counter>().unwrap().value, 42);

    let envelope =
        SerializableEnvelope::<Commands>::pack(&Counter { value: 7 });
    let bytes = encode(|archive| envelope.save(archive));
    let restored = decode(&bytes, |archive| {
        let mut envelope = SerializableEnvelope::<Commands>::default();
        envelope.load(archive);
        envelope
    });
    assert_eq!(restored.unpack_shared::<Counter>().unwrap().value, 7);
}
```

Both registry factories require `Default`, `SerializablePayload`, and `'static`. Numeric registration takes the kind explicitly and returns zero. Re-registering a numeric kind replaces its factory. Creating an unregistered kind panics.

`SerializableRegistry::reg` and `reg_any_message_as` are built on lower-level functions that accept any boxed factory returning a `SerializableProxy`: `srpc::serializable::serializable_registry_register_factory(kind, factory)`, whose factory type `SerializableRegistryFactory` is `Box<dyn FnMut() -> SerializableProxy + Send>`, and `srpc::any_message::any_message_registry::register_type(name, type_id, factory)`, whose `Factory` must also be `Sync`. Each registry is one process-wide map behind a mutex. A factory runs while that mutex is held, and so does the `Default` of a payload registered through the helpers; neither may call into the same registry. ([K75](#k75))

The unregistered-kind panic above, the duplicate-name panic below, and a panic in a factory or in such a `Default` all happen while the registry's mutex is held, so they poison it. If such a panic is caught, or ends only its own thread, every later call that uses the same registry panics too: registration and decoding, and for `AnyMessage` also `pack`, `is_a`, and `unpack`. ([K72](#k72))

#### `AnyMessage`: open set, tagged by name

The wire form is `v64 name_length | name_bytes | payload_bytes`. No numeric kind is written. The payload still needs `kind()` to satisfy its trait, but that value does not identify an `AnyMessage`.

`save` writes the name, and writes the payload only when there is one; `load` creates a payload for the name and loads it whether or not one was saved. Saving a message without a payload therefore succeeds but does not round-trip. A default `AnyMessage` encodes as the single byte `0x00` (an empty name), and the receiver panics unless a factory is registered under the empty name. A message whose name the receiver has registered but which carries no payload makes the receiver read the bytes that follow as that payload. Unlike the envelope, `save` does not reject an empty message, so build messages with `pack` or `pack_as`. ([K74](#k74))

Registering the same name twice panics. The first name registered for a Rust type becomes its canonical name. Registering an alias does not replace that mapping. `pack(Arc<T>)` requires prior registration and panics without it; `pack_as(name, Arc<T>)` accepts a supplied name without checking it.

`is_a::<T>()` checks the canonical name. `unpack::<T>()` additionally checks the holder's actual type and returns `Option<Arc<T>>`. A decoded alias can contain the right Rust type while failing both canonical-name checks. ([K77](#k77)) Conversely, an unchecked supplied name can make `is_a` true while `unpack` rejects the actual type. Use the checked unpacking result rather than treating the name as a cast.

Packing retains the supplied `Arc`; it does not copy the payload. That sharing does not permit ordinary mutable access in Rust. Application payloads with interior mutability must define their own synchronization and serialization consistency.

#### `SerializableEnvelope`: typed membership, tagged by kind

The wire form is `v32 kind | payload_bytes`. `PayloadMember<Set>` gives typed pack and unpack operations their membership bound. `pack(&value)` copies a `Clone` value; `pack_aliased(Arc<T>)` shares one. `has_value()`, `kind()`, and `is_a::<T>()` inspect the envelope. Unlike `AnyMessage::is_a`, the envelope's `is_a::<T>()` checks the payload's actual type. The public `kind_` field is a cache that packing and `load` refresh; `kind()` asks the payload itself.

Kind 0 means empty: an envelope without a payload reports `kind() == 0`. Numeric registration does not reject 0, so do not register it or return it from a payload's `kind()`.

Cloning an envelope shares its payload rather than copying it. `==` compares identity, not contents: it is true only when both envelopes are empty or share one holder, as an envelope and its clones do. Two envelopes decoded from the same bytes compare unequal, and so do two envelopes packed separately with `pack_aliased` from one `Arc`.

Use `unpack_shared::<T>() -> Option<Arc<T>>` when the recovered value must stay alive. `unpack::<T>()` returns a raw pointer; `unpack_mut::<T>()` is unsafe and requires exclusive access for the pointer's entire use, which a clone of the envelope, a live `unpack_shared` result, or an `Arc` still held after `pack_aliased` breaks. Saving an empty envelope panics.

The type set is not a wire-validation allowlist. `load` resolves the numeric kind through the global registry without checking membership in `PayloadSet`. The member's `KIND` constant is not consulted at runtime either. Keep the declared constant, the payload's `kind()`, and its numeric registration consistent.

Decoding needs a fresh outer proxy and fresh inner payload with no extra strong or weak owners. A registry factory that retains either sort of owner makes `load` panic before the payload's own `load` runs. Ordinary default-constructed factories satisfy this rule.

### What this format is not

The format is positional. It has no automatic field numbers, optional fields, schema version, or length-delimited records that an old reader can skip. Changing field order or adding a field without a versioning scheme changes the wire contract.

Decoders read only the bytes each value asks for and never reject trailing bytes; nothing checks that a request body was consumed completely. A reader built for an older schema therefore silently ignores a field appended after the last value it decodes; a field added anywhere else shifts every value after it. The examples above check completeness with `assert!(source.eof())`; a request handler can check `request.src.remaining()` once its archive is dropped.

Fixed-width values use native byte order, so a fleet with mixed endianness cannot exchange them correctly. A mismatched schema can decode nonsense, or a newer reader given older data runs out of bytes. A short read, an unregistered envelope kind, and an unregistered `AnyMessage` name are not reported through `failed()`; each panics. On a TCP server that panic aborts the whole process, whether the handler runs inline (`reg_fast_rpc`) or on a fiber (`reg_rpc`), and a fiber handler aborts the process on the in-memory channel too; "Panics and process aborts" under the Failure model gives the details. ([K21](#k21)) Roll compatible peers together, or encode and check an application version before interpreting the remaining fields.

---

## 11. Reliability features

A `ClientConnection` owns its connection state, reconnect policy, circuit breaker, heartbeat manager, request queue, and metrics. The native Rust runtime executes automatic reconnect and request retry coordinators as well as the synchronous state transitions. These are not C++-only capabilities.

Reliability settings do not make a request safe to repeat, make a callback thread-safe, or turn a blocking wait into an async one. Those decisions still belong to the request and its owner. Nothing in the client or server deduplicates a repeated request: the `srpc::idempotency` and `srpc::completion_tracker` modules are building blocks that a service has to call itself (chapter 8).

### Shipping status

| Capability | Current behavior |
|---|---|
| State transitions | Validated by the synchronized state machine; forced transitions bypass validation |
| Automatic reconnect | Runs on a new thread after a transport failure, with backoff and jitter; enabled by default |
| Request retries | Active through `request_with_options` for `idempotent` requests; only an attempt whose response wait times out is retried ([K40](#k40)) |
| Lifecycle callbacks | Active, with panic catching around each `add_on_*` connection callback |
| Circuit breaker | Active when enabled; disabled on a new client; sees only server replies and requests rejected with `107` at submission |
| Server-restart detection | Active after installing its callback on a live connection; the callback is not panic-caught |
| Request, byte, reconnect, queue, and circuit counters | Updated by the connection paths |
| Latency metrics | Need explicit latency instrumentation |
| Disconnected request queue | Active for future-based requests when buffering is enabled |
| Protocol heartbeat | Server replies and receive accounting work; no automatic client timer drives probes |
| TCP keepalive | Native socket options are applied through the TCP channel |
| Pool health and selection | Health metrics are live; in-flight counts can drift low after `request_with_options` timeouts or submission errors ([K44](#k44)); least-latency selection has no samples and concentrates traffic on one client |

The lifecycle code of a client's connection bypasses the state machine's validation by writing the state directly (see [Connection state machine](#connection-state-machine)). Keepalive options reach only the client's own socket; the server applies none to the connections it accepts (chapter 8). The client records no latency samples. The only method that records one, `record_request_completed_with_latency`, also counts the request as completed, so calling it for a reply the client has already counted counts that request twice (see [Connection metrics](#connection-metrics)).

### What is staged and what is not

The client remembers keepalive, heartbeat, circuit-breaker, and reconnect configurations for the next `connect`. Their setters also update a live connection. A reconnect of that connection retains its settings.

Buffering configuration and the server-restart callback are different: their client setters affect only the current connection. Calling them before a connection exists does nothing. Every successful `Client::connect` builds a new connection, which starts again from `BufferingConfig::defaults()` with no restart callback, so apply both after each successful `connect` returns; a reconnect of the same connection keeps them ([K58](#k58)). An `on_connected` callback is too early for this, because `connect` invokes it before it stores the new connection (see [Connection callbacks](#connection-callbacks)).

| Setting | New client's staged value | Enabled preset |
|---|---|---|
| Reconnect | `conservative()`, five retries, 1 s initial delay, 30 s cap, multiplier 2, jitter | `new()` is the same |
| Heartbeat | `disabled()` | `defaults()`: 10 s interval, 5 s timeout, three misses |
| Circuit breaker | `disabled()` | `defaults()`: five failures to open, three successes to close, 30 s open interval |
| TCP keepalive | `new()`, enabled | 60 s idle, 10 s interval, five probes |

Buffering has no staged value, but it is not off: each new connection queues future-based requests while disconnected, as described under [Request buffering while disconnected](#request-buffering-while-disconnected).

This ordering makes the distinction explicit:

```rust,no_run
use srpc::circuit_breaker::CircuitBreakerConfig;
use srpc::client::{BufferingConfig, Client, KeepaliveConfig};
use srpc::heartbeat::HeartbeatConfig;
use srpc::reconnect_policy::ReconnectPolicy;
use std::ffi::CString;

fn configure_and_connect(client: &Client, address: &str) -> Result<(), i32> {
    client.set_reconnect_policy(&ReconnectPolicy::conservative());
    client.set_keepalive(&KeepaliveConfig::aggressive());
    client.set_circuit_breaker(&CircuitBreakerConfig::defaults());
    // This only stores settings: the client never sends heartbeat probes.
    client.set_heartbeat(&HeartbeatConfig::defaults());
    let address = CString::new(address).map_err(|_| 22)?;
    let error = client.connect(address.as_ptr().cast(), true);
    if error != 0 {
        return Err(error);
    }
    // Buffering belongs to the connection just built; change it after connect.
    let mut buffering = BufferingConfig::defaults();
    buffering.default_ttl_ms = 5_000;
    client.set_buffering_config(&buffering);
    Ok(())
}
```

### Connection state machine

`srpc::connection_state::ConnectionStateMachine` accepts these transitions:

```text
NEW           -> CONNECTING
CONNECTING    -> CONNECTED | FAILED | DISCONNECTED
CONNECTED     -> DISCONNECTING | FAILED
DISCONNECTING -> DISCONNECTED | FAILED
DISCONNECTED  -> CONNECTING
FAILED        -> CONNECTING
```

`transition_to` returns false for an invalid transition, and `force_state` bypasses the check. The type keeps its state in synchronized storage, and `transition_to` and `force_state` hold a transition mutex while they update it. After changing the state, both methods release that mutex and then invoke the callback installed with `set_on_state_change`.

A client's connection does not go through that validation. `ClientConnection` holds a `ConnectionStateMachine`, but its lifecycle code writes the stored state directly under the connection's own lifecycle lock and installs no state callback. `Client::connection_state()` can therefore report moves the table rejects:

- `CONNECTED -> DISCONNECTED`, through `ClientConnection::close` on the handle that `client.connection()` returns;
- `FAILED -> DISCONNECTED`, when `Client::close` runs after a transport failure;
- `CONNECTING -> DISCONNECTING`, when `Client::close` runs during a reconnect attempt.

Observe lifecycle changes through the `add_on_*` connection callbacks rather than a state callback.

Connection replacement also carries a generation. Receive and close paths verify that they still belong to the active binding before mutating it. Transport calls receive cloned owners after connection locks are released, so an inline callback can reenter without invalidating the object being called.

### Automatic reconnection

Customize the policy with public fields:

```rust
use srpc::reconnect_policy::{ReconnectCalculator, ReconnectPolicy};

let mut policy = ReconnectPolicy::conservative();
policy.max_retries = 10;
policy.initial_delay_ms = 100;
policy.max_delay_ms = 30_000;
policy.backoff_multiplier = 2.0;
policy.jitter_enabled = false;

let calculator = ReconnectCalculator::new(&policy);
assert_eq!(calculator.next_delay_ms(), 100);
assert_eq!(calculator.next_delay_ms(), 200);
```

`new()` and `conservative()` use five retries, a 1,000 ms initial delay, a 30,000 ms cap, multiplier 2, and jitter. `aggressive()` uses unlimited retries, a 100 ms initial delay, a 5,000 ms cap, and multiplier 1.5. `max_retries` counts the retries that follow a first, immediate attempt, so a policy makes at most `1 + max_retries` attempts; zero means unlimited while `auto_reconnect` is true. `no_retry()` sets `auto_reconnect` to false, which turns off automatic reconnect and every retry. An explicit `reconnect` under `no_retry()`, or under any policy whose `auto_reconnect` is false, still makes exactly one attempt.

The calculator clamps before applying jitter, which multiplies the delay by a factor in `[0.5, 1.5]`, so an actual delay can reach 1.5 × `max_delay_ms`. `peek_delay_ms()` returns the unjittered next value without consuming an attempt.

Transport failure or an unexpected close invokes `on_error`, completes pending requests with `107`, and invokes `on_disconnected`. For a TCP connection these callbacks run inline on the poll thread that observed the close (for the one exception, see [Connection callbacks](#connection-callbacks)). Afterwards, if policy and remembered address permit it, the connection starts the reconnect loop on a new thread. The first attempt is immediate; later attempts use the delay schedule. When the policy is exhausted, the loop reports `on_reconnected(false)` and stops. No further automatic attempt follows: the connection stays `FAILED` until the application acts on it, for example by calling `reconnect` or `try_reconnect_if_needed`.

`Client::close` suppresses automatic reconnect. There is one narrow exception: a `Client::close` that lands just as the reconnect thread starts its attempt can be overridden, and the closed client reconnects ([K64](#k64)). `ClientConnection::close` sets no such suppression: if it runs after a transport failure but before the reconnect thread starts its attempt, including from an `on_error` or `on_disconnected` callback, the thread still runs the reconnect loop on the closed connection. A close also cancels a loop that is already running, but only once the loop's current delay or dial ends; it then reports `on_reconnected(false)`, possibly after the client has been dropped (see [Connection callbacks](#connection-callbacks)). No test that the build runs drives the automatic path end to end; the reconnect tests call `reconnect` explicitly ([K60](#k60)).

`Client::reconnect` accepts `Option<Box<dyn FnMut(bool) + Send>>`; `try_reconnect_if_needed` only reconnects from failed or disconnected state. Both run the whole loop on the calling thread: an immediate dial, then for each retry a blocking sleep for the backoff delay and another dial. A TCP dial can itself block for up to the factory's 5,000 ms connect timeout. Under the staged `conservative()` policy the sleeps add up to 31 seconds before jitter. Under `aggressive()` the call returns only when a dial succeeds or the attempt is cancelled, for example by a close of that connection; a later `Client::connect` builds a new connection and does not stop a loop running on the old one. The loop's `on_reconnecting`, `on_connected`, and `on_reconnected` callbacks run on the thread that runs it.

Never call either method on a poll thread, including from an `on_error` or `on_disconnected` callback for a TCP failure. The call stalls every connection on that thread for the whole schedule. Hand the work to another thread or rely on automatic reconnect. While an attempt is in progress, including one the automatic loop owns, a concurrent or reentrant `reconnect` returns busy (`16`) and `try_reconnect_if_needed` returns false. A callback that replaces the binding can cancel the older attempt.

Already in-flight requests do not survive transport failure: pending futures and async callback slots receive `107` before reconnect begins. Unexpired requests queued in the offline queue while the connection is down are replayed after a successful reconnect.

### Circuit breaker

```rust,no_run
use srpc::circuit_breaker::CircuitBreakerConfig;
use srpc::client::Client;

fn configure_breaker(client: &Client) {
    let mut breaker = CircuitBreakerConfig::defaults();
    breaker.failure_threshold = 5;
    breaker.success_threshold = 2;
    breaker.timeout_ms = 5_000;
    client.set_circuit_breaker(&breaker);
}
```

In `CLOSED`, consecutive failures count toward the threshold and a success resets the count. `OPEN` rejects requests until its timeout expires. The next allowed request moves it to `HALF_OPEN` and takes the single probe slot; every other request is rejected while the probe is outstanding. A probe answered with `0` counts toward the success threshold and frees the slot for the next probe, and reaching the threshold closes the circuit. A probe whose reply carries a tripping error, or that submission rejects with `107` in one of the cases described below, reopens it.

No other outcome of the probe frees its slot. If the probe ends any other way, the breaker stays `HALF_OPEN` and rejects every request with `16`. That happens when the probe's reply carries a non-tripping error, when its send fails (`5`) or its async slot is occupied (`16`), when the offline queue rejects it or drops it before it is sent, when the connection drops while it is in flight, when it is a plain future whose reply never arrives, or when it is a `request_with_options` attempt that the coordinator abandons after a timeout. Reconnect does not reset the breaker. Calling `Client::set_circuit_breaker` again, even with the same configuration, resets it to `CLOSED`, and so does a successful `Client::connect`, which builds a new connection ([K55](#k55)). Apart from such a reset, the slot is then released only by a late reply, carrying `0` or a tripping error, to another request that is still registered for its reply, such as one admitted before the circuit opened, because the client passes the error code of every reply it matches to a pending request to the breaker, not only the probe's.

The enabled presets are `defaults()` with 5 failures, 3 successes, and 30 seconds; `sensitive()` with 3, 5, and 60 seconds; and `relaxed()` with 10, 2, and 15 seconds. `disabled()` removes the gate.

Only numeric errors `32`, `101`, `103`, `104`, `107`, `110`, `111`, and `113` trip the breaker, and the breaker sees them in only two places. The first is a reply that carries one of them. The server library replies with an error of its own only for an unknown RPC ID (`2`) or a malformed request (`22`), so a reply carries a tripping error only when a handler returned it. The second is a request rejected with `107` at submission: every `request_async` call made while the connection is down, a future-based request made while it is down when buffering is disabled or uses `DisconnectBehavior::FAIL_FAST`, and a request of either kind that finds the transport already closed before the connection has marked itself `FAILED`, whatever the buffering. Client-side wait timeouts are not counted, and neither are pending requests that connection teardown completes with `107`, failed reconnect dials, requests parked in the offline queue, or the request coordinator's final result. With default buffering, future-based requests made after the connection has marked itself `FAILED` are queued instead of counted, so for future-based traffic a crashed server can open the circuit only through requests that race the close. A server that accepts connections but never replies does not open it under any buffering setting.

An application that returns one of those integers from a handler therefore trips the breaker although nothing failed in the transport. Reserve another range for application errors when that behavior is unwanted.

Other nonzero reply errors increment failed-request metrics without tripping the circuit; in `HALF_OPEN` such a reply holds the probe slot, as described above. A circuit rejection returns `16`, classified as `RpcError::CIRCUIT_OPEN`. Rejections and transitions update their counters. `client.circuit_breaker_state()` returns `CLOSED` before the first successful `connect`.

### Request buffering while disconnected

Every new connection starts with `BufferingConfig::defaults()`: buffering enabled, `DisconnectBehavior::QUEUE`, up to 1,000 queued requests, a 30-second TTL, and `DROP_OLDEST` overflow. `BufferingConfig::disabled()` or `DisconnectBehavior::FAIL_FAST` turns queuing off. Change the configuration after connecting:

```rust,no_run
use srpc::client::{BufferingConfig, Client, DisconnectBehavior};
use srpc::request_queue::OverflowStrategy;

fn bound_offline_queue(client: &Client) {
    let mut buffering = BufferingConfig::defaults();
    buffering.behavior = DisconnectBehavior::QUEUE;
    buffering.max_pending = 100;
    buffering.default_ttl_ms = 5_000;
    buffering.overflow = OverflowStrategy::DROP_NEWEST;
    client.set_buffering_config(&buffering);
}
```

Replacing this configuration drains existing queued requests with `103`. A queued writer runs once to produce an owned body containing the original transaction ID, RPC ID, and arguments. Reconnect replays those bytes FIFO and retains the original future.

Replay is not ordered against new traffic. A successful reconnect invokes `on_connected`, replays the queue, and then invokes `on_reconnected(true)`. The connection already reports `CONNECTED` before `on_connected` runs, and a request made while connected bypasses the queue. A request submitted in that window, including one sent from `on_connected`, is therefore sent ahead of the backlog.

| Event | Outcome |
|---|---|
| TTL expires | Error `110`; checked on new requests and replay, without a separate expiry timer |
| Connection teardown | Queued requests complete with `107` |
| Configuration replacement | Queued requests complete with `103` |
| `DROP_OLDEST` overflow | Oldest request completes with `11` |
| `DROP_NEWEST` or `FAIL_FAST` overflow | Incoming request is rejected with `11` |
| Zero capacity, `DROP_NEWEST` or `FAIL_FAST` | Every incoming request is rejected with `11` |
| Zero capacity, `DROP_OLDEST` | The queue holds one request; each new request evicts the previous one with `11` |

Setting `max_pending` to zero therefore does not turn queuing off under the default overflow strategy; use `BufferingConfig::disabled()`. When several threads submit requests while disconnected, one thread's expiry check can expire a request that another thread has just queued, so that request completes with `110` immediately although its TTL has not passed. ([K61](#k61)) If it is a `request_with_options` attempt, the request ends with that `110`; the coordinator does not retry it.

These drops update queue metrics. Callbacks execute after releasing the queue mutex. Replay transfers a future into pending-reply ownership before sending, including when the channel replies inline.

The future's blocking-wait budget and the queue TTL are separate. A default one-second wait can time out well before a queued request expires, and the timeout does not withdraw the request: if the connection returns within the TTL, the request is still sent, so the server can run it after the caller has seen `110`. With `request_with_options`, each attempt made while disconnected queues its own copy, the coordinator does not withdraw those copies when it gives up, and every surviving copy is sent after reconnect ([K56](#k56)). Choose an explicit wait budget if the caller intends to wait through an outage. For an operation that must not run late or more than once, use `DisconnectBehavior::FAIL_FAST` or a `default_ttl_ms` shorter than the wait budget.

With buffering disabled or `DisconnectBehavior::FAIL_FAST`, a disconnected request fails with `107`. `request_async` never uses the offline queue.

### Heartbeat / keep-alive

Heartbeat configuration describes an application-level probe:

```rust
use srpc::heartbeat::HeartbeatConfig;

let mut heartbeat = HeartbeatConfig::defaults();
heartbeat.interval_ms = 5_000;
heartbeat.timeout_ms = 2_000;
heartbeat.max_missed = 2;
assert!(heartbeat.enabled);
```

Defaults are 10 seconds between probes, a 5-second response timeout, and three consecutive misses. The aggressive preset is 5 seconds, 2 seconds, and two misses; relaxed is 30 seconds, 15 seconds, and five misses.

The server recognizes the reserved heartbeat RPC and returns success with an empty body. Every inbound reply calls `on_pong_received`, so with heartbeat enabled, ordinary response traffic also counts as activity.

The client never sends a probe. The probe and timeout logic is in a private method, `ClientConnection::check_pending_write_update`, and nothing in the library calls it: `ClientConnection` does not implement `PollableBase`, the trait through which the reactor calls a method of that name. Enabling heartbeat settings therefore emits no periodic probes, and the timeout handler the client installs never runs, so heartbeat provides no silent-peer timeout. ([K63](#k63)) The unit tests of `HeartbeatManager` cover its state machine only.

Kernel TCP keepalive is independent and does apply socket options through the channel capability, but only to the client's own connection; the server sets none on the connections it accepts. On Linux the options are `SO_KEEPALIVE`, `TCP_KEEPIDLE`, `TCP_KEEPINTVL`, and `TCP_KEEPCNT`. Disabling keepalive clears `SO_KEEPALIVE` without resetting the tuning values.

### Connection metrics

`client.metrics()` and its live connection share the same counter storage, retained across close and reconnect. Counters use relaxed atomics, so reading several fields is not a transactional snapshot.

Request sent, completed, failed, in-flight, bytes, reconnects, queue drops, and circuit transitions have live updates. Several counters need care:

- No latency is recorded. The reply path counts a completion without a latency sample, so `avg_latency_us()`, `min_latency_us()` and `max_latency_us()` stay 0 for ordinary traffic. `record_request_completed_with_latency` is not a latency-only hook: besides adding the sample, it increments `requests_completed` and decrements `in_flight_requests`, which the reply path has already done for that request. Calling it for a request the client completed counts the request twice. `success_rate_percent()` can then exceed 100 and let an unhealthy client pass the pool health check, the extra in-flight decrement is taken from other requests, and `avg_latency_us()` divides the sampled latencies by every completion. The API has no method that records a latency sample alone.
- `requests_timed_out` and `retry_attempts` are recorded only by the request-options coordinator; a plain future's wait timeout does not update them. `requests_timed_out` also counts requests the coordinator ended at once because submitting an attempt failed with a connection error such as `107`, which it classifies as `CONNECT_TIMEOUT`, or with `11` when the request queue rejects it, which it classifies as `REQUEST_TIMEOUT`. The coordinator counts a retry in `retry_attempts` before it checks that the backoff delay fits the remaining total budget, so a request that ends at that check has counted a retry it never sent.
- A plain future whose wait timed out stays counted in flight until its late reply arrives or the connection is torn down. In-flight requests that teardown completes with `107` leave `in_flight_requests` without being counted as failed or timed out.
- When the coordinator ends a request on a timeout or a submission error, it decrements `in_flight_requests` once more than it incremented it. The counter saturates at zero, so the extra decrement is taken from other requests still in flight on that connection. ([K44](#k44))

Pool health checks read `success_rate_percent()` and least-connections selection reads `in_flight_requests()`, so both inherit these caveats. Least-latency selection does not work without latency samples. Every client reports an average of 0, and `LEAST_LATENCY` skips only clients that have never completed a request, so it picks the first client in pool order that has completed one, or the first client when none has. All of the pool's traffic to that address then goes to that client while it stays connected and healthy. Use `ROUND_ROBIN` or `LEAST_CONNECTIONS` instead. ([K57](#k57))

### Connection callbacks

Registration appends callbacks; it does not replace earlier ones. The native bounds are `Box<dyn Fn(...) + Send + Sync>`. For example:

```rust,no_run
use srpc::client::Client;
use srpc::errors::{rpc_error_to_string, RpcError};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};

fn observe_connection(client: &Client, disconnected: Arc<AtomicBool>) {
    client.add_on_connected(Box::new(|| println!("connected")));
    client.add_on_disconnected(Box::new(move || {
        disconnected.store(true, Ordering::Release);
    }));
    client.add_on_error(Box::new(|error: RpcError, message: &str| {
        eprintln!("connection error {}: {message}", rpc_error_to_string(error));
    }));
    client.add_on_reconnecting(Box::new(|| println!("reconnecting")));
    client.add_on_reconnected(Box::new(|success| {
        println!("reconnect finished: {success}");
    }));
}
```

The manager catches unwinding panics from individual callbacks and invokes snapshots outside the registration mutex. Callback-owned state still needs the synchronization required by its Rust bounds.

A successful `Client::connect` invokes `on_connected` before it stores the new connection in the client. On a first connect, `client.connected()` is therefore false inside the callback, `client.request` returns `Err(107)`, and `set_buffering_config` and `set_on_server_restart` do nothing; on a later `connect` they reach the connection about to be replaced. Configure the connection after `connect` returns. ([K45](#k45)) A reconnect keeps the same connection, so it is already in place when `on_connected` runs.

An unexpected close, whatever its cause and including a clean close by the peer, invokes `on_error` with `RpcError::CONNECTION_RESET` and the message `channel closed`, completes pending requests with `107`, and then invokes `on_disconnected`. A connect attempt that fails to open a connection, including each such attempt of a reconnect loop, also invokes `on_error`, with `CONNECTION_REFUSED`, `NOT_CONNECTED` or `INVALID_ARGUMENT`. User close suppresses the error fan-out and, with the exceptions described under [Automatic reconnection](#automatic-reconnection), automatic reconnect, but closing a previously connected connection still invokes `on_disconnected`. Dropping a connected client can therefore trigger it too. Use an application shutdown flag before starting failover from that callback.

Reconnect callbacks announce the loop and its outcome; false covers exhaustion or cancellation. A close does not interrupt the loop's delay between attempts or a dial in progress; the loop notices the close only when that delay or dial ends. After `Client::close` or the client's drop has returned, the loop can therefore still invoke `on_reconnected(false)`, and `on_error` if that last dial fails, so check the same shutdown flag there. A successful reconnect invokes `on_connected`, replays the offline queue, and then invokes `on_reconnected(true)`. `clear_connection_callbacks()` removes registrations and waits for callbacks already in flight. Do not call it from one of those callbacks, since it would wait for itself.

Each callback runs synchronously on the thread that raises its event. With the TCP transport:

| Callback | Thread |
|---|---|
| `on_connected` after `Client::connect` | The thread calling `connect` |
| `on_error` and `on_disconnected` after an unexpected close | The client's `PollThread`. When the connection closes before the connect attempt has bound it, the thread making the attempt can run them instead |
| `on_disconnected` after `Client::close` or dropping the client | The client's `PollThread`, in the close job |
| `on_error` for a failed connect attempt | The thread making the attempt |
| `on_reconnecting`, `on_connected` and `on_reconnected` during a reconnect | The thread running the reconnect loop: a detached thread for automatic reconnect, the caller's thread for `Client::reconnect` and `try_reconnect_if_needed` |
| Server-restart callback (below) | The client's `PollThread`, while it decodes the reply |

A callback on the `PollThread` holds up every connection that thread serves. Do not block in it, never call `Client::reconnect` or `try_reconnect_if_needed` there (see "Automatic reconnection" above), and never wait there on a future whose reply the same thread has to read.

### Server-restart detection

The client compares the server instance ID on successive replies. A changed ID invokes the restart callback; the first observed ID does not.

```rust,no_run
use srpc::client::Client;

fn observe_restarts(client: &Client) {
    // Call after connect; the setter needs a live connection.
    client.set_on_server_restart(Some(Box::new(|old_id, new_id| {
        println!("server instance changed: {old_id} -> {new_id}");
    })));
}
```

`client.server_instance_id()` returns the last observed value or zero without a connection. The ID is a restart hint derived from time, process identity, and randomness. It is not a peer authentication mechanism. An application can invalidate caches or renew sessions when it changes.

With the TCP transport, the callback runs on the client's `PollThread`, inside the reader task, before the reply that carried the new ID completes its own future or callback. Unlike the connection callbacks, it is not panic-caught: a panic in it aborts the process. It must not block either. Hand session renewal to another thread, or send it with `request_async`, which does not wait.

### Error types

Request submission and replies use integer error codes. `RpcError` is a separate classification enum used by connection callbacks and helper predicates. `clientconn_map_system_error` translates selected integer errors into that vocabulary.

| Numeric band | Category | Representative variants |
|---|---|---|
| 0 | `NONE` | `OK` |
| 100–199 | `CONNECTION` | `NOT_CONNECTED`, `CONNECTION_RESET`, `CIRCUIT_OPEN` |
| 200–299 | `PROTOCOL` | `INVALID_MESSAGE`, `UNKNOWN_RPC_ID`, `MARSHALLING_ERROR` |
| 300–399 | `APPLICATION` | `RPC_FAILED`, `SERVICE_UNAVAILABLE`, `INVALID_ARGUMENT` |
| 400–499 | `TIMEOUT` | `CONNECT_TIMEOUT`, `REQUEST_TIMEOUT`, `RESPONSE_TIMEOUT` |
| 500 and above | `INTERNAL` | `UNKNOWN_ERROR`, `OUT_OF_MEMORY`, `INTERNAL_ERROR` |

The bands describe the whole enum, but the library produces few of its values. `on_error` receives only four: `CONNECTION_RESET` for an unexpected close, and `CONNECTION_REFUSED`, `NOT_CONNECTED` or `INVALID_ARGUMENT` for a failed connect attempt. `srpc::client::clientconn_map_system_error` translates integer codes as follows:

| Integer code | `RpcError` |
|---|---|
| 0 | `OK` |
| 107 | `NOT_CONNECTED` |
| 111 | `CONNECTION_REFUSED` |
| 104 | `CONNECTION_RESET` |
| 101 | `NETWORK_UNREACHABLE` |
| 113 | `HOST_UNREACHABLE` |
| 103, 32 | `CONNECTION_CLOSED` |
| 16 | `CIRCUIT_OPEN` |
| 110 | `RESPONSE_TIMEOUT` |
| 11 | `REQUEST_TIMEOUT` |
| 22 | `INVALID_ARGUMENT` |
| Any other code | `UNKNOWN_ERROR` |

Nothing in the library produces a `PROTOCOL` value. The server's own reply errors are raw errno values, `2` for an unknown RPC ID and `22` for a malformed request, and the mapper turns `2` into `UNKNOWN_ERROR`. ([K34](#k34))

The two vocabularies also give the same numbers different meanings. As an integer error code, 101 is `ENETUNREACH`, 103 `ECONNABORTED` and 104 `ECONNRESET`; as `RpcError` discriminants, 101 is `CONNECTION_REFUSED`, 103 `NETWORK_UNREACHABLE` and 104 `HOST_UNREACHABLE`. Never compare a future's error code with `RpcError::X as i32`: translate the code with `clientconn_map_system_error` and compare enums, and print an `RpcError` with `rpc_error_to_string` rather than as a number. ([K51](#k51))

The module also provides `rpc_error_to_string`, `rpc_error_category_to_string`, `get_error_category`, `is_connection_error`, `is_timeout_error`, and `is_retryable_error`. The last helper recognizes connection reset, network unreachable, host unreachable, connect/request/response timeouts, and service unavailable. The request coordinator does not consult it; its policy follows `RequestOptions` and the idempotency flag.

`TimeoutType` in `srpc::request_options` separately describes `NONE`, `CONNECT_TIMEOUT`, `REQUEST_TIMEOUT`, `RESPONSE_TIMEOUT`, and `TOTAL_TIMEOUT`. A future exposes its recorded value through `get_timeout_type()`.

Ordinary RPC failures are values, but a panic is never turned into an error reply. A truncated value or an unknown payload tag panics while decoding (Chapter 10, "Failure model"), and a failed internal verification panics through `verify_at` (Chapter 15, "An assertion reports an ownership error"). A panic that leaves a fiber body, which includes every handler registered with `reg_rpc`, aborts the process. So does a panic in any task on a `PollThread`, which with the TCP transport includes a `reg_fast_rpc` handler, the transport's decoding of requests and replies, and the client callbacks that decoding runs. The connection callbacks above and shutdown hooks (Chapter 9) catch panics; the server-restart callback and `request_async` reply callbacks do not, and neither do `FutureAttr` completion callbacks, except when the request queue rejects, evicts or expires a buffered request, or `clear_pending_requests` or `set_buffering_config` discards it.

---

## 12. Threading and synchronization

Each `PollThread` runs one OS worker thread with one Lion runtime. Its driver
task resumes fibers through the thread's `Reactor`; stackless futures spawned
on that `Reactor` and still pending after their first inline poll, and the TCP
transport's reader, writer and accept tasks, run as Lion tasks on the same
thread (Chapter 4). Starting
more fibers adds concurrent work, but it does not add CPU cores or make a
blocking system call cooperative.

### Own the worker and its handles

`PollThread::create()` returns `std::sync::Arc<PollThread>`. Several clients and
servers can share that worker. Creating another `PollThread` creates another OS
thread.

```rust,no_run
use srpc::client::Client;
use srpc::reactor::PollThread;
use srpc::server::Server;

let poll = PollThread::create();
let client = Client::create(poll.clone());
let server = Server::new(Some(poll.clone()));

// Connect clients and start services before using them.
client.close();
drop(client);
drop(server);
poll.shutdown();
```

The handle posts commands through an mpsc channel. Methods such as `add_proxy`,
`remove_fd`, `request_close`, `update_mode` and `add` enqueue work for the worker
and then wake its driver task. Returning from one of those calls does not mean
the worker has applied it. Tests that need an ordering guarantee should observe
the resulting state or arrange a completion signal.

The driver reads the channel only when something wakes it. A command sent
directly on the public `sender_` field, which is the only way to send
`PollCommand::RemoveJob`, is not seen until something else wakes the driver.
While any job is queued, the driver's one-millisecond job re-check is such a
wake, so a `RemoveJob` for a job that is still queued takes effect within about
a millisecond. To have any other direct send seen promptly, follow it with one
of the methods above, such as `add`. Each wake drains every
queued command, applies the removals that batch requested, and then starts the
ready jobs in submission order (Chapter 6).

`is_current_thread()` reports whether the caller is running on this worker while
its runtime runs: in its driver, a job, a fiber the driver resumes, or one of
its runtime's tasks. Code can use it to create state that must live on the
worker's runtime in place instead of through a job.

`shutdown()` sends the shutdown command and joins the worker. Only the first
call acts: later calls return at once, without waiting for a join another
caller has started, and dropping the last handle only calls `shutdown()`. A
first call made on the worker itself, from a job or a handler, skips the join
and returns while the worker is still running. No later call joins that worker,
and its thread is detached when the last handle drops. When the owner needs the
thread joined, make the owner's call the first one, for example by sending the
owner a message instead of calling `shutdown()` on the worker.

### Shared ownership does not imply thread safety

Rust's `Arc<T>` controls the lifetime of `T`. Sending an `Arc<T>` across a thread
also requires `T: Send + Sync`. The distinction matters because several
factories below return an `Arc` whose payload is still confined to one thread.

| Value | Ownership and access |
| --- | --- |
| `Arc<PollThread>` | Share across threads to submit worker commands. |
| `Arc<Client>` | Share across threads, including with reply callbacks. The connection slot is a mutex; staged settings and scalar fields are synchronized. |
| `Server` | Neither `Send` nor `Sync`: shutdown hooks are boxed closures without a `Send` bound, and the shutdown phase is a `Cell`. Create, start and shut it down on one thread; other threads ask that owner to stop. |
| `Arc<ClientConnection>`, `Arc<ServerConnection>` | Shared connection owners synchronize transport slots and mutable connection state. |
| `Arc<srpc::client::Future>` | Shared completion state uses mutexes and a condition variable. Its wait blocks an OS thread. |
| `Rc<Reactor>`, `Rc<Fiber>` | Owner-thread values, using `std::rc::Rc`. |
| Reactor events | Owner-thread values even where their factories return `Arc`. They contain unsynchronized fiber and event state. |
| `Arc<EventPing>` | Share across threads. A publisher on another thread pings a ticket the event's owner armed (Chapter 5). |
| `WeakServerConnection` | `std::sync::Weak<ServerConnection>`. Upgrade it before replying and handle `None` after teardown. |

Several application threads may share one client, or construct one each for
separate connections. Clients may share a poll worker, or use separate workers
if measurements justify the extra threads. Do not add an unsafe `Send` or `Sync`
implementation to move a reactor or event handle around a compiler error.

### Fibers share one thread

`Reactor::get_reactor()` returns the calling thread's `Rc<Reactor>`. Rust
`thread_local!` storage keeps different threads' reactors separate. Only this
reactor serves the thread's events, timeouts and pings, and `Fiber::create_run`,
the event factories and fiber sleeps all use it.

`get_disk_reactor()` returns a second, separate reactor on the same thread; it
does not start an I/O worker. A fiber started on it, or on a `Reactor::new()`,
that waits or sleeps is never resumed by its event or deadline (Chapter 4, "The
reactor", gives the details). ([K81](#k81))

A fiber keeps its OS thread until it explicitly suspends. The cooperative
operations include nonzero fiber sleeps, event waits and
`FiberChannel::recv_frame()` when no frame is queued and the channel has not
closed (bind the channel's callbacks with `bind_callbacks()` first; only one
fiber may receive at a time).
`srpc::fiber::this_fiber::r#yield()` also suspends, but no event, deadline or
`run_loop` pass resumes the fiber: it stays paused until code passes its handle
to the reactor's `continue_fiber` (Chapter 3). `std::thread::sleep`, ordinary
blocking I/O, a contended `std::sync::Mutex`, and `srpc::client::Future::wait()`
block the thread even inside a fiber. Chapter 3 explains why a fiber handler
therefore cannot wait cooperatively for a nested RPC; Chapter 14
covers asynchronous completion instead.

Use `Rc<Cell<T>>` or `Rc<RefCell<T>>` for application state that stays within one
reactor. Finish mutations and drop borrow guards before suspending. A second
fiber can run during the suspension and borrow the same value.

```rust
use std::cell::RefCell;
use std::rc::Rc;
use srpc::reactor::{create_sp_int_event, Fiber, Reactor};

let state = Rc::new(RefCell::new(Vec::<i32>::new()));
let event = create_sp_int_event(1);
let fiber_state = state.clone();
let fiber_event = event.clone();
let fiber = Fiber::create_run(move || {
    {
        let mut values = fiber_state.borrow_mut();
        values.push(1);
    }
    fiber_event.wait();
    fiber_state.borrow_mut().push(2);
});

assert_eq!(&*state.borrow(), &[1]);
event.set(1);
Reactor::get_reactor().run_loop(false, true);
assert!(fiber.finished());
assert_eq!(&*state.borrow(), &[1, 2]);
```

An `Arc<Mutex<T>>` can share application data across threads, but its guard must
also end before a fiber suspension or an `.await`. In particular, holding the
mutex while yielding and then trying to lock it from another fiber on that
thread can stop the scheduler that would release the first guard.

### Services use shared dispatch

The native Rust trait is `Service: Send + Sync`. Registration uses `&mut self`,
and `__dispatch__` uses `&self`. `Server::start()` publishes an
`Arc<RpcServiceContext>` containing immutable routing tables and
`Vec<Box<dyn Service>>`. Dispatch does not hold a `RefCell` borrow over an entire
handler.

Keep request-local changes in local variables. Use atomics or short mutex
sections for shared service state. A fiber handler can suspend while another
request enters the same service, so a service-wide exclusive borrow would be
the wrong ownership model even on one poll thread.

With the TCP transport, `reg_fast_rpc` dispatches inline on the poll worker;
`reg_rpc` dispatches through a fiber on that same worker. A stackless task also
runs there, including the synchronous work in every poll. The in-memory
transport delivers frames synchronously on the sending thread, so tests using
it must not assume that callbacks always run on a poll worker. A `reg_rpc`
handler reached that way is a fiber on the sending thread's reactor. If it
suspends, it resumes only when that thread drains its reactor, as a
`PollThread` driver does, or as `Reactor::get_reactor().run_loop(false, true)`
does on a plain thread. A sender blocked in `Future::wait` cannot drain it, so
the wait ends at its timeout unless another thread fails the request first, for
example by closing the client or the connection.

On a poll thread, a panic that escapes a request handler, a job's `Work()` or a
stackless task aborts the process. It does not fail just the one request.

### Cross-thread completion and shutdown

A standard Rust `Waker` for a stackless task may cross threads. On a thread with
no `PollThread`, waking submits a ticket through the reactor's synchronized
queue; on a `PollThread`, it pushes the task onto the thread's Lion runtime's
cross-thread queue and wakes that thread through the epoll backend's eventfd.
Either way the owning thread polls the task; the waker does not transfer the
reactor or execute the future on the waking thread. Reactor teardown closes wake
admission, and `PollThread` shutdown drops the tasks left on its runtime; later
wakes run nothing.

The worker's last turn still applies every command it drains along with the
shutdown command and starts the jobs that are ready; jobs whose `Ready()` is
still false are dropped without running. A stackless task still pending at
shutdown never runs its completion callback. The callback and its captures are
destroyed on the worker, the drop is counted in
`stackless_cancel_report::<()>().teardown_tasks`, and it is logged at ERROR. A
thread waiting for such a callback needs a cancellation-safe capture, such as a
`Sender` whose drop ends the waiting `recv`, or a timeout. A fiber still
suspended at shutdown is never resumed (Chapter 3 describes what happens to its
stack), and such fibers are not counted in `teardown_tasks`. ([K101](#k101))

Use an ordinary channel to ask the server's owner to stop. `Server::do_shutdown`
and `wait_for_shutdown` use a mutex and a condition variable, but because
`Server` is neither `Send` nor `Sync`, safe Rust calls both on the owner thread:
`wait_for_shutdown` returns only if `do_shutdown` or `graceful_shutdown` has
already run there, and otherwise blocks forever (Chapter 9). Lifecycle methods
such as `stop_accepting` and `graceful_shutdown` require the owning mutable
handle.

```rust,no_run
use std::sync::{mpsc::Receiver, Arc};
use srpc::reactor::PollThread;
use srpc::server::Server;

fn stop_on_command(mut server: Server, commands: Receiver<()>, poll: Arc<PollThread>) {
    // Call this on the server's owner thread, outside the poll worker.
    let _ = commands.recv();
    server.graceful_shutdown(1_000);
    drop(server);
    poll.shutdown();
}
```

Close any clients, and shut down and drop any servers, that use the worker
before its final shutdown, as the example does for its server.
`Client::close` fails the connection's pending requests at once, on the calling
thread, but it closes the channel and reports the disconnect in a job it posts
to the worker, and a stopped worker never runs that job. Shutting a
`PollThread` down does not close the TCP connections it serves: their
`on_closed` does not fire, and no task reads their replies, so a pending request
ends at its wait's timeout, or when the client or its connection is closed or
the client is dropped, which fails it with error 107. A `request_async`
callback has no timeout, so it waits for that close. Signal handlers must not
invoke mutex-taking sRPC shutdown methods.

### Choose a Rust synchronization type

For your own code, prefer `std::sync::Mutex`, atomics and channels. sRPC also
exposes `srpc::threading::SpinLock`, with bare `lock()` and `unlock()` methods
and no guard. Under contention, `lock()` first spins with `cpu_pause()` for up to
1,000 iterations while the lock is held, which burns CPU on the calling thread
(possibly the poll worker); after that it sleeps the OS thread for 50
microseconds between attempts. `unlock()` does not check which thread holds the
lock. It is unsuitable for waiting on another fiber and easy to leave locked if
control exits early. The pthread wrappers exist for native callers with valid
pthread storage; use Rust synchronization for native Rust services.

The maintained tests exercise these boundaries in
[reactor_multithread_rust.rs](../tests/reactor_multithread_rust.rs),
[rpc_runtime_rust.rs](../tests/rpc_runtime_rust.rs),
[server_concurrency_rust.rs](../tests/server_concurrency_rust.rs),
[stackless_wake_pollthread_rust.rs](../tests/stackless_wake_pollthread_rust.rs),
[pollthread_lion_rust.rs](../tests/pollthread_lion_rust.rs) (driver wakes, job
order and shutdown),
[lion_foreign_wake_rust.rs](../tests/lion_foreign_wake_rust.rs),
[client_shared_handle_rust.rs](../tests/client_shared_handle_rust.rs),
[job_identity_rust.rs](../tests/job_identity_rust.rs),
[server_lifecycle_rust.rs](../tests/server_lifecycle_rust.rs) and
[threading_rust.rs](../tests/threading_rust.rs).

---

## 13. Performance tuning

Measure a release build on the deployment workload. The checked-in `bench/`
package holds two Rust benchmarks: a codec harness that times leaf codecs, and
`rpc_echo`, which times one fast-handler RPC over loopback TCP. Neither
measures fiber, deferred or stackless dispatch, retries, or scaling across
connections or poll threads. The C++ `rpcbench` target, described in the C++
companion, covers the dispatch modes.

### Run the Rust microbenchmark

From the repository root:

```sh
cargo run --release --manifest-path bench/Cargo.toml
# Equivalent helper for the current tree:
scripts/run_microbench.sh
```

[bench/Cargo.toml](../bench/Cargo.toml) defines a separate workspace with
`opt-level = 3`, LTO, one code-generation unit and debug information. It depends
on the actual `srpc` crate. A bare `cargo run` runs the package's default
binary, the codec harness `srpc-bench`. It measures
`frame_codec_write_header` and the sparse integer encode/decode functions by
encoded length. `cargo test --workspace --all-targets` excludes this package.

The codec harness's source defines four clock/sleep replacement symbols that
none of the measured codec operations needs. The comment beside them says the native
kernels are never linked, but sRPC's `build.rs` links its native kernel
archive, which also defines all four symbols, into every binary that depends
on `srpc`, so the stubs are unnecessary and their comment is stale ([K155](#k155)).
Treat `srpc-bench` output as codec timing only, never as evidence about the
native runtime, timers or fibers. The `rpc_echo` binary does not carry these
stubs.

`scripts/run_microbench.sh` also has a comparison mode:

```sh
scripts/run_microbench.sh --compare <commit-a> <commit-b>
```

It extracts each revision with `git archive` (plus, for a revision from before
Lion became a Cargo git dependency, Lion at the commit its `third-party/lion`
submodule records, from a cached clone of Lion's repository), replaces the
revision's own `bench/` with the
current one, and alternates runs. Before building each side it checks that the
copied benchmark files match the current `bench/` and prints their digest. It
takes exactly two revisions, builds only the codec harness, and runs each build
twice. Compare builds run Cargo with `--offline`, unlike the plain mode. Warm
the caches first with network access: run `cargo fetch --locked` at the root and
`cargo fetch --locked --manifest-path bench/Cargo.toml`, because
`bench/Cargo.lock` resolves a crate version that the root lockfile does not. A
compared revision that takes Lion as a Cargo git dependency also needs its Lion
commit already in Cargo's git cache. Keep the compiler, optimization settings
and machine load consistent; report the spread across runs with the difference.

### Run the RPC echo benchmark

[rpc_echo.rs](../bench/src/bin/rpc_echo.rs) needs no C++ build. It starts a
`Server` and a `Client` on two `PollThread`s in one process, registers one
handler with `reg_fast_rpc`, and echoes an `i64` over loopback TCP through
`Client::request` and the reply future's `wait`. The measured path includes
inline dispatch in the server's TCP reader task, the wake paths of both poll
threads, and the write-through cork.

```sh
scripts/run_rpc_echo_bench.sh                                  # current tree
scripts/run_rpc_echo_bench.sh --compare <commit-a> <commit-b>  # alternating
```

Each run makes two measurements, each on a fresh server and client, and prints
one `RPC_ECHO` line. `qps` counts completed replies per second with
`RPC_ECHO_WINDOW` requests (default 64) kept in flight from one thread for
`RPC_ECHO_SECONDS` (default 3), and `cpu_us_per_req` is the whole process's
user plus system CPU time per completed request over that phase. `p50_us`,
`p90_us` and `p99_us` are round trips with one request in flight, over
`RPC_ECHO_LATENCY_N` requests (default 5000) after a short warm-up. The script
runs the binary `RPC_ECHO_TRIALS` times (default 5).

Compare mode accepts two or more revisions. It builds each one from
`git archive` with the current `bench/` in its place, supplying Lion the same
way as the codec compare mode. Each revision must provide the public API that
the current `rpc_echo.rs` calls. The script then alternates the runs and prints
the minimum, median and maximum of throughput, CPU per request, p50 and p99 for
each build. Unlike the codec helper, this script builds with `--offline` in
both modes, and it does not check a digest of the copied harness. Read the
spread across trials, not the best number.

Chapter 12 of the C++ companion gives the most recent recorded `rpcbench` and
`rpc_echo` results, from the Lion migration, and preserves historical throughput
tables recorded from 2026-08-29 to 2026-09-02. The historical Rust TCP results
used an external driver absent from this checkout, not `rpc_echo`, and predate
runtime and ownership repairs. None of these recorded figures is a measurement
of the current tree.

### Build the application for measurement

Run Cargo from your application package:

```sh
cargo build --release
```

Cargo takes profile settings from the workspace root. Put application profile
changes in that manifest, measure them, and record them with results. sRPC's
[build.rs](../build.rs) separately compiles its C and assembly kernels with
`-O2`, debug information and `-DREUSE_FIBER`; a Rust release profile does not
change those native flags.

The native runtime requires Linux on x86_64 or aarch64, a C compiler and an
archiver. sRPC's `build.rs` takes them from the `CC` and `AR` environment
variables, defaulting to `cc` and `ar`, and passes a fixed flag list with no
`--target`. It ignores `CFLAGS` and target-prefixed variables such as
`CC_<target>`, so a cross build works only when `CC` itself names the cross
compiler. A Rust build does not need generated C++ modules.

### Dispatch determines scheduler cost

Register a short, nonblocking handler with `Server::reg_fast_rpc` to avoid a
fiber dispatch. Use `Server::reg_rpc` when the handler needs stackful
suspension through sRPC's fiber APIs. The server's TCP reader task starts a
`reg_rpc` handler's fiber inside its own poll and runs it until it first
suspends or finishes. Each such start also requests a turn of the poll
thread's driver, even when the fiber made nothing ready; starts made before
that turn begins share it. A new fiber maps a fixed 1 MiB stack
(`kDefaultStackBytes`; nothing changes the size) and a guard page. Both
checked-in builds, Cargo's `build.rs` and CMake, enable fiber reuse so
finished stacks can serve later handlers. The pool of recycled fibers is never
trimmed while the thread's reactor lives: a poll thread keeps as many fiber
stacks mapped as its peak number of fibers alive at once ([K86](#k86)). The
reactor's `n_idle_fibers_` counter (Chapter 3) shows the pool's size.

Ordinary blocking I/O still blocks the worker under either registration.
Offload that work to an application-managed thread, and choose the completion
path by what waits for the result:

- A stackless task (`reactor_spawn_stackless_task_with_result`, Chapter 3) can
  be woken from any thread through a clone of its standard `Waker`; its next
  poll, on its own thread, picks up the result.
- A `reg_rpc` fiber has no `Waker`. Have it wait on an `IntEvent` whose
  predicate reads state the worker publishes. The worker publishes that state,
  then calls `event_ping` on an `EventPing` ticket the fiber armed with that
  event (Chapter 5, "Which events the loop tests"). sRPC events are not
  `Send`, so the worker cannot call the event's `set` itself; the ping is what
  brings the owner thread to test the event.
- Never block a handler on a standard channel's `recv` or on an RPC future's
  `wait`; either one holds the poll thread (Chapter 14).

The stackless reactor API removes the dedicated stack, but each future poll
still has to return promptly. `.await` yields only when the awaited future
returns `Pending`.

### Pick the client path for the workload

| Method | Main cost and behavior |
| --- | --- |
| `request(rpc_id, &FutureAttr::default(), writer)` | Allocates an `Arc<Future>`, tracks it in a mutex-protected map, and serializes a request buffer. The reply removes the map entry. |
| `request_async(rpc_id, writer, callback)` | Uses a preallocated table of 16,384 callback slots and a request buffer. It has no future object and no reply timeout. |
| `request_with_options(rpc_id, &options, writer)` | Serializes replay bytes and starts a detached OS thread per call to coordinate attempts and waits. |

A `request` future whose wait times out stays in the pending map, and in the
connection's in-flight count, until a late reply or a disconnect removes it.
Native Rust code cannot remove it sooner: `handle_free` takes the transaction
id, and `Future` does not expose it ([K47](#k47)).

`request_async` still expects a reply. Keep its callback short, and copy reply
bytes before retaining them beyond the callback. Every connection allocates the
slot table when it is created, whether or not `request_async` is ever used, and
every reply, including a reply to `request`, locks the whole table before the
pending-map lookup. A colliding slot returns `Err(16)`, as does a circuit
breaker that rejects the request. Slots remain occupied until a reply, failed
dispatch or disconnect drain; there is no timeout setting to tune. The reply
lookup uses the slot index without checking the full xid. Chapter 14 explains
the consequences.

Use `request_with_options` only for requests that need its retry policy. A
detached thread per request can dominate a high-rate workload. The coordinator
retries an idempotent request only when an attempt's wait times out; a
completed attempt, including one that a disconnect fails, and a submission
failure both end the sequence (Chapter 14, "Retrying asserts application
behavior") ([K40](#k40)). If only the wait needs to be longer, set options
on an ordinary request future and use `wait_with_options`; the retry
coordinator is unnecessary for that case.

### Worker count and transport limits

One `PollThread` has one worker. More clients sharing it add connections, not
worker parallelism. To use more cores, distribute independent clients and
servers across multiple poll threads and measure the result. There is no
worker-count field inside `PollThread`. With the default TCP transport, a
`Server` serves every connection it accepts, and runs all of their handlers, on
its one `PollThread`: the one passed to `Server::new`, or one it creates. The
default TCP listener is bound without `SO_REUSEPORT`, so two servers cannot
listen on the same address and port. To spread a service over cores, run several `Server`
instances, each with its own `PollThread` and port, and spread the clients
across them.

The 64 MiB frame bound detects impossible or corrupted lengths. Raising it
does not improve throughput. The TCP outbound buffer has a 4 MiB default
high-water mark. The check runs before a frame is appended: a send fails while
the queued bytes are at or above the mark, and a send below it is accepted
whatever its size up to the frame bound, so the queue can exceed the mark by
one frame. Every
public client request method maps that refusal to `EIO`, code 5. Nothing
signals when the queue drains, so a refused sender can only try again later.
`ClientConnection::request_with_admission` does that from a fiber, retrying the
encoded frame for up to a caller-given timeout, but it is private in native
Rust (Chapter 8).
`TcpConnection::set_outbound_high_water` takes `&mut self` and is not part of
the channel trait. The connections that
`Client::connect` creates and that a `Server` accepts are shared behind an
`Arc` before their transport tasks start, so their limit cannot be changed ([K25](#k25)).

The same limit applies to server replies: the server drops a refused reply
without a trace, so the caller's wait times out, and a `request_async`
callback is not called for that reply and its slot stays occupied (Chapter 7,
"kMaxFramePayloadSize, and why it exists") ([K25](#k25)).

Each reader poll performs at most 16 reads into the per-thread 64 KiB receive
scratch buffer, and each writer poll at most 16 drains, before the task wakes
itself and yields to the other tasks on its poll thread. The 64 MiB, 4 MiB and
64 KiB values are transport implementation details, not interchangeable
request-size settings. A send from another thread can write straight through an
idle connection (Chapter 6, "Handing output to the poll thread"); the idle
interval, `kTcpWriteThroughIdleUs` (20 microseconds), is a compile-time
constant. sRPC's connect and accept paths do not set `TCP_NODELAY`, so Nagle's
algorithm stays enabled on every sRPC TCP connection, and the kernel can hold a
small frame while earlier bytes are unacknowledged. The cork is sRPC's own
batching, applied in addition to Nagle's ([K6](#k6)).

`ClientPool` selection with `LEAST_CONNECTIONS` reads each client's in-flight
count, which still includes requests whose waits timed out (see the client
paths above). `LEAST_LATENCY` needs recorded latency samples, and the reply path
records none, so every client that has completed a request reports an average
latency of 0. That selection therefore picks, among the pool's clients for an
address, the first that has completed any request, or the first client when
none has, and sends all traffic for that address to it while it stays
connected and healthy ([K57](#k57)). Recording samples with
`ConnectionMetrics::record_request_completed_with_latency` is not a clean
workaround: that call also counts a completion and releases an in-flight count,
so calling it for each reply counts the reply twice, and a client with
completions but no samples still reports 0 and is chosen over every sampled
client. Use
`ROUND_ROBIN` or `LEAST_CONNECTIONS`. Heartbeat configuration also needs care:
the protocol exists, but the client has no scheduled heartbeat tick. Inspect
counters and the implemented policy before attributing a performance result to
one of these settings.

---

## 14. Pitfalls and best practices

The most expensive mistakes usually involve a wait that blocks the poll
worker, an option applied at the wrong time, or ownership that outlives the
bytes it references.

### The RPC future blocks an OS thread

`srpc::client::Future` is not a standard Rust `Future` and cannot be awaited.
It also differs from `srpc::future::FiberFuture`, which uses reactor events.
Its `wait`, `get_error_code` and `get_reply` methods use a condition variable.
Calling one on the poll worker prevents that worker from receiving the reply
until the wait finishes.

The ordinary wait budget is one second per blocking wait. It does not start
when the request is created. A future can remain pending longer than a second
before anybody waits on it, and an already ready future returns immediately.
After a wait times out, the future records error 110 and
`TimeoutType::RESPONSE_TIMEOUT`, and it never becomes ready: every later wait
returns at once. The error code is not final. A late reply replaces 110 with
the server's code and can fill the reply buffer, and a connection close
replaces it with 107. For a future returned by `request`, detect a timeout
from a false `wait_with_options()` or from `ready()`, not from
`get_error_code()`. `get_reply()` returns the buffer
even after a timeout, empty or filled by a late reply, so decode it only
after a successful wait. ([K42](#k42))

A timed-out request also keeps its entry in the connection's pending table
until a reply or a close removes it. `Client::handle_free(xid)` would release
it sooner, but code outside the crate cannot read a future's transaction ID
(Chapter 8, "The one-second wall"). ([K47](#k47))

For a longer wait on an ordinary request, use the public options API before
calling any default blocking getter:

```rust,no_run
use srpc::client::{Client, FutureAttr};
use srpc::request_options::RequestOptions;

fn call_with_budget(client: &Client, rpc_id: i32) -> Result<(), i32> {
    let future = client.request(rpc_id, &FutureAttr::default(), |_| {})?;
    let mut options = RequestOptions::defaults();
    options.timeout_ms = 5_000;
    future.set_options(&options);
    if !future.wait_with_options() {
        return Err(110);
    }
    match future.get_error_code() {
        0 => Ok(()),
        error => Err(error),
    }
}
```

A zero `timeout_ms` makes `wait_with_options()` fall back to the one-second
wait. It does not mean an unlimited wait. `RequestOptions::no_timeout()` sets
exactly that zero, so despite its name it also gives the one-second wait. The
`timed_wait` method is private in Rust. Changing a wait budget does not cancel
work already running on the server.

`request_with_options` adds a separate complication. Its returned coordinator
future starts with `timeout_ms = 0`; the input options configure attempts.
Set a nonzero budget on the returned future as well if the caller needs to
wait longer than one second for the whole retry sequence. See Chapter 8,
"Timeouts and retries", and [client_retry_rust.rs](../tests/client_retry_rust.rs).

### A fiber does not make blocking code cooperative

`reg_fast_rpc` handlers run inline on the TCP poll thread.
`reg_rpc` handlers run in fibers on that same thread. Fiber sleep and event
wait can suspend a fiber; `std::thread::sleep`, a blocking database client,
and an RPC future's `wait` cannot. Changing registration alone does not fix
those calls. Arrange asynchronous completion or offload blocking work
(Chapter 13, "Dispatch determines scheduler cost").

The same rule applies to stackless Rust futures. Every poll, including work
before the first `.await`, must return promptly. Completion callbacks also
run synchronously on the thread delivering completion, so move expensive
processing out of the callback.

A panic does not stay inside one request. On a PollThread, a panic in a fast
handler, a fiber handler, a stackless task or a `request_async` reply callback
aborts the whole process: every task poll on that thread runs under a guard
that aborts if the poll unwinds, and a fiber body cannot unwind out of its
`extern "C"` entry. That includes the panic that built-in decoding raises for
a truncated value. `BinaryReadArchive::failed()` reports only invalid UTF-8,
not truncation, so wrap code that may panic, including decoding of untrusted
bytes, in `std::panic::catch_unwind`. That covers only your own code: the
server decodes a request's transaction ID, and the client a reply's header,
in the TCP reader task before any handler or callback runs, so a peer that
sends a truncated one still aborts the process. Use the TCP transport only
between trusted peers (Chapter 10).

### Configure buffering after connecting

Keepalive, heartbeat, circuit breaker and reconnect policy have staged client
settings, which every `connect` applies to the connection it creates. Set a
custom channel factory before connecting to select a transport. Each
`connect` consumes the staged factory, so stage it again before a later
`connect` that should use the same transport. `set_buffering_config` and
`set_on_server_restart` have no staged copy. Each silently does nothing when
no connection exists, and each applies only to the current connection. Every
successful `Client::connect` builds a new connection with default buffering
and no restart callback, so call both again after each `connect`;
`reconnect()` keeps the existing connection and its settings. ([K58](#k58))

```rust,no_run
use std::ffi::CString;
use srpc::client::{BufferingConfig, Client};

fn connect_without_buffering(client: &Client) -> Result<(), i32> {
    let address = CString::new("127.0.0.1:8848").unwrap();
    let error = client.connect(address.as_ptr().cast(), true);
    if error != 0 {
        return Err(error);
    }
    client.set_buffering_config(&BufferingConfig::disabled());
    Ok(())
}
```

The defaults otherwise enable an offline queue of up to 1,000 requests with
a 30-second TTL. The queue serves only `request` and `request_with_options`,
and only on a connection that existed and then dropped: before the first
successful `connect` all three request calls fail with 107, and
`request_async` also fails whenever the connection is down, with 107, or
with 16 when an enabled circuit breaker rejects it first. A
successful request submission can mean the request was queued while
disconnected. It does not establish server delivery.

The reverse holds too: a wait timeout does not remove a queued request. If
the connection recovers within the TTL, replay sends the request even though
its caller already saw 110, so for a queued request 110 does not mean the
server never ran it. A `request_with_options` call whose attempts time out
while disconnected queues one copy per attempt, and replay sends every copy
that has not expired. For a non-idempotent operation, disable buffering,
select `DisconnectBehavior::FAIL_FAST`, or set `default_ttl_ms` shorter than
the caller's wait. ([K56](#k56))

### Retrying asserts application behavior

Retries require both `max_retries > 0` and `idempotent = true`. The coordinator
sets the effective retry count to zero when `idempotent` is false. Only an
attempt whose wait does not complete within its attempt timeout is retried. Any
reply ends the sequence with that reply's code, whether it is 0, an
application error or a transport code the server sent back, and so does the
107 that a connection close gives an in-flight attempt. An error returned
when submitting an attempt, such as 16 from an open circuit breaker, ends it
at once. ([K40](#k40)) Every attempt replays the same encoded argument bytes, and
a timed-out attempt is abandoned, not cancelled. If the server was slow or its
reply was lost, the operation can execute once per attempt. Only enable
retries when the service can tolerate that repetition.

The circuit breaker counts only the transport error integers 32, 101, 103,
104, 107, 110, 111 and 113 as failures, and only 0 as a success. A service
returning one of those as an application error feeds the same failure
accounting. Choose application codes outside that set. A local wait timeout
does not record a circuit-breaker failure. A reply that arrives later and
still finds its future records its own code. The retry coordinator records
a sequence that ends in a timeout, and each retry, only in the connection
metrics. The breaker sees those codes only in a reply and in a `107` that
refuses a request at submission. The `107` that a connection close gives
pending requests, a failed reconnect dial and a request parked in the offline
queue are not counted, so with the default buffering, future-based traffic to
a crashed server opens the circuit only through requests that race the close,
and a server that accepts connections but never replies does not open it.

Once the breaker is enabled (it is disabled by default), an unrecorded
outcome can wedge it. In `HALF_OPEN` it admits one probe and rejects every
other request with 16 until an outcome is recorded. Nothing is
recorded when the probe times out and no reply reaches its future (a retry
coordinator discards its timed-out attempts, so their late replies count for
nothing), when the reply carries an error outside the set above, when a
connection close fails the probe with 107, when sending it fails with 5, or
when it waits in the offline queue and expires there. The breaker then
rejects every request on that connection with 16, also after a successful
reconnect, until `set_circuit_breaker` resets it, a new `Client::connect`
replaces the connection, or a late reply carrying 0 or one of those codes
still finds the future or callback of a request admitted earlier. ([K55](#k55))

### Events need an owner and a running reactor

Create an event on its reactor's thread, wait from a fiber on that thread,
and create a fresh event for each wait cycle. The ordinary event stores one
waiting fiber; it is not a broadcast channel. A completed event returns
immediately on reuse. A wait that actually suspends requires a running fiber;
an already ready event can return without suspension.

`Fiber::create_run` runs the closure immediately until its first suspension.
On a thread without a PollThread it then drains the current thread's reactor
once with `run_loop(false, true)` before it returns. Other ready fibers,
expired timers and stackless tasks can therefore run inside the call, so do
not hold a `RefCell` borrow across it. On a PollThread, `create_run` does not
drain: it returns once the closure first suspends or finishes and leaves other
ready work to the driver. The poll worker drives subsequent reactor work for
TCP services. On a PollThread every `run_loop` call on the thread's own
reactor, whatever its first argument, runs one pass and returns, and the
driver serves the work that remains. A standalone fiber program must call
`Reactor::run_loop(false, true)` to resume ready fibers and check timers.
`run_loop(true, ...)` busy-loops only while the reactor's `looping_` flag
stays set; it is not a blocking run-until-shutdown API. Every `run_loop` call
stores its first argument in that flag, so on a thread without a PollThread
the nested `run_loop(false, true)` inside any `Fiber::create_run` clears it:
once code that the loop runs starts a fiber with `create_run`, the loop
returns at its next idle pass. Drive a standalone program with your own loop
around `run_loop(false, true)`. ([K85](#k85))

Fiber sleep helpers take the unit in their name. Event `wait_timeout` takes
microseconds, and a zero timeout there means an indefinite wait.
`this_fiber::sleep_us(0)` returns without yielding. A nonzero fiber sleep
outside a fiber cannot suspend and fails an assertion.

`this_fiber::r#yield()` is not a cooperative reschedule. It parks the fiber
until code holding its `Rc<Fiber>` calls `Reactor::continue_fiber`;
`run_loop` resumes only fibers whose events became ready or timed out
(Chapter 3). The server discards the handle of an RPC handler's fiber, so a
handler that calls `r#yield()` never resumes and never replies. To let other
work run and resume automatically, use a short fiber sleep such as
`this_fiber::sleep_us(1)` or wait on an event.

### Keep request and reply storage alive

`Service::__dispatch__` receives an owned `Box<Request>` and a weak connection
handle. Configure services before registering them and use synchronized
state through the shared `&self` dispatch receiver. Do not retain an archive
or raw byte view after its request, reply guard or callback storage ends.
Upgrade weak connections and accept that teardown can make them expire.

`Future::get_reply()` returns a mutex guard. Release it after decoding; holding
it while requesting another reply guard from the same future can deadlock.
`FutureAttr`'s callback field and its callback-taking constructor are private
in Rust, as is
`Future::add_completion_callback`. The public callback entry point is
`Client::request_async`.

### Callback requests have no expiry timer

`request_async` uses a fixed table indexed by `xid % 16384`. An occupied slot
causes immediate `Err(16)`. An unanswered request can retain its slot until
the connection closes. Callback reply lookup does not check the complete
xid, so a reply with a different xid but the same slot index can consume a
callback. This includes mixing callback and ordinary requests whose xids
collide modulo the table size. Use the ordinary future path when you need
wait budgets, and do not interpret a callback's invocation as proof that the
slot table checked the request identity.

### Keep the native boundary explicit

Cargo compiles real C and assembly kernels. The supported targets are Linux
x86_64 and aarch64. This is not a pure Rust, portable socket implementation.
An `unsafe` address or frame operation still needs the lifetime and pointer
conditions in its source documentation, even when the rest of a service is
safe Rust. Generated C++ ownership and ABI checks belong to the companion
book; they do not replace these Rust contracts.

`Server::start` and `Client::connect` take the address as `*const i8`, while
`CStr::as_ptr()` returns `*const core::ffi::c_char`, which is `*const u8` on
aarch64 Linux.
Write `address.as_ptr().cast()`, as the buffering example above does, so the
call compiles on both targets. ([K28](#k28)) `Server::start` is an `unsafe fn` that
states its pointer contract. `Client::connect` reads the same kind of
NUL-terminated string but is not marked `unsafe`, so the compiler does not
remind you to keep that string alive for the whole call. ([K39](#k39))

On aarch64 the fiber context switch saves the general-purpose callee-saved
registers but not d8-d15, which AAPCS64 also makes callee-saved. A
floating-point value that compiled code keeps in one of those registers
across a fiber suspension, such as an event wait or a fiber sleep, can come
back holding another context's value. On both targets the floating-point
control state, such as the rounding mode, is shared by every fiber on a
thread rather than saved per fiber. ([K79](#k79))

---

## 15. Troubleshooting

Start with the return value and the thread that made the call. Then inspect
the log and reproduce the failure with the maintained Rust test closest to
the affected component.

### Read the log

The process-wide logger defaults to DEBUG. Set its maximum enabled severity
in code:

```rust
use srpc::logging::Log;
Log::set_level(Log::INFO);
```

Levels are FATAL 0, ERROR 1, WARN 2, INFO 3 and DEBUG 4. A line is written
when its level is at or below the configured one. `set_level` accepts any
integer, so `Log::set_level(-1)` silences all five levels, FATAL included. A
FATAL line is only a line: writing it does not abort the process. The logger
writes to stdout and flushes each line. It does not read a log-level environment
variable. A typical line looks like this:

```text
W [<unknown>:0] 2026-08-29 14:03:11.482 | srpc::ServerConnection: no handler for rpc_id = 271861483 (channel-mode dispatch)
```

`<unknown>:0` means the caller supplied no source location. Every line the
library itself writes does this. Native Rust calls use
`srpc::logging::log_line` with a preformatted `&str`. Its parameters are the
level, the line number, the file pointer and the message, in that order:

```rust
use srpc::logging::{log_line, Log};

let key = 42;
let message = format!("cache miss for key {key}");
// SAFETY: a null file pointer is allowed; the line prints `<unknown>:0`.
unsafe { log_line(Log::WARN, 0, core::ptr::null(), &message) };
```

The function is unsafe because a non-null file pointer must reference a valid
NUL-terminated string for the duration of the call. The parameter is
`*const i8`, so pass a `CStr` or `CString` as `.as_ptr().cast()`, which
type-checks on both x86_64 and aarch64 Linux. A level above DEBUG (4) fails a
`verify_at` check and panics, whatever level is configured. A negative level
is accepted, and its line carries the tag `?`.

sRPC's own code reads one diagnostic environment variable,
`MAKO_ASYNC_PROFILE`, once per process. When it is set to a non-empty value
that does not start with `0`, the Reactor's own stackless-task executor, which
`run_loop` drains, writes an INFO line whose message begins `[async-prof]`, with its
process-wide registration, poll and enqueue counters, at most once a second on
each thread that drains it. Stackless tasks that a PollThread hands to Lion are
not counted. The variable does not change the log level, so these lines appear
only while the configured level is INFO (3) or higher.

### Interpret error codes at the operation that returned them

| Code | Meaning and likely origin |
| --- | --- |
| 2, `ENOENT` | The server has no registered handler for the rpc id. |
| 5, `EIO` | The outbound channel refused a frame, including a full outbound buffer or an oversized frame. |
| 11, `EAGAIN` | Offline buffering refused or evicted a request. With drop-oldest policy, this error can reach an earlier request. |
| 16, `EBUSY` | Circuit-breaker admission failed, a callback slot is occupied, or a reconnect already owns the operation. |
| 22, `EINVAL` | Invalid address, argument or state (such as `ServerConnection::run_async(None)`); a connect to an address that does not parse or for which `connect(2)` reports the host or network unreachable or the address not available; a request whose xid decoded but which has fewer than four bytes left for the rpc id; or a handler that called `reject_malformed_request`, for example after a length check found its arguments short or `failed()` reported a bad argument. The library's decoders set `failed()` only for a string that is not valid UTF-8. |
| 103, `ECONNABORTED` | `set_buffering_config` was called while the offline queue held requests; each queued request fails with 103. |
| 107, `ENOTCONN` | No usable connection, a connect whose channel factory failed for a reason other than refusal or a bad or unreachable address (a connect timeout, for example), or a disconnect that invalidated pending work. |
| 110, `ETIMEDOUT` | A future wait, retry budget or queued request TTL expired. |
| 111, `ECONNREFUSED` | A connect or reconnect was refused, including a TCP connect that reached its own local port (self-connect). |
| 125, `ECANCELED` | A reconnect attempt was aborted, or a connect or reconnect lost its new channel before completing: the channel was already closed when it was bound, or the binding was replaced or closed first. |

These integers share one space with application replies, because a handler
can reply with any error code. The library never returns 32 (`EPIPE`), 101
(`ENETUNREACH`), 104 (`ECONNRESET`) or 113 (`EHOSTUNREACH`) itself, so a
caller that sees one of these four received it from a server, or passed it to
`clear_pending_requests`, which fails each request in the offline queue with
the code it is given. TCP folds a
broken pipe or reset into a closed connection, which fails pending work with
107, reports a `connect(2)` that fails with an unreachable host or network as
22, and reports a connect still pending when the TCP factory's connect timeout
(5000 ms by default) expires as 107. Callbacks registered
with `Client::add_on_error` receive `RpcError` values, not errno integers: a
dropped connection arrives there as `RpcError::CONNECTION_RESET`, and a refused
connect as `RpcError::CONNECTION_REFUSED`, whose value 101 is unrelated to
errno 101.

Error 110 alone does not identify which timer expired.
`Future::get_timeout_type` narrows it:

- `RESPONSE_TIMEOUT`: a wait on the future ran out. That is a blocking
  getter's one-second default cap, a `wait_with_options` budget, or the wait
  of the last permitted attempt of a `request_with_options` future, also when
  the total budget ran out during that wait. The type does not distinguish
  the default cap from a configured budget.
- `TOTAL_TIMEOUT`: the total budget of a `request_with_options` call was
  exhausted before an attempt, or a backoff would reach its end.
- `NONE`: the offline queue's TTL expired, which makes the future ready with
  110 rather than timing it out, or the server itself replied 110.

A `request_with_options` future whose attempt could not be submitted carries
the submission's own code instead of 110: 107 with `CONNECT_TIMEOUT`, 11 with
`REQUEST_TIMEOUT`, and 16 or 5 with `NONE`. A future whose timeout type is
not `NONE` is marked timed out and never becomes `ready()`, even after the
coordinator has finished; chapter 8 lists every outcome. Compare the elapsed
time with the configured request budgets and buffering TTL where applicable.

### Diagnose client symptoms

| Symptom | Check |
| --- | --- |
| A wait returns after about a second | A default blocking getter or a zero-budget `wait_with_options` used the ordinary wait cap. Set a nonzero budget before waiting. |
| The first request returns 107 | `connect` failed; check its return value (111 refused, 22 bad or unreachable address, 125 when the new channel was lost before the connect completed, 107 for other failures). A failed connect writes no ERROR line and does not log the channel's reason. Register a callback with `Client::add_on_error` before connecting; when the factory's connect fails, it receives the message `factory connect failed: <reason>`, such as `ConnectionRefused`. A failed initial connect leaves `connection()` as `None`, so every request returns 107. |
| Calls return 16 repeatedly | Inspect circuit-breaker configuration/state and callback occupancy; reconnect can also report a busy operation. |
| Submission succeeds while disconnected | The offline queue may have accepted the bytes. Check reconnect results, TTL and queue-drop counters. |
| Configured heartbeats never appear | The client does not run a scheduled heartbeat tick. |
| Latency metrics remain zero | Ordinary completion records counters but does not record latency samples. |
| A callback or service stalls unrelated calls | Check for OS blocking on their shared worker. Fiber registration does not change blocking I/O behavior. |
| The client process exits and stderr shows `verify failed at ...misc/serializable.rs` | A reply body was shorter than the reply header (xid, error code, server id). A reply payload shorter than the types your code reads from it, or carrying a `SerializableEnvelope` kind that is not registered in the client process, panics on the thread that decodes it. A `request_async` reply callback runs in the client's reader task over TCP, so a panic in its decode aborts the process too. A decode on your own thread panics that thread, which ends the process when it is the main thread and nothing catches the panic. See *A truncated request or reply aborts the process* below. |

### Diagnose server symptoms

| Symptom | Check |
| --- | --- |
| `no handler for rpc_id = N (channel-mode dispatch)`, client receives 2 | Confirm that client and server use the same integer id and that registration happened before `start`. The warning is written once per rpc id per process, shared by every server in it; later misses still reply 2 without a log line, so go by the client's error code. |
| Only some methods are missing | Check `__reg_to__`, the service index passed to registration, and the return value of `reg_rpc` or `reg_fast_rpc`. |
| `empty channel-mode request frame, dropping` | The frame has no xid to reply to. Inspect the sender and framing. |
| `DeferredReply::reply() called multiple times, ignoring` or `DeferredReply::reply_error() called multiple times, ignoring` | The reply handle already completed through `reply` or `reply_error`. |
| A client times out on a deferred method | Either the handler did not reply before the client's wait ran out (one second for a default blocking getter), or the `DeferredReply` was dropped without `reply` or `reply_error`: dropping it runs only the cleanup and sends nothing. ([K29](#k29)) A reply attempted after the server connection object is gone is dropped with the DEBUG line `Connection closed before reply sent, dropping reply` (or `Connection closed before error reply sent, dropping reply`). |
| A client times out although the handler ran and nothing was logged | The server drops a reply that the transport refuses, without a log, for example when the TCP connection's outbound buffer is at or above its high-water mark. See *A late reply may have no waiter* below. |
| Every connection on one worker stops progressing | Find the handler, callback or future poll blocking that worker. |
| `srpc::ServerConnection: channel error Internal: malformed frame on inbound stream`, and one connection closes | A frame header announced a payload above 64 MiB. Inspect its wire bytes and header length. |
| The server process exits and stderr shows `verify failed at ...misc/serializable.rs` | A request body or its arguments were shorter than the decoder expected, for example from a client built from a different schema, or an argument carried a `SerializableEnvelope` kind that is not registered in the server process. See *A truncated request or reply aborts the process* below. |
| `srpc::Server: channel listener error <reason>: socket accept failed` at WARN, then new connections are refused | An `accept(2)` error other than `EAGAIN`, `EINTR` or `ECONNABORTED`, such as `EMFILE` (logged with the reason `Internal`) when the process has run out of descriptors, closed the listener, and it is never re-armed. The server phase stays RUNNING, existing connections keep working, and `get_bound_port()` still reports the old port. Raise the descriptor limit and build a new `Server` with its services registered again; `start` has already moved the registered services out of this one. ([K2](#k2)) |

### A truncated request or reply aborts the process

The server's own request decode handles only two kinds of short request body
cleanly. An empty body is
dropped with the WARN `empty channel-mode request frame, dropping`. A body
whose xid decodes but which has fewer than four bytes left for the rpc id gets
error 22. Any other short read panics in the decoder: `verify_at` prints a
stack trace to stderr and panics with
`verify failed at ...misc/serializable.rs, line N`
(`...misc/serializable_envelope.rs` when a `SerializableEnvelope` kind is cut
short). That covers a non-empty
body that ends inside its varint xid, such as the single byte `0x80`, and
arguments shorter than the types the handler decodes, which a client built
from a different schema can send. A handler whose arguments have a fixed
encoded size avoids that panic by comparing `request.src.remaining()` with
that size before decoding, and calls `reject_malformed_request` when the body
is short, as the chapter 9 example does. A string or vector decoder sizes its buffer from
the length prefix before it reads the contents, so a prefix larger than the
body makes it try to allocate that many bytes or elements first; a string
decoder also fills the buffer with zeros. When that succeeds, the result is the short-read panic
above. A size that cannot be represented panics with `capacity overflow`, and
an allocation that fails aborts the process at once with
`memory allocation of N bytes failed` on stderr.
`failed()` does not report a short read; it reports only a string that is not
valid UTF-8.

Over TCP the panic ends the whole process, not one connection. The request
decode and a fast handler run inside the server connection's reader task on
the poll thread. The client's reply decode runs in its own reader task, and it
reads the xid, error code and server id without a length check, so a reply
body shorter than that header panics there. When a reader task's poll panics,
the task's guard writes this FATAL line to stdout (unless the configured level
is below FATAL) and aborts the process:

```text
F [<unknown>:0] 2026-08-29 14:03:11.482 | [PollThread] a task on the poll thread panicked; aborting, as the poll thread always has
```

The in-memory channel has no reader task: it delivers each frame on the
thread that sent it. The request decode and a fast handler run on the thread
that sends the request frame, and the client's reply decode on the thread that
sent the reply, so a panic there unwinds into that thread and ends as any panic
on it does (see *An assertion reports an ownership error* below). A
`request_with_options` attempt is sent from the call's coordinator thread, and
a request that an automatic reconnect replays from the offline queue is sent
from the reconnect thread; the library starts both threads so that a panic on
them aborts the process. On an ordinary application thread outside a fiber, it
can be caught.

A handler registered with `reg_rpc` decodes its arguments in a fiber whose
entry point cannot unwind, so a short read there aborts the process on any
transport, with `panic in a function that cannot unwind` on stderr and no
FATAL line. ([K21](#k21))

Deploy client and server stubs from the same schema together, and do not
expose a server port to peers that may send arbitrary bytes.
### A late reply may have no waiter

The client examines the callback slot first, then the pending-future map. A
reply matching neither is discarded without a log. Received-byte accounting
still advances. A request-options coordinator removes each timed-out attempt
from the pending-future map, so a later server reply to that attempt can
legitimately have no waiter.

The coordinator does not reach the offline queue: a queued copy of an
abandoned attempt is still sent if the connection comes back within the TTL,
so the server can run the operation once per attempt after the caller has
already received 110 (Chapter 11, "Request buffering while disconnected"). ([K56](#k56))

An ordinary future's wait timeout does not remove its map entry, so a late
matching reply can still find it and update its reply storage, error code,
metrics and breaker state without making it ready; until a reply or a close
removes the entry, it counts as in flight (Chapter 8, "The one-second wall").
Do not treat that future as a dependable late-result mechanism. ([K47](#k47))

A timeout also does not prove that the server failed to execute the request.
The handler can run and its reply never leave the server. The TCP transport
refuses a reply when the connection's outbound buffer is already at or above
its high-water mark (4 MiB by default) or when the reply's frame payload
exceeds 64 MiB, and the server drops a refused reply without a log or an error
frame. A future waiting for that reply then ends with 110, and a
`request_async` callback keeps its slot until the connection closes or a
reply with the same slot index takes it. ([K25](#k25))

The callback table has no full-xid check. The client API does not expose the
xid, so when debugging a surprising callback result, log the server-side
`Request::xid` and its slot index, `xid % 16384`, in the service. Chapter 14
describes the collision limitation.

### Check framing and connection setup

The frame header uses native byte order, with a 31-bit payload size and an
extended-header flag. Peers must agree on byte order. The decoder rejects a
payload length above 64 MiB, closes the malformed stream, and runs disconnect
handling. In-flight futures then fail with 107; reconnect depends on the
configured policy. An oversized outbound request fails locally with 5; an
oversized reply is dropped on the server, as described above.

TCP addresses are numeric IPv4 socket addresses such as `127.0.0.1:8848`.
`localhost:8848` and IPv6 addresses are not accepted by this parser.
`Client::connect` returns zero on success. The *Diagnose client symptoms*
table above lists its failure codes and shows how to receive the reason for a
failed connect, which no log line records.

`Server::start` returns -1 on a bind failure and logs the channel error at
ERROR. `AddressInUse` means the address could not be bound; check existing
listeners and socket reuse conditions. A start that cannot create or bind its
listener also discards the registered services (Chapter 9), so register them
again or construct a new `Server` before retrying. ([K27](#k27)) For tests,
request an ephemeral port:

```rust,no_run
use std::ffi::CString;
use srpc::server::Server;

fn start_on_free_port(server: &mut Server) -> i32 {
    let address = CString::new("127.0.0.1:0").unwrap();
    // SAFETY: address is NUL-terminated ASCII and remains alive throughout start.
    assert_eq!(unsafe { server.start(address.as_ptr().cast()) }, 0);
    server.get_bound_port()
}
```

Register services before calling this function. `get_bound_port()` returns -1
while the server has no listener, that is, before a successful start. After
that, for a TCP listener, it keeps returning the bound port even once the
listener has closed, through `graceful_shutdown` or an `accept(2)` error other
than `EAGAIN`, `EINTR` or `ECONNABORTED`, so it does not show whether the
server still accepts connections. Keep the `.cast()` on the address pointer;
without it the call does not compile on aarch64 Linux (Chapter 14, "Keep the
native boundary explicit"). ([K28](#k28))

### An assertion reports an ownership error

`verify_at` writes a native stack trace to stderr and then panics with the
message `verify failed at <file>, line <n>`, which the default panic hook also
prints to stderr. Log lines go to stdout, so capture both streams. The
reported location is often not the failing check. Every assertion in
`reactor/reactor.rs` goes through one wrapper and reports that wrapper's line,
and the client's local verifier reports `rpc/client.rs` with line zero. Use the
stack trace to find the caller. ([K115](#k115))

An assertion is not an RPC error that can be sent back to the caller, and
where its panic happens decides the outcome. Code that runs in a task on a
`PollThread` (fast handlers, the client's `request_async` reply callbacks and
other `on_frame` callbacks on a TCP connection, stackless futures and their
completion callbacks, `Job::Ready` and pollable callbacks) logs a FATAL line
and aborts the process when it panics. The in-memory channel runs the peer's
`on_frame`, and with it a fast handler, on the sending thread instead. A fiber
body, which includes every `reg_rpc` handler and every `Job::Work`, aborts the
process when the panic reaches the fiber's `extern "C"` entry function. On an
ordinary application thread outside a fiber, the panic unwinds into the caller
as usual. The library catches a panic in shutdown hooks and in callbacks
registered with the client's `add_on_*` methods, such as `add_on_error`.

Common reactor failures include suspending an event without a running fiber,
accessing a reactor from the wrong thread, or resuming state whose fiber has
finished. Check thread ownership before investigating the socket. A blocking
wait in the wrong context cannot be repaired by increasing its timeout.

### Shutdown does not complete

`graceful_shutdown` closes the listener, waits for the pending-request
counter, runs hooks and signals shutdown. The drain sleeps the calling OS
thread in one-millisecond steps until the counter reaches zero or the budget
expires. Call it on the thread that owns the `Server`, not on its `PollThread`
and not inside a request handler. A handler's own request contributes to the
counter, and a blocked poll worker cannot finish the requests it is serving.

Closing the listener refuses only new connections. Accepted connections stay
open until the `Server` is dropped, and requests that arrive on them are still
dispatched and answered during the drain and after `graceful_shutdown`
returns, so steady traffic can hold the counter above zero until the budget
expires. A drain timeout does not stop the sequence: `graceful_shutdown`
ignores the drain result and runs the hooks while handlers may still be
running. ([K22](#k22)) Stop client traffic first if the drain must finish. The
drain logs `Server::drain: transitioning to DRAINING, pending=N` at INFO and,
when the budget runs out, `Server::drain: timeout after N ms, pending=M` at
WARN.

Shutdown hooks run while the hook-list mutex is held. A hook that registers
another hook deadlocks. Keep shutdown methods out of signal handlers and ask
the owner thread to act through an appropriate signal integration or channel.

At DEBUG, `PollThread::shutdown` logs command submission, acquiring the join
handle and joining. The last line helps locate a worker that never exits.
Close clients, drop the server so accepted connections close, then shut down
their poll worker. A worker that stops first never closes its TCP
connections, so their pending requests end at a wait timeout or when the
client is closed or dropped (Chapter 12).

### Use the Cargo checks

From the repository root:

```sh
cargo test --locked --test rpc_runtime_rust
cargo test --locked --test client_runtime_ownership_rust
cargo test --locked --test server_concurrency_rust
cargo test --locked --test fiber_channel_rust
cargo test --locked --test stackless_wake_pollthread_rust
```

Choose the test for the observed behavior. Narrower suites cover specific
areas:

| Area | Suites |
| --- | --- |
| Future wait caps, request budgets, the retry coordinator | `timeout_conformance_rust`, `client_retry_rust` |
| Offline queueing and replay after reconnect | `client_replay_rust` |
| Frame bounds and malformed input | `frame_codec_desync_rust`, `decoder_robustness_proptest_rust` |
| TCP reader, writer and accept tasks | `tcp_transport_rust` |
| The `PollThread` driver, jobs, wakes and shutdown | `pollthread_lion_rust`, `mako_bounded_turn_rust` |
| Drain, shutdown hooks and instance IDs | `server_lifecycle_rust` |

The read-budget test in `tcp_transport_rust` needs `net.core.rmem_max` of at
least 4 MiB. Below that it passes without exercising the budget and says so
only on stderr, which Cargo shows with `--nocapture`. The library's own unit
test `tcp_channel::native_connect_tests::connect_wait_accepts_a_descriptor_above_fd_setsize`,
which the `--test` commands above do not run but `--all-targets` below does,
needs a hard `RLIMIT_NOFILE` (`ulimit -Hn`) of at least 1401. It raises the
soft limit itself, and below that hard limit it fails rather than skips.

To inspect or run one test by name:

```sh
cargo test --locked --test rpc_runtime_rust -- --list
cargo test --locked --test rpc_runtime_rust -- \
    --exact tcp_poll_thread_serves_another_request_while_a_stackful_handler_sleeps \
    --nocapture
```

The normal Rust checks include native kernels:

```sh
cargo test --locked --workspace --all-targets
cargo test --locked --workspace --doc
cargo clippy --locked --workspace --all-targets -- -D warnings
```

`--all-targets` does not include documentation tests, so keep the second
command. Linux and a supported fiber architecture are mandatory. A missing
`cc` or `ar` fails the native build; use `CC` and `AR` if the tools have other
names. The C++ companion contains CMake, CTest, module-compatibility and
sanitizer commands for generated C++ consumers.

---

## 16. Rust API and verification

### Public API documentation

Generate the native Rust reference from the checkout:

```sh
cargo doc --locked --no-deps --open
```

Rustdoc shows public methods, trait bounds and unsafe-call contracts from the same
sources Cargo compiles. Use it when checking whether a method is callable from an
external crate. A C++ export listing does not establish native Rust visibility.

Callable is not the same as supported. Many `pub` items are implementation
surface, mostly shared with the generated C++, rather than application API:
trailing-underscore fields such as `BoxEvent::status_` and
`FiberPromise::state_`, and free functions such as
`clientconn_request_via_channel`, `sconn_reply` and `fiber_create_run_impl`. Use
the types and methods in the index below. Several modules have no doc comments,
so rustdoc shows only their signatures; they include `request_options`,
`reconnect_policy`, `circuit_breaker`, `heartbeat`, `connection_metrics` and
`errors`. The chapters that cover them are the reference. The doc comment on
`PollableBase` mentions TCP pollable proxies, which the TCP transport does not
have ([What is actually registered](#what-is-actually-registered), chapter 6). ([K18](#k18)) The Verus contracts described later in this chapter are compiled
out of an ordinary build and never appear in rustdoc.

The crate's version is `0.0.0` and `Cargo.toml` sets `publish = false`, so the
version number gives no compatibility signal; build against a pinned commit.
The wire format has no version field or handshake either (chapter 7), so
nothing checks that two peers were built from commits that agree on it.

The following index gives the main entry points, their source modules and tests
that use them from outside the library. `src/lib.rs` declares every public module.

| Task | Rust API | Source | Tests |
| --- | --- | --- | --- |
| Create a client and issue requests | `Client`, `Future`, `FutureAttr` | [client.rs](../rpc/client.rs) | [client_surface_rust.rs](../tests/client_surface_rust.rs), [rpc_runtime_rust.rs](../tests/rpc_runtime_rust.rs) |
| Configure attempts and wait budgets | `RequestOptions` | [request_options.rs](../rpc/request_options.rs) | [request_options_rust.rs](../tests/request_options_rust.rs), [client_retry_rust.rs](../tests/client_retry_rust.rs) |
| Implement and register a service | `Service`, `Server`, `Request`, `ServerReplyFn` | [server.rs](../rpc/server.rs) | [server_lifecycle_rust.rs](../tests/server_lifecycle_rust.rs), [server_concurrency_rust.rs](../tests/server_concurrency_rust.rs) |
| Retain a deferred response | `DeferredReply` | [server.rs](../rpc/server.rs) | [rpc_reliability_rust.rs](../tests/rpc_reliability_rust.rs) |
| Select pooled connections | `ClientPool`, `PoolConfig`, `LoadBalancingStrategy` | [client.rs](../rpc/client.rs), [load_balancer.rs](../rpc/load_balancer.rs) | [client_pool_rust.rs](../tests/client_pool_rust.rs), [load_balancer_rust.rs](../tests/load_balancer_rust.rs) |
| Poll I/O and drive the runtime | `PollThread`, `Reactor`, `Fiber` and event types | [reactor.rs](../reactor/reactor.rs) | [pollthread_lion_rust.rs](../tests/pollthread_lion_rust.rs), [reactor_wake_on_change_rust.rs](../tests/reactor_wake_on_change_rust.rs) |
| Register an application's own pollable | `PollableBase`, `PollThread::add_proxy` | [pollable_proxy.rs](../rpc/pollable_proxy.rs), [reactor.rs](../reactor/reactor.rs) | [pollable_proxy_rust.rs](../tests/pollable_proxy_rust.rs), [pollthread_lion_rust.rs](../tests/pollthread_lion_rust.rs) |
| Suspend the current fiber | `srpc::fiber::this_fiber` | [fiber.rs](../reactor/fiber.rs) | [fiber_rust.rs](../tests/fiber_rust.rs) |
| Exchange a value between fibers | `FiberPromise<T>`, `FiberFuture<T>` | [future.rs](../reactor/future.rs) | [future_rust.rs](../tests/future_rust.rs) |
| Receive frames in a blocking fiber | `FiberChannel` | [fiber_channel.rs](../rpc/fiber_channel.rs) | [fiber_channel_rust.rs](../tests/fiber_channel_rust.rs) |
| Implement a transport | `ChannelConnectionBase` (unsafe `send_frame`), `ChannelListenerBase` (unsafe trait), `ChannelFactoryBase`, `ChannelFrame`, `ConnectResult`, `ChannelError` | [channel.rs](../rpc/channel.rs) | [channel_rust.rs](../tests/channel_rust.rs) |
| Test without sockets | `InMemorySwitchboard`, `InMemoryFactory`, `make_inmemory_factory_proxy` | [inmemory_channel.rs](../rpc/inmemory_channel.rs) | [inmemory_channel_rust.rs](../tests/inmemory_channel_rust.rs), [rpc_roundtrip_inmemory_rust.rs](../tests/rpc_roundtrip_inmemory_rust.rs) |
| Read or write archive values | `Serialize`, `Deserialize`, `BinaryReadArchive`, `BinaryWriteArchive` | [serializable.rs](../misc/serializable.rs) | [serializable_rust.rs](../tests/serializable_rust.rs), [wire_golden_rust.rs](../tests/wire_golden_rust.rs) |
| Carry registered payloads | `AnyMessage`, `SerializableEnvelope` | [any_message.rs](../misc/any_message.rs), [serializable_envelope.rs](../misc/serializable_envelope.rs) | [any_message_rust.rs](../tests/any_message_rust.rs), [serializable_envelope_rust.rs](../tests/serializable_envelope_rust.rs) |
| Configure reconnect, admission and liveness | `ReconnectPolicy`, `CircuitBreakerConfig`, `HeartbeatConfig` | [reconnect_policy.rs](../rpc/reconnect_policy.rs), [circuit_breaker.rs](../rpc/circuit_breaker.rs), [heartbeat.rs](../rpc/heartbeat.rs) | [reconnect_policy_rust.rs](../tests/reconnect_policy_rust.rs), [circuit_breaker_rust.rs](../tests/circuit_breaker_rust.rs), [heartbeat_rust.rs](../tests/heartbeat_rust.rs) |
| Buffer requests while disconnected; set TCP keepalive | `BufferingConfig` (set after `connect`), `KeepaliveConfig` | [client.rs](../rpc/client.rs) | [client_replay_rust.rs](../tests/client_replay_rust.rs), [tcp_keepalive_rust.rs](../tests/tcp_keepalive_rust.rs) |
| Read connection counters | `ConnectionMetrics` | [connection_metrics.rs](../rpc/connection_metrics.rs) | [connection_metrics_rust.rs](../tests/connection_metrics_rust.rs) |
| Decode wire frames and classify errors | `FrameStreamReader`, `RpcError` | [frame_codec.rs](../rpc/frame_codec.rs), [errors.rs](../rpc/errors.rs) | [frame_codec_rust.rs](../tests/frame_codec_rust.rs), [errors_rust.rs](../tests/errors_rust.rs) |

`Client::set_buffering_config` does nothing until a connection exists, and every
successful `connect` starts a new connection with default buffering, so call it
after each successful `connect`. Install an in-memory or custom factory with `set_channel_factory`
before `Server::start` or `Client::connect`; otherwise they install TCP.

A transport implements the three channel traits, whose contracts chapter 6
states in [Transports: the channel traits](#transports-the-channel-traits). In
short: `send_frame` is an `unsafe fn` whose payload is valid only for the
duration of the call; `ChannelListenerBase` is an `unsafe trait`, because server
teardown hands the listener to a poll-thread job; and the client ignores
`on_error`, so a transport must report the end of every connection through
`on_closed`, including after a fatal error.
`tests/channel_rust.rs` implements all three traits from outside the crate.

`srpc::idempotency` (`IdempotencyKey`, `IdempotencyKeyGenerator`,
`IdempotencyCache`) is a standalone utility. Neither `Client` nor `Server` uses
it, so suppressing duplicate execution of a retried request is the application's
job.

Integration tests exercise the public Rust API from outside the library; an
internal helper in the same module may have different visibility. Some earlier
chapters link the tests behind their examples, and `tests/*_rust.rs` holds the
rest. The current runtime is covered by `pollthread_lion_rust.rs` (the poll-thread
driver), `lion_runtime_rust.rs` and `epoll_backend_rust.rs` (the Lion runtime over
sRPC's epoll backend), `reactor_wake_on_change_rust.rs` (events) and
`tcp_transport_rust.rs` (the TCP reader, writer and accept tasks), whose
read-budget test needs the host setting that chapter 15 names in "Use the
Cargo checks". The unit test
`native_connect_tests::connect_wait_accepts_a_descriptor_above_fd_setsize` in
`rpc/tcp_channel.rs` needs a hard `RLIMIT_NOFILE` of at least 1401: it raises
the soft limit itself, and fails rather than skips when the hard limit cannot
hold descriptor 1400.

#### Utility modules

Several small modules export helpers that the other chapters cover only in
passing or not at all:

- `srpc::basetypes::Time::now(true)` reads the monotonic clock.
  `Time::now(false)` reads the coarse realtime clock, which has a different origin,
  so never compare or subtract values from the two modes. `Timer` measures with
  `gettimeofday`, a wall clock that can step, and `Timer::elapsed()` aborts the
  process when `start()` was never called or after `reset()`. ([K106](#k106))
- `srpc::basetypes::Counter::next(step)` adds `step` atomically and returns the value from before
  the addition.
- `srpc::rand::RandomGenerator` keeps one `rand_r` state per thread, seeded on
  first use from a cycle counter or clock reading. It cannot be seeded, is not
  reproducible and is not cryptographic. sRPC's pool selection and its reconnect
  and retry jitter draw from the same generator. `rand(min, max)` panics when
  `max < min` or when the range spans all of `i32`; `rand_double` panics when
  `max < min`; `weighted_select` of an empty slice returns `u32::MAX`.
- `RandomGenerator::destroy()` does nothing under any compiler, so a call has no
  effect on later draws. The native kernel keeps each thread's seed under a
  pthread key that lives for the process when Clang compiles it, and in a
  `_Thread_local` otherwise; CMake compiles it with Clang by default and Cargo
  with `$CC` (default `cc`), so the two lanes can run different seed code. ([K111](#k111))
- `srpc::stat::AvgStat` computes `avg_` by truncating integer division.
- `srpc::callback_wrapper::detail::CallbackWrapper`, the type behind the channel
  callback aliases, panics in `callable()` when it is empty; check `has_value()`
  first. `srpc::threading::SharedCell::get` returns a clone taken under its mutex.
- `srpc::utils::find_open_port` scans upward from 1024, but writes each candidate
  into `sin_port` without byte-swapping it, so on a little-endian host it probes
  the candidate with its two bytes swapped, and it returns the candidate. It
  closes the probe socket, so the port is not reserved. To get a free port,
  listen on port 0 and read `Server::get_bound_port()` (chapter 9). ([K112](#k112))
- `srpc::misc::{thread_slot_bump, async_double, async_double_twice}` are
  translation pilots, not application API.

### Checking Rust contracts

Five canonical modules carry Verus contracts. Each is gated on the `verus` cfg:
`#[cfg(verus)]` on the `vstd` import and `#[cfg_attr(verus, ...)]` on the
annotated items. rustc, Cargo tests and the C++ transpiler therefore never see
them. Some properties are stated and proved in the module itself; theorems that
need in-body proof steps live in `verify/src/*_proofs.rs`.

| Module | What is proved | What it reaches at run time |
| --- | --- | --- |
| `base/basetypes.rs` | The encoder's length is 1–9 bytes and never 8; the decoder's length is the one the leading byte selects, 1–9 bytes; for each length class, the bytes `sparseint_dump64` writes and the value `sparseint_load64` returns are stated exactly (in the module). `load64(dump64(v)) == v` for every `i64` (`basetypes_proofs.rs`). | Every `v64` encode and decode, and the length read of every `v32` decode. `v32` encodes and decodes its value with the separate `SparseInt::dump32`/`load32`, which have no contract. |
| `misc/stat.rs` | The first `AvgStat::sample` of a fresh stat sets `min_` and `max_` to that sample, for any sample strictly between `i64::MIN` and `i64::MAX`. The other `AvgStat` methods are trusted, not checked. | Nothing in the library: `AvgStat` has no caller outside its module. |
| `rpc/errors.rs` | `get_error_category`, `is_connection_error` and `is_timeout_error` equal their numeric range tests (in the module); the connection and timeout classes are disjoint, and the predicates agree with the categorizer (`errors_proofs.rs`). | Nothing in the library: the three functions have no caller outside `rpc/errors.rs`. |
| `rpc/internal_protocol.rs` | Packing of the 4-byte frame-header word, a 31-bit size plus the bit-31 extended flag: a decoded size lies in `[0, 0x7fffffff]`, and decoding an encoded word returns the size and flag for every non-negative size (`internal_protocol_proofs.rs`). | The decode on every TCP receive. Not the reply header (`v64` xid, `v32` error code, `v64` server instance id) at the start of a reply payload, whose layout has no contract of its own. |
| `rpc/frame_codec.rs` | `frame_codec_write_header` succeeds for every size from 0 to `kMaxFramePayloadSize` given a buffer of at least 4 bytes, and on success writes the little-endian bytes of the encoded header word. `frame_codec_peek_header` reports `Complete` whenever at least 4 bytes are present and the size in the little-endian header word they form is at most `kMaxFramePayloadSize`, reports `Complete` only with `0 <= payload_size <= kMaxFramePayloadSize`, and on `Complete` returns that word's size and flag (in the module). A header written by `frame_codec_write_header` peeks back with the same size and flag, for every size from 0 to `kMaxFramePayloadSize` (`frame_codec_proofs.rs`). | The peek bound on every TCP receive, through `FrameStreamReader::next_frame`. Not the TCP sender. |

Nothing outside the table is proved; the `verus_spec` attributes in each module
and the `*_proofs.rs` files state each row exactly, preconditions included.
`FrameStreamReader` and `frame_codec_encode_into` carry no contract, and neither
do the `v32` codec or the reply header's layout; tests cover them. The bound in
`frame_codec_peek_header` follows from its range guards alone. The little-endian
clauses, and with them the write-to-peek round trip, trust two small byte
helpers to marshal the header word as little-endian, which holds on the
little-endian x86_64 and aarch64 targets sRPC supports. That round trip does not
cover the bytes TCP sends: `tcpconn_send_frame` builds its header inline instead of calling
`frame_codec_write_header` ([Two encoders, one format](#two-encoders-one-format)). ([K7](#k7)) [verification.md](verification.md) records the contracts, their
negative controls and the tooling limits they had to work around.

The verification package checks the real source files: `verify/src/main.rs`
includes each specced module by `#[path]`, and a module without that line is not
checked. Run it from any directory:

```sh
VERUS_HOME=/path/to/verus-dist scripts/verify_srpc.sh
```

The script puts `VERUS_HOME` on `PATH` and runs `cargo verus verify` in
`verify/`. The distribution must match the `vstd` version that
`verify/Cargo.toml` pins (`=0.0.0-2026-08-30-0159`; verification.md names the
matching Verus release). It is not the distribution Lion's lane needs, and the
script does not check the version itself. ([K150](#k150)) `vstd` and the `verus_*`
crates come from crates.io, so the first run needs network access or a warm
Cargo registry. Cargo tests do not run Verus.

To add a contract, follow
[Adding the next leaf](verification.md#adding-the-next-leaf). A contract in a
canonical module must prove with no in-body proof steps, because the transpiler
rejects `proof!` and other opaque macros in a body it translates; a theorem that
needs them goes in `verify/src/*_proofs.rs`, which is never transpiled. Keep the
gate named `verus`: the transpiler treats that cfg as always false and drops what
it gates, and gives `verus_only` no such treatment. `cargo verus` sets only
`verus_only`, so `verify/.cargo/config.toml` forces `--cfg verus`. The header
comment of `scripts/verify_srpc.sh` says the specs are gated on `verus_only`,
which is wrong. ([K150](#k150)) `verify/`
runs only Verus and never the transpiler, so a new contract counts only once the
full CMake build also passes with it in place. Every new contract needs a negative
control: perturb the body, confirm the proof fails, then revert.

### Lion's verified runtime

The executor, I/O reactor and timer wheel that drive every `PollThread` come from
Lion's `lion-executor` and `lion-reactor` crates and the `lion-timer-wheel` crate
they depend on, and the verified `IoKernel` in
`lion-net` decides each poll of the TCP transport's tasks. sRPC does not re-prove
them in `verify/`. Cargo compiles them unmodified from the one commit that
`Cargo.toml` pins by `rev`, and `scripts/check_rust_independence.py` rejects a
Cargo checkout that differs from that commit. sRPC's claim is identity with the
pinned commit; Lion's own CI is the proof of record. An optional lane re-runs it:

```sh
VERUS_PATH=/path/to/verus-dist scripts/verify_lion.sh
scripts/verify_lion.sh --dry-run
```

The script verifies the commit that `Cargo.lock` records for every Lion package,
extracted with `git archive` under `VERIFY_LION_DIR` (by default
`${XDG_CACHE_HOME:-~/.cache}/srpc/verify-lion`, which must lie outside the
checkout). It refuses to run unless the distribution is Verus
`0.2025.11.15.db81a74` and the Rust `1.91.0` toolchain is installed through
rustup. Lion's CI also verifies crates that pull mio and tokio from crates.io, so
it needs network access or a warm registry; the script's header estimates about
nine minutes for a cold run. `--dry-run` resolves the commit and stops, and needs
no Verus. Neither verification lane is wired into CMake or ctest.

Lion's liveness theorem covers spawned stackless tasks. It is conditional: among
its assumptions, every wake source a task registers eventually fires, the clock
strictly increases, the run queue stays bounded and every task returns `Ready`
within a bounded number of polls. Lion's clock counts whole milliseconds, so a
run in which two clock readings fall in the same millisecond is already outside
the theorem. It does not cover the `block_on` root task,
sRPC's fibers, events or transport code, or a task that is aborted, panics, or is
dropped with its runtime while it waits on I/O. sRPC is therefore not verified
live: a fast handler that blocks, a client waiting on a condition variable on a
poll thread, and a fiber waiting on an event all lie outside the theorem. Both
Lion's proofs and the five module contracts are about Rust source. The rest of
sRPC, and the generated C++ of both sRPC and Lion, is checked by tests and gates,
not by proofs.

### Translation as a separate consumer

The [C++ companion](srpc-cpp-book.md) covers module generation, ownership mappings,
ABI checks, service IDL and application APIs. Its
[Compiler metadata and ABI](srpc-cpp-book.md#compiler-metadata-and-abi) section
describes the attributes in canonical Rust that only the transpiler reads. A
change to canonical Rust can affect both consumers, and a green `cargo test` does
not show that the C++ still builds or keeps its ABI, so contributors run the
checks documented in [CLAUDE.md](../CLAUDE.md). Never run `cargo clippy --fix`
over `base/`, `misc/`, `reactor/` or `rpc/`: some `#[allow(clippy::...)]`
attributes there pin the emitted C++, and applying the lint's suggestion changes
the generated library with no Rust-side failure. Native Rust applications need
only Cargo and the native kernel described in this book.

## 17. Known limitations and improvement opportunities

This chapter lists the places where the implementation is known to fall short
of what a user would expect, together with a proposed change for each. Unless an
entry says that it is fixed, its change has not been made and the entry describes
the tree this book documents. The other chapters describe the same behaviour
where it matters to a reader and point here with a reference such as K12. An
entry keeps its number for good: an entry that has been fixed stays under its
number and title, with a note naming the commit that fixed it, so that
references to it keep resolving.

Each entry says how it is known:

- **Measured** means the behaviour was reproduced with a real program against
  this tree, usually over loopback TCP. A number in such an entry comes from one
  run on one host; treat it as an illustration of the mechanism. The programs
  are kept in `docs/dev/known-limitations-repro/`, whose README maps each one
  to the entries it backs; no gate builds or runs them.
- **Read from source** means the behaviour follows from the cited code and was
  not run.

A proposed change is a direction, and was not tested unless the entry says so.
Canonical Rust is also the source of the generated C++ modules, so a change to a
public item in `base/`, `misc/`, `reactor/` or `rpc/` is a C++ ABI change as
well and has to pass the dual-compile gate.

There are 163 entries, 2 of them fixed. The 14 below can lose data, hang,
or end the process in a plausible deployment, or make code written from the
documented API fail:

| Entry | Area | Limitation | Known from |
|---|---|---|---|
| [K1](#k1) | Transport and wire decoding | A server keeps every closed connection, and its buffers, until the Server is dropped | measured |
| [K2](#k2) | Transport and wire decoding | One hard accept error stops a TCP server from ever accepting again | measured |
| [K21](#k21) | Server | A truncated request or reply aborts the whole process | measured |
| [K22](#k22) | Server | Shutdown never stops dispatch on connections that are already accepted | measured |
| [K37](#k37) | Client | The connection pool closes busy connections because in-flight requests count as failures | measured |
| [K38](#k38) | Client | ClientPool::get_client holds the pool lock while it reconnects and dials | measured |
| [K55](#k55) | Reliability layers | A half-open circuit breaker locks up when its probe ends without a success or a transport error | measured |
| [K67](#k67) | Serialization | One bad string makes a set, map or vector decoder spin to the advertised count | measured |
| [K68](#k68) | Serialization | Untrusted length prefixes size allocations before any byte arrives | measured |
| [K69](#k69) | Serialization | Descriptor sinks and sources abort the process on an I/O error | measured |
| [K79](#k79) | Fibers and events | The aarch64 fiber switch does not preserve floating-point registers d8-d15 | measured |
| [K80](#k80) | Fibers and events | Nothing limits how many slow-path handlers can be suspended, and running out of stack mappings ends the process | read from source |
| [K125](#k125) | Generated C++ and code generation | Generated `async` and `defer` handlers get a reference to a request that dies with the wrapper | measured |
| [K126](#k126) | Generated C++ and code generation | An `AnyMessage` name registered from a static initializer is gone when `main` starts | measured |

The sections that follow group the entries by subsystem. Within a section the
detailed entries come first, most severe first, followed by a list of smaller
items.

### Transport and wire decoding

<a id="k1"></a>
#### K1. A server keeps every closed connection, and its buffers, until the Server is dropped

The accept callback that `Server::start` installs pushes each new `Arc<ServerConnection>` into the server's registry (`ChannelSconns::conns`). The only removal is `conns.clear()` in `Server::drop`. When a peer disconnects, `on_closed` reaches `ServerConnection::close`, which changes the status but keeps `channel_proxy_`. The closed connection therefore still owns its `TcpChannelShim` and its `Arc<TcpConnection>`. Retiring the transport releases the descriptor, the Lion stream and the writer's waker. It does not release the inbound `FrameStreamReader` or the outbound buffer, and neither `reset` nor compaction returns capacity. So every connection the server has ever accepted keeps its peak inbound buffer capacity for the life of the Server, plus about 0.5 KiB of connection objects. A `WeakServerConnection` to a closed connection also still upgrades. Reading the source, a peer that announces a frame close to the 64 MiB limit, sends most of it and disconnects can pin up to about 128 MiB this way, because the buffer grows by doubling.

- **Impact:** Every long-running server whose clients come and go grows without bound: short-lived clients, reconnects and health checks all add to it. A hostile client can grow it quickly. Descriptors are released; memory is not.
- **Evidence:** Measured: 2,000 connections that each sent 120 KiB of a 128 KiB frame and then closed raised the live heap by 250.9 MiB (131,545 B per connection). It was still there after 3 s idle. 250 connections with partial 1 MiB frames pinned 1,049,066 B each. Retention is not limited to partial frames: complete, fully consumed 120 KiB frames pinned about as much (135,795 B per closed connection), and connections that sent nothing cost 473 B each. The descriptor count returned to its baseline after every close. Dropping the Server alone, with its PollThread still running, freed the memory. Code: `rpc/server.rs:1094` (accept callback in `Server::start`), `rpc/server.rs:812` (`Server::drop`), `rpc/server.rs:324` (`ServerConnection::close`), `rpc/tcp_channel.rs:1836` (`tcp_transport_release`), `rpc/frame_codec.rs:307` (`FrameStreamReader::reset`) and `rpc/frame_codec.rs:436` (`fsr_consume_frame`).
- **Suggested change:** Prune closed entries in the accept callback, under the registry lock it already takes. For example, move closed entries out and drop them after the lock is released. To amortize the cost, prune only when the vector has doubled since the last prune, keeping that count in an atomic the closure captures (the callback is a shared `Fn`) rather than in `ChannelSconns`, an exported struct whose layout would change. Do not remove entries from `on_closed`: `Server::drop` and the late-accept branch call `close()` while holding that mutex, which is not reentrant, and TCP `close` fires `on_closed` synchronously on the same thread. Separately, have the transport replace its inbound and outbound buffers with fresh ones in `tcp_transport_retire`, on the owner thread, after the reader's delivery has returned. Never do it in `tcpconn_close`, which runs on any thread while a handler may still hold a pointer into the inbound buffer. Both changes are body-only, with no ABI or wire-format change. Add a churn test asserting that the registry length and the retained bytes stay bounded.

<a id="k2"></a>
#### K2. One hard accept error stops a TCP server from ever accepting again

The accept step retries only `EAGAIN`, `EINTR` and `ECONNABORTED`. Several other `accept(2)` errors are transient: `EMFILE` or `ENFILE` at the descriptor limit, `ENOBUFS`, `ENOMEM`, and the pending network errors that the Linux man page says to treat like `EAGAIN`. Any of them makes the accept driver call the listener's `on_error` with "socket accept failed" and then `TcpListener::close`, which shuts the listening socket down. The Server's listener `on_error` logs at WARN and does nothing else, so nothing re-listens. The phase stays RUNNING, and `get_bound_port()` still returns the dead port. The log names the error `Internal`, not `TooManyOpenFiles`, because `io_kind_to_channel_error` has no arm for it. Existing connections keep working, so the server looks healthy while it refuses every new client.

- **Impact:** A short spike of descriptor exhaustion or memory pressure cuts a server off from new clients for good. Nothing recovers it automatically: the application would have to notice the log line and build a new listener, from a new Server or by registering every service again before calling `start()` again.
- **Evidence:** Measured: in the Rust lane, with the soft `RLIMIT_NOFILE` lowered to 0, one `accept4` returned `EMFILE`. The server logged `srpc::Server: channel listener error Internal: socket accept failed` and shut its listening socket down, which reset a connection that was waiting in the backlog. After the limit was restored, every new connect was refused with `ECONNREFUSED` for the 3.6 s observed. Meanwhile an existing client connection still got replies and the phase stayed RUNNING. Read from source: the C++ lane behaves the same way, because rusty's `errno_to_io_error` maps `EMFILE` to `Other`. Calling `start()` again is no remedy by itself ([K27](#k27)), because `start` moves the registered services out of the Server: in a separate run that started one Server twice, the second listener served only the service registered between the two calls. Code: `rpc/tcp_channel.rs:1378` (`tcplistener_accept_step`), `rpc/tcp_channel.rs:1338` (`tcplistener_accept_until_blocked`, which calls `lst.close()` at line 1348) and `rpc/server.rs:1098` (the listener's `on_error` in `Server::start`).
- **Suggested change:** Never close the listener on an accept error. Report `on_error` once per episode, then retry after a short backoff on a Lion timer, for example 10 to 100 ms. Do not wake the task immediately: the readiness flag stays set, so an immediate wake would spin on `EMFILE`. Lion's timers live in `lion_reactor`, which `srpc.tcp_channel` does not import today, so using one there adds an `export import lion_reactor` to the generated module and changes `EXPECTED_DEPENDENCY_REEXPORTS`. If the accept task has to hold the timer registration, that is a new field, and `ABI_SPECS` pins `TcpAcceptTask`'s constructor with its field types, so expect an ABI re-pin. Mapping `EMFILE`/`ENFILE` to `TooManyOpenFiles` needs the errno, and `rusty::net::TcpListener::accept_socket_addr`, which the C++ lane calls, drops it. An accept leaf in C next to `srpc_tcp_recv_bytes` would supply it, which requires a review of `native-kernels.json` and `native-abi-bindings.json`. Also consider reporting a dead listener through the server phase or a callback. Test: lower `RLIMIT_NOFILE` in a child process, provoke `EMFILE`, restore the limit, and check that accepts resume.
- **See:** chapters 9 and 15 of this book.

<a id="k3"></a>
#### K3. Closing a connection discards replies that are still queued

`tcpconn_close` sets the closed latch and calls `shutdown(SHUT_RDWR)` at once. When the writer task sees the latch, it retires without draining. Peer EOF does the same through `tcpconn_peer_closed`, and `Server::drop` closes every accepted connection immediately. A request's pending guard is released when the request is dropped, at the end of the handler or of its deferred reply, without waiting for the reply to leave: `sconn_reply` hands the reply to `send_frame`, which appends it to the user-space outbound buffer and returns without waiting for it to be sent. So `Server::drain` can report zero pending requests while replies are still queued, and the drop that follows discards them. On an idle socket the window is short. When the client reads slowly, it lasts as long as the backlog. `flush()` is best-effort: on `EAGAIN` the bytes stay queued, and `close` then drops them. The client sees those calls fail with `CLIENT_ERR_NOT_CONNECTED` even though the handler ran. If the caller marked such a request idempotent, or retries it in application code, the handler runs twice.

- **Impact:** A graceful shutdown or restart can lose replies to requests the server has already executed, most often under load or with large replies.
- **Evidence:** Read from source: `rpc/tcp_channel.rs:930` (`tcpconn_close`), `rpc/tcp_channel.rs:2052` (`tcp_writer_park`), `rpc/tcp_channel.rs:1041` (`tcpconn_peer_closed`), `rpc/server.rs:798` (`Server::drop`), `rpc/server.rs:131` (`PendingRequestGuard::drop`) and `rpc/tcp_channel.rs:881` (`tcpconn_flush`). The test comment at `tests/tcp_transport_rust.rs:1308` records that "a close discards output the writer has not sent yet".
- **Suggested change:** As a first, body-only step, have `Server::drop` call each connection's `flush()` before `close()`. For the full-buffer case, add a graceful close operation and keep `close()` as the abortive one. The graceful close sets a closing latch under the outbound gate so that new sends get `ConnectionReset`, wakes the writer, and lets it drain until the buffer is empty or a Lion-timer deadline passes. Then it calls `shutdown(SHUT_WR)` and retires. `graceful_shutdown` and `Server::drop` would use it. It must not block, because handlers call `close()` inside `on_frame` on the poll thread. A new trait method changes the C++ vtable, and a latch field changes `TcpConnection`'s layout, so both need an ABI re-pin. The existing `srpc_tcp_shutdown` leaf always passes `SHUT_RDWR`, so `SHUT_WR` needs a new or changed C leaf and a review of `native-kernels.json` and `native-abi-bindings.json`, and the Lion timer adds a `lion_reactor` import to `srpc.tcp_channel`, as in [K2](#k2). Treating peer EOF as a full close is deliberate, tested behaviour, so supporting half-close would be a design change.
- **See:** chapter 9 of this book.

<a id="k4"></a>
#### K4. The server never notices a client that vanished without closing

The client turns on kernel keepalive by default: `KeepaliveConfig::new()` sets 60 s idle, a 10 s interval and 5 probes. The server applies no keepalive to accepted connections and has no idle timer, and `rpc/server.rs` never calls `set_keepalive`. Suppose a client host crashes, loses power or is cut off by a network partition, and sends neither FIN nor RST. Its server-side connection then stays open indefinitely. The server writes only replies, so an idle connection never sends anything, and not even TCP's retransmission timeout fires. The connection's descriptor, `ServerConnection` and buffers stay allocated for the life of the Server.

- **Impact:** Long-running servers whose clients sit on unreliable networks, or get restarted by power loss, slowly fill with dead connections that hold descriptors and memory.
- **Evidence:** Read from source: `rpc/client.rs:380` (`KeepaliveConfig::new`), `rpc/client.rs:1009` and `:1058` (the client applies `set_keepalive` when it binds a channel), `rpc/server.rs:1050` (the accept callback in `Server::start`, which binds the channel without keepalive) and `rpc/tcp_channel.rs:207` (`TcpConnection::set_keepalive`, reachable through `ChannelConnectionBase::set_keepalive`).
- **Suggested change:** In the accept callback, call `set_keepalive` on the accepted proxy with the client's default values (60 s, 10 s, 5 probes). The trait method already exists, so this is body-only. Naming `KeepaliveConfig` itself in `server.rs` would add an `srpc.client` import to `srpc.server`, an `EXPECTED_IMPORTS` update. A setter on `Server` would add a field and need an ABI re-pin. An application-level idle timeout is a larger change, and it belongs with the per-connection limits in [K5](#k5).
- **See:** chapter 8 of this book.

<a id="k5"></a>
#### K5. Nothing bounds what a hostile or broken peer can hold, and the accept loop never yields

The 64 MiB frame limit is a check on stream integrity, not a memory policy, and the receive side has no per-connection resource policy beyond it. Each connection can hold one partial frame of up to 64 MiB, in a buffer that `fsr_append` grows with `Vec::resize`, so its capacity can reach about 128 MiB. The reader has no deadline for a partial frame and no idle timer. Nothing caps connections per listener or the total of inbound bytes, and each connection keeps its peak capacity for its whole life: the inbound reader's reset and compaction and the outbound trim use `clear()` and `resize()`, which keep the allocation, and nothing calls `shrink_to_fit`, so one large outbound burst (a frame of up to 64 MiB is admitted while the backlog is under 4 MiB) pins memory the same way. The reader and the writer yield after 16 operations per poll, but the accept driver loops until `EAGAIN` with no budget. Each accepted connection's tasks are spawned on the same thread and run only after the accept poll returns. A sustained storm of new connections therefore keeps the poll thread inside the accept task and starves the existing connections' reader and writer tasks. The listen backlog is fixed at 128 in both lanes.

- **Impact:** Servers exposed to untrusted or misbehaving peers can be driven to high memory use, or have their existing connections stalled, without the server noticing.
- **Evidence:** Read from source: `rpc/tcp_channel.rs:1292` (the loop in `tcplistener_accept_until_blocked`), `rpc/tcp_channel.rs:1901` and `:2010` (the reader and writer budgets), `rpc/tcp_channel.rs:1755` (`spawn_local` in `tcpconn_start_transport`), `rpc/tcp_channel.rs:1886` (`tcp_reader_poll`, with no deadline), `rpc/frame_codec.rs:385` (`fsr_append`), `rpc/frame_codec.rs:398` (`fsr_consume_frame`), `rpc/tcp_channel.rs:1116` (`tcpconn_trim_sent`), `rpc/frame_codec.rs:86` (`kMaxFramePayloadSize`) and `third-party/rusty-cpp/include/rusty/net/tcp.hpp:561` (the C++ lane's default backlog of 128; Rust's `std` uses the same).
- **Suggested change:** As a body-only change, give the accept loop a budget: for example, after 64 accepts it calls `wake_by_ref` and returns `Pending`, as the writer does. After consuming or trimming to empty, shrink an inbound or outbound buffer whose capacity exceeds a threshold (for example to 64 KiB), the outbound one in `tcpconn_trim_sent` itself, because a foreign sender's write-through trims there without waking the writer; releasing the buffers of closed connections belongs to [K1](#k1). Configurable limits need new fields and an ABI re-pin: a server-side inbound frame cap below 64 MiB, a partial-frame or idle deadline driven by a Lion timer, a connection cap, and the backlog, which also needs a `listen(2)` C leaf and a native-kernel review because `std`'s `bind` fixes it at 128. None of these changes touches the wire format.
- **See:** chapter 7 of this book.

<a id="k6"></a>
#### K6. TCP_NODELAY is never set, so Nagle's algorithm can hold back small frames

No production socket sets `TCP_NODELAY`. `srpc_tcp_socket_open` creates a plain socket, and `tcp_connect_socket` sets only `O_NONBLOCK`. The accept step calls only `set_nonblocking`, and lion-net registers descriptors without setting any socket option. The legacy C++ code set the option on client sockets and on the listening socket (commits 2da1b3b and f60f0b0 removed it). With Nagle on, a small frame sent while an earlier small segment is still unacknowledged waits for that ACK. A peer with nothing to send may delay the ACK by tens of milliseconds. This can happen to pipelined requests queued behind a slow fiber or deferred handler, to one-way frames, and to replies from separate writer drains. The cork (`kTcpWriteThroughIdleUs`) is SRPC's own batching and does not depend on Nagle. The cork's test sets `TCP_NODELAY` on its own socket only so it can count segments.

- **Impact:** Tail latency may rise for pipelined or one-way traffic behind slow handlers. The effect has not been measured.
- **Evidence:** Read from source: `rpc/srpc_connect.c:55` (`srpc_tcp_socket_open`), `rpc/tcp_channel.rs:1471` (`tcp_connect_socket`) and `rpc/tcp_channel.rs:1395` (`tcplistener_accept_step`). The only `setsockopt` calls in the native kernels are the four keepalive leaves at `rpc/srpc_connect.c:131`. The cork's test sets the option at `tests/helpers/tcp_cork.rs:106`.
- **Suggested change:** Add a one-syscall C leaf, `srpc_tcp_set_nodelay(fd)`, shaped like the keepalive leaves. Call it after a successful connect and on each accepted socket, or once on the listening socket, whose setting accepted sockets inherit. The leaf adds an extern declaration to `srpc.tcp_channel` and needs a review of `native-kernels.json` and `native-abi-bindings.json`. Before making it the default or a factory option (a new `TcpFactory` field, so an ABI re-pin), measure p50 and p99 with a few requests in flight behind a handler that sleeps about 10 ms. Neither benchmark has that scenario today: rpcbench reports only throughput, and `scripts/run_rpc_echo_bench.sh` measures a fast inline handler, so add it first, for example to the Rust echo benchmark.
- **See:** chapter 13 of this book.

#### Smaller items

- <a id="k7"></a> **K7. The TCP sender builds its frame header inline, outside the verified codec.** `tcpconn_send_frame` copies `encoded_size.to_ne_bytes()` into the outbound buffer itself, while the Verus-specified `frame_codec_write_header`, and `frame_codec_encode_into`, which calls it, have no production caller, so the proven write and peek round trip covers the receive path but not the bytes TCP sends. Suggested: write the header with `frame_codec_write_header` on the 4-byte slot (`TCP_MAX_FRAME_PAYLOAD_SIZE` already bounds the size), which leaves the wire bytes unchanged but touches the hot send path, so check the emitted C++, the ABI and both throughput benchmarks. (`rpc/tcp_channel.rs:727-764`, `rpc/frame_codec.rs:160`; read from source)
- <a id="k8"></a> **K8. The auto-installed TCP factory's connect timeout is fixed.** `Client::connect` and `Server::start` install a `TcpFactory` with the default 5,000 ms connect timeout and never expose it, and `set_connect_timeout_ms` takes `&mut self` although factories live behind an `Arc`, so changing the timeout means building and installing your own factory. A timeout of 0 or less is a separate bug ([K13](#k13)), and the discarded keepalive result is [K66](#k66). Keep the timeout in an atomic or take it at construction, and add a `Client` setter (new public API, so a C++ ABI change; the server's factory only listens, so its connect timeout is never used). (`rpc/tcp_channel.rs:610` (`TcpFactory::set_connect_timeout_ms`), `rpc/client.rs:1670` (`Client::connect`); read from source)
- <a id="k9"></a> **K9. Transport errors lose their detail.** When `flush()` meets a hard send error, it marks the connection closed, and whichever transport task sees the latch first (the reader, when the flush ran inside `on_frame`) retires it with `on_closed(None)` and no `on_error`, so the error disappears. The error mappers also disagree (`ECONNABORTED` is `ConnectionReset` through `io_kind_to_channel_error` but `Internal` through the two errno mappers, and `EHOSTUNREACH` is `AddressInvalid` at connect but `Internal` on send and receive), and `on_error` messages carry no errno. Record the errno from `flush` in `send_error_` and report it through `on_error` and as the `on_closed` reason (deliberately updating the pinned `flush_failure_still_delivers_one_reentrant_close_callback` test), merge the two errno mappers into one function (both are pinned rows in `ABI_SPECS`, so dropping one is an ABI re-pin), and align `io_kind_to_channel_error`, which sees only an error kind, with it. (`rpc/tcp_channel.rs:894`, `tcpconn_flush`; `rpc/tcp_channel.rs:297`, `:646`, `:1437`; read from source)
- <a id="k10"></a> **K10. The raw channel API has lifecycle traps.** A handler that closes its connection inside `on_frame` still receives the rest of the decoded batch; frames that arrive before `on_frame` is installed, as they can after a connect from a thread other than the poll thread, are consumed and dropped; and a `send_frame` that races `close()` can strand its bytes yet return `None`. Dropping a connection or listener proxy without calling `close()` leaves the socket open and its callbacks running. Check `closed_` before each frame and again under the outbound gate in `send_frame` (body-only), keep frames buffered until `on_frame` is set, and treat a `Drop` that closes as needing an ABI review, since it adds C++ destructors. (`rpc/tcp_channel.rs:980`, `tcpconn_deliver_frames`; `rpc/tcp_channel.rs:728`, `tcpconn_send_frame`; `rpc/tcp_channel.rs:258`, `TcpChannelShim`; read from source)
- <a id="k11"></a> **K11. `FiberChannel::recv_frame` waits forever if the channel closed before `bind_callbacks`.** TCP's one-shot `on_closed` latch is consumed even when no callback is installed, and `bind_callbacks` never checks `ch.is_closed()`, so after an early EOF, `recv_frame` waits with no deadline. The direct client binding guards this case; `replace_fiber_channel` does not. At the end of `bind_callbacks`, set `closed_` when `ch.is_closed()` is true (body-only), and add a test that closes the channel before binding. (`rpc/fiber_channel.rs:82`, `bind_callbacks`; `rpc/client.rs:1006`, `replace_fiber_channel`; read from source)
- <a id="k12"></a> **K12. A signal during the connect wait fails the connect.** A non-blocking connect usually returns `EINPROGRESS`, loopback included, and under a positive connect timeout (the default is 5000 ms) it then waits for the socket to become writable in `srpc_tcp_wait_writable_once`, a single `poll` call. If the connecting thread handles a signal during that wait, `poll` fails with `EINTR`; Linux never restarts `poll` after a signal handler, even one installed with `SA_RESTART`. `tcp_connect_socket` treats every failed wait as final and closes the socket without waiting again, and `connect_errno_to_channel_error` has no arm for `EINTR`, so in both lanes `TcpFactory::connect` reports `ChannelError::Internal` and `Client::connect` returns `107`, with nothing that names the signal. A timer, profiler or child-exit handler can therefore fail a connect to a healthy peer. In `tcp_connect_socket`, wait again when the wait fails with `EINTR` (`TCP_ERR_INTERRUPTED`), for the time remaining on the monotonic clock the module already reads (`crate::basetypes::Time::now(true)`), and report a timeout once none remains. This is body-only: the C leaf, its reviewed hash and the C++ ABI stay as they are. Add a test that signals the waiting thread, through a handler installed with `SA_RESTART`, during a connect to a listener whose backlog is full, and expects a timeout only after the full connect timeout. (`rpc/srpc_connect.c:90`, `srpc_tcp_wait_writable_once`; `rpc/tcp_channel.rs:1480` and `:1486`, `tcp_connect_socket`; `rpc/tcp_channel.rs:1437`, `connect_errno_to_channel_error`; `rpc/client.rs:2876`, `clientconn_connect_factory_for_binding`; read from source)
- <a id="k13"></a> **K13. A connect timeout of 0 fails every pending connect, and sockets are not always close-on-exec.** `set_connect_timeout_ms(0)`, or any negative value, does not mean "no timeout": a connect that returns `EINPROGRESS` fails with `Internal`. Client sockets are created without `SOCK_CLOEXEC` in both lanes, and so are the C++ lane's listening and accepted sockets, so a process that forks and execs leaks them into the child, and in the C++ lane a child holding the listening port blocks a restart. Treat a timeout of 0 or less as an infinite wait or reject it in the setter, pass `SOCK_CLOEXEC` in `srpc_tcp_socket_open` (a native-kernel review), and fix `rusty::net` upstream to use `SOCK_CLOEXEC` and `accept4`. (`rpc/tcp_channel.rs:1480`, `tcp_connect_socket`; `rpc/srpc_connect.c:56`; `third-party/rusty-cpp/include/rusty/net/tcp.hpp:564`, `:656`; read from source)
- <a id="k14"></a> **K14. Inbound compaction and outbound copying do more work than needed.** The reader appends up to 16 full 64 KiB reads, about 1 MiB, before it decodes, and `fsr_consume_frame` then moves the whole remainder to the front each time the read position passes 64 KiB, about 7.5 MiB moved per 1 MiB batch of small frames (arithmetic, not measured). `send_frame` also zero-fills and then copies the payload byte by byte while holding the outbound mutex that other threads' sends wait on. Compact once per receive, or only when the read position passes half the buffer, and copy with `extend_from_slice` or `copy_nonoverlapping`; both are body-only, and `bench/` should measure them before either is adopted. (`rpc/frame_codec.rs:420`, `fsr_consume_frame`; `rpc/tcp_channel.rs:760`, `tcpconn_send_frame`; read from source)
- <a id="k15"></a> **K15. `update_mode(fd, NO_CHANGE)`, or a `poll_mode()` that returns `NO_CHANGE`, turns on both read and write handling.** `NO_CHANGE` is -1, with every bit set, and only the value `handle_write` returns is filtered. `poll_driver_update_mode` and `poll_driver_add` store the mode unmasked, so the `add_proxy` adapter dispatches writes nobody asked for, and it can spin while the socket stays writable. Ignore `NO_CHANGE` in `poll_driver_update_mode` and mask stored modes to `READ | WRITE`; this is body-only. (`reactor/reactor.rs:4894`, `poll_driver_update_mode`; `reactor/reactor.rs:4837`, `poll_driver_add`; read from source)
- <a id="k16"></a> **K16. The in-memory transport does not reproduce TCP's close behaviour.** `InMemoryChannel::close` notifies only the peer, while TCP's close also fires the closer's own `on_closed`; in memory, `is_closed` becomes true on both halves once either side closes, while on TCP each half reports its own latch, which the peer's close sets only when the reader sees the EOF. A null payload with a nonzero size is delivered as an empty frame, where TCP returns `Internal`. The peer-only close is a documented contract pinned by `close_is_peer_only_idempotent_and_kills_both_directions`, so the cost is test fidelity for raw channel users, and aligning the two is a contract change. (`rpc/inmemory_channel.rs:184`, `InMemoryChannel::close`; `rpc/inmemory_channel.rs:319`, `inmemory_channel_send_frame`; read from source)
- <a id="k17"></a> **K17. The channel modules carry vestigial code.** `tcpconn_send_frame` keeps a branch on a flag that is always false, `extended_header_flag`, inside the inline header write that [K7](#k7) would replace, so a change to the header layout has to be made in two places; `TcpListener::self_weak_` is written but never read (a C++ test pins its offset and an ABI row its setter); and the in-memory `channel_error_*` transmute helpers may be unnecessary. Drop the dead branch together with [K7](#k7)'s change. Try removing the helpers on a fresh transpile, which also drops their five pinned `ABI_SPECS` rows, and remove `self_weak_` only in a deliberate commit that re-pins the layout and ABI. (`rpc/tcp_channel.rs:737`, `tcpconn_send_frame`; `rpc/tcp_channel.rs:365`; `rpc/inmemory_channel.rs:30`; read from source)
- <a id="k18"></a> **K18. Comments in `pollable_proxy.rs` still describe the retired TCP pollable proxies.** The `PollableBase` rustdoc and the comment on `PollableSharedTarget` say that TCP keeps its descriptor lease through its pollable proxies or proxy factories, and the rustdoc on `make_pollable_proxy_from_typed_arc` tells transports with independently closable descriptors to use "their dedicated registration factories"; today TCP keeps the lease in its reader, writer and accept tasks. Rewrite the three comments. Only the third one is emitted into `srpc.pollable_proxy.cppm`, so fixing it changes the generated C++ text, but not the ABI. (`rpc/pollable_proxy.rs:5`, `:23`, `:85`; read from source)
- <a id="k19"></a> **K19. `PollReady` is described as live, but nothing uses it.** The `epoll_wrapper` module comment says `PollMode` and `PollReady` are the interest and readiness masks of `PollableBase` registrations, but no runtime code produces or consumes `PollReady`; only `tests/epoll_wrapper_rust.rs` names it. Correct the comment to say that `PollReady` is kept for custom code and for the C++ surface. Removing the namespace instead would drop its three constants, which are pinned ABI symbols. (`reactor/epoll_wrapper.rs:7`; read from source)
- <a id="k20"></a> **K20. The high-descriptor connect test checks only the C leaf, and it makes a hard descriptor limit of at least 1401 a requirement of the whole gate.** `native_connect_tests::connect_wait_accepts_a_descriptor_above_fd_setsize` duplicates a fresh socket with `F_DUPFD` onto the lowest free descriptor from 1400 up and calls `srpc_tcp_connect_once` and `srpc_tcp_wait_writable_once` on it directly, against a listener that accepts. It covers the wait's success case at a high descriptor, but not `tcp_connect_socket`, through which the TCP factory connects, and not the timeout path, which `canonical_connect_times_out_when_the_accept_queue_is_full` covers only at a low descriptor. To open descriptor 1400 the test raises the soft `RLIMIT_NOFILE`, and when the hard limit is below 1401 it fails with "this test needs at least 1401" rather than skipping. `cargo test --all-targets` runs it in the source gate and again in `check_rust_independence.py`'s copied tree, and the `srpc` library target depends on that gate, so on a host or container whose hard limit is 1024 the Rust lane and every C++ build fail. `CLAUDE.md` (next to its `net.core.rmem_max` note) and chapters 1 and 16 of this book state it. Add a case that fills descriptors 0 to 1023 so that `tcp_connect_socket` itself gets a high descriptor, including a full-backlog listener that expects the timeout result. (`rpc/tcp_channel.rs:2373-2396` (the test: `F_DUPFD` at `:2382`, the leaf calls at `:2388` and `:2390`), `rpc/tcp_channel.rs:2254-2268` (`allow_descriptor`), `rpc/tcp_channel.rs:1465` (`tcp_connect_socket`) and `:1480-1485` (its wait and timeout result), `rpc/tcp_channel.rs:1534` (`tcp_factory_connect_socket` calls it), `rpc/tcp_channel.rs:2330` (the low-descriptor timeout test), `CMakeLists.txt:767-776` and `:804`, `scripts/check_rust_independence.py:579-581`, `CLAUDE.md:505-511`; read from source)

### Server

<a id="k21"></a>
#### K21. A truncated request or reply aborts the whole process

The server drops a request frame only when its body is completely empty, and replies `22` only when a complete xid is followed by fewer than four bytes for the rpc id. Any other short input reaches a decoder that panics. A body whose first byte announces a longer `v64` xid (the single byte `0x80` announces two bytes) fails the varint tail read. A fixed-width argument that is cut short fails `read_or_abort`. Both call `verify_at`, which ends in `panic_any`. Over TCP the request is decoded inside the reader task's poll, which an armed `PollTaskUnwindAbort` guards, so the panic aborts the process. An ordinary (`reg_rpc`) handler decodes its arguments inside a fiber whose entry point is an `extern "C"` function, so its panic cannot unwind and aborts on every transport, the in-memory channel included. Over the in-memory channel, header and fast-handler panics instead unwind into the thread that sent the frame. The `failed()` check that generated wrappers make before calling `reject_malformed_request` never fires for truncation. `DecodeError` has only `None` and `InvalidUtf8`, and the only decoder in the canonical sources that records an error is the Rust `String` decoder on invalid UTF-8 in a complete string. A truncated `String` panics like any other value. The client has the same weakness: it decodes the reply header's three varints with no length check, so a short reply from a server aborts a TCP client process.

- **Impact:** Any peer that can open a TCP connection can kill a server process, with every connection and service on it, by sending five bytes. A version-skewed or buggy client can do the same by accident, and a misbehaving server can kill its clients.
- **Evidence:** Measured: over real TCP, the frame with size 1 and body `0x80` killed the server with SIGABRT after a panic at the `v64` tail read, and an `i64` argument cut to 0 or 3 bytes aborted it on both the fast and the fiber path (the fiber path at the no-unwind boundary of `fiber_task_entry_thunk`). A real `Client` given an empty, one-byte or xid-only reply aborted too, while over the in-memory channel only the `reg_rpc` case aborted. Code: `rpc/server.rs:1358` (`sconn_decode_request_and_dispatch`, the only length check before the xid decode), `misc/serializable.rs:763` (`v64` deserialize tail read), `misc/serializable.rs:733` (`read_or_abort`), `misc/serializable.rs:680` (`DecodeError`), `base/debugging.rs:148` (`verify_failed`), `rpc/tcp_channel.rs:1879` (`TcpReaderTask::poll`), `reactor/reactor.rs:4472` (`Drop for PollTaskUnwindAbort`), `reactor/reactor.rs:5456` (`fiber_task_entry_thunk`), `rpc/client.rs:3007` (`clientconn_decode_response_for_binding`). The generated C++ has the same check and decoders; that lane was not run.
- **Suggested change:** First, a header guard that is expected to be body-only. In `sconn_decode_request_and_dispatch`, peek byte 0 and require `remaining() >= SparseInt::buf_size(byte0)` before decoding the xid. If it fails, log and drop the frame, or close the connection as a protocol violation. Give the client's reply decode the same guard for all three header fields. Second, make decoding fail soft. Add a `DecodeError::Truncated` variant, and have `read_or_abort` and the `v32`/`v64` first-byte and tail reads zero-fill, record that error and return instead of calling `verify_at`. The existing `failed()` → `reject_malformed_request` path then answers `22`. The client's reply decoders, `deserialize_from` (`rpc/client.rs:306`) and the generated proxy wrappers (`pylib/simplerpcgen/lang_cpp.py:261`), never check `failed()`, so they need that check too ([K71](#k71), [K127](#k127)); without it a truncated reply payload decodes as zero-filled values instead of panicking. Reporting the failure from `deserialize_from` changes the signature of that exported template, which has no pinned symbol, and the proxy side is a generator change. The fail-soft step changes the C++ surface of `srpc.serializable` (a new enumerator, and a changed meaning for `read_or_abort`, whose symbol stays), so its ABI expectations must be re-measured, and it replaces the `#[should_panic]` pin in `tests/idempotency_rust.rs:76`. The C++ `std::string` and STL container decoders (`misc/serializable_support.hpp:91`) read through the canonical `deserialize_bytes_with` and `deserialize_counted`, so C++ IDL services get the same error without a header change. The wire format does not change. Two related problems are separate entries in this chapter: length prefixes that drive allocations ([K68](#k68)), and container loops that keep running after a failure ([K67](#k67)). The loop fix must land with this step, because once reads stop panicking a truncated container runs its full advertised count of iterations. Add tests that send `0x80`, a truncated argument and a short reply over TCP and expect a `22` reply or a dropped frame, with the process still serving.
- **See:** chapters 1, 7, 9, 10 and 15 of this book; chapter 4 of the C++ book.

<a id="k22"></a>
#### K22. Shutdown never stops dispatch on connections that are already accepted

`stop_accepting` closes only the listener, and `drain` only watches the pending-request counter. `sconn_decode_request_and_dispatch` checks only that its own connection is not CLOSED. It never reads the shutdown phase, and `RpcServiceContext`, the only server-wide state dispatch can see, carries no phase or admission flag. Requests that arrive on accepted connections are therefore decoded, counted, dispatched and answered through DRAINING, CLOSING and STOPPED, until the `Server` is dropped. Under steady traffic from existing clients, `drain` either runs to its budget or returns at a momentary zero while new requests keep arriving. `graceful_shutdown` discards `drain`'s result and runs the shutdown hooks anyway, so the hooks run while handlers are in flight and while new ones keep starting. Apart from a peer's close, a transport error or a handler that closes its own connection, accepted connections close only when `Drop for Server` closes them.

- **Impact:** No point in the shutdown sequence guarantees that no handler runs. A hook that releases state the services use races with live handlers, which in C++ can be a use-after-free. Clients that keep sending can also keep a drain from completing.
- **Evidence:** Measured: during `graceful_shutdown(300)` with one slow handler in flight, requests on an existing connection were still answered, the drain timed out, and both hooks ran while the slow handler was running. After `graceful_shutdown` returned with the phase STOPPED, the same connection still got answers on both the fiber and the fast path, while a new connection was refused (`111`). Code: `rpc/server.rs:1344` (`sconn_decode_request_and_dispatch`), `rpc/server.rs:230` (`RpcServiceContext`), `rpc/server.rs:917` (`stop_accepting`), `rpc/server.rs:937` (`graceful_shutdown` discards the drain result), `rpc/server.rs:809` (`Drop for Server`, the only place the server itself closes accepted connections).
- **Suggested change:** Share an admission flag through `RpcServiceContext`, as `drop_heartbeat_replies` already is (`Arc<AtomicBool>`), and set it in `stop_accepting` and `drain`. Once it is set, dispatch still answers heartbeats but replies to every other request with a distinct error code instead of dispatching it. Choose the code with the client's circuit breaker and retry policy in mind. Have `graceful_shutdown` close or half-close the accepted connections after the drain and before the hooks, through the graceful close of [K3](#k3) so that replies still queued are sent, and return the drain result. The new flag changes the `RpcServiceContext::new_` and `Server` constructor ABI rows, a new error constant adds an `ABI_SPECS` row, and returning the drain result changes `graceful_shutdown`'s C++ signature (its pinned symbol stays, since the return type is not mangled). The error travels in the existing reply header, so the wire format does not change. Add a test that sends a request after `stop_accepting()` and `drain()` and expects the error reply.
- **See:** chapters 9 and 15 of this book; chapters 3 and 8 of the C++ book.

<a id="k23"></a>
#### K23. A registration collision silently removes another service's handlers

The generated `__reg_to__` registers each method with `reg_rpc` or `reg_fast_rpc`. On the first failure it jumps to `err:` and calls `svr.unreg()` for every method id of the service. That includes the id that just failed with `SERVER_ERR_ALREADY_EXISTS` (17), which belongs to the service registered earlier, and `Server::unreg` removes a mapping and its fast-path entry without checking who owns them. `Server::reg_service`, `reg_service_proxy` and `reg_service_typed` then discard the status that `__reg_to__` returns and store the service anyway, without a log line. Registering the same generated service twice therefore removes every handler of the first registration, and two services that share one id lose that id from the earlier service. Callers of the lost methods get error 2 (`SERVER_ERR_NO_ENTRY`). The server logs one "no handler for rpc_id" warning per id, at call time rather than at startup. A hand-written Rust `__reg_to__` loses its status the same way, without the rollback.

- **Impact:** Servers that register services from several generated headers, or register one twice by mistake. A collision needs a programmer error or a rare random-id clash between separately generated headers. When it happens, a working service stops answering and startup reports nothing.
- **Evidence:** Read from source: `pylib/simplerpcgen/lang_cpp.py:312-328` (emit_service_and_proxy: `goto err` and the unconditional `unreg` list), `rpc/server.rs:880-886` (reg_rpc returns 17), `rpc/server.rs:897-900` (unreg removes unconditionally), `rpc/server.rs:861-878` and `rpc/server.rs:1172-1180` (reg_service, reg_service_proxy and reg_service_typed ignore the status), `rpc/server.rs:1412-1421` (sconn_decode_request_and_dispatch replies `SERVER_ERR_NO_ENTRY`).
- **Suggested change:** In the generator, unregister only the ids that this call registered, for example by counting successful steps and unregistering those in reverse. This is a generator-only change with no srpc ABI cost; regenerate headers over the old ones so that their ids are kept. In `Server`, log the service index and the code whenever `__reg_to__` returns nonzero. That changes function bodies only, and the dual-compile gate should confirm that `ABI_SPECS` does not move. Returning the `i32` to the caller would change three exported signatures and needs a deliberate `srpc.server` re-pin. Add a test that registers service A, then a service with a colliding id, and asserts that A still dispatches and that the failure is reported.
- **See:** chapter 8 of the C++ book; chapters 1 and 9 of this book.

<a id="k24"></a>
#### K24. `Server::start` assumes the address is UTF-8 without checking

`Server::start` is an `unsafe fn` whose stated contract is only that `bind_addr` is null or a NUL-terminated C string that stays readable for the call. It passes the pointer to `server_dsl_addr_to_string`, which measures the string and then builds a `&str` with `core::str::from_utf8_unchecked`, justified by the comment "an address string is ASCII by construction". Nothing enforces that. A caller who follows the documented contract and passes bytes that are not valid UTF-8, for example an address read from a raw byte config value, creates a `&str` that is not valid UTF-8. That breaks the invariant every string operation may assume, so the `to_string` that copies it and each later use can have undefined behaviour. The string is then stored in the service context, passed to the listener's `listen` and formatted into log lines. The client side does the same conversion with `String::from_utf8_lossy`, so the two endpoints disagree. In the C++ lane the generated code builds a `std::string_view`, which carries no UTF-8 requirement, so the problem is specific to Rust.

- **Impact:** Rust programs that start a server from an address they did not write as a literal. A valid host:port string is always ASCII, so ordinary use is unaffected, but the safety contract that callers are told to uphold is not sufficient, and `server_dsl_addr_to_string` is itself a public `unsafe fn` with the same gap.
- **Evidence:** Read from source: `rpc/server.rs:992` (`Server::start`) states the contract and calls the helper at `rpc/server.rs:1001`; `rpc/server.rs:536` (`server_dsl_addr_to_string`) calls `from_utf8_unchecked` at `rpc/server.rs:544`; `rpc/client.rs:2826` (`clientconn_addr_to_string`) copies the bytes and converts with `String::from_utf8_lossy` at `rpc/client.rs:2847`.
- **Suggested change:** copy the client's spelling: collect the bytes and convert with `String::from_utf8_lossy`, which is known to transpile, or use a checked `core::str::from_utf8` and have `start` log and return `-1` on invalid input. The lossy conversion keeps every signature, so the exported symbols stay the same and only the generated function body changes. The checked variant keeps them too if `start` validates the bytes itself; if `server_dsl_addr_to_string` instead reports the failure through a new return type, its exported signature changes, which is a C++ ABI change. The weaker alternative is to add "valid UTF-8" to the Safety sections of both functions. This is a proposal; it has not been tested.
- **See:** chapters 1 and 9 of this book.

<a id="k25"></a>
#### K25. A reply the transport refuses is lost without a log line or an error

`sconn_reply` builds the reply, and `sconn_dispatch_response_frame_via_channel` throws away the result of `send_frame`. TCP refuses a reply in three cases: the connection is closed (`ConnectionReset`), the frame is larger than 64 MiB (`Internal`), or the connection's outbound buffer already holds at least its high-water amount, 4 MiB by default (`WouldBlock`). The third is ordinary backpressure. It happens when a client pipelines requests faster than it reads replies, or when replies are much larger than their requests. The connection stays open, and the reply disappears without a log line or a counter. A frame accepted below the mark is appended whole, so the real bound is the mark plus one frame of up to 64 MiB, although the comment above the check calls this backpressure "strictly bounded". On the client side a request refused this way fails at once with an I/O error. `ClientConnection::request_with_admission` with a positive admission timeout behaves differently. It is private in Rust and a public member template in the generated C++. Called from a running fiber (otherwise it returns `22`), it keeps the encoded frame and retries the send while the channel answers `WouldBlock`, sleeping the fiber for at most 1 ms between attempts, and when the timeout runs out it completes the returned future with `11` ([K49](#k49) covers the rest of its contract, [K62](#k62) how send failures reach the circuit breaker). `ChannelConnectionBase` has no writable or low-water notification, so that loop and a raw channel user who gets `WouldBlock` alike can only retry on a timer, and `TcpConnection::set_outbound_high_water` takes `&mut self` while both production paths put the connection in an `Arc` and return only a channel proxy, so no caller can tune the limit on a live connection. The reader task never looks at the outbound backlog, so it keeps decoding and executing new requests whose replies are dropped the same way. On the poll thread a reply never writes through: it waits in the buffer until the writer task runs after the poll that sent it.

- **Impact:** The handler has run, possibly with side effects, but the caller sees only a timeout: `110` after the future's budget (1 s by default). A `request_async` callback keeps its slot until the connection closes. The server leaves no trace to diagnose. The closed-connection case is benign, because the client's teardown completes its futures with `ENOTCONN`. Neither a raw channel user nor `request_with_admission` has an efficient way to wait for room: the admission loop sends again after each sleep of at most 1 ms for as long as the channel answers `WouldBlock`, up to its timeout.
- **Evidence:** Read from source: `rpc/server.rs:1493` (`sconn_dispatch_response_frame_via_channel`, `let _ = ... send_frame`), `rpc/tcp_channel.rs:748` (`tcpconn_send_frame`, `WouldBlock` at the high-water mark), `rpc/tcp_channel.rs:51` (`kTcpConnectionOutboundHighWaterDefault`), `rpc/tcp_channel.rs:1886` (`tcp_reader_poll`, up to 16 reads of 64 KiB per poll with no backlog check), `rpc/client.rs:3030` (`clientconn_decode_response_for_binding`; an async slot is freed only by a reply, a failed send or the disconnect drain), `rpc/client.rs:2310` (`clientconn_request_inner`, `Err(5)` on any send failure when the admission timeout is zero), `rpc/client.rs:1519` (`request_with_admission`, not `pub`), `rpc/client.rs:2192` (`22` off a fiber), `rpc/client.rs:2262`, `:2281` and `:2284` (the retry loop and its sleep of at most 1 ms), `rpc/client.rs:2296` (`11` when admission times out), `rpc/tcp_channel.rs:745` (the "strictly bounded" comment), `rpc/channel.rs:74` (`ChannelConnectionBase`), `rpc/tcp_channel.rs:179` (`set_outbound_high_water`), and `rpc/tcp_channel.rs:1587` and `:1419` (where `tcp_factory_connect` and `tcplistener_accept_step` create the connection).
- **Suggested change:** As a first step, log refused replies, which is expected to be body-only; a per-connection rate limit or a counter needs new state on `ServerConnection`, which changes its C++ layout. For `Internal`, send a header-only error reply so the client fails at once. For `WouldBlock`, either close the connection so pending calls fail promptly with `107`, or, as a transport change, stop reading while the outbound buffer is above the high-water mark, which turns the drop into real backpressure. An error reply uses the existing header, so the wire format does not change. Separately, make the limit configurable at creation, either as a `TcpFactory` setting copied into each connection or as an atomic with a `&self` setter reached through a new `ChannelConnectionBase` method, and add an optional low-water callback that the writer fires once the queue drops below half the mark, which `request_with_admission` could wait on instead of sleeping in 1 ms steps; each is a field, layout or vtable change and needs an ABI re-pin. Correct the "strictly bounded" comment at `rpc/tcp_channel.rs:745`. Add a test in which a client pipelines requests whose replies total more than 4 MiB without reading them, and expect an error or a close rather than a silent timeout.
- **See:** chapters 7, 9, 13 and 15 of this book.

<a id="k26"></a>
#### K26. Repeated or out-of-order lifecycle calls silently skip or repeat shutdown steps

The shutdown phase machine mishandles later calls in three ways. First, `drain` waits only when the phase is RUNNING or STOP_ACCEPTING. From DRAINING onward it returns at once, reporting only whether the counter is zero at that moment, so a drain retried after a timeout never waits again. A `graceful_shutdown` after an explicit `stop_accepting()` and `drain()` also skips its own drain. Second, `drain` called from RUNNING moves the phase to DRAINING without closing the listener. `stop_accepting` acts only in RUNNING, so after that neither it nor `graceful_shutdown` closes the listener, and new connections are accepted and served until the `Server` is dropped. The repository's own `drain_waits_for_a_real_inflight_request` test uses this order. Third, `graceful_shutdown` has no phase guard and never consumes the hooks, so every call runs every hook again and moves the phase from STOPPED back through CLOSING. `Drop` runs no hooks. For a very large timeout, `timeout_ms * 1000` also overflows: in a debug Rust build it panics, and in release Rust and in the generated C++ it wraps.

- **Impact:** A shutdown routine that retries a drain, calls `drain` before `stop_accepting`, or reaches `graceful_shutdown` twice loses its guarantees without any error. Hooks run with requests still pending, hooks run twice (which a hook that frees resources may not survive), or the listener stays open.
- **Evidence:** Measured: after `drain(200)` timed out, a second `drain(2000)` and then `graceful_shutdown(2000)` each returned after 0.0 ms, and the hook ran while the handler was still in flight; three `graceful_shutdown(0)` calls ran each hook three times. After `drain(0)` from RUNNING, new clients still connected and got answers after `stop_accepting()` and after `graceful_shutdown()`. Code: `rpc/server.rs:616` (`server_drain_impl`, early return), `rpc/server.rs:631` (sets DRAINING), `rpc/server.rs:918` (`stop_accepting` acts only in RUNNING), `rpc/server.rs:935` (`graceful_shutdown`, no phase guard), `rpc/server.rs:662` (`server_run_shutdown_hooks` iterates without consuming), `rpc/server.rs:633` (`timeout_ms * 1000`; the overflow is read from source, not run).
- **Suggested change:** Let `drain` keep waiting while the phase is DRAINING, and return at once only in CLOSING and STOPPED. Have `graceful_shutdown` return at once when the phase is already CLOSING or STOPPED, or take the hook list with `mem::take`. Use `saturating_mul` for the timeout. These are expected to be body-only. For a `drain` from RUNNING, either log and refuse, or perform `stop_accepting` first. The latter needs `&mut self`, which drops the `const` from `drain`'s C++ signature and moves its ABI row. Add tests in which a failed `drain(0)` is followed by a waiting `drain`, and two `graceful_shutdown` calls run each hook once.
- **See:** chapter 9 of this book; chapter 4 of the C++ book.

<a id="k27"></a>
#### K27. A second `Server::start` orphans the first listener or breaks the server

`start` has no already-started guard. A second call takes the pending registration tables, which are empty unless services were registered after the first start. It then publishes a new `RpcServiceContext` and binds a new listener. If the bind succeeds (port 0 or a different address), assigning `channel_listener_field` drops the first listener's box without calling `close()`. Neither `TcpListenerChannelShim` nor `TcpListener` has a `Drop`, and the accept task holds its own `Arc`, so the first listener keeps accepting into the old context. `stop_accepting` and `graceful_shutdown` close only the new listener. After the `Server` is dropped, the old port still accepts, closing each connection at once, until the poll thread ends. If the bind fails, for example on the same fixed address, `ctx_field` becomes `None`. `addr()` and `for_each_service()` then panic on `unwrap`, and services registered since the first start are lost. The first listener stays installed in that case, so `stop_accepting` still closes it. A failed first `start` loses its registrations the same way: `start` moves the services and both RPC tables into the new context before it creates and binds the listener, and drops that context on failure, so a retried `start` without re-registering serves an empty table and answers every request with `2` (`SERVER_ERR_NO_ENTRY`).

- **Impact:** Code that calls `start` again, to retry or to restart a server object, either leaks a port and a listener that shutdown cannot reach, leaves a server whose accessors panic, or, after a failed start, serves an empty dispatch table.
- **Evidence:** Measured: after a second `start("127.0.0.1:0")` returned 0, the first port kept serving the first context's services through `stop_accepting()` and `graceful_shutdown()`, and was released only by `PollThread::shutdown`. A second `start` on the same fixed address returned -1, after which `addr()` and `for_each_service()` panicked and the service registered after the first start was unreachable. The failed first `start` is read from source, not run. Code: `rpc/server.rs:992` (`Server::start`, no guard), `rpc/server.rs:981` (`Server::addr`), `rpc/server.rs:1183` (`Server::for_each_service`), `rpc/server.rs:1005` (takes the pending tables), `rpc/server.rs:1040` and `rpc/server.rs:1121` (clear `ctx_field` when listener creation or the bind fails), `rpc/server.rs:1125` (overwrites `channel_listener_field`), `rpc/tcp_channel.rs:546` (`TcpListenerChannelShim`, no `Drop`).
- **Suggested change:** Return -1 without side effects when a context or listener already exists. On a failed bind, on a first `start` as on a later one, move the services and tables back into the pending fields and leave the previous state untouched. The context cannot simply be built after `listen`, because a successful `listen` starts the accept task (`rpc/tcp_channel.rs:557`) and the accept callback installed before it already holds the context (`rpc/server.rs:1046`). Both are expected to be body-only. Giving the TCP listener shim a `Drop` that closes it would also stop the leak, but it is expected to add destructor rows to the C++ ABI.
- **See:** chapter 9 of this book; chapter 8 of the C++ book.

<a id="k28"></a>
#### K28. Address parameters are typed `*const i8`, which is not `c_char` on aarch64

`Server::start` and `Client::connect` take `*const i8`, and `rpc/client.rs` exports its own `pub type c_char = i8`. On aarch64 Linux, a target `build.rs` accepts and the fiber kernel supports, `core::ffi::c_char` is `u8`. There, `CString::as_ptr()` and `c"...".as_ptr()` yield `*const u8`, and passing them without `.cast()` does not type-check. The repository's own Rust tests do exactly that: 49 uncast `start` and `connect` call sites in 17 `tests/*_rust.rs` files, plus two in `bench/src/bin/rpc_echo.rs` (lines 83 and 86). So `cargo test` cannot build on aarch64. In C++ the parameters are `const int8_t*`, so every caller casts its string. The unchecked UTF-8 conversion that `Server::start` applies to the same address is a separate entry ([K24](#k24)).

- **Impact:** Rust callers and the test suite on aarch64 fail to compile, and every C++ caller needs a cast. x86_64 builds are unaffected, the library itself casts where it calls these functions, and callers have a one-token workaround (`.as_ptr().cast()`).
- **Evidence:** Measured: with `core` and `alloc` built for `aarch64-unknown-linux-gnu`, a type-level probe failed with E0308 ("expected `*const i8`, found `*const u8`") for both `server.start(address.as_ptr())` and `client.connect(address.as_ptr(), true)`, while the `.cast()` form compiled. The same check over the test files found 49 uncast sites (22 `start`, 27 `connect`); the full crate was not built for aarch64. Code: `rpc/server.rs:992` (`Server::start`), `rpc/client.rs:1670` (`Client::connect`), `rpc/client.rs:176` (the `c_char` alias), and `bench/src/bin/rpc_echo.rs:83` and `:86` (the two bench call sites).
- **Suggested change:** Without touching the ABI: write `.as_ptr().cast()` at the test and bench call sites. Longer term, add a safe `&str` entry point for Rust callers (the `connect_str` that [K39](#k39) proposes, and a `Server` counterpart), which lowers to `std::string_view` as `server_parse_port`'s parameter already does, and keep the raw form for C++. This adds ABI rows. Alternatively, retype the parameters to `core::ffi::c_char`, which changes the emitted `const int8_t*` and needs a measured re-pin. `&CStr` is not an option, because the transpiler lowers `CStr` to an alias of `std::string` and its methods do not lower.
- **See:** chapters 1, 7, 8, 14 and 15 of this book; chapter 13 of the C++ book.

#### Smaller items

- <a id="k29"></a> **K29. A dropped `DeferredReply` sends nothing, and a sent one still holds its request.** If a handler drops the handle without calling `reply()` or `reply_error()`, `Drop` only runs the cleanup callback, so the caller waits out its budget (`110`) and a `request_async` caller holds its slot until disconnect. After a reply is sent, the request and its pending-request guard live until the handle drops, so `drain` keeps counting answered requests. Proposed: on drop, send a header-only error and log a warning when no reply was sent, release the guard right after sending (making sure a moved-from C++ handle cannot fire), and update the test that pins the silent drop (`tests/rpc_reliability_rust.rs:138`). (`rpc/server.rs:482` (`Drop for DeferredReply`), `rpc/server.rs:440` (`DeferredReply::reply`); read from source)
- <a id="k30"></a> **K30. `reg_rpc` accepts the reserved heartbeat id and unchecked service indices.** Registering `kInternalHeartbeatRpcId` returns 0, but dispatch answers that id as a heartbeat before the service lookup, so the handler never runs. `svc_index` is never checked against the service vector: a wrong index dispatches to another service, and an out-of-range one panics at `services[svc_index]`, which aborts on a poll thread or in a fiber. Proposed: reject the reserved id with `22`, and have `start` fail with -1 when a registered index is out of range. (`rpc/server.rs:880` (`Server::reg_rpc`), `rpc/server.rs:1388` and `rpc/server.rs:1429` (`sconn_decode_request_and_dispatch`), `rpc/server.rs:1324` (`sconn_dispatch_in_fiber`); read from source)
- <a id="k31"></a> **K31. Unknown rpc ids and empty frames grow a global set and flood the log.** Every distinct unknown rpc id goes into a process-wide `Mutex<HashSet>` that is shared by all servers and never shrinks, and each new one logs a WARN line. Every empty frame logs a WARN with no deduplication, and the logger writes and flushes stdout synchronously on the poll thread. Proposed: cap the set (for example at 1,024 ids, then log one "further ids suppressed" line) and rate-limit the empty-frame warning, both expected to be body-only; optionally close a connection that keeps sending such frames, which needs per-connection state. (`rpc/server.rs:1314` (`g_rpc_id_missing`), `rpc/server.rs:1358` (`sconn_decode_request_and_dispatch`); read from source)
- <a id="k32"></a> **K32. Each request hashes its rpc id twice and makes several small allocations.** Dispatch looks the id up in `rpc_to_service` and then again in `fast_rpc_ids`, both with the default SipHash hasher; the migration plan's performance notes put the first lookup alone at 3 to 6.6% of server CPU. The fast path also allocates a `Box<Request>`, a copy of the body, a boxed source proxy, a boxed `PendingRequestGuard` with its own `Arc` clone, and the reply's sink plus a boxed sink proxy. Proposed: keep one map from id to (index, fast flag) with an integer hasher or a small sorted `Vec`, and store the guard inline in `Request`; this changes the `RpcServiceContext::new_` and `Server` constructor rows and `Request`'s layout, so benchmark it with `scripts/run_rpc_echo_bench.sh --compare` and rpcbench before adopting it. (`rpc/server.rs:1397` and `rpc/server.rs:1427` (`sconn_decode_request_and_dispatch`); read from source)
- <a id="k33"></a> **K33. `IdempotencyCache` scans linearly and has no in-flight state.** `lookup` and `store` walk a `VecDeque` under the mutex and move the hit to the front with an O(n) remove, never using `IdempotencyKeyHash` (the `large()` preset allows 100,000 entries), while the counters and config are `Cell`s, so callers need an outer lock anyway. A retry that arrives while the first attempt is still running is a miss, and `is_expired` uses `wrapping_add`, so `ttl_ms = u64::MAX` expires every entry at once. Nothing in the library uses the cache; if it is kept, index it with a hash map plus an LRU list, add a `begin(key)` step that returns hit, in-flight or miss, and use `saturating_add`, which changes a pinned test; the new index changes the pinned `#[repr(C)]` layout, and `begin` adds ABI rows. (`rpc/idempotency.rs:261` (`IdempotencyCache::lookup`), `rpc/idempotency.rs:156` (`CachedResponse::is_expired`); read from source)
- <a id="k34"></a> **K34. `RpcError` does not classify the codes the server sends.** The server replies with raw errno values (`2` for an unknown id, `22` for a short or malformed request), and `clientconn_map_system_error` has no branch for `2`, so it becomes `UNKNOWN_ERROR`. The protocol band (`INVALID_MESSAGE`, `UNKNOWN_RPC_ID`, `MARSHALLING_ERROR`) and `is_retryable_error` have no caller in the library outside `rpc/errors.rs` (only tests use them), and inside the library the mapper sees only client-side connection errors. Proposed: give the mapper explicit branches for the server's reply codes (`2` to `UNKNOWN_RPC_ID`), or retire the unused variants and predicate, which would move `srpc.errors` ABI rows. (`rpc/client.rs:3072` (`clientconn_map_system_error`), `rpc/errors.rs:49` (`RpcError`'s protocol band); read from source)
- <a id="k35"></a> **K35. Server code carries dead state, an avoidable `unsafe` window, and a Rust `wait_for_shutdown` that nothing can wake.** `ServerConnection::count` is never read, `new()` ignores its socket argument, the accept path installs the self-weak and binds the channel through two `unsafe` casts of `Arc::as_ptr`, `start` ends in an unreachable `verify_at(false)`, and its `make_listener` error message formats the constant `"unknown"`. In Rust, `Server` is neither `Send` nor `Sync` (a `Cell` phase and non-`Send` hooks), so no other thread can call `do_shutdown` while the owner blocks in `wait_for_shutdown`. Proposed: build the connection with `Arc::new_cyclic` and call `bind_channel` after construction, made `&self` (its ABI row gains `const`), drop the dead fields at the next ABI re-pin, and give Rust callers a cloneable shutdown handle (new ABI rows). (`rpc/server.rs:1076` (the accept callback in `Server::start`), `rpc/server.rs:908` (`Server::wait_for_shutdown`); read from source)
- <a id="k36"></a> **K36. A comment in `server.rs` gives `v64` the wrong length.** The comment above the empty-body check in `sconn_decode_request_and_dispatch` says a `v64` is 1 to 8 bytes. The encoder writes 1 to 7 or 9 bytes, and the decoder accepts 1 to 9, including the historical 8-byte form. Fix the comment. (`rpc/server.rs:1356`, `sconn_decode_request_and_dispatch`; read from source)

### Client

<a id="k37"></a>
#### K37. The connection pool closes busy connections because in-flight requests count as failures

`ClientPool` decides whether a connected client is healthy from `ConnectionMetrics::success_rate_percent()`, which is `requests_completed * 100 / requests_sent`. `requests_sent` grows when a request is published, before its reply, and `requests_completed` grows only for a reply whose error code is 0. So a request still waiting for its reply, a reply carrying an application error code (a lookup that returns ENOENT, say), and a request failed by teardown all count against the client. The counters are lifetime totals for the `Client`, shared across reconnects, and the pool never resets them. Once a client has sent `min_requests_for_health` requests (default 10) and its rate is below `unhealthy_threshold_percent` (default 50), `get_client` skips it. It reconnects only FAILED or DISCONNECTED clients, never a CONNECTED one, so when no client for the address qualifies it calls `close()` on every client for that address and dials `min_connections` new ones. `close()` fails every pending future, async callback and queued request of the old client with 107. The fresh clients start with zero counts, so the same load repeats the cycle. `remove_unhealthy_clients` and `remove_all_unhealthy` close clients above the configured minimum by the same test.

- **Impact:** Any pool user who pipelines requests or shares a pooled client between threads. If a client has sent 10 or more requests, fewer than half have been answered, and no other client for that address is healthy or can be reconnected (always so with the default single connection per address), the next `get_client` tears down the connection that carries them, and every outstanding request fails with 107. A service whose normal replies include non-zero codes keeps having its pooled client replaced, and loses the work in flight each time. Code that still holds the old `Arc<Client>` finds it closed.
- **Evidence:** Measured: with 26 requests sent, 10 answered and 16 outstanding (success rate 38%), the next `get_client` returned a new client, the old one went to DISCONNECTED, and all 16 held futures completed with 107. With 26 sequential replies carrying error 2, the client was replaced as well, and the replacement was replaced again after 26 more. Control runs at 52% and above kept the same client. Code: `rpc/connection_metrics.rs:79` (`success_rate_percent`), `rpc/client.rs:3087` (`clientpool_is_client_healthy_with`), `rpc/client.rs:2256` (`clientconn_request_inner`, the body of `clientconn_request_via_channel`, counted as sent at publish), `rpc/client.rs:3045` (`clientconn_decode_response_for_binding`, only error 0 counts as completed), `rpc/client.rs:3439` and `rpc/client.rs:3462` (`clientpool_get_client`, close all and redial), `rpc/client.rs:1712` (`Client::close`).
- **Suggested change:** Judge health on finished outcomes only, for example completed / (completed + transport failures + timeouts), preferably over a recent window, and count transport-class errors rather than application reply codes. In `get_client`, never close a CONNECTED client that has requests in flight; fall back to the least-bad client instead. Done inside the existing functions, this is a behaviour change with no ABI change. A new metrics accessor would add an `srpc.connection_metrics` ABI row, and redefining `success_rate_percent` changes what a public metric means. Add a test that parks more than 10 requests on a pooled client, calls `get_client`, and asserts that the same client comes back and no parked future completes with 107.
- **See:** chapter 8 of this book.

<a id="k38"></a>
#### K38. ClientPool::get_client holds the pool lock while it reconnects and dials

`clientpool_get_client` takes the pool-wide `state_` mutex, which every address shares, and holds it for its whole body. Under that lock it calls `Client::try_reconnect_if_needed` on each FAILED or DISCONNECTED client it reaches before finding a usable one, and that runs `clientconn_reconnect` on the caller's thread: one immediate attempt, then up to `max_retries` more separated by `Time::sleep` back-off. With the default policy (`conservative()`: 5 retries, 1 s initial delay, multiplier 2, jitter between 0.5 and 1.5 times), the sleeps alone come to about 31 s nominally (15.5 to 46.5 s), plus each dial's connect time, up to the TCP factory's 5 s connect timeout against an address that does not answer. With `ReconnectPolicy::aggressive()`, `max_retries` 0 means unlimited, and the loop does not end while the backend is down. If no client qualifies afterwards, `get_client` closes them all and makes up to `min_connections` blocking connects (it stops at the first failure), still under the lock. When a connection's own auto-reconnect thread already owns the attempt, the pool's reconnect returns BUSY at once. The long stall therefore needs a client whose auto-reconnect has given up (FAILED), or one the user closed (DISCONNECTED; the pool's reconnect clears the abort flag). While it lasts, `get_client` for every other address blocks, and so do `total_client_count`, `address_count` and the health and idle sweeps. Separately, `lb_state` gains an entry for every address ever requested and never loses it.

- **Impact:** One dead backend can freeze the whole pool for half a minute or more, or indefinitely with `aggressive()`. Requests to healthy backends wait behind it. A program that closes a pooled client and later asks the pool for that address while that backend is down triggers the full schedule under the lock.
- **Evidence:** Measured: with a user-closed client cached for a down address A, `get_client(A)` took 33.9 s and returned nothing, and a concurrent `get_client(B)` for a healthy address took 33.6 s instead of the usual 1–3 µs. With A in FAILED state the figures were 31.1 s and 30.8 s. Code: `rpc/client.rs:3409` (`clientpool_get_client` takes `state_`), `rpc/client.rs:3450` (reconnect under the lock), `rpc/client.rs:3472-3486` (dials under the lock), `rpc/client.rs:1808` (`Client::try_reconnect_if_needed`), `rpc/client.rs:2160-2167` (`clientconn_reconnect`, retry loop with `Time::sleep`), `rpc/client.rs:2091` and `rpc/client.rs:2107` (BUSY check, abort flag cleared), `rpc/reconnect_policy.rs:72` (`ReconnectCalculator::should_retry`, 0 means unlimited), `rpc/tcp_channel.rs:593` (5 s connect timeout), `rpc/client.rs:3416` (`lb_state` insert with no removal).
- **Suggested change:** Choose candidates under the lock, release it, reconnect or dial, then re-lock and recheck before publishing the result. Better still, do not run the back-off schedule inside `get_client`: make one attempt at most (for example with a no-retry calculator) or return only clients that are already usable, and leave the back-off to the connection's auto-reconnect thread. Remove the `lb_state` entry whenever the cache entry goes. These are body-only changes with no ABI change. Add a test with two addresses, one dead and holding a user-closed client, that asserts `get_client` for the live address returns within a small bound.
- **See:** chapter 8 of this book.

<a id="k39"></a>
#### K39. `Client::connect` is a safe function that reads through a raw pointer

`Client::connect(&self, addr: *const i8, client: bool)` is a safe `pub fn`. It passes the pointer through `ClientConnection::connect` to `clientconn_addr_to_string`, also a safe `pub fn`, which reads bytes until it finds a NUL. Safe Rust can therefore cause undefined behaviour by passing a dangling, freed or unterminated pointer, in a crate that otherwise denies `unsafe_code`. `clientconn_connect_via_factory` and `make_write_archive` take raw pointers the same way. `Server::start` takes the same kind of argument and is `pub unsafe fn` with a `# Safety` section. A comment on `clientconn_addr_to_string` records a measured reason for not marking it `unsafe`: doing so wraps every call site in an `unsafe` block, which changes the generated C++, so `clippy::not_unsafe_ptr_arg_deref` is allowed instead. A safe entry point already exists, `clientpool_connect_client(&Arc<Client>, &str)`, which builds an owned NUL-terminated buffer. It always passes `client = true`, which loses nothing because nothing reads that flag, but it is a pool helper rather than a `Client` method, and the book's examples call `connect` directly.

- **Impact:** Rust callers. The usual `CString::as_ptr()` call on a live `CString` is fine. A pointer from a dropped `CString`, or a byte buffer without a terminator, compiles without `unsafe` and reads out of bounds. C++ callers have only the normal C-string contract.
- **Evidence:** Read from source: `rpc/client.rs:1670` (Client::connect), `rpc/client.rs:2820-2848` (clientconn_addr_to_string and the comment recording the emitter measurement), `rpc/client.rs:2850` (clientconn_connect_via_factory), `rpc/client.rs:2560-2561` (make_write_archive), `rpc/client.rs:3349-3353` (clientpool_connect_client), `rpc/server.rs:988-992` (Server::start is `unsafe`).
- **Suggested change:** Keep the raw-pointer form for the C++ surface and add a safe Rust front end, for example `Client::connect_str(&self, addr: &str, client: bool)`, which builds the terminated buffer the way `clientpool_connect_client` does. Then use it in the book's examples. That gives Rust callers a sound path but leaves `connect` itself a safe function that reads a raw pointer. Only marking `connect`, `clientconn_addr_to_string`, `clientconn_connect_via_factory` and `make_write_archive` `unsafe fn`, each with a `# Safety` section, and accepting the measured C++ change, removes the hole, because all four are public and safe Rust can call any of them. Either way the emitted C++ changes. A new `pub fn` is an `ABI_SPECS` and provider-total ratchet edit, and an `unsafe` marking changes the generated call sites. Taking `&CStr` directly is blocked for now, because the type map spells `CStr` as `std::string` and its methods do not lower (`rpc/client.rs:2834-2837`).
- **See:** chapters 1, 2, 8, 14 and 15 of this book.

<a id="k40"></a>
#### K40. request_with_options retries only attempts that time out

The coordinator that `request_with_options` starts (on its own OS thread, one per call) retries an attempt only when that attempt's `wait_with_options()` returns false, which happens only when the attempt's wait times out. Every other outcome ends the whole request at once with that attempt's code. That covers a reply with any non-zero error code, whether an application error or a 104 or 110 sent back by the server. It covers the 107 that connection teardown writes into every pending future, so an idempotent request in flight when the connection resets fails, although auto-reconnect would let a retry succeed moments later. It also covers a submission error from `conn.request`: 16 (circuit open), 107 (disconnected with buffering off or FAIL_FAST), 11 (queue rejection) or 5 (send failure). An attempt submitted while disconnected under the default QUEUE buffering waits in the queue, times out and is then retried. The coordinator never consults `is_retryable_error`. In practice `with_retry`, `fast()` and `patient()` protect against slow or lost replies and nothing else.

- **Impact:** Users who mark a request idempotent and set `max_retries` to ride out transient failures (a connection reset, a server-side transient error) get exactly one attempt in those cases, and must write their own retry loop around the call.
- **Evidence:** Measured: under `with_retry(3, 300)`, a handler that replied with error 42, 104 or 110 ran exactly once, and the request ended with that code, `retry_count` 0 and no retry counted. Under `with_retry(3, 100)`, a handler that never replied ran four times (three retries) and the request ended with 110 / RESPONSE_TIMEOUT. The teardown and submission-error cases were not run under a retrying policy; they are read from source. Code, all in `clientconn_request_with_options` unless named: `rpc/client.rs:2719-2726` (a ready attempt ends the request), `rpc/client.rs:2699-2704` (a submission error goes to `finish_terminal`), `rpc/client.rs:2729-2753` (the retry branch runs only after a timed-out wait), `rpc/client.rs:577` (`Future::wait_with_options`), `rpc/client.rs:1189-1192` (`notify_pending_futures` sets 107 and marks the future ready), `rpc/client.rs:2645` (one thread per call).
- **Suggested change:** When `idempotent` is set, treat transport-class outcomes as retryable, judged by where the code came from rather than by its number (a handler's reply can carry 104 or 110 too): the 107 that teardown writes into an attempt already sent, and submission errors 107 and 5, optionally waiting for auto-reconnect within `total_timeout_ms`. Keep application codes terminal unless the caller opts in; a per-request list of retryable codes would change `RequestOptions`, a `repr(C)` struct, so that part is a C++ ABI change. Separately, drive the coordinator from attempt completion plus a poll-thread deadline instead of a dedicated OS thread per call (the private `Future::add_completion_callback` already exists), and move the serialized arguments instead of cloning them. The retry-policy and threading changes are body-only. Add a test in which an idempotent `request_with_options` issued across a server restart succeeds after auto-reconnect.
- **See:** chapters 8, 11, 13 and 14 of this book; chapters 4, 7 and 10 of the C++ book.

<a id="k41"></a>
#### K41. An outstanding async callback can take another request's reply

`request_async` stores its callback in slot `xid % 16384` of `pending_cb_slots_`, and the slot keeps no xid. The reply decoder takes whatever callback sits in slot `xid % 16384` first, and looks in the `pending_fu_` map only when that slot is empty. Every request kind draws its xid from one per-connection counter, and an async callback has no expiry: only its reply, a failed dispatch or teardown clears it. So while an async request Y is outstanding, the reply to any future-based request X with X ≡ Y (mod 16384) goes to Y's callback, with X's error code and payload. X stays in `pending_fu_` and its waiter times out with 110. Y's own reply later matches neither table and is dropped. A second `request_async` that lands on an occupied slot is refused with 16 (BUSY) instead. Heartbeat probes would collide the same way, but nothing sends them today ([K63](#k63)). The table is preallocated for every connection: 16384 entries, 384 KiB in Rust (each slot is a 24-byte `Option<Option<Box<dyn FnMut>>>`) and at least 768 KiB in generated C++, where each `rusty::Function` takes at least 48 bytes. Teardown scans all of it.

- **Impact:** Programs that mix `request_async` with `request` or `request_with_options` on one connection, when an async request can stay unanswered while about 16,000 other xids are issued (a slow handler, a lost reply, a server that never answers). The wrong payload reaches the wrong callback with no error, and an unrelated request fails with a spurious timeout.
- **Evidence:** Measured: with async request xid 0 outstanding, the reply to future request xid 16384 (value 5555) was delivered to the async callback. The future never became ready and ended with 110 after one second, and the later reply to xid 0 (value 7777) was dropped. Code: `rpc/client.rs:3029-3033` (`clientconn_decode_response_for_binding`, slot taken before the map with no xid check), `rpc/client.rs:2499-2523` (`clientconn_request_async`), `rpc/client.rs:743` (slot type), `rpc/client.rs:1162-1168` (`detach_pending_futures`, full scan).
- **Suggested change:** Store `(xid, callback)` in each slot and take it only when the stored xid equals the reply's xid; otherwise fall through to `pending_fu_`. Alternatively, replace the array with a map keyed by xid, which also removes the per-connection preallocation, the full scan at teardown and the BUSY-on-collision rule. The wire format does not change. The element type of a `ClientConnection` field and the return type of the exported `make_prefilled_cb_slots` do, so the `srpc.client` ABI rows must be re-measured with the dual-compile gate, although the struct size probably stays the same. Add a test: leave one `request_async` unanswered, issue 16384 future requests, and assert that the colliding future gets its own payload and the callback is not invoked.
- **See:** chapters 2, 7 and 8 of this book.

<a id="k42"></a>
#### K42. A timed-out future is not final: a late reply, a close or the retry coordinator rewrites it

When a wait on a `Future` times out, `timed_wait` marks it timed out and stores 110, but nothing removes the request from `pending_fu_`. If the reply arrives later, the decoder removes the entry and writes the server's error code and payload into the future without checking the timed-out flag, and `notify_ready` leaves `ready` false. So `get_error_code()` can return 110 first and 0, or the server's code, afterwards. `get_reply()`, which never reports a timeout, returns the late payload. A close overwrites the code with 107 in the same way. The common pattern `if !future.wait_with_options() { return Err(future.get_error_code()); }` therefore returns `Err(0)` when the reply lands between the two calls. If the reply never arrives, the entry stays registered ([K47](#k47)). The future that `request_with_options` returns is rewritten the same way by its coordinator thread, which never checks the timed-out flag: when an attempt completes, it writes that attempt's error code into the future, and the reply when that code is 0, and when the chain fails, `finish_terminal` overwrites the error code, the timeout type and the retry count. The coordinator also sets the returned future's `timeout_ms` to 0, so a wait on it falls back to the fixed one-second default ([K46](#k46)), and a caller who does not call `set_options` on it reaches this state whenever the chain runs longer than one second. The `FutureAttr` callback runs only for a ready future, so it never fires after a timeout. That includes the retry coordinator's terminal timeout, which sets the timed-out flag before `notify_ready`, so a C++ caller who passed an attribute with a callback to `ClientConnection::request_with_options` (the field is public in the generated C++; `Client::request_with_options` always passes an empty attribute) is never told that the request ended.

- **Impact:** Code that reads `get_error_code()` or `get_reply()` after a timeout can treat a timed-out request as successful, or a successful one as failed. Callers of `request_with_options` that read the returned future after their own wait timed out are exposed the same way. C++ callers that rely on the completion callback never hear about timeouts.
- **Evidence:** Measured: a plain future whose wait timed out at 300 ms read 110. After the reply arrived at 800 ms it read 0 with the reply filled in, while `ready` stayed false and the timeout type stayed RESPONSE_TIMEOUT. On the future that `request_with_options` returns, a caller's wait timed out at 300 ms and read 110; after the reply arrived at about 800 ms, the same future reported error 0 and carried the reply, while `get_timeout_type()` still said RESPONSE_TIMEOUT and `ready()` stayed false. The callback behaviour, the coordinator's overwrite on a failed chain and the returned future's one-second wait are read from source. Code: `rpc/client.rs:557` (`Future::timed_wait`), `rpc/client.rs:3029-3042` (`clientconn_decode_response_for_binding`, writes without checking the flag), `rpc/client.rs:652-673` (`Future::notify_ready`, callback only when ready), `rpc/client.rs:2662-2669` (the coordinator's `finish_terminal`), `rpc/client.rs:2719-2725` (the coordinator's path for a completed attempt), `rpc/client.rs:2636` (the returned future's `timeout_ms` set to 0), `rpc/client.rs:1189-1192` (teardown writes 107), `rpc/client.rs:602` (`Future::get_reply`).
- **Suggested change:** Make completion single-shot. The smallest step is to have the decoder skip the error-code and reply writes once the future has timed out, and to have the retry coordinator skip its own writes into a returned future that the caller's wait has already timed out (`rpc/client.rs:2720-2725` and `2666`), a body-only change. Moving the error code and reply under the `state_` lock changes the `Future` layout, which needs an ABI re-pin. Retiring the pending entry after a timeout is [K47](#k47). Fire the attribute callback on terminal timeouts too, and document that it must check `get_error_code()`. Add a test: after a wait timeout and a late successful reply, `get_error_code()` stays 110 and `pending_future_count()` is 0.
- **See:** chapters 8 and 14 of this book; chapters 10 and 13 of the C++ book.

<a id="k43"></a>
#### K43. is_idle underflows on an older timestamp and treats wall-clock time as idle

`ClientConnection::is_idle(idle_ms, current_time_ms)` computes `current_time_ms - last_activity` on `u64` with no guard. `ConnectionMetrics::uptime_ms` guards the same subtraction; `is_idle` does not. The activity stamp is CLOCK_MONOTONIC milliseconds from `clientconn_monotonic_ms_now()`, refreshed on every send and every reply. A caller time earlier than the stamp, such as one sampled just before a reply arrived on the poll thread, panics with "attempt to subtract with overflow" in a Rust build with overflow checks (the debug and test profiles; `Cargo.toml` sets no profile). In release Rust and in the generated C++ it wraps around and reads as idle. A wall-clock value in epoch milliseconds, the natural reading of "current time in milliseconds", is far larger than any monotonic stamp, so every active client reads as idle. The public `Client::is_idle` shows this directly. Through the pool sweeps (`close_idle_clients`, `close_all_idle`), only clients above `min_connections` are tested, and `get_client` creates exactly `min_connections`. The sweep is therefore affected once the minimum has been lowered with `set_pool_config`. In a debug build the panic happens while the pool's `state_` mutex is held, which poisons it, so every later pool call that takes that lock panics, including `ClientPool::drop`.

- **Impact:** Pool users who lower `min_connections` with `set_pool_config` and then sweep idle clients with wall-clock time close busy clients in every build. With a timestamp slightly older than the last activity they close busy clients in release builds and in C++, and poison the pool in debug builds. Either way the closed clients' in-flight requests fail with 107. Any direct caller of `is_idle` gets wrong answers.
- **Evidence:** Measured: `is_idle(300000, epoch_ms)` returned true for clients with requests in flight. With `min_connections` lowered to 1, `close_idle_clients(addr, epoch_now)` closed two busy clients, whose held futures failed with 107. In a debug build, a timestamp older than the last activity panicked at the subtraction, and the following `get_client`, `total_client_count` and pool drop all panicked on the poisoned lock. In release the same call closed two active clients. Code: `rpc/client.rs:1545-1549` (`ClientConnection::is_idle`), `rpc/client.rs:2078` (`clientconn_monotonic_ms_now`), `rpc/client.rs:3177` and `rpc/client.rs:3192` (`clientpool_close_idle_clients` calls `is_idle` under `state_`), `rpc/connection_metrics.rs:101` (the guard in `uptime_ms`).
- **Suggested change:** Use `saturating_sub` in `is_idle`, so a time earlier than the last activity means "not idle". That is body-only, with no ABI change. Better, add sweep variants that read the monotonic clock themselves, so callers cannot pass the wrong clock; new methods add `srpc.client` ABI rows. Add a unit test with the activity stamp ahead of `now`, and a pool test that lowers the minimum and sweeps with an earlier timestamp.
- **See:** chapter 8 of this book; chapter 4 of the C++ book.

<a id="k44"></a>
#### K44. The retry coordinator miscounts in-flight requests and timeouts

Each attempt that `request_with_options` sends adds one to `in_flight_requests`, and the attempt's own path releases it: the reply, `handle_free` after a timed-out wait, or the send-failure path. The coordinator's `finish_terminal` then calls `record_request_timeout` or `record_request_failed`, and both decrement `in_flight` again. This happens on every path that ends in `finish_terminal` while the connection still exists: after the last timed-out attempt, at either total-budget check (at the top of the loop after a retry, or before a back-off sleep), and when `conn.request` returns an error, where nothing was counted as sent (16, 107, 11) or the send-failure path has already released the count (5). `decrement_in_flight` stops at 0, so each extra decrement removes a count that belongs to another live request on the same `Client`. The classification is also off. A 107 at submission maps to CONNECT_TIMEOUT, so it is counted as a timeout and the returned future reports a timed-out wait; a queue rejection (11) is counted as a timeout too; and `record_retry_attempt` runs before the total-budget check, so a retry that is never sent is still counted.

- **Impact:** `in_flight_requests()` under-reports on clients that use `request_with_options` next to other traffic. Least-connections selection in `ClientPool` and `LoadBalancer` reads that counter and favours those clients. The timeout, failure and retry counters are wrong, and a caller sees a submission refused while disconnected as a timeout.
- **Evidence:** Measured: with three unanswered requests in flight, three coordinator chains that ended in timeouts took `in_flight` from 3 to 2 to 1 to 0, while all three requests were still pending. A circuit-open rejection (16, nothing sent) took it from 1 to 0 with a live request pending. A FAIL_FAST submission while disconnected ended with `wait_with_options()` false, error 107 and timeout type CONNECT_TIMEOUT, and added one to `timed_out` although nothing was sent. Code: `rpc/client.rs:2649-2670` (`finish_terminal` in `clientconn_request_with_options`), `rpc/client.rs:2730-2734` (`handle_free`, then the terminal timeout), `rpc/client.rs:2699-2704` (submission error), `rpc/client.rs:2737-2745` (retry counted before the budget check), `rpc/client.rs:2597` (`classify_request_failure`), `rpc/connection_metrics.rs:125-133` and `rpc/connection_metrics.rs:200` (`decrement_in_flight`), `rpc/client.rs:3369-3381` (`clientpool_select`).
- **Suggested change:** In `finish_terminal`, bump only the outcome counter and leave `in_flight` alone. The counters are public atomics, so a direct increment needs no new symbol; a counter-only `ConnectionMetrics` method would add an ABI row. Count submission failures as failed rather than timed out, and give them timeout type NONE. Record a retry only when it is actually sent. The test must keep an unrelated request in flight, because the counter stops at 0 and hides the bug otherwise: run a timeout chain to completion and assert `in_flight_requests() == 1`.
- **See:** chapters 8 and 11 of this book; chapter 10 of the C++ book.

<a id="k45"></a>
#### K45. on_connected runs before Client::connect publishes the new connection

`Client::connect` builds a new `ClientConnection` and calls its `connect`, which invokes the client's `on_connected` callbacks before it returns. Only after that does `Client::connect` store the connection in its slot. So inside the callback on a first connect, `client.connected()` is false, `client.request` returns 107, and the `Client` methods that forward to the current connection and keep no staged copy (`set_buffering_config`, `set_on_server_restart`) silently do nothing. On a later explicit connect they act on the old connection, which is about to be replaced. A reconnect of the same `ClientConnection` invokes the callback after the binding is live, so only `Client::connect` is affected. That the two are not staged on `Client` at all, so that a successful explicit re-connect also drops them, is [K58](#k58).

- **Impact:** Users who configure the connection, or send a first request such as a handshake or registration, from `on_connected` (the natural place) get a silent no-op or a 107.
- **Evidence:** Measured: inside `on_connected`, `has_connection()` and `connected()` were false and `client.request` returned 107. A `set_buffering_config(BufferingConfig::disabled())` made there had no effect: after the server closed, a request was still queued. The same call made after `connect` returned took effect, and the request failed with 107. Code: `rpc/client.rs:930-937` (`ClientConnection::connect` invokes the callback), `rpc/client.rs:1699-1706` (`Client::connect` publishes afterwards), `rpc/client.rs:1853-1857` (`Client::set_buffering_config`), `rpc/client.rs:1833-1837` (`Client::set_on_server_restart`), `rpc/client.rs:2125-2126` (`clientconn_reconnect` invokes it with the binding live).
- **Suggested change:** Invoke `on_connected` from `Client::connect` after the connection is published. Keep the check that returns `CLIENT_ERR_CANCELED` when a callback replaced or closed the binding, and decide explicitly what stays published in that case. Staging those two settings is [K58](#k58). Add a test in which `on_connected` issues a request and sets buffering, and assert that both took effect.
- **See:** chapter 11 of this book.

<a id="k46"></a>
#### K46. RequestOptions::no_timeout() still times out after one second

`RequestOptions::no_timeout()` sets `timeout_ms = 0` and `total_timeout_ms = 0`. A zero `timeout_ms` makes `Future::wait_with_options` call `wait()`, which waits on the future's `timeout_` field, fixed at 1,000,000 µs at construction with no setter. The coordinator replaces an attempt's timeout only when `total_timeout_ms` is positive. A `no_timeout()` attempt that has no reply after one second therefore ends with 110 / RESPONSE_TIMEOUT. The preset has no retries and is not idempotent, so that ends the request, and since the coordinator frees the attempt, a reply that arrives later is discarded. At run time `no_timeout()` behaves like `defaults()` (1000 ms), and the unbounded branch of `Future::wait` is never taken.

- **Impact:** Callers who choose `no_timeout()` for long calls (bulk transfers, slow server operations) get a spurious 110 after one second and lose the reply, although the server finished the work.
- **Evidence:** Measured: with `no_timeout()` and a server that replied after 2.5 s, the request ended after 1000 ms with 110 / RESPONSE_TIMEOUT even when the caller allowed 10 s, and the late reply did not change that. With `timeout_ms` 5000 the same call succeeded after 2501 ms. Code: `rpc/request_options.rs:70` (`no_timeout`), `rpc/client.rs:526` (`Future::new` sets `timeout_`), `rpc/client.rs:544-553` (`Future::wait`), `rpc/client.rs:577-582` (`Future::wait_with_options`), `rpc/client.rs:2706-2718` (`clientconn_request_with_options`, attempt timeout).
- **Suggested change:** The smallest fix gives the preset an explicit large `timeout_ms`, a body-only change; the preset test (`tests/request_options_rust.rs:88`) and the dual-compile importer (`scripts/check_srpc_crate_mode.py:8442`) pin `timeout_ms == 0` and must change with it. The alternative makes `timeout_ms == 0` mean "wait until complete or closed" in `wait_with_options`. In that case the coordinator must set an explicit 1000 ms on the futures it returns (`rpc/client.rs:2636`), or a caller's default wait on the returned future would last for the whole attempt and back-off schedule instead of the documented one second. Either is a behaviour change in both lanes. With either, the caller's own default wait on the future that `request_with_options` returns still ends after one second (`rpc/client.rs:2636`) unless the caller gives it a longer budget with `set_options`. Renaming or removing the preset removes a pinned `srpc.request_options` symbol, a C++ ABI change. Add a test that runs `request_with_options(no_timeout())` against a slow handler.
- **See:** chapter 8 of this book; chapter 4 of the C++ book.

<a id="k47"></a>
#### K47. A timed-out request stays pending, and native Rust cannot release it

A plain request made with `Client::request` registers its `Future` in the connection's pending map and counts it as in flight. Its blocking waits `wait`, `get_reply` and `get_error_code` give up after one second, and `wait_with_options` after the timeout in the future's options (also one second by default); a wait that gives up marks the future timed out with error `110` and leaves the pending entry where it is. The entry leaves the map only when a reply for that xid arrives, when the connection closes, when the frame cannot be sent, or when someone calls `handle_free(xid)`. `Client::handle_free` is public, but a Rust caller cannot learn a future's xid: the `xid_` field and the `get_xid` accessor are private. A request whose reply never comes, because the server dropped it or its handler never replied, therefore stays in the map and in `in_flight_requests()` for as long as the connection stays up. `request_with_options` does not have this problem: its coordinator frees each timed-out attempt itself. C++ callers have a way out, because the generated `Future` struct exposes `get_xid()` as a public member.

- **Impact:** long-lived Rust clients that talk to a server that sometimes drops requests. Each lost request keeps one `Arc<Future>` alive until the connection closes, and `pending_future_count()` and `metrics().in_flight_requests()` keep growing. `ClientPool` with `LEAST_CONNECTIONS` ranks clients by that in-flight count, so a connection that has lost replies looks busier and busier and gets less traffic, even after its server stops losing them. Heartbeats do not help, because a live server keeps the connection open.
- **Evidence:** Measured: with no reply at all, `pending_future_count()` and `metrics().in_flight_requests()` were both still 1 two seconds after the request was sent, about 1.7 s after its wait had timed out at 300 ms. Read from source: `rpc/client.rs:557` (`Future::timed_wait`) sets only `timed_out`, the error code and the timeout type; `rpc/client.rs:526` (`Future::new`) sets the one-second budget of `wait`, `get_reply` and `get_error_code`, and `rpc/client.rs:577` (`Future::wait_with_options`) uses the options' `timeout_ms` instead; `rpc/client.rs:507` (the `xid_` field) and `rpc/client.rs:617` (`Future::get_xid`) are private; `rpc/client.rs:2255` (`clientconn_request_inner`, which `clientconn_request_via_channel` calls with an admission timeout of 0) inserts the entry and calls `record_request_sent`; the entry is removed only at `rpc/client.rs:3032` (`clientconn_decode_response_for_binding`, a reply), `rpc/client.rs:1170` (`detach_pending_futures`, close), `rpc/client.rs:2289` (`clientconn_request_inner`, a send failure), `rpc/client.rs:1198` (`fail_pending_future`, a send failure during replay) and `rpc/client.rs:1439` (`ClientConnection::handle_free`), and none of these runs when a wait times out; `clientconn_request_with_options` is the only code that frees timed-out attempts (`rpc/client.rs:2710`, `rpc/client.rs:2730`); `rpc/client.rs:3374` (`clientpool_select`) reads `in_flight_requests()` for `LEAST_CONNECTIONS`. The generated `srpc.client.cppm` declares `int64_t get_xid() const;` inside `export struct Future`.
- **Suggested change:** the smallest fix is a public `Future::xid()` (or making `get_xid` public), so Rust callers can call `Client::handle_free(fu.xid())` after giving up. The generated C++ already emits `Future::get_xid() const` and `ABI_SPECS` already pins that symbol, so making it public may leave the provider ABI unchanged, but the dual-compile gate must confirm it; a new method name such as `xid()` is an `ABI_SPECS` addition. A more complete fix is an abandon operation, such as `Client::abandon(&Arc<Future>)`, which is also an `ABI_SPECS` addition, or letting a timed-out plain wait remove its own entry and call `record_request_timeout`. The self-removing wait needs a connection handle inside `Future`, which changes its C++ layout and ABI. The retry coordinator waits on its attempts through the same `timed_wait`, so it would also have to stop recording the timeout itself in `finish_terminal` (`rpc/client.rs:2657`, where [K44](#k44) also proposes leaving the in-flight count alone), or a timed-out final attempt would be counted twice. The self-removing wait also changes late-reply behaviour: today a late reply still fills the timed-out future's error and body ([K42](#k42)), and after the change it would be dropped. This is a proposal; it has not been tested.
- **See:** chapters 8, 13, 14 and 15 of this book; chapters 4 and 7 of the C++ book.

<a id="k48"></a>
#### K48. A second `Client::connect` leaves the old connection open and its reconnect loop running

`Client::connect` builds a new `ClientConnection`. On success it swaps the new connection into the slot and drops the old one, but it does not close the old one the way `Client::close` does. The `Drop` of `ClientConnection` only sets the abort flag and fails pending work. The TCP channel shim has no `Drop`, and the transport's reader and writer tasks hold their own reference to the TCP connection. So the old socket stays open, and so does the server's connection for it; frames that arrive on it are discarded. It closes only when the peer closes it or when the client's PollThread shuts down; dropping the `Client` does not close it. Suppose the old connection was already in its automatic reconnect loop. The loop's thread holds a strong reference for the whole loop, so `Drop` never runs and the abort flag is never set. The loop keeps dialing the old address and fires the Client's shared callbacks for a connection the Client no longer uses: `on_error` for each failed dial, then `on_connected` and `on_reconnected(true)`. When it succeeds, it leaves another orphaned socket open. Separately, the backoff sleep in that loop cannot be interrupted, so after `close` a running loop can still report `on_reconnected(false)` up to one backoff delay later.

- **Impact:** Applications that fail over by calling `connect` again on the same `Client`. Each such call leaks one descriptor and one server-side connection. A stale reconnect loop can deliver misleading connection callbacks to the application's handlers for as long as the old server stays down, which is indefinitely under `ReconnectPolicy::aggressive()`, whose retry count is unlimited.
- **Evidence:** Measured: after a second successful `connect`, the server still saw the first connection open one second later, after `client.close()`, and after the `Client` was dropped. It closed only when the PollThread shut down. In a second run, the old connection was in its reconnect loop when the client connected to another server. With an unlimited retry policy and a 100 ms delay, ten `on_error` callbacks for refused dials to the old address followed within one second. When the old server returned, the orphaned loop fired `on_connected` and `on_reconnected(true)` while the Client stayed on the new connection. The socket that loop opened stayed open after `close` and after the `Client` was dropped. The code is at `client.rs:1705` (`Client::connect`), `client.rs:1712` (`Client::close`), `client.rs:793` (`Drop for ClientConnection`), `client.rs:902` (`on_binding_closed`, the spawned reconnect thread), `client.rs:2166` (`clientconn_reconnect`, backoff sleep) and `tcp_channel.rs:258` (`TcpChannelShim`).
- **Suggested change:** In `Client::connect`, retire the replaced connection the way `Client::close` does. Call `mark_closing`, which sets the abort flag, and queue a `close_binding(Some(generation))` job on the poll thread before dropping the old connection. Make the reconnect backoff interruptible. A condition variable that `mark_closing` signals adds a field to `ClientConnection`, whose C++ layout the ABI gate pins; sleeping in short slices and re-checking the abort flag avoids that. Retiring the old connection and the sliced sleep are body-only changes, and the wire format does not change. Retiring through the close path fires `on_disconnected`, and a stopped loop's `on_reconnected(false)`, through the shared callbacks after the new connection's `on_connected`, so either document those two or suppress them for a replaced connection. Add a test that connects twice and asserts that the first server sees its connection close and that no other callback fires for the old connection.
- **See:** chapter 8 of this book.

<a id="k49"></a>

#### K49. `ClientConnection::request_with_admission` has no test, reports a refused send through the future, and waits only while its fiber is resumed

`ClientConnection::request_with_admission(rpc_id, attr, admission_timeout_us, write_fn)` waits for the channel to admit a request instead of giving up when the channel answers `WouldBlock`. It shares its body, `clientconn_request_inner`, with `request`, which passes a timeout of 0. With a positive timeout the body returns `Err(22)` when no fiber is running, and it skips the disconnected request queue, so it returns `Err(107)` while the connection is down even under the default QUEUE buffering. Otherwise it encodes the frame once, publishes the future and sends; while the channel answers `WouldBlock`, it sleeps the calling fiber for at most 1 ms and sends the same frame again, until the timeout runs out. The method is not `pub`, and `Client` has no wrapper for it, so Rust code outside the crate cannot call it. The generated `ClientConnection` struct has no access specifiers, so in C++ it is a public member template, reached through `Client::connection()`. Nothing in the tree calls it: no Rust test, no C++ test and not the dual-compile importer. The shared body, retry loop included, is compiled in both lanes through `request`, but no test runs it with a positive timeout.

Its result contract differs from `request`'s. With a timeout of 0, a send that the channel refuses returns `Err(5)`, and the future is dropped without being completed. With a positive timeout, the same failure returns `Ok(fu)` with the future already completed: with 11 when the channel still answers `WouldBlock` at the deadline, and with 5 for any other channel error. The attribute's callback has then already run on the calling fiber. When a close takes the request from the pending map during the wait, the call returns `Ok(fu)` and the close completes the future with 107, possibly only after the call has returned. Only the checks made before the future is published return `Err`: 22 off a fiber, 16 while the circuit is open, and 107 when the connection is down or closed. The method's doc comment names the fiber requirement but not this contract. The 11 or 5 is also recorded with the circuit breaker, which counts neither ([K62](#k62)).

The bound on the wait holds only while something resumes the fiber. The method checks only that some fiber is running, and `Fiber::sleep` waits on a timeout event in the thread's deadline map. On a `PollThread` the driver resumes the fiber. On a thread without one, the fiber resumes only when something pumps `run_loop`. A fiber on the disk reactor or on a `Reactor::new()` passes the check but never wakes from the sleep ([K81](#k81)), so the call blocks indefinitely instead of for `admission_timeout_us`.

- **Impact:** C++ code that calls the method to ride out outbound backpressure ([K25](#k25)). A caller that switches from `request` has to read the error from the future instead of the `Err`, and its callback can run inside the call rather than later on the poll thread. A regression in the waiting path would pass both lanes' tests. Rust callers have no bounded wait for admission at all.
- **Evidence:** Read from source: `rpc/client.rs:1513-1514` (`request`, through `clientconn_request_via_channel`), `rpc/client.rs:1515-1523` (`request_with_admission`, not `pub`, and its doc comment), `rpc/client.rs:1633-1641` (`Client::request`; `Client` has no admission method), `rpc/client.rs:2176-2180` (`clientconn_request_via_channel` passes 0), `rpc/client.rs:2192-2194` (the fiber check), `:2196-2197` (circuit open), `:2200-2207` (the QUEUE branch only for a timeout of 0), `:2249-2258` (the future is published), `:2259-2285` (the retry loop: `:2265-2267` returns a future that is already complete, `:2281` caps the sleep at 1000 µs, `:2284` calls `Fiber::sleep`), `:2286-2310` (the failure branch: `:2294-2307` sets 11 or 5 on the future and returns `Ok(fu)`, `:2309-2310` returns `Err(5)` for a timeout of 0), `rpc/client.rs:670-673` (`notify_ready` runs the attribute's callback), `rpc/client.rs:1170` and `:1189-1193` (a close takes the pending futures, then completes them with 107), `rpc/client.rs:1499-1509` (`should_trip_circuit_for_error`), `rpc/client.rs:333-339` (`BufferingConfig::new`: QUEUE, enabled), `reactor/reactor.rs:923` (`Fiber::current_fiber`), `reactor/reactor.rs:938` (`Fiber::sleep`), `reactor/reactor.rs:4048-4054` (`fiber_sleep`), `reactor/reactor.rs:2966-2976` (`create_sp_timeout_event` registers on the deadline map). Generated `srpc.client.cppm:3683-3684` (the member template, next to `request`), `:6100-6101` (its body), `:4091` (`clientconn_request_inner`). A search of the tree finds `request_with_admission` and `clientconn_request_inner` only in `rpc/client.rs`.
- **Suggested change:** Make the method `pub`, or give `Client` a wrapper. It is generic, so no strong symbol is added, but confirm that with the dual-compile gate. Then add Rust tests that fill a TCP connection's outbound buffer past its high-water mark from a fiber and check three outcomes: the request is admitted once the peer reads, the future carries 11 at the timeout, and it carries 107 when the connection closes during the wait. Add a registered C++ test that calls the member, so that the generated template is instantiated and run. Write the result contract into the doc comment, and into this book once the method is `pub` (chapters 4 and 7 of the C++ book state it already): `Err` only before the future is published, the channel's refusal and the timeout as 11, 5 or 107 on the future, and a callback that can run before the call returns. For the wait, either state that the fiber must run on the thread's own reactor, driven by a `PollThread` or a `run_loop` pump, or reject a fiber missing from that reactor's registry, the check that [K81](#k81) proposes. Separately, the comments at `rpc/client.rs:1515` and `:2189` call the code "Mako-local"; describe the feature instead.
- **See:** chapter 8 of this book; chapters 4 and 7 of the C++ book.

#### Smaller items

- <a id="k50"></a> **K50. set_pool_config skips the constructor's checks.** `ClientPool::new` rejects `min_connections <= 0` and `max_connections < min_connections`, but `set_pool_config` stores any value. With `min_connections` 0, the next `get_client` for an address not yet cached creates no clients, treats that as success, and panics in `client_rand(0, -1)` on the range assertion in `randgen_range`. Apply the constructor's checks in `set_pool_config` as well. (`rpc/client.rs:2019`, `rpc/client.rs:3514`, `misc/rand.rs:30`; read from source)
- <a id="k51"></a> **K51. The two integer error vocabularies overlap on 101, 103 and 104.** Request and reply codes are errno-shaped (101 ENETUNREACH, 103 ECONNABORTED, 104 ECONNRESET), while `RpcError` gives the same numbers other meanings (CONNECTION_REFUSED, NETWORK_UNREACHABLE, HOST_UNREACHABLE), so comparing a future's code with `RpcError::X as i32` compiles and misclassifies; a connection reset (104) matches HOST_UNREACHABLE. Add a `Future::rpc_error()` helper that applies `clientconn_map_system_error` (an additive symbol); renumbering `RpcError` would change the C++ ABI. (`rpc/errors.rs:40`, `rpc/client.rs:157`; read from source)
- <a id="k52"></a> **K52. Vestigial client state still costs locks, stores and ABI surface.** `Client` keeps `time_field`, `timeout_field` (accessors with no callers) and `rpc_id_field` (written by every request, never read); `ClientConnection` keeps `host_` and `packets_` (never assigned; the heartbeat-timeout log line would print an empty host), `is_client_mode_` (written, never read), and an unused `check_server_instance` pair. The client-side `FiberChannel` binding is reached only from tests, yet every dispatch locks `fiber_channel_`. Remove these in one ABI-reviewed change, keep `Future::safe_release` and `pause()`/`resume()` (documented C++ API) or deprecate them first, and move the `FiberChannel` mode behind a test-only constructor. (`rpc/client.rs:1577`, `rpc/client.rs:762`, `rpc/client.rs:2775`; read from source)
- <a id="k53"></a> **K53. CompletionTracker is unused, and its eviction scans linearly.** No client or server code uses `srpc::completion_tracker`. Every mutating method takes `&mut self`, so it cannot be shared through an `Arc` and its three internal mutexes add nothing, and `evict_expired` calls `VecDeque::remove(i)` inside its scan, quadratic at the 100,000 default and 1,000,000 `large()` sizes. Delete the module (the canonical-module removal edit plus its ABI rows), or rebuild it on a map plus an age-ordered deque popped from the old end, taking `&self` and keyed by `IdempotencyKey` rather than a per-connection xid. (`rpc/completion_tracker.rs:234`; read from source)
- <a id="k54"></a> **K54. The C++ parity fixture occasionally leaks a client's channel proxy at exit.** **Fixed** by `ad49b7c`, a test-only change: `tests/runtime_parity_test.cc` now ends the scope of its client and server and then calls `poll->shutdown()`, which joins the poll thread, before it returns, as its Rust twin does (`tests/runtime_parity_rust.rs:131-134`). The report was a false one from LeakSanitizer, and no memory was lost: the old fixture returned from `main` while the poll thread was still running `Client::close`'s job in a fiber, and LeakSanitizer does not scan fiber stacks. [K163](#k163) records the mechanism, its measurements and what remains. An earlier version of this entry put the poll thread's teardown before the leak check and left open which owner dropped the last `PollThread` reference. The teardown came after the check's scan, while the report was being prepared (41 of 41 leaking runs whose output kept its write order), and in the old fixture that owner was the server's listener, whose reference the server's accept task dropped on the poll thread. Measured under AddressSanitizer with the old and the new fixture run interleaved: leak reports in 23 of 800 runs against 0 of 800 with default options, in 17 of 300 against 0 of 300 with `LSAN_OPTIONS=log_threads=1`, and in 100 of 100 against 0 of 100 with the client's close job held for 500 ms inside its `shutdown(2)` call. In the address-sanitizer tree, `srpc_runtime_parity` then passed 300 of 300 separate runs and the battery 35 of 35.

### Reliability layers

<a id="k55"></a>
#### K55. A half-open circuit breaker locks up when its probe ends without a success or a transport error

The circuit breaker is off by default: both the `Client` and every new connection start from `CircuitBreakerConfig::disabled()`. Once it is enabled and has tripped, the first request after `timeout_ms` moves it to HALF_OPEN and takes the single probe slot. Only `record_success`, `record_failure` or a reset frees that slot, and there is no time limit on the probe. The client calls the first two only from `record_circuit_result`, which acts on error 0 or on one of eight transport codes (32, 101, 103, 104, 107, 110, 111, 113) and ignores every other code. Many probe outcomes therefore leave the slot taken, and every later request on that connection then fails at once with 16 (`CLIENT_ERR_BUSY`). A reply with any other error, such as an application error 2 or 22, does it. So does a local timeout when the reply never arrives; a late reply still frees the slot. A probe in flight when the connection closes also stays held, because teardown completes it with 107 without recording anything. So does a probe parked in the offline queue that then expires or is torn down; parking alone is harmless, since a queued probe that is replayed and answered frees the slot. A `request_with_options` chain can lock itself out: its first attempt becomes the probe, the coordinator abandons that attempt on timeout, and the coordinator's own retry is then rejected with 16. Local failures with 5 (send failure), 16 (async slot already taken) or 107 (lifecycle race) record nothing either. Neither does a probe sent through `ClientConnection::request_with_admission` with a positive admission timeout when admission times out (11) or the send fails (5); generated C++ exposes that method as a public member, and Rust keeps it private. Reconnect reuses the same connection and does not reset the breaker. Only `Client::set_circuit_breaker` or a successful `Client::connect` resets it; short of that, the slot is freed only by a late reply, carrying 0 or one of the eight codes, to any request that is still pending. A second, smaller defect sits in the same code: any success reply that arrives in HALF_OPEN frees the slot and counts toward `success_threshold`. That includes a late reply to a request admitted before the circuit opened, so a second probe can be admitted while the first is still in flight.

- **Impact:** Any client that enables the breaker. One ordinary application error on the probe, or one probe lost during an outage, turns into a permanent outage for that connection. Every request fails with 16 without reaching the server, and this survives successful reconnects. It lasts until the application reconfigures the breaker or calls `connect` again. The only sign that this differs from a normally open circuit is that the state stays HALF_OPEN and never changes.
- **Evidence:** Measured: with the breaker tripped and the probe answered with error 2, the client rejected every request with 16 for about 30 open intervals. The state stayed HALF_OPEN, no request reached the server, and the transition counters did not move. Reply codes 22, 5, 16, 12, 1 and 9999 behaved the same. So did a probe that never got a reply, a probe torn down by a server drop (also after a successful reconnect), a queued probe whose TTL expired, and a `request_with_options` chain whose first attempt became the probe. Probes answered with 0 or with 110, 104, 107 or 111 recovered normally. `set_circuit_breaker` with the unchanged configuration cleared the error-2 and no-reply cases, and a fresh `Client::connect` cleared the server-drop case; recovery was not tried for the others. The code is at `circuit_breaker.rs:145` (`allow_request_at`, HALF_OPEN branch), `client.rs:1337` (`record_circuit_result`), `client.rs:1499` (`should_trip_circuit_for_error`), `client.rs:1174` (`notify_pending_futures`) and `client.rs:1439` (`handle_free`). The local send-failure, slot-busy, lifecycle-race and admission-failure paths are read from source only: `client.rs:2309` and `client.rs:2252` (`clientconn_request_inner`, which `clientconn_request_via_channel` calls with an admission timeout of 0), `client.rs:2300` (the positive-timeout branch of the same function, which `request_with_admission` at `client.rs:1519` reaches), and `client.rs:2520` and `client.rs:2516` (`clientconn_request_async`). The straggler-success case was shown on the `CircuitBreaker` type alone, not through a client.
- **Suggested change:** Release the probe on every terminal outcome. In HALF_OPEN, treat a reply with any code other than 0 or a transport code as "probe finished, still HALF_OPEN" and free the slot. Free it, or record a failure, from teardown, queue expiry, `handle_free`, the slot-busy, send-failure and admission-failure paths, and the lifecycle early returns. As a backstop, count a probe older than `timeout_ms` as failed, so the breaker reopens and later admits a fresh probe. Count only replies to requests admitted in HALF_OPEN toward `success_threshold`, which means tying the probe to its xid. Do not simply make 5 trip the breaker; [K62](#k62) maps the channel error instead. The plain request path, the async path and replay report 5 for every send error, and the TCP send path fails for a full outbound buffer and for an oversized frame, not only for a closed connection (`tcp_channel.rs:727`, `tcpconn_send_frame`). With a positive admission timeout, `request_with_admission` reports 11 only for a buffer that is still full when the timeout ends, and 5 for every other send error. A probe timestamp or xid field changes the C++ layout of `CircuitBreaker`, which the ABI gate pins, and a new release method adds `srpc.circuit_breaker` symbols. The wire format does not change. Add client-level tests for a probe answered with error 2 and for a probe that is pending when the connection closes.
- **See:** chapters 11 and 14 of this book.

<a id="k56"></a>
#### K56. Timed-out requests in the offline queue are still sent after reconnect, one copy per retry

Buffering is on by default (QUEUE, enabled, 30 s TTL). A request made while the connection is down is therefore serialized into the offline queue, and its future is kept in `queued_fu_`. A caller's wait timing out does not remove it. A `request_with_options` coordinator releases each attempt that times out with `handle_free`. That call removes the xid only from the in-flight map, so the queued copy survives, and each retry queues another copy. If the connection comes back within the TTL, replay sends every copy still in `queued_fu_`; the default policy reconnects on its own. The server then runs the operation once per abandoned attempt, after the caller has already been told 110, and nobody waits for the replies. With `idempotent` false the coordinator makes only one attempt, but that attempt is still replayed after its failure was reported. A plain future behaves the same way: its queued copy is sent, and its error code changes from 110 to 0 when the reply arrives.

- **Impact:** Every client that keeps the default buffering and issues requests during an outage. Retries are allowed only for idempotent operations, so the extra executions are legal, but they are wasted and surprising. For a non-idempotent call, the caller is told the request failed while the server still executes it once after reconnect. A recovering server receives a burst of duplicates for every call that was retried during the outage.
- **Evidence:** Measured: during an outage, three requests each returned 110 to their callers: a coordinator with two retries, a non-idempotent coordinator and a plain request. After the library's automatic reconnect, the server executed the operation five times: three copies of the first request and one of each of the others. The plain future's error code changed from 110 to 0. A separate defect in the same queue can expire a freshly queued request at once ([K61](#k61)). The code is at `client.rs:1439` (`ClientConnection::handle_free`), `client.rs:2730` (`clientconn_request_with_options`), `client.rs:2355` (`clientconn_queue_request`) and `client.rs:2373` (`clientconn_replay_pending_for_binding`).
- **Suggested change:** When the coordinator abandons an attempt, remove its xid from `queued_fu_` as well as from the in-flight map. Replay already skips a queued request whose future is gone (`client.rs:2432`). Take the `queued_fu_` lock on its own, not inside the in-flight-map guard, to respect the lock order documented at `client.rs:728`. Alternatively, submit coordinator attempts with fail-fast semantics and let the coordinator's own retry policy cover the outage; a separate submission entry point or parameter for that adds `srpc.client` symbols that the ABI gate pins. For plain futures, consider skipping the replay of a queued request whose future has already timed out. The `queued_fu_` removal and the replay skip are body-only changes with no ABI or wire-format effect. Add a test that runs a retried request while disconnected, reconnects, and counts the server's executions.
- **See:** chapters 8, 11, 14 and 15 of this book; chapters 4 and 10 of the C++ book.

<a id="k57"></a>
#### K57. LEAST_LATENCY sends all pool traffic to one client, and the only latency recorder double-counts

The reply path calls `record_request_completed`, which records no latency, and nothing in the library calls `record_request_completed_with_latency`. So `avg_latency_us()` is 0 for every client. The LEAST_LATENCY loop in `clientpool_select` skips only clients with no completions, so it picks the first client in pool order that has any completion, or index 0 when none has. `get_client` starts its scan at that index, so that client takes every request while it stays healthy. A client that has completions but no samples (average 0) beats every sampled client. Even when every client is sampled, the lowest average takes all picks, with no spreading. The only method that records a latency sample, `record_request_completed_with_latency`, also counts a completion and decrements the in-flight count, which the reply path has already done. Calling it once per reply doubles the completion count, pushes `success_rate_percent` above 100, undercounts in-flight work and halves the reported average latency.

- **Impact:** A `ClientPool` configured with LEAST_LATENCY gets no load spreading at all. An application that records samples with that method corrupts the counters that health checks and LEAST_CONNECTIONS rely on, so a client with many outstanding requests can be judged healthy.
- **Evidence:** Measured: with no completions anywhere, client 0 got all 30 picks. After one ordinary completion on client 2, client 2 got all 30. With clients 0 and 1 sampled (averages of 370 to 380 µs) and client 2 completed but unsampled, client 2 got all 30. Recording one sample after each of ten replies gave `sent=10 completed=20` and `success_rate_percent=200`, with an average latency below the recorded minimum. The code is at `client.rs:3046` (`clientconn_decode_response_for_binding`), `client.rs:3383` (`clientpool_select`), `connection_metrics.rs:112` (`record_request_completed_with_latency`) and `connection_metrics.rs:88` (`avg_latency_us`). `load_balancer.rs:110` (`lb_select_least_latency`) repeats the same selection logic.
- **Suggested change:** Record a send timestamp per request, in `Future` and beside each async slot, and record the latency in the reply path. That changes the C++ layout of `Future`, and of `ClientConnection` if the slot table changes; the ABI gate pins both. A cheaper first step is to have LEAST_LATENCY fall back to round-robin or random selection while no client has samples, which is body-only, and to add a latency-only recorder that leaves the completion and in-flight counters alone, which adds a `srpc.connection_metrics` symbol that the ABI gate pins. Either way, spread picks among clients with similar averages instead of sending all traffic to the minimum.
- **See:** chapters 8, 11 and 13 of this book; chapter 4 of the C++ book.

<a id="k58"></a>
#### K58. Buffering and the server-restart callback are not staged and reset on every `connect`

`Client` stages four settings and applies them to each new connection: keepalive, heartbeat, circuit breaker and reconnect policy. `set_buffering_config` and `set_on_server_restart` have no staged copy. They forward to the current connection and do nothing before the first connect. Every `Client::connect` builds a fresh `ClientConnection`, whose buffering starts at `BufferingConfig::defaults()` (QUEUE, enabled, 30 s TTL) and whose restart callback is empty. The next explicit `connect` that succeeds, for example a failover to another address, therefore silently reverts a buffering setting or restart callback installed after the previous connect. Automatic and explicit `reconnect` reuse the connection and keep both. The `on_connected` callback is not a safe place to apply them either, because it runs before `Client::connect` publishes the new connection ([K45](#k45)).

- **Impact:** An application that disables buffering to fail fast and later connects again successfully silently goes back to queueing. That brings back the replay-after-timeout behaviour of [K56](#k56). A restart callback stops firing after such a `connect`. Nothing reports either reset.
- **Evidence:** Read from source: `client.rs:1670` (`Client::connect`, which applies only the four staged settings at lines 1681 to 1684). The fresh defaults are set at `client.rs:827` and `client.rs:830` (`ClientConnection::new`). The setters are `client.rs:1833` (`Client::set_on_server_restart`) and `client.rs:1853` (`Client::set_buffering_config`). `client.rs:936` (`ClientConnection::connect`) fires `on_connected`, and the new connection is published later, at `client.rs:1705`. The existing test `tests/client_surface_rust.rs:174` records the call-after-connect rule as a known trap.
- **Suggested change:** Add a pending buffering configuration and a pending restart-callback slot to `Client`. Write them in the setters and apply them in `connect` next to the other four settings. The call-after-connect guidance can then go. This adds fields to `Client`, whose C++ layout the ABI gate pins. The setter signatures and the wire format do not change.
- **See:** chapters 11 and 14 of this book; chapters 4, 10 and 13 of the C++ book.

<a id="k59"></a>
#### K59. Disabled reliability features still cost locks and clock reads on every request

Each field of `CircuitBreaker` and `HeartbeatManager`, and each small cell on the connection, is its own mutex (`SharedCell`, `ClientCloneCell`). Every mutator of the two managers except `HeartbeatManager::set_on_timeout` already holds the manager's `transition_lock_` while it touches the manager's own cells. Both managers check `enabled` only after reading the clock and taking locks. Take the default configuration: breaker and heartbeat disabled, queue empty, connection up. One round trip then pays about 11 mutex acquisitions and 3 clock reads for these features. `allow_request` reads the clock and takes the transition lock and the config cell before its enabled check, and the client reads the breaker state before and after the call. Every future-returning request runs `expire_stale`, which reads the clock and locks the queue even when the queue is empty. On each reply, `on_pong_received` reads the clock and takes two locks before its enabled check, and `record_circuit_result` takes four more. The last-activity stamp and the server-instance check add about four more locks and two clock reads. During an outage, `expire_stale` pops and re-pushes the whole queue (up to 1000 entries by default) under its mutex on every new request. The breaker state that feeds the transition counters is also read outside the breaker lock, so concurrent callers can count a transition twice or miss it.

- **Impact:** Every client pays for the reliability layer whether it uses it or not. The project's runtime migration plan bisects a rise in client CPU per request from 0.78 to 1.49 µs. Of that rise, it attributes about 0.27 µs to extra mutex pairs, 0.15 µs to clock reads and 0.19 µs to breaker admission and recording. It lists "fewer locks and clock reads on the client request path" as a fix candidate that was never implemented.
- **Evidence:** Read from source: `base/threading.rs:11` (`SharedCell`), `circuit_breaker.rs:89` (`CircuitBreaker`), `heartbeat.rs:67` (`HeartbeatManager`), `circuit_breaker.rs:118` (`allow_request`), `client.rs:1316` (`allow_request_with_circuit_metrics`), `client.rs:2199` (where `clientconn_request_inner`, the body behind `clientconn_request_via_channel`, calls `expire_stale`), `request_queue.rs:232` (`expire_stale_at`), `heartbeat.rs:139` (`on_pong_received_at`), `client.rs:1337` (`record_circuit_result`), `client.rs:1488` (`on_request_dispatched`) and `client.rs:3022` (`clientconn_decode_response_for_binding`). The CPU figures are recorded in `docs/dev/lion-runtime-plan.md:2325`.
- **Suggested change:** Check an atomic `enabled` flag in `CircuitBreaker` and `HeartbeatManager` before any clock read or lock. Collapse each manager's per-field cells into one mutex over an inner struct. Have `allow_request` and the `record_*` calls return the transition they made, so that it is counted under the lock. Skip `expire_stale` when the queue is empty. Read the clock once per send and once per reply. Stopping the expiry scan at the first unexpired entry is safe only if replay re-queues a request at the front: today it re-appends it at the back with its original timestamp, so the queue is not always ordered by age. The layout changes alter the C++ sizes of `CircuitBreaker`, `HeartbeatManager` and `RequestQueue`, and their public field rows, all of which the ABI gate pins; returning a transition also changes the public signatures of `allow_request` and the `record_*` methods. `SharedCell::set` also drops the old value while it holds its lock; `drop(self.replace(value))` would avoid that at no cost. Measure the result with `scripts/run_rpc_echo_bench.sh --compare` and rpcbench.

<a id="k60"></a>
#### K60. No test exercises automatic reconnect after an unexpected close

Automatic reconnect is on by default. When the transport closes unexpectedly, `on_binding_closed` spawns a thread that calls `reconnect`, which retries with backoff and replays the offline queue on success. No built test checks this path. Every Rust reconnect test calls `reconnect` explicitly, and most install `ReconnectPolicy::no_retry()` to keep the automatic thread out. The replay tests close the connection by user call, which suppresses automatic reconnect. The built C++ replay test also reconnects explicitly, and the C++ files that once exercised the automatic path are excluded from the build. Nothing checks that the background thread reconnects, replays queued requests, honours `max_retries`, or stops when `close` lands during a backoff delay.

- **Impact:** This mainly affects maintainers: a regression in a feature that every client has enabled by default would go unnoticed. The orphaned loop and the late `on_reconnected(false)` of [K48](#k48) and the close that races the loop in [K64](#k64) all live on this untested path. Users are not directly affected today: the measurements behind [K56](#k56) and [K48](#k48) show the automatic path reconnecting and replaying.
- **Evidence:** Read from source: `client.rs:902` (`on_binding_closed`, the spawned reconnect thread) and `client.rs:2128` (`clientconn_reconnect`, replay on success). `tests/client_reconnect_rust.rs:117` and `tests/client_runtime_ownership_rust.rs:195` install `no_retry()`. `tests/client_replay_rust.rs:84` and `tests/client_replay_test.cc:106` reconnect explicitly. `tests/test-inventory.json` excludes `rpc_client_channel_close_test.cc` and `rpc_reconnect_integration_test.cc` from the build.
- **Suggested change:** Add an in-memory test that uses the default policy with a short `initial_delay_ms` and never calls `reconnect`. Drop the server, queue a request while it is down, bring the server back, and assert three things: the client returns to CONNECTED, the queued future completes with 0, and `on_reconnected(true)` fires once. Add a second case in which `Client::close` lands during the backoff delay, and assert that no reconnection happens. This is test-only, with no ABI or wire-format effect.
- **See:** chapter 11 of this book.

<a id="k61"></a>

#### K61. Concurrent submissions while disconnected can expire a request the moment it is queued

Every future-returning request runs `expire_stale` on the offline queue before it checks the connection. `expire_stale` reads the clock first and takes the queue lock afterwards, and `is_expired_at` computes a request's age as `now.wrapping_sub(timestamp_us)`. A request is stamped when its `QueuedRequest` is built, before it is enqueued. If another thread stamps and enqueues a request between this thread's clock read and its lock, that request is younger than `now`, the subtraction wraps to about 2^64 µs, and the request is expired on the spot with 110, far inside its 30 s TTL. Its future becomes ready with 110, and the drop is counted in `queue_dropped_requests`. `age_ms_at` wraps the same way. Under `request_with_options`, an attempt expired this way counts as a completed attempt, not a timed-out wait, so the coordinator ends the request at once with 110 and timeout type NONE, without a retry ([K40](#k40)).

- **Impact:** Multi-threaded clients that keep the default QUEUE buffering and submit requests during an outage. A small fraction of those requests fail at once with 110 instead of waiting to be replayed after the reconnect, and the code is the same one a real timeout reports. A client that submits from one thread is not affected.
- **Evidence:** Measured: with the connection closed, eight threads that each submitted 500 requests got 27 and then 30 of the 4000 freshly queued futures ready with 110 at once in two runs, with the same count in `queue_dropped_requests`; one thread submitting 4000 requests got none. On a queue alone, `expire_stale_at(timestamp - 1)` expired a request stamped `timestamp` and delivered 110 to its callback, while `expire_stale_at(timestamp)` did not. The coordinator outcome is read from source. Code: `rpc/client.rs:2199` (`clientconn_request_inner`, the body behind `clientconn_request_via_channel`, calls `expire_stale`), `rpc/request_queue.rs:63` (`QueuedRequest::new` stamps the request), `rpc/request_queue.rs:228` (`expire_stale` reads the clock before `expire_stale_at` takes the lock at `:236`), `rpc/request_queue.rs:75` (`is_expired_at`, `wrapping_sub`), `rpc/request_queue.rs:85` (`age_ms_at`), `rpc/client.rs:2338` (the queue callback that completes the future and records the drop).
- **Suggested change:** Read the clock after taking the queue lock in `expire_stale`, or compute the age with `saturating_sub` in `is_expired_at` and `age_ms_at`, so that a request stamped after `now` has age 0. Either is body-only, with no ABI or wire-format change. The saturating form changes `tests/request_queue_rust.rs:130`, which pins the unsigned wrap of a timestamp near `u64::MAX`; reading the clock under the lock leaves that test alone. Add a test that runs `expire_stale_at(ts - 1)` on a request stamped `ts` and asserts that nothing expires, and a test that submits from several threads while disconnected and asserts that no future is ready before its TTL.
- **See:** chapter 11 of this book; chapter 10 of the C++ book.

#### Smaller items

- <a id="k62"></a> **K62. A failed send is recorded as `EIO`, which the circuit breaker ignores.** When `send_frame` fails, the request, async-request and replay paths call `record_circuit_result(CLIENT_ERR_IO)`. The admission form, `ClientConnection::request_with_admission` with a positive timeout (private in Rust, a public member template in generated C++), records `CLIENT_ERR_AGAIN` (11) when the channel still answers `WouldBlock` at the end of the wait, and 5 for every other channel error. Neither 5 nor 11 is in `should_trip_circuit_for_error`'s set, so nothing is counted. On the request, async-request and replay paths the `ChannelError` that tells a reset connection from a full buffer is lost; the admission form tells a full buffer apart, but it too records a reset connection, a refused one and an internal failure alike as 5. Map `ConnectionReset` to 104 and `ConnectionRefused` to 111 before recording, and leave `WouldBlock` and `Internal` non-tripping; adding 5 to the trip set would be wrong, because outside the admission form 5 also covers a full outbound buffer, and on every path it covers an oversized frame. (`rpc/client.rs:2309` (`clientconn_request_inner` with no admission wait, the form `clientconn_request_via_channel` uses), `rpc/client.rs:2300` (the same function with a positive admission timeout), `rpc/client.rs:2442` (`clientconn_replay_pending_for_binding`), `rpc/client.rs:2545` (`clientconn_request_async`), `rpc/client.rs:1499` (`should_trip_circuit_for_error`); read from source)
- <a id="k63"></a> **K63. Heartbeat probes are never sent.** `ClientConnection::check_pending_write_update`, which sends heartbeat probes and detects missed replies, has no caller, so enabling heartbeat neither sends anything nor closes a silent connection, while every reply still pays for `on_pong_received`. A task or fiber on the client's PollThread, tied to the binding generation, could call it at the configured interval; heartbeat replies would first need a reserved xid range that the decoder checks before its async-slot lookup, because the decoder hands any reply whose xid maps to an occupied async slot to that slot's callback; the new task code adds `srpc.client` symbols that the ABI gate pins. (`client.rs:1426`, `client.rs:2798`, `client.rs:3030`; read from source)
- <a id="k64"></a> **K64. A close that races automatic reconnect can leave a closed client connected.** The automatic reconnect thread checks the abort flag once and then calls `reconnect`, which clears the flag unconditionally when it takes ownership; a `Client::close` that lands in that narrow window has its abort erased, and unless its queued close job runs before the next attempt check, the client dials and ends up connected after the user closed it. On the automatic path, check the flag under the lifecycle lock before taking ownership and never clear it there; clear it only for an explicit user reconnect, and have `connect_attempt` refuse while it is set. Telling the automatic path from an explicit reconnect needs a new parameter or internal entry point, which adds an `srpc.client` symbol that the ABI gate pins; no layout changes. (`client.rs:908`, `client.rs:2107`, `client.rs:940`; read from source)
- <a id="k65"></a> **K65. Round-robin selection can return an index past the end of a shrunk pool.** `LoadBalancerState::next_round_robin_index` returns the stored index without reducing it modulo the current pool size, so after the pool shrinks, `clientpool_select` and `LoadBalancer::select` can return an index at or past the end once; `get_client` hides this with its own modulo, but a direct caller that indexes the pool panics in Rust and reads out of bounds in C++, where the mutable `Vec` index is unchecked. Return `current % pool_size` and update the test that pins the old behaviour (body-only). (`load_balancer.rs:66`, `client.rs:3367`, `tests/load_balancer_rust.rs:99`; read from source)
- <a id="k66"></a> **K66. `KeepaliveConfig::relaxed()` is identical to `new()`.** Both give 60 s idle, 10 s between probes and five probes, so the preset relaxes nothing; in addition, every keepalive call site discards the `bool` that says whether the channel applied the setting, so a rejected socket option or a transport without TCP keepalive (the in-memory channel) fails silently. Give `relaxed()` genuinely longer values, or remove it (which removes a C++ symbol), and surface the result, for example with one WARN log line when an enabled config is not applied, or through `keepalive_config`. (`client.rs:388`, `client.rs:1481`, `channel.rs:91`; read from source)

### Serialization

<a id="k67"></a>
#### K67. One bad string makes a set, map or vector decoder spin to the advertised count

Once a `BinaryReadArchive` has failed, every later `Deserialize_::deserialize` call returns without reading, but the container decoders never check for the failure. The `BTreeSet`, `HashSet`, `BTreeMap` and `HashMap` decoders read a v64 count and run `while i < n`, and so do the shared helpers `deserialize_counted` (used by `Vec<T>` and the C++ STL sequence bridge) and `deserialize_map_first` (the C++ STL map bridge). Today a decode fails only on invalid UTF-8 in a Rust `String` or a C++ `rusty::String`, which includes an `AnyMessage` because its type name is a `rusty::String`; a C++ `std::string` never fails. A request argument of type `BTreeSet<String>`, `HashSet<String>`, a `String`-keyed map or `Vec<String>` can therefore carry a large count followed by a first element of the single byte `0xFF`. The first element records `InvalidUtf8`, and the loop then runs `count` times. Each pass consumes no bytes and inserts a default element; for `Vec<String>` it pushes an empty string, so memory grows as well. The decode runs on the server's poll thread, inline in the TCP reader's poll for a fast RPC or in a fiber on that same thread, and it never yields, so every connection served by that `PollThread` waits until the loop ends. The service wrapper's `failed()` check, which turns invalid UTF-8 into `EINVAL`, runs only after the loop. The generated C++ lanes for `rusty::BTreeSet`, `rusty::HashSet`, `rusty::BTreeMap` and `rusty::HashMap` contain the same loop.

- **Impact:** This affects any server that accepts a set, map or vector of Rust `String` (or C++ `rusty::String` or `AnyMessage`) from clients it does not trust. A request of about ten bytes holds a poll thread for roughly 5 to 30 seconds per 2^30 of advertised count, depending on the container. A count near 2^62 would, at the measured cost per pass, hold it for centuries, which in practice is a permanent hang. Every other connection on that `PollThread` starves meanwhile. With `Vec<String>` the server also allocates about 24 bytes per pass.
- **Evidence:** Measured: an 11-byte input with count 2^30 and a first element `0xFF` kept `BTreeSet<String>` decoding for 5.7 s and `HashSet<String>` for 29.7 s. Each ended with one element and `failed()` set. `Vec<String>` at count 2^22 grew to 4,194,304 empty strings (98 MiB) from a 10-byte input. Sent to a real TCP server as a 7-byte request argument with the same count and first element, the decode held the poll thread for 5.5 s in both fast and fiber dispatch. A ping on another connection served by that thread waited 5.45 s in fast dispatch and 5.41 s in fiber dispatch, and the client got `EINVAL` only after the loop. Code: `misc/serializable.rs:896`–`:962` (the four set/map `Deserialize` impls), `misc/serializable.rs:449` (`deserialize_counted`), `misc/serializable.rs:471` (`deserialize_map_first`), `misc/serializable.rs:984` (`Deserialize_::deserialize`, the early return on `failed()`), `misc/serializable.rs:851` (`Deserialize for String`, which records `InvalidUtf8`), `misc/serializable_support.hpp:124`–`:148` (the STL bridges that use both helpers), `rpc/tcp_channel.rs:971` (`tcpconn_deliver_frames`, which calls `on_frame` inside the reader's poll). The C++ copies are the `Deserialize_::impl_::deserialize` overloads for the four rusty containers in the generated `srpc.serializable.cppm`.
- **Suggested change:** Stop every counted loop once the archive has failed: `while index < count && !ar.failed()` in `deserialize_counted` and `deserialize_map_first`. Route the four set/map impls through those helpers, or give each the same guard. The Rust lane, the generated C++ lanes and the STL bridges in `misc/serializable_support.hpp` then all get the guard from canonical Rust. These are generic bodies, so no pinned ABI row and no wire byte changes. Add Rust tests that decode `BTreeMap<String, i32>` and `HashSet<String>` from a count of 2^62 with an invalid first key, and assert a prompt return with `failed()` set. Add a C++ twin that uses `rusty::String`. This is a proposal. If truncation later becomes a recorded error instead of a panic ([K21](#k21)), this guard must land first or together with that change: otherwise every container spins the same way on a short frame.
- **See:** chapter 10 of this book.

<a id="k68"></a>
#### K68. Untrusted length prefixes size allocations before any byte arrives

Every length read from the wire is converted with `as usize`, and the string, vector and `std::unordered_set` decoders use it to size storage before any element or byte is read. `deserialize_bytes_with` calls the caller's resize before `read_or_abort`. For a Rust `String`, that resize is `Vec::resize(length, 0)`, which allocates and zero-fills the whole advertised length; the C++ `std::string` bridge also calls `resize(count)`. `Vec<T>`, including `Vec<u8>`, and the C++ STL sequence bridge call `reserve(count)`. For a vector that costs only address space until the memory is touched, but for a `std::unordered_set` libc++ allocates a bucket array of about `count` pointers and clears it at once. A negative v64 length becomes a count near 2^64. The 64 MiB frame limit does not help, because only the prefix lies and the frame itself is tiny. A moderate claim, such as 2^29 bytes for a `String`, allocates and zero-fills that memory and then panics on truncation. A huge claim aborts the process on allocation failure, and a negative or near-2^64 claim panics with capacity overflow. On a poll thread, both the panic and the abort end the whole server process. A truncated value already panics today, so the extra harm here is the memory amplification and the allocation-failure abort.

- **Impact:** This affects every server that decodes requests from clients it does not trust. An argument of 1–9 bytes can terminate the server process. An 8-byte argument can make the server zero-fill half a GiB before it fails. A C++ server gets `std::length_error` or `std::bad_alloc` from the same paths.
- **Evidence:** Measured: an 8-byte input that claims a 2^29-byte `String` reached 514 MiB resident before the truncation panic. Claims of 2^40 and 2^62 bytes aborted on allocation failure, and a length of -1 panicked with capacity overflow. `Vec<u8>` takes the `reserve` path instead of zero-filling: a 2^31 claim reached the truncation panic in about 2 ms, too soon to have touched that memory. Sent as a request argument to a real server, a vector with length -1 or 2^62 ended the process. In fast dispatch the poll thread's unwind guard aborted it; in fiber dispatch it aborted as a non-unwinding panic. Code: `misc/serializable.rs:517` (`deserialize_bytes_with`, resize before read), `misc/serializable.rs:856` (the resize closure in `Deserialize for String`), `misc/serializable.rs:884` (`Deserialize for Vec<T>`, `reserve(count)`), `misc/serializable.rs:458` (`deserialize_counted`, `length.get() as usize`), `misc/serializable_support.hpp:93` (`deserialize` for `std::string`), `misc/serializable_support.hpp:129` (STL sequence `reserve`).
- **Suggested change:** Grow storage only by the bytes that have actually arrived. Read byte strings in bounded chunks (for example 64 KiB: grow by one chunk, read into it, repeat). Cap the reserve hints, for example at `min(count, 4096)`, and let `push` grow the rest. Treat a negative length as a decode error instead of casting it. The chunked read and the capped reserve are body changes to generic helpers and to the `String` impl: no signature, wire byte or pinned symbol changes. Checking the count against the bytes left in a buffer source is not available through the archive today, because `SourceBase` has only `read_bytes`; adding a method for it changes that exported C++ interface class and its ABI rows. `misc/serializable_support.hpp` is hash-pinned in `scripts/native-kernels.json` and needs a re-pin. Rejecting a frame without a panic needs a new `DecodeError` variant (for example `Truncated`, the fail-soft step of [K21](#k21)), which also changes the exported C++ enum. Together with the loop guard in [K67](#k67), that turns these frames into `EINVAL`. This is a proposal.
- **See:** chapter 10 of this book.

<a id="k69"></a>
#### K69. Descriptor sinks and sources abort the process on an I/O error

`FdSink` and `FdSource` call `std::process::abort()` when `write(2)` or `read(2)` fails with anything other than `EINTR`. The generated C++ calls `std::abort()` in the same places. `FdSink` also aborts when `write(2)` returns zero. The abort prints nothing and runs no destructors, and neither `catch_unwind` nor a C++ `catch` can intercept it. So `EAGAIN` on a non-blocking descriptor, `EPIPE` with `SIGPIPE` ignored, `ENOSPC` on a full disk, or `EBADF` ends the process with `SIGABRT` and no diagnostic. End of file takes a different path: `FdSource` returns a short count, and the archive turns that into an ordinary verification panic, which prints a stack trace and can be caught. `SinkBase::write_bytes` returns unit, so a write error never reaches the caller and there is nothing to recover from.

- **Impact:** This affects applications that read or write archives directly through descriptors, using `make_sink_proxy_fd`, `make_source_proxy_fd` or a boxed `FdSink`/`FdSource`. A full disk or a vanished pipe reader kills the process without a message. A function that returns `io::Result`, like the chapter's `save_counter`, never sees the error. The RPC transport does not use these types.
- **Evidence:** Measured: in the Rust lane, `FdSink::write_bytes` ran inside `catch_unwind` twice: once on a pipe whose read end was closed (`SIGPIPE` ignored, so `EPIPE`) and once writing 1 MiB into a non-blocking pipe that nobody read (`EAGAIN` once the pipe filled). Both times the process died with `SIGABRT` and wrote nothing to stderr. A control decode that reached end of file through `FdSource` printed a stack trace, and its panic was caught. The `FdSource` read-error abort and the C++ behaviour are read from source: `misc/serializable.rs:187` (`FdSink::write_bytes`), `misc/serializable.rs:222` (`FdSource::read_bytes`), `misc/serializable.rs:732` (`BinaryReadArchive::read_or_abort`, the end-of-file path), and the generated `srpc.serializable.cppm:4405` (`FdSink::write_bytes`) and `srpc.serializable.cppm:4427` (`FdSource::read_bytes`).
- **Suggested change:** Report the failure instead of aborting. The smallest step routes both failures through `verify_at`, so they become the same catchable panic, with file, line and stack trace, that end of file already produces. That is a body-only change, with no symbol or wire change expected (not measured). A fuller fix stores the first `errno` in the sink, the way `BinaryReadArchive` stores a `DecodeError`, so a caller that lent the sink through `make_sink_proxy_fd` can check it after the archive is dropped. That adds a field to the exported, ABI-pinned `FdSink` struct, so it is a C++ ABI change. Either way, `EAGAIN` needs a rule of its own: document that only blocking descriptors are supported, or wait for the descriptor to become writable. Until then, the safe pattern is the one the chapter already recommends for large payloads: encode into a `BufferSink`, then write the bytes with `std::fs::File`, which reports errors through `io::Result`.
- **See:** chapter 10 of this book (sinks, sources and archives; failure model); chapter 9 of the C++ book.

<a id="k70"></a>
#### K70. An envelope that follows a skipped field reads its kind from the wrong bytes

After the first decode error, `BinaryReadArchive` turns every later `Deserialize_::deserialize` call into a no-op that consumes no bytes. `SerializableEnvelope::load` does not check for this state. It reads its kind with `read_exact`, which ignores the recorded error, and then looks that kind up in the global registry. `AnyMessage::load` checks `failed()` first; the envelope does not. This matters inside a hand-written `Deserialize` or payload `load` body that still has strings or container elements to decode after the failing one, for example the rest of a `Vec<String>`, and then calls `env.load(ar)` directly, which is how the book tells users to embed an envelope. Suppose one element of a `Vec<String>`, or of a map, holds invalid UTF-8. The remaining elements are skipped without being consumed, so the envelope reads its kind from their bytes, starting at the next element's length prefix. An unregistered kind makes the registry panic. A registered kind loads its payload at the wrong position: a `load` that decodes through `Deserialize_::deserialize` reads nothing, while one that calls leaf decoders directly reads unrelated bytes and panics if it runs past the end of the buffer. Otherwise the archive stays failed, so a dispatcher that checks `failed()` still rejects the request. Some cases stay aligned: a failed `String` followed directly by the envelope (the failed string consumed its bytes), and a top-level argument that contains an envelope (the gated call skips the whole argument).

- **Impact:** A server whose request type has this shape can abort the whole process on one request with a bad string, because a panic on a poll thread aborts. The documented outcome for such a request is an `EINVAL` rejection before the handler runs. Where the panic is caught instead, the unknown-kind panic also poisons the numeric registry (see [K72](#k72)).
- **Evidence:** Read from source: `misc/serializable_envelope.rs:123` (`SerializableEnvelope::load`: ungated `read_exact` at lines 125 and 129, registry lookup at line 134); `misc/any_message.rs:45` (`AnyMessage::load` checks `failed()`); `misc/serializable.rs:720` (`read_exact` ignores the recorded error); `misc/serializable.rs:984` (`Deserialize_::deserialize`, the only gate); `misc/serializable.rs:884` (`Vec<T>` decodes its elements through that gate); `misc/serializable.rs:525` (`deserialize_bytes_with`: a string reads its length through the same gate, so a string decoded after the failure consumes nothing); `misc/serializable.rs:1185` (`serializable_registry_create_impl` panics on an unknown kind). The generated C++ body is the same.
- **Suggested change:** Start `SerializableEnvelope::load` with `if ar.failed() { self.inner_ = None; self.kind_ = 0; return; }`, mirroring `AnyMessage::load`. This is a body-only change, with no symbol or wire change expected (not measured). As defence in depth, `read_exact` could return `false` without reading once an error is recorded, so that nothing keeps consuming bytes after the first failure. That works only after truncation records a decode error instead of panicking ([K21](#k21)); today `read_or_abort` would turn every read on a failed archive into a panic. Add a test: a two-element `Vec<String>` whose first element is `0xFF`, followed by an envelope decoded with `env.load`, must leave `failed()` set and must not panic.
- **See:** chapter 10 of this book (failure model; polymorphic payloads).

<a id="k71"></a>
#### K71. Reply decoding hides UTF-8 errors from the client

`deserialize_from` builds a `BinaryReadArchive` over the reply, decodes one value, drops the archive and returns unit. When a reply `String` holds bytes that are not UTF-8, the decoder clears the string and records `DecodeError::InvalidUtf8` on that archive, and the error is dropped along with it. The RPC has already reported success, so the caller receives `""` and no sign of trouble. The book's pattern decodes each field with a separate call, so the fields after the bad one still decode normally. `ReplyBuffer`'s fields are private, so a Rust client cannot build its own archive over the reply to check `failed()`. The generated C++ proxies have the same gap ([K127](#k127)). On the server side, by contrast, the generated C++ wrappers reject a request with the same fault, and a hand-written Rust dispatcher can, because it holds its own archive. This entry covers only UTF-8 errors; a truncated reply panics instead ([K21](#k21)).

- **Impact:** The realistic case is a Rust client talking to a C++ server. An IDL `string` is a C++ `std::string`, which is sent and accepted without UTF-8 validation, so a C++ peer can legitimately return bytes that a Rust `String` rejects. The client then gets an empty string and no error. C++ clients are affected only for a field type whose decoder validates, such as `rusty::String` or a user type that decodes through one, since the C++ `std::string` decoder keeps every byte. A `rusty::String` output field compiles only on a `raw` method, whose synchronous proxy then returns 0 with the string empty and the later output fields still holding the caller's values. On any other method the generated header does not compile, because `resolve()` copies the response and `rusty::String` cannot be copied.
- **Evidence:** Measured: a `raw` method with outputs `rusty::String s, i32 n`, answered with the string bytes `0xFF 0xFE` followed by 42, returned 0 from its synchronous proxy with `s` empty and `n` still at the caller's -777; the same outputs on a non-`raw` method failed to compile in `resolve()` ("Result::Ok lvalue requires copy-constructible or clone()-able payload"). Read from source: `rpc/client.rs:306` (`deserialize_from`); `rpc/client.rs:267` (`ReplyBuffer`, whose `body` and `src` are private); `misc/serializable.rs:859` (`Deserialize for String` clears the value and records `InvalidUtf8`); `misc/serializable_support.hpp:91` (`deserialize(std::string&)` keeps every byte); `pylib/simplerpcgen/lang_cpp.py:244` (generated `resolve()`, emitted only for non-`raw` methods at `pylib/simplerpcgen/lang_cpp.py:520`) and `pylib/simplerpcgen/lang_cpp.py:572` (the `raw` synchronous proxy). For comparison, the server's reject path is `rpc/server.rs:1241` (`reject_malformed_request`), which the generated service wrapper calls (`pylib/simplerpcgen/lang_cpp.py:101`, `emit_typed_request_decode`).
- **Suggested change:** Make `deserialize_from` return the archive's state, as a `bool` or a `DecodeError`. Existing statement calls keep compiling in both languages. The function is generic, so in C++ it is a template, and no ABI table lists it; no strong symbol change is expected (not measured). The generated proxies need the matching check, which [K127](#k127) proposes; that changes every generated header, and regenerating one must keep the existing header in place, because the generator reads method ids back from it. Update the client examples to check the result. Until then, a Rust client can wrap its reply type in a `Deserialize` impl that decodes the inner value and then reads `archive.failed()`.
- **See:** chapter 8 and chapter 10 of this book; chapter 7 of the C++ book.

<a id="k72"></a>
#### K72. A registry panic poisons the Rust registry for the rest of the process

Two documented registry panics fire while the registry's `std::sync::Mutex` guard is still held: creating an unregistered numeric kind (`SerializableRegistry::create`, which `SerializableEnvelope::load` calls) and registering an `AnyMessage` name twice. A panic that unwinds while the guard is live poisons the mutex, and every registry entry point calls `lock().unwrap()`. Once such a panic is caught, or ends an ordinary thread, every later call into that registry panics, on every thread. For the numeric registry that means `reg`, `create`, `is_registered` and `clear_for_testing`. For the name registry it means registration, `pack`, `is_a`, `unpack` and `AnyMessage::load`. An unknown `AnyMessage` name does not poison its registry, because `AnyMessage::load` verifies the lookup after the lock is released. The generated C++ is unaffected, since `rusty::Mutex::lock` never reports poisoning; this is a place where the two lanes behave differently.

- **Impact:** This hits code that survives the first panic. Examples are a tool that decodes files or local buffers under `catch_unwind`, a test harness, a connection callback (the callbacks in `rpc/callbacks.rs` run under `catch_unwind`), or a worker thread that simply dies. After one unknown kind arrives from a peer or a file, polymorphic decoding is broken for the life of the process. The next envelope a poll thread decodes then panics and aborts the server. When the first panic happens on a poll thread, it already aborts the process, so poisoning adds nothing there.
- **Evidence:** Read from source: `misc/serializable.rs:1181` (`serializable_registry_create_impl`, which calls `verify_at` at lines 1183 and 1185 with the guard live); `misc/serializable.rs:1173`, `misc/serializable.rs:1190` and `misc/serializable.rs:1198` (`lock().unwrap()`); `misc/any_message.rs:89` (`register_type`, which calls `verify_at` at line 98 with the guard live); `misc/any_message.rs:49` (`AnyMessage::load` looks the name up and verifies only after `create` has returned and released the lock); `third-party/rusty-cpp/include/rusty/mutex.hpp:243` (the C++ `lock()` always returns `Ok`).
- **Suggested change:** Evaluate the condition under the lock, drop the guard, and only then call `verify_at`. In `serializable_registry_create_impl`, take the factory result as an `Option` while locked and verify after release. In `register_type`, compute the duplicate flag, release the lock, then verify. Alternatively, recover from poisoning with `lock().unwrap_or_else(PoisonError::into_inner)`; the maps are consistent at both points. Either way the change is body-only, with no symbol or wire change expected (not measured). Changing `create`'s return type instead would be a C++ ABI change. Add a test that catches the duplicate-registration panic and then registers and decodes another type.
- **See:** chapter 10 of this book (polymorphic payloads).

<a id="k73"></a>
#### K73. Safe code can make the buffer source read freed or out-of-range memory

`BufferSource::new` is a safe function that takes a raw `*const u8` and a length, and the `data_`, `len_` and `pos_` fields are public. `BinaryReadArchive::new(Box::new(source))` and every `Deserialize::deserialize` call are safe too. So a program with no `unsafe` block can drop the byte buffer and then decode from it, and `read_bytes` copies from freed memory. It can also set `pos_` past `len_`. In a release build, `len_ - pos_` then wraps around, the copy length is no longer clamped, and `copy_nonoverlapping` reads past the buffer; a debug build panics on the subtraction instead. The safe path never checks the lifetime and `pos_ <= len_` requirements that the `SourceBase` contract states. The chapter's first archive example uses exactly this safe route. The safe functions `srpc::client::client_sink_proxy` and `client_source_proxy` open a second route: they take `&mut BufferSink` or `&mut BufferSource` and return a `'static` proxy that does not hold the borrow, so safe code can drop the sink or cursor and keep writing into or reading from it. On the encode side, `BinaryWriteArchive` has no constructor, so every example that needs its bytes back goes through the `unsafe` `make_*_proxy_buffer` functions. Safe `encode` and `decode` helpers exist, but only in the test tree.

- **Impact:** This is a soundness hole in the public Rust API: memory errors without any `unsafe` in user code. The likeliest accident is a decoder that outlives a temporary buffer. It is also why every book example that round-trips bytes needs `unsafe`.
- **Evidence:** Read from source: `misc/serializable.rs:89` (`BufferSource` with public raw fields); `misc/serializable.rs:96` (`BufferSource::new`, safe); `misc/serializable.rs:120` (`read_bytes` computes `len_ - pos_`, and copies at line 132); `misc/serializable.rs:35` (the `SourceBase` contract); `misc/serializable.rs:292` (`BinaryWriteArchive`, no constructor); `misc/serializable.rs:692` (`BinaryReadArchive::new`, safe); `tests/serialization_helpers/mod.rs:7` and `tests/serialization_helpers/mod.rs:20` (the test-only safe helpers); `rpc/client.rs:277` (`client_sink_proxy`) and `rpc/client.rs:283` (`client_source_proxy`), safe functions whose proxy outlives the borrow; `misc/serializable.rs:293` and `misc/serializable.rs:686` (the public `sink_` and `source_` fields).
- **Suggested change:** Add public safe helpers to `srpc::serializable` that keep the borrow scoped internally, for example `encode_to_vec(impl FnOnce(&mut BinaryWriteArchive)) -> Vec<u8>` and `decode_from_slice(&[u8], impl FnOnce(&mut BinaryReadArchive) -> R) -> (R, usize)`, along with `BinaryWriteArchive::new`. Such a helper must not lend a borrowed proxy while the archives' `sink_` and `source_` fields are public, because the closure can `std::mem::replace` the proxy out and use it after the helper returns; it can box owned adapters instead (a sink that shares its buffer through an `Rc`, a source that owns a copy of the bytes), or wait until those fields are private. Then rewrite the chapter examples on top of them. Closing the hole itself requires making `BufferSource::new` an `unsafe fn` and its fields private, since with public fields a struct literal builds the same value without `unsafe`, and making `client_sink_proxy` and `client_source_proxy` `unsafe` or private, whose symbols the ABI table pins. That breaks existing Rust callers. `BufferSource` is embedded in `Request::src` (`rpc/server.rs:142`) and `ReplyBuffer::src` (`rpc/client.rs:269`), and C++ builds it as `BufferSource(p, n)`. A new non-generic function also adds an exported symbol. Each step therefore needs a measured ABI check, and none has been measured.
- **See:** chapter 10 of this book (sinks, sources and archives; failure model).

<a id="k74"></a>
#### K74. An `AnyMessage` without a payload saves bytes that the receiver cannot load

`AnyMessage::save` writes the type name, and it writes the payload only when `payload_` is `Some`. `AnyMessage::load` always looks the name up and always loads a payload. So `AnyMessage::default()` saves without complaint as the single byte `0x00`, an empty name, and the receiver's `load` finds no factory for `""` and panics. A message with a registered name but no payload is worse. The receiver builds a default payload and reads it from the bytes of whatever field follows, so the stream desynchronizes. `SerializableEnvelope::save` rejects an empty envelope up front; `AnyMessage` has no such check. A related gap: when `load` runs on an archive that has already failed, it clears `payload_` but keeps the old `type_name_`. A reused message can then still pass `is_a`, and if it is saved again it produces the desynchronizing form.

- **Impact:** The fault shows up at the receiving peer, not at the sender that built the bad message, and on a server poll thread the panic aborts the process. Reaching it takes a default or hand-built message, which is possible because both fields are public. `pack` and `pack_as` always set a payload.
- **Evidence:** Read from source: `misc/any_message.rs:24` (public fields, derived `Default`); `misc/any_message.rs:31` (`AnyMessage::save` skips a missing payload); `misc/any_message.rs:43` (`AnyMessage::load`, with the early return on a failed archive at line 45 and `verify_at` at line 50); `misc/any_message.rs:106` (`any_message_registry::create`). For comparison, `misc/serializable_envelope.rs:112` (`SerializableEnvelope::save`) verifies `has_value()`. The generated C++ bodies are the same.
- **Suggested change:** Pick one rule and apply it on both sides. One option: `load` treats an empty name as "no payload" and leaves `payload_` as `None`, which matches the bytes `save` already writes for a default message, and registration rejects `""`. The other: `save` verifies `payload_.is_some()`, as the envelope does. In both cases, `save` should reject a non-empty name without a payload, and `load` should clear `type_name_` when it returns early on a failed archive. These are body-only changes, with no symbol change expected (not measured). The first option writes no new bytes, but a receiver that has not been updated still panics on the empty name. Add a round-trip test for `AnyMessage::default()`.
- **See:** chapter 10 of this book (`AnyMessage`).

#### Smaller items

- <a id="k75"></a> **K75. Payload registries run user factories while holding the registry mutex.** Both registries call the factory with their process-wide mutex held, so a factory or payload `Default` that calls back into the same registry deadlocks, and `any_message_registry::create` removes the factory, calls it and re-inserts it, so a panicking factory loses its name for good and poisons the mutex, as the registries' own checks do in [K72](#k72). Keep `FnMut` but store each factory behind its own lock, clone that handle out under the registry lock and call it after unlocking, and stop `AnyMessage`'s create from removing and re-inserting the factory; the pinned `SerializableRegistryFactory` and `Factory` aliases can stay as they are when only the registries' private map type changes, but measure the generated modules before assuming no ABI row moves. (`misc/serializable.rs:1181` (`serializable_registry_create_impl`), `misc/any_message.rs:106` (`any_message_registry::create`); read from source)
- <a id="k76"></a> **K76. Duplicate map keys decode first-wins in STL maps and last-wins in Rust and rusty maps.** The Rust `BTreeMap` and `HashMap` decoders and the generated `rusty::BTreeMap` and `rusty::HashMap` lanes call `insert`, so the last duplicate key wins, while the C++ STL map bridge uses `deserialize_map_first` and keeps the first, so the same bytes give different maps in a mixed deployment. Route the Rust impls through `deserialize_map_first` with `entry(k).or_insert(v)`, after checking that rusty-cpp lowers it for the rusty maps; that also puts the loop guard from [K67](#k67) in one place. (`misc/serializable.rs:928` (`Deserialize for BTreeMap`), `misc/serializable.rs:471` (`deserialize_map_first`); read from source)
- <a id="k77"></a> **K77. `AnyMessage::unpack` refuses a payload decoded under an alias.** `unpack::<T>()` requires the message's name to equal the first name registered for `T` before it runs `serializable_holder_of::<T>`, the check that is actually sound because the base trait is sealed (in Rust; the C++ lowering is not sealed, [K130](#k130)), so a payload decoded under a registered alias is refused, and every `is_a` or `unpack` call takes the global name-registry lock and clones a `String`. Suggested change: let `unpack` rely on payload presence plus `serializable_holder_of::<T>`, which makes aliases work and removes the lock from that path; only template bodies change, so no symbol change is expected. This changes documented behaviour that `tests/any_message_rust.rs:130` pins, so the test and the book must change with it. (`misc/any_message.rs:191` (`anymessage_unpack`), `misc/any_message.rs:183` (`anymessage_is_a`); read from source)
- <a id="k78"></a> **K78. Unused serialization surface remains.** `envelope_holder_ptr_mut` is a public `unsafe fn` with no caller in the repository; the adapter header's three `srpc::rusty_ext` wrappers are covered by [K138](#k138); and the comment on `SerializableRegistry::clear_for_testing` says "not thread-safe", although the function takes the registry lock. Suggested change: delete the function, which is a template, so no strong symbol goes away. Reword the comment to say that clearing races logically with concurrent registration and decoding. (`misc/serializable_envelope.rs:21` (`envelope_holder_ptr_mut`), `misc/serializable.rs:1146` (`clear_for_testing`); read from source)

### Fibers and events

<a id="k79"></a>
#### K79. The aarch64 fiber switch does not preserve floating-point registers d8-d15

On aarch64, `fiber_swap_context` saves and restores only `sp`, the return address, `x19` through `x28` and `x29`. The AAPCS64 calling convention also makes the low halves of `v8` through `v15` (`d8`-`d15`) callee-saved, and a compiler that keeps a floating-point value in a register across a call has to use one of them. Neither the assembly nor its C callers `srpc_fiber_resume` and `srpc_fiber_yield` save them. The file's header comment says they are "omitted (not used by the fiber code)", but the code on both sides of a switch is the handler running in the fiber and the scheduler that resumes it. When a fiber suspends (an event wait, a fiber sleep, `r#yield`) while holding an `f64` in one of these registers, and another fiber or the scheduler changes that register before the fiber resumes, the fiber continues with the other context's value. The resuming side is exposed the same way: code that keeps such a value across a call that starts or resumes a fiber gets back whatever the fiber left in the register. The arithmetic is silently wrong; nothing crashes. Only the frame that holds the register at the moment of the switch is exposed, which is typically the function that calls `wait()`. On x86_64 values are safe, because the SysV convention has no callee-saved vector registers. A smaller gap exists on both architectures: the floating-point control state (FPCR on aarch64; the MXCSR control bits and the x87 control word on x86_64) is not switched either, so a rounding mode set with `fesetround` in one fiber leaks into the scheduler and the other fibers on that thread.

- **Impact:** Any service built for aarch64 Linux, a supported target, whose fiber handlers use floating point in functions that suspend. A value kept live across the switch can be corrupted on either side: in the fiber, or in the code that started or resumed it. Numbers are corrupted with no error, so nothing downstream can detect it. The control-state leak matters only to code that changes the floating-point environment and then suspends.
- **Evidence:** Measured: on emulated bare-metal aarch64 (QEMU, calling `srpc_fiber_resume` and `srpc_fiber_yield` directly rather than through the reactor), two fibers and the scheduler that each keep a value in `d8` across switches each read another context's value (fiber A got 2222 instead of 1111), from C and from Rust code alike. Two further programs, one under the same emulation and one run natively on x86_64, showed a fiber's FPCR rounding mode on aarch64, and its MXCSR and x87 rounding modes on x86_64, leaking into the scheduler. Code: `reactor/fiber_context_aarch64.S:12-13` (the comment) and `reactor/fiber_context_aarch64.S:63-83` (`fiber_swap_context`, ELF body; the Mach-O body at `:37-57` is the same); `reactor/srpc_fiber.c:80-99` (`srpc_fiber_resume`, `srpc_fiber_yield`); `reactor/srpc_fiber.h:31-58` (the 13-word aarch64 context, no floating-point slots); `reactor/fiber_context_x86_64.S:26-47`.
- **Suggested change:** Add an aarch64-only empty `asm` statement that clobbers `v8`-`v15` right after the `fiber_swap_context` call in both `srpc_fiber_resume` and `srpc_fiber_yield`. The compiler then saves `d8`-`d15` in those functions' prologues, on each context's own stack, and restores them in the epilogues. A fix of this form was tested in the emulated run above, from C and from Rust, and every value survived; it has not been run on aarch64 Linux or on real hardware. It leaves `srpc_fiber_ctx` and every layout pin unchanged. The alternative, adding `d8`-`d15` slots to the context and saving them in the assembly, changes the pinned native layout and its Rust mirror in `reactor/reactor.rs:88-106`. Optionally also save and restore FPCR, MXCSR and the x87 control word, so that the floating-point environment belongs to each fiber rather than to the thread. Either way this is a native-kernel change reviewed against `scripts/native-kernels.json`. Correct the stale header comment, and add a test that keeps distinct `f64` values live in two fibers across alternating waits, run on an aarch64 host.
- **See:** chapters 3 and 14 of this book; chapter 6 of the C++ book.

<a id="k80"></a>
#### K80. Nothing limits how many slow-path handlers can be suspended, and running out of stack mappings ends the process

Every request whose handler is not registered as fast runs in its own stackful fiber. `sconn_decode_request_and_dispatch` creates that fiber unconditionally. The server attaches a pending-request counter to each request but never compares it with a limit, and nothing compares the reactor's fiber counters with one either. When the reuse pool is empty, each new fiber maps a 1 MiB stack plus a guard page, and if `mmap` or the guard page's `mprotect` fails, `srpc_fiber_init` calls `abort()`. So when handlers suspend faster than they finish (on an event, a `FiberChannel`, a quorum or a sleep, for example on an event that a slow downstream service sets), suspended fibers accumulate until the kernel refuses a mapping, and the whole process ends with no error reply and no log line. The point at which that happens depends on the host. Each fiber's stack and guard page are two separate memory mappings, so with Linux's default `vm.max_map_count` of 65530 the ceiling is, by estimate, on the order of 30,000 suspended handlers per process, and lower under strict memory overcommit.

- **Impact:** A server whose handlers wait, facing an open-loop client or a stalled dependency. One overload episode ends every connection on the process instead of failing the excess requests. Fast-path handlers create no fibers and are not affected.
- **Evidence:** Read from source: `rpc/server.rs:1374-1375` (the pending counter is attached and never checked) and `rpc/server.rs:1431-1470` (the slow path of `sconn_decode_request_and_dispatch` always calls `fiber_create_run_impl`); `reactor/reactor.rs:4144-4160` (`reactor_get_or_create_fiber_impl` creates a fiber when the pool is empty); `reactor/reactor.rs:813` (`kDefaultStackBytes`, 1 MiB) and `reactor/reactor.rs:5461-5463` (`fiber_engine_start`); `reactor/srpc_fiber.c:40-48` (`srpc_fiber_init` aborts on `mmap` or `mprotect` failure).
- **Suggested change:** Add an admission bound on live slow-path fibers, per server or per reactor through `n_busy_fibers_`, checked in `sconn_decode_request_and_dispatch` before the fiber is created, and answer requests past the bound with an overload error. A fixed bound written as a literal is a body-only change (a named module-scope constant is an ABI row); a configurable one adds a configuration field and changes the C++ ABI. A new `SERVER_ERR_*` code is a module-scope constant, so it needs an ABI row and a name unique across all modules, and it is a new error value that clients receive in replies. Separately, `srpc_fiber_init` could report failure instead of aborting, so that dispatch can reply with an error; that changes a native-kernel signature and needs review against `scripts/native-kernels.json` and `scripts/native-abi-bindings.json`. Test by sending more requests than the bound to a handler that waits on an event, then releasing the event.
- **See:** chapter 3 of this book.

<a id="k81"></a>
#### K81. Fibers started on the disk reactor or on a `Reactor::new()` never wake from events, timers or sleeps

Each thread has one event wake state: the ready queue, the deadline map and the ping ingress. Only the thread's own reactor, the one `Reactor::get_reactor()` returns, opens it and is recorded as its owner. `Reactor::get_disk_reactor()` and a directly constructed `Reactor::new()` are further reactors on the same thread with their own fiber registries, and they never own that state: their `run_loop` does not drain the ready queue, and they see no deadlines. Every event registers with the thread's own reactor, whose dispatch resumes only fibers in its own registry and silently skips any other. So a fiber started with `create_run_fiber` on the disk reactor or on a `Reactor::new()` that waits on an event that is not yet ready, or sleeps, stays parked forever; the event, once it fires, is left READY. Only an explicit `continue_fiber` resumes it, and it should be that reactor's, so that the finished fiber leaves that reactor's registry. If the thread's own reactor has no live fiber at that moment, `create_run_fiber` instead fails a `reactor_verify` and panics before the body runs, which aborts the process on a poll thread, and on any thread when the reactor creating the fiber reuses one from its own pool, because the check then runs on the fiber stack. A stackless task spawned on one of these reactors takes its first poll inline at the spawn; if it is still pending, it continues on that reactor's own stackless executor, but only while something calls that reactor's `run_loop`, and the `PollThread` driver drains only the thread's own reactor.

- **Impact:** Code that uses the public disk reactor, or builds its own `Reactor`, to run fiber work. Inside a slow-path RPC handler or a `PollThread` job the work hangs silently; on a thread with no live fiber the creation panics, which ends the process on a poll thread. SRPC itself starts no fibers on these reactors.
- **Evidence:** Measured: a fiber on the disk reactor or on a `Reactor::new()` that slept or waited on an event had not resumed after 2 s (fiber PAUSED; in the event case, event READY), while a sleeping fiber on `get_reactor()`'s reactor finished, and an explicit `continue_fiber` on the target reactor finished all four. Inside a `PollThread` job, a fiber on the disk reactor sleeping 10 ms had not completed after 2 s, and on a thread with no live fiber the creation panicked in `fiber_run`. Code: `reactor/reactor.rs:4071-4107` (`reactor_tls_get` opens the wake state and records its reactor as owner) against `reactor/reactor.rs:4114-4125` (`reactor_tls_get_disk` does neither); `reactor/reactor.rs:2375` (`run_loop` drains the ready queue only on the owner); `reactor/reactor.rs:2415-2427` (dispatch skips a fiber missing from the registry); `reactor/reactor.rs:1768-1774` (`event_next_deadline_us`); `reactor/reactor.rs:3819-3820` (`fiber_run` checks the thread reactor's live-fiber count) and `reactor/reactor.rs:3797-3798` (`fiber_run_wrapper` repeats the check on the fiber stack when a pooled fiber is reused); `reactor/reactor.rs:4671-4680` (`poll_driver_poll` runs `run_loop` only on `get_reactor()`'s reactor).
- **Suggested change:** Whether to keep the disk reactor is an open owner decision. Deleting `get_disk_reactor` removes public API and C++ ABI and rewrites the tests that pin its separate stackless executor and its exclusion from the thread's event wake state. Aliasing it to the thread's reactor breaks those same tests, so it is not a drop-in fix. Short of deletion, two body-only changes make the failure visible: have an event wait or fiber sleep fail with a clear message when the waiting fiber is not in the registry of the thread's own reactor (on a fiber stack that failure aborts the process; a check at creation would also refuse fibers that never wait, which work today), and have dispatch log an error when a READY or TIMEOUT event's fiber is missing from the registry.
- **See:** chapters 4 and 12 of this book; chapter 11 of the C++ book.

<a id="k82"></a>
#### K82. Dropping a `FiberPromise` without setting it leaves the waiting fiber parked forever

`FiberPromise<T>` has no `Drop` behaviour, and nothing signals a broken promise. `FiberFuture::get()` waits with no timeout while the value is unset, and the shared `BoxEvent` becomes ready only when a value is stored in it, which for a promise means `set_value`. If the producer drops its promise without setting it, for example on an early return or an error path, the consumer fiber stays parked for good. Its stack and everything it holds are never freed, not even when the thread exits: the suspended wait holds references to its own fiber and to the thread's reactor, so neither is ever destroyed. `wait_for(0)` also waits forever, and a timed `wait_for` cannot tell "not yet" from "never". The parked stack is never unwound.

- **Impact:** User code that hands promises to producers that can fail. Each lost promise keeps one fiber, its 1 MiB stack mapping and its captures for the life of the process, and keeps its thread's reactor from being destroyed when the thread exits. If that fiber was serving a request, the request never gets a reply. SRPC's own modules do not use `FiberPromise`.
- **Evidence:** Measured: with the promise set, the waiting fiber finished with the value; with the promise dropped unset, the waiter had not resumed after 2 s and was still in the reactor's fiber registry, and the process exited without destroying its reactor, which it did when the promise was set. In a separate run, fibers parked in event waits on a plain thread were still mapped after the thread exited, and that thread's reactor was never destroyed. Code: `reactor/future.rs:21-61` (`FiberPromise`, no `Drop`); `reactor/future.rs:79-92` (`FiberFuture::get` waits while unset); `reactor/future.rs:94-105` (`wait_for`); `reactor/reactor.rs:3419`, `reactor/reactor.rs:3431` and `reactor/reactor.rs:3433` (`event_wait_impl` holds the thread's reactor twice and the waiting fiber across the yield at `reactor/reactor.rs:3481`).
- **Suggested change:** Give `FiberPromise` a `Drop` that, when the value was never set, records a broken state and wakes the waiter. Then add a method such as `try_get` that reports it, and have `wait_for` return false; making `get()` panic instead would end the process, because the fiber runtime catches no panic and a panic cannot unwind out of the `extern "C"` fiber entry. The broken flag needs room in the shared state: a field on the generic `BoxEvent` adds no strong symbol but changes its layout, a C++ ABI change, and wrapping the state in a new type changes the `state_` declaration that the gate pins for `srpc.future`. The types are generic, so no strong symbol is added, but the generated C++ class gains a destructor, so run the dual-compile gate. Add a test that drops an unset promise while a fiber waits.
- **See:** chapter 5 of this book.

<a id="k83"></a>
#### K83. A second waiter, or a manual `continue_fiber`, strands a fiber in an event wait or wakes it at the wrong point

An event supports one waiting fiber, but nothing enforces it. `event_wait_impl` records the waiter in the event's single `wp_fiber_` slot without checking whether another fiber already waits. If a second fiber waits while the event is in WAIT, it overwrites the slot: the first fiber stays PAUSED with nothing left to resume it, and if its wait was timed, its deadline entry no longer matches and is dropped. If the second wait comes after the event became READY but before the owner's drain dispatched the first waiter, the second call finds the event ready, marks it DONE and returns; the drain then discards the queued entry, because it keeps only READY events, and the first waiter is stranded the same way. Separately, `Reactor::continue_fiber` resumes any paused fiber, including one parked in an event wait. That fiber returns from `wait()` early while the event still names it. When the event fires later, dispatch resumes the fiber again at whatever suspension point it has reached by then, a spurious wake, or fails a `reactor_verify` if the fiber is running at that moment. A spurious wake inside `FiberFuture::get` returns the default value. None of these cases is reported.

- **Impact:** Code that shares one event between fibers, or drives fibers by hand with `continue_fiber`. One fiber hangs silently, or a fiber resumes as if its condition held when it does not.
- **Evidence:** Read from source: `reactor/reactor.rs:3421-3425` (`event_wait_impl` returns on DONE and marks a ready event DONE, with no waiter check) and `reactor/reactor.rs:3477-3481` (overwrites `wp_fiber_`, sets WAIT, yields); `reactor/reactor.rs:2383-2385` (`run_loop` keeps only READY entries from the ready queue); `reactor/reactor.rs:2415-2427` (dispatch verifies PAUSED and resumes the fiber `wp_fiber_` names); `reactor/reactor.rs:2479-2492` (`continue_fiber` checks only that the fiber is not finished) and `reactor/reactor.rs:3855` (`fiber_do_continue` then requires a paused fiber, whatever it waits on); `reactor/future.rs:88-91`.
- **Suggested change:** At wait entry, fail loudly (on a fiber stack a panic aborts the process), or at least log, when the event is in WAIT or READY and `wp_fiber_` names a different live fiber; a fiber re-arming its own event enters with INIT or TIMEOUT and is unaffected. For the manual resume, `event_wait_impl` can tell once its yield returns: dispatch moves the event to DONE or TIMEOUT before it resumes the waiter, so an event still in WAIT or READY means the fiber was resumed by other means. Log that and, if `wp_fiber_` still names this fiber, clear it and move the event out of WAIT (to INIT, or to DONE when it is already READY), so a later firing resumes nothing. If it names another fiber, a second waiter has replaced this one and the event must be left alone, or that waiter is stranded instead. Clearing `wp_fiber_` alone would fail the waiter check in `event_test_impl` on the next `set()`. Both checks are body-only. Having `continue_fiber` itself refuse a fiber parked in an event wait needs a record of which fibers are parked, such as a "waiting on" field on `Fiber`, which changes its layout and so the C++ ABI. Add tests for a second waiter and for `continue_fiber` on a fiber parked in a wait.
- **See:** chapter 5 of this book.

<a id="k84"></a>
#### K84. A `WaitAll` built incrementally can complete before all its children are ready

`WaitAll::add_event` links the new child and appends it, but neither re-tests the composite nor resets its status. When an already-added child becomes ready, it tests its parents, and if every child added so far is ready, a `WaitAll` that nobody waits on yet moves from INIT to DONE. A later `add_event` leaves it DONE, and the next `wait()` returns at once, because a wait on a DONE event returns immediately. So `all.add_event(a); a.set(1); all.add_event(b); all.wait()` returns although `b` was never set, even though the documented rule, add children before waiting, was followed.

- **Impact:** Code that adds children to a `WaitAll` over time, for example as requests are sent, while earlier children can already complete. The wait ends early and the code continues as if every child were done. Building the composite in one step with `create_sp_waitall_from`, or adding every child before any of them can become ready, avoids it today.
- **Evidence:** Read from source: `reactor/reactor.rs:740-747` (`WaitAll::add_event`); `reactor/reactor.rs:1927-1936` (`event_parents_notify` tests parents in INIT or WAIT); `reactor/reactor.rs:3487-3489` (`event_test_impl` moves a ready INIT event to DONE); `reactor/reactor.rs:3421-3423` (`event_wait_impl` returns on DONE); `reactor/reactor.rs:770-777` (`WaitAll::is_ready` looks only at the current children).
- **Suggested change:** In `add_event`, release the `events_` borrow first, then call `self.test()` when the status is DONE; `event_test_impl` already moves a DONE event that is no longer ready back to INIT. Do not change how `event_wait_impl` treats DONE: a second wait on a DONE event returning at once is documented behaviour for every event type. The change is body-only; add a composite test for the add, set, add, wait order.
- **See:** chapter 5 of this book.

<a id="k85"></a>
#### K85. `run_loop(true, …)` returns as soon as anything it runs creates a fiber on its reactor

`Reactor::run_loop(infinite, …)` stores its `infinite` argument in `looping_` each time it is entered. On every reactor except the one a `PollThread`'s driver drains, the outer loop ends when `looping_` is false after a pass that found no work, and every `Fiber::create_run` and `create_run_fiber` ends with a nested `run_loop(false, true)` on the reactor that created the fiber (for `Fiber::create_run`, the thread's own reactor), which sets that reactor's `looping_` to false. So when a fiber or task resumed by an infinite `run_loop` on such a reactor creates a fiber on the same reactor, the infinite loop returns at its next idle pass, although nothing asked it to stop. The reactor a `PollThread`'s driver drains is different by design: there `run_loop` makes one pass and returns whatever its `infinite` argument, and `create_run` does not call `run_loop` but leaves the rest to the driver's turn, waking the driver when it is not already running. The generated C++ behaves the same way.

- **Impact:** Code on a thread without a `PollThread` that uses `run_loop(true, …)` as its main loop. The loop ends early, and work still parked on the reactor (sleeping fibers, pending events) is not served until something calls `run_loop` again. The `PollThread` driver never calls `run_loop(true, …)`, and on the reactor it drains no `run_loop` call makes more than one pass.
- **Evidence:** Measured: on a thread with no `PollThread`, with two sleeping fibers, where fiber B clears `looping_` after 1.5 s, `run_loop(true, true)` returned at 1.5 s; when fiber A also called `Fiber::create_run` after its 50 ms sleep, the loop returned at 50 ms, before fiber B had finished. Code: `reactor/reactor.rs:2253-2269` (`run_loop` decides whether a driver drains this reactor and sets `looping_` from its argument); `reactor/reactor.rs:2436-2455` (the driver's reactor ends after one pass); `reactor/reactor.rs:2456-2463` (the exit tests); `reactor/reactor.rs:4218-4223` (`reactor_create_run_fiber_at_impl` runs `run_loop(false, true)` when no driver drains the reactor).
- **Suggested change:** Change two lines of `run_loop`: write `looping_` on entry only when `infinite` is true, and end the outer loop when `bounded || !infinite || !looping_` (`bounded` being its existing test for the driver's reactor). A finite call then always returns after an idle pass without touching the flag, and clearing `looping_` still stops an infinite loop. Simpler variants fail: writing the flag only when infinite, without the new exit test, makes a nested finite call never return, and saving and restoring the flag loses a stop request made during the nested drain. The change is body-only but alters the generated `srpc.reactor` module, so run the dual-compile gate and `srpc_runtime_parity`.
- **See:** chapters 4 and 14 of this book.

#### Smaller items

- <a id="k86"></a> **K86. The fiber reuse pool never shrinks.** Both builds compile with `REUSE_FIBER`, and `Reactor::recycle` pushes every finished fiber onto an unbounded pool whose stacks are unmapped only when the reactor is destroyed, so a thread keeps one 1 MiB stack mapping, with every page it touched, per fiber of its peak concurrency for the rest of its life. Cap the idle pool in `recycle` and let excess fibers drop (body-only); returning idle stack pages to the kernel with `madvise` would need a new native leaf. (`reactor/reactor.rs:2540-2551`; read from source)
- <a id="k87"></a> **K87. Dropped events stay alive until a later event creation prunes them.** Every event factory keeps a strong reference in `Reactor::all_events_`, and `prune_finished_events` runs only from a factory once the list reaches a high-water mark that it then resets to twice the retained count plus 64, so after a burst a thread that goes quiet keeps dead events, and what they hold (such as a `FiberChannel` receive predicate's frame queue), indefinitely. Keep the registration, which keeps destruction on the owner thread, but bound retention in time, for example by pruning from an idle pass or decaying the mark, and clear the receive predicate after each `FiberChannel` wait; both are body-only. (`reactor/reactor.rs:2466-2475`, `reactor/reactor.rs:2949-2955`; read from source)
- <a id="k88"></a> **K88. During `create_run`'s drain, ordinary code sees the new fiber as running.** On a reactor that no `PollThread` driver drains (the thread's own reactor on a thread without a `PollThread`, the disk reactor, a `Reactor::new()`), `reactor_create_run_fiber_at_impl` runs its `run_loop(false, true)` before it restores the previous running fiber, so stackless polls, predicate tests and deadline handling in that drain see `in_fiber_context()` as true and `Fiber::current_fiber()` as the just-created fiber, and `this_fiber::r#yield()` there panics in `fiber_do_yield`'s status check, where it should do nothing (or, when `create_run` was called from inside a fiber, suspend that fiber); on the reactor a `PollThread`'s driver drains, `create_run` runs no drain and only wakes the driver when it is not already running. Restore the previous running fiber before the drain (body-only). (`reactor/reactor.rs:4188`, `reactor/reactor.rs:4218-4226`; read from source)
- <a id="k89"></a> **K89. A `TimeoutEvent` wait registers a second deadline and can end as TIMEOUT.** `create_sp_timeout_event` already registers the deadline that makes the event ready, but `TimeoutEvent::wait` is itself a timed wait that adds a second entry; when the event is created and waited in the same microsecond, as `fiber_sleep` usually does, that entry falls due one microsecond before the event is ready, and a drain whose two clock reads (when it takes the expired entry and when it tests the event) both fall in exactly that microsecond resumes the waiter with status TIMEOUT instead of DONE. Make `TimeoutEvent::wait` an untimed wait (body-only), which also halves the deadline entries per fiber sleep, and update the test that counts a waited `TimeoutEvent`'s two entries (`tests/reactor_deadline_rust.rs:121-123`). (`reactor/reactor.rs:600-602`, `reactor/reactor.rs:2974`, `reactor/reactor.rs:653-655`; read from source)
- <a id="k90"></a> **K90. Huge timeouts wrap around to an immediate timeout.** Deadlines are computed with plain `u64` addition, so `wait_timeout(u64::MAX)` or a very long fiber sleep wraps to a deadline in the past in a release build and in the generated C++ (the wait ends at the next pass, the sleep returns at once), and panics on overflow in a debug build; `SharedIntEvent::wait_until_gte` also casts a negative `i32` timeout to a huge `u64`, which wraps the same way. Use `saturating_add` for deadlines (it already lowers to C++ elsewhere in the tree) and handle a negative `i32` timeout explicitly (zero means no timeout here, so clamping at zero would make it wait forever); both are body-only. (`reactor/reactor.rs:3467-3468`, `reactor/reactor.rs:3596`, `reactor/reactor.rs:2974`, `reactor/reactor.rs:3706`; read from source)
- <a id="k91"></a> **K91. `SharedIntEvent` predicate waits miss values below 1 and accumulate.** `SharedIntEvent::set` re-tests a waiter only when the new value is at least the waiter's target, and a predicate waiter's target is always 1, so `set(0)` never wakes `wait(|v| v == 0)`; `wait` also never removes its waiter, so the list grows by one per call that has to wait. Skip the target filter for predicate waiters and remove the waiter after the wait, as `wait_until_gte` does (body-only); safe Rust can hardly reach this because the methods hold `&mut self` across the suspension, but C++ code can. (`reactor/reactor.rs:3679-3691`, `reactor/reactor.rs:3717-3729`; read from source)
- <a id="k92"></a> **K92. A disarmed ping ticket still wakes its owner.** `event_ping_disarm` removes the armed entry but leaves the ticket bound to the owner's ping ingress, so after the first `FiberChannel` receive that finds its queue empty, frames delivered while no receive is parked still queue the ticket and can wake the owner's `PollThread` driver (at most once per driver turn), only for that turn to find nothing armed; because the drain counts the ticket as work, the driver then also runs one more, empty turn. Also clear the ticket's binding in `event_ping_disarm` (body-only). (`reactor/reactor.rs:2053-2062`, `reactor/reactor.rs:2100`, `reactor/reactor.rs:2447-2452`, `rpc/fiber_channel.rs:88-92`; read from source)
- <a id="k93"></a> **K93. `n_active_fibers_` drifts negative.** The counter is incremented only in `Reactor::continue_fiber` but decremented on every yield and every finish, and the `create_run` path never increments it, so it falls by one per `create_run`: after 107 `create_run` calls, with no fiber alive, it read -107. Increment it on every entry onto a fiber stack instead (body-only), and meanwhile use `n_busy_fibers_` for the number of unfinished fibers. (`reactor/reactor.rs:2494`, `reactor/reactor.rs:3788-3791`, `reactor/reactor.rs:3807`, `reactor/reactor.rs:3849`; measured)
- <a id="k94"></a> **K94. Vestigial reactor state and a needless string per event.** Nothing in SRPC sets `Reactor::slow_` to true (`is_slow` only clears it), so `QuorumEvent::is_slow()` always returns false unless application code sets the public field; `slow_count_`, `trying_count_`, `n_active_fibers_2_`, `Fiber::dep_id_` and `Fiber::need_finalize_` are never written after construction; and `event_state_seed` allocates the string "not recorded" for every event, including each nonzero fiber sleep and each `FiberChannel` receive that finds its queue empty on an open channel, into a field nothing reads. Drop the seed write (body-only) and document or retire `is_slow`; removing the fields or `is_slow` changes the pinned `Reactor` constructor, `Fiber`'s layout and pinned `::janus` symbols, so batch it with another ABI re-pin. (`reactor/reactor.rs:5558-5563`, `reactor/reactor.rs:3536-3540`, `reactor/reactor.rs:2184-2191`; read from source)
- <a id="k163"></a> **K163. LeakSanitizer does not scan fiber stacks, so an object that only a fiber's frame points to at exit is reported as leaked.** A fiber's stack is an anonymous mapping from `srpc_fiber_init`, 1 MiB of stack above a `PROT_NONE` guard page, and nothing tells the sanitizers about it: `reactor/srpc_fiber.c` registers no LeakSanitizer root region, and neither it nor the `fiber_context_*.S` switch calls `__sanitizer_start_switch_fiber` or `__sanitizer_finish_switch_fiber`. LeakSanitizer looks for pointers in thread stacks, thread-local storage, registers, globals and registered root regions, so when its exit check stops the process while the only pointer to an object is a local in a fiber's frame, it reports the object as leaked although the fiber would have freed it. A program meets this when it returns from `main` with work still running on a poll thread's fibers. `Client::close` posts the close as a job, `Server`'s destructor posts its listener's close the same way, and the driver runs each job in a fiber. Dropping every handle does not join the poll thread when the last `PollThread` reference goes away on the poll thread itself, as the server listener's does: `PollThread::shutdown` called there logs "Called from poll thread, skipping join" and returns. [K54](#k54) was this case. From the moment `close_binding` moved the client's channel proxy out of the connection (`rpc/client.rs:1242`) until it dropped it (`rpc/client.rs:1251`), the only pointer to the control block of the proxy's `rusty::Arc` was a local on the job's fiber stack. A stop in that window reported the control block, its 8-byte `Box` and the 16-byte `TcpChannelShim` (48 bytes in three allocations). A stop inside one of the job's frees reported 96 bytes in four (inside the free of a 48-byte block of the `rusty::Waker` that `tcp_writer_park` copied) or 24 bytes in one (inside the control block's own free, after the `Box` and the shim were freed). The poll thread freed the block once the check let it run again. A test that destroys its clients and servers and then calls `shutdown()` on its `PollThread` from the test thread, as `tests/runtime_parity_test.cc` does since `ad49b7c`, avoids it, because the stopping driver runs the posted jobs before the join returns. Register each stack as a root region in `srpc_fiber_init`, behind a sanitizer feature test (`__has_feature(address_sanitizer)` or `__has_feature(leak_sanitizer)`, or `__SANITIZE_ADDRESS__`), and unregister it before `munmap` in `srpc_fiber_destroy`. That is a change to a pinned native kernel, reviewed against `scripts/native-kernels.json`, and it has a cost: LeakSanitizer then scans every registered stack in full, 1 MiB each, where stale words in parts that no frame uses can keep a really leaked object reachable. Both builds define `REUSE_FIBER` (`build.rs:48`, `CMakeLists.txt:198`), whose pool keeps finished fibers' stacks mapped, and so registered, for reuse. The switch annotations would cover only the running fiber; they were not tried. (`reactor/srpc_fiber.c:30-68` (`srpc_fiber_init`) and `:70-78` (`srpc_fiber_destroy`), `reactor/reactor.rs:4289-4296` (`job_spawn_work`), `reactor/reactor.rs:3072-3075` (the skipped join), `reactor/reactor.rs:4354-4359` (`pollthread_drop`), `rpc/client.rs:1712-1723` (`Client::close`), `rpc/server.rs:778-797` (`Server`'s drop), `rpc/tcp_channel.rs:361` (the listener's `poll_thread_`). Measured under AddressSanitizer with the parity fixture as it was before `ad49b7c`: a scratch copy of `reactor/srpc_fiber.c` with that registration, linked ahead of `libsrpc.a`, gave a leak report in 0 of 600 runs, against 25 of 600 for a control that makes the same calls on a zeroed static buffer of the same size, run interleaved; with the client's close job held for 500 ms in its `shutdown(2)` call, 0 of 100 (and 0 of 30), where the same hold without the registration reported in 30 of 30. The registration was not run through the battery, the gates or `cargo test`. In every leak report from a run that logged LeakSanitizer's threads (17 of 17 left to their own timing and 100 of 100 with the hold in the measurements of `ad49b7c`, and 243 of 243 in the runs that traced [K54](#k54)), the poll thread's stack pointer was on a fiber, outside its thread stack. The reverse does not hold: of 1,159 runs of the unmodified fixture that ended without a report, 18 showed the same. A parked fiber that holds the only pointer should be reported the same way, but that was not measured. A survey of the address battery after `ad49b7c`, each of its 34 binaries run 20 times with the battery's environment plus `LSAN_OPTIONS=log_threads=1`, found no leak report and no thread with its stack pointer outside its stack, and only the main thread alive at the exit check in 680 of 680 runs. `test_rpc_transport_matrix` logged the skipped join three times in each of its 20 runs, so it leaves poll threads unjoined, but they had exited before the check. 222 of the 680 runs, from 12 of the 34 binaries, printed AddressSanitizer's warning that it is ignoring `__asan_handle_no_return` ("False positive error reports may follow"), 176 of them on the line after the reactor's "create a fiber scheduler"; the warning was not traced further. Targets outside the battery were not surveyed. The Rust lane runs no leak checker, and it has the same ownership and the same unscanned stacks: a copy of the Rust twin of the parity fixture without its join, built with nightly Rust's `-Zsanitizer=leak` rather than the repository's Cargo invocation, reported a leak in 0 of 300 runs left to their own timing and in 20 of 20 runs with the close job held in its `shutdown(2)` call; the twin with its join, under the same hold, reported in 0 of 20.)

### Poll thread and driver

<a id="k95"></a>
#### K95. A OneTimeJob submitted again after it has run never runs again, and its poll thread then wakes over 900 times a second

`OneTimeJob::Work` clears the job's ready flag before it calls the callback, and nothing sets the flag again, so a `OneTimeJob` runs at most once in its lifetime, not once per submission. When the same `Arc` is passed to `PollThread::add` after the job has run, the driver queues it again: its duplicate check looks only at jobs still in the queue, and a ready job leaves the queue when its fiber starts. From then on every driver pass finds `Ready()` false and puts the job back. The callback never runs again and nothing is logged. While any job is queued, the driver re-arms a 1 ms re-check timer, so an otherwise idle poll thread now wakes on almost every tick of Lion's millisecond clock until it shuts down or the job is withdrawn by sending `PollCommand::RemoveJob` on the public `sender_` field. `PollThread` has no method that removes a job, in Rust or in C++ ([K99](#k99)). The driver never calls `Done()`, so it cannot tell a spent job from one that is still waiting. If the second submission arrives while the first `Work` is suspended in its fiber, `job_ready` forms a second `&mut dyn Job` to the job while `Work`'s `&mut self` is still live on the suspended stack, which Rust's aliasing rules forbid.

- **Impact:** Any Rust or C++ caller that keeps a `OneTimeJob` and submits it again after its first `Work` has started; a second submission while the job is still queued is ignored and costs nothing. The callback is lost without a trace, and each affected poll thread spends roughly 1 to 2% of a core on wakeups until shutdown, unless the job is withdrawn by hand. Every job SRPC itself submits is a fresh object, so the library does not trigger this on its own.
- **Evidence:** Measured: in both a Rust and a C++ program, resubmitting a `OneTimeJob` after its first run left its run count at 1 (still 1 after 2.2 s in the Rust run), and the idle poll thread's context switches rose from about 9 per second to 916–934 per second, costing about 10–17.5 ms of CPU per second across the two Rust runs; there, sending `PollCommand::RemoveJob` on `sender_` brought the rate back to 10 per second. Read from source: `base/misc.rs:113` (`OneTimeJob::Work`), `reactor/reactor.rs:4932` (`poll_driver_add_job`, which ignores a submission only while the same `Arc` is still queued; the runs did not isolate this), `reactor/reactor.rs:4948` (`poll_driver_trigger_jobs`, which re-queues an unready job), `reactor/reactor.rs:4728` (`poll_driver_arm_timer`, the 1 ms re-check), and `reactor/reactor.rs:4283` (`job_ready`, the second `&mut`; not tested).
- **Suggested change:** In `poll_driver_trigger_jobs`, drop a job whose `Ready()` is false and whose `Done()` is true, and log it at WARN, so a spent job can no longer hold the re-check timer. Keep a set of the identities whose `Work` is still running, refuse to queue those, and never call `Ready()` or `Done()` on them, which also removes the aliasing `&mut`. Dropping on `Done()` changes the contract for a custom `Job` that reports `Done()` while it waits to become ready again, so the book must state the new rule. A regression test submits one `OneTimeJob` twice and checks that the callback ran once, the job queue empties, and the thread's context-switch rate returns to the `an_idle_poll_thread_does_not_spin` baseline. This is a proposal. It should touch only private function bodies and one private driver field; confirm with the dual-compile gate that the C++ ABI does not move.
- **See:** chapters 4 and 6 of this book; chapter 6 of the C++ book.

<a id="k96"></a>
#### K96. `add_proxy` silently drops a pollable that epoll refuses to register

`PollThread::add_proxy` hands the pollable to the driver. The driver rejects a negative descriptor, a closed proxy and a second registration of a live descriptor, then registers the descriptor with Lion through `AsyncFd::new`. If that registration fails, the driver returns early and drops the proxy: nothing is logged, `close()` is not called, and no error reaches the caller, who has no acknowledgment to wait for. The owner believes the pollable is registered, and its `handle_read` simply never runs. Registration fails, for example, when the epoll backend refuses the descriptor: with EEXIST for a descriptor already registered on that poll thread (for example a socket a lion-net stream already holds), or with EPERM for a descriptor epoll cannot watch, such as a regular file. The registration always asks for both read and write readiness, whatever `poll_mode()` says; the mode only selects which handlers the adapter task runs.

- **Impact:** Code that registers its own pollables through `add_proxy`, in Rust or C++. A refused registration turns into a silent hang of whatever waits on that descriptor, with nothing in the log to explain it. SRPC's own transport does not use `add_proxy`, so RPC traffic is not affected.
- **Evidence:** Read from source: `reactor/reactor.rs:4853` (`poll_driver_add` returns on a failed `AsyncFd::new` with no log and no close; the earlier silent returns are at `:4839` and `:4848`), `lion-reactor/src/async_fd.rs:164` (`AsyncFd::new` always registers for both directions and returns the backend's error), `reactor/epoll_wrapper.rs:279` (`SrpcEpollBackend::register` is EPOLL_CTL_ADD and fails with EEXIST for a descriptor registered twice).
- **Suggested change:** On a failed registration, log the descriptor and the errno at ERROR, and log the duplicate-live rejection at WARN. Closing the refused proxy would be a semantic change (shutdown and the other rejections drop without `close()`), so treat it as a separate decision, and do not call `handle_error`, which the poll thread never calls. A test registers a regular-file descriptor (EPERM) and checks the log. This is a proposal; the change stays inside `poll_driver_add`'s body.
- **See:** chapter 6 of this book.

#### Smaller items

- <a id="k97"></a> **K97. `PollThread::create()` aborts the process when its epoll instance, eventfd or Lion runtime cannot be created.** The worker thread checks the backend (the epoll instance and eventfd together) and the runtime with two assertions that discard the `io::Error`, so a process out of descriptors aborts on the worker thread, asynchronously and usually after `create()` has returned, leaving a stack trace on stderr (in Rust also a panic message with a file and line) but never the errno; `Server` and `ClientPool` call `create()` implicitly when given no poll thread. Log the errno before each assertion, and add a `PollThread::try_create() -> Result<Arc<PollThread>, std::io::Error>` (spelled out, because the emitter lowers the `io::Result` alias to a type that needs a default value, which `Arc` lacks) that builds the `SrpcEpollBackend` (which is `Send`) on the calling thread and waits for the worker to report whether its Lion runtime built; that adds a C++ symbol and needs an ABI table row. (`reactor/reactor.rs:4484` (`pollthread_run`), `base/threading.rs:283` (`spawn_abort_on_panic`), `reactor/epoll_wrapper.rs:238` (the `io::Result` lowering note), `rpc/server.rs:526`, `rpc/client.rs:2010`; read from source)
- <a id="k98"></a> **K98. A stopping poll thread's last drain has no budget, so fibers that keep waking each other keep `PollThread::shutdown` from returning.** On a `PollThread`, `run_loop` on the driver's Reactor runs one pass per call, and a pass that found work sets the driver's wake flag; the driver then returns to Lion with a self-wake, so Lion's loop, which parks its reactor and polls its other ready tasks on every tick, keeps running the thread's reader, writer and accept tasks while the fibers keep waking (the reader and writer bound their own turns with 16-step budgets). The turn that takes a `Shutdown` command has no next turn: inside that one poll it repeats `run_loop` for as long as the wake flag is set again after a pass, without yielding to Lion and without taking commands or jobs. Two fibers passing a baton, or a fiber that keeps waking itself, set the flag on every pass, so the drain never ends, the driver task never finishes, and a `shutdown()` called from another thread, directly or by dropping the last `PollThread` handle, blocks in its join for good. The flag is shared, so each `add`, `add_proxy`, `remove_fd`, `request_close` or `update_mode` call from another thread during the drain adds at most one more pass, and the command it sends is never run ([K100](#k100)). A ping or stackless wake from another thread is work for the pass that takes it, so that pass sets the flag again, and a thread that pings at least once per pass holds the drain open as a baton does. The bounded-turn tests cover a stop drain that reaches quiescence and a baton that is stopped before `shutdown()`, not a stop drain that never quiesces. Bound the stop drain (after a fixed number of passes that find work, log at ERROR how many fibers remain registered and return, leaving them abandoned as [K101](#k101) describes), and continue it on what the pass itself found (the ready queue, pinged tickets and the ready stackless queue) rather than on the shared flag; expected to stay in `poll_driver_poll`'s body, so confirm with the dual-compile gate, and add a test that shuts a poll thread down while a baton runs. (`reactor/reactor.rs:2268` (`run_loop`'s `bounded` predicate), `reactor/reactor.rs:2436` (the bounded pass sets the wake flag when it found work), `reactor/reactor.rs:4695` (the stop drain in `poll_driver_poll`), `reactor/reactor.rs:4712` (the self-wake), `reactor/reactor.rs:997` (`poll_driver_wake`, called by every `PollThread` command method and, through `:1021`, by pings and stackless wakes), `reactor/reactor.rs:2067` (`event_ping_drain`, which reports any drained ping as work), `rpc/tcp_channel.rs:1901` and `:2010`, `tests/mako_bounded_turn_rust.rs:60` and `:130`; read from source)
- <a id="k99"></a> **K99. A queued job can be withdrawn only by writing to the public `sender_` field, and that send does not wake the driver.** The driver handles `PollCommand::RemoveJob`, but no `PollThread` method sends it, and a raw `sender_.send` is noticed at the driver's next wake (within about 1 ms while any job is queued, since the re-check timer is armed); `sender_`, `join_handle_`, `poll_thread_id_bits_` and `shutdown_called_` are all public in Rust, so user code can also break shutdown or the self-join check. Add `PollThread::remove(job)` that sends and then wakes, like `add`, and switch `tests/job_identity_rust.rs` to it; it is a new C++ symbol and needs an ABI table row, and the fields can become private once tests read them through accessors, which are new C++ symbols as well. (`reactor/reactor.rs:3034` (`PollThread`), `reactor/reactor.rs:4817` (`poll_driver_process_commands`); read from source)
- <a id="k100"></a> **K100. Commands sent while a poll thread is tearing down are accepted and then dropped unrun.** After the driver's last channel drain, `pollthread_run` unbinds, retires the pollables and drops the runtime before it drops the receiver, so a job, pollable or close request sent in that window succeeds, is never run, and is never logged, and a `remove_fd` request sent then is still counted. Make the driver's receiver an `Option`, take and drain it when the driver stops, log each drained command at ERROR (a send between that drain and the receiver's drop can still be lost), and reword the `get_remove_count` comment to say it counts requests the channel accepted; the change touches function bodies and a private field's type, so confirm with the dual-compile gate. (`reactor/reactor.rs:4506` (`pollthread_run`), `reactor/reactor.rs:3105` (`remove_fd`); read from source)
- <a id="k101"></a> **K101. Fibers abandoned when a poll thread shuts down leak without being counted or logged.** A fiber still waiting on an event or a sleep when the driver stops is never resumed, and nothing reclaims it: its own stack holds an `Rc` to its `Fiber`, so the fiber and its stack mapping are never freed and nothing on that stack is dropped, and the same frame holds references to the thread's `Reactor`, so that reactor is never dropped at thread exit and `Reactor::drop`, whose only mention of fibers is a DEBUG line, never runs (chapter 3 of this book describes this leak). Stackless tasks cancelled at the same shutdown are counted and logged at ERROR, but nothing counts or reports abandoned fibers, and the shutdown test leaves two such fibers suspended and asserts nothing about them. In `pollthread_run`, after `block_on` returns, read the size of the fiber registry (which holds only unfinished fibers; this does not depend on `Reactor::drop` running), add it to an abandoned-fiber counter in a plain counters struct like `StacklessCancelReport`, log at ERROR, and extend the test; reclaiming the fibers would need them to resume and return, a separate design change. Confirm with the dual-compile gate, since a new counter can move the C++ ABI. (`reactor/reactor.rs:3419` and `:3431-3433` (`event_wait_impl`'s `Rc<Reactor>` and `Rc<Fiber>` locals, live across the yield), `reactor/reactor.rs:856` (`fiber_task_t::drop`, the only caller of the stack's unmap), `reactor/reactor.rs:2786` (`Reactor::drop`'s DEBUG line), `reactor/reactor.rs:2550` (`Reactor::recycle`), `tests/pollthread_lion_rust.rs:884`; read from source)
- <a id="k102"></a> **K102. Stale deadline entries can wake an idle poll thread for nothing.** A timed wait that ends early leaves its deadline entry behind, and the driver sleeps until the earliest entry, stale or not, so it can wake at the deadline of a wait that is long over; the sweep that a deadline push runs once the entry count passes a threshold bounds this to roughly 64 plus twice the live entries, each costing at most one wake at its own deadline (two when Lion's truncated millisecond clock fires the timer early), not a steady spin. Before arming the timer, pop head keys whose entries are all stale (`event_deadline_is_live` reads statuses only), or have an early-ending wait remove its own entry; expected body-only, to be confirmed with the dual-compile gate. (`reactor/reactor.rs:1742` (`event_deadline_sweep`), `reactor/reactor.rs:1768` (`event_next_deadline_us`), `reactor/reactor.rs:4730` (`poll_driver_arm_timer`); read from source)
- <a id="k103"></a> **K103. Job admission scans the whole queue, so a large batch of jobs costs quadratic time in one driver poll.** Each `AddJob` compares its identity against every queued job, including ready jobs added earlier in the same batch, and `RemoveJob` runs a full `retain`; the code comment assumes the queue is nearly empty. If profiling shows a cost, keep a set of queued identities beside the ordered `Vec` (keeping deduplication and submission order) and correct the comment. (`reactor/reactor.rs:4932` (`poll_driver_add_job`); read from source)
- <a id="k104"></a> **K104. `make_pollable_proxy_from_typed_arc` cannot be called from Rust, and its generated C++ trait lanes could not compile.** Its bound is a private trait, `PollableSharedTarget`, that nothing implements, so only C++ tests use the factory; in the generated module the trait-lane functions require a concept that is never exported or specialized, and their bodies call `self_.poll_.fd()` with `.` on an `Arc`. Either make the typed-`Arc` shim an explicit C++-only adapter or retire it in favour of the generated `PollableBaseAdapter<U>` (both change the exported C++ surface), and fix the `Arc` receiver lowering in rusty-cpp rather than in generated code. (`rpc/pollable_proxy.rs:27`, `rpc/pollable_proxy.rs:88`, `srpc.pollable_proxy.cppm:3155`, `srpc.pollable_proxy.cppm:3410`; read from source)
- <a id="k105"></a> **K105. Every Lion poll of a stackless task on a poll thread, and every driver loop iteration, republishes an equivalent waker under a mutex.** Each poll clones its waker into `stackless_lion_forward_to`, which locks and drops the old one, though only a waker captured during the inline first poll needs the forwarder, and the driver clones and stores its waker on every loop pass though the context is the same for the whole poll; the loop takes another pass within one poll only when the next deadline passed during the turn, since a pending wake ends the poll with a self-wake. Point the forwarder once on the first Lion poll (any waker for the task wakes the same task; comparing Lion wakers with `will_wake` does not work, because Lion builds a new one per poll) and hoist the driver's store out of its loop; keep the change only if `run_rpc_echo_bench.sh --compare` and rpcbench's async mode show a difference larger than the trial spread. (`reactor/reactor.rs:5313` (`stackless_lion_forward_to`), `reactor/reactor.rs:5333`, `reactor/reactor.rs:4702` (`poll_driver_poll`); read from source)

### Base utilities and native kernels

<a id="k106"></a>
#### K106. `Time::now`'s flag switches clocks, and `Timer` runs on the wall clock

`Time::now(accurate)` and `time_now_us(accurate)` look like a precision switch, but the flag chooses between two clocks with different origins. `true` reads `CLOCK_MONOTONIC` microseconds from an unspecified origin; `false` reads `CLOCK_REALTIME_COARSE` microseconds since the Unix epoch. Every SRPC deadline (`this_fiber::sleep_until_us`, `TimeoutEvent`, the reactor's deadline map) is on the monotonic clock. A deadline built from `Time::now(false)`, or in C++ from the system clock, therefore lies decades in the future: `sleep_until_us` accepts it and the fiber never wakes, with no error. A difference between a `now(true)` and a `now(false)` reading is meaningless. `Timer`, the public stopwatch next to `Time`, measures with `gettimeofday`, a wall clock that NTP or an administrator can step. `elapsed()` subtracts with `wrapping_sub`, so a backward step that moves the clock behind the start reading reports about 1.8e13 seconds. Calling `elapsed()` before `start()` hits `abort_if_false`, a bare `std::process::abort()` that prints nothing, in both lanes. No SRPC code calls `Time::now(false)` or `Timer`. Both exist only for consumers.

- **Impact:** Users of the public basetypes API. A deadline on the wrong clock is a silent hang. A `Timer` used for latency figures can report nonsense after a clock step. A `Timer` misuse ends the process with no message to explain it.
- **Evidence:** Read from source: `base/basetypes.rs:632` (`time_now_us`) calls `srpc_clock_monotonic_us` or `srpc_clock_realtime_coarse_us` (`misc/srpc_timing.c:43`, `misc/srpc_timing.c:50`). `reactor/fiber.rs:61` (`sleep_until_us`) compares its argument with `Time::now(true)`. `Timer::start`, `stop` and `elapsed` read `srpc_gettimeofday_us` (`base/basetypes.rs:676`, `base/basetypes.rs:684`, `base/basetypes.rs:697`). `elapsed` checks `begin_us` with `abort_if_false` (`base/basetypes.rs:694`, defined at `base/basetypes.rs:626`) and subtracts with `wrapping_sub` (`base/basetypes.rs:701`). `tests/basetypes_rust.rs:233` and `tests/basetypes_rust.rs:241` pin the wall-clock epochs of `now(false)` and `Timer`, and `tests/basetypes_rust.rs:251-255` pins the wrapping result.
- **Suggested change:** Add accessors that name their clock, for example `monotonic_us()` and `wall_coarse_us()`, keep `now(bool)` for compatibility, and document that only the monotonic reading may be compared with SRPC deadlines. Move `Timer` onto `srpc_clock_monotonic_us`, subtract with `saturating_sub`, and replace `abort_if_false` with `verify_at` so a misuse is reported instead of aborting silently (the report names the check's own line, in `base/basetypes.rs` in Rust and in the generated module in C++, not the caller). That makes `srpc.basetypes` import `srpc.debugging`, which it does not do today, so the pinned import inventory changes; and `verify/src/main.rs` path-links `base/basetypes.rs` without `base/debugging.rs`, so the Verus crate needs that module or a stub. The new accessors are additive C++ ABI rows. Changing `Timer`'s clock keeps its layout but changes what its public `begin_us` and `end_us` fields hold, so the test pinned at `tests/basetypes_rust.rs:241` changes with it, and `saturating_sub` changes the result pinned at `tests/basetypes_rust.rs:251-255`.
- **See:** chapter 3 and chapter 16 of this book.

<a id="k107"></a>
#### K107. Sparse-integer decoding: `load64` promises too little, and `v32` accepts 64-bit encodings

`SparseInt::load64` is a public `unsafe fn`. Its `# Safety` section says that markers below `0xFE` need only as many readable bytes as the first byte selects. Its body always wraps the pointer in a nine-byte slice with `core::slice::from_raw_parts(buf, 9)`. In Rust, creating a slice over bytes that are not readable is undefined behaviour even if the decoder never reads them. A caller who follows the documented contract, for example by decoding a one-byte value at the end of an allocation, therefore has undefined behaviour. The in-tree caller is safe because `v64::deserialize` decodes from a zeroed `[u8; 9]`. The second problem is on the 32-bit side. `v32::deserialize` reads as many bytes as the leader's class says, up to nine, and calls `SparseInt::load32`. For any class of five or more, `load32` takes bytes 1 to 4 and ignores the rest. A 64-bit value (a class 6 to 9 leader, or a class-5 value outside the `i32` range) that arrives where a `v32` is expected, for instance after the two peers' schemas drift apart, decodes to an unrelated number. No error is raised, and the stream stays aligned, so nothing downstream notices. This covers the reply header's error code, which is a `v32`. The envelope's kind tag calls `load32` itself; there a wrong kind that no type registered fails a `verify_at` in `SerializableRegistry::create`, which panics.

- **Impact:** Rust code that calls `SparseInt::load64` directly and relies on its rustdoc. The undefined behaviour is a Rust-language rule, so it concerns the Rust lane. Separately, when a peer writes a `v64` where the receiver reads a `v32`, any value outside the `i32` range arrives silently wrong instead of failing to decode; values inside that range, and a `v32` read as a `v64`, decode correctly.
- **Evidence:** Read from source: `base/basetypes.rs:537-552` (`SparseInt::load64`, with the contract at 541-544 and `from_raw_parts(buf, 9)` at 550), compared with `dump64`'s nine-byte contract at `base/basetypes.rs:481-496`. `base/basetypes.rs:528-533` (`SparseInt::load32` reads `buf[1..5]` for every class of five or more). `misc/serializable.rs:741-753` (`v32::deserialize`) and `misc/serializable_envelope.rs:132` (`SerializableEnvelope::load`, which decodes its kind tag the same way), and `misc/serializable.rs:1185` (`serializable_registry_create_impl` verifies that the kind is registered).
- **Suggested change:** Make `load64`'s `# Safety` text require nine readable bytes, as `dump64` and the function's own `SAFETY` comment already do. That is a rustdoc-only edit. Alternatively, build the slice with the length the marker selects (nine for `0xFE` and `0xFF`), which makes the weaker contract sound; but `sparseint_load64`'s verified contract requires `buf.len() >= 9` (`base/basetypes.rs:256`), so that option also means relaxing that precondition and re-proving it. For `v32`, and for the envelope's kind tag, treat a leader class above 5, and a class-5 value outside the `i32` range, as malformed: reject a leader class above 5, decode the rest through `sparseint_load64`, check that the result fits in `i32`, and fail through the same path that rejects a short read, which is `verify_at` today and becomes a recorded decode error once [K21](#k21)'s fail-soft step reaches these reads. A receiver then fails on such input the way it fails on a truncated value: `verify_at` panics, and on a poll thread that aborts the process, so a skewed peer that today yields a wrong value would instead take the receiver down. The wire format and the C++ ABI are unchanged. Add a test that feeds `0xF8` to `0xFF` leaders to `v32` decoding.

<a id="k108"></a>
#### K108. In C++, a panicking SRPC worker thread aborts without saying why

`threading::spawn_abort_on_panic` runs a body under `catch_unwind` and calls `abort()` if the body panics. SRPC runs each `PollThread`'s OS thread under it, as well as the client's detached reconnect and retry workers. In Rust, the default panic hook prints the message before `catch_unwind` returns, so the process leaves the reason on stderr. In the generated C++, a panic is a thrown exception, because SRPC does not build with `RUSTY_PANIC_ABORT`. `rusty::panic::catch_unwind_std` turns that exception into an `Err` payload, and the wrapper calls `std::abort()` without looking at the payload. The process dies with a bare `SIGABRT`. A failed `verify` still prints a stack trace first, because `verify_failed` writes one, but its `verify failed at <file>, line <n>` text exists only in the discarded payload. An `unwrap()` failure prints nothing at all. Tasks on a poll thread abort through `PollTaskUnwindAbort` instead. It logs one fixed FATAL line, so in C++ the panic message is lost there as well.

- **Impact:** C++ users. An invariant failure or a failed `unwrap()` in a client worker, in a `PollThread`'s thread body, or in a task's poll on a poll thread ends the process with at most a stack trace (for a failed `verify`) and, in a task's poll, the fixed FATAL line, and never the panic message, so a production crash is diagnosed from that trace or a core dump, if either exists. Code inside a fiber is covered by neither guard: a fiber runs on its own stack, entered through `srpc_fiber_entry_trampoline`, with no catch frame above it.
- **Evidence:** Read from source: `base/threading.rs:283-293` (`spawn_abort_on_panic`). Its generated form in `srpc.threading.cppm` calls `catch_unwind_std` and then `std::abort()`. Callers are at `reactor/reactor.rs:4341` (`PollThread`) and at `rpc/client.rs:902`, `rpc/client.rs:1407` and `rpc/client.rs:2645`. `base/debugging.rs:138-149` (`verify_failed`) puts the location only into the panic payload. `reactor/reactor.rs:4468-4479` (`PollTaskUnwindAbort`) logs a fixed line. `reactor/srpc_fiber.c:18` (`srpc_fiber_entry_trampoline`) starts each fiber on its own stack, and `reactor/reactor.rs:5456` (`fiber_task_entry_thunk`) calls the body with no `catch_unwind`. Only the Rust test `tests/thread_spawn_rust.rs:18-31` checks that the message reaches stderr. C++ tests that create a `PollThread` run through the wrapper, but none panics inside it.
- **Suggested change:** On `Err(payload)`, print the payload before aborting. Downcast it to `String`, then to `&'static str`, and write it to stderr. Writing through `log_line(Log::FATAL, …)` instead would make `srpc.threading` import `srpc.logging`, which changes the pinned import inventory. `PollTaskUnwindAbort` is a drop guard with no access to the payload, so covering poll-thread tasks needs the same catch-and-print around each task's poll. rusty's `BoxAny` has `downcast_ref`, and `rusty/panic.hpp` already has an `any_message` helper. `server_invoke_shutdown_hook_safely` (`rpc/server.rs:713`) already downcasts a caught payload to `&str` and `String`, and its generated C++ keeps both downcasts, so the pattern lowers; the change itself is a proposal and has not been tested. Printing to stderr is a body-only change, with no expected ABI change. The Rust lane then prints the message twice, which is harmless. Add a C++ death test that mirrors the Rust one and checks stderr.

<a id="k109"></a>
#### K109. Log lines from two threads can run together

`log_sink_write` writes each log line to stdout as two separate writes, the text and then a newline, and then flushes. Each write takes stdout's lock on its own. If another thread logs between the two writes, its whole line lands after this thread's text and before this thread's newline. The output then shows both messages on one line, followed by an empty line. In Rust, stdout is line-buffered, so the text without a newline waits in the buffer and the other thread's line is appended to it. The generated C++ makes two `std::cout.write` calls through `rusty::io::Stdout`, which has no lock of its own. Several threads log at once in ordinary operation: poll threads, client workers, and the caller of `PollThread::shutdown`. The default level is DEBUG, so these lines are on by default.

- **Impact:** Anyone who reads or parses SRPC's log from a multi-threaded process. A merged line breaks any tool that expects the `<tag> [file:line] <timestamp> | message` shape. RPC behaviour is unaffected.
- **Evidence:** Read from source: `base/logging.rs:73-78` (`log_sink_write`: two `write_all` calls, then `flush`). The generated `srpc.logging.cppm` keeps the two `rusty::io::write_all` calls, and `rusty::io::Stdout::write` issues one `std::cout.write` per call (`third-party/rusty-cpp/include/rusty/io.hpp:628-642`). Concurrent writers include `reactor/reactor.rs:3055-3091` (`PollThread::shutdown`, on the caller's thread) and `reactor/reactor.rs:4509` and `reactor/reactor.rs:4521` (`pollthread_run`, on the poll thread). No test logs from two threads.
- **Suggested change:** Build the line and its trailing newline in one buffer, make a single `write_all`, and then flush. In Rust, a single `write_all` on `Stdout` holds the lock for the whole line. In C++ the line becomes one `std::cout.write` call, which closes the gap between the text and its newline but is not shown to be atomic. The change keeps the contract that `tests/native_policy_test.cc:213-227` pins (the same bytes, one flush per call). It is body-only, with no ABI change. Add a subprocess test in which two threads each log many lines, run it in both lanes, and check that every output line has the expected shape.

#### Smaller items

- <a id="k110"></a> **K110. `Time::sleep` returns early when a signal arrives.** `srpc_sleep_us` calls `nanosleep` once and ignores `EINTR`, so a signal whose handler runs on the sleeping thread cuts the sleep short. The client's reconnect backoff (on its detached reconnect workers, or on the thread that calls `Client::reconnect`) and its request-retry backoff (on a detached worker) use `Time::sleep`, so such a signal shortens the backoff. Loop on `EINTR` with the remaining time, or sleep with `clock_nanosleep(CLOCK_MONOTONIC, TIMER_ABSTIME)` toward an absolute deadline; neither changes the ABI. (`misc/srpc_timing.c:68`, `rpc/client.rs:2166`, `rpc/client.rs:2748`; read from source)
- <a id="k111"></a> **K111. The random-number kernel differs between the lanes, and its seed key's setup ignores errors.** `misc/srpc_rand.c` uses a pthread-key seed when it is built by Clang and a `_Thread_local` seed otherwise; CMake builds it with Clang by default, while `build.rs` uses `$CC` (default `cc`), so on a host where `cc` is GCC the two lanes run different code. In the Clang branch, `srpc_rand_create_key` discards the result of `pthread_key_create`, and `srpc_rand_get_seed` discards that of `pthread_setspecific`. If the key cannot be created, for example because the process has used up its keys, `srpc_rand_seed_key` keeps its zero initializer, pthread key 0, which SRPC never created and which another library can own. Every draw on every thread, including SRPC's own reconnect jitter, retry jitter and client-pool selection, then reads that key with `pthread_getspecific`; where another library owns the key, a draw can write through that library's value as its seed, or store its own newly allocated seed in that library's slot with `pthread_setspecific`. A draw whose `pthread_setspecific` fails uses and leaks the seed it just allocated, and the thread's next draw allocates and seeds another. `RandomGenerator::destroy()` reaches a kernel function that is empty in both branches, so in the Clang branch the key lives for the process and each thread's seed is freed by the key's destructor at thread exit; the comment on `randgen_destroy` that places pthread teardown in the kernel does not match. Use the `_Thread_local` seed under every compiler, which removes the key, its unchecked calls and the lane split, or check the results of `pthread_key_create` and `pthread_setspecific` and abort on failure; either is a native-kernel review edit with no ABI change. (`misc/srpc_rand.c:17`, `misc/srpc_rand.c:23`, `misc/srpc_rand.c:37`, `misc/srpc_rand.c:55`, `misc/rand.rs:136`, `build.rs:19`; read from source)
- <a id="k112"></a> **K112. `find_open_port` returns a port it did not probe.** The scan stores each host-order candidate in `sin_port` without `htons`, so candidate C probes port `bswap16(C)` while the function returns C, and the probe socket is closed before the function returns, so the port is not reserved. The usual answer, 1028 (`0x0404`), reads the same in both byte orders and hides the defect, but when 1028 is busy, or the process may bind low ports, the returned port is one that was never checked. Apply `htons` in `srpc_net_bind_port` and update the three tests that pin the raw form (no ABI change); callers are better served by listening on port 0 and reading `Server::get_bound_port()`. (`rpc/srpc_net.c:21`, `rpc/utils.rs:80`, `rpc/utils.rs:113`; read from source)
- <a id="k113"></a> **K113. A `QuorumEvent` logs a DEBUG line for each vote between quorum and its waiter's wake-up.** `vote_yes` and `vote_no` re-test the event on every vote, and once quorum holds the event stays ready, so each later vote before the owner's drain takes the READY branch of `event_test_impl` and logs "event status ready, triggered?" at DEBUG, the default level. Each such vote costs a string, a timestamp and a flushed stdout write on the voting thread, and library log sites build their message even when its level is filtered out. Remove that message, since a vote on a ready quorum is normal, and guard message construction with `level <= Log::level_now()`; both are body-only edits. (`reactor/reactor.rs:3511`, `reactor/reactor.rs:3242`, `base/logging.rs:56`; read from source)
- <a id="k114"></a> **K114. Log timestamps can step back by about a second.** `log_time_now` takes the calendar fields from one clock read (`time(NULL)` and `localtime_r`) and the milliseconds from a second read (`gettimeofday`). If a second boundary falls between the two reads, the line pairs the old second with the new milliseconds, for example `12:00:00.001` instead of `12:00:01.001`. Read the clock once in the C kernel and derive both parts from that reading; this is a reviewed native-kernel and extern-signature edit that changes no public SRPC symbol, though the `srpc.logging` surface rows in `scripts/check_srpc_crate_mode.py` that pin both clock calls change with it. (`base/logging.rs:148`, `misc/srpc_timing.c:77`; read from source)
- <a id="k115"></a> **K115. Most assertion and log locations are lost.** `reactor_verify` passes its own `file!()` and `line!()` to `verify_at`, so all 50 reactor assertions report line 173 of `reactor/reactor.rs` (which Rust's `file!()` spells as a path ending in `src/../reactor/reactor.rs`; in C++, the generated module's own file and line). `client_verify` reports `rpc/client.rs`, line 0, and all 72 library `log_line` calls pass a null file and line 0, which prints `<unknown>:0`. Give both helpers a `&Location` parameter marked `cpp_default_argument(source_location)`, as `debugging::verify` has (or call `verify` directly), and add a safe logging entry point that takes `file!()` and `line!()`; both helpers are pinned symbols, so this is a C++ ABI change. (`reactor/reactor.rs:172`, `rpc/client.rs:182`, `base/debugging.rs:156`; read from source)
- <a id="k116"></a> **K116. The TCP receive scratch size is written in two places.** The C kernel declares a 64 KiB `_Thread_local` array, and Rust's `kRecvScratchBytes` repeats `64 * 1024` and passes it to `recv`. Nothing checks that the two agree, so raising the Rust constant alone would let `recv` write past the C array, and because the array is static TLS, every thread of a process that links the TCP transport carries it. Have the C side report its size and assert equality on first use, or move the buffer into a lazily allocated Rust `thread_local!`; either is a reviewed native or ABI edit. (`rpc/srpc_connect.c:23`, `rpc/tcp_channel.rs:636`; read from source)
- <a id="k117"></a> **K117. One cycle-counter read is unused, and the other chooses its aarch64 register by compiler.** `srpc_rdtsc_raw` has no caller, and `srpc_rdtsc`, which seeds `RandomGenerator`, uses `__builtin_readcyclecounter` on non-x86 Clang, and the register that builtin reads on aarch64 depends on the Clang release; a release that reads the PMU cycle counter (`PMCCNTR_EL0`) traps at user level under Linux's default settings. It needs an older Clang as the C compiler: CMake picks Clang 22 by default but checks only the C++ compiler's version, and `build.rs` compiles with `$CC` (default `cc`), so an explicit CMake choice or a host whose `cc` is an older Clang hits it. Read `cntvct_el0` explicitly on aarch64, as `srpc_rdtsc_raw` already does, delete `srpc_rdtsc_raw`, and optionally check the C compiler's version in CMake. (`misc/srpc_timing.c:13`, `misc/srpc_timing.c:27`, `build.rs:19`; read from source)
- <a id="k118"></a> **K118. The fiber assembly has no non-executable-stack note, and its headers name retired code.** Neither `fiber_context_x86_64.S` nor `fiber_context_aarch64.S` emits `.note.GNU-stack`, so whether the linked program gets an executable stack depends on the linker and its flags. The file headers still describe a `FiberContext` struct, callers `fiber_task_t::resume()`, `yield_to_caller()` and `entry()` in `reactor.cpp`, and the files `fiber_context_x86_64.cc` and `fiber_impl.h`, none of which exist (a `fiber_task_t` struct survives in `reactor/reactor.rs`, without those methods); the structure is `srpc_fiber_ctx`, and the callers are in `srpc_fiber.c`. Add `.section .note.GNU-stack,"",@progbits` (`%progbits` on aarch64) and refresh both headers; this is a reviewed native-kernel edit that changes no symbol. (`reactor/fiber_context_x86_64.S:1`, `reactor/fiber_context_aarch64.S:1`; read from source)
- <a id="k119"></a> **K119. Rust's `extern "C"` declarations are not checked against the C kernels.** The native binding inventory pins only nine struct layouts, and nothing compares Rust's extern function declarations with the C definitions. `srpc_base.c`, `srpc_io.c` and `srpc_net.c` have no header, `srpc_server.c` does not include its own header, and `srpc.logging` has no preamble row, so signature drift goes unnoticed in the Rust lane for every kernel and in both lanes for these. Hash the extern blocks into a reviewed inventory, or give every kernel a header that its C file includes and its generated module receives through `module-preambles.toml`. (`scripts/native-abi-bindings.json`, `rpc/srpc_server.c:1`, `base/logging.rs:81`; read from source)
- <a id="k120"></a> **K120. Test gaps in base and misc.** The Rust lane never checks `log_line`'s composed output (only the C++ importer does), and neither lane exercises `SpinLock::lock` under contention. In `tests/misc_rust.rs`, the test named for a homogeneous `clamp` checks only `get_ncpu() > 0`; `clamp` cannot in fact be called with a primitive value type such as `i32`, because its `&T: Into<T>` bound needs a `From<&i32> for i32` that std does not provide. Add a Rust subprocess test of the log line's shape and a two-thread `SpinLock` counter test, and rename the misnamed test. (`tests/logging_rust.rs:1`, `tests/threading_rust.rs:5`, `tests/misc_rust.rs:8`, `base/misc.rs:19`; read from source)
- <a id="k121"></a> **K121. Two preamble includes are unused.** `module-preambles.toml` gives `srpc.epoll_wrapper` an include of `rusty/sync/atomic.hpp` although the module uses no atomic, and `srpc.reactor` an include of `<set>` although no generated module uses `std::set`. Remove both rows, drop `srpc.epoll_wrapper` from the crate-mode gate's `atomic_modules` list in the same change, and confirm that only the include lines of the generated modules change. (`module-preambles.toml:72`, `module-preambles.toml:95`, `scripts/check_srpc_crate_mode.py:5327`; read from source)
- <a id="k122"></a> **K122. `cpp-module-index.toml` symbol rows are stale, and a reactor comment credits them wrongly.** The transpiler validates and resolves these rows for `use cpp::` imports, which the canonical sources do not contain, and two rows describe old signatures: `verify` as `void(bool)` (it takes a `source_location`) and `serializable_holder_of` as returning `const Holder<T>*`. The comment above `fiber_create_run_impl` says `srpc.server` reaches it through the index, but `srpc.server` calls `crate::reactor::fiber_create_run_impl` directly. Fix the comment, and before deleting or regenerating the rows, transpile once without them and diff the output. (`cpp-module-index.toml:123`, `cpp-module-index.toml:143`, `reactor/reactor.rs:4033`, `rpc/server.rs:1470`; read from source)
- <a id="k123"></a> **K123. Source comments describe type-map rows that no longer exist.** `rpc/callbacks.rs` credits "the checked type map" with spelling `LegacyRpcError` as `::srpc::RpcError` and says an alias maps to `std::string`; `rpc/channel.rs` carries the same orphaned `std::string` paragraph and a module doc that promises `std::string` addresses; and `rpc/utils.rs` claims a `std::string` type-map row. `rust-type-map.toml` has none of these rows: the alias lowers without one, and the generated modules spell these values `rusty::String` and `std::string_view`, so the fix is comment-only. (`rpc/callbacks.rs:11`, `rpc/channel.rs:3`, `rpc/utils.rs:6`; read from source)
- <a id="k124"></a> **K124. The pilot comments in `base/misc.rs` are out of order and out of date.** The block that explains `async_double` and `async_double_twice` sits above the `thread_local!` pilot, whose own block refers to "the async pair below" and says the reactor's statics still have to migrate off `#[cfg_attr(any(), thread_local)]` plus `static mut`, a migration that is complete. Move the async block next to the async functions and describe the `thread_local!` pilot as a lowering canary; this is comment-only, though a rewording that drops the commented `cfg_attr(any(), thread_local)` spelling also changes a count that CLAUDE.md records. (`base/misc.rs:171`, `reactor/reactor.rs:6`; read from source)

### Generated C++ and code generation

<a id="k125"></a>
#### K125. Generated `async` and `defer` handlers get a reference to a request that dies with the wrapper

For a method marked `async`, the generated `__<m>__wrapper__` decodes the request into a local `__typed_req__` and calls the user's coroutine as `this-><m>(__typed_req__)`, whose parameter is `const Req&`. It then passes the task to `reactor_spawn_stackless_task_with_result` and returns. The coroutine frame stores only the reference, so every read of `req` after the handler's first suspension reaches the wrapper's dead stack frame. The poll thread reuses that slot for the next request, so the handler usually does not crash; it silently reads whatever the slot holds by then, which in the measurement was the next request's value. A `defer` method has the same shape: the handler receives `const Req&` to a wrapper local, and the `DeferredReply` cleanup closure is an empty `[]() {}`. A `defer` handler that keeps the reference and reads it after returning therefore reads freed stack. The `fiber` wrapper does not have this problem, because it moves the decoded request into the fiber's closure.

- **Impact:** C++ services with an `async` handler that reads `req` after a `co_await`, which is the natural way to write one, or with a `defer` handler that keeps `req` for its deferred reply. The handler sees wrong data, possibly a different client's request, and nothing reports an error. Rust services do not use the generator and are not affected.
- **Evidence:** Measured: an `async` handler that reads `req` after its first suspension sees the next request's value (222 instead of 111), ASan reports a `stack-use-after-return` inside the wrapper's `__typed_req__`, and a control that copies the fields before suspending reports no access error. A `defer` handler that keeps the reference reads 31872 instead of 333 after returning; ASan reports the same error there, with its caveat that a custom fiber stack can produce false positives, and the changed value corroborates it. Code: `pylib/simplerpcgen/lang_cpp.py:161-166` (emit_typed_service_signature: the async virtual takes `const Req&`), `pylib/simplerpcgen/lang_cpp.py:432-439` (emit_service_and_proxy: the async wrapper's local request and the call), `pylib/simplerpcgen/lang_cpp.py:372-390` (the defer wrapper's local request and empty cleanup closure). `tests/benchmark_service.h:692-705` shows the emitted shape.
- **Suggested change:** Make something that outlives the handler own the request. For `async`, generate the virtual with the request by value (`Req req`) and pass `std::move(__typed_req__)`, so that the coroutine frame owns it. This changes the signature that users override, but not the srpc ABI. For `defer`, move the request into a `std::shared_ptr`, pass `*holder` to the handler, and capture the holder in the `DeferredReply` cleanup closure, which `DeferredReply` holds until it is dropped (`rpc/server.rs:409-432`, `rpc/server.rs:482-488`). That costs one allocation per request and changes neither the srpc ABI nor the wire format. Update the expected text in `tests/rpcgen_typed_structs_test.py`, and regenerate `tests/benchmark_service.h` over the old header so that its method ids are scraped and kept.
- **See:** chapter 2 of the C++ book.

<a id="k126"></a>

#### K126. An `AnyMessage` name registered from a static initializer is gone when `main` starts

The `AnyMessage` name registry is the Rust item `static REGISTRY: Mutex<Option<RegistryMap>> = Mutex::new(None)`, which Rust initializes at compile time. The generated C++ declares it as a namespace-scope `inline` variable whose initializer calls `rusty::Mutex<...>::new_(...)`, so it is initialized at run time, by its own guarded entry in the object's `.init_array` rather than by the module initializer that an importer runs first. When a program's own objects come before `libsrpc.a` on the link line, the order a program that links the library normally has, the program's static initializers run before that entry. A file-scope `static int r = srpc::reg_any_message_as<T>(name);` then stores the name in the registry's storage before the registry is constructed, the registry's initializer runs afterwards and leaves it empty, and the registration's return value of 0 hides the loss. The name is missing in `main`, and the first `AnyMessage::pack<T>` fails the verification that `T` has a name and throws `rusty::panic::AnyException`. Using the variable before its initializer has run is also undefined behaviour in C++. The numeric `SerializableRegistry` is not affected: its map is a function-local `static` inside `registry<T>()`, which the generated C++ initializes on first use. The Rust lane is not affected either.

- **Impact:** C++ programs that register `AnyMessage` names during static initialization, a common C++ registration idiom that the numeric registry supports. The program builds, registration reports success, and the first `pack` of the type throws; uncaught, it ends the process. Registering in a function at run time avoids it, which is what chapter 9 of the C++ book does.
- **Evidence:** Measured: a program with `static int r = srpc::reg_any_message_as<GraphPayload>("demo.GraphPayload");` at file scope got 0 from the registration; the registered name read back inside that static initializer was 17 bytes long and in `main` was empty. `AnyMessage::pack<GraphPayload>` in `main` threw `rusty::panic::AnyException` with "verify failed at .../srpc.any_message.cppm, line 3237", and the process aborted with status 134. Linked with `srpc.any_message.cppm.o`, extracted from `libsrpc.a`, ahead of the program's object, the same program kept the name (17 bytes in both places) and packed. That object holds a guard variable for `srpc::any_message_registry::REGISTRY` and a COMDAT `.init_array` section. A `SerializableRegistry::reg<GraphPayload>(60)` made from a static initializer survived, and `SerializableRegistry::create(60)` worked in `main`. Code: `misc/any_message.rs:87` (`REGISTRY`), `misc/any_message.rs:89` (`register_type`), `misc/any_message.rs:172` (`reg_any_message_as`), generated `srpc.any_message.cppm:3193` (the `inline` variable and its initializer), `:3237` (the name check in `anymessage_pack`), `misc/serializable.rs:1162` (`registry<T>()` with its function-local `static`), generated `srpc.serializable.cppm:4268` (the same `static` in C++).
- **Suggested change:** In canonical Rust, move the registry into a private function that returns `&'static Mutex<Option<RegistryMap>>` from a function-local `static`, as `registry<T>()` in `misc/serializable.rs` does; every `REGISTRY.lock()` in `any_message_registry` becomes a call to it. Give the function an otherwise unused type parameter, as `registry<T>()` has (`misc/serializable.rs:1158-1162`): it makes the C++ function a template with weak linkage, while a plain function would be a new strong symbol that needs an `ABI_SPECS` row, as `register_type` and the other `any_message_registry` functions have. The generated C++ then initializes the map on first use, whatever the link order. The variable is not an exported symbol and no ABI row names it, but measure the generated module before assuming nothing moves. The general fix belongs in rusty-cpp: lower a `static` whose initializer is a constant expression to `constinit` storage when the C++ constructor allows it, or to a function-local static otherwise. Add a C++ test with a second translation unit, linked ahead of `libsrpc.a`, that registers a name from a static initializer and packs the type in `main`. This is a proposal; it has not been tested.
- **See:** chapter 9 of the C++ book; chapter 10 of this book.

<a id="k127"></a>
#### K127. Generated client proxies ignore reply decode failures

The generated `TypedFuture::resolve()` checks only the RPC error code. It then default-initializes the response struct (`Resp __typed_resp__;`), decodes each output field, and returns `Ok` without checking `__reply_ar__.failed()`. The raw synchronous proxy does the same and returns 0. The generated server wrappers do check `failed()` and answer 22 through `reject_malformed_request`, so requests and replies are treated differently. What a bad reply does depends on the field types. A reply that is too short sends a primitive decoder into `read_or_abort`, which panics, and in C++ `resolve()` throws `rusty::panic::AnyException`. A handler that returns `Err(0)` produces exactly such a reply: code 0 with an empty body. A field that decodes through `rusty::String` and receives invalid UTF-8 instead records `InvalidUtf8`, after which every later field read is a no-op, and `resolve()` returns `Ok` with those fields never written. Separately, an IDL output field of type `rusty::String` does not compile, because `resolve()` passes the move-only response struct to `Ok` as an lvalue.

- **Impact:** C++ clients built from IDL. A buggy or hostile server can make `resolve()` throw, which ends the client if nothing catches it. For a user-defined field type that decodes through `rusty::String`, it can make `resolve()` return `Ok` with indeterminate fields. IDL `string` fields (`std::string`) are not exposed to the silent case, because their decoder does not validate UTF-8 and returns the raw bytes.
- **Evidence:** Measured: the throw on an empty code-0 reply (`AnyException`, "verify failed ... srpc.serializable.cppm") and the `rusty::String` compile failure ("Result::Ok lvalue requires copy-constructible or clone()-able payload") reproduce. The silent `Ok` reproduces only through a user-defined type that decodes through `rusty::String`: `is_ok=1`, and the next `i32` holds garbage (1030773785) instead of the wire value 42; a `std::string` field with invalid UTF-8 decodes byte for byte and the next field reads correctly. Code: `pylib/simplerpcgen/lang_cpp.py:251-262` (emit_typed_proxy_future_wrapper), `pylib/simplerpcgen/lang_cpp.py:563-577` (emit_service_and_proxy, raw synchronous proxy), `pylib/simplerpcgen/lang_cpp.py:95-105` (emit_typed_request_decode, the server-side check), `misc/serializable.rs:732` (read_or_abort), `misc/serializable.rs:863` (the `String` decoder records `InvalidUtf8`).
- **Suggested change:** In the generator, value-initialize the response (`Resp __typed_resp__{};`). After the field reads, check `__reply_ar__.failed()` and return `Err(22)` (and `22` from the raw synchronous form) to match the server side. Return `Ok(std::move(__typed_resp__))`. These are generator-only changes, with no srpc ABI or wire change; add a case for them to `tests/rpcgen_typed_structs_test.py`. Turning the short-reply panic into an error needs decoders that fail softly, which is a separate serialization change ([K21](#k21)).
- **See:** chapters 2 and 3 of the C++ book.

<a id="k128"></a>
#### K128. RPC ids survive regeneration only through a fragile, silent scrape

`simplerpcgen` draws each new method id with `random.randint(0x10000000, 0x70000000)` and keeps existing ids only by reading them back out of the previous `<stem>.h` beside the `.rpc`. The scrape recognizes only the exact emitted shapes: `class <Name>Service {` with the brace on the same line, `enum {` alone on its line, and one `NAME = 0x...,` per line. It skips every other line without a message, and any method it does not recover gets a fresh random id, also without a message. The header is then written with `open(fpath, "w")`, which truncates it before emission starts. An exception, a full disk or Ctrl-C partway through therefore leaves a partial header, and the next run re-randomizes every service that had not been written yet. The same happens after a reformat that moves a class's or an enum's opening brace onto its own line or puts several enumerators on one line, after the header is deleted, and on a Python-only run when no `.h` is present, because the `.py` output is never scraped. The parser can also drop whole services: `rpcgen` splits the IDL only on lines that are exactly `%%`, but its scanner treats any `%%` token as end of input, so a line such as `%% ` (trailing space) or `%% // end of header` is not a separator, and when the text before it parses as IDL, for example a header section that holds only comments, parsing stops there without an error. Everything after that line, services included, is dropped, the header is rewritten without them, and a later run that parses them again draws new ids for them. A changed id breaks wire compatibility with every peer built from the old header.

- **Impact:** Anyone who keeps a deployed service working across regenerations. Nothing fails at generation time. The break shows up only as `SERVER_ERR_NO_ENTRY` replies between old and new binaries.
- **Evidence:** Read from source: `pylib/simplerpcgen/rpcgen.py:291-320` (load_existing_rpc_codes: regex scrape that skips unmatched lines), `pylib/simplerpcgen/rpcgen.py:322-338` (generate_rpc_table: silent random draw), `pylib/simplerpcgen/rpcgen.py:364-375` (rpcgen: reads only `<stem>.h`), `pylib/simplerpcgen/rpcgen.py:72` (the scanner's `EOF` pattern `($|%%)`), `pylib/simplerpcgen/rpcgen.py:341` (rpcgen, which splits only on lines equal to `%%`), `pylib/simplerpcgen/lang_cpp.py:583-584` (emit_rpc_source_cpp opens the target with `"w"`). No test runs the scrape against an existing header: `tests/rpcgen_typed_structs_test.py` generates into an empty temporary directory (`tests/rpcgen_typed_structs_test.py:668-672`).
- **Suggested change:** Write to a temporary file in the same directory and `os.replace()` it into place. Print every newly drawn id. When the target header exists and names the service, fail if a method present in both the IDL and that service is not recovered, unless an explicit `--allow-new-ids` is given. Optionally, derive new ids from a hash of `namespace.Service.method` with collision probing, still preferring scraped ids. Refuse to write the header when the parse finds no services or an id key from the old header would disappear, unless a flag allows it, and reject a line that starts with `%%` but is not exactly `%%`. Add a regeneration drift test. None of this changes an existing id or the wire format.
- **See:** chapter 2 of the C++ book.

<a id="k129"></a>
#### K129. A generated typed future's `resolve()` works only once

The generated typed future's `resolve() const` checks the error code, then decodes the reply through `make_source_proxy_buffer(&__reply_guard__->src)`, which is the future's own reply cursor. `BufferSource::read_bytes` advances that cursor, and nothing rewinds it: `reply_buffer_fill` sets it once when the reply arrives, and `Future::get_reply` only waits and locks. A second `resolve()` after one that returned `Ok`, or a manual decode after one, therefore starts at the end of the payload. Its first read fails `verify_at`, which panics; in C++ it throws `rusty::panic::AnyException`. Methods without output fields decode nothing and are unaffected. The generator's comment next to this code still describes a `Marshal` and a `__reply_src__` that no longer exist.

- **Impact:** This affects C++ clients that call `resolve()` twice on one typed future, for example once to check the result and once to use it, or from two places that share the future. An uncaught throw ends the program. The method is `const`, which suggests that repeating it is safe.
- **Evidence:** Measured: on one typed future, the first `resolve()` returned `Ok` with the expected result. The second threw `rusty::panic::AnyException` with "verify failed at .../srpc.serializable.cppm". Code: `pylib/simplerpcgen/lang_cpp.py:244` (`emit_typed_proxy_future_wrapper`, the `resolve()` body; the cursor is used at `:259`), `tests/benchmark_service.h:824` (generated output), `misc/serializable.rs:119` (`BufferSource::read_bytes` advances `pos_`), `rpc/client.rs:300` (`reply_buffer_fill`), `rpc/client.rs:602` (`Future::get_reply`).
- **Suggested change:** In `lang_cpp.py`, decode from a copy of the cursor: `srpc::BufferSource __reply_src__ = __reply_guard__->src;` and pass `&__reply_src__` to `make_source_proxy_buffer`. In C++, `BufferSource` is a plain aggregate of a pointer and two sizes, and the guard keeps the reply body alive while the copy is read. Fix the stale comment. Regenerate without deleting the existing header, so the method ids stay the same. Only generated headers change; there is no library ABI or wire change. Chapter 2 of the C++ book already documents `resolve()` as single-use; the copy lifts that restriction. This is a proposal.
- **See:** chapter 2 and chapter 7 of the C++ book.

<a id="k130"></a>
#### K130. The C++ form of `SerializableBase` is not sealed, so a forged payload can reach an unchecked cast

In Rust, `SerializableBase` has the private supertrait `sealed::SerializableHolder`, so only `details::SerializableSharedPtrHolder<T>` can implement it, and a `compile_fail` doctest checks this. `serializable_holder_of` depends on the seal: once `payload_type_id()` equals `TypeId::of::<T>()`, it casts the base pointer to that holder. The generated C++ drops the seal. `sealed::SerializableHolder` becomes an unused struct, and `srpc::SerializableBase` becomes an exported abstract class with public pure virtual methods, `payload_type_id()` among them, and a protected default constructor, so any C++ class can derive from it. Take a C++ class that derives `SerializableBase` and reports `typeid(T)`, such as a user's own holder for a payload `T`. It can come back from a factory passed to `any_message_registry::register_type` or `serializable_registry_register_factory`, or be stored in an `AnyMessage`, whose `payload_` field is public. `AnyMessage::unpack<T>`, or the envelope's unpack, then `reinterpret_cast`s that object as `SerializableSharedPtrHolder<T>` and copies whatever bytes sit where the holder keeps its `Arc<T>`. No in-tree C++ code derives `SerializableBase`; chapter 9 of the C++ book tells users not to, but nothing enforces it.

- **Impact:** This affects C++ users who implement `SerializableBase` themselves, which the exported interface allows. The result is silent memory corruption, not an error. Rust code is not affected.
- **Evidence:** Read from source: `misc/serializable.rs:1020` (`SerializableBase` and its sealed supertrait; the doctest is at `:1010`), `misc/serializable.rs:1071` (`serializable_holder_of`, cast at `:1080`), `misc/any_message.rs:27` (`AnyMessage::payload_` is `pub`), `misc/any_message.rs:191` (`anymessage_unpack`), `misc/serializable_envelope.rs:84` (`SerializableEnvelope::unpack`). In the generated `srpc.serializable.cppm`, `sealed::SerializableHolder` is `{ static constexpr bool value = false; }`, `export class SerializableBase` has `protected: SerializableBase() = default;`, and `serializable_holder_of` ends in a `reinterpret_cast`.
- **Suggested change:** Generated C++ must not be patched, so the fix belongs in rusty-cpp. Lower a sealed supertrait to an interface whose constructor only the sealed implementors can reach, for example a private constructor with a passkey or a friend. That must also cover the exported `SerializableBaseAdapter<U>`, `SerializableBaseAdapterRef<U>` and `SerializableBaseAdapterRefMut<U>`, which derive `SerializableBase`, have public constructors and forward `payload_type_id()` to the wrapped `U`, so they admit a forged object without any user class deriving the base. The other option is to recover the holder by checking the object's dynamic type instead of the overridable `payload_type_id()`. One canonical-Rust form of that is a downcast through `Any`, if the emitter lowers it to a `typeid` or `dynamic_cast` check on the object; measure the emitted C++ first. Either change can move `SerializableBase` rows in the ABI table and needs a measured re-pin. Add a C++ negative test: a class that derives `SerializableBase` directly must fail to compile, or `unpack<T>` on it must return none. This is a proposal.
- **See:** chapter 10 of this book; chapter 9 of the C++ book.

<a id="k131"></a>

#### K131. In generated C++, every `Rc` leaks its allocation when the last reference goes away

**Fixed** by `242c964`, which moves the transpiler pin to rusty-cpp `94baa1d9`. From `5924d1d` until that commit, the `Weak` destructor of the transpiler's vendored `rc_port` module did not free the `RcInner` block, so every `rusty::Rc` in the C++ lane leaked one block on its last drop, and the address-sanitizer battery failed 19 of its 35 tests on those reports. At the new pin `~Weak` frees the block; the battery passed 35 of 35, and in ten more runs only [K54](#k54)'s report, a false one that `ad49b7c` has since removed, failed a test (347 of 350 passed). The fix also changed the assignment operators the transpiler generates; [K161](#k161) records what that left undone.

<a id="k132"></a>

#### K132. A type used before its pair is declared cannot be put in a canonical container later in that translation unit

Whether a C++ type is serializable is the generated concept `has_Serialize<T>` (or `has_Deserialize<T>`), which reads the implementor marker `impls_Serialize<T>`. The adapter header specializes that marker for a type whose ADL pair is callable, and like any concept satisfaction the result is fixed by the first evaluation in a translation unit. Every `Serialize_::serialize` or `Deserialize_::deserialize` call evaluates it for its payload type, because overload resolution for the call the generated dispatcher forwards checks the adapter header's deleted lane, which is constrained on `!has_Serialize<T>`. So a type serialized, deserialized or queried before its pair is declared stays a non-implementor for the rest of the translation unit. The call itself still compiles and uses the pair, because the bridge's dependent ADL call finds it, but the canonical container lanes are generated as `requires (has_Serialize<T>)` (and `has_Deserialize<T>`), so a later `rusty::Vec`, `rusty::BTreeSet`, `rusty::BTreeMap` or `std::tuple` of the type does not compile. A program in which the marker differs between two points, for example between two translation units, is ill-formed with no diagnostic required, and one effect is observable: the erased `SerializeAdapter<U>` dereferences a pointer-like `U` only when `U` is not marked, so the same handle type is written by its own pair in one place and as its pointee in another.

- **Impact:** C++ code that declares a `serialize`/`deserialize` pair after the type's first use, for example a pair in a later header, or a non-template function that serializes the type before the pair's header is included. The result is a compile error in a later container or tuple use, except for the adapter case, which silently changes the bytes. Generator output is not affected, because rpcgen emits each struct's pair immediately after the struct, and a later STL container of the type still compiles.
- **Evidence:** Measured: a non-template function that serializes `late::Q` before `Q`'s pair, followed by `rusty::Vec<late::Q>` after it, fails with `no matching function for call to 'serialize'`; the same failure follows an early `std::vector<late::Q>`, an early `static_assert(!srpc::has_Serialize<late::Q>)`, and a later `std::tuple<late::Q, int32_t>`, and the decode mirror fails with `no matching function for call to 'deserialize'`. The early call alone writes `0500` through `Q`'s pair, the early decode alone consumes two bytes, a late-only `rusty::Vec<late::Q>` writes `010500`, and a later `std::vector<late::Q>` compiles and writes `010500`. A pointer-like `late::H` whose pair writes `eeee` is written `eeee` by a direct call made before the pair, but `SerializeAdapter<late::H>` later in the same translation unit writes the pointee's 8 bytes `0100000002000000`. Code: `misc/serializable_adapters.hpp:59-67` (the ordering rule), `misc/serializable_adapters.hpp:131-134` (the marker specializations), `misc/serializable_adapters.hpp:141` and `:149` (the deleted lanes), generated `srpc.serializable.cppm:3381-3383` (`rusty::Vec` lane and marker, `requires (has_Serialize<T>)`), `:3406-3408` (`std::tuple`), `:3464-3466` (`rusty::Vec` decode), `:3715` (`SerializeAdapter::rusty_target`).
- **Suggested change:** The header cannot remove this; the constraint is in the generated code. In rusty-cpp's trait lowering, leave the generic impl lanes for containers unconstrained, or check the generic impl's bound where the impl body uses the element rather than in the lane's `requires` clause. Then add the ordering cases above as compile tests and keep the ordering rule in the header comment and chapter 9 of the C++ book only for the adapter's pointer-like case. This is a proposal; it has not been tested.
- **See:** chapter 9 of the C++ book.

<a id="k133"></a>

#### K133. An explicit template argument converts the payload before an encoding is chosen

The generated dispatcher `Serialize_::serialize(S&& self, R&&... rest)` takes its payload as a forwarding reference. When a caller names the template argument, as in `Serialize_::serialize<uint8_t>(value, archive)`, `S` is that type, the argument is converted to it before the call, and the dispatcher forwards an exact `uint8_t` to the canonical `u8` lane. No lane sees the original type. So `Serialize_::serialize<uint8_t>(int32_t{300}, archive)` truncates silently and writes one byte, `Serialize_::serialize<int32_t>(true, archive)` and `Serialize_::serialize<double>(1.5f, archive)` encode types that have no encoding of their own, and an explicit integer argument on an unscoped enumeration with its own pair writes the converted integer without calling that pair. A scoped enumeration does not convert implicitly, so the same call on one does not compile. The adapter header cannot see the conversion; its lanes take an `int...` pack first only so that the explicit-argument dispatcher does not select them.

- **Impact:** C++ callers that spell a template argument on the dispatchers, for example to choose a wire width. The value is narrowed or reinterpreted without a diagnostic, and a type's own wire format is bypassed, so a peer that decodes the type through its pair misreads the stream. Deduced calls are not affected. SRPC's library and generated code make no explicit-argument call, and the in-tree tests make only exact-type ones.
- **Evidence:** Measured: `serialize<uint8_t>(int32_t{300}, a)` writes 1 byte `2c`; `serialize<int32_t>(true, a)` writes `01000000`; `serialize<int32_t>(3.9, a)` writes `03000000`; `serialize<double>(1.5f, a)` writes 8 bytes `000000000000f83f`; `serialize<uint8_t>(app::UEP8)` on an unscoped enumeration whose pair writes two bytes writes 1 byte `02` with the pair not called, and `serialize<int32_t>` on an lvalue of an unscoped enumeration with its own pair writes 4 bytes with the pair not called, while `serialize<uint8_t>` on a scoped enumeration with its own pair fails with `no matching function for call to 'serialize'`. An explicit argument equal to the payload's type is unaffected: `serialize<int32_t>(int32_t{3}, a)` writes `03000000`, and `serialize<app::Pt>(app::Pt{}, a)` calls `Pt`'s pair and writes `0100000002000000`. Code: generated `srpc.serializable.cppm:3283` (the dispatcher with `S&&`), `:3284` (the explicit-argument overload that forwards `serialize<E0, E...>(impl_::tag{}, ...)`), `misc/serializable_adapters.hpp:69-75` (the limitation and the `int...` lanes), `misc/serializable_adapters.hpp:137` and `:141`.
- **Suggested change:** In rusty-cpp's trait-dispatch emitter, forward an explicit-argument call only when the explicit `S` is the argument's own type, so that a converting explicit call fails to compile as a deduced one does. Add negative compile probes for `serialize<uint8_t>(int32_t{300}, a)` and `serialize<int32_t>(true, a)`. The header cannot make this change, because the conversion happens before any lane is considered.
- **See:** chapter 9 of the C++ book.

<a id="k134"></a>

#### K134. `rusty::HashSet` and `rusty::HashMap` in a C++ consumer are not the types SRPC's impls cover

Canonical Rust implements `Serialize` and `Deserialize` for `HashSet<T>` and `HashMap<K, V>`, and the generated `srpc.serializable` has lanes and implementor markers for `rusty::HashSet<T>` and `rusty::HashMap<K, V>`. Inside the generated modules, `rusty::HashSet` and `rusty::HashMap` are using-declarations of the class templates in `std_port::collections::hash`, whose default hasher parameter is `std_port::hash::compat::DefaultHasher`, so those lanes cover only that hasher. A consumer that writes `rusty::HashSet<T>` gets the alias template that `import rusty;` exports, whose default hasher is `std_port::hash::random::RandomState`: a different type. Unless argument-dependent lookup finds a pair of the consumer's own for it ([K143](#k143)), `has_Serialize` and `has_Deserialize` are false for it, only the adapter header's deleted lane matches, and both `Serialize_::serialize` and `Deserialize_::deserialize` fail to compile. The consumer cannot spell the module's hasher either without `import std_port;`, which `import rusty;` deliberately does not re-export. The same split separates an exported alias such as `srpc::FdSet`, defined in `srpc.reactor` as `rusty::HashSet<int32_t>`, from a consumer's `rusty::HashSet<int32_t>`.

- **Impact:** C++ code that sends or receives a hash set or map through the `rusty::` collections, as a Rust peer would. It gets a compile error, not a wrong encoding, and has to use an ordered `rusty::` collection or an STL container instead, as chapter 9 of the C++ book advises.
- **Evidence:** Measured: in a consumer translation unit, `has_Serialize` and `has_Deserialize` are 0 for `rusty::HashSet<int32_t>`, `rusty::HashSet<std::string>`, `rusty::HashSet<int64_t>`, `rusty::HashMap<int32_t, int32_t>` and `rusty::HashMap<std::string, std::string>`, and calls to either dispatcher fail with `no matching function`. Clang reports the generated `rusty::HashSet<T>` lane as "could not match 'std_port::hash::compat::DefaultHasher' against 'std_port::hash::random::RandomState'". With `import std_port;` and the hasher spelled out, `rusty::HashSet<int32_t, std_port::hash::compat::DefaultHasher>` and the matching `HashMap` have both concepts at 1: a three-element set decodes from 13 bytes, `{5}` encodes as `0105000000`, a `HashSet<std::string>` holding `"xy"` encodes as `01027879`, the bytes `01026162` decode into a one-element `HashSet<std::string>`, and a `HashMap<int32_t, std::string>` holding `1: "ab"` encodes as `0101000000026162`. Those encoders compiled with clang 22.1.8 at `-O0` and at `-O2 -g`, although the comment at `misc/serializable.rs:597-605` expects that compiler to crash on them. `std::is_same_v<srpc::FdSet, rusty::HashSet<int32_t>>` is false. Code: `misc/serializable.rs:606`, `:622`, `:912` and `:946` (the four impls), generated `srpc.serializable.cppm:3123-3124` (the using-declarations), `:3396-3403` and `:3474-3486` (lanes and markers), `third-party/rusty-cpp/transpiled/std_port/std_port.cppm:6885` and `:7674` (the class templates' default hasher), `third-party/rusty-cpp/include/rusty/rusty.cppm:195-201` (the exported aliases with `RandomState`), generated `srpc.reactor.cppm:3256` (`FdSet`). The only C++ test that decodes a `rusty::HashSet`, `tests/rpc_marshal_archive_test.cc:449`, is excluded from the build by `tests/test-inventory.json`.
- **Suggested change:** Make the two spellings name one type, in rusty-cpp: emit the generated modules' `rusty::HashSet`/`rusty::HashMap` names from the same alias template that `import rusty;` exports, or give the class templates the alias's default. Either changes the hasher of SRPC's own hash-container fields, which the std_port comment says was chosen to match SRPC's pinned layouts, so both need a measured ABI and layout re-pin. A narrower change is in canonical Rust: make the four impls generic over the hasher (`impl<T: Serialize, S> Serialize for HashSet<T, S>`, and `S: BuildHasher` on the decoders, which clear and insert into the container they are given), so that the generated lanes accept any hasher; check that rusty-cpp lowers the extra parameter, and add the two-parameter shapes to the header's `canonical_generic` list ([K142](#k142)). Then add a registered C++ test that round-trips `rusty::HashSet<int32_t>` and `rusty::HashMap<int32_t, std::string>` as a consumer spells them. This is a proposal; it has not been tested.
- **See:** chapter 9 of the C++ book; chapter 10 of this book.

#### Smaller items

- <a id="k135"></a> **K135. The generated `fiber` wrapper names `Fiber` unqualified and starts a second fiber, and proxy method names can overload with different meanings.** The `fiber` wrapper calls `Fiber::create_run` unqualified inside the IDL namespace, so the header compiles only with `using namespace srpc;` in scope, and because `fiber` methods are registered with `reg_rpc`, the server has already started a request fiber before the wrapper starts another (a `defer` method likewise runs in a server fiber, although its wrapper only decodes the request, builds the `DeferredReply` and calls the handler). The proxy emits `async_<m>` for every method, so the IDL's `nop` and `async_nop` produce two `BenchmarkProxy::async_nop` overloads, one returning a future and one blocking. Suggested: emit `::srpc::Fiber::create_run`, register `fiber` methods with `reg_fast_rpc` (or make `fiber` an alias of the default mode), and warn on proxy-name collisions or offer an opt-in prefix rather than reject or rename methods, because ids are keyed on method names. Regenerate over the existing header so that the method ids are read back and kept. (`pylib/simplerpcgen/lang_cpp.py:317`, `pylib/simplerpcgen/lang_cpp.py:401`, `tests/benchmark_service.h:1187`, `tests/benchmark_service.h:1238`; read from source)
- <a id="k136"></a> **K136. The generated proxy takes a non-const `srpc::Client*`.** Every method the proxy calls on the client is const and `rusty::Arc<T>::get()` returns `const T*`, so every caller needs a `const_cast` and must keep the `Arc` alive separately. Have the generator emit `const srpc::Client*` for the member and constructor, which existing callers that pass `Client*` still satisfy, and optionally a constructor that holds a `rusty::Arc<srpc::Client>`; regenerate over the existing header so the method ids are kept. (`pylib/simplerpcgen/lang_cpp.py:503`, `tests/benchmark_service.h:772`; read from source)
- <a id="k137"></a> **K137. The umbrella header leaves out modules whose types `Client`'s own methods use.** `srpc.hpp` comments out eight imports as named by nothing outside srpc, yet `set_reconnect_policy`, `set_heartbeat`, `set_circuit_breaker`, `request_with_options` and `metrics()` use types from five of them, and `srpc.client` does not re-export them, so a user who includes only `srpc.hpp` cannot name `ReconnectPolicy` or `ConnectionMetrics`. The trim is a deliberate build-time choice (Mako names none of these types, and its translation units load eight fewer BMIs), and the header's comments are stale, including a pointer to the deleted `base/unittest.hpp`; correct the comments (which changes the header's sha256 in `scripts/native-kernels.json`), and decide with a compile-time measurement whether the configuration modules belong back in the umbrella. (`srpc.hpp:30` (trimmed imports); read from source)
- <a id="k138"></a> **K138. A silent `std::abort()` and vestigial surface remain in `misc/serializable_adapters.hpp`.** `DeserializeAdapterRef`'s bodies call a bare `std::abort()`, while the generated forwarders for the same misuse call `rusty::intrinsics::unreachable_via_const_dyn()`, which throws `std::logic_error` with a message; use that intrinsic instead (a header edit, so its sha256 in `scripts/native-kernels.json` changes). The header also keeps three `srpc::rusty_ext` string wrappers and nine explicit `std::string`/`std::string_view` adapter specializations that duplicate the constrained partials, kept on purpose as pinned ABI rows, and removing them is worth it only if prebuilt consumers no longer need that continuity (an ABI re-pin plus the header hash in `scripts/native-kernels.json`). (`misc/serializable_adapters.hpp:283` and `:408` (`DeserializeAdapterRef::deserialize`), `misc/serializable_adapters.hpp:312` (`rusty_ext`), `misc/serializable_adapters.hpp:324-418` (the nine specializations), generated `srpc.serializable.cppm:3776` (the generic forwarder's `unreachable_via_const_dyn()`); read from source)
- <a id="k139"></a> **K139. The adapter concepts admit classes that nothing serializes, and the STL key check rejects maps that decode.** `serialize_adapter_supported` and `deserialize_adapter_supported` hold for any class derived from `srpc::Serialize` or `srpc::Deserialize` and for STL pairs of such classes, and `serialize_adapter_supported` also for STL maps and sequences of them, but no lane serializes such a class: for a class `D` that derives `srpc::Serialize` and overrides `serialize`, `has_Serialize<D>` is false, `Serialize_::serialize(d, archive)` does not compile, and neither does `SerializeAdapter<std::vector<D>>`, although the concept holds for both. In the other direction, the key check `stl_deserialize_key` requires `std::totally_ordered` keys for an ordered container and a `std::hash` specialization for an unordered one, ignores the container's own comparator and hasher, and feeds both `deserialize_adapter_supported` and `has_Deserialize`. For a `std::map` whose key defines only `operator<`, or a `std::unordered_map` with its own hasher and no `std::hash` specialization, both concepts are therefore false and a `rusty::Vec` of such a map does not compile for decoding, while `Deserialize_::deserialize` and `DeserializeAdapter` decode the map itself, because the STL map decoder needs only `try_emplace`. Every effect is at compile time. Drop the `is_base_of` arm, or give a class derived from the interface a lane that calls its virtual method; make the key check test the container's own policies (`std::strict_weak_order` over `key_compare`; an invocable `hasher` and `std::equivalence_relation` over `key_equal`) and add positive `static_assert`s for both maps; editing the header changes its sha256 in `scripts/native-kernels.json`. (`misc/serializable_adapters.hpp:8-15` (`stl_deserialize_key`), `misc/serializable_adapters.hpp:118-126` (its use in `deserialize_implementor`), `misc/serializable_adapters.hpp:226-233` (`serialize_adapter_element` and the two concepts), `misc/serializable_support.hpp:140-148` (the STL map decoder). Measured: for `D` and for `std::vector<D>`, `has_Serialize` is 0 and `serialize_adapter_supported` is 1, and both the direct call and `SerializeAdapter<std::vector<D>>::serialize` fail with `no matching function for call to 'serialize'`; for a class derived from `srpc::Deserialize`, `deserialize_adapter_supported` is 1 for the class and for a `std::pair` of it and 0 for a `std::vector` or `std::map` of it, because the generated interface's `noexcept(false)` destructor fails `std::default_initializable`; for both maps `has_Deserialize` and `deserialize_adapter_supported` are 0, a direct decode of a one-entry map consumes 9 bytes and keeps the entry, `DeserializeAdapter` of the ordered map consumes the same 9 bytes, and decoding a `rusty::Vec` of the ordered map fails with `no matching function for call to 'deserialize'`.)
- <a id="k140"></a> **K140. Generated C++ repeats a large prelude and adds constructors Rust never had.** 19 of the 37 providers repeat one 3,075-line rusty prelude in their global module fragment (about 59,000 of the 82,935 generated lines), `srpc.load_balancer` emits interface and adapter classes for traits that Rust uses only as bounds, and the four `cpp_no_inherit` sink and source impls carry each body twice. Implementors also get a public `X() = default;`, so `srpc::OneTimeJob j;` leaves `done_` and `ready_` uninitialized. In rusty-cpp, emit the prelude once, emit adapters only for traits used as `dyn`, forward the duplicated member, and emit a default constructor only when Rust has `Default` (some ABI rows would drop). (`base/misc.rs:84` (`OneTimeJob`, no `Default`), generated `srpc.misc.cppm` (`OneTimeJob() = default;`); read from source)
- <a id="k141"></a> **K141. `import srpc;` is not available to C++ consumers.** The transpiler generates a root module `srpc.cppm` that only re-exports all 37 modules, but CMake refuses to build it as a production provider, so consumers depend on the hand-kept import list in `srpc.hpp`, which comments out eight modules ([K137](#k137)) and never names `any_message`, `callback_wrapper`, `inmemory_channel` or `serializable_envelope`. Either ship the root module as an opt-in `import srpc;` (this adds a provider, so the provider inventory and the 37-module checks change, and importers load every BMI the umbrella trims), or add a source-gate check that `srpc.hpp` names or comments out every module in `rust-modules.toml`. (`CMakeLists.txt:551`, `srpc.hpp:27`; read from source)
- <a id="k142"></a> **K142. The adapter header keeps its own hand-written list of the canonical generic impls.** `misc/serializable_adapters.hpp` marks a C++ type as an implementor when argument-dependent lookup finds a pair for it, but skips that lookup for the shapes listed in `adl_impl_::canonical_generic`: `rusty::Vec`, `rusty::BTreeSet`, `rusty::BTreeMap`, `rusty::HashSet`, `rusty::HashMap` and `std::tuple<A, B>`, the six shapes that have generic `Serialize` and `Deserialize` impls in `misc/serializable.rs`. Nothing compares the two. A generic impl added to `misc/serializable.rs` without a matching row is still served by its generated lane, but the header probes it by ADL first, so a consumer namespace with an unconstrained catch-all `serialize` whose return type is deduced is instantiated for the container itself and fails to compile. Add a check, for example in `scripts/check_native_kernels.py` or a C++ `static_assert` per shape, that every generic impl in `misc/serializable.rs` has a row; the list is in a pinned header, so a new row changes its sha256 in `scripts/native-kernels.json`. (`misc/serializable_adapters.hpp:80-90` (`canonical_generic`), `misc/serializable_adapters.hpp:97-128` (`serialize_implementor`, `deserialize_implementor`), `misc/serializable.rs:543-640` and `:878-946` (the generic impls); the list is read from source. Measured for one listed shape: with the row, a `rusty::Vec` of a type in such a catch-all namespace encodes as `010700`. What an unlisted shape does is read from the header comment at `misc/serializable_adapters.hpp:80-83`.)
- <a id="k143"></a> **K143. An unconstrained `serialize` template in an element type's namespace takes over STL containers of that type.** For an STL pair, map or sequence of serializable elements, the adapter header's lane calls `rusty::srpc_adl_serialize` (or `srpc_adl_deserialize`) on the container itself, an unqualified call resolved by argument-dependent lookup, and that lookup also searches the namespaces of the template arguments. A catch-all such as `template<class T> void serialize(const T&, srpc::BinaryWriteArchive&)` in the element's namespace beats SRPC's STL bridge, whose archive parameter is a template, so the catch-all is instantiated for the container and fails to compile; `has_Serialize` and `has_Deserialize` are still true for the container. `rusty::Vec`, `rusty::BTreeSet`, `rusty::BTreeMap` and `std::tuple` are not affected, because the header's `canonical_generic` list sends them to their generated impls without that lookup. A `rusty::HashSet` or `rusty::HashMap` as a consumer spells it is not the listed type ([K134](#k134)), so the catch-all takes it over too. In the lane for STL shapes whose elements are implementors, call SRPC's own bridge by qualified name, as the `std::string` wrappers at `misc/serializable_adapters.hpp:299-310` already do, so that a consumer overload for an STL container is not called, as for the listed collections; the header's sha256 in `scripts/native-kernels.json` changes. Until then, constrain such a template to the types it handles, as chapter 9 of the C++ book says. (`misc/serializable_adapters.hpp:102-107` and `:116-126` (STL shapes in the implementor checks), `misc/serializable_adapters.hpp:137-140` and `:145-148` (the lanes), `misc/serializable_support.hpp:34-55` (the ADL call), `misc/serializable_support.hpp:97-148` (the STL bridges). Measured: with such a template pair in the element's namespace, `std::vector`, `std::map<int32_t, R>` and `std::pair<R, int32_t>` of the element fail with `no member named 'save_to'` in the container type, and decoding the `std::vector` fails with `no member named 'load_from'`, while both concepts are 1 for the `std::vector`; the element alone writes `0700`, a `rusty::Vec` or `rusty::BTreeSet` of it writes `010700`, a `rusty::BTreeMap<int32_t, R>` writes `01010000000700`, and `std::tuple<R, int32_t>` writes `070000000000`. A consumer's `rusty::HashSet<R>`, for which `has_Serialize` is 1, and `rusty::HashMap<int32_t, R>` fail with `no member named 'save_to'` in the set or map type.)
- <a id="k161"></a> **K161. Assignment in the vendored ports, the hand-written runtime types and generated enums still destroys the left side before it reads the right side.** Rust's `*place = value` evaluates the value before it drops what the place held. Before rusty-cpp `94baa1d9`, the assignment operator the transpiler generated for a type with `Drop` ran `this->~T()` and then built `*this` from the right side. That reads freed memory when the right side lives inside what the left side owns, as in `a = std::move(*a->next)` over a chain of nodes. The transpiler at the current pin takes the right side into a temporary first, and neither SRPC's 37 generated modules nor the six Lion modules generated with them have a destroy-first operator left ([K131](#k131)'s fix needed this: once `~Weak` frees the block, the old order is a heap-use-after-free on a chain of `Rc` nodes). The ports the transpiler vendors were generated before that change, and only `rc_port` was regenerated. `vec_port` (14 operators, 12 of them in the modules the build compiles, the copy and move assignment of `Vec` among them), `btree_port` (7, `BTreeMap`'s move assignment among them) and `std_port` (5, all in its `hashbrown` module, among them the copy and move assignment of the `RawTable` through which `HashMap` and `HashSet` assign) keep the old order, and SRPC's generated modules import all three. The runtime's hand-written `rusty::Box`, `rusty::Arc`, `rusty::Option` and `rusty::VecDeque`, which SRPC's generated code also uses, free or destroy the left side first as well; unlike `std::shared_ptr`, `rusty::Arc` fails `a = a->next` when `a` is the last owner. Hand-written C++ that moves one of a `rusty::Vec`'s own elements' vectors into that `Vec` reaches the old order directly, as the same code does with libc++'s `std::vector`. Transpiled Rust reaches it too: the transpiler lowers `for x in v` over a named `Vec` or `HashMap` to a loop over `v` in place (`rusty::for_in`), so `for x in v { v = x.kids; return v.len(); }` destroys the buffer that holds `x` before it reads `x.kids`. A right side moved out of a `Box` that the left side owns, as in `if let Tree::Node(b) = t { t = *b; }`, fails in the generated enum's `std::variant` assignment instead. No such site is known in SRPC: a textual search of its canonical sources and of the generated output at the pin, the Lion modules included, found no assignment whose right side is a place inside the left side and no loop that assigns the container it iterates. Bring the three ports to the take-first order in rusty-cpp, by regeneration where the port's pipeline still reproduces it, or by the proven hand-applied change that `transpiled/std_port/REGENERATE.md` describes (that snapshot cannot be regenerated today, and `vec_port` carries hand-added code its patcher does not yet reproduce). Give the hand-written types the same order, and take the result by a pin bump, with the sanitizer batteries. (Counted at the pin: assignment operators that run `this->~T()` before reading `other`, in `third-party/rusty-cpp/transpiled/{vec_port,btree_port,std_port}`; SRPC's 37 generated modules: 15 such operators at `9fb12c15`, 0 at the pin, and the six Lion modules 6 and 0. Under `third-party/rusty-cpp/include/rusty/`: `box.hpp:352-360`, `arc.hpp:310-331`, `option.hpp:180-219`, `vecdeque.hpp:158-175`, `slice.hpp:2579-2626` (`for_in`). Measured against the address-sanitizer build's modules: heap-use-after-free in `Vec::operator=(Vec&&)` for the hand-written `rusty::Vec` case and for the transpiled `for` loop, in `RawTable`'s copy assignment for the `HashMap` loop, in `std::variant`'s assignment for the `if let`, and in the assignments of `rusty::Box`, `rusty::Arc`, `rusty::Option` and `rusty::VecDeque`; the `Vec`, `Box` and `Arc` cases run clean when the right side is first moved into a temporary.)
- <a id="k162"></a> **K162. In generated C++, a borrow or lock taken in an `if let`, `match` or `while let` head is released before the arm runs.** In Rust 2021 the temporaries of an `if let`, `match` or `while let` scrutinee live until the end of the whole expression, `else` included, and for `while let` until the end of each iteration. So in Lion's `if let Some(f) = r.borrow_mut().get_mut(&resource_id.0) { *f |= READABLE; }` the `RefMut` is held while the arm writes through `f`. The transpiler emits the scrutinee as a statement of its own: `if (auto&& _iflet_scrutinee = r.borrow_mut()->get_mut(&resource_id._0); _iflet_scrutinee.is_some())` for that head, and `auto&& _m = ...;` and `auto&& _whilelet = ...;` for a `match` and a `while let`. C++ destroys that statement's temporaries at its end, so the arm runs through a reference derived from the scrutinee after the borrow has been released. A re-borrow in the arm that panics in Rust succeeds in C++, and any `Drop` temporary in the head is dropped before the arm instead of after it. For a `MutexGuard` from `m.lock().unwrap()`, that would mean the arm touches the protected data unlocked. `for` loops are not affected: the iterator expression stays in the range-for initializer, whose temporaries C++23 keeps alive for the whole loop. `let`-`else` is not affected either, because Rust also drops those temporaries before the `else` block. SRPC's canonical sources have no affected site: their only guard-producing heads are the two `for` loops in `WaitAll` (`reactor/reactor.rs:771`, `:779`). By the same rule, a head that borrows from a temporary that owns its data, as in `if let Some(x) = make().as_ref()`, would leave the arm a dangling reference. SRPC's sources have no such head either: the eight single-line heads that chain calls borrow from a named local or take a value. Lion's heads were not checked for that variant, and it was not measured. Lion at the pinned commit has five, all over thread-local `RefCell`s whose arms neither re-enter the cell nor change its contents: the four setters in `readiness.rs` (`*f |= READABLE` and the like) and `tls::reset_interrupt` (one atomic store). Nothing observable differs today. The risk is the next edit: such a head, written in canonical Rust or arriving with a Lion pin bump, compiles in both lanes, and the Rust tests exercise Rust's scoping, not the generated one. In rusty-cpp, hoist a guard-producing call out of a scrutinee into a named local whose scope is the whole `if`/`else` or `match` (each iteration for `while let`). Until then, keep binding guards to named locals in canonical Rust, consider a source-gate check that rejects `lock()`, `borrow()`, `borrow_mut()`, `read()` and `write()` in `if let`, `while let` and `match` heads under `base/`, `misc/`, `reactor/` and `rpc/`, and repeat the survey on each Lion bump. (Measured with one Rust file built by rustc and by the pinned transpiler with Clang 22.1.8 in C++23 mode: for an `if let`, its `else`, a `match` and a `while let` over a `RefCell` borrow, `try_borrow_mut()` in the arm fails in Rust and succeeds in C++; when the pattern binds the guard itself (`if let Ok(g) = r.try_borrow_mut()`), and in a `for` loop, both languages still hold it; a `Drop` temporary in an `if let` or `match` head is dropped after the arm in Rust and before it in C++. A `Mutex` was not measured. A textual survey of the canonical directories counts 212 `if let`, `match` and `for` heads outside test code, 2 of them with a guard-producing call, both the `for` loops named above. Sites read from source at Lion `d697b77`: `lion-reactor/src/readiness.rs:51`, `:59`, `:79`, `:87` and `lion-executor/src/tls.rs:216`; generated `lion_reactor.cppm:4698`, `:4707`, `:4728`, `:4737` and `lion_executor.cppm:4993`. The generated text of all these heads is the same at `9fb12c15`.)

### Build, gates and tests

<a id="k144"></a>
#### K144. No gate compiles generator output or runs the generator's tests

Nothing in the default build or in `ctest -L srpc` compiles a header that `simplerpcgen` emits, and nothing runs the generator's own tests. The only built consumer of a generated header is `rpcbench`, through `tests/benchmark_service.h`, and `rpcbench` is `EXCLUDE_FROM_ALL` and not registered with ctest. The 14 other test sources that include that header sit in the test inventory's excluded section. `tests/rpcgen_typed_structs_test.py` compares generated text only, and no CMake test or script runs it. `tests/rpcgen_compile_test.py` names Mako inputs (`src/deptran/*.rpc`) that do not exist in this repository. Nothing checks that regenerating `tests/benchmark_service.rpc` reproduces the checked-in header, and no compiled fixture has a `fiber` method (only the text test's inline IDL has one), so that wrapper's output is compiled nowhere. Two things are covered. The default build compiles `srpc.hpp` itself through the battery targets, such as `tests/fiber_test.cc`. The ABI gate pins the server symbols that generated code calls (`reject_malformed_request`, `DeferredReply::new_`). What goes unchecked is the generated header's own text: typed proxies and futures, the `defer`, `async` and `fiber` wrapper bodies, and template or inline use that strong-symbol pins cannot see.

- **Impact:** Maintainers, and through them every C++ application. A change to canonical Rust, the transpiler or the serialization adapters can break generated headers while every gate stays green.
- **Evidence:** Read from source: `CMakeLists.txt:1293-1327` (rpcbench is `EXCLUDE_FROM_ALL`, and the comment says it is deliberately not registered with ctest), `CMakeLists.txt:1493-1496` (the documentation snippet test runs with `--lint-only`), `tests/test-inventory.json` (its `benchmark` and `excluded` sections), `tests/rpcgen_compile_test.py:22-26` (RPC_SOURCES), `tests/rpcgen_typed_structs_test.py:293` (a text expectation for the fiber wrapper), `scripts/check_srpc_crate_mode.py:4103` and `scripts/check_srpc_crate_mode.py:4159` (the two pinned server symbols).
- **Suggested change:** Add a compile-only object target in `ALL` over a generated fixture. The fixture's `.rpc` should cover every attribute (plain, `fast`, `raw`, `defer`, `async`, `fiber`, `abstract`), unnamed arguments, nested containers and a user struct; generate it at build time into the build directory and compile it with the battery module map. Its `fiber` method compiles only after the qualification fix in [K135](#k135), so land that first rather than adding `using namespace srpc;` to the fixture. Register `tests/rpcgen_typed_structs_test.py` with ctest and the source gate. Add a drift test that copies `benchmark_service.rpc` and its header to a temporary directory, regenerates, and byte-compares. Delete or repoint `tests/rpcgen_compile_test.py`. None of this changes the ABI or the wire format.
- **See:** chapters 2 and 3 of the C++ book.

<a id="k145"></a>
#### K145. The contract tests skip silently inside the source gate when the transpiler is built elsewhere

CMake builds the transpiler and the verus-erase helper into a directory that depends on two settings at configure time: `$CARGO_TARGET_DIR` and the `RUSTYCPP_BUILD_TYPE` cache variable (`release` or `debug`). The source gate and the ctest entry `srpc_goal0_contracts` both run `scripts/tests/test_goal0_contracts.py` with no path argument and no environment. Its `GateContractTests.setUpClass` looks only in `third-party/rusty-cpp/target/release/` and raises `unittest.SkipTest` when either binary is missing there, and `unittest` exits 0 on skips. With `CARGO_TARGET_DIR` set, or with a debug transpiler build, the gate therefore passes without running the contract class. If a stale binary from an earlier configuration sits at the default path, the class runs that binary without checking its build-info pin. `check_srpc_crate_mode.py`, by contrast, gets explicit paths from CMake.

- **Impact:** Maintainers who rely on the gate. An ordinary-looking configuration turns off a whole class of contract checks, and the only trace is a skip line in the build log.
- **Evidence:** Read from source: `scripts/tests/test_goal0_contracts.py:379-391` (GateContractTests.setUpClass), `scripts/check_srpc_crate_mode.py:23-25` and `scripts/check_srpc_crate_mode.py:1125-1127` (default `target/release` paths), `third-party/rusty-cpp/cmake/RustyCppTranspiler.cmake:29-40` (the output directory follows `CARGO_TARGET_DIR` and the build type), `CMakeLists.txt:737-739` and `CMakeLists.txt:1416-1419` (the test runs with no path and no environment).
- **Suggested change:** Run the test through `cmake -E env RUSTY_CPP_TRANSPILER=... RUSTY_CPP_VERUS_ERASE=... SRPC_GATE=1`, both in the source gate and in the ctest entry. In `setUpClass`, read those variables, check the binary's build info against the pin, and fail instead of skipping when `SRPC_GATE=1`. This touches only Python and CMake and does not change the ABI.

<a id="k146"></a>
#### K146. Every C++ build reruns the whole Rust suite, including a cold build of its dependencies

`srpc_goal0_source_gate` is a custom target with no outputs, and `srpc` depends on it, so every build that touches `srpc` reruns it, including `--target test_fiber`. The gate runs `cargo test --all-targets` with `-Dwarnings`, then `cargo test --doc` without that flag, then `cargo clippy`. It also runs `check_rust_independence.py`, which copies the crate into a fresh tree and repeats the tests and doctests there with a new temporary `CARGO_TARGET_DIR` and `CARGO_INCREMENTAL=0`, so `vstd`, the Lion crates, the dev-dependencies and `srpc` compile from cold on every build. `GateContractTests` transpiles the whole crate again, and `srpc_goal0_dual_compile`, also in `ALL`, recompiles every provider into a temporary directory. `ctest -L srpc` then runs the Rust suite and the independence check once more (`srpc_goal0_cargo`, `srpc_rust_independence`). Running the gate on every build is a recorded decision. The gate must notice changes made after configuration, including inputs outside the repository that a stamp file cannot track, such as Cargo's Lion checkout under `CARGO_HOME`.

- **Impact:** Maintainers, and anyone who builds SRPC through CMake. Each incremental C++ build adds the full Rust suite and a cold compile of the Rust dependencies. The cost comes from duplicated work, not from the checks themselves.
- **Evidence:** Read from source: `CMakeLists.txt:709-711` (the recorded rationale), `CMakeLists.txt:718-797` (srpc_goal0_source_gate), `CMakeLists.txt:804` (`add_dependencies(srpc srpc_goal0_source_gate)`), `CMakeLists.txt:1009` (srpc_goal0_dual_compile in `ALL`), `scripts/check_rust_independence.py:540-581` (temporary target directory, `CARGO_INCREMENTAL=0`, tests and doctests), `CMakeLists.txt:1408` and `CMakeLists.txt:1474` (the ctest duplicates).
- **Suggested change:** Keep running the gate on every build and remove the duplicated work. Give `check_rust_independence.py` a persistent per-checkout target directory: the check isolates sources, not build artifacts, so warm dependencies do not weaken it. Pass `RUSTFLAGS=-Dwarnings` consistently to the doctest step so that Cargo does not switch fingerprints; whether it rebuilds today has not been measured. Move `srpc_goal0_cargo` and `srpc_rust_independence` to their own ctest label, since `ALL` has already run them. Optionally, add an opt-in, default-off inner-loop option that skips the Rust half; any `Verified:` paragraph must then say when it was used. None of this changes the ABI.
- **See:** chapter 1 of the C++ book.

<a id="k147"></a>
#### K147. Warnings are off for the library and for every target that links it, so G3-class bugs stay invisible

`BENCH_CXXFLAGS` begins with `-w -Wreturn-type`. It is copied to `SRPC_CXXFLAGS` and attached to `srpc` as `PUBLIC`. In Clang, `-w` suppresses every warning whatever follows it, so the `-Wreturn-type` after it does nothing. Every in-tree target that links `srpc` (the C++ tests, `rpcbench`, any CMake consumer of the target) also compiles its own sources with all warnings off. This is how G3 got through: a generated lambda in Lion's `Reactor::enter` returned a dangling reference, Clang's `-Wreturn-stack-address` flagged it, and `-w` hid the warning. The dual-compile gate recompiles the providers directly, without `-w`. Its flags are `-march=native`, `-stdlib=libc++` and `-Wno-deprecated-declarations`, and it promotes no warning to an error, so a repeat of G3 passes every gate. Adding `-Werror=return-stack-address` next to `-w` would not help either, because `-w` wins in either order.

- **Impact:** Maintainers can ship a generated-code bug that Clang already diagnoses; it then fails only at run time, as G3 did when every `AsyncFd` registration failed. Users who link the `srpc` target lose warnings in their own code without opting in.
- **Evidence:** Read from source: `CMakeLists.txt:192` (`set(BENCH_CXXFLAGS -w -Wreturn-type ...)`), `CMakeLists.txt:563` (`set(SRPC_CXXFLAGS ${BENCH_CXXFLAGS})`), `CMakeLists.txt:642` (`target_compile_options(srpc PUBLIC ${SRPC_CXXFLAGS})`), `CMakeLists.txt:966` (`SRPC_GOAL0_DIRECT_TOOLCHAIN_ARGS`, with no `-Werror`), `scripts/check_srpc_crate_mode.py:10077` (the gate's direct precompile command).
- **Suggested change:** Close the G3 gap where it costs least. Add `--cxx-flag=-Werror=return-stack-address` and `--cxx-flag=-Werror=return-type` (optionally `-Werror=dangling`) to `SRPC_GOAL0_DIRECT_TOOLCHAIN_ARGS`. The gate's recompile then fails on these errors for SRPC's and Lion's providers, without touching the library flags. Check first that today's providers compile clean under them. Separately, split `SRPC_CXXFLAGS`: `-march=native` must stay `PUBLIC`, because importers of a BMI must match its target features, while `-w` becomes `PRIVATE`. Alternatively, replace `-w` with `-Wno-everything -Werror=return-stack-address -Werror=return-type`, which stays quiet but still fails on those two. Remove the inert `-Wreturn-type`. Consumers will then see warnings from instantiated generated templates. No ABI or wire change. This is a proposal.
- **See:** chapter 12 of the C++ book.

<a id="k148"></a>
#### K148. Nothing compiles the Rust book's examples

The Rust book presents complete programs, such as the getting-started `src/main.rs`, and many `rust` and `rust,no_run` fences that look like doctests, but no build step compiles them. `src/lib.rs` is a generated module index with no `include_str!` of the book, `cargo test --doc` sees only rustdoc comments inside the crate, and no test or example target copies the programs. The only gate that reads `docs/srpc-book.md` is the C++-lane test `test_rpc_docs_symbols`, which searches for required and forbidden strings. The snippet checker `tests/rpc_docs_snippet_compile_test.py` reads only the C++ book's `cpp` fences, and CMake registers only its `--lint-only` half. An API change that breaks a Rust example therefore passes every gate.

- **Impact:** readers who copy an example get code that may no longer compile or may behave differently, and maintainers get no signal when an API change breaks the book. The risk is highest when the book or the public API is being rewritten.
- **Evidence:** Read from source: `tests/rpc_docs_symbols_test.cc:4` states that "nothing in the build catches it drifting" and that the test only greps; `CMakeLists.txt:1283` passes `SRPC_BOOK_PATH` to `test_rpc_docs_symbols` and to nothing else; `CMakeLists.txt:1492` registers `srpc_docs_snippet_lint` with `--lint-only` and the C++ book only; `src/lib.rs` holds only lint attributes and `#[path]` module declarations.
- **Suggested change:** add a small workspace-excluded crate like `bench/` and `verify/`, for example `docs/book-check/` listed in the root `Cargo.toml`'s `[workspace] exclude`, whose `lib.rs` is `#![doc = include_str!(...)]` of `docs/srpc-book.md` and which depends on `srpc` by path. Run `cargo test --doc --locked --offline` on it from the source gate, or as an optional step if gate time matters. Rustdoc wraps fragments in `fn main`, compiles `no_run` fences without running them, and runs plain `rust` fences. Mark purely illustrative fragments `ignore` or `text`. Keep `src/lib.rs` generated, and keep the strings that `test_rpc_docs_symbols` pins. This touches no C++ ABI and no wire format. This is a proposal; it has not been tested.
- **See:** chapter 1 of this book (the getting-started program) and the examples in chapters 3, 9 and 10.

#### Smaller items

- <a id="k149"></a> **K149. The C kernels' `REUSE_FIBER` define and C flags are set separately per lane, and no gate checks the CMake copy or compares the two.** Fiber recycling in `reactor/reactor.rs` branches on `srpc_reactor_reusing_fiber()`, which returns 1 only when `REUSE_FIBER` (or the legacy `REUSE_CORO`) is defined for `reactor/srpc_fiber.c`; `build.rs` hard-codes the define, and `check_native_kernels.py` hashes all of `build.rs`, while CMake takes it from `BENCH_CXXFLAGS`, which lies outside the CMake block that the same script hashes, so dropping it from CMake would silently change C++ fiber reuse (the lanes also differ in C standard, neither enables `-Wall` for the kernels, and CMake's `-w` silences even the default warnings). Suggested: record native defines and flags once for both lanes to read, for example in `scripts/native-kernel-sources.txt`, limit `-w` to C++, build the kernels with `-Wall -Wextra`, and assert `reusing_fiber()` in a test. (`reactor/srpc_fiber.c:109-118`, `build.rs:38-56`, `CMakeLists.txt:192-203`, `scripts/check_native_kernels.py:48-59`; read from source)
- <a id="k150"></a> **K150. The SRPC Verus lane checks neither its Verus version nor its file list.** `scripts/verify_srpc.sh` runs whichever `cargo-verus` is on `PATH` without comparing the dist's `version.txt` with the `vstd` pin in `verify/Cargo.toml` (a `vstd` newer than the dist panics while compiling), its header still describes `#[cfg(verus_only)]` gating, although the modules gate on `#[cfg(verus)]`, which `verify/.cargo/config.toml` forces because `cargo verus` sets only `verus_only` (a maintainer who trusts the header and renames the gate breaks the whole-crate transpile), and the hand-maintained `#[path]` list in `verify/src/main.rs` would leave a sixth spec-carrying module unverified without any message; `verify_lion.sh` also reuses an extracted Lion tree without re-checking it, although its header says nothing on disk can change what is verified. Suggested: add the version check that `verify_lion.sh` already has, fix the header, gate that the files carrying `cfg(verus)` equal the `#[path]` set, and byte-verify the reused Lion tree or soften that claim. (`scripts/verify_srpc.sh:5-7`, `verify/.cargo/config.toml:3-6`, `misc/stat.rs:10`, `scripts/verify_srpc.sh:26-37`, `verify/src/main.rs:8-26`, `scripts/verify_lion.sh:12-23`, `scripts/verify_lion.sh:118-125`; read from source)
- <a id="k151"></a> **K151. The test inventory accepts an ignored Rust test as replacement coverage.** `check_test_inventory.py` finds a named Rust replacement with a pattern that allows any attributes between `#[test]` and `fn` and never looks at attributes above `#[test]`, so an `#[ignore]` in either place passes and an excluded C++ suite can name a Rust test that never runs; no entry does so today. Suggested: reject `#[ignore` among all of the function's attributes, before and after `#[test]`, and add negative controls for both orders to `scripts/tests/test_test_inventory.py`. (`scripts/check_test_inventory.py:33-40`; read from source)
- <a id="k152"></a> **K152. `rpcbench` ignores two of its flags, shrinks its request window on errors, and shares an unsynchronized stop flag.** `-e` and `-w` are parsed and logged but configure nothing (the server always runs one `Server` on one `PollThread`), yet `run_rpcbench.sh` passes and prints them, and an error reply or failed send returns without re-issuing, so each error permanently shrinks the outstanding window with no error count printed. `should_stop` is a plain `bool`: in the client the stat thread writes it while client and poll threads read it, and in the server a signal handler logs, writes it and locks a mutex, which is not async-signal-safe (a signal delivered to the main thread while it holds `g_stop_mutex` deadlocks the benchmark server, and the C++ threading chapter cites rpcbench while advising against such calls), and per-second rates are summed into an `int`. Suggested: remove `-e`/`-w` or make `-w` start N servers on N poll threads, each on its own port because the listener does not set `SO_REUSEPORT`, so server-side distribution can be measured, count and print errors, use `std::atomic<bool>` set from a `sigwait` thread, or from a minimal handler that wakes the main thread through an async-signal-safe path such as an eventfd write, and sum into `int64_t`. (`tests/rpcbench.cc:89`, `tests/rpcbench.cc:102-108`, `tests/rpcbench.cc:124-125`, `tests/rpcbench.cc:197-202`, `tests/rpcbench.cc:326-341`; read from source)
- <a id="k153"></a> **K153. The transpiler pin and the toolchain checks are duplicated across gate scripts.** `check_srpc_crate_mode.py` imports `extract_srpc_rust` yet keeps its own `REQUIRED_RUSTY_CPP_COMMIT` literal and its own copies of `git_output`, `verify_transpiler_build_info` and `verify_pinned_toolchain`, so a pin bump takes one more edit than it needs and the copies can drift apart. Suggested: import the constant and call `extraction.verify_pinned_toolchain`, translating its exception as the Verus coupling check already does, and keep the independent literal in `test_goal0_standalone.py`, which checks the gitlink. (`scripts/check_srpc_crate_mode.py:27`, `scripts/check_srpc_crate_mode.py:4878-4981`, `scripts/extract_srpc_rust.py:36`; read from source)
- <a id="k154"></a> **K154. The dual-compile gate rescans the production archive with `nm` for every module and compiles providers one at a time.** It runs `nm --defined-only --demangle` over `libsrpc.a` twice for each of the 37 canonical modules and twice for each of the six Lion providers, which makes 86 full scans of an archive tens of megabytes in size, each parsed in Python, and it precompiles and compiles the providers one after another. Suggested: cache the parsed `nm` output per file (keyed by path, size and modification time) and compile by topological level with a bounded worker pool, both Python-only changes with no ABI effect. (`scripts/check_srpc_crate_mode.py:5642`, `scripts/check_srpc_crate_mode.py:5906`, `scripts/check_srpc_crate_mode.py:10545-10597`, `scripts/check_srpc_crate_mode.py:10624-10638`; read from source)
- <a id="k155"></a> **K155. The codec benchmark's stub kernel symbols carry a stale comment.** `bench/src/main.rs` defines `srpc_clock_monotonic_us`, `srpc_clock_realtime_coarse_us`, `srpc_gettimeofday_us` and `srpc_sleep_us` as do-nothing stubs (the three clocks return 0) under a comment saying there is no `build.rs`, but `srpc`'s `build.rs` links the real definitions from `misc/srpc_timing.c`; the stubs still let `run_microbench.sh --compare` build refs that predate `build.rs`, and whether they shadow the real definitions on the current tree has not been measured. Suggested: keep the stubs, correct the comment to say why they exist, and confirm that the current tree links without a duplicate definition. (`bench/src/main.rs:26-50`, `build.rs:38-75`; read from source)
- <a id="k156"></a> **K156. Leftover gate and test code does not match the tree.** `scripts/run_reactor_promotion_battery.sh` reads oracles from machine-local `/var/tmp` paths and runs targets that CMake does not define or names differently (`reactor_stackless_battery_asan`, `fiber_test`); the ignored Rust test `incumbent_concrete_layouts_are_pinned` never runs and pins `PollThread` at 104 bytes where C++ measures 136; `extract_srpc_rust.py` still accepts manifest schema 1, which its docstring keeps for "focused legacy-driver tests", yet no test writes a schema-1 manifest; and CMake keeps an always-empty `SRPC_INLINE_MODULE_SRC` census with its guards, which is also the only file list of the `ENABLE_BORROW_CHECKING` option, so with the option on, its `borrow_check_srpc` target only prints that no SRPC files are configured. Suggested: delete or archive the battery script and the ignored test, and drop the schema-1 path and the empty census, keeping one guard that the module sources equal the 37 generated children. (`scripts/run_reactor_promotion_battery.sh:31-33`, `scripts/run_reactor_promotion_battery.sh:58-67`, `scripts/run_reactor_promotion_battery.sh:186-201`, `tests/reactor_rust.rs:222-260`, `scripts/extract_srpc_rust.py:7-8`, `scripts/extract_srpc_rust.py:359-361`, `CMakeLists.txt:234-285`, `CMakeLists.txt:648-705`; read from source)
- <a id="k157"></a> **K157. The book-snippet checker compiles a padded copy of each snippet, and ctest runs only its lint half.** Every compile profile prepends the rusty headers, the umbrella, six module imports and `using namespace srpc;` and wraps the snippet in harness code, so a snippet that fails as a reader copies it can still pass, and only the lint half is registered with ctest; the harness comment also says six trimmed imports where `srpc.hpp` trims eight. Add a profile that compiles a complete translation unit verbatim with only the battery flags and module map, and register the compile half as a ctest that depends on `srpc_battery_modmap`. It affects how well the book's examples are checked, not how the library behaves. (`tests/rpc_docs_snippet_compile_test.py:61` (`COMMON_SNIPPET_PREAMBLE`), `tests/rpc_docs_snippet_compile_test.py:204` (`TRIMMED_MODULE_IMPORTS`), `CMakeLists.txt:1487`; read from source)
- <a id="k158"></a> **K158. The sanitizer battery still says it suppresses fiber retention.** The comment in `scripts/run_sanitizer_battery.sh` says the run suppresses the reactor's by-design fiber retention, but `scripts/lsan_suppressions.txt` has no entries and records that part of that "retention" was a real leak. The behaviour is already right (any leak fails the run); the comment should say that the suppressions file is empty and that each new entry must name its allocation and reason. (`scripts/run_sanitizer_battery.sh:45`, `scripts/lsan_suppressions.txt:4`; read from source)
- <a id="k159"></a> **K159. The build checks the architecture but not the byte order.** The frame header, raw scalar serialization and the Verus axiom all assume little-endian byte order. `build.rs` and CMake accept only x86_64 and aarch64, which rejects most big-endian targets, but `aarch64_be` reports `target_arch = "aarch64"`, so `build.rs` accepts it and the Rust lane would silently disagree with little-endian peers. Assert `CARGO_CFG_TARGET_ENDIAN == "little"` in `build.rs`, which leaves the generated C++ unchanged, and optionally add a matching `static_assert` on `std::endian::native`. (`build.rs:13`; `rpc/tcp_channel.rs:758`, `tcpconn_send_frame`; read from source)
- <a id="k160"></a> **K160. The C++ generator's header comment describes archive emission as an opt-in flag that does not exist.** The comment at the top of `lang_cpp.py` says that the archive serializers are emitted alongside `Marshal&` overloads, switched on by an `--archive` command-line flag of rpcgen, and off by default so that headers behave as before. None of this holds: `rpcgen()` defaults to `archive=True`, nothing in the generator parses a command line, and no `Marshal&` overload is emitted. Only the emit functions' own parameters still default to `False`, and with `False` an IDL struct gets no `serialize`/`deserialize` pair, so a method that uses one has no codec. A maintainer who trusts the comment could switch `rpcgen`'s default to match it. Rewrite the comment, and make the emit functions default to `True` or drop the parameter; this is a generator-only change with no ABI or wire effect. (`pylib/simplerpcgen/lang_cpp.py:3-15`, `pylib/simplerpcgen/lang_cpp.py:17` (`emit_struct`), `pylib/simplerpcgen/lang_cpp.py:583` (`emit_rpc_source_cpp`), `pylib/simplerpcgen/rpcgen.py:341` (`rpcgen`); read from source)
