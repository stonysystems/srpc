// Empirical reproductions for the fiber / reactor / PollThread audit findings.
// `repro all` re-executes this binary once per scenario in a child process,
// with a deadline, and prints each child's output and exit status.
#![allow(unsafe_code)]
#![allow(non_snake_case)]

use srpc::client::{deserialize_from, Client, FutureAttr};
use srpc::fiber::this_fiber;
use srpc::future::FiberPromise;
use srpc::misc::{Job, OneTimeJob};
use srpc::reactor::{
    create_sp_int_event, reactor_spawn_stackless_task_impl, stackless_cancel_report, Fiber,
    PollCommand, PollThread, Reactor,
};
use srpc::serializable::{BinaryReadArchive, BinaryWriteArchive, Deserialize, Serialize};
use srpc::server::{Request, Server, ServerReplyFn, Service, WeakServerConnection};
use std::cell::Cell;
use std::ffi::CString;
use std::future::Future;
use std::io::Read;
use std::os::unix::process::ExitStatusExt;
use std::pin::Pin;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(10);

// ---------------------------------------------------------------------------
// helpers

fn job<F: FnOnce() + Send + 'static>(f: F) -> Arc<dyn Job> {
    let slot = Mutex::new(Some(f));
    Arc::new(OneTimeJob::new(Box::new(move || {
        let taken = slot.lock().unwrap().take();
        if let Some(f) = taken {
            f();
        }
    })))
}

fn run_on<R: Send + 'static, F: FnOnce() -> R + Send + 'static>(pt: &PollThread, f: F) -> R {
    let (tx, rx) = mpsc::channel();
    pt.add(job(move || {
        tx.send(f()).unwrap();
    }));
    rx.recv_timeout(LIMIT).expect("the job never ran on the poll thread")
}

// (cpu ns, voluntary switches, nonvoluntary switches) of one thread.
fn thread_stats(tid: u64) -> (u64, u64, u64) {
    let schedstat = std::fs::read_to_string(format!("/proc/self/task/{tid}/schedstat")).unwrap();
    let cpu_ns: u64 = schedstat.split_whitespace().next().unwrap().parse().unwrap();
    let status = std::fs::read_to_string(format!("/proc/self/task/{tid}/status")).unwrap();
    let mut vol = 0u64;
    let mut nonvol = 0u64;
    for line in status.lines() {
        if line.starts_with("voluntary_ctxt_switches:") {
            vol = line.split_whitespace().nth(1).unwrap().parse().unwrap();
        }
        if line.starts_with("nonvoluntary_ctxt_switches:") {
            nonvol = line.split_whitespace().nth(1).unwrap().parse().unwrap();
        }
    }
    (cpu_ns, vol, nonvol)
}

fn measure(tid: u64, what: &str, over: Duration) -> (u64, u64) {
    let (c0, v0, n0) = thread_stats(tid);
    std::thread::sleep(over);
    let (c1, v1, n1) = thread_stats(tid);
    let secs = over.as_secs_f64();
    let vol = ((v1 - v0) as f64 / secs) as u64;
    let nonvol = ((n1 - n0) as f64 / secs) as u64;
    let cpu_us = ((c1 - c0) as f64 / 1000.0 / secs) as u64;
    println!(
        "  [{what}] poll thread over {over:?}: voluntary_ctxt_switches/s={vol} nonvoluntary/s={nonvol} cpu_us/s={cpu_us}"
    );
    (vol + nonvol, cpu_us)
}

// Fiber stacks are one mmap of (1 MiB + one page) whose first page is
// PROT_NONE: a 4096-byte ---p region immediately followed by a 1 MiB rw-p one.
fn fiber_stack_mappings() -> usize {
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
    let mut regions: Vec<(u64, u64, String)> = Vec::new();
    for line in maps.lines() {
        let mut it = line.split_whitespace();
        let range = it.next().unwrap();
        let perms = it.next().unwrap().to_string();
        let mut r = range.split('-');
        let a = u64::from_str_radix(r.next().unwrap(), 16).unwrap();
        let b = u64::from_str_radix(r.next().unwrap(), 16).unwrap();
        regions.push((a, b, perms));
    }
    let mut n = 0;
    for i in 0..regions.len().saturating_sub(1) {
        let (a, b, ref p) = regions[i];
        let (c, d, ref q) = regions[i + 1];
        if p == "---p" && b - a == 4096 && c == b && q == "rw-p" && d - c == (1 << 20) {
            n += 1;
        }
    }
    n
}

