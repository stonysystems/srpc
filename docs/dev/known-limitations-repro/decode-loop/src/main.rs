// Reproduction harness for audit findings imp-serialization/F2, imp-cpp-surface/F1,
// imp-serialization/F3 and imp-cpp-surface/F3 against SRPC f1d3cae.
//
// Every case runs in a CHILD process (this binary re-executed with arguments).
// The parent enforces a wall-clock deadline and an RSS watchdog (VmRSS polled
// from /proc every 2 ms, SIGKILL above RSS_LIMIT) and reports exit status/signal.
#![allow(unsafe_code)]

use srpc::basetypes::v64;
use srpc::serializable::{
    make_sink_proxy_buffer, make_source_proxy_buffer, serialize_bytes, BinaryReadArchive,
    BinaryWriteArchive, BufferSink, BufferSource, Deserialize, Deserialize_, Serialize,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{Read, Write};
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

const RSS_LIMIT_KB: u64 = 768 * 1024; // watchdog: kill a child above 768 MiB resident

// ---------------------------------------------------------------- encoding helpers

fn encode(write: impl FnOnce(&mut BinaryWriteArchive)) -> Vec<u8> {
    let mut sink = BufferSink { bytes: Vec::new() };
    {
        let mut archive = BinaryWriteArchive { sink_: unsafe { make_sink_proxy_buffer(&raw mut sink) } };
        write(&mut archive);
    }
    sink.bytes
}

/// v64 count, then the 1-byte string 0xFF (length v64(1) + byte 0xFF), then a
/// 4-byte i32 (for a map this is where the first value would sit) as a sentinel.
fn hostile_payload(count: i64) -> Vec<u8> {
    encode(|ar| {
        Serialize::serialize(&v64::new(count), ar);
        unsafe { serialize_bytes([0xFFu8].as_ptr(), 1, ar) };
        Serialize::serialize(&0x0000_0007i32, ar);
    })
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
}

struct Decoded {
    failed: bool,
    error: i32,
    remaining: usize,
    elapsed: Duration,
}

fn decode_into<T: Deserialize + ?Sized>(bytes: &[u8], value: &mut T) -> Decoded {
    let mut source = BufferSource::new(bytes.as_ptr(), bytes.len());
    let (failed, error, elapsed) = {
        let mut ar = BinaryReadArchive::new(unsafe { make_source_proxy_buffer(&raw mut source) });
        let t0 = Instant::now();
        Deserialize_::deserialize(value, &mut ar);
        let elapsed = t0.elapsed();
        (ar.failed(), ar.error() as i32, elapsed)
    };
    Decoded { failed, error, remaining: source.remaining(), elapsed }
}

// An element type whose Default::default() counts calls: the container decode
// loops construct exactly one default key/element per iteration, so this
// counts loop iterations directly, independent of timing.
static DEFAULTS: AtomicU64 = AtomicU64::new(0);
#[derive(PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
struct Counted(String);
impl Default for Counted {
    fn default() -> Self {
        DEFAULTS.fetch_add(1, Ordering::Relaxed);
        Counted(String::new())
    }
}
impl Deserialize for Counted {
    fn deserialize(&mut self, ar: &mut BinaryReadArchive) {
        Deserialize::deserialize(&mut self.0, ar)
    }
}

fn parse_count(spec: &str) -> i64 {
    if let Some(e) = spec.strip_prefix("2^") {
        1i64 << e.parse::<u32>().unwrap()
    } else if let Some(e) = spec.strip_prefix("-2^") {
        -(1i64 << e.parse::<u32>().unwrap())
    } else {
        spec.parse::<i64>().unwrap()
    }
}

// ---------------------------------------------------------------- part 1 children

fn p1_child(kind: &str, spec: &str) {
    let count = parse_count(spec);
    let bytes = hostile_payload(count);
    let line = |d: &Decoded, len: usize, extra: String| {
        println!(
            "P1 kind={kind} count={spec}({count}) input_bytes={} input=[{}] elapsed_ms={:.1} ns_per_count={:.2} failed={} error={} container_len={len} source_remaining={}{extra}",
            bytes.len(), hex(&bytes), d.elapsed.as_secs_f64() * 1e3,
            d.elapsed.as_nanos() as f64 / count as f64, d.failed, d.error, d.remaining
        );
    };
    match kind {
        "btreeset" => { let mut c = BTreeSet::<String>::new(); let d = decode_into(&bytes, &mut c); line(&d, c.len(), format!(" contents={:?}", c.iter().take(3).collect::<Vec<_>>())); }
        "hashset" => { let mut c = HashSet::<String>::new(); let d = decode_into(&bytes, &mut c); line(&d, c.len(), format!(" contents={:?}", c.iter().take(3).collect::<Vec<_>>())); }
        "btreemap" => { let mut c = BTreeMap::<String, i32>::new(); let d = decode_into(&bytes, &mut c); line(&d, c.len(), format!(" contents={:?}", c.iter().take(3).collect::<Vec<_>>())); }
        "hashmap" => { let mut c = HashMap::<String, i32>::new(); let d = decode_into(&bytes, &mut c); line(&d, c.len(), format!(" contents={:?}", c.iter().take(3).collect::<Vec<_>>())); }
        // Same failure path through deserialize_counted (Vec<T>): grows to `count` elements.
        "vecstring" => { let mut c = Vec::<String>::new(); let d = decode_into(&bytes, &mut c); line(&d, c.len(), format!(" all_empty={}", c.iter().all(|s| s.is_empty()))); }
        // Iteration counters (Default::default() calls per container).
        "counted_btreeset" => { let mut c = BTreeSet::<Counted>::new(); DEFAULTS.store(0, Ordering::Relaxed); let d = decode_into(&bytes, &mut c); line(&d, c.len(), format!(" default_calls={}", DEFAULTS.load(Ordering::Relaxed))); }
        "counted_hashset" => { let mut c = HashSet::<Counted>::new(); DEFAULTS.store(0, Ordering::Relaxed); let d = decode_into(&bytes, &mut c); line(&d, c.len(), format!(" default_calls={}", DEFAULTS.load(Ordering::Relaxed))); }
        "counted_btreemap" => { let mut c = BTreeMap::<Counted, i32>::new(); DEFAULTS.store(0, Ordering::Relaxed); let d = decode_into(&bytes, &mut c); line(&d, c.len(), format!(" default_key_calls={}", DEFAULTS.load(Ordering::Relaxed))); }
        "counted_hashmap" => { let mut c = HashMap::<Counted, i32>::new(); DEFAULTS.store(0, Ordering::Relaxed); let d = decode_into(&bytes, &mut c); line(&d, c.len(), format!(" default_key_calls={}", DEFAULTS.load(Ordering::Relaxed))); }
        _ => panic!("unknown kind {kind}"),
    }
}

/// Control A: a well-formed 3-element payload decodes with failed()=false.
/// Control B: count 2^24 whose first element is a VALID 1-byte string, then EOF:
/// without the failure gate the loop cannot spin -- the next element read hits
/// truncation (verify_at -> panic) immediately.
fn p1_control(kind: &str) {
    match kind {
        "wellformed" => {
            let set_bytes = encode(|ar| {
                Serialize::serialize(&v64::new(3), ar);
                for s in ["a", "b", "c"] { Serialize::serialize(&String::from(s), ar); }
            });
            let map_bytes = encode(|ar| {
                Serialize::serialize(&v64::new(3), ar);
                for (k, v) in [("a", 1i32), ("b", 2), ("c", 3)] { Serialize::serialize(&String::from(k), ar); Serialize::serialize(&v, ar); }
            });
            let mut s1 = BTreeSet::<String>::new(); let d = decode_into(&set_bytes, &mut s1);
            println!("CTL wellformed btreeset input_bytes={} failed={} len={} remaining={} contents={:?}", set_bytes.len(), d.failed, s1.len(), d.remaining, s1);
            let mut s2 = HashSet::<String>::new(); let d = decode_into(&set_bytes, &mut s2);
            println!("CTL wellformed hashset input_bytes={} failed={} len={} remaining={}", set_bytes.len(), d.failed, s2.len(), d.remaining);
            let mut m1 = BTreeMap::<String, i32>::new(); let d = decode_into(&map_bytes, &mut m1);
            println!("CTL wellformed btreemap input_bytes={} failed={} len={} remaining={} contents={:?}", map_bytes.len(), d.failed, m1.len(), d.remaining, m1);
            let mut m2 = HashMap::<String, i32>::new(); let d = decode_into(&map_bytes, &mut m2);
            println!("CTL wellformed hashmap input_bytes={} failed={} len={} remaining={}", map_bytes.len(), d.failed, m2.len(), d.remaining);
        }
        "valid_then_eof" => {
            let bytes = encode(|ar| {
                Serialize::serialize(&v64::new(1 << 24), ar);
                Serialize::serialize(&String::from("a"), ar);
            });
            eprintln!("CTL valid_then_eof btreeset input=[{}] decoding...", hex(&bytes));
            let mut s = BTreeSet::<String>::new();
            let t0 = Instant::now();
            let d = decode_into(&bytes, &mut s);
            println!("CTL valid_then_eof RETURNED after {:?} failed={} len={}", t0.elapsed(), d.failed, s.len());
        }
        _ => panic!("unknown control {kind}"),
    }
}

// ---------------------------------------------------------------- part 2 children

fn p2_child(kind: &str, spec: &str) {
    let count = parse_count(spec);
    let bytes = match kind {
        // length prefix, then only 3 real bytes
        "string" | "vecu8" => encode(|ar| {
            Serialize::serialize(&v64::new(count), ar);
            unsafe { ar.write_bytes(b"abc".as_ptr(), 3) };
        }),
        // count, then EOF
        "vecstring_eof" => encode(|ar| Serialize::serialize(&v64::new(count), ar)),
        // count, then the invalid 1-byte string (the F2 frame shape)
        "vecstring_bad" => hostile_payload(count),
        _ => panic!("unknown kind {kind}"),
    };
    eprintln!("START kind={kind} count={spec}({count}) as_usize={} input_bytes={} input=[{}]", count as usize, bytes.len(), hex(&bytes));
    let _ = std::io::stderr().flush();
    let t0 = Instant::now();
    match kind {
        "string" => { let mut s = String::new(); let d = decode_into(&bytes, &mut s); eprintln!("DONE after {:?} failed={} len={}", t0.elapsed(), d.failed, s.len()); }
        "vecu8" => { let mut v = Vec::<u8>::new(); let d = decode_into(&bytes, &mut v); eprintln!("DONE after {:?} failed={} len={}", t0.elapsed(), d.failed, v.len()); }
        _ => { let mut v = Vec::<String>::new(); let d = decode_into(&bytes, &mut v); eprintln!("DONE after {:?} failed={} len={} cap={}", t0.elapsed(), d.failed, v.len(), v.capacity()); }
    }
}

// ---------------------------------------------------------------- part 3 child

mod p3 {
    use super::*;
    use srpc::client::{deserialize_from, Client, FutureAttr};
    use srpc::reactor::PollThread;
    use srpc::server::{reject_malformed_request, Request, Server, ServerReplyFn, Service, WeakServerConnection};
    use std::ffi::CString;
    use std::sync::mpsc;
    use std::sync::Arc;

    pub const PING: i32 = 0x00E0_0071;
    pub const EVIL_FAST: i32 = 0x00E0_0072;
    pub const EVIL_FIBER: i32 = 0x00E0_0073;
    pub const VEC_FAST: i32 = 0x00E0_0074;
    pub const VEC_FIBER: i32 = 0x00E0_0075;

    pub enum Ev {
        PingHandled(Instant, i64, std::thread::ThreadId),
        EvilStart(Instant, bool, std::thread::ThreadId),
        EvilEnd(Instant, bool, usize, usize),
    }

    struct Svc { ev: mpsc::Sender<Ev> }

    impl Service for Svc {
        fn __reg_to__(&mut self, server: &mut Server, index: usize) -> i32 {
            let r = server.reg_fast_rpc(PING, index); if r != 0 { return r; }
            let r = server.reg_fast_rpc(EVIL_FAST, index); if r != 0 { return r; }
            let r = server.reg_rpc(EVIL_FIBER, index); if r != 0 { return r; }
            let r = server.reg_fast_rpc(VEC_FAST, index); if r != 0 { return r; }
            server.reg_rpc(VEC_FIBER, index)
        }
        fn __dispatch__(&self, rpc_id: i32, mut request: Box<Request>, connection: WeakServerConnection) {
            let mut ar = BinaryReadArchive::new(unsafe { make_source_proxy_buffer(&raw mut request.src) });
            if rpc_id == PING {
                let mut v = 0i64;
                Deserialize_::deserialize(&mut v, &mut ar);
                let _ = self.ev.send(Ev::PingHandled(Instant::now(), v, std::thread::current().id()));
                let conn = connection.upgrade().expect("live");
                let writer: ServerReplyFn = Some(Box::new(move |a: &mut BinaryWriteArchive| Serialize::serialize(&(v + 1), a)));
                conn.reply(&request, 0, writer);
                return;
            }
            if rpc_id == VEC_FAST || rpc_id == VEC_FIBER {
                // F3: Vec<String> argument with a negative/huge count.
                eprintln!("SERVER handler rpc={rpc_id:#x} in_fiber={} decoding Vec<String>...", srpc::fiber::this_fiber::in_fiber_context());
                let mut v = Vec::<String>::new();
                Deserialize_::deserialize(&mut v, &mut ar);
                eprintln!("SERVER handler returned from decode: failed={} len={}", ar.failed(), v.len());
                reject_malformed_request(&request, &connection);
                return;
            }
            // EVIL_FAST / EVIL_FIBER: what a generated wrapper does -- decode the
            // argument, then reject a failed archive with EINVAL.
            let _ = self.ev.send(Ev::EvilStart(Instant::now(), srpc::fiber::this_fiber::in_fiber_context(), std::thread::current().id()));
            let mut set = BTreeSet::<String>::new();
            Deserialize_::deserialize(&mut set, &mut ar);
            let failed = ar.failed();
            drop(ar);
            let _ = self.ev.send(Ev::EvilEnd(Instant::now(), failed, set.len(), request.src.remaining()));
            if failed {
                reject_malformed_request(&request, &connection);
            } else {
                let conn = connection.upgrade().expect("live");
                let n = set.len() as i64;
                let writer: ServerReplyFn = Some(Box::new(move |a: &mut BinaryWriteArchive| Serialize::serialize(&n, a)));
                conn.reply(&request, 0, writer);
            }
        }
    }

    fn wait_ready(f: &srpc::client::Future, deadline: Duration) -> Option<Duration> {
        let t0 = Instant::now();
        while t0.elapsed() < deadline {
            if f.ready() { return Some(t0.elapsed()); }
            std::thread::sleep(Duration::from_micros(200));
        }
        None
    }

    fn ping(client: &Client, v: i64, deadline: Duration) -> (Option<Duration>, Arc<srpc::client::Future>) {
        let f = client.request(PING, &FutureAttr::default(), |ar| Serialize::serialize(&v, ar)).expect("ping request");
        let lat = wait_ready(&f, deadline);
        (lat, f)
    }

    pub fn run_vec(mode: &str, spec: &str) {
        let count = parse_count(spec);
        let server_poll = PollThread::create();
        let poll_a = PollThread::create();
        let (tx, _rx) = mpsc::channel::<Ev>();
        let mut server = Server::new(Some(server_poll.clone()));
        server.reg_service(Box::new(Svc { ev: tx }));
        assert_eq!(unsafe { server.start(c"127.0.0.1:0".as_ptr()) }, 0);
        let addr = CString::new(format!("127.0.0.1:{}", server.get_bound_port())).unwrap();
        let a = Client::create(poll_a.clone());
        assert_eq!(a.connect(addr.as_ptr(), true), 0);
        let (la, _) = ping(&a, 1, Duration::from_secs(5));
        eprintln!("CLIENT warm ping latency={la:?}");
        let rpc = if mode == "vecfiber" { VEC_FIBER } else { VEC_FAST };
        let f = a.request(rpc, &FutureAttr::default(), |ar| {
            let body = encode(|w| Serialize::serialize(&v64::new(count), w));
            eprintln!("CLIENT sending rpc={rpc:#x} argument=[{}] (count={spec})", hex(&body));
            unsafe { ar.write_bytes(body.as_ptr(), body.len()) };
        }).expect("request");
        let r = wait_ready(&f, Duration::from_secs(10));
        eprintln!("CLIENT reply ready={r:?} error_code={}", if f.ready() { f.get_error_code() } else { -1 });
        std::process::exit(0);
    }

    pub fn run(mode: &str, spec: &str) {
        let count = parse_count(spec);
        let (tx, rx) = mpsc::channel::<Ev>();
        let server_poll = PollThread::create();
        let poll_a = PollThread::create();
        let poll_b = PollThread::create();
        let mut server = Server::new(Some(server_poll.clone()));
        server.reg_service(Box::new(Svc { ev: tx }));
        assert_eq!(unsafe { server.start(c"127.0.0.1:0".as_ptr()) }, 0);
        let addr = CString::new(format!("127.0.0.1:{}", server.get_bound_port())).unwrap();
        let a = Client::create(poll_a.clone());
        assert_eq!(a.connect(addr.as_ptr(), true), 0);
        let b = Client::create(poll_b.clone());
        assert_eq!(b.connect(addr.as_ptr(), true), 0);

        // Warm both connections, and take a baseline ping latency on connection B.
        let (la, _) = ping(&a, 1, Duration::from_secs(5));
        let mut base = Vec::new();
        for i in 0..5 { let (lb, _) = ping(&b, 10 + i, Duration::from_secs(5)); base.push(lb); }
        println!("P3 mode={mode} warm: A ping latency={la:?}; B baseline ping latencies={base:?}");
        while rx.try_recv().is_ok() {}

        let rpc = if mode == "fiber" { EVIL_FIBER } else { EVIL_FAST };
        let mut arg_bytes = 0usize;
        let t_send = Instant::now();
        let evil = a.request(rpc, &FutureAttr::default(), |ar| {
            let body = if mode == "control" {
                encode(|w| { Serialize::serialize(&v64::new(3), w); for s in ["x", "y", "z"] { Serialize::serialize(&String::from(s), w); } })
            } else {
                encode(|w| { Serialize::serialize(&v64::new(count), w); unsafe { serialize_bytes([0xFFu8].as_ptr(), 1, w) }; })
            };
            arg_bytes = body.len();
            unsafe { ar.write_bytes(body.as_ptr(), body.len()) };
        }).expect("evil request");
        println!("P3 mode={mode} sent request rpc_id={rpc:#x} on connection A, argument bytes={arg_bytes} (count={spec})");

        let start = match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ev::EvilStart(t, in_fiber, tid)) => { println!("P3 handler started {:?} after send, in_fiber={in_fiber}, server thread={tid:?}", t - t_send); t }
            _ => { println!("P3 handler did not start within 10s"); std::process::exit(3) }
        };
        // Now ask connection B (a different client, different client PollThread) for a ping.
        std::thread::sleep(Duration::from_millis(50));
        let t_ping = Instant::now();
        let fb = b.request(PING, &FutureAttr::default(), |ar| Serialize::serialize(&99i64, ar)).expect("ping");
        let ping_lat = wait_ready(&fb, Duration::from_secs(100));
        let mut evil_end = None;
        let mut ping_handled = None;
        let t_collect = Instant::now();
        while (evil_end.is_none() || ping_handled.is_none()) && t_collect.elapsed() < Duration::from_secs(100) {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(Ev::EvilEnd(t, f, len, rem)) => evil_end = Some((t, f, len, rem)),
                Ok(Ev::PingHandled(t, v, tid)) => ping_handled = Some((t, v, tid)),
                Ok(_) => {}
                Err(_) => {}
            }
        }
        let evil_lat = wait_ready(&evil, Duration::from_secs(100));
        match evil_end {
            Some((t, f, len, rem)) => println!("P3 handler decode took {:?} (server-side), ar.failed()={f}, set.len()={len}, request.src.remaining()={rem}", t - start),
            None => println!("P3 handler decode did not finish"),
        }
        match ping_handled {
            Some((t, v, tid)) => {
                let after_end = evil_end.map(|(e, _, _, _)| if t >= e { format!("+{:?} after decode end", t - e) } else { format!("{:?} BEFORE decode end", e - t) });
                println!("P3 B's ping (value {v}) handled {:?} after B sent it, on server thread {tid:?}; relative to evil decode end: {after_end:?}", t - t_ping)
            }
            None => println!("P3 B's ping never handled"),
        }
        println!("P3 B client-side ping latency={ping_lat:?} (error_code={})", if fb.ready() { fb.get_error_code() } else { -1 });
        println!("P3 evil reply ready {evil_lat:?} after handler measurement ended; total since send {:?}; error_code={}",
            t_send.elapsed(), if evil.ready() { evil.get_error_code() } else { -1 });
        if mode == "control" && evil.ready() { let mut n = 0i64; deserialize_from(evil.get_reply(), &mut n); println!("P3 control reply value={n}"); }
        let (after, _) = ping(&b, 1000, Duration::from_secs(5));
        println!("P3 B ping after the stall: latency={after:?}");
        drop(a); drop(b);
        poll_a.shutdown(); poll_b.shutdown();
        drop(server);
        server_poll.shutdown();
        println!("P3 mode={mode} done");
    }
}

