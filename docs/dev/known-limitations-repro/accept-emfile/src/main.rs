// Reproduction for audit findings imp-transport/F2 and gap-transport/F2:
// "one hard accept(2) error (EMFILE) permanently closes the TCP listener;
// the server only logs and never accepts again."
//
// Parent (driver) re-execs this binary as `child`, which runs the srpc Server.
// All connects and RPCs come from the parent, so only the server process has
// its descriptor limit lowered.  Child protocol lines are tagged `@@`; every
// other child stdout line (srpc's log_line writes to stdout) is kept verbatim.
//
// Modes (parent):
//   emfile          lower soft RLIMIT_NOFILE to 0 in the server, connect once
//                   (raw TCP) so accept(2) runs under the limit, restore, then
//                   try to connect and complete an RPC again.
//   control         identical sequence, no setrlimit.
//   dip-no-connect  lower and restore the limit with no connect in between,
//                   then connect: shows the rlimit dip alone is not the cause.
#![allow(unsafe_code)]

use srpc::client::{deserialize_from, Client, FutureAttr};
use srpc::reactor::PollThread;
use srpc::serializable::{BinaryReadArchive, BinaryWriteArchive, Deserialize, Serialize};
use srpc::server::{shutdown_phase_to_string, Request, Server, ServerReplyFn, Service, WeakServerConnection};
use std::ffi::CString;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

const FAST_RPC: i32 = 0x00E0_0F21;

struct EchoService;

impl Service for EchoService {
    fn __reg_to__(&mut self, server: &mut Server, index: usize) -> i32 {
        server.reg_fast_rpc(FAST_RPC, index)
    }

    fn __dispatch__(&self, _rpc_id: i32, mut request: Box<Request>, connection: WeakServerConnection) {
        let mut value = 0i64;
        // SAFETY: request owns the stable input buffer for this dispatch.
        let mut archive = BinaryReadArchive::new(unsafe {
            srpc::serializable::make_source_proxy_buffer(&raw mut request.src)
        });
        Deserialize::deserialize(&mut value, &mut archive);
        let connection = connection.upgrade().expect("live server connection");
        let writer: ServerReplyFn = Some(Box::new(move |archive: &mut BinaryWriteArchive| {
            Serialize::serialize(&(value + 1), archive);
        }));
        connection.reply(&request, 0, writer);
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RLimit {
    cur: u64,
    max: u64,
}

const RLIMIT_NOFILE: i32 = 7; // Linux x86_64 / aarch64

unsafe extern "C" {
    fn getrlimit(resource: i32, rlim: *mut RLimit) -> i32;
    fn setrlimit(resource: i32, rlim: *const RLimit) -> i32;
    fn dup(fd: i32) -> i32;
    fn close(fd: i32) -> i32;
}

fn say(s: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "@@ {s}");
    let _ = out.flush();
}

// Probe: can this process allocate a new descriptor right now?
fn probe_fd() -> String {
    // SAFETY: dup of stderr; the result is closed immediately.
    let fd = unsafe { dup(2) };
    if fd < 0 {
        let e = std::io::Error::last_os_error();
        format!("dup(2) failed errno={} ({})", e.raw_os_error().unwrap_or(-1), e)
    } else {
        // SAFETY: fd was just returned by dup.
        unsafe { close(fd) };
        format!("dup(2) ok fd={fd}")
    }
}

fn child() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(60));
        say("CHILD WATCHDOG fired, exiting 99");
        std::process::exit(99);
    });
    let server_poll = PollThread::create();
    let mut server = Server::new(Some(server_poll.clone()));
    server.reg_service(Box::new(EchoService));
    // SAFETY: NUL-terminated literal.
    let rc = unsafe { server.start(c"127.0.0.1:0".as_ptr()) };
    say(&format!("START rc={rc} port={} phase={}", server.get_bound_port(), shutdown_phase_to_string(server.phase())));
    let mut saved = RLimit { cur: 0, max: 0 };
    // SAFETY: valid out pointer.
    let grc = unsafe { getrlimit(RLIMIT_NOFILE, &mut saved) };
    say(&format!("RLIMIT_NOFILE getrlimit rc={grc} soft={} hard={}", saved.cur, saved.max));
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };
        match line.trim() {
            "exhaust" => {
                let lowered = RLimit { cur: 0, max: saved.max };
                // SAFETY: valid in pointer.
                let src = unsafe { setrlimit(RLIMIT_NOFILE, &lowered) };
                let err = if src != 0 { format!(" errno={}", std::io::Error::last_os_error()) } else { String::new() };
                say(&format!("EXHAUSTED setrlimit(soft=0) rc={src}{err}; probe: {}", probe_fd()));
            }
            "restore" => {
                // SAFETY: valid in pointer.
                let src = unsafe { setrlimit(RLIMIT_NOFILE, &saved) };
                say(&format!("RESTORED setrlimit(soft={}) rc={src}; probe: {}", saved.cur, probe_fd()));
            }
            "phase" => {
                say(&format!("PHASE {} bound_port={}", shutdown_phase_to_string(server.phase()), server.get_bound_port()));
            }
            "quit" => {
                say("QUIT (process::exit(0) without Server teardown)");
                std::process::exit(0);
            }
            other => say(&format!("UNKNOWN {other}")),
        }
    }
    say("STDIN EOF");
    std::process::exit(0);
}

