// Client-level circuit-breaker reproductions: a real srpc::client::Client and
// srpc::server::Server (in-memory switchboard, and TCP on 127.0.0.1:0), with
// the breaker ENABLED (small threshold, short open interval).
//
// Every test prints labelled observation lines ("C1 ...") so the log holds
// the data even when an assertion fails.
#![allow(unsafe_code)]

use srpc::circuit_breaker::{circuit_state_to_string, CircuitBreakerConfig, CircuitState};
use srpc::client::{BufferingConfig, Client, DisconnectBehavior, FutureAttr, FutureResult};
use srpc::inmemory_channel::{make_inmemory_factory_proxy, InMemoryFactory, InMemorySwitchboard};
use srpc::reactor::PollThread;
use srpc::reconnect_policy::ReconnectPolicy;
use srpc::request_options::RequestOptions;
use srpc::server::{Request, Server, Service, WeakServerConnection};
use std::ffi::CString;
use std::sync::atomic::{AtomicI32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

const CODE: i32 = 0x00e0_7300; // replies with the error in State::reply_code
const HOLD: i32 = CODE + 1; // receives and never replies
const LATE: i32 = CODE + 2; // replies 0 after State::late_ms, from another thread

#[derive(Default)]
struct State {
    calls: AtomicUsize,
    code_calls: AtomicUsize,
    hold_calls: AtomicUsize,
    late_calls: AtomicUsize,
    late_replies: AtomicUsize,
    reply_code: AtomicI32,
    late_ms: AtomicU64,
}

struct Svc(Arc<State>);
impl Service for Svc {
    fn __reg_to__(&mut self, server: &mut Server, index: usize) -> i32 {
        for rpc in CODE..=LATE {
            let e = server.reg_fast_rpc(rpc, index);
            if e != 0 {
                return e;
            }
        }
        0
    }
    fn __dispatch__(&self, rpc: i32, request: Box<Request>, connection: WeakServerConnection) {
        self.0.calls.fetch_add(1, Ordering::SeqCst);
        match rpc {
            CODE => {
                self.0.code_calls.fetch_add(1, Ordering::SeqCst);
                let e = self.0.reply_code.load(Ordering::SeqCst);
                connection.upgrade().unwrap().reply(&request, e, None);
            }
            HOLD => {
                self.0.hold_calls.fetch_add(1, Ordering::SeqCst);
            }
            LATE => {
                self.0.late_calls.fetch_add(1, Ordering::SeqCst);
                let ms = self.0.late_ms.load(Ordering::SeqCst);
                let st = self.0.clone();
                // Request holds a raw source pointer into its own boxed body
                // (not Send); the box is moved whole, so the heap address the
                // pointer names is unchanged. Test-only wrapper.
                struct SendReq(Box<Request>);
                unsafe impl Send for SendReq {}
                let held = SendReq(request);
                std::thread::spawn(move || {
                    let held = held;
                    std::thread::sleep(Duration::from_millis(ms));
                    if let Some(c) = connection.upgrade() {
                        c.reply(&held.0, 0, None);
                        st.late_replies.fetch_add(1, Ordering::SeqCst);
                    }
                });
            }
            _ => unreachable!(),
        }
    }
}

enum Transport {
    InMemory,
    Tcp,
}

struct Fx {
    client: Arc<Client>,
    server: Option<Server>,
    client_poll: Arc<PollThread>,
    server_poll: Arc<PollThread>,
    st: Arc<State>,
    board: Option<Arc<InMemorySwitchboard>>,
    addr: CString,
    cfg: CircuitBreakerConfig,
}

fn cb_cfg(fail: u32, succ: u32, timeout_ms: u32) -> CircuitBreakerConfig {
    let mut c = CircuitBreakerConfig::defaults();
    c.failure_threshold = fail;
    c.success_threshold = succ;
    c.timeout_ms = timeout_ms;
    c.enabled = true;
    c
}

fn new_inmem_server(board: &Arc<InMemorySwitchboard>, addr: &CString, poll: &Arc<PollThread>, st: &Arc<State>) -> Server {
    let mut server = Server::new(Some(poll.clone()));
    server.set_channel_factory(Some(make_inmemory_factory_proxy(Arc::new(InMemoryFactory::new(board.clone())))));
    server.reg_service(Box::new(Svc(st.clone())));
    assert_eq!(unsafe { server.start(addr.as_ptr()) }, 0);
    server
}

impl Fx {
    fn new(tag: &str, transport: Transport, cfg: CircuitBreakerConfig, no_retry: bool) -> Fx {
        let st = Arc::new(State::default());
        let server_poll = PollThread::create();
        let client_poll = PollThread::create();
        let client = Client::create(client_poll.clone());
        let (server, board, addr) = match transport {
            Transport::InMemory => {
                let board = Arc::new(InMemorySwitchboard::new());
                let addr = CString::new(format!("inmemory://{tag}")).unwrap();
                let server = new_inmem_server(&board, &addr, &server_poll, &st);
                client.set_channel_factory(Some(make_inmemory_factory_proxy(Arc::new(InMemoryFactory::new(board.clone())))));
                (server, Some(board), addr)
            }
            Transport::Tcp => {
                let mut server = Server::new(Some(server_poll.clone()));
                server.reg_service(Box::new(Svc(st.clone())));
                assert_eq!(unsafe { server.start(c"127.0.0.1:0".as_ptr()) }, 0);
                let addr = CString::new(format!("127.0.0.1:{}", server.get_bound_port())).unwrap();
                (server, None, addr)
            }
        };
        // Staged before connect: Client::connect applies it to the new connection.
        client.set_circuit_breaker(&cfg);
        assert_eq!(client.connect(addr.as_ptr(), true), 0);
        if no_retry {
            client.set_reconnect_policy(&ReconnectPolicy::no_retry());
        }
        Fx { client, server: Some(server), client_poll, server_poll, st, board, addr, cfg }
    }

    fn state(&self) -> &'static str {
        circuit_state_to_string(self.client.circuit_breaker_state())
    }

    fn snap(&self) -> String {
        let m = self.client.metrics();
        format!(
            "state={} server_calls={} (code={} hold={} late={}) rejections={} open_tr={} half_open_tr={} closed_tr={} pending_fu={}",
            self.state(),
            self.st.calls.load(Ordering::SeqCst),
            self.st.code_calls.load(Ordering::SeqCst),
            self.st.hold_calls.load(Ordering::SeqCst),
            self.st.late_calls.load(Ordering::SeqCst),
            m.circuit_open_rejections(),
            m.circuit_open_transitions(),
            m.circuit_half_open_transitions(),
            m.circuit_closed_transitions(),
            self.client.connection().map(|c| c.pending_future_count()).unwrap_or(usize::MAX),
        )
    }

    fn req(&self, rpc: i32) -> FutureResult {
        self.client.request(rpc, &FutureAttr::default(), |_| {})
    }

    // A CODE request; returns "Err(n)" or "Ok(err=n)". The in-memory reply is
    // synchronous, and over TCP get_error_code waits at most 1 s.
    fn code_req(&self) -> String {
        match self.req(CODE) {
            Err(e) => format!("Err({e})"),
            Ok(f) => format!("Ok(err={})", f.get_error_code()),
        }
    }

    // Trip the breaker with `failure_threshold` server replies carrying 110.
    fn trip(&self, label: &str) {
        self.st.reply_code.store(110, Ordering::SeqCst);
        for i in 0..self.cfg.failure_threshold {
            let r = self.code_req();
            println!("{label} trip request {i}: {r}");
            assert_eq!(r, "Ok(err=110)");
        }
        println!("{label} after trip: {}", self.snap());
        assert!(self.client.circuit_breaker_state() == CircuitState::OPEN);
    }

    fn wait_disconnected(&self, label: &str) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.client.connected() {
            assert!(Instant::now() < deadline, "{label}: disconnect must land within 5 s");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn sleep_interval(&self, k: f64) {
        std::thread::sleep(Duration::from_micros((self.cfg.timeout_ms as f64 * 1000.0 * k) as u64));
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        self.client.close();
        drop(self.server.take());
        self.client_poll.shutdown();
        self.server_poll.shutdown();
    }
}

// Poll `n` CODE requests, one every 1.5 open intervals, server healthy (0).
// Returns (rejected_with_16, admitted, other).
fn poll_after(fx: &Fx, label: &str, n: usize) -> (usize, usize, usize) {
    fx.st.reply_code.store(0, Ordering::SeqCst);
    let start = Instant::now();
    let calls0 = fx.st.calls.load(Ordering::SeqCst);
    let (mut rej, mut adm, mut other) = (0, 0, 0);
    for i in 0..n {
        fx.sleep_interval(1.5);
        let r = fx.code_req();
        match r.as_str() {
            "Err(16)" => rej += 1,
            "Ok(err=0)" => adm += 1,
            _ => other += 1,
        }
        if i < 3 || i + 1 == n {
            println!("{label} poll {i} t+{:?}: {r} | {}", start.elapsed(), fx.snap());
        }
    }
    println!(
        "{label} POLL RESULT over {:?} (~{} open intervals): rejected_16={rej} admitted_ok={adm} other={other} server_calls_delta={}",
        start.elapsed(),
        (start.elapsed().as_micros() / (fx.cfg.timeout_ms as u128 * 1000)),
        fx.st.calls.load(Ordering::SeqCst) - calls0
    );
    (rej, adm, other)
}

// ---------------------------------------------------------------- claim 1

#[test]
fn c1_probe_reply_non_trip_error_2_wedges_half_open() {
    let fx = Fx::new("c1", Transport::InMemory, cb_cfg(2, 1, 50), true);
    fx.trip("C1");
    let r = fx.code_req();
    println!("C1 immediately after trip: {r} | {}", fx.snap());
    fx.sleep_interval(1.2);
    fx.st.reply_code.store(2, Ordering::SeqCst);
    let probe = fx.code_req();
    println!("C1 probe (server replies 2): {probe} | {}", fx.snap());
    let (rej, adm, other) = poll_after(&fx, "C1", 20);
    // Recovery path the findings name: re-applying the config.
    fx.client.set_circuit_breaker(&fx.cfg);
    let after = fx.code_req();
    println!("C1 after set_circuit_breaker(same cfg): {after} | {}", fx.snap());
    assert_eq!(probe, "Ok(err=2)");
    assert_eq!((rej, adm, other), (20, 0, 0));
    assert_eq!(after, "Ok(err=0)");
}

#[test]
fn c1_control_probe_reply_0_closes() {
    let fx = Fx::new("c1ok", Transport::InMemory, cb_cfg(2, 1, 50), true);
    fx.trip("C1ctl0");
    fx.sleep_interval(1.2);
    fx.st.reply_code.store(0, Ordering::SeqCst);
    let probe = fx.code_req();
    println!("C1ctl0 probe (server replies 0): {probe} | {}", fx.snap());
    let (rej, adm, other) = poll_after(&fx, "C1ctl0", 8);
    assert_eq!(probe, "Ok(err=0)");
    assert_eq!((rej, adm, other), (0, 8, 0));
}

#[test]
fn c1_control_probe_reply_110_reopens_then_new_probe() {
    let fx = Fx::new("c1trip", Transport::InMemory, cb_cfg(2, 1, 50), true);
    fx.trip("C1ctl110");
    fx.sleep_interval(1.2);
    fx.st.reply_code.store(110, Ordering::SeqCst);
    let probe = fx.code_req();
    println!("C1ctl110 probe (server replies 110): {probe} | {}", fx.snap());
    let immediately = fx.code_req();
    println!("C1ctl110 immediately after: {immediately} | {}", fx.snap());
    let (rej, adm, other) = poll_after(&fx, "C1ctl110", 8);
    assert_eq!(probe, "Ok(err=110)");
    assert_eq!(immediately, "Err(16)");
    assert_eq!((rej, adm, other), (0, 8, 0));
}

#[test]
fn c1_sweep_probe_reply_codes() {
    // Non-trip codes vs trip-list codes as the probe's reply error.
    let codes = [2, 22, 5, 16, 12, 1, 9999, 110, 104, 107, 111];
    let mut table = Vec::new();
    for code in codes {
        let fx = Fx::new(&format!("sweep{code}"), Transport::InMemory, cb_cfg(2, 1, 50), true);
        fx.trip(&format!("SWEEP[{code}]"));
        fx.sleep_interval(1.2);
        fx.st.reply_code.store(code, Ordering::SeqCst);
        let probe = fx.code_req();
        let (rej, adm, other) = poll_after(&fx, &format!("SWEEP[{code}]"), 6);
        table.push((code, probe, rej, adm, other, fx.state()));
    }
    println!("SWEEP TABLE (probe reply code -> probe result, later 6 polls at 1.5x interval: rejected16/admitted/other, final state)");
    for (code, probe, rej, adm, other, st) in &table {
        println!("SWEEP code={code:>5} probe={probe:<12} rejected_16={rej} admitted={adm} other={other} final_state={st}");
    }
}

// ---------------------------------------------------------------- claim 2

#[test]
fn c2_probe_without_reply_times_out_locally_and_wedges() {
    let fx = Fx::new("c2", Transport::InMemory, cb_cfg(2, 1, 50), true);
    fx.trip("C2");
    fx.sleep_interval(1.2);
    let t = Instant::now();
    let probe = fx.req(HOLD);
    let probe_err = match &probe {
        Ok(f) => format!("Ok(err={})", f.get_error_code()),
        Err(e) => format!("Err({e})"),
    };
    println!("C2 probe -> HOLD (no reply ever): {probe_err} after {:?} | {}", t.elapsed(), fx.snap());
    let (rej, adm, other) = poll_after(&fx, "C2", 20);
    fx.client.set_circuit_breaker(&fx.cfg);
    let after = fx.code_req();
    println!("C2 after set_circuit_breaker(same cfg): {after} | {}", fx.snap());
    assert_eq!(probe_err, "Ok(err=110)");
    assert_eq!((rej, adm, other), (20, 0, 0));
    assert_eq!(after, "Ok(err=0)");
}

#[test]
fn c2_control_late_reply_after_local_timeout_releases() {
    // The probe's caller times out locally (1 s), but the reply arrives at
    // 1.5 s. Distinguishes "local timeout wedges" from "missing reply wedges".
    let fx = Fx::new("c2late", Transport::InMemory, cb_cfg(2, 1, 50), true);
    fx.trip("C2late");
    fx.sleep_interval(1.2);
    fx.st.late_ms.store(1500, Ordering::SeqCst);
    let t = Instant::now();
    let probe = fx.req(LATE).expect("probe admitted");
    let e = probe.get_error_code();
    println!("C2late probe -> LATE(1500ms): local get_error_code={e} after {:?} | {}", t.elapsed(), fx.snap());
    let mid = fx.code_req();
    println!("C2late request at {:?} (before late reply): {mid} | {}", t.elapsed(), fx.snap());
    let deadline = Instant::now() + Duration::from_secs(4);
    while fx.st.late_replies.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(20));
    println!("C2late after late reply at {:?}: {} | probe err now={}", t.elapsed(), fx.snap(), probe.get_error_code());
    // (run 1 left reply_code at 110 from trip(); the server is healthy now)
    fx.st.reply_code.store(0, Ordering::SeqCst);
    let after = fx.code_req();
    println!("C2late request after late reply: {after} | {}", fx.snap());
    assert_eq!(e, 110);
    assert_eq!(mid, "Err(16)");
    assert_eq!(after, "Ok(err=0)");
}