// ---------------------------------------------------------------- parent

fn rss_kb(pid: u32) -> Option<(u64, u64)> {
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let get = |k: &str| s.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<u64>().ok());
    Some((get("VmRSS:")?, get("VmHWM:").unwrap_or(0)))
}

fn run_child(args: &[&str], deadline: Duration) {
    let exe = std::env::current_exe().unwrap();
    println!("==== child: {}", args.join(" "));
    let mut child = Command::new(exe).args(args).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let pid = child.id();
    let mut out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    let to = std::thread::spawn(move || { let mut s = String::new(); let _ = out.read_to_string(&mut s); s });
    let te = std::thread::spawn(move || { let mut s = String::new(); let _ = err.read_to_string(&mut s); s });
    let t0 = Instant::now();
    let mut peak = 0u64;
    let mut verdict = String::new();
    let status = loop {
        if let Some(st) = child.try_wait().unwrap() { break st; }
        if let Some((rss, hwm)) = rss_kb(pid) {
            peak = peak.max(hwm).max(rss);
            if rss > RSS_LIMIT_KB {
                verdict = format!("WATCHDOG: killed at VmRSS={} MiB after {:?}", rss / 1024, t0.elapsed());
                let _ = child.kill();
            }
        }
        if t0.elapsed() > deadline && verdict.is_empty() {
            verdict = format!("TIMEOUT: killed after {:?}", t0.elapsed());
            let _ = child.kill();
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    let elapsed = t0.elapsed();
    let so = to.join().unwrap();
    let se = te.join().unwrap();
    for l in so.lines() { println!("  out| {l}"); }
    // Keep stderr readable: the panic message lines and our own lines; drop backtrace frames.
    let mut shown = 0;
    for l in se.lines() {
        let keep = l.starts_with("SERVER") || l.starts_with("CLIENT") || l.starts_with("START") || l.starts_with("DONE") || l.starts_with("CTL") || l.contains("panicked")
            || l.contains("memory allocation") || l.contains("capacity overflow") || l.contains("verify failed")
            || l.contains("abort") || l.contains("note:") || l.starts_with("thread ");
        if keep && shown < 16 { println!("  err| {l}"); shown += 1; }
    }
    let total_err_lines = se.lines().count();
    println!(
        "  => exit code={:?} signal={:?} wall={:?} peak_rss_seen={} MiB {} (stderr lines={})",
        status.code(), status.signal(), elapsed, peak / 1024, verdict, total_err_lines
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let a: Vec<&str> = args.iter().skip(1).map(|s| s.as_str()).collect();
    match a.as_slice() {
        ["p1", kind, spec] => p1_child(kind, spec),
        ["p1ctl", kind] => p1_control(kind),
        ["p2", kind, spec] => p2_child(kind, spec),
        ["p3", mode, spec] if mode.starts_with("vec") => p3::run_vec(mode, spec),
        ["p3", mode, spec] => p3::run(mode, spec),
        ["run-p1", rest @ ..] => {
            let exps: Vec<&str> = if rest.is_empty() { vec!["2^20", "2^22", "2^24", "2^26"] } else { rest.to_vec() };
            run_child(&["p1ctl", "wellformed"], Duration::from_secs(30));
            run_child(&["p1ctl", "valid_then_eof"], Duration::from_secs(30));
            for kind in ["btreeset", "hashset", "btreemap", "hashmap"] {
                for e in &exps { run_child(&["p1", kind, e], Duration::from_secs(110)); }
            }
            for kind in ["counted_btreeset", "counted_hashset", "counted_btreemap", "counted_hashmap"] {
                run_child(&["p1", kind, "2^22"], Duration::from_secs(110));
            }
            for e in ["2^20", "2^22"] { run_child(&["p1", "vecstring", e], Duration::from_secs(110)); }
        }
        ["run-p2"] => {
            for kind in ["string", "vecu8", "vecstring_eof", "vecstring_bad"] {
                for spec in ["2^29", "2^31", "2^40", "2^62", "-1"] {
                    run_child(&["p2", kind, spec], Duration::from_secs(60));
                }
            }
        }
        ["run-p3vec"] => {
            for mode in ["vecfast", "vecfiber"] {
                for spec in ["-1", "2^62", "2^40"] { run_child(&["p3", mode, spec], Duration::from_secs(60)); }
            }
        }
        ["run-p3", spec] => {
            run_child(&["p3", "control", spec], Duration::from_secs(110));
            run_child(&["p3", "fast", spec], Duration::from_secs(110));
            run_child(&["p3", "fiber", spec], Duration::from_secs(110));
        }
        _ => {
            eprintln!("usage: run-p1 [exps..] | run-p2 | run-p3 <count> | p1 <kind> <count> | p2 <kind> <count> | p3 <mode> <count>");
            std::process::exit(2);
        }
    }
}