fn rpc(client: &Client, v: i64) -> String {
    match client.request(FAST_RPC, &FutureAttr::default(), |ar| Serialize::serialize(&v, ar)) {
        Ok(fu) => {
            let t0 = Instant::now();
            fu.wait(); // bounded: default Future timeout is 1 s
            let ec = fu.get_error_code();
            if ec == 0 && fu.ready() {
                let mut r = 0i64;
                deserialize_from(fu.get_reply(), &mut r);
                format!("ok reply={r} ({} ms)", t0.elapsed().as_millis())
            } else {
                format!("FAILED error_code={ec} ready={} ({} ms)", fu.ready(), t0.elapsed().as_millis())
            }
        }
        Err(e) => format!("request() Err({e})"),
    }
}

// Fresh srpc Client connect + one RPC, on its own thread, bounded by a deadline.
fn fresh_client_rpc(poll: &Arc<PollThread>, port: i32, v: i64) -> String {
    let poll = poll.clone();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let client = Client::create(poll);
        let addr = CString::new(format!("127.0.0.1:{port}")).unwrap();
        let t0 = Instant::now();
        let crc = client.connect(addr.as_ptr(), true);
        let mut s = format!("connect rc={crc} ({} ms)", t0.elapsed().as_millis());
        if crc == 0 {
            s.push_str(&format!("; rpc: {}", rpc(&client, v)));
        }
        let _ = tx.send(s);
        // Leak the client rather than run teardown on a possibly-dead connection.
        std::mem::forget(client);
    });
    match rx.recv_timeout(Duration::from_secs(8)) {
        Ok(s) => s,
        Err(_) => "TIMED OUT after 8 s (thread leaked)".to_string(),
    }
}

fn raw_connect(port: i32) -> (String, Option<TcpStream>) {
    let addr: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    match TcpStream::connect_timeout(&addr, Duration::from_secs(1)) {
        Ok(s) => (format!("raw TCP connect OK (local {})", s.local_addr().unwrap()), Some(s)),
        Err(e) => (format!("raw TCP connect Err kind={:?} errno={:?} ({e})", e.kind(), e.raw_os_error()), None),
    }
}

fn raw_read(s: &mut TcpStream) -> String {
    s.set_read_timeout(Some(Duration::from_millis(1500))).unwrap();
    let mut buf = [0u8; 16];
    match s.read(&mut buf) {
        Ok(0) => "read -> Ok(0) EOF".to_string(),
        Ok(n) => format!("read -> Ok({n})"),
        Err(e) => format!("read -> Err kind={:?} errno={:?}", e.kind(), e.raw_os_error()),
    }
}

fn ss_listen(port: i32) -> String {
    match Command::new("ss").args(["-Htln", &format!("sport = :{port}")]).output() {
        Ok(o) => {
            let t = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if t.is_empty() { "ss: no LISTEN socket on port".to_string() } else { format!("ss: {t}") }
        }
        Err(e) => format!("ss failed: {e}"),
    }
}

struct ChildIo {
    stdin: std::process::ChildStdin,
    lines: mpsc::Receiver<String>,
}

