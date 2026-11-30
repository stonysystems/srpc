# decode-loop

Role: reproduces limitations that are still open.

| Phase | Backs |
|---|---|
| `run-p1 <exps>` | [K67](../../../srpc-book.md#k67), a set or map of `String` keeps decoding to the advertised count after one invalid element |
| `run-p3 2^30` | [K67](../../../srpc-book.md#k67), the same 7-byte argument stalls a real server's poll thread |
| `run-p2` | [K68](../../../srpc-book.md#k68), a length prefix sizes the allocation before any byte arrives |
| `run-p3vec` | [K68](../../../srpc-book.md#k68), a `Vec<String>` argument of length -1, 2^62 or 2^40 ends the server |

Files: `Cargo.toml`, `Cargo.lock`, `src/main.rs` (binary `decode_loop`; every case runs in a child process with
a deadline, and the parent samples `VmRSS` every 2 ms and kills a child above 768 MiB), `run.sh` (release
build), `current.log`.

Result on this tree: as in the entries. An 11-byte input with count 2^30 and first element `0xFF` kept
`BTreeSet<String>` decoding for 5.4 s and `HashSet<String>` for 32.0 s (the book's run: 5.7 s and 29.7 s),
each ending with one element and `failed()` set; counting `Default` calls gives exactly the count (4,194,304 at
2^22). `Vec<String>` at 2^22 grew to 4,194,304 empty strings (98 MiB). On a real server the 7-byte argument
held the poll thread 5.46 s in fast and 5.47 s in fiber dispatch, and a ping on another connection waited
5.41 s and 5.42 s; the client then got 22. A 2^29-byte `String` claim reached 514 MiB before the truncation
panic, 2^40 and 2^62 aborted on allocation failure, -1 panicked with capacity overflow; as a request argument,
-1 and 2^62 aborted the server through the poll thread's unwind guard (fast) or a non-unwinding panic (fiber).
