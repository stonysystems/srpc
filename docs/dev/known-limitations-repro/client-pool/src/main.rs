// Reproductions for the ClientPool / Client audit findings
// (imp-client/F2, imp-reliability/F2, gap-reliability/F6, imp-client/F5,
// imp-reliability/F3, gap-reliability/F2, c04a/F10, r11/F3,
// imp-reliability/F10, imp-client/F6, imp-reliability/F8, gap-client/F7).
//
// Each scenario is a subcommand; the driver script runs every one in its own
// process under `timeout`, so a hang or panic is observed as an exit status.
#![allow(unsafe_code)]

use srpc::client::{clientconn_monotonic_ms_now, Client, ClientPool, Future, FutureAttr, PoolConfig};
use srpc::connection_state::ConnectionState;
use srpc::load_balancer::LoadBalancingStrategy;
use srpc::reactor::PollThread;
use srpc::reconnect_policy::ReconnectPolicy;
use srpc::serializable::Serialize;
use srpc::server::{Request, Server, Service, WeakServerConnection};
use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const FAST: i32 = 0x00e0_7301; // replies error 0 at once
const HOLD: i32 = FAST + 1; // stashes the request; replies only when released
const ERR: i32 = FAST + 2; // replies error 2 (ENOENT) at once, like a cache miss

// Request is not Send (it carries a raw buffer source). The stash is only
// touched under its mutex and each entry is used once to reply.
struct HeldReq(Box<Request>, WeakServerConnection);
unsafe impl Send for HeldReq {}

#[derive(Default)]
struct Shared {
    held: Mutex<Vec<HeldReq>>,
    calls: AtomicUsize,
}

struct Svc(Arc<Shared>);
impl Service for Svc {
    fn __reg_to__(&mut self, server: &mut Server, index: usize) -> i32 {
        for rpc in FAST..=ERR {
            let e = server.reg_fast_rpc(rpc, index);
            if e != 0 {
                return e;
            }
        }
        0
    }
    fn __dispatch__(&self, rpc: i32, request: Box<Request>, conn: WeakServerConnection) {
        self.0.calls.fetch_add(1, Ordering::SeqCst);
        if rpc == FAST {
            conn.upgrade().unwrap().reply(
                &request,
                0,
                Some(Box::new(|out| Serialize::serialize(&73i64, out))),
            );
        } else if rpc == ERR {
            conn.upgrade().unwrap().reply(&request, 2, None);
        } else if rpc == HOLD {
            self.0.held.lock().unwrap().push(HeldReq(request, conn));
        }
    }
}

struct Fx {
    servers: Vec<Server>,
    server_poll: Arc<PollThread>,
    addrs: Vec<String>,
    shared: Arc<Shared>,
}