fn vm_size_kb() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    for line in status.lines() {
        if line.starts_with("VmSize:") {
            return line.split_whitespace().nth(1).unwrap().parse().unwrap();
        }
    }
    0
}

fn pump(reactors: &[Rc<Reactor>], until: &dyn Fn() -> bool, budget: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < budget {
        for r in reactors {
            r.run_loop(false, true);
        }
        if until() {
            return true;
        }
        std::thread::sleep(Duration::from_micros(200));
    }
    until()
}

struct DropFlag(Arc<AtomicBool>);
impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}
struct Forever(#[allow(dead_code)] DropFlag);
impl Future for Forever {
    type Output = ();
    fn poll(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<()> {
        Poll::Pending
    }
}

// ---------------------------------------------------------------------------
// (1) reg_rpc handler: r#yield() vs sleep_us(1)

const RPC: i32 = 0x00E0_0071;

struct HandlerSvc {
    use_yield: bool,
    stages: mpsc::Sender<&'static str>,
}

impl Service for HandlerSvc {
    fn __reg_to__(&mut self, server: &mut Server, index: usize) -> i32 {
        server.reg_rpc(RPC, index)
    }
    fn __dispatch__(&self, _rpc_id: i32, mut request: Box<Request>, connection: WeakServerConnection) {
        let mut value = 0i64;
        let mut archive = BinaryReadArchive::new(unsafe {
            srpc::serializable::make_source_proxy_buffer(&raw mut request.src)
        });
        Deserialize::deserialize(&mut value, &mut archive);
        let _ = self.stages.send(if this_fiber::in_fiber_context() {
            "handler started (in fiber)"
        } else {
            "handler started (NOT in fiber)"
        });
        if self.use_yield {
            this_fiber::r#yield();
            let _ = self.stages.send("handler returned from r#yield()");
        } else {
            this_fiber::sleep_us(1);
            let _ = self.stages.send("handler returned from sleep_us(1)");
        }
        let connection = connection.upgrade().expect("live server connection");
        let writer: ServerReplyFn = Some(Box::new(move |archive: &mut BinaryWriteArchive| {
            Serialize::serialize(&(value + 1), archive);
        }));
        connection.reply(&request, 0, writer);
    }
}

fn scenario_rpc(use_yield: bool) {
    let (stages_tx, stages_rx) = mpsc::channel();
    let server_poll = PollThread::create();
    let client_poll = PollThread::create();
    let mut server = Server::new(Some(server_poll.clone()));
    server.reg_service(Box::new(HandlerSvc { use_yield, stages: stages_tx }));
    assert_eq!(unsafe { server.start(c"127.0.0.1:0".as_ptr()) }, 0);
    let address = CString::new(format!("127.0.0.1:{}", server.get_bound_port())).unwrap();
    let client = Client::create(client_poll.clone());
    assert_eq!(client.connect(address.as_ptr(), true), 0);
    let start = Instant::now();
    let fu = client
        .request(RPC, &FutureAttr::default(), |ar| Serialize::serialize(&40i64, ar))
        .unwrap();
    let budget = Duration::from_secs(3);
    while !fu.ready() && start.elapsed() < budget {
        std::thread::sleep(Duration::from_millis(1));
    }
    let ready = fu.ready();
    let elapsed = start.elapsed();
    let mut stages = Vec::new();
    while let Ok(s) = stages_rx.try_recv() {
        stages.push(s);
    }
    println!(
        "RESULT rpc handler mode={} ready_within_3s={ready} elapsed={elapsed:?} handler_stages={stages:?}",
        if use_yield { "r#yield()" } else { "sleep_us(1)" }
    );
    if ready {
        let ec = fu.get_error_code();
        let mut reply = 0i64;
        deserialize_from(fu.get_reply(), &mut reply);
        println!("RESULT reply error_code={ec} value={reply}");
    }
    // Is the server's handler fiber still registered on the server poll thread?
    let n_fibers = run_on(&server_poll, || Reactor::get_reactor().fibers_.borrow().len());
    println!("RESULT server poll thread: live fibers in TLS reactor registry = {n_fibers}");
    println!("TEARDOWN begin");
    drop(fu);
    drop(client);
    client_poll.shutdown();
    drop(server);
    server_poll.shutdown();
    println!("TEARDOWN done");
}

// ---------------------------------------------------------------------------
// (2) OneTimeJob resubmission

fn scenario_onetime_resubmit() {
    let pt = PollThread::create();
    run_on(&pt, || ());
    let tid = pt.poll_thread_id_bits_.load(Ordering::Acquire);
    let count = Arc::new(AtomicU64::new(0));
    let c = count.clone();
    let the_job: Arc<dyn Job> = Arc::new(OneTimeJob::new(Box::new(move || {
        c.fetch_add(1, Ordering::SeqCst);
    })));
    pt.add(the_job.clone());
    let start = Instant::now();
    while count.load(Ordering::SeqCst) == 0 && start.elapsed() < LIMIT {
        std::thread::sleep(Duration::from_millis(1));
    }
    println!("RESULT first submission: runs={}", count.load(Ordering::SeqCst));
    std::thread::sleep(Duration::from_millis(300));
    let (idle_rate, idle_cpu) = measure(tid, "idle baseline, job ran once", Duration::from_secs(2));

    // Resubmit the same Arc.
    pt.add(the_job.clone());
    std::thread::sleep(Duration::from_millis(200));
    let (resub_rate, resub_cpu) = measure(tid, "after resubmitting the same OneTimeJob", Duration::from_secs(2));
    println!(
        "RESULT after resubmission and 2.2 s: runs={} (claim: stays 1)",
        count.load(Ordering::SeqCst)
    );

    // Remove it with the RemoveJob command (sent on the public sender_).
    let sent = pt.sender_.send(PollCommand::RemoveJob { job: the_job.clone() }).is_ok();
    std::thread::sleep(Duration::from_millis(300));
    let (removed_rate, removed_cpu) = measure(tid, "after RemoveJob", Duration::from_secs(2));
    println!("RESULT RemoveJob sent={sent}; runs={}", count.load(Ordering::SeqCst));
    println!(
        "RESULT wake rate (switches/s): idle={idle_rate} resubmitted={resub_rate} removed={removed_rate}; cpu_us/s: idle={idle_cpu} resubmitted={resub_cpu} removed={removed_cpu}"
    );

    // Control: a NEW OneTimeJob object runs.
    let count2 = Arc::new(AtomicU64::new(0));
    let c2 = count2.clone();
    let fresh: Arc<dyn Job> = Arc::new(OneTimeJob::new(Box::new(move || {
        c2.fetch_add(1, Ordering::SeqCst);
    })));
    pt.add(fresh);
    let start = Instant::now();
    while count2.load(Ordering::SeqCst) == 0 && start.elapsed() < LIMIT {
        std::thread::sleep(Duration::from_millis(1));
    }
    println!("RESULT control: a fresh OneTimeJob ran {} time(s)", count2.load(Ordering::SeqCst));

    // Extra (gap-driver/F2): two submissions of one Arc before its first run.
    let (blocked_tx, blocked_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    pt.add(job(move || {
        blocked_tx.send(()).unwrap();
        let _ = release_rx.recv_timeout(LIMIT);
    }));
    blocked_rx.recv_timeout(LIMIT).unwrap();
    let count3 = Arc::new(AtomicU64::new(0));
    let c3 = count3.clone();
    let twice: Arc<dyn Job> = Arc::new(OneTimeJob::new(Box::new(move || {
        c3.fetch_add(1, Ordering::SeqCst);
    })));
    pt.add(twice.clone());
    pt.add(twice.clone());
    release_tx.send(()).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    println!(
        "RESULT two submissions of one Arc queued before its first run: runs={}",
        count3.load(Ordering::SeqCst)
    );
    // Was the twice-submitted job left queued? (It ran, so the second copy was
    // either deduped or re-queued unready; measure the rate to tell.)
    measure(tid, "after the double submission ran", Duration::from_secs(1));
    let t = Instant::now();
    pt.shutdown();
    println!("RESULT shutdown took {:?}", t.elapsed());
}

// ---------------------------------------------------------------------------
// (3) run_loop(true, true) and a nested Fiber::create_run

fn scenario_runloop(nested: bool) {
    let reactor = Reactor::get_reactor();
    let t0 = Instant::now();
    let a_done: Rc<Cell<Option<Duration>>> = Rc::new(Cell::new(None));
    let b_done: Rc<Cell<Option<Duration>>> = Rc::new(Cell::new(None));
    let a = a_done.clone();
    Fiber::create_run(move || {
        this_fiber::sleep_ms(50);
        if nested {
            Fiber::create_run(|| {});
        }
        a.set(Some(t0.elapsed()));
    });
    let b = b_done.clone();
    Fiber::create_run(move || {
        this_fiber::sleep_ms(1500);
        Reactor::get_reactor().looping_.set(false);
        b.set(Some(t0.elapsed()));
    });
    let entered = t0.elapsed();
    reactor.run_loop(true, true);
    let returned = t0.elapsed();
    println!(
        "RESULT run_loop(true,true) nested_create_run={nested}: entered at {entered:?}, returned at {returned:?}; fiber A (sleep 50ms{}) finished at {:?}; fiber B (sleep 1500ms then looping_=false) finished at {:?}",
        if nested { " then Fiber::create_run" } else { ", no create_run" },
        a_done.get(),
        b_done.get()
    );
}

// ---------------------------------------------------------------------------
// (4) n_active_fibers_ drift

fn counters(tag: &str) {
    let r = Reactor::get_reactor();
    println!(
        "  [{tag}] n_active_fibers_={} n_busy_fibers_={} n_created_fibers_={} n_idle_fibers_={} n_active_fibers_2_={} fibers_.len()={}",
        r.n_active_fibers_.get(),
        r.n_busy_fibers_.get(),
        r.n_created_fibers_.get(),
        r.n_idle_fibers_.get(),
        r.n_active_fibers_2_.get(),
        r.fibers_.borrow().len()
    );
}

fn scenario_n_active() {
    counters("start");
    for _ in 0..5 {
        Fiber::create_run(|| {});
    }
    counters("after 5 create_run fibers that finish immediately");
    let f = Fiber::create_run(|| this_fiber::r#yield());
    counters("after 1 create_run whose fiber yields (still parked)");
    Reactor::get_reactor().continue_fiber(&f);
    counters("after continue_fiber finishes it");
    let done = Rc::new(Cell::new(false));
    let d = done.clone();
    Fiber::create_run(move || {
        this_fiber::sleep_ms(5);
        d.set(true);
    });
    let r = Reactor::get_reactor();
    let d2 = done.clone();
    let ok = pump(&[r.clone()], &move || d2.get(), Duration::from_secs(2));
    counters(&format!("after 1 create_run whose fiber sleeps 5ms and is resumed by run_loop (resumed={ok})"));
    for _ in 0..100 {
        Fiber::create_run(|| {});
    }
    counters("after 100 more immediate create_runs; no fiber is running or parked");
    println!(
        "RESULT n_active_fibers_ with zero live fibers = {} after 107 create_runs",
        r.n_active_fibers_.get()
    );
}

// ---------------------------------------------------------------------------
// (5) fibers on the disk reactor / a Reactor::new()

fn scenario_other_reactor(which: &str, wait_kind: &str, sentinel: bool) {
    let tls = Reactor::get_reactor();
    let _sentinel = if sentinel {
        // Keep one fiber parked in the TLS reactor's registry: fiber_run
        // verifies that the TLS reactor has a live fiber.
        Some(Fiber::create_run(|| this_fiber::r#yield()))
    } else {
        None
    };
    let target: Rc<Reactor> = match which {
        "disk" => Reactor::get_disk_reactor(),
        "new" => Rc::new(Reactor::new()),
        "tls" => tls.clone(),
        _ => unreachable!(),
    };
    let done = Rc::new(Cell::new(false));
    let d = done.clone();
    let event = create_sp_int_event(1);
    let ev2 = event.clone();
    let kind = wait_kind.to_string();
    println!("  creating a fiber on the {which} reactor (wait = {wait_kind}, sentinel = {sentinel})");
    let fiber = target.create_run_fiber(Some(Box::new(move || {
        if kind == "sleep" {
            this_fiber::sleep_ms(10);
        } else {
            ev2.wait();
        }
        d.set(true);
    })));
    println!(
        "  create_run_fiber returned; status={:?}; done={}",
        fiber.status_.get(),
        done.get()
    );
    if wait_kind == "event" {
        event.set(1);
    }
    let d2 = done.clone();
    let ok = pump(&[tls.clone(), target.clone()], &move || d2.get(), Duration::from_secs(2));
    println!(
        "RESULT fiber on {which} reactor waiting on {wait_kind}: resumed_within_2s={ok}, fiber status={:?}, event status={:?}",
        fiber.status_.get(),
        event_status(&event)
    );
    if !ok {
        // It can still be resumed by an explicit continue_fiber on its reactor.
        target.continue_fiber(&fiber);
        println!(
            "RESULT after explicit target.continue_fiber: done={} status={:?}",
            done.get(),
            fiber.status_.get()
        );
    }
}

fn event_status(ev: &Arc<srpc::reactor::IntEvent>) -> String {
    use srpc::reactor::EventPollable;
    format!("{:?}", (**ev).status())
}

fn scenario_disk_on_pollthread(which: &str) {
    let pt = PollThread::create();
    let (tx, rx) = mpsc::channel::<&'static str>();
    let w = which.to_string();
    run_on(&pt, move || {
        let target = if w == "disk" { Reactor::get_disk_reactor() } else { Reactor::get_reactor() };
        target.create_run_fiber(Some(Box::new(move || {
            this_fiber::sleep_ms(10);
            let _ = tx.send("resumed");
        })));
    });
    let got = rx.recv_timeout(Duration::from_secs(2));
    println!(
        "RESULT PollThread job: fiber created on {which} reactor sleeping 10ms -> {:?} within 2 s",
        got
    );
    let t = Instant::now();
    pt.shutdown();
    println!("RESULT shutdown took {:?}", t.elapsed());
}

// ---------------------------------------------------------------------------
// (6) dropped FiberPromise

fn scenario_promise(drop_it: bool) {
    let mut promise = FiberPromise::<i32>::default();
    let mut future = promise.get_future();
    let result: Rc<Cell<Option<i32>>> = Rc::new(Cell::new(None));
    let r = result.clone();
    Fiber::create_run(move || r.set(Some(future.get())));
    println!("  waiter parked: result={:?}", result.get());
    if drop_it {
        drop(promise);
        println!("  promise dropped without set_value");
    } else {
        promise.set_value(&7);
        println!("  promise.set_value(7)");
    }
    let reactor = Reactor::get_reactor();
    let r2 = result.clone();
    let ok = pump(&[reactor.clone()], &move || r2.get().is_some(), Duration::from_secs(2));
    println!(
        "RESULT promise {}: waiter resumed_within_2s={ok} result={:?} live fibers in registry={}",
        if drop_it { "dropped unset" } else { "set (control)" },
        result.get(),
        reactor.fibers_.borrow().len()
    );
}

// ---------------------------------------------------------------------------
// (7) fiber stacks at Reactor teardown

fn scenario_stack_leak(kind: &str) {
    const N: usize = 32;
    // Warm-up: a thread that runs and recycles one fiber, so glibc's thread
    // stack cache and allocator arenas settle before the baseline.
    std::thread::spawn(|| {
        Fiber::create_run(|| {});
    })
    .join()
    .unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let m0 = fiber_stack_mappings();
    let v0 = vm_size_kb();
    let cancelled0 = stackless_cancel_report::<()>().teardown_tasks;
    let reactor_dropped = Arc::new(AtomicBool::new(false));
    let flag = reactor_dropped.clone();
    let k = kind.to_string();
    let peak = std::thread::spawn(move || {
        // A never-completing stackless task: dropped (flag set) only if the
        // thread's Reactor is actually dropped at thread exit.
        reactor_spawn_stackless_task_impl(&Reactor::get_reactor(), Box::pin(Forever(DropFlag(flag))));
        let mut handles = Vec::new();
        for _ in 0..N {
            let h = match k.as_str() {
                "finished" | "yield" => Fiber::create_run(|| this_fiber::r#yield()),
                "sleep" => Fiber::create_run(|| this_fiber::sleep_s(3600)),
                "event" => {
                    let ev = create_sp_int_event(1);
                    Fiber::create_run(move || ev.wait())
                }
                _ => unreachable!(),
            };
            handles.push(h);
        }
        let peak = fiber_stack_mappings();
        if k == "finished" {
            let r = Reactor::get_reactor();
            for h in handles.iter() {
                r.continue_fiber(h);
            }
        }
        let r = Reactor::get_reactor();
        println!(
            "  in thread before exit: live fibers={} idle(pool)={} fiber-stack mappings={}",
            r.fibers_.borrow().len(),
            r.n_idle_fibers_.get(),
            fiber_stack_mappings()
        );
        drop(handles);
        peak
    })
    .join()
    .unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let m1 = fiber_stack_mappings();
    let v1 = vm_size_kb();
    let cancelled1 = stackless_cancel_report::<()>().teardown_tasks;
    println!(
        "RESULT kind={kind} N={N}: fiber-stack mappings baseline={m0} peak-in-thread={peak} after-join={m1} (delta {}); VmSize delta after join = {} KiB; Reactor dropped at thread exit (Forever task dropped)={}; teardown_tasks delta={}",
        m1 as i64 - m0 as i64,
        v1 as i64 - v0 as i64,
        reactor_dropped.load(Ordering::Acquire),
        cancelled1 - cancelled0
    );
}

// ---------------------------------------------------------------------------
// (8) worker-initiated shutdown

fn tid_alive(tid: u64) -> bool {
    std::path::Path::new(&format!("/proc/self/task/{tid}")).exists()
}

fn scenario_shutdown(from_worker: bool) {
    let pt = PollThread::create();
    run_on(&pt, || ());
    let tid = pt.poll_thread_id_bits_.load(Ordering::Acquire);
    let (tx, rx) = mpsc::channel::<()>();
    let pt2 = pt.clone();
    pt.add(job(move || {
        if from_worker {
            pt2.shutdown();
        }
        drop(pt2);
        tx.send(()).unwrap();
        // Keep the worker busy so it is still running when the owner acts.
        std::thread::sleep(Duration::from_millis(1000));
    }));
    rx.recv_timeout(LIMIT).unwrap();
    let t = Instant::now();
    pt.shutdown();
    let took = t.elapsed();
    let handle_present = pt.join_handle_.lock().unwrap().is_some();
    let alive_after_shutdown = tid_alive(tid);
    println!(
        "RESULT first shutdown {}; owner's pt.shutdown() returned after {took:?}; join_handle_ still Some={handle_present}; worker tid {tid} alive after it returned={alive_after_shutdown}",
        if from_worker { "made ON THE WORKER (from a job)" } else { "made by the owner (control)" }
    );
    let t = Instant::now();
    drop(pt);
    let drop_took = t.elapsed();
    let alive_after_drop = tid_alive(tid);
    println!(
        "RESULT drop(last Arc<PollThread>) returned after {drop_took:?}; worker alive after drop={alive_after_drop}"
    );
    std::thread::sleep(Duration::from_millis(1500));
    println!("RESULT worker alive 1.5 s later={}", tid_alive(tid));
}

// ---------------------------------------------------------------------------
// (extra, gap-driver/F4) a cancelled stackless task's completion callback

struct Pending;
impl Future for Pending {
    type Output = u32;
    fn poll(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<u32> {
        Poll::Pending
    }
}
struct ReadyAfterFirstPoll(bool);
impl Future for ReadyAfterFirstPoll {
    type Output = u32;
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<u32> {
        if self.0 {
            return Poll::Ready(5);
        }
        self.0 = true;
        cx.waker().wake_by_ref();
        Poll::Pending
    }
}

fn spawn_watched(complete: bool, called: Arc<AtomicBool>, dropped: Arc<AtomicBool>) {
    let capture = DropFlag(dropped);
    let fut: Pin<Box<dyn Future<Output = u32>>> =
        if complete { Box::pin(ReadyAfterFirstPoll(false)) } else { Box::pin(Pending) };
    srpc::reactor::reactor_spawn_stackless_task_with_result(&Reactor::get_reactor(), fut, move |_v: u32| {
        let _keep = &capture;
        called.store(true, Ordering::Release);
    });
}

fn scenario_cancel_callback(on_pollthread: bool, complete: bool) {
    let called = Arc::new(AtomicBool::new(false));
    let dropped = Arc::new(AtomicBool::new(false));
    let c0 = stackless_cancel_report::<()>().teardown_tasks;
    let (c, d) = (called.clone(), dropped.clone());
    if on_pollthread {
        let pt = PollThread::create();
        run_on(&pt, move || spawn_watched(complete, c, d));
        std::thread::sleep(Duration::from_millis(100));
        pt.shutdown();
    } else {
        std::thread::spawn(move || {
            spawn_watched(complete, c, d);
            let r = Reactor::get_reactor();
            for _ in 0..10 {
                r.run_loop(false, true);
            }
        })
        .join()
        .unwrap();
    }
    println!(
        "RESULT stackless task ({}, {}): callback called={} capture dropped={} teardown_tasks delta={}",
        if on_pollthread { "PollThread, then shutdown" } else { "plain thread, then thread exit" },
        if complete { "future completes (control)" } else { "future never completes" },
        called.load(Ordering::Acquire),
        dropped.load(Ordering::Acquire),
        stackless_cancel_report::<()>().teardown_tasks - c0
    );
}

// ---------------------------------------------------------------------------
// driver

const SCENARIOS: &[&str] = &[
    "rpc_sleep",
    "rpc_yield",
    "onetime_resubmit",
    "runloop_control",
    "runloop_nested",
    "n_active",
    "tls_sleep_control",
    "disk_sleep_fresh",
    "new_sleep_fresh",
    "disk_sleep",
    "disk_event",
    "new_sleep",
    "new_event",
    "pt_tls_control",
    "pt_disk",
    "promise_set_control",
    "promise_drop",
    "stack_finished_control",
    "stack_yield",
    "stack_sleep",
    "stack_event",
    "shutdown_owner_control",
    "shutdown_worker",
    "cancel_cb_thread_control",
    "cancel_cb_thread",
    "cancel_cb_pt_control",
    "cancel_cb_pt",
];

fn run_one(name: &str) {
    match name {
        "rpc_sleep" => scenario_rpc(false),
        "rpc_yield" => scenario_rpc(true),
        "onetime_resubmit" => scenario_onetime_resubmit(),
        "runloop_control" => scenario_runloop(false),
        "runloop_nested" => scenario_runloop(true),
        "n_active" => scenario_n_active(),
        "tls_sleep_control" => scenario_other_reactor("tls", "sleep", true),
        "disk_sleep_fresh" => scenario_other_reactor("disk", "sleep", false),
        "new_sleep_fresh" => scenario_other_reactor("new", "sleep", false),
        "disk_sleep" => scenario_other_reactor("disk", "sleep", true),
        "disk_event" => scenario_other_reactor("disk", "event", true),
        "new_sleep" => scenario_other_reactor("new", "sleep", true),
        "new_event" => scenario_other_reactor("new", "event", true),
        "pt_tls_control" => scenario_disk_on_pollthread("tls"),
        "pt_disk" => scenario_disk_on_pollthread("disk"),
        "promise_set_control" => scenario_promise(false),
        "promise_drop" => scenario_promise(true),
        "stack_finished_control" => scenario_stack_leak("finished"),
        "stack_yield" => scenario_stack_leak("yield"),
        "stack_sleep" => scenario_stack_leak("sleep"),
        "stack_event" => scenario_stack_leak("event"),
        "shutdown_owner_control" => scenario_shutdown(false),
        "shutdown_worker" => scenario_shutdown(true),
        "cancel_cb_thread_control" => scenario_cancel_callback(false, true),
        "cancel_cb_thread" => scenario_cancel_callback(false, false),
        "cancel_cb_pt_control" => scenario_cancel_callback(true, true),
        "cancel_cb_pt" => scenario_cancel_callback(true, false),
        other => panic!("unknown scenario {other}"),
    }
}

fn run_child(exe: &std::path::Path, name: &str, timeout: Duration) {
    println!("=== {name} ===");
    let mut child = Command::new(exe)
        .arg(name)
        .env("REPRO_CHILD", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break Some(s);
        }
        if start.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut out = String::new();
    let mut err = String::new();
    child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    child.stderr.take().unwrap().read_to_string(&mut err).unwrap();
    print!("{out}");
    let err_lines: Vec<&str> = err.lines().collect();
    if !err_lines.is_empty() {
        println!("  stderr ({} lines, last 12):", err_lines.len());
        for l in err_lines.iter().rev().take(12).rev() {
            println!("    {l}");
        }
    }
    match status {
        None => println!("EXIT {name}: KILLED after timeout {timeout:?} (hung)"),
        Some(s) => println!(
            "EXIT {name}: code={:?} signal={:?} after {:?}",
            s.code(),
            s.signal(),
            start.elapsed()
        ),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let exe = std::env::current_exe().unwrap();
    match args.get(1).map(String::as_str) {
        None | Some("all") => {
            for s in SCENARIOS {
                run_child(&exe, s, Duration::from_secs(60));
            }
        }
        Some("list") => {
            for s in SCENARIOS {
                println!("{s}");
            }
        }
        Some(name) if std::env::var("REPRO_CHILD").is_ok() => run_one(name),
        Some(name) => run_child(&exe, name, Duration::from_secs(60)),
    }
}
