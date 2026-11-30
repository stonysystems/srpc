//! Reproductions for the server-lifecycle audit findings.
//! Each mode is run as its own child process (see run.sh) under `timeout`.
#![allow(unsafe_code)]

use srpc::client::{deserialize_from, Client, Future, FutureAttr};
use srpc::logging::Log;
use srpc::reactor::PollThread;
use srpc::serializable::{BinaryReadArchive, BinaryWriteArchive, Deserialize, Serialize};
use srpc::server::{
    shutdown_phase_to_string, Request, Server, ServerReplyFn, Service, WeakServerConnection,
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::ffi::CString;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// Live-heap counter: every Rust allocation in the process (srpc, Lion, std).
struct Counting;
static LIVE: AtomicIsize = AtomicIsize::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            LIVE.fetch_add(l.size() as isize, Ordering::Relaxed);
        }
        p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(l) };
        if !p.is_null() {
            LIVE.fetch_add(l.size() as isize, Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unsafe { System.dealloc(p, l) };
        LIVE.fetch_sub(l.size() as isize, Ordering::Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new_size: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, l, new_size) };
        if !q.is_null() {
            LIVE.fetch_add(new_size as isize - l.size() as isize, Ordering::Relaxed);
        }
        q
    }
}
#[global_allocator]
static GA: Counting = Counting;

unsafe extern "C" {
    fn malloc_trim(pad: usize) -> i32;
}

fn rss_bytes() -> u64 {
    let s = std::fs::read_to_string("/proc/self/statm").unwrap();
    let pages: u64 = s.split_whitespace().nth(1).unwrap().parse().unwrap();
    pages * 4096
}
fn fd_count() -> usize {
    std::fs::read_dir("/proc/self/fd").unwrap().count()
}
fn mib(x: f64) -> f64 {
    x / (1024.0 * 1024.0)
}

// ---------------------------------------------------------------------------
// Timeline
static T0: OnceLock<Instant> = OnceLock::new();
fn now_ms() -> f64 {
    T0.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
}
fn ev(s: impl AsRef<str>) {
    println!("[t={:9.1} ms] {}", now_ms(), s.as_ref());
}

// ---------------------------------------------------------------------------
// A service with configurable RPCs.
const SLOW: i32 = 0x00E1_0001;
const ECHO: i32 = 0x00E1_0002;
const FAST_ECHO: i32 = 0x00E1_0003;
const ECHO_A: i32 = 0x00E1_00A0;
const ECHO_B: i32 = 0x00E1_00B0;

fn rpc_name(id: i32) -> &'static str {
    match id {
        SLOW => "SLOW",
        ECHO => "ECHO",
        FAST_ECHO => "FAST_ECHO",
        ECHO_A => "ECHO_A",
        ECHO_B => "ECHO_B",
        _ => "?",
    }
}

struct Svc {
    tag: i64,
    slow_ms: u64,
    in_flight: Arc<AtomicBool>,
    rpcs: Vec<i32>,
}

impl Svc {
    fn boxed(tag: i64, slow_ms: u64, in_flight: Arc<AtomicBool>, rpcs: Vec<i32>) -> Box<Svc> {
        Box::new(Svc { tag, slow_ms, in_flight, rpcs })
    }
}

impl Service for Svc {
    fn __reg_to__(&mut self, server: &mut Server, index: usize) -> i32 {
        for &rpc in &self.rpcs {
            let r = if rpc == FAST_ECHO {
                server.reg_fast_rpc(rpc, index)
            } else {
                server.reg_rpc(rpc, index)
            };
            if r != 0 {
                return r;
            }
        }
        0
    }

