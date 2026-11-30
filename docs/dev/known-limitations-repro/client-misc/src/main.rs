// Empirical reproductions for client-misc audit findings (SRPC f1d3cae).
// Usage: repro <c1|c2a|c2b|c3|c4|c5|c6|c7>
#![allow(unsafe_code)]

use srpc::basetypes::{v32, v64};
use srpc::client::{
    deserialize_from, AsyncReplyCallback, BufferingConfig, Client, DisconnectBehavior, FutureAttr,
};
use srpc::misc::{Job, OneTimeJob};
use srpc::reactor::PollThread;
use srpc::reconnect_policy::ReconnectPolicy;
use srpc::request_queue::OverflowStrategy;
use srpc::serializable::{
    make_sink_proxy_buffer, make_source_proxy_buffer, make_source_proxy_fd, BinaryReadArchive,
    BinaryWriteArchive, BufferSink, BufferSource, Deserialize, FdSink, FdSource, Serialize,
    SinkBase,
};
use std::ffi::CString;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex, Weak};
use std::time::{Duration, Instant};

const RPC: i32 = 0x00e0_0077;

// ---------------------------------------------------------------- helpers

fn encode(payload: &[u8]) -> Vec<u8> {
    let mut bytes = (payload.len() as u32).to_ne_bytes().to_vec();
    bytes.extend_from_slice(payload);
    bytes
}

fn read_frame(stream: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let mut header = [0u8; 4];
    stream.read_exact(&mut header)?;
    let size = (u32::from_ne_bytes(header) & 0x7fff_ffff) as usize;
    let mut payload = vec![0u8; size];
    stream.read_exact(&mut payload)?;
    Ok(payload)
}

// Request payload: v64 xid | i32 rpc_id | args (here one i64 when present).
fn parse_request(p: &[u8]) -> (i64, i32, Option<i64>) {
    let mut source = BufferSource::new(p.as_ptr(), p.len());
    let mut reader = BinaryReadArchive::new(unsafe { make_source_proxy_buffer(&raw mut source) });
    let mut xid = v64::new(0);
    xid.deserialize(&mut reader);
    let mut rpc = 0i32;
    Deserialize::deserialize(&mut rpc, &mut reader);
    drop(reader);
    let pos = source.pos();
    let arg = if p.len() >= pos + 8 {
        let mut b = [0u8; 8];
        b.copy_from_slice(&p[pos..pos + 8]);
        Some(i64::from_ne_bytes(b))
    } else {
        None
    };
    (xid.get(), rpc, arg)
}

// Reply payload: v64 xid | v32 error | v64 server_instance_id | payload.
fn reply_frame(xid: i64, err: i32, value: Option<i64>) -> Vec<u8> {
    let mut sink = BufferSink { bytes: Vec::new() };
    {
        let mut writer = BinaryWriteArchive { sink_: unsafe { make_sink_proxy_buffer(&raw mut sink) } };
        v64::new(xid).serialize(&mut writer);
        v32::new(err).serialize(&mut writer);
        v64::new(77).serialize(&mut writer);
        if let Some(v) = value {
            Serialize::serialize(&v, &mut writer);
        }
    }
    encode(&sink.bytes)
}

struct RawPeer {
    frames: mpsc::Receiver<(i64, i32, Option<i64>)>,
    writer: TcpStream,
    eof: Arc<AtomicBool>,
}

impl RawPeer {
    fn send(&mut self, bytes: &[u8]) {
        self.writer.write_all(bytes).unwrap();
        self.writer.flush().unwrap();
    }
    fn close(&self) {
        let _ = self.writer.shutdown(Shutdown::Both);
    }
    fn is_eof(&self) -> bool {
        self.eof.load(Ordering::Acquire)
    }
}

fn accept_peer(listener: &TcpListener, timeout: Duration) -> Option<RawPeer> {
    listener.set_nonblocking(true).unwrap();
    let deadline = Instant::now() + timeout;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                let mut reader = stream.try_clone().unwrap();
                let (tx, rx) = mpsc::channel();
                let eof = Arc::new(AtomicBool::new(false));
                let eof2 = eof.clone();
                std::thread::spawn(move || loop {
                    match read_frame(&mut reader) {
                        Ok(p) => {
                            if tx.send(parse_request(&p)).is_err() {
                                // keep reading to detect EOF even if nobody listens
                            }
                        }
                        Err(_) => {
                            eof2.store(true, Ordering::Release);
                            break;
                        }
                    }
                });
                return Some(RawPeer { frames: rx, writer: stream, eof });
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if Instant::now() > deadline {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => panic!("accept: {e}"),
        }
    }
}

