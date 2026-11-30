# connect-wait

Role: part 1 is a fixed-behaviour check for a67fc58; part 2 reproduces a limitation that is still open.

Part 1 documents the fix in a67fc58 (commit e4005e1, "connect: srpc_tcp_wait_writable_once waits with
poll(), not select()"). Before it, a connecting socket numbered 1024 or more made `FD_SET` write past the
stack `fd_set` and `select()` rewrite the caller's stack: callee-saved registers were clobbered, connects
reported the wrong outcome and the process could crash, in both lanes. Chapter 17 no longer carries this
defect. Part 2 backs [K12](../../../srpc-book.md#k12), a signal during the connect wait fails the connect.
The book labels K12 "read from source"; this program measures it.

Files: `Cargo.toml`, `Cargo.lock`, `src/main.rs` (binary `connsel`: modes `factory <fd> <timeout_ms>
<accepting|fullbacklog> <devnull|piperd>`, `client <fd>` and `eintr <signal|nosignal> <timeout_ms>`; the
descriptors below the target are filled with `dup()`s first), `c/harness.c` (calls the C leaf directly; x86_64
only, an assembly shim checks that `rbx` and `rbp` survive), `c/fill_exec.c` (pushes a program's descriptors up
to N, then execs it), `run.sh`, `current.log`. Requires a hard `RLIMIT_NOFILE` above 2100.

Result on this tree: part 1, every case is correct: the C leaf built from today's `rpc/srpc_connect.c` with
build.rs's flags, under AddressSanitizer, and as linked into `libsrpc.a`, from sockets 10 to 2000 (registers
intact, no ASan report, full-backlog connects time out at 1200 ms); `TcpFactory::connect` and
`Client::connect` from sockets up to 2000; `test_native_policy` with its descriptors at 0 to 1370 passes.
Part 2, as in K12: with `SIGUSR1` delivered 200 ms into a 2000 ms wait, the connect fails with
`ChannelError::Internal` at 200 ms; without the signal it times out at 2002 ms.
