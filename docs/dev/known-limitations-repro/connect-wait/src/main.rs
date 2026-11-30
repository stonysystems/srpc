// Reproduction for audit findings imp-transport/F1, imp-build-gates/F2 and
// gap-transport/V1: the TCP connect wait (srpc_tcp_wait_writable_once in
// rpc/srpc_connect.c) uses select()/FD_SET on the connecting socket.
//
// Every mode runs in its own process (the driver script re-executes this
// binary per case under `timeout -s KILL`), because the high-fd cases may
// crash or corrupt state.
//
//   connsel factory <target_fd> <timeout_ms> <accepting|fullbacklog> <devnull|piperd>
//       TcpFactory::connect through the real srpc library, with the socket
//       landing on <target_fd> (lower descriptors filled contiguously).
//       target_fd 0 = do not fill (control).
//   connsel client <target_fd>
//       Server::start + Client::connect (default TcpFactory, 5000 ms timeout)
//       + one fast RPC, with the client socket landing on <target_fd>.
//   connsel eintr <signal|nosignal> <timeout_ms>
//       TcpFactory::connect to a full-backlog listener on a low fd; with
//       `signal`, SIGUSR1 (handler installed) is sent to the connecting thread
//       200 ms into the wait.
#![allow(unsafe_code)]

use srpc::channel::ChannelError;
use srpc::client::{deserialize_from, Client, FutureAttr};
use srpc::reactor::PollThread;
use srpc::serializable::{BinaryReadArchive, BinaryWriteArchive, Deserialize, Serialize};
use srpc::server::{Request, Server, ServerReplyFn, Service, WeakServerConnection};
use srpc::tcp_channel::TcpFactory;
use std::ffi::CString;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::os::fd::AsRawFd;
use std::os::unix::thread::JoinHandleExt;
use std::sync::Arc;
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn listen(fd: i32, backlog: i32) -> i32;
    fn dup(fd: i32) -> i32;
    fn close(fd: i32) -> i32;
    fn fcntl(fd: i32, cmd: i32, arg: i32) -> i32;
    fn pipe(fds: *mut i32) -> i32;
    fn open(path: *const std::ffi::c_char, flags: i32, ...) -> i32;
    fn getrlimit(resource: i32, limit: *mut RLimit) -> i32;
    fn setrlimit(resource: i32, limit: *const RLimit) -> i32;
    fn getpeername(fd: i32, address: *mut u8, length: *mut u32) -> i32;
    fn signal(signum: i32, handler: extern "C" fn(i32)) -> usize;
    fn pthread_kill(thread: u64, sig: i32) -> i32;
}

#[repr(C)]
struct RLimit {
    cur: u64,
    max: u64,
}

const RLIMIT_NOFILE: i32 = 7;
const F_DUPFD: i32 = 0;
const O_RDWR: i32 = 2;
const SIGUSR1: i32 = 10;

fn raise_nofile() -> (u64, u64) {
    let mut limit = RLimit { cur: 0, max: 0 };
    assert_eq!(unsafe { getrlimit(RLIMIT_NOFILE, &mut limit) }, 0);
    let before = (limit.cur, limit.max);
    limit.cur = limit.max;
    assert_eq!(unsafe { setrlimit(RLIMIT_NOFILE, &limit) }, 0);
    before
}

fn lowest_free_fd() -> i32 {
    let probe = unsafe { fcntl(0, F_DUPFD, 0) };
    assert!(probe >= 0);
    unsafe { close(probe) };
    probe
}

/// Fills descriptors contiguously until the next free one is `target`.
fn fill_to(target: i32, pipe_fillers: bool) -> i32 {
    let seed = if pipe_fillers {
        let mut fds = [0i32; 2];
        assert_eq!(unsafe { pipe(fds.as_mut_ptr()) }, 0);
        unsafe { close(fds[1]) }; // keep the read end only: never writable
        fds[0]
    } else {
        unsafe { open(c"/dev/null".as_ptr(), O_RDWR) }
    };
    assert!(seed >= 0);
    let mut count = 0;
    while lowest_free_fd() < target {
        assert!(unsafe { dup(seed) } >= 0);
        count += 1;
    }
    count
}

fn fd_kind(fd: i32) -> String {
    std::fs::read_link(format!("/proc/self/fd/{fd}"))
        .map(|p| p.display().to_string())
        .unwrap_or_else(|e| format!("<{e}>"))
}

fn peer_connected(fd: i32) -> bool {
    let mut storage = [0u8; 128];
    let mut length = storage.len() as u32;
    unsafe { getpeername(fd, storage.as_mut_ptr(), &mut length) == 0 }
}

fn listener(full_backlog: bool) -> (TcpListener, Option<TcpStream>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    if full_backlog {
        // As rpc/tcp_channel.rs native_connect_tests does: backlog 0 admits
        // one completed connection; keep it queued so the next cannot finish.
        assert_eq!(unsafe { listen(listener.as_raw_fd(), 0) }, 0);
        let queued = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        (listener, Some(queued))
    } else {
        (listener, None)
    }
}

