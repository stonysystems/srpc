# retry

Role: reproduces limitations that are still open.

| Scenario | Backs |
|---|---|
| `s1` | [K40](../../../srpc-book.md#k40), `request_with_options` retries only attempts that time out |
| `s2server`, `s2local` | [K56](../../../srpc-book.md#k56), timed-out requests in the offline queue are sent after reconnect, one copy per retry |
| `s3` | [K42](../../../srpc-book.md#k42) and [K47](../../../srpc-book.md#k47), a late reply rewrites a timed-out future; an unanswered one stays pending |
| `s4` | [K46](../../../srpc-book.md#k46), `RequestOptions::no_timeout()` still times out after one second |
| `s5` | [K44](../../../srpc-book.md#k44), the retry coordinator miscounts in-flight requests and timeouts |
| `s6race`, `s6wrap` | [K61](../../../srpc-book.md#k61), concurrent submitters while disconnected expire fresh requests |

Files: `Cargo.toml`, `Cargo.lock`, `src/main.rs` (binary `retryrepro`; each scenario starts a real TCP Server
and Client on loopback), `run.sh` (every scenario twice), `current.log`.

Result on this tree: as in the entries, in both runs. Replies with error 42, 104 or 110 ran the handler once
under `with_retry(3, 300)`; a black hole ran four times and ended with 110. After an outage, three requests
that had returned 110 executed five times (3 + 1 + 1). A late reply turned 110 into 0 with the reply filled
while `ready` stayed false; with no reply, `pending_future_count` and `in_flight` stayed 1 two seconds later.
`no_timeout()` ended at 1000 ms with 110 / `RESPONSE_TIMEOUT`; the 5000 ms control succeeded at 2501 ms.
`in_flight` went 3, 2, 1, 0 with three requests still pending, and a circuit-open rejection took it from 1 to 0.
With eight submitting threads, 85 and then 24 of 4000 fresh futures were ready with 110 at once (the book's
run: 27 and 30; the count is a race and varies), and none with one thread; `expire_stale_at(timestamp - 1)`
expired a request stamped `timestamp`.