#[test]
fn c2_request_with_options_coordinator_wedges_itself() {
    let fx = Fx::new("c2opt", Transport::InMemory, cb_cfg(2, 1, 50), true);
    fx.trip("C2opt");
    fx.sleep_interval(1.2);
    let opts = RequestOptions::with_retry(2, 200);
    let t = Instant::now();
    let fin = fx.client.request_with_options(HOLD, &opts, |_| {}).expect("coordinator future");
    let e = fin.get_error_code();
    println!(
        "C2opt request_with_options(HOLD, with_retry(2,200ms)): final err={e} retry_count={} after {:?} | {}",
        fin.get_retry_count(),
        t.elapsed(),
        fx.snap()
    );
    let (rej, adm, other) = poll_after(&fx, "C2opt", 8);
    assert_eq!(fx.st.hold_calls.load(Ordering::SeqCst), 1);
    assert_eq!(e, 16);
    assert_eq!((rej, adm, other), (8, 0, 0));
}

// -------------------------------------------- claim 1/2 across reconnect

#[test]
fn c4_probe_torn_down_wedge_survives_reconnect_until_fresh_connect() {
    let mut fx = Fx::new("c4", Transport::InMemory, cb_cfg(2, 1, 50), true);
    fx.trip("C4");
    fx.sleep_interval(1.2);
    let probe = fx.req(HOLD).expect("probe admitted");
    let deadline = Instant::now() + Duration::from_secs(2);
    while fx.st.hold_calls.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(2));
    }
    println!("C4 probe in flight: {}", fx.snap());
    drop(fx.server.take());
    fx.wait_disconnected("C4");
    let t = Instant::now();
    let pe = probe.get_error_code();
    println!("C4 after server drop: probe err={pe} (in {:?}) | {}", t.elapsed(), fx.snap());
    // Revive the server on the same switchboard and reconnect explicitly.
    let board = fx.board.clone().unwrap();
    fx.server = Some(new_inmem_server(&board, &fx.addr, &fx.server_poll, &fx.st));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let (tx, rx) = mpsc::channel::<bool>();
        let ret = fx.client.reconnect(Some(Box::new(move |ok: bool| {
            let _ = tx.send(ok);
        })));
        let ok = rx.recv_timeout(Duration::from_secs(5)).unwrap_or(false);
        if ret == 0 && ok {
            break;
        }
        assert!(Instant::now() < deadline, "reconnect must succeed");
        std::thread::sleep(Duration::from_millis(10));
    }
    println!("C4 reconnected: connected={} | {}", fx.client.connected(), fx.snap());
    let (rej, adm, other) = poll_after(&fx, "C4-after-reconnect", 8);
    // A fresh Client::connect builds a new ClientConnection with the staged config.
    fx.client.set_channel_factory(Some(make_inmemory_factory_proxy(Arc::new(InMemoryFactory::new(board.clone())))));
    let rc = fx.client.connect(fx.addr.as_ptr(), true);
    let after = fx.code_req();
    println!("C4 fresh Client::connect rc={rc}: next request {after} | {}", fx.snap());
    assert_eq!(pe, 107);
    assert_eq!((rej, adm, other), (8, 0, 0));
    assert_eq!(after, "Ok(err=0)");
}