fn wait_until(timeout: Duration, mut f: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    f()
}

fn caddr(listener: &TcpListener) -> CString {
    CString::new(listener.local_addr().unwrap().to_string()).unwrap()
}

fn tid() -> String {
    let t = std::thread::current();
    format!("{:?}/{:?}", t.id(), t.name())
}

// Count TCP sockets in /proc/net/tcp whose REMOTE port is `port` and whose
// state is ESTABLISHED (01): i.e. client-side ends connected to the server.
fn established_to_port(port: u16) -> usize {
    let text = std::fs::read_to_string("/proc/net/tcp").unwrap_or_default();
    let mut n = 0;
    for line in text.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 4 {
            continue;
        }
        let rem = cols[2];
        let st = cols[3];
        if let Some((_, p)) = rem.split_once(':') {
            if u16::from_str_radix(p, 16).ok() == Some(port) && st == "01" {
                n += 1;
            }
        }
    }
    n
}

fn socket_fds() -> usize {
    let mut n = 0;
    if let Ok(rd) = std::fs::read_dir("/proc/self/fd") {
        for e in rd.flatten() {
            if let Ok(t) = std::fs::read_link(e.path()) {
                if t.to_string_lossy().starts_with("socket:") {
                    n += 1;
                }
            }
        }
    }
    n
}

fn res<T, E: std::fmt::Debug>(r: &Result<T, E>) -> String {
    match r {
        Ok(_) => "Ok".to_string(),
        Err(e) => format!("Err({e:?})"),
    }
}

