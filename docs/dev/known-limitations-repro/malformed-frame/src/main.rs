// Empirical reproduction of the malformed-frame findings
// (gap-server/F1, imp-server/F1, imp-server/F2, r07/F1, r10/V2,
// imp-serialization/F1, r01/F2) against srpc at f1d3cae.
//
// One binary, several roles:
//   malformed drive                 -- the driver: runs every case below in
//                                      child processes and prints a report
//   malformed server                -- child: a real srpc Server on 127.0.0.1:0
//   malformed client <port>         -- child: a real srpc Client connected to
//                                      the driver's raw TcpListener
//   malformed inmem <case>          -- child: server + sender over the
//                                      in-memory channel
//   malformed archive               -- child: the BinaryReadArchive guard
//                                      in isolation (claim 3)
#![allow(unsafe_code)]

use std::ffi::CString;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::process::ExitStatusExt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use srpc::basetypes::{v32, v64};
use srpc::channel::{ChannelFrame, OnFrameCallback};
use srpc::client::{deserialize_from, Client, FutureAttr};
use srpc::inmemory_channel::{make_inmemory_factory_proxy, InMemoryFactory, InMemorySwitchboard};
use srpc::reactor::PollThread;
use srpc::serializable::{
    make_sink_proxy_buffer, make_source_proxy_buffer, BinaryReadArchive, BinaryWriteArchive,
    BufferSink, BufferSource, Deserialize, Serialize,
};
use srpc::server::{Request, Server, ServerReplyFn, Service, WeakServerConnection};

const FAST_I64: i32 = 0x00E0_7201; // reg_fast_rpc, book chapter 1 shape
const SLOW_I64: i32 = 0x00E0_7202; // reg_rpc (fiber), book chapter 9 shape
const FAST_STR: i32 = 0x00E0_7203; // reg_fast_rpc, String + failed() guard (positive control)

// ---------------------------------------------------------------- helpers

#[repr(C)]
struct RLimit {
    cur: u64,
    max: u64,
}
unsafe extern "C" {
    fn setrlimit(resource: i32, rlim: *const RLimit) -> i32;
}
fn no_core_dumps() {
    // RLIMIT_CORE = 4 on Linux; per-process only.
    let lim = RLimit { cur: 0, max: 0 };
    unsafe { setrlimit(4, &lim) };
}

fn encode(write: impl FnOnce(&mut BinaryWriteArchive)) -> Vec<u8> {
    let mut sink = BufferSink { bytes: Vec::new() };
    let mut archive = BinaryWriteArchive {
        sink_: unsafe { make_sink_proxy_buffer(&raw mut sink) },
    };
    write(&mut archive);
    drop(archive);
    sink.bytes
}

fn request_body(xid: i64, rpc_id: i32, args: impl FnOnce(&mut BinaryWriteArchive)) -> Vec<u8> {
    encode(|ar| {
        v64::new(xid).serialize(ar);
        rpc_id.serialize(ar);
        args(ar);
    })
}

// 4-byte native-endian header (bit 31 clear, bits 0-30 = size) + body.
fn frame(body: &[u8]) -> Vec<u8> {
    let mut v = (body.len() as u32).to_ne_bytes().to_vec();
    v.extend_from_slice(body);
    v
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
}

// Reply header decode for the driver: v64 xid | v32 error | v64 server id | payload.
fn decode_reply(body: &[u8]) -> String {
    let body = body.to_vec();
    let r = catch_unwind(AssertUnwindSafe(|| {
        let mut src = BufferSource::new(body.as_ptr(), body.len());
        let (xid, err, sid, payload) = {
            let mut ar = BinaryReadArchive::new(unsafe { make_source_proxy_buffer(&raw mut src) });
            let mut xid = v64::new(0);
            let mut err = v32::new(0);
            let mut sid = v64::new(0);
            Deserialize::deserialize(&mut xid, &mut ar);
            Deserialize::deserialize(&mut err, &mut ar);
            Deserialize::deserialize(&mut sid, &mut ar);
            (xid.get(), err.get(), sid.get(), ())
        };
        let _ = payload;
        let pos = src.pos_;
        let rest = &body[pos..];
        let payload_txt = if rest.len() == 8 {
            format!("i64 {}", i64::from_ne_bytes(rest.try_into().unwrap()))
        } else {
            format!("{} bytes [{}]", rest.len(), hex(rest))
        };
        format!("xid={xid} error={err} server_id={sid} payload={payload_txt}")
    }));
    match r {
        Ok(s) => s,
        Err(_) => format!("UNDECODABLE reply body [{}]", hex(&body)),
    }
}

