// Empirical reproduction of request_with_options / RequestOptions audit findings
// (gap-client/F1, r08/F1, r14/V1, c10/I3, imp-reliability/F5, r11/V1, c10/I1,
// imp-client/F4, c04c/F1, imp-client/F13) against srpc at f1d3cae.
//
// One binary, one scenario per process: `retryrepro <scenario>`. The driver
// script runs each under `timeout`, so a hang is observed as exit 124.
// Real TCP Server and Client on 127.0.0.1, ephemeral ports, real PollThreads.
#![allow(unsafe_code)]

use std::ffi::CString;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use srpc::circuit_breaker::CircuitBreakerConfig;
use srpc::client::{deserialize_from, BufferingConfig, Client, Future, FutureAttr};
use srpc::connection_state::connection_state_to_string;
use srpc::reactor::PollThread;
use srpc::request_options::RequestOptions;
use srpc::serializable::{BinaryReadArchive, BinaryWriteArchive, Deserialize, Serialize};
use srpc::server::{Request, Server, ServerReplyFn, Service, WeakServerConnection};

const ECHO: i32 = 0x00E0_7701; // fast: reply 0, value+1
const BLACK: i32 = 0x00E0_7702; // fast: never reply
const APPERR: i32 = 0x00E0_7703; // fast: reply with error code = argument
const SLOW: i32 = 0x00E0_7704; // fiber: sleep <argument> ms, then reply 0, value+1

static T0: OnceLock<Instant> = OnceLock::new();
fn now_ms() -> u128 {
    T0.get_or_init(Instant::now).elapsed().as_millis()
}

#[derive(Default)]
struct Counts {
    echo: AtomicUsize,
    black: AtomicUsize,
    apperr: AtomicUsize,
    slow: AtomicUsize,
    echo_values: Mutex<Vec<i64>>,
}

