# client-pool

Role: reproduces limitations that are still open.

| Scenario | Backs |
|---|---|
| `s1 <fast> <held> <released> [pipelined]`, `s2 <err\|ok> <n>` | [K37](../../../srpc-book.md#k37), in-flight requests and application errors count as pool failures |
| `s3 <closed\|failed\|control>` | [K38](../../../srpc-book.md#k38), `get_client` holds the pool lock while it reconnects and dials |
| `s4`, `s4b` | [K57](../../../srpc-book.md#k57), `LEAST_LATENCY` and `record_request_completed_with_latency` |
| `s5a`, `s5b`, `s5c` | [K43](../../../srpc-book.md#k43), `is_idle` with an epoch timestamp, and with an older one (dev and release) |

Files: `Cargo.toml`, `Cargo.lock`, `src/main.rs` (binary `poolrepro`: real TCP Servers on loopback, a `FAST`
handler that replies at once and a `HOLD` handler that replies only when released), `run.sh` (the 20-run
matrix), `current.log`.

Result on this tree: as in the entries. With 10 of 26 answered (38%) the next `get_client` replaces the
client and the 16 held futures end with 107; 26 replies carrying error 2 replace it too, and the replacement
again; 52% and above keep the client. `get_client(B)` for a healthy address waited 34.4 s behind
`get_client(A)` with a user-closed client for a down A, and 30.3 s with A in `FAILED` (1.3 to 4.4 µs alone).
LEAST_LATENCY gave all 30 picks to one client in every step; sampled replies gave `completed=20` for 10 sent
and `success_rate_percent=200`. Epoch milliseconds made busy clients idle and closed two; an older timestamp
panicked in the dev profile and poisoned the pool lock, and in release closed two active clients.