// ---------------------------------------------------------------- claim 3

fn timeouts_then_reply_110(fx: &Fx, label: &str, n_timeouts: usize) {
    for i in 0..n_timeouts {
        let t = Instant::now();
        let r = match fx.req(HOLD) {
            Ok(f) => format!("Ok(err={})", f.get_error_code()),
            Err(e) => format!("Err({e})"),
        };
        println!("{label} HOLD request {i}: {r} after {:?} | {}", t.elapsed(), fx.snap());
        assert_eq!(r, "Ok(err=110)");
    }
    println!("{label} after {n_timeouts} client-side timeouts (threshold {}): {}", fx.cfg.failure_threshold, fx.snap());
    assert!(fx.client.circuit_breaker_state() == CircuitState::CLOSED);
    // Now the same 110, but carried by a server reply.
    fx.st.reply_code.store(110, Ordering::SeqCst);
    for i in 0..fx.cfg.failure_threshold {
        let r = fx.code_req();
        println!("{label} reply-110 request {i}: {r} | {}", fx.snap());
        assert_eq!(r, "Ok(err=110)");
    }
    let next = fx.code_req();
    println!("{label} after exactly {} reply-110s: next={next} | {}", fx.cfg.failure_threshold, fx.snap());
    assert!(fx.client.circuit_breaker_state() == CircuitState::OPEN);
    assert_eq!(next, "Err(16)");
}