// ---------------------------------------------------------------- claim 1
// request_async slots are matched by xid % 16384 with no full-xid check.
fn c1() {
    let poll = PollThread::create();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = caddr(&listener);
    let client = Client::create(poll.clone());
    client.set_reconnect_policy(&ReconnectPolicy::no_retry());
    let rc = client.connect(addr.as_ptr(), true);
    let mut peer = accept_peer(&listener, Duration::from_secs(3)).expect("accept");
    println!("[c1] connect rc={rc}");

    let calls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let calls2 = calls.clone();
    let cb: AsyncReplyCallback = Some(Box::new(move |err: i32, bytes: *const u8, len: usize| {
        let value = if len >= 8 {
            let s = unsafe { std::slice::from_raw_parts(bytes, 8) };
            let mut b = [0u8; 8];
            b.copy_from_slice(s);
            Some(i64::from_ne_bytes(b))
        } else {
            None
        };
        calls2.lock().unwrap().push(format!("async-callback(err={err}, len={len}, value={value:?})"));
    }));
    let r = client.request_async(RPC, |ar| Serialize::serialize(&-1i64, ar), cb);
    println!("[c1] request_async(arg=-1) -> {}", res(&r));
    let (async_xid, _, async_arg) = peer.frames.recv_timeout(Duration::from_secs(3)).expect("async frame");
    println!("[c1] server saw async request: xid={async_xid} slot={} arg={async_arg:?}", async_xid % 16384);

    // Control: a non-colliding future gets its own reply.
    let ctrl = client.request(RPC, &FutureAttr::default(), |ar| Serialize::serialize(&-2i64, ar)).unwrap();
    let (ctrl_xid, _, _) = peer.frames.recv_timeout(Duration::from_secs(3)).expect("ctrl frame");
    peer.send(&reply_frame(ctrl_xid, 0, Some(111)));
    let ok = wait_until(Duration::from_secs(2), || ctrl.ready());
    let mut v = 0i64;
    if ok {
        deserialize_from(ctrl.get_reply(), &mut v);
    }
    println!(
        "[c1] CONTROL future xid={ctrl_xid} slot={}: ready={ok} err={} value={v}; async callback invocations={}",
        ctrl_xid % 16384,
        if ok { ctrl.get_error_code() } else { -999 },
        calls.lock().unwrap().len()
    );

    // Advance the shared xid counter with ordinary future requests until one
    // lands on the async request's slot.
    let n = 16383usize;
    let mut futures = Vec::with_capacity(n);
    for i in 0..n {
        let arg = i as i64;
        match client.request(RPC, &FutureAttr::default(), move |ar| Serialize::serialize(&arg, ar)) {
            Ok(f) => futures.push(f),
            Err(e) => {
                println!("[c1] request #{i} failed: Err({e})");
                return;
            }
        }
    }
    let mut colliding: Option<(i64, usize)> = None;
    let mut seen = 0usize;
    let deadline = Instant::now() + Duration::from_secs(30);
    while seen < n && Instant::now() < deadline {
        if let Ok((xid, _, arg)) = peer.frames.recv_timeout(Duration::from_millis(200)) {
            seen += 1;
            if xid != async_xid && (xid as usize) % 16384 == (async_xid as usize) % 16384 {
                colliding = Some((xid, arg.unwrap() as usize));
            }
        }
    }
    println!("[c1] issued {n} future requests, server saw {seen}; colliding = {colliding:?} (xid, index)");
    let Some((x_xid, x_index)) = colliding else {
        println!("[c1] no colliding xid observed");
        return;
    };
    let fx = futures[x_index].clone();
    let conn = client.connection().unwrap();
    println!("[c1] before reply: pending_future_count={}", conn.pending_future_count());

    // The server answers future X (xid x_xid) only.
    peer.send(&reply_frame(x_xid, 0, Some(5555)));
    wait_until(Duration::from_secs(2), || !calls.lock().unwrap().is_empty() || fx.ready());
    std::thread::sleep(Duration::from_millis(200));
    println!(
        "[c1] after server replied to future xid={x_xid} (slot {}) with value 5555: async callback calls={:?}; future X ready={}; pending_future_count={}",
        x_xid % 16384,
        calls.lock().unwrap(),
        fx.ready(),
        conn.pending_future_count()
    );

    // The server now answers the async request's real xid.
    peer.send(&reply_frame(async_xid, 0, Some(7777)));
    std::thread::sleep(Duration::from_millis(500));
    let snap = calls.lock().unwrap().clone();
    println!(
        "[c1] after server replied to async xid={async_xid} with value 7777: async callback calls={:?} (count {}); future X ready={}; pending_future_count={}",
        snap,
        snap.len(),
        fx.ready(),
        conn.pending_future_count()
    );
    let t = Instant::now();
    let err = fx.get_error_code();
    println!(
        "[c1] future X get_error_code() -> {err} after {} ms (110 = timed out); ready={}",
        t.elapsed().as_millis(),
        fx.ready()
    );
    // A second control after the collision: a non-colliding future (index 0)
    // still resolves normally through pending_fu_.
    let f0 = futures[0].clone();
    let x0 = x_xid - x_index as i64; // xids are consecutive in issue order
    peer.send(&reply_frame(x0, 0, Some(4040)));
    let ok0 = wait_until(Duration::from_secs(2), || f0.ready());
    let mut v0 = 0i64;
    if ok0 {
        deserialize_from(f0.get_reply(), &mut v0);
    }
    let calls_after = calls.lock().unwrap().len();
    println!("[c1] CONTROL 2: reply to xid={x0} (slot {}) -> future index 0 ready={ok0} value={v0}; async callback count still {calls_after}", x0 % 16384);
    drop(conn);
    drop(futures);
    client.close();
    drop(client);
    drop(f0);
    poll.shutdown();
}

// ---------------------------------------------------------------- claim 2a
// A second Client::connect leaves the first TCP socket open.
fn c2a() {
    let poll = PollThread::create();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let addr = caddr(&listener);
    let client = Client::create(poll.clone());
    client.set_reconnect_policy(&ReconnectPolicy::no_retry());
    println!("[c2a] baseline: established client->server sockets={} socket fds in process={}", established_to_port(port), socket_fds());
    let rc1 = client.connect(addr.as_ptr(), true);
    let a1 = accept_peer(&listener, Duration::from_secs(3)).expect("accept 1");
    println!("[c2a] connect #1 rc={rc1}; established={} fds={}", established_to_port(port), socket_fds());
    let rc2 = client.connect(addr.as_ptr(), true);
    let a2 = accept_peer(&listener, Duration::from_secs(3)).expect("accept 2");
    std::thread::sleep(Duration::from_millis(1000));
    println!(
        "[c2a] connect #2 rc={rc2}; +1s: server conn#1 EOF={} server conn#2 EOF={}; established={} fds={}",
        a1.is_eof(), a2.is_eof(), established_to_port(port), socket_fds()
    );
    // Control: Client::close closes the current (second) connection.
    client.close();
    let closed2 = wait_until(Duration::from_secs(2), || a2.is_eof());
    std::thread::sleep(Duration::from_millis(300));
    println!(
        "[c2a] CONTROL after client.close(): server conn#2 EOF={closed2}; server conn#1 EOF={}; established={} fds={}",
        a1.is_eof(), established_to_port(port), socket_fds()
    );
    drop(client);
    std::thread::sleep(Duration::from_millis(500));
    println!("[c2a] after drop(client) +500ms: server conn#1 EOF={} established={}", a1.is_eof(), established_to_port(port));
    poll.shutdown();
    let closed1 = wait_until(Duration::from_secs(2), || a1.is_eof());
    println!("[c2a] after poll.shutdown(): server conn#1 EOF={closed1} established={}", established_to_port(port));
}