fn mode_factory(args: &[String]) {
    let target: i32 = args[0].parse().unwrap();
    let timeout_ms: i32 = args[1].parse().unwrap();
    let full_backlog = args[2] == "fullbacklog";
    let pipe_fillers = args[3] == "piperd";
    let limits = raise_nofile();
    let poll = PollThread::create();
    let (listener, _queued) = listener(full_backlog);
    let address = listener.local_addr().unwrap().to_string();
    let mut factory = TcpFactory::new(poll.clone());
    factory.set_connect_timeout_ms(timeout_ms);
    let factory = Arc::new(factory);
    let filled = if target > 0 { fill_to(target, pipe_fillers) } else { 0 };
    let next = lowest_free_fd();
    println!(
        "SETUP nofile_before={:?} filled={} next_fd={} listener={} fillers={} timeout_ms={}",
        limits, filled, next, args[2], args[3], timeout_ms
    );
    let start = Instant::now();
    let result = factory.connect(&address);
    let elapsed = start.elapsed();
    let kind = fd_kind(next);
    let connected = kind.starts_with("socket:") && peer_connected(next);
    listener.set_nonblocking(true).unwrap();
    let deadline = Instant::now() + Duration::from_millis(500);
    let mut accepted = false;
    while Instant::now() < deadline {
        match listener.accept() {
            Ok(_) => {
                accepted = true;
                break;
            }
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    println!(
        "RESULT mode=factory socket_fd={} error={:?} has_connection={} elapsed_ms={} fd_after={} peer_connected={} listener_accepted_new={}",
        next,
        result.error,
        result.connection.is_some(),
        elapsed.as_millis(),
        kind,
        connected,
        accepted
    );
    drop(result);
    poll.shutdown();
    println!("DONE");
}

const FAST_RPC: i32 = 0x00E0_0052;

struct EchoService;

impl Service for EchoService {
    fn __reg_to__(&mut self, server: &mut Server, index: usize) -> i32 {
        server.reg_fast_rpc(FAST_RPC, index)
    }

    fn __dispatch__(&self, rpc_id: i32, mut request: Box<Request>, connection: WeakServerConnection) {
        assert_eq!(rpc_id, FAST_RPC);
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

fn mode_client(args: &[String]) {
    let target: i32 = args[0].parse().unwrap();
    let limits = raise_nofile();
    let server_poll = PollThread::create();
    let client_poll = PollThread::create();
    let mut server = Server::new(Some(server_poll.clone()));
    server.reg_service(Box::new(EchoService));
    assert_eq!(unsafe { server.start(c"127.0.0.1:0".as_ptr()) }, 0);
    let address = CString::new(format!("127.0.0.1:{}", server.get_bound_port())).unwrap();
    let client = Client::create(client_poll.clone());
    let filled = if target > 0 { fill_to(target, false) } else { 0 };
    let next = lowest_free_fd();
    println!("SETUP nofile_before={:?} filled={} next_fd={} (default TcpFactory, 5000 ms)", limits, filled, next);
    let start = Instant::now();
    let rc = client.connect(address.as_ptr(), true);
    let elapsed = start.elapsed();
    println!(
        "RESULT mode=client connect_rc={} elapsed_ms={} fd_after={} peer_connected={}",
        rc,
        elapsed.as_millis(),
        fd_kind(next),
        peer_connected(next)
    );
    if rc == 0 {
        let future = client
            .request(FAST_RPC, &FutureAttr::default(), |ar| Serialize::serialize(&41i64, ar))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while !future.ready() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        if future.ready() {
            let mut reply = 0i64;
            if future.get_error_code() == 0 {
                deserialize_from(future.get_reply(), &mut reply);
            }
            println!("RPC ready error_code={} reply={}", future.get_error_code(), reply);
        } else {
            println!("RPC not ready after 3 s");
        }
    }
    drop(client);
    client_poll.shutdown();
    drop(server);
    server_poll.shutdown();
    println!("DONE");
}

extern "C" fn on_sigusr1(_: i32) {}

fn mode_eintr(args: &[String]) {
    let send_signal = args[0] == "signal";
    let timeout_ms: i32 = args[1].parse().unwrap();
    // glibc's signal() installs the handler with SA_RESTART; select(2) is
    // still never restarted after a handler (signal(7)).
    unsafe { signal(SIGUSR1, on_sigusr1) };
    let poll = PollThread::create();
    let (listener, _queued) = listener(true);
    let address = listener.local_addr().unwrap().to_string();
    let mut factory = TcpFactory::new(poll.clone());
    factory.set_connect_timeout_ms(timeout_ms);
    let factory = Arc::new(factory);
    let worker_factory = factory.clone();
    let worker = std::thread::spawn(move || {
        let start = Instant::now();
        let result = worker_factory.connect(&address);
        (result.error, result.connection.is_some(), start.elapsed())
    });
    if send_signal {
        std::thread::sleep(Duration::from_millis(200));
        let rc = unsafe { pthread_kill(worker.as_pthread_t() as u64, SIGUSR1) };
        println!("SIGNAL sent SIGUSR1 to connecting thread at ~200 ms, pthread_kill rc={rc}");
    }
    let (error, has_connection, elapsed) = worker.join().unwrap();
    println!(
        "RESULT mode=eintr signal={} timeout_ms={} error={:?} has_connection={} elapsed_ms={} (Timeout would be {:?})",
        send_signal,
        timeout_ms,
        error,
        has_connection,
        elapsed.as_millis(),
        ChannelError::Timeout
    );
    poll.shutdown();
    println!("DONE");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("factory") => mode_factory(&args[1..]),
        Some("client") => mode_client(&args[1..]),
        Some("eintr") => mode_eintr(&args[1..]),
        _ => {
            eprintln!("usage: connsel factory|client|eintr ...");
            std::process::exit(2);
        }
    }
}
