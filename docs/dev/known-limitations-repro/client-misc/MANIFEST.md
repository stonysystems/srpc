# client-misc

Role: reproduces limitations that are still open; three scenarios back no chapter 17 entry.

| Scenario | Backs | What it does |
|---|---|---|
| `c1` | [K41](../../../srpc-book.md#k41) | an outstanding `request_async` (xid 0) takes the reply to future xid 16384 |
| `c2a` | [K48](../../../srpc-book.md#k48) | a second `Client::connect` leaves the first socket open until the PollThread shuts down |
| `c2b` | [K48](../../../srpc-book.md#k48) | the replaced connection's reconnect loop keeps firing the Client's callbacks |
| `c3` | [K45](../../../srpc-book.md#k45) | inside `on_connected` the connection is not yet published; `set_buffering_config` there is lost |
| `c7` | [K69](../../../srpc-book.md#k69) | `FdSink::write_bytes` aborts on `EPIPE` and `EAGAIN` inside `catch_unwind` |
| `c4`, `c4-cpp` | none | `Client::close()` runs pending callbacks with 107 on the closing thread (Rust and C++) |
| `c5` | none | a refused TCP connect writes no ERROR log line |
| `c6` | none | a zero-capacity offline queue with `DROP_OLDEST` admits one request |

Files: `Cargo.toml`, `Cargo.lock`, `src/main.rs` (binary `repro`, one subcommand per scenario; most use a raw
`std::net::TcpListener` as the server, which reads xids with srpc's archives and writes hand-built replies),
`cpp/close_callbacks.cc` (the C++ half of `c4`, built against the CMake build), `run.sh`, `current.log`.

Result on this tree: every scenario shows what its entry says, and each control behaves differently (a
non-colliding future gets its own reply, `close()` closes the current socket, configuring after `connect`
takes effect, a blocking pipe and an `FdSource` end-of-file panic do not abort).