impl ChildIo {
    fn send(&mut self, cmd: &str) {
        println!("  -> child: {cmd}");
        writeln!(self.stdin, "{cmd}").unwrap();
        self.stdin.flush().unwrap();
    }
    // Wait for a child stdout line containing `needle`; every line is already echoed.
    fn wait_for(&self, needle: &str, deadline: Duration) -> Option<String> {
        let end = Instant::now() + deadline;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            match self.lines.recv_timeout(left) {
                Ok(l) if l.contains(needle) => return Some(l),
                Ok(_) => continue,
                Err(_) => return None,
            }
        }
    }
}

fn scenario(mode: &str) {
    println!("\n======== scenario: {mode} ========");
    let exe = std::env::current_exe().unwrap();
    let mut child = Command::new(exe)
        .arg("child")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id();
    let (tx, rx) = mpsc::channel::<String>();
    let out = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines() {
            let Ok(line) = line else { break };
            println!("  [child {pid} stdout] {line}");
            let _ = tx.send(line);
        }
    });
    let err = child.stderr.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(err).lines() {
            let Ok(line) = line else { break };
            println!("  [child {pid} stderr] {line}");
        }
    });
    let mut io = ChildIo { stdin: child.stdin.take().unwrap(), lines: rx };

    let start = io.wait_for("@@ START", Duration::from_secs(10)).expect("child START line");
    let port: i32 = start.split("port=").nth(1).unwrap().split_whitespace().next().unwrap().parse().unwrap();
    println!("server port {port}; {}", ss_listen(port));

    let client_poll = PollThread::create();
    let client_a = Client::create(client_poll.clone());
    let addr = CString::new(format!("127.0.0.1:{port}")).unwrap();
    println!("[1] client A connect rc={}", client_a.connect(addr.as_ptr(), true));
    println!("[1] client A rpc(10): {}", rpc(&client_a, 10));

    let exhaust = mode != "control";
    if exhaust {
        io.send("exhaust");
        io.wait_for("@@ EXHAUSTED", Duration::from_secs(5)).expect("EXHAUSTED");
    }

    let mut held: Option<TcpStream> = None;
    if mode != "dip-no-connect" {
        let (r, s) = raw_connect(port);
        println!("[2] connect during window: {r}");
        held = s;
        // Synchronise on the accept attempt: the listener error line, or 3 s.
        match io.wait_for("channel listener error", Duration::from_secs(3)) {
            Some(l) => println!("[2] observed listener error line within 3 s: {l}"),
            None => println!("[2] no 'channel listener error' line within 3 s"),
        }
        if let Some(s) = held.as_mut() {
            println!("[2] read on the window connection: {}", raw_read(s));
        }
        println!("[2] {}", ss_listen(port));
    }

    if exhaust {
        io.send("restore");
        io.wait_for("@@ RESTORED", Duration::from_secs(5)).expect("RESTORED");
    }

    std::thread::sleep(Duration::from_millis(200));
    for attempt in 1..=3 {
        let (r, s) = raw_connect(port);
        drop(s);
        println!("[3] attempt {attempt} after restore: {r}");
        println!("[3] attempt {attempt} fresh srpc client: {}", fresh_client_rpc(&client_poll, port, 100 + attempt));
        println!("[3] attempt {attempt} {}", ss_listen(port));
        std::thread::sleep(Duration::from_millis(1000));
    }

    println!("[4] client A (pre-existing connection) rpc(20): {}", rpc(&client_a, 20));
    io.send("phase");
    let _ = io.wait_for("@@ PHASE", Duration::from_secs(5));
    // Drain any further log lines briefly.
    let _ = io.wait_for("@@ NEVER", Duration::from_millis(300));

    io.send("quit");
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(st) = child.try_wait().unwrap() {
            break format!("{st}");
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            break format!("killed after 5 s: {}", child.wait().unwrap());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let _ = io.wait_for("@@ NEVER", Duration::from_millis(200));
    println!("child exit: {status}");
    std::mem::forget(client_a);
    drop(held);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("child") {
        child();
        return;
    }
    // Parent watchdog.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(110));
        println!("PARENT WATCHDOG fired");
        std::process::exit(98);
    });
    let modes: Vec<String> = if args.len() > 1 { args[1..].to_vec() } else {
        vec!["control".into(), "dip-no-connect".into(), "emfile".into()]
    };
    for m in &modes {
        scenario(m);
    }
    println!("\nDONE");
    std::process::exit(0);
}