// ---------------------------------------------------------------- claim 2b
// The old connection's auto-reconnect thread keeps firing the Client's
// callbacks after a second Client::connect replaced it.
fn c2b() {
    let poll = PollThread::create();
    let la = TcpListener::bind("127.0.0.1:0").unwrap();
    let pa = la.local_addr().unwrap().port();
    let addr_a = caddr(&la);
    let client = Client::create(poll.clone());
    client.set_reconnect_policy(&ReconnectPolicy {
        auto_reconnect: true,
        max_retries: 0,
        initial_delay_ms: 100,
        max_delay_ms: 100,
        backoff_multiplier: 1.0,
        jitter_enabled: false,
    });
    let phase = Arc::new(AtomicU32::new(0));
    let t0 = Instant::now();
    let events: Arc<Mutex<Vec<(u32, u128, String, String)>>> = Arc::new(Mutex::new(Vec::new()));
    macro_rules! rec {
        ($ev:expr, $ph:expr, $s:expr) => {
            $ev.lock().unwrap().push(($ph.load(Ordering::SeqCst), t0.elapsed().as_millis(), $s, tid()))
        };
    }
    {
        let (ev, ph) = (events.clone(), phase.clone());
        client.add_on_error(Box::new(move |e, msg: &str| rec!(ev, ph, format!("on_error({}, {msg})", e as i32))));
        let (ev, ph) = (events.clone(), phase.clone());
        client.add_on_connected(Box::new(move || rec!(ev, ph, "on_connected".to_string())));
        let (ev, ph) = (events.clone(), phase.clone());
        client.add_on_disconnected(Box::new(move || rec!(ev, ph, "on_disconnected".to_string())));
        let (ev, ph) = (events.clone(), phase.clone());
        client.add_on_reconnecting(Box::new(move || rec!(ev, ph, "on_reconnecting".to_string())));
        let (ev, ph) = (events.clone(), phase.clone());
        client.add_on_reconnected(Box::new(move |ok: bool| rec!(ev, ph, format!("on_reconnected({ok})"))));
    }
    let rc = client.connect(addr_a.as_ptr(), true);
    let a1 = accept_peer(&la, Duration::from_secs(3)).expect("accept a1");
    let weak_a: Weak<srpc::client::ClientConnection> = Arc::downgrade(&client.connection().unwrap());
    println!("[c2b] phase0: connect(A:{pa}) rc={rc}");

    // Phase 1: server A goes away -> old connection enters its auto-reconnect loop.
    phase.store(1, Ordering::SeqCst);
    drop(la);
    a1.close();
    let looping = wait_until(Duration::from_secs(5), || {
        events.lock().unwrap().iter().filter(|e| e.0 == 1 && e.2.contains("factory connect failed")).count() >= 3
    });
    println!("[c2b] phase1: server A closed+listener dropped; reconnect loop failing (>=3 refused dials seen)={looping}");

    // Phase 2: a second explicit connect to server B.
    let lb = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr_b = caddr(&lb);
    phase.store(2, Ordering::SeqCst);
    let rc2 = client.connect(addr_b.as_ptr(), true);
    let _b1 = accept_peer(&lb, Duration::from_secs(3)).expect("accept b1");
    let conn_b_ptr = Arc::as_ptr(&client.connection().unwrap());
    let t_switch = t0.elapsed().as_millis();
    println!("[c2b] phase2: connect(B) rc={rc2} at t={t_switch}ms; client.connected()={}", client.connected());
    std::thread::sleep(Duration::from_millis(1000));
    let old_alive = weak_a.upgrade().is_some();
    {
        let ev = events.lock().unwrap();
        let p2: Vec<_> = ev.iter().filter(|e| e.0 == 2).collect();
        let errs = p2.iter().filter(|e| e.2.contains("factory connect failed")).count();
        println!("[c2b] phase2 (+1s after connect(B)): events={} of which refused-dial on_error={errs}; old ClientConnection still alive={old_alive}", p2.len());
        for e in p2.iter().take(6) {
            println!("[c2b]    phase2 event t={}ms {} on {}", e.1, e.2, e.3);
        }
    }

    // Phase 3: server A comes back -> the orphaned loop reconnects.
    phase.store(3, Ordering::SeqCst);
    let la2 = match TcpListener::bind(("127.0.0.1", pa)) {
        Ok(l) => l,
        Err(e) => {
            println!("[c2b] could not rebind port {pa}: {e}");
            return;
        }
    };
    let orphan = accept_peer(&la2, Duration::from_secs(3));
    std::thread::sleep(Duration::from_millis(500));
    {
        let ev = events.lock().unwrap();
        let p3: Vec<_> = ev.iter().filter(|e| e.0 == 3).collect();
        println!("[c2b] phase3: server A back on port {pa}; orphan accepted={}; phase3 events:", orphan.is_some());
        for e in p3.iter() {
            if !e.2.contains("factory connect failed") {
                println!("[c2b]    phase3 event t={}ms {} on {}", e.1, e.2, e.3);
            }
        }
    }
    let cur_ptr = Arc::as_ptr(&client.connection().unwrap());
    println!(
        "[c2b] phase3: client.connection() is still B={}; orphan socket EOF={:?}; old ClientConnection alive={}",
        cur_ptr == conn_b_ptr,
        orphan.as_ref().map(|o| o.is_eof()),
        weak_a.upgrade().is_some()
    );
    phase.store(4, Ordering::SeqCst);
    client.clear_connection_callbacks();
    client.close();
    drop(client);
    std::thread::sleep(Duration::from_millis(300));
    println!("[c2b] after close+drop(client): orphan socket EOF={:?}", orphan.as_ref().map(|o| o.is_eof()));
    poll.shutdown();
}

