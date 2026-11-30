# circuit-breaker

Role: reproduces a limitation that is still open.

Backs: [K55](../../../srpc-book.md#k55), a half-open circuit breaker locks up when its probe ends without a
success or a transport error.

Files: `Cargo.toml`, `Cargo.lock`, `src/lib.rs` (empty), `tests/breaker_direct.rs` (drives `CircuitBreaker`
with injected timestamps, up to ten years past the probe), `tests/client_breaker.rs` (a real `Client` and
`Server` over the in-memory channel and loopback TCP, breaker threshold 1 or 2, `timeout_ms` 50), `run.sh`,
`current.log`. Each test asserts the behaviour it prints, so a failing test means the behaviour changed.

Result on this tree: 4 of 4 direct tests and 15 of 15 client tests pass. A probe answered with 2, 22, 5, 16,
12, 1 or 9999, a probe with no reply, a probe torn down by a server drop (also after a reconnect), a queued
probe whose TTL expired, and a `request_with_options` chain whose first attempt became the probe all leave
the breaker `HALF_OPEN`, rejecting with 16 for the whole window (30 open intervals at client level) with no
transition counted. Replies 0, 110, 104, 107 and 111 recover. Only `set_circuit_breaker` or a fresh
`Client::connect` clears a stuck probe.
