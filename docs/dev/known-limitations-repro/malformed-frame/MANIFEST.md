# malformed-frame

Role: reproduces a limitation that is still open.

Backs: [K21](../../../srpc-book.md#k21), a truncated request or reply aborts the whole process.

Files: `Cargo.toml`, `Cargo.lock`, `src/main.rs` (binary `malformed`; `drive [1-5]` runs every case in a child
process with a bounded wait), `run.sh`, `current.log`. Claims: (1) request header truncation over TCP, (2)
truncated `i64` arguments to a `reg_fast_rpc` and a `reg_rpc` handler, (3) the book's `failed()` guard, also
in isolation, (4) short reply bodies to a real `Client`, (5) the same requests over the in-memory channel.

Result on this tree: as in K21. Over TCP, a body of `0x80` or `fe 00 00` and an `i64` argument cut to 0 or 3
bytes kill the server with SIGABRT on both the fast and the fiber path, and the `failed()` guard never runs for
a truncated `i64` (it does fire for invalid UTF-8, returning 22). A real `Client` given an empty, one-byte or
xid-only reply aborts. Over the in-memory channel the header and fast-path panics unwind into the sender and
are caught; only the `reg_rpc` case aborts. Every control (well-formed request, empty body, xid without a full
`rpc_id`) behaves as the book describes.
