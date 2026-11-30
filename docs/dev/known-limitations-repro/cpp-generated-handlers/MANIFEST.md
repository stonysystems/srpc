# cpp-generated-handlers

Role: reproduces limitations that are still open; some scenarios back no chapter 17 entry.

| Scenario | Backs |
|---|---|
| `async_async`, `async_asan_async`, `async_defer`, `async_asan_defer` (controls: `*-copyonly`, `asanprobe`) | [K125](../../../srpc-book.md#k125), generated `async` and `defer` handlers get a reference to a request that dies with the wrapper |
| `decode_3-errzero`, `rs_compile`, `decode_3-utf8-user`, `decode_pat_3-utf8-user` (control: `decode_3-utf8-std`) | [K127](../../../srpc-book.md#k127), generated client proxies ignore reply decode failures |
| `decode_3-twice` | [K129](../../../srpc-book.md#k129), a typed future's `resolve()` works only once |
| `raw_sync`, `raw_compile`, `typed_compile` | [K71](../../../srpc-book.md#k71), reply decoding hides UTF-8 errors from the client |
| `extra_job-readd` | [K95](../../../srpc-book.md#k95), the C++ half (the Rust half is in `../fiber-driver`) |
| `weak` | [K1](../../../srpc-book.md#k1), its remark that a `WeakServerConnection` to a closed connection still upgrades |
| `decode_1-*` | none: the C++ book's manual reply-decode snippet throws on an error reply or a timed-out future |
| `short_*` | none: the C++ book's `request_with_options` pitfall example kills the server (SIGABRT) |
| `extra_attr-close`, `extra_attr-timeout` | none: a `FutureAttr` callback runs inside `close()` on the closing thread |

Files: the IDL inputs `cdc.rpc`, `cdcrs.rpc`, `rawrs.rpc`, `typedrs.rpc` and the generator's output for each
(`cdc.h`, ...), `common.hpp` (shared scaffolding), the programs `t_decode.cc`, `t_short.cc`, `t_async.cc`,
`t_weak.cc`, `t_extra.cc`, `raw_sync.cc`, `asanprobe.cc` and the compile checks `rs_compile.cc`,
`raw_compile.cc`, `typed_compile.cc`, then `run.sh` and `current.log`. `run.sh` regenerates the four headers
with today's `pylib/simplerpcgen` and reports whether they changed (they did not). `t_decode_pat` is `t_decode.cc`
built with `-ftrivial-auto-var-init=pattern`; `t_async_asan` and `asanprobe` are built with
`-fsanitize=address` against the non-sanitized archive and BMIs, which works here (`asanprobe` is the
positive control that ASan reports a plain stack-use-after-return in this setup). Every scenario runs in its
own process over loopback TCP; a server that may die is forked.

Result on this tree: as in the entries. The `async` handler read 222 instead of 111 after its first suspension
and ASan reported a `stack-use-after-return` in the wrapper; the copy-only control is clean. The `defer` handler
read 30537 instead of 333 (a stale stack value; the book's run read 31872) and ASan reported the same error.
`resolve()` on an empty code-0 reply threw `AnyException` ("verify failed at ... srpc.serializable.cppm, line
4468"); an IDL `rusty::String` output on a non-raw method fails to compile ("Result::Ok lvalue requires
copy-constructible or clone()-able payload"); a user field type that decodes through `rusty::String` gave
`is_ok=1` with the next `i32` holding garbage (220752921 here, 1030773785 in the book's run), while a
`std::string` field with invalid UTF-8 decodes byte for byte. A second `resolve()` threw. The raw method's
synchronous proxy returned 0 with `s` empty and `n` still -777. Re-adding a `OneTimeJob` left it at one run
while the poll thread went from 9 to 964 context switches a second. After `close()` the weak handle still
upgraded and a reply through it returned silently.
