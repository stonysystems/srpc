// Claim (2): ex-cpp/F8 (server replies 22) vs c13/F1 (server panics).
// usage: t_short <book|control|plain|fast> <server-log-path>
// The server runs in a forked child (forked before any thread exists) so a
// server-side abort is observable as the child's wait status.
#include "common.hpp"
#include <fcntl.h>
#include <signal.h>
#include <sys/wait.h>

import srpc.request_options;

using namespace srpc;
using namespace cdc;

static bool g_reaped = false;
static void describe_child(pid_t pid, const char* when) {
    if (g_reaped) { OUT("[%s] server child %d: already reaped (dead)\n", when, (int)pid); return; }
    int st = 0;
    pid_t r = waitpid(pid, &st, WNOHANG);
    if (r == pid) g_reaped = true;
    if (r == 0) {
        OUT("[%s] server child %d: ALIVE\n", when, (int)pid);
    } else if (r == pid) {
        if (WIFSIGNALED(st)) OUT("[%s] server child %d: KILLED by signal %d (%s)\n", when, (int)pid, WTERMSIG(st), strsignal(WTERMSIG(st)));
        else if (WIFEXITED(st)) OUT("[%s] server child %d: EXITED status %d\n", when, (int)pid, WEXITSTATUS(st));
    } else {
        OUT("[%s] waitpid error\n", when);
    }
}

static int32_t sum_ok(const std::string& addr) {
    auto poll = PollThread::create();
    auto cl = Client::create(poll.clone());
    int32_t out = INT32_MIN;
    if (cl->connect(reinterpret_cast<const int8_t*>(addr.c_str()), true) != 0) {
        OUT("fresh client: connect FAILED\n");
    } else {
        ProbeProxy proxy(const_cast<Client*>(cl.get()));
        ProbeProxy::RpcSumRequest req{};
        req.a = 1; req.b = 2; req.c = 3;
        auto r = proxy.sum(req);
        if (r.is_ok()) out = r.unwrap().result;
        else OUT("fresh client: sum err=%d\n", r.unwrap_err());
    }
    cl->close();
    poll->shutdown();
    return out;
}

int main(int argc, char** argv) {
    if (argc < 3) return 2;
    std::string sc = argv[1];
    int pfd[2];
    if (pipe(pfd) != 0) return 2;
    pid_t pid = fork();
    if (pid == 0) {
        // ---- server child ----
        close(pfd[0]);
        int fd = open(argv[2], O_WRONLY | O_CREAT | O_TRUNC, 0644);
        dup2(fd, 1); dup2(fd, 2);
        auto poll = PollThread::create();
        auto svr = Server::new_(rusty::Some(poll.clone()));
        svr.reg_service_typed(rusty::make_box<ProbeImpl>());
        if (svr.start(reinterpret_cast<const int8_t*>("127.0.0.1:0")) != 0) _exit(9);
        int32_t port = svr.get_bound_port();
        (void)!write(pfd[1], &port, sizeof port);
        close(pfd[1]);
        for (;;) pause();
    }
    close(pfd[1]);
    int32_t port = 0;
    if (read(pfd[0], &port, sizeof port) != sizeof port) { OUT("no port from child\n"); return 2; }
    std::string addr = addr_for(port);
    OUT("server child pid=%d port=%d scenario=%s\n", (int)pid, port, sc.c_str());

    {
        auto poll = PollThread::create();
        auto cl = Client::create(poll.clone());
        if (cl->connect(reinterpret_cast<const int8_t*>(addr.c_str()), true) != 0) { OUT("connect failed\n"); return 2; }
        int32_t a = 1, b = 2, c = 3;
        auto t0 = std::chrono::steady_clock::now();
        int32_t code = INT32_MIN;
        if (sc == "book" || sc == "control") {
            // docs/srpc-cpp-book.md:2778-2790, completed with `int32_t a`.
            auto opts = RequestOptions::defaults();
            opts.timeout_ms = 500;

            auto fu = (sc == "book")
                ? cl->request_with_options(ProbeService::SUM, opts,
                    [&](BinaryWriteArchive& m) { srpc::Serialize_::serialize(a, m); })
                : cl->request_with_options(ProbeService::SUM, opts,
                    [&](BinaryWriteArchive& m) { srpc::Serialize_::serialize(a, m);
                                                 srpc::Serialize_::serialize(b, m);
                                                 srpc::Serialize_::serialize(c, m); });
            OUT("request_with_options is_ok=%d\n", (int)fu.is_ok());
            auto f = fu.unwrap();
            auto wait_opts = opts;
            wait_opts.timeout_ms = 5000;
            f->set_options(wait_opts);
            f->wait_with_options();
            code = f->get_error_code();
            if (code == 0) {
                int32_t result = INT32_MIN;
                deserialize_from(f->get_reply(), result);
                OUT("reply result=%d\n", result);
            }
        } else if (sc == "plain" || sc == "fast") {
            int32_t id = (sc == "plain") ? (int32_t)ProbeService::SUM : (int32_t)ProbeService::FSUM;
            auto r = cl->request(id, FutureAttr{}, [&](BinaryWriteArchive& m) { srpc::Serialize_::serialize(a, m); });
            OUT("request is_ok=%d\n", (int)r.is_ok());
            auto f = r.unwrap();
            code = f->get_error_code();
        }
        auto ms = std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now() - t0).count();
        OUT("client: get_error_code=%d after %lld ms\n", code, (long long)ms);
        std::this_thread::sleep_for(300ms);
        describe_child(pid, "after truncated request");
        cl->close();
        poll->shutdown();
    }
    int32_t again = sum_ok(addr);
    OUT("fresh client well-formed sum(1,2,3) -> %d\n", again);
    describe_child(pid, "end");
    if (!g_reaped) { kill(pid, SIGKILL); waitpid(pid, nullptr, 0); }
    return 0;
}