struct Probe(Arc<Counts>, &'static str);

impl Service for Probe {
    fn __reg_to__(&mut self, server: &mut Server, i: usize) -> i32 {
        for id in [ECHO, BLACK, APPERR] {
            let r = server.reg_fast_rpc(id, i);
            if r != 0 {
                return r;
            }
        }
        server.reg_rpc(SLOW, i)
    }

    fn __dispatch__(&self, rpc_id: i32, mut req: Box<Request>, sconn: WeakServerConnection) {
        let mut value = 0i64;
        {
            let mut ar = BinaryReadArchive::new(unsafe {
                srpc::serializable::make_source_proxy_buffer(&raw mut req.src)
            });
            Deserialize::deserialize(&mut value, &mut ar);
        }
        let name;
        let err: i32 = match rpc_id {
            ECHO => {
                self.0.echo.fetch_add(1, SeqCst);
                self.0.echo_values.lock().unwrap().push(value);
                name = "ECHO";
                0
            }
            BLACK => {
                let n = self.0.black.fetch_add(1, SeqCst) + 1;
                println!("  [t={:>5}ms server {}] BLACK invocation #{n} xid={} (no reply)", now_ms(), self.1, req.xid);
                return;
            }
            APPERR => {
                self.0.apperr.fetch_add(1, SeqCst);
                name = "APPERR";
                value as i32
            }
            SLOW => {
                self.0.slow.fetch_add(1, SeqCst);
                println!("  [t={:>5}ms server {}] SLOW start xid={} sleep={}ms", now_ms(), self.1, req.xid, value);
                srpc::fiber::this_fiber::sleep_ms(value as u64);
                name = "SLOW";
                0
            }
            _ => unreachable!(),
        };
        println!("  [t={:>5}ms server {}] {name} reply xid={} value={value} error={err}", now_ms(), self.1, req.xid);
        let Some(sconn) = sconn.upgrade() else {
            println!("  server connection gone");
            return;
        };
        let writer: ServerReplyFn = Some(Box::new(move |ar: &mut BinaryWriteArchive| {
            Serialize::serialize(&(value + 1), ar);
        }));
        sconn.reply(&req, err, writer);
    }
}

struct Srv {
    server: Option<Server>,
    poll: Arc<PollThread>,
    counts: Arc<Counts>,
    port: u16,
}

impl Srv {
    fn stop(&mut self) {
        drop(self.server.take());
        self.poll.shutdown();
    }
}

fn start_server(port: u16, tag: &'static str) -> Srv {
    let poll = PollThread::create();
    let counts = Arc::new(Counts::default());
    let mut server = Server::new(Some(poll.clone()));
    server.reg_service(Box::new(Probe(counts.clone(), tag)));
    let addr = CString::new(format!("127.0.0.1:{port}")).unwrap();
    let rc = unsafe { server.start(addr.as_ptr()) };
    assert_eq!(rc, 0, "server start on 127.0.0.1:{port}");
    let port = server.get_bound_port() as u16;
    Srv { server: Some(server), poll, counts, port }
}

fn connect_client(port: u16, cb: Option<CircuitBreakerConfig>) -> (Arc<Client>, Arc<PollThread>) {
    let poll = PollThread::create();
    let client = Client::create(poll.clone());
    if let Some(c) = cb {
        client.set_circuit_breaker(&c);
    }
    let addr = CString::new(format!("127.0.0.1:{port}")).unwrap();
    assert_eq!(client.connect(addr.as_ptr(), true), 0, "client connect");
    (client, poll)
}

fn ser(v: i64) -> impl FnMut(&mut BinaryWriteArchive) {
    move |ar: &mut BinaryWriteArchive| Serialize::serialize(&v, ar)
}

fn caller_budget(fu: &Future, opts: &RequestOptions, ms: u64) {
    let mut w = *opts;
    w.timeout_ms = ms;
    fu.set_options(&w);
}

fn metrics_line(client: &Client) -> String {
    let m = client.metrics();
    format!(
        "in_flight={} sent={} completed={} failed={} timed_out={} retry_attempts={} queue_drops={}",
        m.in_flight_requests(),
        m.requests_sent(),
        m.requests_completed(),
        m.requests_failed(),
        m.requests_timed_out(),
        m.retry_attempts(),
        m.queue_dropped_requests()
    )
}

fn pending_futs(client: &Client) -> usize {
    client.connection().map(|c| c.pending_future_count()).unwrap_or(usize::MAX)
}

fn sleep_until(t_ms: u128) {
    let n = now_ms();
    if t_ms > n {
        std::thread::sleep(Duration::from_millis((t_ms - n) as u64));
    }
}

// ---------------------------------------------------------------- claim (1)
fn s1_app_error() {
    let mut srv = start_server(0, "S1");
    let (client, cpoll) = connect_client(srv.port, None);
    println!("S1 server port {}", srv.port);

    for code in [42i64, 104, 110] {
        let before = srv.counts.apperr.load(SeqCst);
        let ra_before = client.metrics().retry_attempts();
        let opts = RequestOptions::with_retry(3, 300);
        let t = Instant::now();
        let fu = client.request_with_options(APPERR, &opts, ser(code)).expect("accepted");
        caller_budget(&fu, &opts, 10_000);
        let ok = fu.wait_with_options();
        let el = t.elapsed().as_millis();
        // Leave a window several times longer than one attempt + backoff so
        // any retry would have reached the server.
        std::thread::sleep(Duration::from_millis(1500));
        println!(
            "S1 RESULT app_error code={code} opts=with_retry(3,300) wait_with_options={ok} get_error_code={} retry_count={} timeout_type={:?} elapsed_ms={el} server_invocations={} retry_attempts_metric_delta={}",
            fu.get_error_code(),
            fu.get_retry_count(),
            fu.get_timeout_type(),
            srv.counts.apperr.load(SeqCst) - before,
            client.metrics().retry_attempts() - ra_before
        );
    }

    // Control: a handler that never replies within the attempt timeout.
    let before = srv.counts.black.load(SeqCst);
    let ra_before = client.metrics().retry_attempts();
    let opts = RequestOptions::with_retry(3, 100);
    let t = Instant::now();
    let fu = client.request_with_options(BLACK, &opts, ser(1)).expect("accepted");
    caller_budget(&fu, &opts, 10_000);
    let ok = fu.wait_with_options();
    let el = t.elapsed().as_millis();
    std::thread::sleep(Duration::from_millis(500));
    println!(
        "S1 RESULT control_black_hole opts=with_retry(3,100) wait_with_options={ok} get_error_code={} retry_count={} timeout_type={:?} elapsed_ms={el} server_invocations={} retry_attempts_metric_delta={}",
        fu.get_error_code(),
        fu.get_retry_count(),
        fu.get_timeout_type(),
        srv.counts.black.load(SeqCst) - before,
        client.metrics().retry_attempts() - ra_before
    );

    // Control 2: a slow handler that replies 0 after the attempt timeout
    // (350 ms > 200 ms): attempts time out and are retried; each copy runs.
    let before = srv.counts.slow.load(SeqCst);
    let opts = RequestOptions::with_retry(2, 200);
    let fu = client.request_with_options(SLOW, &opts, ser(350)).expect("accepted");
    caller_budget(&fu, &opts, 10_000);
    let ok = fu.wait_with_options();
    std::thread::sleep(Duration::from_millis(800));
    println!(
        "S1 RESULT control_slow_350ms opts=with_retry(2,200) wait_with_options={ok} get_error_code={} retry_count={} timeout_type={:?} server_invocations={}",
        fu.get_error_code(),
        fu.get_retry_count(),
        fu.get_timeout_type(),
        srv.counts.slow.load(SeqCst) - before
    );

    drop(client);
    cpoll.shutdown();
    srv.stop();
}

// ---------------------------------------------------------------- claim (2)
fn wait_disconnected(client: &Client, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while client.connected() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    println!(
        "S2 {what}: connected={} state={} at t={}ms",
        client.connected(),
        connection_state_to_string(client.connection_state()),
        now_ms()
    );
    assert!(!client.connected(), "client never noticed the outage");
}

// Restart on a fixed port with a bounded retry loop (listener close is async).
fn restart_server(port: u16, tag: &'static str) -> Srv {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let poll = PollThread::create();
        let counts = Arc::new(Counts::default());
        let mut server = Server::new(Some(poll.clone()));
        server.reg_service(Box::new(Probe(counts.clone(), tag)));
        let addr = CString::new(format!("127.0.0.1:{port}")).unwrap();
        let rc = unsafe { server.start(addr.as_ptr()) };
        if rc == 0 {
            return Srv { server: Some(server), poll, counts, port };
        }
        println!("S2 restart on port {port} rc={rc}, retrying");
        drop(server);
        poll.shutdown();
        assert!(Instant::now() < deadline, "could not rebind port {port}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

// mode "server": the server process side goes away and a new server is
// started on the same port (the task's "once the server comes back").
// mode "local": the client closes its own binding with
// ClientConnection::close() against a server that stays up (the idiom of
// tests/client_replay_rust.rs).
fn s2_disconnected_replay(mode: &str) {
    let mut srv = start_server(0, "S2-first");
    let port = srv.port;
    let (client, cpoll) = connect_client(port, None);
    // Warm-up proves the pair works before the outage.
    let fu = client.request(ECHO, &FutureAttr::default(), ser(1)).unwrap();
    fu.wait();
    println!("S2[{mode}] warm-up echo error={} first-server echo count={}", fu.get_error_code(), srv.counts.echo.load(SeqCst));
    println!("S2 metrics after warm-up: {}", metrics_line(&client));

    if mode == "server" {
        // The server goes away.
        srv.stop();
        wait_disconnected(&client, "after server stop");
    } else {
        client.connection().unwrap().close();
        wait_disconnected(&client, "after local ClientConnection::close");
    }

    // Default buffering (QUEUE, enabled, 30 s TTL) is left untouched.
    // A: idempotent with_retry(2, 200) -> up to 3 attempts, value 7.
    // B: plain non-idempotent defaults with timeout 200 -> 1 attempt, value 8.
    // C: a plain Client::request (no coordinator), value 9, waited with 200 ms.
    let opts_a = RequestOptions::with_retry(2, 200);
    let mut opts_b = RequestOptions::defaults();
    opts_b.timeout_ms = 200;
    // Submitted ONE AT A TIME (each finishes before the next starts): run 1
    // of an earlier concurrent version showed a concurrent submission's
    // expire_stale() expiring A's freshly queued attempt with 110 at once
    // (see scenario s6race), which is a different mechanism.
    let t = Instant::now();
    let fa = client.request_with_options(ECHO, &opts_a, ser(7)).expect("A accepted");
    caller_budget(&fa, &opts_a, 10_000);
    let ok_a = fa.wait_with_options();
    let fb = client.request_with_options(ECHO, &opts_b, ser(8)).expect("B accepted");
    caller_budget(&fb, &opts_b, 10_000);
    let ok_b = fb.wait_with_options();
    let fc = client.request(ECHO, &FutureAttr::default(), ser(9)).expect("C accepted");
    caller_budget(&fc, &opts_b, 200);
    let ok_c = fc.wait_with_options();
    println!(
        "S2 RESULT coordinator_A with_retry(2,200) value=7: wait_with_options={ok_a} err={} retry_count={} timeout_type={:?} elapsed_ms={}",
        fa.get_error_code(),
        fa.get_retry_count(),
        fa.get_timeout_type(),
        t.elapsed().as_millis()
    );
    println!(
        "S2 RESULT coordinator_B defaults(timeout 200, non-idempotent) value=8: wait_with_options={ok_b} err={} retry_count={} timeout_type={:?}",
        fb.get_error_code(),
        fb.get_retry_count(),
        fb.get_timeout_type()
    );
    println!("S2 RESULT plain_C value=9: wait_with_options={ok_c} err={}", fc.get_error_code());
    println!(
        "S2 while still down: offline-queue size (client.pending_request_count)={} pending_future_count={}",
        client.pending_request_count(),
        pending_futs(&client)
    );
    println!("S2 metrics while down, after coordinators returned: {}", metrics_line(&client));

    // The server comes back on the same port (mode server) or was never down
    // (mode local). The client's default ReconnectPolicy (conservative ==
    // new) has auto_reconnect=true, so in mode server the library's own
    // background reconnect loop owns the attempt; see the loop below.
    let first_echo_before = srv.counts.echo.load(SeqCst);
    let srv2 = if mode == "server" { Some(restart_server(port, "S2-second")) } else { None };
    let counts2 = srv2.as_ref().map(|s| s.counts.clone()).unwrap_or_else(|| srv.counts.clone());
    let base = if mode == "server" { 0 } else { first_echo_before };
    println!("S2 before reconnect: offline-queue size={} t={}ms", client.pending_request_count(), now_ms());
    // The default ReconnectPolicy (conservative == new) has auto_reconnect=true,
    // so a background reconnect loop may own the attempt (explicit reconnect
    // then returns CLIENT_ERR_BUSY=16). Keep asking, or let the background
    // loop finish, until connected, bounded at 20 s.
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut rcs = Vec::new();
    while !client.connected() && Instant::now() < deadline {
        let rc = client.reconnect(Default::default());
        if rcs.last() != Some(&rc) {
            rcs.push(rc);
        }
        if rc == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    println!(
        "S2[{mode}] serving server on port {port} ; distinct client.reconnect rcs={rcs:?} connected={} at t={}ms",
        client.connected(),
        now_ms()
    );
    std::thread::sleep(Duration::from_millis(1000));
    let mut values = counts2.echo_values.lock().unwrap().clone();
    values.sort();
    let n7 = values.iter().filter(|v| **v == 7).count();
    let n8 = values.iter().filter(|v| **v == 8).count();
    let n9 = values.iter().filter(|v| **v == 9).count();
    println!(
        "S2[{mode}] RESULT after reconnect: serving-server ECHO invocations since outage={} values={values:?} (A copies={n7}, B copies={n8}, C copies={n9})",
        counts2.echo.load(SeqCst) - base
    );
    println!(
        "S2 after reconnect: A err={} B err={} C err={} offline-queue size={} pending_future_count={}",
        fa.get_error_code(),
        fb.get_error_code(),
        fc.get_error_code(),
        client.pending_request_count(),
        pending_futs(&client)
    );
    println!("S2 metrics after replay: {}", metrics_line(&client));

    drop(client);
    cpoll.shutdown();
    if let Some(mut s) = srv2 {
        s.stop();
    }
    if mode != "server" {
        srv.stop();
    }
}

// ---------------------------------------------------------------- claim (3)
fn s3_late_overwrite() {
    let mut srv = start_server(0, "S3");
    let (client, cpoll) = connect_client(srv.port, None);

    // (3a) coordinator future: caller budget 300 ms, attempt budget 3000 ms,
    // server replies 0 at ~800 ms.
    let mut opts = RequestOptions::defaults();
    opts.timeout_ms = 3000;
    let t0 = now_ms();
    let fu = client.request_with_options(SLOW, &opts, ser(800)).expect("accepted");
    caller_budget(&fu, &opts, 300);
    let ok = fu.wait_with_options();
    let (e1, tt1, r1) = (fu.get_error_code(), fu.get_timeout_type(), fu.ready());
    println!("S3a t={}ms coordinator caller wait_with_options={ok} get_error_code={e1} timeout_type={tt1:?} ready={r1}", now_ms() - t0);
    sleep_until(t0 + 1800);
    let (e2, tt2, r2) = (fu.get_error_code(), fu.get_timeout_type(), fu.ready());
    println!("S3a after late reply (pre-deserialize): err={e2} timeout_type={tt2:?} ready={r2}");
    let mut v = 0i64;
    if e2 == 0 {
        deserialize_from(fu.get_reply(), &mut v);
    }
    println!(
        "S3a RESULT coordinator: first read err={e1}/{tt1:?}, after late reply err={e2} timeout_type={tt2:?} ready={r2} reply_value={v} (expected 801 if overwritten) pending_future_count={}",
        pending_futs(&client)
    );

    // (3b) plain future, late reply: caller budget 300 ms, reply at ~800 ms.
    println!("S3b metrics before: {}", metrics_line(&client));
    let t0 = now_ms();
    let fu = client.request(SLOW, &FutureAttr::default(), ser(800)).expect("accepted");
    caller_budget(&fu, &RequestOptions::defaults(), 300);
    let ok = fu.wait_with_options();
    let e1 = fu.get_error_code();
    let p1 = pending_futs(&client);
    let m1 = client.metrics().in_flight_requests();
    println!("S3b t={}ms plain caller wait_with_options={ok} get_error_code={e1} pending_future_count={p1} in_flight={m1}", now_ms() - t0);
    sleep_until(t0 + 1800);
    let e2 = fu.get_error_code();
    println!("S3b after late reply (pre-deserialize): err={e2} ready={}", fu.ready());
    let mut v = 0i64;
    if e2 == 0 {
        deserialize_from(fu.get_reply(), &mut v);
    }
    println!(
        "S3b RESULT plain late reply: first read err={e1} pending={p1}; after late reply err={e2} timeout_type={:?} ready={} reply_value={v} pending_future_count={} in_flight={}",
        fu.get_timeout_type(),
        fu.ready(),
        pending_futs(&client),
        client.metrics().in_flight_requests()
    );

    // (3c) plain future, no reply ever: does the entry stay?
    let t0 = now_ms();
    let fu = client.request(BLACK, &FutureAttr::default(), ser(0)).expect("accepted");
    caller_budget(&fu, &RequestOptions::defaults(), 300);
    let ok = fu.wait_with_options();
    let e1 = fu.get_error_code();
    let p1 = pending_futs(&client);
    sleep_until(t0 + 2000);
    println!(
        "S3c RESULT plain black hole: wait_with_options={ok} err={e1} pending right after timeout={p1}; 2 s later pending_future_count={} in_flight={} err={}",
        pending_futs(&client),
        client.metrics().in_flight_requests(),
        fu.get_error_code()
    );

    drop(client);
    cpoll.shutdown();
    srv.stop();
}

// ---------------------------------------------------------------- claim (4)
fn s4_no_timeout() {
    let mut srv = start_server(0, "S4");
    let (client, cpoll) = connect_client(srv.port, None);
    let nt = RequestOptions::no_timeout();
    println!(
        "S4 no_timeout() = timeout_ms={} total_timeout_ms={} max_retries={} idempotent={}",
        nt.timeout_ms, nt.total_timeout_ms, nt.max_retries, nt.idempotent
    );

    // (4a) caller gives a 10 s budget; server replies after 2.5 s.
    let before = srv.counts.slow.load(SeqCst);
    let t = Instant::now();
    let fu = client.request_with_options(SLOW, &nt, ser(2500)).expect("accepted");
    caller_budget(&fu, &nt, 10_000);
    let ok = fu.wait_with_options();
    let el = t.elapsed().as_millis();
    println!(
        "S4a RESULT no_timeout, caller budget 10 s, server delay 2500 ms: wait_with_options={ok} elapsed_ms={el} err={} timeout_type={:?} retry_count={}",
        fu.get_error_code(),
        fu.get_timeout_type(),
        fu.get_retry_count()
    );
    std::thread::sleep(Duration::from_millis(2000));
    println!(
        "S4a after server replied: err={} ready={} server_invocations={} pending_future_count={}",
        fu.get_error_code(),
        fu.ready(),
        srv.counts.slow.load(SeqCst) - before,
        pending_futs(&client)
    );

    // (4b) caller uses the returned future's own default wait.
    let t = Instant::now();
    let fu = client.request_with_options(SLOW, &nt, ser(2500)).expect("accepted");
    let ok = fu.wait_with_options();
    let el = t.elapsed().as_millis();
    println!(
        "S4b RESULT no_timeout, caller default wait: wait_with_options={ok} elapsed_ms={el} err={} timeout_type={:?}",
        fu.get_error_code(),
        fu.get_timeout_type()
    );
    std::thread::sleep(Duration::from_millis(2000));

    // (4c) control: explicit 5000 ms attempt timeout succeeds at ~2.5 s.
    let mut long = RequestOptions::defaults();
    long.timeout_ms = 5000;
    let t = Instant::now();
    let fu = client.request_with_options(SLOW, &long, ser(2500)).expect("accepted");
    caller_budget(&fu, &long, 10_000);
    let ok = fu.wait_with_options();
    let el = t.elapsed().as_millis();
    let mut v = 0i64;
    if ok {
        deserialize_from(fu.get_reply(), &mut v);
    }
    println!(
        "S4c RESULT control timeout_ms=5000: wait_with_options={ok} elapsed_ms={el} err={} timeout_type={:?} reply_value={v}",
        fu.get_error_code(),
        fu.get_timeout_type()
    );

    drop(client);
    cpoll.shutdown();
    srv.stop();
}

// ---------------------------------------------------------------- claim (5)
fn run_chain(client: &Client, label: &str, opts: RequestOptions) {
    let before = metrics_line(client);
    let fu = client.request_with_options(BLACK, &opts, ser(0)).expect("accepted");
    caller_budget(&fu, &opts, 10_000);
    let ok = fu.wait_with_options();
    std::thread::sleep(Duration::from_millis(50));
    println!(
        "S5a RESULT chain {label}: wait_with_options={ok} err={} timeout_type={:?} retry_count={}\n      before: {before}\n      after:  {}  pending_future_count={}",
        fu.get_error_code(),
        fu.get_timeout_type(),
        fu.get_retry_count(),
        metrics_line(client),
        pending_futs(client)
    );
}

fn s5_inflight() {
    // (5a) connected; three unrelated live requests stay in flight.
    let mut srv = start_server(0, "S5");
    let (client, cpoll) = connect_client(srv.port, None);
    let live: Vec<_> = (0..3)
        .map(|_| client.request(BLACK, &FutureAttr::default(), ser(0)).expect("live"))
        .collect();
    std::thread::sleep(Duration::from_millis(100));
    println!(
        "S5a baseline with 3 live never-answered requests: {} pending_future_count={}",
        metrics_line(&client),
        pending_futs(&client)
    );
    let mut a = RequestOptions::defaults();
    a.timeout_ms = 200; // one attempt, terminal RESPONSE_TIMEOUT
    run_chain(&client, "A defaults(timeout 200, 0 retries)", a);
    run_chain(&client, "B with_retry(2,150)", RequestOptions::with_retry(2, 150));
    let mut c = RequestOptions::with_retry(3, 1000);
    c.total_timeout_ms = 250; // TOTAL_TIMEOUT terminal
    run_chain(&client, "C with_retry(3,1000)+total_timeout_ms=250", c);
    println!(
        "S5a final: live futures still pending (ready={:?}), pending_future_count={} in_flight={}",
        live.iter().map(|f| f.ready()).collect::<Vec<_>>(),
        pending_futs(&client),
        client.metrics().in_flight_requests()
    );
    drop(live);
    drop(client);
    cpoll.shutdown();

    // (5b) submission Err with nothing sent: circuit open -> CLIENT_ERR_BUSY.
    let cb = CircuitBreakerConfig { failure_threshold: 1, success_threshold: 1, timeout_ms: 60_000, enabled: true };
    let (client, cpoll) = connect_client(srv.port, Some(cb));
    let l = client.request(BLACK, &FutureAttr::default(), ser(0)).expect("live");
    let trip = client.request(APPERR, &FutureAttr::default(), ser(104)).expect("trip");
    trip.wait();
    std::thread::sleep(Duration::from_millis(100));
    let echo_before = srv.counts.echo.load(SeqCst);
    let before = metrics_line(&client);
    println!(
        "S5b after trip: trip err={} circuit_state={:?} pending_future_count={}",
        trip.get_error_code(),
        client.circuit_breaker_state(),
        pending_futs(&client)
    );
    let opts = RequestOptions::defaults();
    let fu = client.request_with_options(ECHO, &opts, ser(5)).expect("accepted");
    caller_budget(&fu, &opts, 5000);
    let ok = fu.wait_with_options();
    std::thread::sleep(Duration::from_millis(50));
    println!(
        "S5b RESULT circuit-open submission: wait_with_options={ok} err={} timeout_type={:?}\n      before: {before}\n      after:  {}  pending_future_count={} live ready={} server ECHO invocations={}",
        fu.get_error_code(),
        fu.get_timeout_type(),
        metrics_line(&client),
        pending_futs(&client),
        l.ready(),
        srv.counts.echo.load(SeqCst) - echo_before
    );
    drop(l);
    drop(client);
    cpoll.shutdown();

    // (5c) disconnected with buffering disabled -> Err(107) before anything is sent.
    let (client, cpoll) = connect_client(srv.port, None);
    client.set_buffering_config(&BufferingConfig::disabled());
    client.connection().unwrap().close();
    std::thread::sleep(Duration::from_millis(50));
    let before = metrics_line(&client);
    let opts = RequestOptions::defaults();
    let fu = client.request_with_options(ECHO, &opts, ser(6)).expect("accepted");
    caller_budget(&fu, &opts, 5000);
    let ok = fu.wait_with_options();
    std::thread::sleep(Duration::from_millis(50));
    println!(
        "S5c RESULT disconnected+FAIL_FAST submission: connected={} wait_with_options={ok} err={} timeout_type={:?}\n      before: {before}\n      after:  {}",
        client.connected(),
        fu.get_error_code(),
        fu.get_timeout_type(),
        metrics_line(&client)
    );
    drop(client);
    cpoll.shutdown();
    srv.stop();
}

// Side observation found while running S2: a queued request can be expired
// immediately (error 110, queue_drops+1) by another thread's expire_stale().
// Disconnected client (local close, default buffering), N threads each queue
// M plain requests concurrently; count futures already ready with 110 right
// after submission. Control: the same total from one thread.
fn s6_race() {
    let mut srv = start_server(0, "S6");
    for (threads, per) in [(1usize, 4000usize), (8, 500)] {
        let (client, cpoll) = connect_client(srv.port, None);
        // Default QUEUE behaviour and 30 s TTL; only max_pending is raised so
        // overflow eviction (error 11) cannot occur.
        let mut cfg = BufferingConfig::defaults();
        cfg.max_pending = 100_000;
        client.set_buffering_config(&cfg);
        client.connection().unwrap().close();
        assert!(!client.connected());
        let start = Instant::now();
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                let c = client.clone();
                std::thread::spawn(move || {
                    (0..per)
                        .map(|i| c.request(ECHO, &FutureAttr::default(), ser(i as i64)).expect("queued"))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        let futs: Vec<_> = handles.into_iter().flat_map(|h| h.join().unwrap()).collect();
        let submit_ms = start.elapsed().as_millis();
        let expired_now = futs.iter().filter(|f| f.ready() && f.get_error_code() == 110).count();
        let ready_other = futs.iter().filter(|f| f.ready() && f.get_error_code() != 110).count();
        println!(
            "S6 RESULT threads={threads} per_thread={per} total={} submit_ms={submit_ms} ready_with_110_immediately={expired_now} ready_other={ready_other} queue_size={} queue_drops={}",
            futs.len(),
            client.pending_request_count(),
            client.metrics().queue_dropped_requests()
        );
        drop(futs);
        drop(client);
        cpoll.shutdown();
    }
    srv.stop();
}

// Wraparound half of the S6 mechanism, without threads: a request whose
// timestamp is 1 us later than the `now` passed to expire_stale_at().
fn s6_wrap() {
    use srpc::request_queue::{QueuedRequest, RequestQueue};
    let q = RequestQueue::new();
    let got: Arc<Mutex<Vec<i32>>> = Arc::new(Mutex::new(Vec::new()));
    let g = got.clone();
    let mut r = QueuedRequest::new();
    r.callback = Some(Box::new(move |e: i32| g.lock().unwrap().push(e)));
    let ts = r.timestamp_us;
    assert!(q.enqueue(r));
    let removed_same = q.expire_stale_at(ts);
    let removed_earlier = q.expire_stale_at(ts - 1);
    println!(
        "S6wrap RESULT ttl_ms=30000 expire_stale_at(timestamp)={removed_same} expire_stale_at(timestamp-1us)={removed_earlier} callback_errors={:?} queue_size_after={}",
        got.lock().unwrap(),
        q.size()
    );
}

fn main() {
    now_ms();
    let which = std::env::args().nth(1).unwrap_or_default();
    match which.as_str() {
        "s1" => s1_app_error(),
        "s2" | "s2server" => s2_disconnected_replay("server"),
        "s2local" => s2_disconnected_replay("local"),
        "s3" => s3_late_overwrite(),
        "s4" => s4_no_timeout(),
        "s5" => s5_inflight(),
        "s6race" => s6_race(),
        "s6wrap" => s6_wrap(),
        other => {
            eprintln!("unknown scenario {other:?}; use s1..s5");
            std::process::exit(2);
        }
    }
    println!("DONE {which} t={}ms", now_ms());
}
