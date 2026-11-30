# aarch64

Role: reproduces limitations that are still open.

Backs: [K79](../../../srpc-book.md#k79) (the aarch64 fiber switch does not preserve d8-d15; FPCR, and MXCSR
and the x87 control word on x86_64, leak between contexts) and [K28](../../../srpc-book.md#k28) (address
parameters are typed `*const i8`, which is not `c_char` on aarch64).

Files:
- `a_run/`: a bare-metal EL1 image for `qemu-system-aarch64 -M virt`: `start.S` (enables FP, sets up TLS,
  exits through semihosting), `rt.c` (stubs mmap, mprotect, munmap, sysconf, abort), `link.ld`, and the
  tests `fiber_fp_test.c` (fibers A and B and the scheduler each hold a double in d8 across
  `srpc_fiber_resume`/`srpc_fiber_yield`), `rust_fp_test.c` with `rust_bodies.rs` (the same with
  Rust-compiled bodies and scheduler) and `fpcr_test.c` (a fiber changes FPCR's rounding mode). The images
  link today's unmodified `reactor/fiber_context_aarch64.S` and `reactor/srpc_fiber.c`.
- `stubinc/`: the few libc declarations `srpc_fiber.c` needs, for the freestanding build.
- `fix/v8-v15-clobber.patch`: the control, applied by `run.sh` to a copy of today's `srpc_fiber.c`; it adds a
  v8-v15 clobber after each `fiber_swap_context`. It is a test control, not a reviewed fix.
- `x86_fpenv/fpenv_test.c`: native x86_64, `fesetround` in a fiber and in the scheduler.
- `b_typecheck/`: `probe.rs` and `probe_cstring.rs` copy SRPC's `start`/`connect` parameter types and call
  them the book's way and the tests' way, uncast and with `.cast()` (`--cfg cast_only`); `cchar.rs` prints
  `core::ffi::c_char`.
- `build_core.sh`: builds `core`, `compiler_builtins` and `alloc` for `aarch64-unknown-linux-gnu` from the
  installed `rust-src` (about 30 s), so a stable x86_64 toolchain can compile the Rust bodies and the probes.
- `run.sh`, `current.log`. `run.sh` also counts the uncast `start`/`connect` call sites in `tests/*_rust.rs`
  and `bench/` with the greps the book's count used.

Needs `clang` and `ld.lld` (LLVM 22 was used; set `CLANG` and `LLD`), `qemu-system-aarch64` (11.0.3 was
used), `rustc` with `rust-src`, and `cc`.

Result on this tree: as in the entries. With the unmodified switch, fiber A read 2222 instead of 1111, B 3333
instead of 2222 and the scheduler 1111 instead of 3333, from C and from Rust code; with the clobber all three
kept their values. The fiber's FPCR (`0xc00000`) leaked into the scheduler; on x86_64 MXCSR and the x87
control word leaked in both directions. On `aarch64-unknown-linux-gnu`, `c_char` is `u8` and the uncast probes
fail with E0308 "expected `*const i8`, found `*const u8`" (3 and 2 errors) while the `.cast()` forms compile.
The test files still have 49 uncast call sites (22 `start`, 27 `connect`, 16 of them `c"..."` literals, in 17
files), and `bench/src/bin/rpc_echo.rs` lines 83 and 86 two more.