// ---------------------------------------------------------------- claim 3
// on_connected runs before Client publishes the connection.
fn c3() {
    for variant in ["configure-inside-on_connected", "CONTROL-configure-after-connect"] {
        let poll = PollThread::create();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = caddr(&listener);
        let client = Client::create(poll.clone());
        client.set_reconnect_policy(&ReconnectPolicy::no_retry());
        let slot: Arc<Mutex<Option<Weak<Client>>>> = Arc::new(Mutex::new(Some(Arc::downgrade(&client))));
        let obs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let once = Arc::new(AtomicBool::new(false));
        if variant.starts_with("configure-inside") {
            let (slot, obs, once) = (slot.clone(), obs.clone(), once.clone());
            client.add_on_connected(Box::new(move || {
                if once.swap(true, Ordering::SeqCst) {
                    return;
                }
                let c = slot.lock().unwrap().as_ref().and_then(|w| w.upgrade());
                if let Some(c) = c {
                    obs.lock().unwrap().push(format!(
                        "inside on_connected: has_connection={} connected={}",
                        c.has_connection(),
                        c.connected()
                    ));
                    let r = c.request(RPC, &FutureAttr::default(), |_| {});
                    obs.lock().unwrap().push(format!("inside on_connected: client.request -> {}", res(&r.map(|_| ()))));
                    c.set_buffering_config(&BufferingConfig::disabled());
                    obs.lock().unwrap().push("inside on_connected: called set_buffering_config(BufferingConfig::disabled())".into());
                }
            }));
        }
        let rc = client.connect(addr.as_ptr(), true);
        let peer = accept_peer(&listener, Duration::from_secs(3)).expect("accept");
        if variant.starts_with("CONTROL") {
            client.set_buffering_config(&BufferingConfig::disabled());
            obs.lock().unwrap().push("after connect returned: called set_buffering_config(BufferingConfig::disabled())".into());
        }
        println!("[c3:{variant}] connect rc={rc}; after connect: has_connection={} connected={}", client.has_connection(), client.connected());
        for o in obs.lock().unwrap().iter() {
            println!("[c3:{variant}]   {o}");
        }
        peer.close();
        let down = wait_until(Duration::from_secs(3), || !client.connected());
        let r = client.request(RPC, &FutureAttr::default(), |ar| Serialize::serialize(&1i64, ar));
        println!(
            "[c3:{variant}] server closed; disconnected={down}; request while disconnected -> {} ; pending_request_count={}  (Err(107) = disabled config in effect; Ok = default QUEUE config still in effect)",
            res(&r.as_ref().map(|_| ())),
            client.pending_request_count()
        );
        drop(r);
        client.close();
        drop(client);
        poll.shutdown();
    }
}

