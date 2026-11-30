// Claim (4): imp-build-gates/F3, c06/F9 -- the generated async/defer wrappers
// hand the handler `const Req&` to a wrapper-stack local.
// usage: t_async <async|defer>
// Built twice: plain (t_async) and with -fsanitize=address (t_async_asan, same source).
#include "common.hpp"

using namespace srpc;
using namespace cdc;

template <class P>
static bool wait_until(P p, std::chrono::milliseconds budget = 3000ms) {
    auto deadline = std::chrono::steady_clock::now() + budget;
    while (std::chrono::steady_clock::now() < deadline) {
        if (p()) return true;
        std::this_thread::sleep_for(1ms);
    }
    return false;
}

static void dump_slot(int i) {
    AsyncSlot& s = g_slots[i];
    bool in_stack = s.req_addr >= s.stack_lo && s.req_addr < s.stack_hi;
    OUT("slot %d: entry_tid=%ld resume_tid=%ld\n", i, s.entry_tid, s.resume_tid);
    OUT("slot %d: &req=0x%lx  poll-thread stack=[0x%lx,0x%lx) -> &req %s the poll thread's stack\n",
        i, (unsigned long)s.req_addr, (unsigned long)s.stack_lo, (unsigned long)s.stack_hi, in_stack ? "IS ON" : "is NOT on");
    OUT("slot %d: frame@entry=0x%lx frame@resume=0x%lx ; &req %s frame@resume (stack grows down: below => popped region)\n",
        i, (unsigned long)s.entry_frame, (unsigned long)s.resume_frame,
        s.req_addr < s.resume_frame ? "is BELOW" : "is ABOVE");
    OUT("slot %d: req.v read at entry=%d, req.v read after resume=%d\n", i, s.value_at_entry, s.value_after_resume);
}

int main(int argc, char** argv) {
    if (argc < 2) return 2;
    std::string sc = argv[1];
    auto spoll = PollThread::create();
    auto cpoll = PollThread::create();
    std::optional<Server> server;
    server.emplace(Server::new_(rusty::Some(spoll.clone())));
    server->reg_service_typed(rusty::make_box<ProbeImpl>());
    if (server->start(reinterpret_cast<const int8_t*>("127.0.0.1:0")) != 0) return 3;
    auto client = Client::create(cpoll.clone());
    auto addr = addr_for(server->get_bound_port());
    if (client->connect(reinterpret_cast<const int8_t*>(addr.c_str()), true) != 0) return 3;
    ProbeProxy proxy(const_cast<Client*>(client.get()));

    if (sc == "async" || sc == "async-copyonly") {
        const int sign = (sc == "async") ? 1 : -1;   // copyonly: handler reads req only before suspending
        ProbeProxy::RpcAgetRequest r1{}; r1.v = 111 * sign;
        ProbeProxy::RpcAgetRequest r2{}; r2.v = 222 * sign;
        auto f1 = proxy.async_aget(r1).unwrap();
        OUT("req#1 (v=111) sent; parked=%d\n", (int)wait_until([] { return g_slots[0].gate.parked(); }));
        std::this_thread::sleep_for(50ms);   // the wrapper has returned to the reader task by now
        auto f2 = proxy.async_aget(r2).unwrap();
        OUT("req#2 (v=222) sent; parked=%d\n", (int)wait_until([] { return g_slots[1].gate.parked(); }));
        std::this_thread::sleep_for(50ms);
        OUT("opening gate #1 (resumes handler #1, which now reads req.v)\n");
        g_slots[0].gate.open();
        auto res1 = f1.resolve();
        if (res1.is_ok()) { auto v = res1.unwrap(); OUT("reply#1: before(copied)=%d after(req.v)=%d\n", v.before, v.after); }
        else OUT("reply#1 err=%d\n", res1.unwrap_err());
        g_slots[1].gate.open();
        auto res2 = f2.resolve();
        if (res2.is_ok()) { auto v = res2.unwrap(); OUT("reply#2: before(copied)=%d after(req.v)=%d\n", v.before, v.after); }
        else OUT("reply#2 err=%d\n", res2.unwrap_err());
        dump_slot(0);
        dump_slot(1);
    } else if (sc == "defer") {
        ProbeProxy::RpcDgetRequest d{}; d.v = 333;
        auto fd = proxy.async_dget(d).unwrap();
        OUT("dget(v=333) sent; parked=%d\n", (int)wait_until([] { std::lock_guard<std::mutex> g(g_park_mu); return !g_parked.empty(); }));
        std::this_thread::sleep_for(50ms);
        // Churn the server with another fiber-dispatched request.
        ProbeProxy::RpcSumRequest s{}; s.a = 7000; s.b = 70; s.c = 7;
        auto sr = proxy.sum(s);
        OUT("sum(7000,70,7) -> %d\n", sr.is_ok() ? sr.unwrap().result : -1);
        std::atomic<bool> done{false};
        auto job = rusty::Arc<OneTimeJob>::new_(OneTimeJob::new_([&done]() {
            const ProbeProxy::RpcDgetRequest* p = nullptr;
            int at_entry = 0;
            { std::lock_guard<std::mutex> g(g_dget_mu); p = g_dget_req_ptr; at_entry = g_dget_value_at_entry; }
            OUT("[server poll thread, after handler returned] retained &req=%p; value at entry=%d\n", (const void*)p, at_entry);
            int later = p->v;   // read through the retained reference
            OUT("[server poll thread] req.v read through retained reference=%d\n", later);
            std::lock_guard<std::mutex> g(g_park_mu);
            g_parked.back().reply_error(later == 333 ? 1 : 2);
            done.store(true);
        }));
        spoll->add(job);
        wait_until([&] { return done.load(); });
        OUT("dget client error code=%d (1 = value intact, 2 = value changed)\n", fd.get_error_code());
    }
    client->close();
    server.reset();
    { std::lock_guard<std::mutex> g(g_park_mu); g_parked.clear(); }
    cpoll->shutdown();
    spoll->shutdown();
    return 0;
}