enum ReadOutcome {
    Frame(Vec<u8>),
    Eof,
    Err(String),
    Timeout,
}

fn read_frame(s: &mut TcpStream, wait: Duration) -> ReadOutcome {
    s.set_read_timeout(Some(wait)).unwrap();
    let mut hdr = [0u8; 4];
    match s.read_exact(&mut hdr) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::UnexpectedEof => return ReadOutcome::Eof,
        Err(e) if e.kind() == ErrorKind::WouldBlock || e.kind() == ErrorKind::TimedOut => {
            return ReadOutcome::Timeout
        }
        Err(e) => return ReadOutcome::Err(format!("{e} ({:?})", e.kind())),
    }
    let word = u32::from_ne_bytes(hdr);
    let size = (word & 0x7FFF_FFFF) as usize;
    let mut body = vec![0u8; size];
    match s.read_exact(&mut body) {
        Ok(()) => ReadOutcome::Frame(body),
        Err(e) => ReadOutcome::Err(format!("short body: {e}")),
    }
}

fn describe(o: &ReadOutcome) -> String {
    match o {
        ReadOutcome::Frame(b) => format!("REPLY {}", decode_reply(b)),
        ReadOutcome::Eof => "EOF (peer closed)".into(),
        ReadOutcome::Err(e) => format!("ERROR {e}"),
        ReadOutcome::Timeout => "NO REPLY within the wait".into(),
    }
}

fn status_text(st: &ExitStatus) -> String {
    if let Some(sig) = st.signal() {
        let name = match sig {
            6 => "SIGABRT",
            9 => "SIGKILL",
            11 => "SIGSEGV",
            4 => "SIGILL",
            5 => "SIGTRAP",
            _ => "?",
        };
        format!("killed by signal {sig} ({name}){}", if st.core_dumped() { ", core dumped" } else { "" })
    } else {
        format!("exited with code {}", st.code().unwrap_or(-1))
    }
}

struct ChildRun {
    child: Child,
    stderr: Arc<Mutex<Vec<String>>>,
    err_thread: Option<JoinHandle<()>>,
    stdout_rx: mpsc::Receiver<String>,
    stdout: Arc<Mutex<Vec<String>>>,
    out_thread: Option<JoinHandle<()>>,
}

