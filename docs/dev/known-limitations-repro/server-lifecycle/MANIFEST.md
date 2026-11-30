# server-lifecycle

Role: reproduces limitations that are still open.

| Mode | Backs |
|---|---|
| `churn <empty\|partial\|complete> <N> [frame] [sent]` | [K1](../../../srpc-book.md#k1), a server keeps every closed connection and its buffers |
| `drain-dispatch` | [K22](../../../srpc-book.md#k22), shutdown never stops dispatch on accepted connections |
| `second-drain`, `drain-before-stop`, `double-graceful` | [K26](../../../srpc-book.md#k26), repeated or out-of-order lifecycle calls |
| `second-start-ephemeral`, `second-start-same-addr` | [K27](../../../srpc-book.md#k27), a second `Server::start`; also K2's remark that `start()` again is no remedy |

Files: `Cargo.toml`, `Cargo.lock`, `src/main.rs` (binary `srvlife`, with a byte-counting global allocator for
the live heap; raw `TcpStream` peers drive the churn runs), `run.sh` (release build; the largest runs hold
about 0.5 GiB), `current.log`.

Result on this tree: as in the entries. 2,000 connections that each sent 120 KiB of a 128 KiB frame raised the
live heap by 250.9 MiB (131,545 B per connection) and it stayed after 3 s idle; 1 MiB frames pinned 1,049,065 B
each; complete 120 KiB frames 133,993 B; empty connections 473 B; the descriptor count returned to baseline
and dropping the Server alone freed the memory. During `graceful_shutdown(300)` requests on the open
connection were answered, the drain timed out and both hooks ran with the slow handler in flight; after it
returned, the same connection still got fiber and fast answers while new connections were refused. A second
`drain` returned in 0.0 ms, `graceful_shutdown(0)` three times ran each hook three times, and after
`drain(0)` from `RUNNING` new clients still connected and got answers after `stop_accepting()` and after
`graceful_shutdown()`. A second
`start(":0")` left the first port serving the first context until `PollThread::shutdown`; a second `start` on
the same address returned -1, and `addr()` and `for_each_service()` then panicked.