impl Fx {
    fn new(n: usize) -> Fx {
        let server_poll = PollThread::create();
        let shared = Arc::new(Shared::default());
        let mut fx = Fx { servers: Vec::new(), server_poll, addrs: Vec::new(), shared };
        for _ in 0..n {
            let mut server = Server::new(Some(fx.server_poll.clone()));
            server.reg_service(Box::new(Svc(fx.shared.clone())));
            assert_eq!(unsafe { server.start(c"127.0.0.1:0".as_ptr()) }, 0);
            fx.addrs.push(format!("127.0.0.1:{}", server.get_bound_port()));
            fx.servers.push(server);
        }
        fx
    }
    fn held_len(&self) -> usize {
        self.shared.held.lock().unwrap().len()
    }
    fn wait_held(&self, n: usize) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.held_len() < n {
            assert!(Instant::now() < deadline, "server saw only {} held requests, wanted {}", self.held_len(), n);
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    // Reply 0 to every stashed request (from this foreign thread).
    fn release_held(&self) -> (usize, usize) {
        let held: Vec<_> = std::mem::take(&mut *self.shared.held.lock().unwrap());
        let mut sent = 0;
        let mut gone = 0;
        for HeldReq(req, weak) in held {
            match weak.upgrade() {
                Some(c) if !c.is_closed() => {
                    c.reply(&req, 0, Some(Box::new(|out| Serialize::serialize(&74i64, out))));
                    sent += 1;
                }
                _ => gone += 1,
            }
        }
        (sent, gone)
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        self.servers.clear();
        self.server_poll.shutdown();
    }
}

fn metrics(c: &Client) -> String {
    let m = c.metrics();
    format!(
        "sent={} completed={} failed={} timed_out={} in_flight={} success_rate_percent={} avg_latency_us={}",
        m.requests_sent(),
        m.requests_completed(),
        m.requests_failed(),
        m.requests_timed_out(),
        m.in_flight_requests(),
        m.success_rate_percent(),
        m.avg_latency_us()
    )
}

// Poll ready() (never get_error_code(), which would time a pending future
// out after 1 s) until every future is ready or the deadline passes.
fn settle(futs: &[Arc<Future>], within: Duration) -> BTreeMap<String, usize> {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline && !futs.iter().all(|f| f.ready()) {
        std::thread::sleep(Duration::from_millis(1));
    }
    let mut hist = BTreeMap::new();
    for f in futs {
        let key = if f.ready() { format!("error={}", f.get_error_code()) } else { "pending".to_string() };
        *hist.entry(key).or_insert(0) += 1;
    }
    hist
}

fn one(c: &Client, rpc: i32) -> i32 {
    let f = c.request(rpc, &FutureAttr::default(), |_| {}).expect("request admitted");
    let h = settle(std::slice::from_ref(&f), Duration::from_secs(5));
    assert!(!h.contains_key("pending"), "rpc {rpc:#x} did not complete");
    f.get_error_code()
}

fn send_held(c: &Client, n: usize) -> Vec<Arc<Future>> {
    (0..n).map(|_| c.request(HOLD, &FutureAttr::default(), |_| {}).expect("admitted")).collect()
}

fn state(c: &Client) -> String {
    format!("{:?}", c.connection_state())
}

fn wait_state(c: &Client, want: ConnectionState, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        if c.connection_state() == want {
            return true;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    false
}

fn epoch_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
}

fn done() {
    use std::io::Write;
    println!("DONE");
    let _ = std::io::stdout().flush();
    std::process::exit(0);
}

fn panic_text(e: &Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = e.downcast_ref::<String>() {
        s.clone()
    } else if let Some(s) = e.downcast_ref::<&str>() {
        s.to_string()
    } else {
        "<non-string panic>".to_string()
    }
}

// ---------------------------------------------------------------- claim 1
// args: prompt held release_before(0|1) pipelined_prompt(0|1)
fn s1(args: &[String]) {
    let prompt: usize = args[0].parse().unwrap();
    let held: usize = args[1].parse().unwrap();
    let release_before = args[2] == "1";
    let pipelined = args.get(3).map(|s| s == "1").unwrap_or(false);
    let fx = Fx::new(1);
    let addr = fx.addrs[0].clone();
    let pool = ClientPool::new(None, PoolConfig::defaults());
    let cfg = pool.pool_config();
    println!(
        "pool config: min_connections={} health_check_enabled={} unhealthy_threshold_percent={} min_requests_for_health={}",
        cfg.min_connections, cfg.health_check_enabled, cfg.unhealthy_threshold_percent, cfg.min_requests_for_health
    );
    let c1 = pool.get_client(&addr).expect("populate");
    if pipelined {
        let fs: Vec<_> = (0..prompt)
            .map(|_| c1.request(FAST, &FutureAttr::default(), |_| {}).unwrap())
            .collect();
        println!("prompt (pipelined, then all awaited): {:?}", settle(&fs, Duration::from_secs(5)));
    } else {
        let mut codes = BTreeMap::new();
        for _ in 0..prompt {
            *codes.entry(one(&c1, FAST)).or_insert(0) += 1;
        }
        println!("prompt (sequential): codes={codes:?}");
    }
    let held_f = send_held(&c1, held);
    fx.wait_held(held);
    println!("server holds {} requests", fx.held_len());
    if release_before {
        let r = fx.release_held();
        println!("released before get_client: replied={} gone={}", r.0, r.1);
        println!("held futures after release: {:?}", settle(&held_f, Duration::from_secs(5)));
    }
    println!("before get_client: c1 {} state={}", metrics(&c1), state(&c1));
    println!("before get_client: healthy_count={}", pool.get_healthy_client_count(&addr));
    let t = Instant::now();
    let c2 = pool.get_client(&addr).expect("get_client");
    println!("get_client took {:?}", t.elapsed());
    println!(
        "after get_client: same_client={} c1.connected={} c1.state={} total_client_count={}",
        Arc::ptr_eq(&c1, &c2),
        c1.connected(),
        state(&c1),
        pool.total_client_count()
    );
    println!("held futures within 3 s of get_client: {:?}", settle(&held_f, Duration::from_secs(3)));
    let r = fx.release_held();
    println!("late release of still-held requests: replied={} gone={}", r.0, r.1);
    println!("held futures after late release: {:?}", settle(&held_f, Duration::from_secs(3)));
    println!("c2 FAST request error={}", one(&c2, FAST));
    println!("final: c1 {}", metrics(&c1));
    done();
    drop((c2, c1, pool, fx));
}

// ---------------------------------------------------------------- claim 2
// args: kind(err|ok) count
fn s2(args: &[String]) {
    let rpc = if args[0] == "err" { ERR } else { FAST };
    let n: usize = args[1].parse().unwrap();
    let fx = Fx::new(1);
    let addr = fx.addrs[0].clone();
    let pool = ClientPool::new(None, PoolConfig::defaults());
    let c1 = pool.get_client(&addr).expect("populate");
    let mut codes = BTreeMap::new();
    for _ in 0..n {
        *codes.entry(one(&c1, rpc)).or_insert(0) += 1;
    }
    println!("{} sequential {} replies: codes={codes:?}", n, args[0]);
    println!("after replies, before any in-flight probe: c1 {} healthy_count={}", metrics(&c1), pool.get_healthy_client_count(&addr));
    // One request in flight, to observe whether it is lost by get_client.
    let inflight = send_held(&c1, 1);
    fx.wait_held(1);
    println!("before get_client: c1 {} healthy_count={}", metrics(&c1), pool.get_healthy_client_count(&addr));
    let c2 = pool.get_client(&addr).expect("get_client");
    println!(
        "after get_client: same_client={} c1.connected={} c1.state={}",
        Arc::ptr_eq(&c1, &c2),
        c1.connected(),
        state(&c1)
    );
    println!("in-flight request within 3 s: {:?}", settle(&inflight, Duration::from_secs(3)));
    let r = fx.release_held();
    println!("late release: replied={} gone={}", r.0, r.1);
    println!("in-flight request after late release: {:?}", settle(&inflight, Duration::from_secs(3)));
    // A second round on the replacement client repeats the cycle.
    if !Arc::ptr_eq(&c1, &c2) {
        for _ in 0..n {
            one(&c2, rpc);
        }
        let c3 = pool.get_client(&addr).expect("get_client");
        println!(
            "second round: after {} more {} replies on c2, get_client same_as_c2={} c2.state={}",
            n,
            args[0],
            Arc::ptr_eq(&c2, &c3),
            state(&c2)
        );
    }
    done();
    drop((pool, fx));
}

// ---------------------------------------------------------------- claim 3
// args: mode(closed|failed|control)
fn s3(args: &[String]) {
    let mode = args[0].as_str();
    let mut fx = Fx::new(2);
    let a = fx.addrs[0].clone();
    let b = fx.addrs[1].clone();
    let pool = ClientPool::new(None, PoolConfig::defaults());
    let ca = pool.get_client(&a).expect("populate A");
    let cb = pool.get_client(&b).expect("populate B");
    let mut ctl = Vec::new();
    for _ in 0..5 {
        let t = Instant::now();
        let x = pool.get_client(&b).unwrap();
        ctl.push(t.elapsed());
        assert!(Arc::ptr_eq(&x, &cb));
    }
    println!("control: get_client(B) with nothing else running: {ctl:?}");
    match mode {
        "closed" => {
            ca.close();
            println!("A: user close(); reached DISCONNECTED={}", wait_state(&ca, ConnectionState::DISCONNECTED, Duration::from_secs(5)));
        }
        "failed" => {
            // Shorten only the auto-reconnect phase so the client reaches FAILED
            // in about a second instead of ~31 s; restore the staged default
            // (conservative) policy before the pool's get_client runs.
            ca.set_reconnect_policy(&ReconnectPolicy {
                auto_reconnect: true,
                max_retries: 1,
                initial_delay_ms: 200,
                max_delay_ms: 200,
                backoff_multiplier: 1.0,
                jitter_enabled: false,
            });
        }
        _ => {}
    }
    if mode != "control" {
        // Take server A down.
        let server_a = fx.servers.remove(0);
        drop(server_a);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match std::net::TcpStream::connect_timeout(&a.parse().unwrap(), Duration::from_millis(200)) {
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => break,
                _ => {}
            }
            assert!(Instant::now() < deadline, "A still accepts");
            std::thread::sleep(Duration::from_millis(20));
        }
        println!("A: port now refuses connections");
    }
    if mode == "failed" {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !(ca.connection_state() == ConnectionState::FAILED && !ca.is_reconnecting()) {
            if Instant::now() > deadline {
                println!("A: did not reach FAILED; state={} reconnecting={}", state(&ca), ca.is_reconnecting());
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        ca.set_reconnect_policy(&ReconnectPolicy::conservative());
        println!("A: state={} reconnecting={} (default policy restored)", state(&ca), ca.is_reconnecting());
    }
    println!("A: state before get_client(A) = {}", state(&ca));
    let t0 = Instant::now();
    std::thread::scope(|s| {
        let pool_ref = &pool;
        let a_ref = &a;
        let h = s.spawn(move || {
            let st = t0.elapsed();
            let r = pool_ref.get_client(a_ref);
            (st, t0.elapsed(), r.is_some())
        });
        std::thread::sleep(Duration::from_millis(300));
        let bs = t0.elapsed();
        let t = Instant::now();
        let rb = pool.get_client(&b);
        let db = t.elapsed();
        let be = t0.elapsed();
        println!(
            "get_client(B) [healthy address] started at {:?}, returned at {:?}, took {:?}, same_client={}",
            bs,
            be,
            db,
            rb.as_ref().map(|x| Arc::ptr_eq(x, &cb)).unwrap_or(false)
        );
        let (as_, ae, ok) = h.join().unwrap();
        println!("get_client(A) [down address] started at {as_:?}, returned at {ae:?}, took {:?}, got_client={ok}", ae - as_);
    });
    let t = Instant::now();
    let _ = pool.get_client(&b);
    println!("get_client(B) afterwards: {:?}", t.elapsed());
    done();
    drop((pool, fx));
}

// ---------------------------------------------------------------- claim 4
fn populate3(pool: &ClientPool, addr: &str) -> Vec<Arc<Client>> {
    drop(pool.get_client(addr).expect("populate"));
    let v: Vec<Arc<Client>> = (0..3).map(|_| pool.get_client(addr).unwrap()).collect();
    for i in 0..3 {
        for j in 0..i {
            assert!(!Arc::ptr_eq(&v[i], &v[j]));
        }
    }
    v
}

fn idx_of(v: &[Arc<Client>], c: &Arc<Client>) -> usize {
    v.iter().position(|x| Arc::ptr_eq(x, c)).expect("known client")
}

fn hist(pool: &ClientPool, addr: &str, v: &[Arc<Client>], n: usize) -> BTreeMap<usize, usize> {
    let mut h = BTreeMap::new();
    for _ in 0..n {
        let c = pool.get_client(addr).unwrap();
        *h.entry(idx_of(v, &c)).or_insert(0) += 1;
    }
    h
}

fn timed_fast_with_sample(c: &Client) -> u64 {
    let t = Instant::now();
    assert_eq!(one(c, FAST), 0);
    let us = t.elapsed().as_micros() as u64;
    // What srpc-book.md:2716 calls the explicit instrumentation entry point.
    c.metrics().record_request_completed_with_latency(us);
    us
}

fn s4(_args: &[String]) {
    let fx = Fx::new(1);
    let addr = fx.addrs[0].clone();
    // Part a: double counting on one client.
    {
        let pool = ClientPool::new(None, PoolConfig::defaults());
        let c = pool.get_client(&addr).unwrap();
        let mut lat = Vec::new();
        for _ in 0..10 {
            lat.push(timed_fast_with_sample(&c));
        }
        let true_avg = lat.iter().sum::<u64>() / lat.len() as u64;
        println!("a1: after 10 FAST replies, each followed by record_request_completed_with_latency: {}", metrics(&c));
        println!("a1: measured true average latency = {true_avg} us; min={} max={}", c.metrics().min_latency_us(), c.metrics().max_latency_us());
        let held = send_held(&c, 5);
        fx.wait_held(5);
        println!("a2: after 5 HOLD requests (5 truly outstanding): {}", metrics(&c));
        for _ in 0..5 {
            timed_fast_with_sample(&c);
        }
        println!("a3: after 5 more sampled FAST replies (5 HOLD still outstanding): {}", metrics(&c));
        println!("a3: server still holds {} requests; held futures ready? {:?}", fx.held_len(), settle(&held, Duration::from_millis(10)));
        // Health effect: 16 more outstanding requests.
        let more = send_held(&c, 16);
        fx.wait_held(21);
        println!(
            "a4: with 21 outstanding requests: {} -> pool healthy_count={}",
            metrics(&c),
            pool.get_healthy_client_count(&addr)
        );
        let c2 = pool.get_client(&addr).unwrap();
        println!("a4: get_client same_client={} (without the samples this traffic is 15 completed / 36 sent = 41%; twin: s1 15 21 0)", Arc::ptr_eq(&c, &c2));
        fx.release_held();
        let _ = settle(&held, Duration::from_secs(3));
        let _ = settle(&more, Duration::from_secs(3));
        drop(pool);
    }
    // Part b: LEAST_LATENCY selection.
    {
        let pool = ClientPool::new(
            None,
            PoolConfig {
                min_connections: 3,
                max_connections: 3,
                load_balancing: LoadBalancingStrategy::ROUND_ROBIN,
                ..PoolConfig::defaults()
            },
        );
        let v = populate3(&pool, &addr);
        let rr = hist(&pool, &addr, &v, 30);
        println!("b0: ROUND_ROBIN, 30 get_client calls -> client index histogram {rr:?}");
        let mut cfg = pool.pool_config();
        cfg.load_balancing = LoadBalancingStrategy::LEAST_LATENCY;
        pool.set_pool_config(cfg);
        // v[i] is cache index i: the first get_client populates without
        // advancing the round-robin counter, which then yields 0, 1, 2.
        let h1 = hist(&pool, &addr, &v, 30);
        println!("b1: LEAST_LATENCY, no completions anywhere -> {h1:?}");
        assert_eq!(one(&v[2], FAST), 0);
        println!("b2: one ordinary FAST completion on client 2 -> {}", metrics(&v[2]));
        let h2 = hist(&pool, &addr, &v, 30);
        println!("b2: LEAST_LATENCY -> {h2:?}");
        for i in 0..2 {
            for _ in 0..3 {
                assert_eq!(one(&v[i], FAST), 0);
            }
        }
        for i in 0..3 {
            println!("b3: client {i} (ordinary completions only): {}", metrics(&v[i]));
        }
        let h3 = hist(&pool, &addr, &v, 30);
        println!("b3: LEAST_LATENCY, every client has ordinary completions -> {h3:?}");
        for i in 0..2 {
            for _ in 0..3 {
                timed_fast_with_sample(&v[i]);
            }
        }
        for i in 0..3 {
            println!("b4: client {i}: {} min_latency_us={}", metrics(&v[i]), v[i].metrics().min_latency_us());
        }
        let h4 = hist(&pool, &addr, &v, 30);
        println!("b4: LEAST_LATENCY, clients 0,1 sampled, client 2 unsampled -> {h4:?}");
        for _ in 0..3 {
            timed_fast_with_sample(&v[2]);
        }
        for i in 0..3 {
            println!("b5: client {i}: {}", metrics(&v[i]));
        }
        let h5 = hist(&pool, &addr, &v, 30);
        println!("b5: LEAST_LATENCY with every client sampled -> {h5:?}");
        done();
        drop((v, pool));
    }
    drop(fx);
}

// LEAST_LATENCY ordering check: completions on clients 1 (one) and 2 (five),
// none on 0, no samples anywhere.
fn s4b(_args: &[String]) {
    let fx = Fx::new(1);
    let addr = fx.addrs[0].clone();
    let pool = ClientPool::new(
        None,
        PoolConfig {
            min_connections: 3,
            max_connections: 3,
            load_balancing: LoadBalancingStrategy::ROUND_ROBIN,
            ..PoolConfig::defaults()
        },
    );
    let v = populate3(&pool, &addr);
    let mut cfg = pool.pool_config();
    cfg.load_balancing = LoadBalancingStrategy::LEAST_LATENCY;
    pool.set_pool_config(cfg);
    assert_eq!(one(&v[1], FAST), 0);
    for _ in 0..5 {
        assert_eq!(one(&v[2], FAST), 0);
    }
    for i in 0..3 {
        println!("client {i}: {}", metrics(&v[i]));
    }
    println!("LEAST_LATENCY -> {:?}", hist(&pool, &addr, &v, 30));
    done();
    drop((v, pool, fx));
}

// ---------------------------------------------------------------- claim 5
fn s5a(_args: &[String]) {
    let fx = Fx::new(1);
    let addr = fx.addrs[0].clone();
    let pool = ClientPool::new(
        None,
        PoolConfig {
            min_connections: 3,
            max_connections: 3,
            load_balancing: LoadBalancingStrategy::ROUND_ROBIN,
            ..PoolConfig::defaults()
        },
    );
    println!("idle_timeout_ms={}", pool.pool_config().idle_timeout_ms);
    let v = populate3(&pool, &addr);
    for c in &v {
        assert_eq!(one(c, FAST), 0);
    }
    let mut held = Vec::new();
    for c in &v {
        held.extend(send_held(c, 2));
    }
    fx.wait_held(6);
    let mono = clientconn_monotonic_ms_now();
    let epoch = epoch_ms();
    println!("now: monotonic_ms={mono} epoch_ms={epoch}");
    for (i, c) in v.iter().enumerate() {
        println!(
            "client {i}: in_flight={} is_idle(300000, monotonic)={} is_idle(300000, epoch)={}",
            c.metrics().in_flight_requests(),
            c.is_idle(300000, mono),
            c.is_idle(300000, epoch)
        );
    }
    println!("with min_connections=3 (the populated count): close_idle_clients(addr, epoch now) closed {}", pool.close_idle_clients(&addr, epoch_ms()));
    let mut cfg = pool.pool_config();
    cfg.min_connections = 1;
    pool.set_pool_config(cfg);
    println!("min_connections lowered to 1");
    println!("close_idle_clients(addr, monotonic now) closed {}", pool.close_idle_clients(&addr, clientconn_monotonic_ms_now()));
    println!("close_all_idle(monotonic now) closed {}", pool.close_all_idle(clientconn_monotonic_ms_now()));
    println!("close_idle_clients(addr, epoch now) closed {}", pool.close_idle_clients(&addr, epoch_ms()));
    for (i, c) in v.iter().enumerate() {
        println!("client {i}: state={} connected={}", state(c), c.connected());
    }
    for (i, c) in v.iter().enumerate() {
        println!("client {i} held futures within 3 s: {:?}", settle(&held[2 * i..2 * i + 2], Duration::from_secs(3)));
        let _ = c;
    }
    println!("total_client_count={}", pool.total_client_count());
    done();
    drop((v, pool, fx));
}

// Direct Client::is_idle with a timestamp older than the last activity.
fn s5b(_args: &[String]) {
    let fx = Fx::new(1);
    let addr = fx.addrs[0].clone();
    let pool = ClientPool::new(None, PoolConfig::defaults());
    let c = pool.get_client(&addr).unwrap();
    let before = clientconn_monotonic_ms_now();
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(one(&c, FAST), 0);
    println!("sampled now_ms={before} 20 ms before a request; now={} ", clientconn_monotonic_ms_now());
    println!("overflow-checks build: {}", cfg!(debug_assertions));
    let r = catch_unwind(AssertUnwindSafe(|| c.is_idle(300000, before)));
    match &r {
        Ok(v) => println!("Client::is_idle(300000, earlier_now) returned {v} (client connected={}, just active)", c.connected()),
        Err(e) => println!("Client::is_idle(300000, earlier_now) PANICKED: {}", panic_text(e)),
    }
    let r0 = catch_unwind(AssertUnwindSafe(|| c.is_idle(300000, 0)));
    match &r0 {
        Ok(v) => println!("Client::is_idle(300000, 0) returned {v}"),
        Err(e) => println!("Client::is_idle(300000, 0) PANICKED: {}", panic_text(e)),
    }
    done();
    drop((c, pool, fx));
}

// Pool sweep with a timestamp older than the last activity: panic inside
// the state_ lock (debug) or closing busy clients (release).
fn s5c(_args: &[String]) {
    let fx = Fx::new(1);
    let addr = fx.addrs[0].clone();
    let pool = ClientPool::new(
        None,
        PoolConfig {
            min_connections: 3,
            max_connections: 3,
            load_balancing: LoadBalancingStrategy::ROUND_ROBIN,
            ..PoolConfig::defaults()
        },
    );
    let v = populate3(&pool, &addr);
    let before = clientconn_monotonic_ms_now();
    std::thread::sleep(Duration::from_millis(20));
    for c in &v {
        assert_eq!(one(c, FAST), 0);
    }
    let mut held = Vec::new();
    for c in &v {
        held.extend(send_held(c, 2));
    }
    fx.wait_held(6);
    let mut cfg = pool.pool_config();
    cfg.min_connections = 1;
    pool.set_pool_config(cfg);
    println!("overflow-checks build: {}", cfg!(debug_assertions));
    let r1 = catch_unwind(AssertUnwindSafe(|| pool.close_idle_clients(&addr, before)));
    match &r1 {
        Ok(n) => println!("close_idle_clients(addr, earlier_now) closed {n}"),
        Err(e) => println!("close_idle_clients(addr, earlier_now) PANICKED: {}", panic_text(e)),
    }
    for (i, c) in v.iter().enumerate() {
        println!("client {i}: state={} connected={}", state(c), c.connected());
    }
    for i in 0..3 {
        println!("client {i} held futures within 2 s: {:?}", settle(&held[2 * i..2 * i + 2], Duration::from_secs(2)));
    }
    let r2 = catch_unwind(AssertUnwindSafe(|| pool.get_client(&addr).is_some()));
    match &r2 {
        Ok(v) => println!("later get_client -> Some={v}"),
        Err(e) => println!("later get_client PANICKED: {}", panic_text(e)),
    }
    let r3 = catch_unwind(AssertUnwindSafe(|| pool.total_client_count()));
    match &r3 {
        Ok(v) => println!("later total_client_count -> {v}"),
        Err(e) => println!("later total_client_count PANICKED: {}", panic_text(e)),
    }
    println!("dropping clients, then the pool");
    drop(held);
    drop(v);
    let r4 = catch_unwind(AssertUnwindSafe(move || drop(pool)));
    match &r4 {
        Ok(_) => println!("ClientPool drop OK"),
        Err(e) => println!("ClientPool drop PANICKED: {}", panic_text(e)),
    }
    done();
    drop(fx);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let rest = &args[2..];
    match args[1].as_str() {
        "s1" => s1(rest),
        "s2" => s2(rest),
        "s3" => s3(rest),
        "s4" => s4(rest),
        "s4b" => s4b(rest),
        "s5a" => s5a(rest),
        "s5b" => s5b(rest),
        "s5c" => s5c(rest),
        other => panic!("unknown scenario {other}"),
    }
    std::process::exit(0);
}