#[test]
fn c3a_client_timeouts_do_not_count_inmemory() {
    let fx = Fx::new("c3a", Transport::InMemory, cb_cfg(2, 1, 10_000), true);
    timeouts_then_reply_110(&fx, "C3a-inmem", 3);
}

#[test]
fn c3a_client_timeouts_do_not_count_tcp_hung_server() {
    let fx = Fx::new("c3atcp", Transport::Tcp, cb_cfg(2, 1, 10_000), true);
    // Buffering is irrelevant while connected; disable it anyway so the
    // "any buffering setting" clause is covered.
    let mut b = BufferingConfig::defaults();
    b.enabled = false;
    fx.client.set_buffering_config(&b);
    timeouts_then_reply_110(&fx, "C3a-tcp", 3);
}

fn teardown_then_admission(transport: Transport, label: &str) {
    let mut fx = Fx::new(&format!("{label}"), transport, cb_cfg(2, 1, 10_000), true);
    let futs: Vec<_> = (0..3).map(|_| fx.req(HOLD).expect("admitted")).collect();
    let deadline = Instant::now() + Duration::from_secs(2);
    while fx.st.hold_calls.load(Ordering::SeqCst) < 3 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(2));
    }
    println!("{label} 3 HOLD requests in flight: {}", fx.snap());
    let t = Instant::now();
    drop(fx.server.take());
    fx.wait_disconnected(label);
    println!("{label} disconnected after {:?}: connection_state={:?}", t.elapsed(), fx.client.connection_state() as i32);
    let errs: Vec<i32> = futs.iter().map(|f| f.get_error_code()).collect();
    println!("{label} torn-down futures' errors={errs:?} (read within {:?}) | {}", t.elapsed(), fx.snap());
    let after_teardown = fx.state();
    // Admission while disconnected, default buffering (enabled, QUEUE).
    let queued: Vec<String> = (0..3)
        .map(|_| match fx.req(CODE) {
            Ok(f) => format!("Ok(ready={})", f.ready()),
            Err(e) => format!("Err({e})"),
        })
        .collect();
    println!("{label} 3 requests while disconnected, default QUEUE buffering: {queued:?} | {}", fx.snap());
    let after_queue = fx.state();
    // Same, with FAIL_FAST.
    let mut b = BufferingConfig::defaults();
    b.behavior = DisconnectBehavior::FAIL_FAST;
    fx.client.set_buffering_config(&b);
    let ff: Vec<String> = (0..3).map(|_| fx.code_req()).collect();
    println!("{label} 3 requests while disconnected, FAIL_FAST: {ff:?} | {}", fx.snap());
    assert_eq!(errs, vec![107, 107, 107]);
    assert_eq!(after_teardown, "CLOSED");
    assert_eq!(after_queue, "CLOSED");
    assert_eq!(ff, vec!["Err(107)", "Err(107)", "Err(16)"]);
}

