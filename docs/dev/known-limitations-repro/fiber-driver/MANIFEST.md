# fiber-driver

Role: reproduces limitations that are still open; some scenarios back no chapter 17 entry.

| Scenarios | Backs |
|---|---|
| `tls_sleep_control`, `disk_sleep_fresh`, `new_sleep_fresh`, `disk_sleep`, `disk_event`, `new_sleep`, `new_event`, `pt_tls_control`, `pt_disk` | [K81](../../../srpc-book.md#k81), fibers on the disk reactor or a `Reactor::new()` never wake |
| `promise_set_control`, `promise_drop`, `stack_finished_control`, `stack_yield`, `stack_sleep`, `stack_event` | [K82](../../../srpc-book.md#k82), a dropped `FiberPromise` strands its waiter; parked stacks stay mapped |
| `runloop_control`, `runloop_nested` | [K85](../../../srpc-book.md#k85), `run_loop(true, …)` returns when a fiber it runs creates a fiber |
| `n_active` | [K93](../../../srpc-book.md#k93), `n_active_fibers_` drifts negative |
| `onetime_resubmit` | [K95](../../../srpc-book.md#k95), a resubmitted `OneTimeJob` never runs and the poll thread wakes about 900 times a second |
| `rpc_sleep`, `rpc_yield` | none: a `reg_rpc` handler that calls `this_fiber::r#yield()` never replies |
| `shutdown_owner_control`, `shutdown_worker` | none: a shutdown begun on the worker is never joined |
| `cancel_cb_*` | none: a cancelled stackless task's completion callback is never called |

Files: `Cargo.toml`, `Cargo.lock`, `src/main.rs` (binary `fiberdriver`, 27 scenarios, each run in a child
process with a 60 s kill deadline), `run.sh`, `current.log`. The C++ half of K95 is in
`../cpp-generated-handlers` (`t_extra job-readd`).

Result on this tree: unchanged from the run against f1d3cae, so a67fc58's bounded driver turn did not
change any of these outcomes. A fiber on the disk reactor or a `Reactor::new()` that sleeps or waits on an
event had not resumed after 2 s (`PAUSED`, event `READY`) until an explicit `continue_fiber`; on a fresh
thread the creation panics (exit 101); inside a PollThread job the disk-reactor fiber timed out. A dropped
promise leaves the waiter parked; 32 parked fibers keep 32,896 KiB mapped after their thread exits.
`run_loop(true, true)` returned at 50 ms instead of 1.5 s when fiber A called `Fiber::create_run`.
`n_active_fibers_` read -107 after 107 `create_run`s. A resubmitted `OneTimeJob` stayed at 1 run while the
poll thread went from 9 to 926 context switches a second (12.5 ms of CPU a second), back to 10 after
`RemoveJob`. The parked-stack scenarios' fiber-stack mapping count is not stable: it reads 31 or 32 from run
to run (32 in all four scenarios in `current.log`; over five later repeats of each, every scenario read 31 at
least once and 32 at least once). The program counts a stack only when its 1 MiB `rw-p` region is a line of
its own in `/proc/self/maps`, right after a 4 KiB guard page, and the kernel can merge that region with an
adjacent anonymous mapping of the same permissions. The VmSize delta is the stable figure: 32,896 KiB (32
stacks of 1,028 KiB) in every run of the three parked scenarios, 0 for the finished control.