    fn __dispatch__(&self, rpc_id: i32, mut request: Box<Request>, connection: WeakServerConnection) {
        let mut arg = 0i64;
        // SAFETY: the request owns its input buffer for this dispatch.
        let mut archive = BinaryReadArchive::new(unsafe {
            srpc::serializable::make_source_proxy_buffer(&raw mut request.src)
        });
        Deserialize::deserialize(&mut arg, &mut archive);
        if rpc_id == SLOW {
            ev(format!("  server: SLOW handler ENTER (svc tag {}), will sleep {} ms", self.tag, self.slow_ms));
            self.in_flight.store(true, Ordering::SeqCst);
            srpc::fiber::this_fiber::sleep_ms(self.slow_ms);
            self.in_flight.store(false, Ordering::SeqCst);
            ev(format!("  server: SLOW handler EXIT (svc tag {})", self.tag));
        } else {
            ev(format!(
                "  server: {} handler dispatched arg={} (svc tag {})",
                rpc_name(rpc_id),
                arg,
                self.tag
            ));
        }
        let value = arg * 1000 + self.tag;
        match connection.upgrade() {
            None => ev("  server: connection gone, no reply"),
            Some(conn) => {
                let writer: ServerReplyFn = Some(Box::new(move |ar: &mut BinaryWriteArchive| {
                    Serialize::serialize(&value, ar);
                }));
                conn.reply(&request, 0, writer);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers
fn start(server: &mut Server, addr: &str) -> i32 {
    let c = CString::new(addr).unwrap();
    // SAFETY: NUL-terminated, lives through the call.
    unsafe { server.start(c.as_ptr()) }
}

fn connect(port: i32, poll: &Arc<PollThread>) -> (Arc<Client>, i32) {
    let c = Client::create(poll.clone());
    let addr = CString::new(format!("127.0.0.1:{}", port)).unwrap();
    let r = c.connect(addr.as_ptr(), true);
    (c, r)
}

fn wait_fut(fu: &Arc<Future>, deadline: Duration) -> String {
    let end = Instant::now() + deadline;
    while !fu.ready() {
        if Instant::now() >= end {
            return format!("NO REPLY within {:?}", deadline);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let err = fu.get_error_code();
    if err == 0 {
        let mut v = 0i64;
        deserialize_from(fu.get_reply(), &mut v);
        format!("reply err=0 value={}", v)
    } else {
        format!("reply err={}", err)
    }
}

fn call(client: &Client, rpc: i32, arg: i64, deadline: Duration) -> String {
    match client.request(rpc, &FutureAttr::default(), |ar| Serialize::serialize(&arg, ar)) {
        Err(e) => format!("request() refused locally err={}", e),
        Ok(fu) => wait_fut(&fu, deadline),
    }
}

fn raw_probe(port: i32) -> String {
    let addr: SocketAddr = format!("127.0.0.1:{}", port).parse().unwrap();
    match TcpStream::connect_timeout(&addr, Duration::from_millis(1000)) {
        Ok(_) => "raw TCP connect OK (something is listening)".to_string(),
        Err(e) => format!("raw TCP connect FAILED: {:?} ({})", e.kind(), e),
    }
}

fn bind_probe(port: i32) -> String {
    match std::net::TcpListener::bind(("127.0.0.1", port as u16)) {
        Ok(_) => "test bind() of that port SUCCEEDS (no listener holds it)".to_string(),
        Err(e) => format!("test bind() of that port FAILS: {:?}", e.kind()),
    }
}

fn phase(server: &Server) -> &'static str {
    shutdown_phase_to_string(server.phase())
}

fn wait_flag(flag: &AtomicBool, want: bool, deadline: Duration) -> bool {
    let end = Instant::now() + deadline;
    while flag.load(Ordering::SeqCst) != want {
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    true
}

// ---------------------------------------------------------------------------
// (1) Churn
struct Snap {
    live: isize,
    rss: u64,
    fds: usize,
}
fn snap() -> Snap {
    unsafe { malloc_trim(0) };
    Snap { live: LIVE.load(Ordering::SeqCst), rss: rss_bytes(), fds: fd_count() }
}
fn report(label: &str, s: &Snap, base: &Snap, n_done: usize) {
    let dl = (s.live - base.live) as f64;
    let dr = s.rss as f64 - base.rss as f64;
    let per_live = if n_done > 0 { dl / n_done as f64 } else { 0.0 };
    let per_rss = if n_done > 0 { dr / n_done as f64 } else { 0.0 };
    println!(
        "CHURN {:<44} live_heap={:9.1} MiB (+{:8.1} MiB, {:9.0} B/conn)  rss={:8.1} MiB (+{:8.1} MiB, {:9.0} B/conn)  fds={}",
        label,
        mib(s.live as f64),
        mib(dl),
        per_live,
        mib(s.rss as f64),
        mib(dr),
        per_rss,
        s.fds
    );
}

// Wait until the process fd count returns to `fds_target` (server-side fds of
// closed connections are released) and the live-heap counter is stable.
fn settle(fds_target: usize, max: Duration) -> bool {
    let end = Instant::now() + max;
    let mut last = LIVE.load(Ordering::SeqCst);
    let mut stable = 0;
    loop {
        std::thread::sleep(Duration::from_millis(50));
        let cur = LIVE.load(Ordering::SeqCst);
        if fd_count() <= fds_target && cur == last {
            stable += 1;
            if stable >= 4 {
                return true;
            }
        } else {
            stable = 0;
        }
        last = cur;
        if Instant::now() >= end {
            return false;
        }
    }
}

fn churn(mode: &str, n: usize, announce: u32, send: usize) {
    Log::set_level(1);
    println!(
        "CHURN mode={} N={} announced_payload={} B sent_payload={} B (frame header 4 B, native endian)",
        mode, n, announce, send
    );
    let pt = PollThread::create();
    let mut server = Server::new(Some(pt.clone()));
    server.reg_service(Svc::boxed(1, 0, Arc::new(AtomicBool::new(false)), vec![ECHO]));
    assert_eq!(start(&mut server, "127.0.0.1:0"), 0);
    let port = server.get_bound_port();
    let payload = vec![0u8; send];
    let header: [u8; 4] = announce.to_ne_bytes();
    std::thread::sleep(Duration::from_millis(300));
    let base = snap();
    report("baseline (server started, 0 conns)", &base, &base, 0);
    let fds_target = base.fds + 1;
    let started = Instant::now();
    let mut replies_seen = 0usize;
    let mut settle_fail = 0usize;
    for i in 0..n {
        let mut s = TcpStream::connect(("127.0.0.1", port as u16)).expect("connect");
        match mode {
            "empty" => {}
            "partial" | "complete" => {
                s.write_all(&header).unwrap();
                s.write_all(&payload).unwrap();
            }
            _ => panic!("mode"),
        }
        if mode == "complete" {
            // Wait for the server's reply so the frame was decoded and consumed.
            s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut b = [0u8; 64];
            if let Ok(k) = s.read(&mut b) {
                if k > 0 {
                    replies_seen += 1;
                }
            }
        }
        drop(s);
        if (i + 1) % 50 == 0 && !settle(fds_target, Duration::from_secs(10)) {
            settle_fail += 1;
        }
        if (i + 1) % (n / 4) == 0 {
            settle(fds_target, Duration::from_secs(10));
            let sn = snap();
            report(&format!("after {} connections opened+closed", i + 1), &sn, &base, i + 1);
        }
    }
    let ok = settle(fds_target, Duration::from_secs(15));
    println!(
        "CHURN client loop took {:.1} s; final settle ok={} settle_failures={} replies_seen={}",
        started.elapsed().as_secs_f64(),
        ok,
        settle_fail,
        replies_seen
    );
    let after = snap();
    report(&format!("all {} closed, settled", n), &after, &base, n);
    std::thread::sleep(Duration::from_secs(3));
    let later = snap();
    report("3 s later (server idle, still alive)", &later, &base, n);
    println!("CHURN server phase={} pending={}", phase(&server), server.pending_request_count());
    drop(server);
    std::thread::sleep(Duration::from_millis(300));
    let dropped = snap();
    report("after drop(Server), PollThread still running", &dropped, &base, n);
    pt.shutdown();
    drop(pt);
    std::thread::sleep(Duration::from_millis(300));
    let gone = snap();
    report("after PollThread::shutdown too", &gone, &base, n);
}

// ---------------------------------------------------------------------------
// (2) Dispatch during and after graceful_shutdown; hooks vs a pending handler.
fn drain_dispatch() {
    let spt = PollThread::create();
    let cpt = PollThread::create();
    let in_flight = Arc::new(AtomicBool::new(false));
    let mut server = Server::new(Some(spt.clone()));
    server.reg_service(Svc::boxed(1, 1500, in_flight.clone(), vec![SLOW, ECHO, FAST_ECHO]));
    assert_eq!(start(&mut server, "127.0.0.1:0"), 0);
    let port = server.get_bound_port();
    for h in 0..2 {
        let inf = in_flight.clone();
        server.add_shutdown_hook(Box::new(move || {
            ev(format!(
                "HOOK {} runs; SLOW handler still in flight = {}",
                h,
                inf.load(Ordering::SeqCst)
            ))
        }));
    }
    let (client, r) = connect(port, &cpt);
    assert_eq!(r, 0);
    ev(format!("client A connected to port {}", port));
    let slow = client
        .request(SLOW, &FutureAttr::default(), |ar| Serialize::serialize(&7i64, ar))
        .unwrap();
    ev("client A: SLOW request sent");
    assert!(wait_flag(&in_flight, true, Duration::from_secs(2)));
    let stop = Arc::new(AtomicBool::new(false));
    let c2 = client.clone();
    let stop2 = stop.clone();
    let th = std::thread::spawn(move || {
        let end = Instant::now() + Duration::from_secs(4);
        let mut k = 0i64;
        while !stop2.load(Ordering::SeqCst) && Instant::now() < end {
            k += 1;
            ev(format!("client A: ECHO #{} sent", k));
            let res = call(&c2, ECHO, k, Duration::from_secs(2));
            ev(format!("client A: ECHO #{} -> {}", k, res));
            std::thread::sleep(Duration::from_millis(80));
        }
    });
    std::thread::sleep(Duration::from_millis(100));
    ev(format!(
        "main: graceful_shutdown(300) BEGIN  phase={} pending={}",
        phase(&server),
        server.pending_request_count()
    ));
    server.graceful_shutdown(300);
    ev(format!(
        "main: graceful_shutdown(300) RETURNED phase={} pending={} slow_in_flight={}",
        phase(&server),
        server.pending_request_count(),
        in_flight.load(Ordering::SeqCst)
    ));
    let r1 = call(&client, ECHO, 1000, Duration::from_secs(2));
    ev(format!("main: after graceful_shutdown, client A ECHO 1000 -> {}", r1));
    let r2 = call(&client, FAST_ECHO, 1001, Duration::from_secs(2));
    ev(format!("main: after graceful_shutdown, client A FAST_ECHO 1001 -> {}", r2));
    ev(format!("main: control, new connection after graceful_shutdown: {}", raw_probe(port)));
    let (cb, rb) = connect(port, &cpt);
    ev(format!("main: control, new srpc Client B connect() -> {}", rb));
    drop(cb);
    let sr = wait_fut(&slow, Duration::from_secs(3));
    ev(format!("main: SLOW future -> {}", sr));
    stop.store(true, Ordering::SeqCst);
    th.join().unwrap();
    ev(format!(
        "main: phase={} pending={} drain(0)={}",
        phase(&server),
        server.pending_request_count(),
        server.drain(0)
    ));
    drop(client);
    cpt.shutdown();
    drop(server);
    spt.shutdown();
    ev("done");
}

// ---------------------------------------------------------------------------
// (3a) drain() before stop_accepting() leaves the listener open.
fn new_client_round(label: &str, port: i32, cpt: &Arc<PollThread>, arg: i64) {
    let (c, r) = connect(port, cpt);
    if r != 0 {
        ev(format!("{}: new srpc Client connect() -> {} (refused)", label, r));
        return;
    }
    let res = call(&c, ECHO, arg, Duration::from_secs(2));
    ev(format!("{}: new srpc Client connect() -> 0, ECHO {} -> {}", label, arg, res));
    drop(c);
}

fn drain_before_stop() {
    let spt = PollThread::create();
    let cpt = PollThread::create();
    let mut server = Server::new(Some(spt.clone()));
    server.reg_service(Svc::boxed(1, 0, Arc::new(AtomicBool::new(false)), vec![ECHO]));
    assert_eq!(start(&mut server, "127.0.0.1:0"), 0);
    let port = server.get_bound_port();
    ev(format!("server started on port {}, phase={}", port, phase(&server)));
    let d = server.drain(0);
    ev(format!("drain(0) -> {}  phase={}", d, phase(&server)));
    ev(format!("after drain: {}", raw_probe(port)));
    new_client_round("after drain()", port, &cpt, 1);
    server.stop_accepting();
    ev(format!("stop_accepting() called; phase={}", phase(&server)));
    ev(format!("after stop_accepting: {}", raw_probe(port)));
    new_client_round("after stop_accepting()", port, &cpt, 2);
    server.graceful_shutdown(0);
    ev(format!("graceful_shutdown(0) returned; phase={}", phase(&server)));
    ev(format!("after graceful_shutdown: {}", raw_probe(port)));
    new_client_round("after graceful_shutdown()", port, &cpt, 3);

    // Control: the documented order closes the listener.
    let mut s2 = Server::new(Some(spt.clone()));
    s2.reg_service(Svc::boxed(2, 0, Arc::new(AtomicBool::new(false)), vec![ECHO]));
    assert_eq!(start(&mut s2, "127.0.0.1:0"), 0);
    let p2 = s2.get_bound_port();
    ev(format!("CONTROL server2 on port {}", p2));
    new_client_round("CONTROL before stop_accepting()", p2, &cpt, 4);
    s2.stop_accepting();
    ev(format!("CONTROL stop_accepting() first; phase={}", phase(&s2)));
    std::thread::sleep(Duration::from_millis(50));
    ev(format!("CONTROL after stop_accepting: {}", raw_probe(p2)));
    new_client_round("CONTROL after stop_accepting()", p2, &cpt, 5);
    drop(s2);
    drop(server);
    cpt.shutdown();
    spt.shutdown();
    ev("done");
}

// ---------------------------------------------------------------------------
// (3b) A second drain returns at once.
fn second_drain() {
    let spt = PollThread::create();
    let cpt = PollThread::create();
    let in_flight = Arc::new(AtomicBool::new(false));
    let mut server = Server::new(Some(spt.clone()));
    server.reg_service(Svc::boxed(1, 800, in_flight.clone(), vec![SLOW]));
    assert_eq!(start(&mut server, "127.0.0.1:0"), 0);
    let port = server.get_bound_port();
    let (client, r) = connect(port, &cpt);
    assert_eq!(r, 0);
    let slow = client
        .request(SLOW, &FutureAttr::default(), |ar| Serialize::serialize(&1i64, ar))
        .unwrap();
    assert!(wait_flag(&in_flight, true, Duration::from_secs(2)));
    server.stop_accepting();
    ev(format!("stop_accepting(); phase={} pending={}", phase(&server), server.pending_request_count()));
    let t = Instant::now();
    let d1 = server.drain(200);
    ev(format!(
        "first drain(200) -> {} after {:.1} ms; phase={} pending={} slow_in_flight={}",
        d1,
        t.elapsed().as_secs_f64() * 1000.0,
        phase(&server),
        server.pending_request_count(),
        in_flight.load(Ordering::SeqCst)
    ));
    let t = Instant::now();
    let d2 = server.drain(2000);
    ev(format!(
        "second drain(2000) -> {} after {:.1} ms; phase={} pending={} slow_in_flight={}",
        d2,
        t.elapsed().as_secs_f64() * 1000.0,
        phase(&server),
        server.pending_request_count(),
        in_flight.load(Ordering::SeqCst)
    ));
    {
        let inf = in_flight.clone();
        server.add_shutdown_hook(Box::new(move || {
            ev(format!("HOOK runs; SLOW handler still in flight = {}", inf.load(Ordering::SeqCst)))
        }));
    }
    let t = Instant::now();
    server.graceful_shutdown(2000);
    ev(format!(
        "graceful_shutdown(2000) after the timed-out explicit drain returned after {:.1} ms; phase={} pending={} slow_in_flight={}",
        t.elapsed().as_secs_f64() * 1000.0,
        phase(&server),
        server.pending_request_count(),
        in_flight.load(Ordering::SeqCst)
    ));
    let sr = wait_fut(&slow, Duration::from_secs(3));
    ev(format!("SLOW future -> {}; pending={}", sr, server.pending_request_count()));
    let t = Instant::now();
    let d3 = server.drain(0);
    ev(format!("third drain(0) -> {} after {:.1} ms", d3, t.elapsed().as_secs_f64() * 1000.0));
    drop(client);
    drop(server);

    // Control: the first drain(2000) from STOP_ACCEPTING does wait.
    let in2 = Arc::new(AtomicBool::new(false));
    let mut s2 = Server::new(Some(spt.clone()));
    s2.reg_service(Svc::boxed(2, 800, in2.clone(), vec![SLOW]));
    assert_eq!(start(&mut s2, "127.0.0.1:0"), 0);
    let (c2, r2) = connect(s2.get_bound_port(), &cpt);
    assert_eq!(r2, 0);
    let slow2 = c2
        .request(SLOW, &FutureAttr::default(), |ar| Serialize::serialize(&2i64, ar))
        .unwrap();
    assert!(wait_flag(&in2, true, Duration::from_secs(2)));
    s2.stop_accepting();
    let t = Instant::now();
    let dc = s2.drain(2000);
    ev(format!(
        "CONTROL first drain(2000) on a fresh server -> {} after {:.1} ms; pending={}",
        dc,
        t.elapsed().as_secs_f64() * 1000.0,
        s2.pending_request_count()
    ));
    ev(format!("CONTROL SLOW future -> {}", wait_fut(&slow2, Duration::from_secs(3))));
    drop(c2);
    drop(s2);
    cpt.shutdown();
    spt.shutdown();
    ev("done");
}

// ---------------------------------------------------------------------------
// (3c) A second graceful_shutdown re-runs every hook.
fn double_graceful() {
    let spt = PollThread::create();
    let cpt = PollThread::create();
    let mut server = Server::new(Some(spt.clone()));
    server.reg_service(Svc::boxed(1, 0, Arc::new(AtomicBool::new(false)), vec![ECHO]));
    assert_eq!(start(&mut server, "127.0.0.1:0"), 0);
    let port = server.get_bound_port();
    let (client, r) = connect(port, &cpt);
    assert_eq!(r, 0);
    ev(format!("client ECHO -> {}", call(&client, ECHO, 1, Duration::from_secs(2))));
    let counts = Arc::new(Mutex::new([0u32; 2]));
    for h in 0..2usize {
        let counts = counts.clone();
        server.add_shutdown_hook(Box::new(move || {
            let mut g = counts.lock().unwrap();
            g[h] += 1;
            ev(format!("HOOK {} run #{}", h, g[h]));
        }));
    }
    for call_no in 1..=3 {
        server.graceful_shutdown(0);
        ev(format!(
            "graceful_shutdown(0) call #{} returned; phase={} hook run counts={:?}",
            call_no,
            phase(&server),
            *counts.lock().unwrap()
        ));
    }
    drop(client);
    drop(server);
    ev(format!("after drop(Server): hook run counts={:?} (Drop runs no hooks)", *counts.lock().unwrap()));
    cpt.shutdown();
    spt.shutdown();
    ev("done");
}

// ---------------------------------------------------------------------------
// (4a) Second start() on an ephemeral address.
fn second_start_ephemeral() {
    let spt = PollThread::create();
    let cpt = PollThread::create();
    let mut server = Server::new(Some(spt.clone()));
    server.reg_service(Svc::boxed(1, 0, Arc::new(AtomicBool::new(false)), vec![ECHO_A]));
    assert_eq!(start(&mut server, "127.0.0.1:0"), 0);
    let p1 = server.get_bound_port();
    ev(format!("first start(127.0.0.1:0) -> 0, bound port P1={}, addr()={}", p1, server.addr()));
    server.reg_service(Svc::boxed(2, 0, Arc::new(AtomicBool::new(false)), vec![ECHO_B]));
    ev(format!("registered service B after start; service_count()={}", server.service_count()));
    let r2 = start(&mut server, "127.0.0.1:0");
    let p2 = server.get_bound_port();
    ev(format!(
        "second start(127.0.0.1:0) -> {}, get_bound_port() now P2={}, addr()={}, service_count()={}",
        r2,
        p2,
        server.addr(),
        server.service_count()
    ));
    let probe_both = |label: &str| {
        for (name, p) in [("P1", p1), ("P2", p2)] {
            ev(format!("{} {}={}: {}; {}", label, name, p, raw_probe(p), bind_probe(p)));
            let (c, r) = connect(p, &cpt);
            if r != 0 {
                ev(format!("{} {}: new srpc Client connect() -> {}", label, name, r));
                continue;
            }
            let a = call(&c, ECHO_A, 10, Duration::from_secs(2));
            let b = call(&c, ECHO_B, 20, Duration::from_secs(2));
            ev(format!("{} {}: connect() -> 0; ECHO_A -> {}; ECHO_B -> {}", label, name, a, b));
            drop(c);
        }
    };
    probe_both("[after 2nd start]");
    server.stop_accepting();
    ev(format!("stop_accepting(); phase={}", phase(&server)));
    std::thread::sleep(Duration::from_millis(50));
    probe_both("[after stop_accepting]");
    server.graceful_shutdown(0);
    ev(format!("graceful_shutdown(0); phase={}", phase(&server)));
    probe_both("[after graceful_shutdown]");
    drop(server);
    ev("drop(Server)");
    std::thread::sleep(Duration::from_millis(200));
    for (name, p) in [("P1", p1), ("P2", p2)] {
        ev(format!("[after drop(Server)] {}={}: {}; {}", name, p, raw_probe(p), bind_probe(p)));
    }
    // A request through a connection accepted after drop.
    let (c, r) = connect(p1, &cpt);
    if r == 0 {
        ev(format!(
            "[after drop(Server)] P1: srpc connect() -> 0; ECHO_A -> {}",
            call(&c, ECHO_A, 30, Duration::from_secs(2))
        ));
    } else {
        ev(format!("[after drop(Server)] P1: srpc connect() -> {}", r));
    }
    drop(c);
    spt.shutdown();
    ev("server PollThread::shutdown()");
    std::thread::sleep(Duration::from_millis(200));
    for (name, p) in [("P1", p1), ("P2", p2)] {
        ev(format!("[after PollThread shutdown] {}={}: {}; {}", name, p, raw_probe(p), bind_probe(p)));
    }
    cpt.shutdown();
    ev("done");
}

// ---------------------------------------------------------------------------
// (4b) Second start() on the same fixed address while the first listens.
fn second_start_same_addr() {
    let spt = PollThread::create();
    let cpt = PollThread::create();
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port() as i32
    };
    let addr = format!("127.0.0.1:{}", port);
    let mut server = Server::new(Some(spt.clone()));
    server.reg_service(Svc::boxed(1, 0, Arc::new(AtomicBool::new(false)), vec![ECHO_A]));
    let r1 = start(&mut server, &addr);
    ev(format!("first start({}) -> {}, get_bound_port()={}, addr()={}", addr, r1, server.get_bound_port(), server.addr()));
    server.reg_service(Svc::boxed(2, 0, Arc::new(AtomicBool::new(false)), vec![ECHO_B]));
    let r2 = start(&mut server, &addr);
    ev(format!(
        "second start({}) -> {}; get_bound_port()={}; service_count()={}",
        addr,
        r2,
        server.get_bound_port(),
        server.service_count()
    ));
    let a = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| server.addr()));
    ev(format!("server.addr() after failed second start -> {}", match &a {
        Ok(s) => format!("Ok({})", s),
        Err(e) => format!(
            "PANIC: {}",
            e.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| e.downcast_ref::<String>().cloned()).unwrap_or_default()
        ),
    }));
    let f = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut k = 0;
        server.for_each_service(|_| k += 1);
        k
    }));
    ev(format!("server.for_each_service() after failed second start -> {}", match &f {
        Ok(k) => format!("Ok({} services)", k),
        Err(e) => format!(
            "PANIC: {}",
            e.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| e.downcast_ref::<String>().cloned()).unwrap_or_default()
        ),
    }));
    ev(format!("port {}: {}; {}", port, raw_probe(port), bind_probe(port)));
    let (c, r) = connect(port, &cpt);
    if r == 0 {
        let a = call(&c, ECHO_A, 10, Duration::from_secs(2));
        let b = call(&c, ECHO_B, 20, Duration::from_secs(2));
        ev(format!("new client on port {}: connect() -> 0; ECHO_A -> {}; ECHO_B -> {}", port, a, b));
    } else {
        ev(format!("new client connect() -> {}", r));
    }
    drop(c);
    server.stop_accepting();
    ev(format!("stop_accepting(); phase={}", phase(&server)));
    std::thread::sleep(Duration::from_millis(50));
    ev(format!("port {} after stop_accepting: {}; {}", port, raw_probe(port), bind_probe(port)));
    drop(server);
    ev("drop(Server)");
    std::thread::sleep(Duration::from_millis(200));
    ev(format!("port {} after drop(Server): {}; {}", port, raw_probe(port), bind_probe(port)));
    cpt.shutdown();
    spt.shutdown();
    ev("done");
}

fn main() {
    let _ = now_ms();
    let args: Vec<String> = std::env::args().collect();
    let mode = args.get(1).map(String::as_str).unwrap_or("");
    match mode {
        "churn" => {
            let m = args[2].as_str();
            let n: usize = args[3].parse().unwrap();
            let announce: u32 = args.get(4).map(|s| s.parse().unwrap()).unwrap_or(0);
            let send: usize = args.get(5).map(|s| s.parse().unwrap()).unwrap_or(0);
            churn(m, n, announce, send)
        }
        "drain-dispatch" => drain_dispatch(),
        "drain-before-stop" => drain_before_stop(),
        "second-drain" => second_drain(),
        "double-graceful" => double_graceful(),
        "second-start-ephemeral" => second_start_ephemeral(),
        "second-start-same-addr" => second_start_same_addr(),
        _ => {
            eprintln!("unknown mode {:?}", mode);
            std::process::exit(2);
        }
    }
}
