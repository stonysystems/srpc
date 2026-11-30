# accept-emfile

Role: reproduces a limitation that is still open.

Backs: [K2](../../../srpc-book.md#k2), one hard accept error stops a TCP server from ever accepting again.

Files: `Cargo.toml`, `Cargo.lock`, `src/main.rs` (one binary that re-executes itself: the child runs a
`Server` on `127.0.0.1:0` and follows commands on stdin, the parent connects), `run.sh`, `current.log`.

Modes: `control` (no limit change), `dip-no-connect` (soft `RLIMIT_NOFILE` lowered to 0 and restored with no
connect in between) and `emfile` (a connect arrives while the limit is 0). After the limit is restored, each
mode makes three raw connects and three fresh `Client::connect` + RPC attempts, one second apart, and checks
`ss` for the listening socket. Requires `ss` (iproute2).

Result on this tree (`current.log`): as in K2. In `emfile` the server logs
`srpc::Server: channel listener error Internal: socket accept failed`, the connection waiting in the
backlog is reset (`ECONNRESET`), `ss` shows no listener, every later connect is refused (`111`), the existing
client still gets replies and the phase stays `RUNNING`. Both controls serve every attempt.