// ---------------------------------------------------------------- claim 4
// Client::close() runs pending request_async callbacks (and completes futures)
// with 107 synchronously on the calling thread.
fn c4() {
    let poll = PollThread::create();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = caddr(&listener);
    let client = Client::create(poll.clone());
    client.set_reconnect_policy(&ReconnectPolicy::no_retry());
    let rc = client.connect(addr.as_ptr(), true);
    let peer = accept_peer(&listener, Duration::from_secs(3)).expect("accept");
    println!("[c4] connect rc={rc}; closer thread = {}", tid());
    let inside_close = Arc::new(AtomicBool::new(false));
    let rec: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let (rec2, inside2) = (rec.clone(), inside_close.clone());
    let main_id = std::thread::current().id();
    let cb: AsyncReplyCallback = Some(Box::new(move |err: i32, _b: *const u8, len: usize| {
        rec2.lock().unwrap().push(format!(
            "async callback err={err} len={len} thread={} same_as_close_caller={} while_inside_close()={}",
            tid(),
            std::thread::current().id() == main_id,
            inside2.load(Ordering::SeqCst)
        ));
    }));
    let r = client.request_async(RPC, |ar| Serialize::serialize(&1i64, ar), cb);
    let fut = client.request(RPC, &FutureAttr::default(), |ar| Serialize::serialize(&2i64, ar)).unwrap();
    let f1 = peer.frames.recv_timeout(Duration::from_secs(3));
    let f2 = peer.frames.recv_timeout(Duration::from_secs(3));
    println!("[c4] request_async -> {}; server saw frames: {:?} {:?} (server never replies)", res(&r), f1.ok(), f2.ok());

    // Block the poll thread so the queued close job cannot run.
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    let started = Arc::new(AtomicBool::new(false));
    let finished = Arc::new(AtomicBool::new(false));
    let poll_tid: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let (st, fin, pt) = (started.clone(), finished.clone(), poll_tid.clone());
    let job: Arc<dyn Job> = Arc::new(OneTimeJob::new(Box::new(move || {
        *pt.lock().unwrap() = tid();
        st.store(true, Ordering::SeqCst);
        let _ = release_rx.lock().unwrap().recv_timeout(Duration::from_secs(10));
        fin.store(true, Ordering::SeqCst);
    })));
    poll.add(job);
    let blocked = wait_until(Duration::from_secs(3), || started.load(Ordering::SeqCst));
    println!("[c4] poll thread {} blocked in a job: {blocked}", poll_tid.lock().unwrap());

    inside_close.store(true, Ordering::SeqCst);
    client.close();
    inside_close.store(false, Ordering::SeqCst);
    let fut_ready = fut.ready();
    let poll_still_blocked = !finished.load(Ordering::SeqCst);
    println!("[c4] immediately after client.close() returned (poll thread still blocked={poll_still_blocked}):");
    for line in rec.lock().unwrap().iter() {
        println!("[c4]   {line}");
    }
    println!(
        "[c4]   async callback invocations={}; future ready={fut_ready} error={}",
        rec.lock().unwrap().len(),
        if fut_ready { fut.get_error_code() } else { -999 }
    );
    let _ = release_tx.send(());
    wait_until(Duration::from_secs(3), || finished.load(Ordering::SeqCst));
    std::thread::sleep(Duration::from_millis(200));
    println!("[c4] after releasing poll thread: async callback invocations={}", rec.lock().unwrap().len());
    drop(client);
    poll.shutdown();
}

// ---------------------------------------------------------------- claim 5
// A refused TCP connect writes no ERROR log line.
fn c5_child() {
    let port = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    println!("MARK log level now={} (DEBUG=4)", srpc::logging::Log::level_now());
    let poll = PollThread::create();
    let client = Client::create(poll.clone());
    let errs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let e2 = errs.clone();
    client.add_on_error(Box::new(move |e, msg: &str| e2.lock().unwrap().push(format!("{} {msg}", e as i32))));
    let addr = CString::new(format!("127.0.0.1:{port}")).unwrap();
    println!("MARK connecting to closed port 127.0.0.1:{port}");
    let rc = client.connect(addr.as_ptr(), true);
    std::thread::sleep(Duration::from_millis(200));
    println!("MARK connect rc={rc} on_error={:?}", errs.lock().unwrap());
    drop(client);
    poll.shutdown();
    println!("MARK control: emitting an ERROR line through srpc::logging::log_line");
    unsafe { srpc::logging::log_line(srpc::logging::Log::ERROR, 0, core::ptr::null(), "control error line") };
    println!("MARK end");
}

