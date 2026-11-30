// Claim (5): c05/F4 -- on a live Server, a WeakServerConnection still upgrades
// after the connection closed, and a reply through it is dropped silently.
// usage: t_weak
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

// Run f on the server poll thread and wait for it.
template <class F>
static void on_poll(const rusty::Arc<PollThread>& poll, F f) {
    auto done = std::make_shared<std::atomic<bool>>(false);
    auto job = rusty::Arc<OneTimeJob>::new_(OneTimeJob::new_([f, done]() mutable { f(); done->store(true); }));
    poll->add(job);
    if (!wait_until([&] { return done->load(); })) OUT("job did not run!\n");
}

static void probe_upgrade(const char* label) {
    WeakServerConnection w = [] { std::lock_guard<std::mutex> g(g_park_mu); return g_held_weak[0]; }();
    auto o = w.upgrade();
    if (o.is_some()) {
        auto s = o.unwrap();
        OUT("[%s] upgrade: SOME  connected()=%d is_closed()=%d\n", label, (int)s->connected(), (int)s->is_closed());
    } else {
        OUT("[%s] upgrade: NONE\n", label);
    }
}

int main() {
    auto spoll = PollThread::create();
    auto cpoll = PollThread::create();
    std::optional<Server> server;
    server.emplace(Server::new_(rusty::Some(spoll.clone())));
    server->reg_service_typed(rusty::make_box<ProbeImpl>());
    if (server->start(reinterpret_cast<const int8_t*>("127.0.0.1:0")) != 0) return 3;
    auto client = Client::create(cpoll.clone());
    auto addr = addr_for(server->get_bound_port());
    if (client->connect(reinterpret_cast<const int8_t*>(addr.c_str()), true) != 0) return 3;

    // One raw `hold` request (parks Box<Request> + WeakServerConnection) and
    // two `park` requests (each parks a DeferredReply).
    auto fh = client->request(ProbeService::HOLD, FutureAttr{}, [](BinaryWriteArchive& m) { int32_t x = 5; Serialize_::serialize(x, m); }).unwrap();
    auto fp1 = client->request(ProbeService::PARK, FutureAttr{}, [](BinaryWriteArchive& m) { int32_t x = 1; Serialize_::serialize(x, m); }).unwrap();
    auto fp2 = client->request(ProbeService::PARK, FutureAttr{}, [](BinaryWriteArchive& m) { int32_t x = 2; Serialize_::serialize(x, m); }).unwrap();
    bool parked = wait_until([] { std::lock_guard<std::mutex> g(g_park_mu); return g_held_count.load() == 1 && g_parked.size() == 2; });
    OUT("parked hold+2 defers: %d\n", (int)parked);

    on_poll(spoll, [] { probe_upgrade("A: before close, server poll thread"); });

    OUT("client->close()\n");
    client->close();
    bool server_saw_close = wait_until([] {
        WeakServerConnection w = [] { std::lock_guard<std::mutex> g(g_park_mu); return g_held_weak[0]; }();
        auto o = w.upgrade();
        return o.is_some() && o.unwrap()->is_closed();   // the Arc is dropped at the end of this statement
    });
    OUT("server observed close (is_closed()==1 through an upgraded handle): %d\n", (int)server_saw_close);
    std::this_thread::sleep_for(100ms);

    on_poll(spoll, [] {
        probe_upgrade("B: after close, Server alive, server poll thread");
        OUT("=== BEGIN B: ServerConnection::reply through the upgraded handle ===\n");
        WeakServerConnection w = [] { std::lock_guard<std::mutex> g(g_park_mu); return g_held_weak[0]; }();
        auto o = w.upgrade();
        if (o.is_some()) {
            auto s = o.unwrap();
            try {
                std::lock_guard<std::mutex> g(g_park_mu);
                const_cast<ServerConnection&>(*s).reply(*g_held_reqs[0], 0, ServerReplyFn{[](BinaryWriteArchive& out) {
                    int32_t y = 50; Serialize_::serialize(y, out);
                }});
                OUT("reply() returned normally (void; no status available)\n");
            } catch (...) {
                OUT("reply() threw %s\n", current_exception_type_name());
            }
        }
        OUT("=== END B ===\n");
        OUT("=== BEGIN B2: DeferredReply::reply() (parked #1) ===\n");
        {
            std::lock_guard<std::mutex> g(g_park_mu);
            g_parked[0].reply();
        }
        OUT("=== END B2 ===\n");
    });

    OUT("destroying Server\n");
    server.reset();
    std::this_thread::sleep_for(100ms);
    on_poll(spoll, [] {
        probe_upgrade("C: after Server destroyed, server poll thread");
        OUT("=== BEGIN C2: DeferredReply::reply() (parked #2) ===\n");
        {
            std::lock_guard<std::mutex> g(g_park_mu);
            g_parked[1].reply();
        }
        OUT("=== END C2 ===\n");
    });

    { std::lock_guard<std::mutex> g(g_park_mu); g_parked.clear(); g_held_reqs.clear(); g_held_weak.clear(); }
    cpoll->shutdown();
    spoll->shutdown();
    return 0;
}
