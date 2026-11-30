// Read-first findings outside the five numbered items:
//   c06/F1, gap-driver/F2  -- re-adding the same OneTimeJob
//   c07/F1                 -- FutureAttr callback thread / timeout gating
// usage: t_extra <job-readd|attr-close|attr-timeout>
#include "common.hpp"
#include <fstream>
#include <future>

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

static long ctxt_switches(long t) {
    std::ifstream f("/proc/self/task/" + std::to_string(t) + "/status");
    std::string line;
    long v = -1, nv = -1;
    while (std::getline(f, line)) {
        if (line.rfind("voluntary_ctxt_switches:", 0) == 0) v = std::stol(line.substr(24));
        if (line.rfind("nonvoluntary_ctxt_switches:", 0) == 0) nv = std::stol(line.substr(27));
    }
    return v + nv;
}

template <class F>
static void on_poll(const rusty::Arc<PollThread>& poll, F f) {
    auto done = std::make_shared<std::atomic<bool>>(false);
    auto job = rusty::Arc<OneTimeJob>::new_(OneTimeJob::new_([f, done]() mutable { f(); done->store(true); }));
    poll->add(job);
    if (!wait_until([&] { return done->load(); })) OUT("job did not run!\n");
}

int main(int argc, char** argv) {
    if (argc < 2) return 2;
    std::string sc = argv[1];

    if (sc == "job-readd") {
        auto poll = PollThread::create();
        std::atomic<long> ptid{0};
        on_poll(poll, [&] { ptid = tid(); });
        std::this_thread::sleep_for(200ms);
        long c0 = ctxt_switches(ptid); std::this_thread::sleep_for(1000ms); long c1 = ctxt_switches(ptid);
        OUT("idle poll thread: %ld context switches in 1 s (baseline)\n", c1 - c0);

        std::atomic<int> runs{0};
        auto job = rusty::Arc<OneTimeJob>::new_(OneTimeJob::new_([&runs]() { runs.fetch_add(1); }));
        poll->add(job.clone());
        wait_until([&] { return runs.load() == 1; });
        OUT("first submission: runs=%d ready_=%d done_=%d\n", runs.load(), (int)job->ready_, (int)job->done_);
        poll->add(job.clone());              // the same Arc, submitted again
        std::this_thread::sleep_for(200ms);
        long c2 = ctxt_switches(ptid); std::this_thread::sleep_for(1000ms); long c3 = ctxt_switches(ptid);
        OUT("after re-adding the same OneTimeJob: runs=%d ; poll thread %ld context switches in 1 s\n", runs.load(), c3 - c2);
        // (PollThread exposes no RemoveJob in C++; the job stays queued until shutdown.)

        // Control: a NEW OneTimeJob per submission runs each time.
        std::atomic<int> runs2{0};
        for (int i = 0; i < 3; ++i) {
            poll->add(rusty::Arc<OneTimeJob>::new_(OneTimeJob::new_([&runs2]() { runs2.fetch_add(1); })));
        }
        wait_until([&] { return runs2.load() == 3; }, 1000ms);
        OUT("control: three distinct OneTimeJobs -> runs=%d\n", runs2.load());

        // Two submissions of one Arc while the poll thread is parked.
        auto release = std::make_shared<std::promise<void>>();
        auto released = release->get_future().share();
        std::atomic<bool> entered{false};
        poll->add(rusty::Arc<OneTimeJob>::new_(OneTimeJob::new_([&entered, released]() { entered = true; released.wait(); })));
        wait_until([&] { return entered.load(); });
        std::atomic<int> runs3{0};
        auto j3 = rusty::Arc<OneTimeJob>::new_(OneTimeJob::new_([&runs3]() { runs3.fetch_add(1); }));
        poll->add(j3.clone());
        poll->add(j3.clone());
        release->set_value();
        std::this_thread::sleep_for(300ms);
        OUT("two submissions of one Arc before it ran -> runs=%d\n", runs3.load());
        poll->shutdown();
        return 0;
    }

    auto spoll = PollThread::create();
    auto cpoll = PollThread::create();
    std::optional<Server> server;
    server.emplace(Server::new_(rusty::Some(spoll.clone())));
    server->reg_service_typed(rusty::make_box<ProbeImpl>());
    if (server->start(reinterpret_cast<const int8_t*>("127.0.0.1:0")) != 0) return 3;
    auto client = Client::create(cpoll.clone());
    auto addr = addr_for(server->get_bound_port());
    if (client->connect(reinterpret_cast<const int8_t*>(addr.c_str()), true) != 0) return 3;
    std::atomic<long> ctid{0};
    on_poll(cpoll, [&] { ctid = tid(); });
    const long main_tid = tid();

    std::atomic<int> cb_count{0};
    std::atomic<long> cb_tid{0};
    std::atomic<int> cb_code{-1};
    std::atomic<bool> in_close{false};
    std::atomic<int> cb_during_close{-1};
    FutureAttr attr{FutureCallback::from_callable([&](rusty::Arc<Future> f) {
        cb_tid = tid();
        cb_code = f->get_error_code();
        cb_during_close = in_close.load() ? 1 : 0;
        cb_count.fetch_add(1);
    })};
    auto park_req = [&](int x) {
        return client->request(ProbeService::PARK, attr, [x](BinaryWriteArchive& m) { Serialize_::serialize(x, m); }).unwrap();
    };
    auto parked_n = [](size_t n) { return wait_until([n] { std::lock_guard<std::mutex> g(g_park_mu); return g_parked.size() == n; }); };
    OUT("main tid=%ld client poll tid=%ld\n", main_tid, ctid.load());

    if (sc == "attr-close") {
        auto fu = park_req(1);
        OUT("parked=%d\n", (int)parked_n(1));
        in_close = true;
        client->close();
        in_close = false;
        OUT("after close(): cb_count=%d cb_tid=%ld (main=%ld, client poll=%ld) cb_code=%d ran_inside_close=%d\n",
            cb_count.load(), cb_tid.load(), main_tid, ctid.load(), cb_code.load(), cb_during_close.load());
    } else if (sc == "attr-timeout") {
        // Control: no wait before the reply arrives.
        auto f1 = park_req(1);
        OUT("control parked=%d\n", (int)parked_n(1));
        on_poll(spoll, [] { std::lock_guard<std::mutex> g(g_park_mu); g_parked[0].reply(); });
        wait_until([&] { return cb_count.load() == 1; }, 1000ms);
        OUT("control (no prior wait): cb_count=%d cb_tid=%ld (client poll=%ld) code=%d\n", cb_count.load(), cb_tid.load(), ctid.load(), cb_code.load());
        // Case: a default 1 s wait expires first, then the reply arrives.
        cb_count = 0; cb_tid = 0;
        auto f2 = park_req(2);
        OUT("case parked=%d\n", (int)parked_n(2));
        auto t0 = std::chrono::steady_clock::now();
        int code = f2->get_error_code();
        auto ms = std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now() - t0).count();
        OUT("get_error_code() before reply -> %d after %lld ms\n", code, (long long)ms);
        on_poll(spoll, [] { std::lock_guard<std::mutex> g(g_park_mu); g_parked[1].reply(); });
        std::this_thread::sleep_for(500ms);
        OUT("after the late reply: cb_count=%d ready()=%d get_error_code()=%d\n", cb_count.load(), (int)f2->ready(), f2->get_error_code());
        client->close();
        OUT("after close(): cb_count=%d\n", cb_count.load());
    }
    client->close();
    server.reset();
    { std::lock_guard<std::mutex> g(g_park_mu); g_parked.clear(); }
    cpoll->shutdown();
    spoll->shutdown();
    return 0;
}