fn c5() {
    let exe = std::env::current_exe().unwrap();
    let out = std::process::Command::new(exe).arg("c5-child").output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    println!("[c5] child status={:?}", out.status);
    println!("[c5] ---- child stdout ----");
    for l in stdout.lines() {
        println!("[c5] | {l}");
    }
    println!("[c5] ---- child stderr ----");
    for l in stderr.lines() {
        println!("[c5] ! {l}");
    }
    let (before, after) = stdout.split_once("MARK control").unwrap_or((&stdout, ""));
    let e_before = before.lines().filter(|l| l.starts_with("E ")).count();
    let e_after = after.lines().filter(|l| l.starts_with("E ")).count();
    let e_stderr = stderr.lines().filter(|l| l.starts_with("E ") || l.contains("ERROR")).count();
    println!("[c5] ERROR ('E ') lines during refused connect: stdout={e_before} stderr={e_stderr}; control ERROR lines after marker={e_after}");
}

// ---------------------------------------------------------------- claim 6
// Zero-capacity queue with DROP_OLDEST admits one request.
fn c6() {
    for strategy in [OverflowStrategy::DROP_OLDEST, OverflowStrategy::DROP_NEWEST, OverflowStrategy::FAIL_FAST] {
        let name = match strategy {
            OverflowStrategy::DROP_OLDEST => "DROP_OLDEST",
            OverflowStrategy::DROP_NEWEST => "DROP_NEWEST",
            OverflowStrategy::FAIL_FAST => "FAIL_FAST",
        };
        let poll = PollThread::create();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = caddr(&listener);
        let client = Client::create(poll.clone());
        client.set_reconnect_policy(&ReconnectPolicy::no_retry());
        let rc = client.connect(addr.as_ptr(), true);
        let s1 = accept_peer(&listener, Duration::from_secs(3)).expect("accept");
        client.set_buffering_config(&BufferingConfig {
            behavior: DisconnectBehavior::QUEUE,
            max_pending: 0,
            default_ttl_ms: 30000,
            overflow: strategy,
            enabled: true,
        });
        s1.close();
        let down = wait_until(Duration::from_secs(3), || !client.connected());
        let r1 = client.request(RPC, &FutureAttr::default(), |ar| Serialize::serialize(&101i64, ar));
        let q1 = client.pending_request_count();
        let r2 = client.request(RPC, &FutureAttr::default(), |ar| Serialize::serialize(&102i64, ar));
        let q2 = client.pending_request_count();
        let r1_state = match &r1 {
            Ok(f) if f.ready() => format!("ready err={}", f.get_error_code()),
            Ok(_) => "pending".to_string(),
            Err(_) => "-".to_string(),
        };
        println!(
            "[c6:{name}] connect rc={rc}; max_pending=0; disconnected={down}; request#1 -> {} (queue len {q1}); request#2 -> {} (queue len {q2}); request#1 now: {r1_state}",
            res(&r1.as_ref().map(|_| ())),
            res(&r2.as_ref().map(|_| ())),
        );
        if q2 > 0 {
            let rr = client.reconnect(Default::default());
            let s2 = accept_peer(&listener, Duration::from_secs(3));
            let mut replayed = Vec::new();
            if let Some(s2) = &s2 {
                while let Ok((_, _, arg)) = s2.frames.recv_timeout(Duration::from_millis(500)) {
                    replayed.push(arg);
                }
            }
            println!("[c6:{name}] reconnect rc={rr}; server received replayed request args: {replayed:?}");
        }
        drop(r1);
        drop(r2);
        client.close();
        drop(client);
        poll.shutdown();
    }
}

// ---------------------------------------------------------------- claim 7
// FdSink::write_bytes aborts on EPIPE / EAGAIN.
unsafe extern "C" {
    fn fcntl(fd: i32, cmd: i32, ...) -> i32;
}
const F_GETFL: i32 = 3;
const F_SETFL: i32 = 4;
const O_NONBLOCK: i32 = 0o4000;

fn sigign_line() -> String {
    std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find(|l| l.starts_with("SigIgn"))
        .unwrap_or("")
        .to_string()
}