fn spawn_child(args: &[&str]) -> ChildRun {
    let exe = std::env::current_exe().unwrap();
    let mut child = Command::new(exe)
        .args(args)
        .env("RUST_BACKTRACE", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn child");
    let stderr = Arc::new(Mutex::new(Vec::new()));
    let sink = stderr.clone();
    let err = child.stderr.take().unwrap();
    let err_thread = std::thread::spawn(move || {
        for line in BufReader::new(err).lines() {
            match line {
                Ok(l) => sink.lock().unwrap().push(l),
                Err(_) => break,
            }
        }
    });
    let out = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let stdout = Arc::new(Mutex::new(Vec::new()));
    let out_sink = stdout.clone();
    let out_thread = std::thread::spawn(move || {
        for line in BufReader::new(out).lines() {
            match line {
                Ok(l) => {
                    out_sink.lock().unwrap().push(l.clone());
                    let _ = tx.send(l);
                }
                Err(_) => break,
            }
        }
    });
    ChildRun { child, stderr, err_thread: Some(err_thread), stdout_rx: rx, stdout, out_thread: Some(out_thread) }
}

fn wait_exit(child: &mut Child, wait: Duration) -> Option<ExitStatus> {
    let deadline = Instant::now() + wait;
    loop {
        if let Some(st) = child.try_wait().unwrap() {
            return Some(st);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn finish(mut run: ChildRun, status: Option<ExitStatus>) {
    let final_status = match status {
        Some(st) => status_text(&st),
        None => {
            let _ = run.child.kill();
            let st = run.child.wait().unwrap();
            format!("STILL RUNNING at end of case; driver killed it ({})", status_text(&st))
        }
    };
    if let Some(t) = run.err_thread.take() {
        let _ = t.join();
    }
    if let Some(t) = run.out_thread.take() {
        let _ = t.join();
    }
    println!("  child final status: {final_status}");
    let outl = run.stdout.lock().unwrap();
    let logs: Vec<&String> = outl.iter().filter(|l| !l.starts_with("PORT ")).collect();
    println!("  child stdout (srpc log sink) lines: {}", logs.len());
    for l in logs {
        println!("    $ {l}");
    }
    let lines = run.stderr.lock().unwrap();
    let markers: Vec<&String> = lines
        .iter()
        .filter(|l| {
            l.contains("panicked")
                || l.contains("verify failed")
                || l.contains("FATAL")
                || l.contains("aborting")
                || l.contains("cannot unwind")
                || l.contains("GUARD")
                || l.contains("[server]")
                || l.contains("[client]")
                || l.contains("[inmem]")
                || l.contains("[archive]")
                || l.contains("srpc::")
        })
        .collect();
    println!("  stderr marker lines ({} of {} total):", markers.len(), lines.len());
    for l in markers {
        println!("    | {l}");
    }
    let n = lines.len();
    let tail = &lines[n.saturating_sub(6)..];
    println!("  stderr last {} lines:", tail.len());
    for l in tail {
        println!("    > {l}");
    }
}

// ---------------------------------------------------------------- service

struct Probe;

impl Service for Probe {
    fn __reg_to__(&mut self, server: &mut Server, index: usize) -> i32 {
        let r = server.reg_fast_rpc(FAST_I64, index);
        if r != 0 {
            return r;
        }
        let r = server.reg_rpc(SLOW_I64, index);
        if r != 0 {
            return r;
        }
        server.reg_fast_rpc(FAST_STR, index)
    }

    fn __dispatch__(&self, rpc_id: i32, mut req: Box<Request>, connection: WeakServerConnection) {
        eprintln!(
            "[server] dispatch rpc_id={rpc_id:#x} xid={} thread={:?} in_fiber={}",
            req.xid,
            std::thread::current().name().unwrap_or("<unnamed>").to_string(),
            srpc::fiber::this_fiber::in_fiber_context()
        );
        if rpc_id == FAST_STR {
            let mut text = String::new();
            let malformed = {
                let mut reader = BinaryReadArchive::new(unsafe {
                    srpc::serializable::make_source_proxy_buffer(&raw mut req.src)
                });
                Deserialize::deserialize(&mut text, &mut reader);
                reader.failed()
            };
            eprintln!("[server] String decode returned, failed()={malformed}");
            if malformed {
                eprintln!("[server] GUARD FIRED: reject_malformed_request for rpc {rpc_id:#x}");
                srpc::server::reject_malformed_request(&req, &connection);
                return;
            }
            if let Some(c) = connection.upgrade() {
                let n = text.len() as i64;
                let w: ServerReplyFn = Some(Box::new(move |out: &mut BinaryWriteArchive| {
                    Serialize::serialize(&n, out);
                }));
                c.reply(&req, 0, w);
            }
            return;
        }
        // The book's chapter 1 (fast) / chapter 9 (reg_rpc) dispatch, verbatim in shape.
        let mut value = 0_i64;
        let malformed = {
            let mut reader = BinaryReadArchive::new(unsafe {
                srpc::serializable::make_source_proxy_buffer(&raw mut req.src)
            });
            Deserialize::deserialize(&mut value, &mut reader);
            reader.failed()
        };
        eprintln!("[server] i64 decode returned value={value} failed()={malformed}");
        if malformed {
            eprintln!("[server] GUARD FIRED: reject_malformed_request for rpc {rpc_id:#x}");
            srpc::server::reject_malformed_request(&req, &connection);
            return;
        }
        if let Some(c) = connection.upgrade() {
            let w: ServerReplyFn = Some(Box::new(move |out: &mut BinaryWriteArchive| {
                Serialize::serialize(&(value * 2), out);
            }));
            c.reply(&req, 0, w);
        }
    }
}

fn wellformed_fast(xid: i64) -> Vec<u8> {
    request_body(xid, FAST_I64, |ar| 21i64.serialize(ar))
}

fn invalid_utf8_string_args(ar: &mut BinaryWriteArchive) {
    // Encode "ab" so the length prefix is right, then the caller patches bytes.
    String::from("ab").serialize(ar);
}

// ---------------------------------------------------------------- child: server

fn child_server() {
    no_core_dumps();
    let poll = PollThread::create();
    let mut server = Server::new(Some(poll.clone()));
    server.reg_service(Box::new(Probe));
    let rc = unsafe { server.start(c"127.0.0.1:0".as_ptr()) };
    assert_eq!(rc, 0, "server start");
    println!("PORT {}", server.get_bound_port());
    std::io::stdout().flush().unwrap();
    eprintln!("[server] listening on 127.0.0.1:{} pid={}", server.get_bound_port(), std::process::id());
    std::thread::sleep(Duration::from_secs(60));
    eprintln!("[server] self-timeout after 60s, exiting 3");
    std::process::exit(3);
}

// ---------------------------------------------------------------- child: client

fn child_client(port: u16) {
    no_core_dumps();
    let poll = PollThread::create();
    let client = Client::create(poll.clone());
    let addr = CString::new(format!("127.0.0.1:{port}")).unwrap();
    let rc = client.connect(addr.as_ptr(), true);
    eprintln!("[client] connect rc={rc}");
    let fu = client
        .request(FAST_I64, &FutureAttr::default(), |ar| Serialize::serialize(&21_i64, ar))
        .expect("request accepted");
    eprintln!("[client] request sent, polling future");
    let deadline = Instant::now() + Duration::from_secs(6);
    while !fu.ready() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    if fu.ready() {
        let err = fu.get_error_code();
        let mut v = 0_i64;
        if err == 0 {
            deserialize_from(fu.get_reply(), &mut v);
        }
        eprintln!("[client] future ready: error={err} value={v}");
    } else {
        eprintln!("[client] future NOT ready after 6s");
    }
    eprintln!("[client] CLIENT PROCESS SURVIVED");
    std::process::exit(0);
}

// ---------------------------------------------------------------- child: in-memory

fn panic_text(p: &Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = p.downcast_ref::<String>() {
        s.clone()
    } else if let Some(s) = p.downcast_ref::<&str>() {
        s.to_string()
    } else {
        "<non-string payload>".into()
    }
}

fn child_inmem(case: &str) {
    no_core_dumps();
    let board = Arc::new(InMemorySwitchboard::new());
    let poll = PollThread::create();
    let mut server = Server::new(Some(poll.clone()));
    server.set_channel_factory(Some(make_inmemory_factory_proxy(Arc::new(InMemoryFactory::new(
        board.clone(),
    )))));
    server.reg_service(Box::new(Probe));
    assert_eq!(unsafe { server.start(c"inmemory://repro".as_ptr()) }, 0);
    eprintln!("[inmem] sender thread = {:?}", std::thread::current().name());

    if case == "client-truncated-i64" {
        // The real Client, writing no argument bytes for an i64 handler.
        let client = Client::create(poll.clone());
        client.set_channel_factory(Some(make_inmemory_factory_proxy(Arc::new(
            InMemoryFactory::new(board.clone()),
        ))));
        assert_eq!(client.connect(c"inmemory://repro".as_ptr(), true), 0);
        let r = catch_unwind(AssertUnwindSafe(|| {
            client.request(FAST_I64, &FutureAttr::default(), |_ar| {}).map(|_| ())
        }));
        match &r {
            Ok(v) => eprintln!("[inmem] Client::request returned normally: {:?}", v.as_ref().map(|_| "future")),
            Err(p) => eprintln!(
                "[inmem] PANIC CAUGHT by catch_unwind on thread {:?}: {}",
                std::thread::current().name(),
                panic_text(p)
            ),
        }
        // Follow-up: does the same client still work?
        let r2 = catch_unwind(AssertUnwindSafe(|| {
            let fu = client
                .request(FAST_I64, &FutureAttr::default(), |ar| Serialize::serialize(&21_i64, ar))
                .expect("follow-up request accepted");
            let deadline = Instant::now() + Duration::from_secs(3);
            while !fu.ready() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            if !fu.ready() {
                return "follow-up future not ready after 3s".to_string();
            }
            let err = fu.get_error_code();
            let mut v = 0_i64;
            if err == 0 {
                deserialize_from(fu.get_reply(), &mut v);
            }
            format!("follow-up reply error={err} value={v}")
        }));
        match r2 {
            Ok(s) => eprintln!("[inmem] {s}"),
            Err(p) => eprintln!("[inmem] follow-up PANICKED: {}", panic_text(&p)),
        }
        eprintln!("[inmem] IN-MEMORY CHILD SURVIVED");
        std::process::exit(0);
    }

    // Raw in-memory connection as the hostile sender.
    let mut factory = make_inmemory_factory_proxy(Arc::new(InMemoryFactory::new(board.clone())));
    let mut result = factory.connect("inmemory://repro");
    let mut conn = result.connection.take().expect("in-memory connect");
    let replies: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = replies.clone();
    let cb: Box<dyn Fn(&ChannelFrame) + Send + Sync> = Box::new(move |f: &ChannelFrame| {
        let b = if f.size == 0 {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(f.payload, f.size).to_vec() }
        };
        sink.lock().unwrap().push(b);
    });
    conn.set_on_frame(OnFrameCallback::from_callable(cb));

    let body: Vec<u8> = match case {
        "control" => wellformed_fast(1),
        "xid-0x80" => vec![0x80],
        "fast-truncated-i64" => {
            let mut b = request_body(2, FAST_I64, |_| {});
            b.extend_from_slice(&[1, 2, 3]);
            b
        }
        "slow-truncated-i64" => {
            let mut b = request_body(3, SLOW_I64, |_| {});
            b.extend_from_slice(&[1, 2, 3]);
            b
        }
        other => panic!("unknown inmem case {other}"),
    };
    eprintln!("[inmem] case {case}: sending body [{}]", hex(&body));
    let r = catch_unwind(AssertUnwindSafe(|| {
        let f = ChannelFrame { payload: body.as_ptr(), size: body.len() };
        unsafe { conn.send_frame(&f) }
    }));
    match &r {
        Ok(e) => eprintln!("[inmem] send_frame returned normally: {e:?}"),
        Err(p) => eprintln!(
            "[inmem] PANIC CAUGHT by catch_unwind on thread {:?}: {}",
            std::thread::current().name(),
            panic_text(p)
        ),
    }
    for b in replies.lock().unwrap().drain(..) {
        eprintln!("[inmem] reply to case frame: {}", decode_reply(&b));
    }
    // Follow-up: does the server still answer on the same connection?
    let probe = wellformed_fast(99);
    let r2 = catch_unwind(AssertUnwindSafe(|| {
        let f = ChannelFrame { payload: probe.as_ptr(), size: probe.len() };
        unsafe { conn.send_frame(&f) }
    }));
    match r2 {
        Ok(e) => eprintln!("[inmem] follow-up send_frame returned {e:?}"),
        Err(p) => eprintln!("[inmem] follow-up PANICKED: {}", panic_text(&p)),
    }
    let got = replies.lock().unwrap().clone();
    if got.is_empty() {
        eprintln!("[inmem] follow-up: no reply");
    }
    for b in got {
        eprintln!("[inmem] follow-up reply: {}", decode_reply(&b));
    }
    eprintln!("[inmem] IN-MEMORY CHILD SURVIVED");
    std::process::exit(0);
}

// ---------------------------------------------------------------- child: archive (claim 3)

fn child_archive() {
    no_core_dumps();
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("i64 from 8 bytes (control)", 42i64.to_ne_bytes().to_vec()),
        ("i64 from 0 bytes", vec![]),
        ("i64 from 3 bytes", vec![1, 2, 3]),
        ("i64 from 7 bytes", vec![1, 2, 3, 4, 5, 6, 7]),
    ];
    for (name, bytes) in cases {
        let r = catch_unwind(AssertUnwindSafe(|| {
            let mut src = BufferSource::new(bytes.as_ptr(), bytes.len());
            let mut ar = BinaryReadArchive::new(unsafe { make_source_proxy_buffer(&raw mut src) });
            let mut value = 0_i64;
            Deserialize::deserialize(&mut value, &mut ar);
            (value, ar.failed())
        }));
        match r {
            Ok((v, f)) => eprintln!("[archive] {name}: returned value={v} failed()={f}  -> guard {}", if f { "WOULD FIRE" } else { "would not fire" }),
            Err(p) => eprintln!("[archive] {name}: PANICKED ({}) -> guard never reached", panic_text(&p)),
        }
    }
    // Positive control: invalid UTF-8 String sets failed().
    let mut bytes = encode(invalid_utf8_string_args);
    let n = bytes.len();
    bytes[n - 2] = 0xFF;
    bytes[n - 1] = 0xFE;
    let r = catch_unwind(AssertUnwindSafe(|| {
        let mut src = BufferSource::new(bytes.as_ptr(), bytes.len());
        let mut ar = BinaryReadArchive::new(unsafe { make_source_proxy_buffer(&raw mut src) });
        let mut s = String::new();
        Deserialize::deserialize(&mut s, &mut ar);
        ar.failed()
    }));
    match r {
        Ok(f) => eprintln!("[archive] String with invalid UTF-8 [{}]: failed()={f} (positive control)", hex(&bytes)),
        Err(p) => eprintln!("[archive] String invalid UTF-8: PANICKED {}", panic_text(&p)),
    }
    // Truncated String (length says 2, 1 byte present).
    let mut bytes = encode(|ar| String::from("ab").serialize(ar));
    bytes.pop();
    let r = catch_unwind(AssertUnwindSafe(|| {
        let mut src = BufferSource::new(bytes.as_ptr(), bytes.len());
        let mut ar = BinaryReadArchive::new(unsafe { make_source_proxy_buffer(&raw mut src) });
        let mut s = String::new();
        Deserialize::deserialize(&mut s, &mut ar);
        ar.failed()
    }));
    match r {
        Ok(f) => eprintln!("[archive] truncated String [{}]: failed()={f}", hex(&bytes)),
        Err(p) => eprintln!("[archive] truncated String [{}]: PANICKED ({})", hex(&bytes), panic_text(&p)),
    }
    std::process::exit(0);
}

// ---------------------------------------------------------------- driver

fn server_case(name: &str, frames: Vec<Vec<u8>>, reply_wait: Duration) {
    println!("\n=== TCP server case: {name}");
    let mut run = spawn_child(&["server"]);
    let port: u16 = loop {
        match run.stdout_rx.recv_timeout(Duration::from_secs(20)) {
            Ok(l) if l.starts_with("PORT ") => break l[5..].trim().parse().unwrap(),
            Ok(_) => continue,
            Err(_) => {
                println!("  server child did not report a port");
                let st = wait_exit(&mut run.child, Duration::from_millis(100));
                finish(run, st);
                return;
            }
        }
    };
    let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect to server child");
    s.set_nodelay(true).unwrap();
    for f in &frames {
        println!("  hostile peer writes frame [{}]", hex(f));
        s.write_all(f).unwrap();
    }
    let outcome = read_frame(&mut s, reply_wait);
    println!("  reply on the hostile connection: {}", describe(&outcome));
    let status = wait_exit(&mut run.child, Duration::from_secs(2));
    if let Some(st) = &status {
        println!("  server child exited within 2s: {}", status_text(st));
    } else {
        println!("  server child still running 2s after the frame");
        // Same-connection probe if the connection is still usable.
        if !matches!(outcome, ReadOutcome::Eof | ReadOutcome::Err(_)) {
            let _ = s.write_all(&frame(&wellformed_fast(99)));
            let o = read_frame(&mut s, Duration::from_secs(3));
            println!("  liveness probe (same connection, xid 99, FAST_I64(21)): {}", describe(&o));
        }
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(mut s2) => {
                s2.set_nodelay(true).unwrap();
                let _ = s2.write_all(&frame(&wellformed_fast(100)));
                let o = read_frame(&mut s2, Duration::from_secs(3));
                println!("  liveness probe (new connection, xid 100, FAST_I64(21)): {}", describe(&o));
            }
            Err(e) => println!("  liveness probe (new connection): connect failed: {e}"),
        }
        if let Some(st) = run.child.try_wait().unwrap() {
            println!("  server child exited during probes: {}", status_text(&st));
            finish(run, Some(st));
            return;
        }
    }
    finish(run, status);
}

enum ReplyKind {
    Control,
    Raw(Vec<u8>),
    XidOnly,
}

fn client_case(name: &str, reply_kind: ReplyKind) {
    println!("\n=== TCP client case: {name}");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let mut run = spawn_child(&["client", &port.to_string()]);
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut stream = loop {
        match listener.accept() {
            Ok((s, _)) => break Some(s),
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    break None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => panic!("accept: {e}"),
        }
    };
    let Some(s) = stream.as_mut() else {
        println!("  client child never connected");
        let st = wait_exit(&mut run.child, Duration::from_secs(1));
        finish(run, st);
        return;
    };
    s.set_nonblocking(false).unwrap();
    s.set_nodelay(true).unwrap();
    // Read frames until the FAST_I64 request arrives.
    let mut xid: Option<i64> = None;
    let rd = Instant::now() + Duration::from_secs(8);
    while xid.is_none() && Instant::now() < rd {
        match read_frame(s, Duration::from_secs(8)) {
            ReadOutcome::Frame(b) => {
                let mut src = BufferSource::new(b.as_ptr(), b.len());
                let mut ar = BinaryReadArchive::new(unsafe { make_source_proxy_buffer(&raw mut src) });
                let mut x = v64::new(0);
                let mut rpc = 0i32;
                Deserialize::deserialize(&mut x, &mut ar);
                Deserialize::deserialize(&mut rpc, &mut ar);
                println!("  raw listener got request frame [{}] xid={} rpc_id={rpc:#x}", hex(&b), x.get());
                if rpc == FAST_I64 {
                    xid = Some(x.get());
                }
            }
            other => {
                println!("  raw listener read: {}", describe(&other));
                break;
            }
        }
    }
    if let Some(x) = xid {
        let body = match &reply_kind {
            ReplyKind::Raw(b) => b.clone(),
            ReplyKind::XidOnly => encode(|ar| v64::new(x).serialize(ar)),
            ReplyKind::Control => encode(|ar| {
                v64::new(x).serialize(ar);
                v32::new(0).serialize(ar);
                v64::new(5).serialize(ar);
                42i64.serialize(ar);
            }),
        };
        let f = frame(&body);
        println!("  raw listener replies with frame [{}]", hex(&f));
        s.write_all(&f).unwrap();
    }
    let st = wait_exit(&mut run.child, Duration::from_secs(10));
    if let Some(st) = &st {
        println!("  client child: {}", status_text(st));
    }
    drop(stream);
    finish(run, st);
}

fn inmem_case(case: &str) {
    println!("\n=== in-memory case: {case}");
    let mut run = spawn_child(&["inmem", case]);
    let st = wait_exit(&mut run.child, Duration::from_secs(20));
    finish(run, st);
}

fn archive_case() {
    println!("\n=== BinaryReadArchive guard in isolation (claim 3)");
    let mut run = spawn_child(&["archive"]);
    let st = wait_exit(&mut run.child, Duration::from_secs(20));
    finish(run, st);
}

fn drive(filter: Option<&str>) {
    let want = |g: &str| filter.map(|f| f == g).unwrap_or(true);
    let w = Duration::from_secs(2);
    if want("1") {
        println!("\n##### Claim 1: request header truncation over TCP");
        server_case("control: well-formed FAST_I64(21), xid 1", vec![frame(&wellformed_fast(1))], w);
        server_case("control: empty body (size 0)", vec![frame(&[])], w);
        server_case("control: full xid (7), no rpc_id", vec![frame(&encode(|ar| v64::new(7).serialize(ar)))], w);
        server_case("control: full xid (8), 2 of 4 rpc_id bytes", vec![frame(&[0x08, 0x01, 0x72])], w);
        server_case("hostile: body = [0x80] (v64 leader announces 2 bytes, 1 present)", vec![frame(&[0x80])], w);
        server_case("hostile: body = [0xfe 00 00] (v64 leader announces 8 bytes, 3 present)", vec![frame(&[0xFE, 0, 0])], w);
    }
    if want("2") || want("3") {
        println!("\n##### Claims 2 and 3: truncated i64 arguments over TCP, book-style failed() guard");
        server_case("control: well-formed SLOW_I64(21) (reg_rpc, fiber), xid 1", vec![frame(&request_body(1, SLOW_I64, |ar| 21i64.serialize(ar)))], w);
        let mut bad_utf8 = request_body(4, FAST_STR, invalid_utf8_string_args);
        let n = bad_utf8.len();
        bad_utf8[n - 2] = 0xFF;
        bad_utf8[n - 1] = 0xFE;
        server_case("control: FAST_STR with invalid UTF-8 (guard positive control), xid 4", vec![frame(&bad_utf8)], w);
        server_case("hostile: FAST_I64 header, 0 argument bytes, xid 2", vec![frame(&request_body(2, FAST_I64, |_| {}))], w);
        server_case("hostile: FAST_I64 header, 3 of 8 argument bytes, xid 3", vec![frame(&{
            let mut b = request_body(3, FAST_I64, |_| {});
            b.extend_from_slice(&[1, 2, 3]);
            b
        })], w);
        server_case("hostile: SLOW_I64 (reg_rpc) header, 0 argument bytes, xid 5", vec![frame(&request_body(5, SLOW_I64, |_| {}))], w);
        server_case("hostile: SLOW_I64 (reg_rpc) header, 3 of 8 argument bytes, xid 6", vec![frame(&{
            let mut b = request_body(6, SLOW_I64, |_| {});
            b.extend_from_slice(&[1, 2, 3]);
            b
        })], w);
        archive_case();
    }
    if want("4") {
        println!("\n##### Claim 4: short reply bodies to a real Client over TCP");
        client_case("control: full reply header + i64 42", ReplyKind::Control);
        client_case("hostile: reply body = [0x80]", ReplyKind::Raw(vec![0x80]));
        client_case("hostile: reply body empty (size 0)", ReplyKind::Raw(vec![]));
        client_case("hostile: reply body = the request's xid only (no error, no server id)", ReplyKind::XidOnly);
    }
    if want("5") {
        println!("\n##### Claim 5: the same malformed requests over the in-memory channel");
        inmem_case("control");
        inmem_case("xid-0x80");
        inmem_case("fast-truncated-i64");
        inmem_case("slow-truncated-i64");
        inmem_case("client-truncated-i64");
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(|s| s.as_str()) {
        Some("server") => child_server(),
        Some("client") => child_client(args[2].parse().unwrap()),
        Some("inmem") => child_inmem(&args[2]),
        Some("archive") => child_archive(),
        Some("drive") => drive(args.get(2).map(|s| s.as_str())),
        _ => {
            eprintln!("usage: malformed drive [1|2|3|4|5]");
            std::process::exit(2);
        }
    }
}