#[test]
fn c3b_teardown_and_admission_inmemory() {
    teardown_then_admission(Transport::InMemory, "C3b-inmem");
}

#[test]
fn c3b_teardown_and_admission_tcp() {
    teardown_then_admission(Transport::Tcp, "C3b-tcp");
}

#[test]
fn c3c_failed_reconnect_dials_do_not_count_tcp() {
    // Default reconnect policy (auto: immediate dial, then ~1 s, ~2 s ... with
    // jitter), default buffering. failure_threshold = 1, so ONE counted dial
    // would open the breaker.
    let mut fx = Fx::new("c3c", Transport::Tcp, cb_cfg(1, 1, 10_000), false);
    let reconnecting = Arc::new(AtomicUsize::new(0));
    let errors = Arc::new(std::sync::Mutex::new(Vec::<(Duration, String, &'static str)>::new()));
    let t0 = Instant::now();
    let client_weak = Arc::downgrade(&fx.client);
    {
        let r = reconnecting.clone();
        fx.client.add_on_reconnecting(Box::new(move || {
            r.fetch_add(1, Ordering::SeqCst);
        }));
        let e = errors.clone();
        fx.client.add_on_error(Box::new(move |err, msg: &str| {
            // Breaker state read inside the callback, right after the dial failed.
            let st = client_weak
                .upgrade()
                .map(|c| circuit_state_to_string(c.circuit_breaker_state()))
                .unwrap_or("?");
            e.lock().unwrap().push((t0.elapsed(), format!("{}:{msg}", err as i32), st));
        }));
    }
    drop(fx.server.take());
    fx.wait_disconnected("C3c");
    let t = Instant::now();
    let deadline = t + Duration::from_secs(8);
    while Instant::now() < deadline {
        let refused = errors.lock().unwrap().iter().filter(|m| m.1.contains("connect failed")).count();
        if refused >= 3 {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let errs = errors.lock().unwrap().clone();
    for (at, m, st) in &errs {
        println!("C3c error callback at t0+{at:?}: {m} (breaker in callback: {st})");
    }
    println!(
        "C3c after {:?}: on_reconnecting={} | {}",
        t.elapsed(),
        reconnecting.load(Ordering::SeqCst),
        fx.snap()
    );
    let refused = errs.iter().filter(|m| m.1.contains("connect failed")).count();
    let after_dials = fx.state();
    println!("C3c RESULT: failed reconnect dials observed={refused}, breaker state={after_dials} (threshold 1)");
    // Liveness control in the same fixture: one admission-time 107 opens it.
    let mut b = BufferingConfig::defaults();
    b.behavior = DisconnectBehavior::FAIL_FAST;
    fx.client.set_buffering_config(&b);
    let ff: Vec<String> = (0..2).map(|_| fx.code_req()).collect();
    println!("C3c liveness control, 2 FAIL_FAST requests while disconnected: {ff:?} | {}", fx.snap());
    // Stop further auto-reconnect dials before teardown.
    fx.client.set_reconnect_policy(&ReconnectPolicy::no_retry());
    assert!(refused >= 1, "need at least threshold failed dials to distinguish");
    assert_eq!(after_dials, "CLOSED");
    assert_eq!(ff, vec!["Err(107)", "Err(16)"]);
}

// ------------------------- extra: a probe parked in the offline queue (QUEUE)

fn reconnect_until_ok(fx: &Fx, label: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let (tx, rx) = mpsc::channel::<bool>();
        let ret = fx.client.reconnect(Some(Box::new(move |ok: bool| {
            let _ = tx.send(ok);
        })));
        let ok = rx.recv_timeout(Duration::from_secs(5)).unwrap_or(false);
        if ret == 0 && ok {
            return;
        }
        assert!(Instant::now() < deadline, "{label}: reconnect must succeed");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn queued_probe(ttl_ms: u32, label: &str) -> (String, String, (usize, usize, usize)) {
    let mut fx = Fx::new(label, Transport::InMemory, cb_cfg(2, 1, 50), true);
    let mut b = BufferingConfig::defaults(); // enabled, QUEUE
    b.default_ttl_ms = ttl_ms;
    fx.client.set_buffering_config(&b);
    fx.trip(label);
    drop(fx.server.take());
    fx.wait_disconnected(label);
    fx.sleep_interval(1.2);
    fx.st.reply_code.store(0, Ordering::SeqCst);
    let probe = fx.req(CODE).expect("probe admitted into the offline queue");
    println!("{label} probe while disconnected: ready={} | {}", probe.ready(), fx.snap());
    std::thread::sleep(Duration::from_millis(300));
    let mid = fx.code_req();
    println!("{label} request 300 ms later (still disconnected): {mid} | {}", fx.snap());
    let board = fx.board.clone().unwrap();
    fx.server = Some(new_inmem_server(&board, &fx.addr, &fx.server_poll, &fx.st));
    reconnect_until_ok(&fx, label);
    std::thread::sleep(Duration::from_millis(20));
    let probe_res = format!("ready={} err={}", probe.ready(), if probe.ready() { probe.get_error_code() } else { -1 });
    println!("{label} reconnected; queued probe: {probe_res} | {}", fx.snap());
    let polls = poll_after(&fx, label, 6);
    (mid, probe_res, polls)
}

#[test]
fn c5_queued_probe_expires_in_offline_queue_and_wedges() {
    let (mid, probe, polls) = queued_probe(100, "C5-ttl100");
    assert_eq!(mid, "Err(16)");
    assert_eq!(probe, "ready=true err=110");
    assert_eq!(polls, (6, 0, 0));
}

#[test]
fn c5_control_queued_probe_replayed_and_answered_closes() {
    let (mid, probe, polls) = queued_probe(30_000, "C5ctl-ttl30s");
    assert_eq!(mid, "Err(16)");
    assert_eq!(probe, "ready=true err=0");
    assert_eq!(polls, (0, 6, 0));
}