fn c7_child(mode: &str) {
    let _ = std::io::stdout().flush();
    match mode {
        "epipe" => {
            let (r, w) = std::io::pipe().unwrap();
            drop(r);
            println!("child: {} (bit 12 set => SIGPIPE ignored)", sigign_line());
            let mut sink = FdSink::new(w.as_raw_fd());
            let buf = [7u8; 16];
            println!("child: calling FdSink::write_bytes(16 bytes) on pipe with closed read end inside catch_unwind");
            let _ = std::io::stdout().flush();
            let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
                sink.write_bytes(buf.as_ptr(), buf.len())
            }));
            println!("child: write_bytes returned; caught_panic={}", out.is_err());
        }
        "eagain" => {
            // Show directly that this pipe yields EAGAIN once full.
            let (r0, mut w0) = std::io::pipe().unwrap();
            unsafe {
                let fl = fcntl(w0.as_raw_fd(), F_GETFL);
                fcntl(w0.as_raw_fd(), F_SETFL, fl | O_NONBLOCK);
            }
            let chunk = vec![0u8; 4096];
            let mut total = 0usize;
            let err = loop {
                match w0.write(&chunk) {
                    Ok(n) => total += n,
                    Err(e) => break e,
                }
            };
            println!("child: probe pipe: wrote {total} bytes then error {:?} (raw os error {:?})", err.kind(), err.raw_os_error());
            drop(r0);
            drop(w0);
            let (r, w) = std::io::pipe().unwrap();
            unsafe {
                let fl = fcntl(w.as_raw_fd(), F_GETFL);
                fcntl(w.as_raw_fd(), F_SETFL, fl | O_NONBLOCK);
            }
            let mut sink = FdSink::new(w.as_raw_fd());
            let buf = vec![9u8; 1 << 20];
            println!("child: calling FdSink::write_bytes(1 MiB) on a non-blocking pipe nobody reads, inside catch_unwind");
            let _ = std::io::stdout().flush();
            let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
                sink.write_bytes(buf.as_ptr(), buf.len())
            }));
            println!("child: write_bytes returned; caught_panic={}", out.is_err());
            drop(r);
        }
        "ok-blocking" => {
            let (mut r, w) = std::io::pipe().unwrap();
            let reader = std::thread::spawn(move || {
                let mut v = Vec::new();
                r.read_to_end(&mut v).unwrap();
                v.len()
            });
            let mut sink = FdSink::new(w.as_raw_fd());
            let buf = vec![9u8; 1 << 20];
            unsafe { sink.write_bytes(buf.as_ptr(), buf.len()) };
            drop(sink);
            drop(w);
            println!("child: CONTROL blocking pipe with reader: write_bytes(1 MiB) returned; reader got {} bytes", reader.join().unwrap());
        }
        "verify" => {
            // A real verification failure (FdSource EOF mid-value) is a catchable panic.
            let (r, mut w) = std::io::pipe().unwrap();
            w.write_all(&[1u8, 2u8]).unwrap();
            drop(w);
            let mut source = FdSource::new(r.as_raw_fd());
            let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut ar = BinaryReadArchive::new(unsafe { make_source_proxy_fd(&raw mut source) });
                let mut v = 0i64;
                Deserialize::deserialize(&mut v, &mut ar);
                v
            }));
            println!("child: CONTROL verify failure (FdSource EOF after 2 of 8 bytes): caught_panic={}", out.is_err());
        }
        _ => unreachable!(),
    }
}

fn c7() {
    use std::os::unix::process::ExitStatusExt;
    let exe = std::env::current_exe().unwrap();
    for mode in ["epipe", "eagain", "ok-blocking", "verify"] {
        let mut child = std::process::Command::new(&exe)
            .arg("c7-child")
            .arg(mode)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let status = loop {
            if let Some(s) = child.try_wait().unwrap() {
                break Some(s);
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                break None;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let mut so = String::new();
        let mut se = String::new();
        child.stdout.take().unwrap().read_to_string(&mut so).unwrap();
        child.stderr.take().unwrap().read_to_string(&mut se).unwrap();
        match status {
            Some(s) => println!("[c7:{mode}] exit status={s:?} code={:?} signal={:?} (SIGABRT=6)", s.code(), s.signal()),
            None => println!("[c7:{mode}] TIMED OUT (killed)"),
        }
        for l in so.lines() {
            println!("[c7:{mode}] | {l}");
        }
        for l in se.lines().take(12) {
            println!("[c7:{mode}] ! {l}");
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(|s| s.as_str()) {
        Some("c1") => c1(),
        Some("c2a") => c2a(),
        Some("c2b") => c2b(),
        Some("c3") => c3(),
        Some("c4") => c4(),
        Some("c5") => c5(),
        Some("c5-child") => c5_child(),
        Some("c6") => c6(),
        Some("c7") => c7(),
        Some("c7-child") => c7_child(&args[2]),
        _ => eprintln!("usage: repro <c1|c2a|c2b|c3|c4|c5|c6|c7>"),
    }
}
