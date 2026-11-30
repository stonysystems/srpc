// Claims (1) c04b/F1 and (3) c03/F8, c04b/F14.
// usage: t_decode <scenario>
#include "common.hpp"

using Sum = cdc::ProbeService;

struct Rig {
    rusty::Arc<srpc::PollThread> spoll = srpc::PollThread::create();
    rusty::Arc<srpc::PollThread> cpoll = srpc::PollThread::create();
    std::optional<srpc::Server> server;
    rusty::Arc<srpc::Client> client = srpc::Client::create(cpoll.clone());
    Rig() {
        server.emplace(srpc::Server::new_(rusty::Some(spoll.clone())));
        server->reg_service_typed(rusty::make_box<ProbeImpl>());
        server->reg_service_typed(rusty::make_box<RawSnr>());
        if (server->start(reinterpret_cast<const int8_t*>("127.0.0.1:0")) != 0) { OUT("server start failed\n"); std::exit(3); }
        auto addr = addr_for(server->get_bound_port());
        if (client->connect(reinterpret_cast<const int8_t*>(addr.c_str()), true) != 0) { OUT("connect failed\n"); std::exit(3); }
    }
    rusty::Arc<srpc::Future> raw_sum(int a, int b, int c) {
        auto r = client->request(Sum::SUM, srpc::FutureAttr{}, [a, b, c](srpc::BinaryWriteArchive& m) {
            srpc::Serialize_::serialize(a, m);
            srpc::Serialize_::serialize(b, m);
            srpc::Serialize_::serialize(c, m);
        });
        if (r.is_err()) { OUT("request err %d\n", r.unwrap_err()); std::exit(3); }
        return r.unwrap();
    }
    rusty::Arc<srpc::Future> raw_park(int x) {
        auto r = client->request(Sum::PARK, srpc::FutureAttr{}, [x](srpc::BinaryWriteArchive& m) {
            srpc::Serialize_::serialize(x, m);
        });
        if (r.is_err()) { OUT("request err %d\n", r.unwrap_err()); std::exit(3); }
        return r.unwrap();
    }
    ~Rig() {
        client->close();
        server.reset();
        { std::lock_guard<std::mutex> g(g_park_mu); g_parked.clear(); }
        cpoll->shutdown();
        spoll->shutdown();
    }
};

// The book's snippet (docs/srpc-cpp-book.md:1408-1415), with resp.field -> resp.result.
static void book_snippet(const rusty::Arc<srpc::Future>& fu, Sum::RpcSumResponse& resp) {
    auto guard = fu->get_reply();
    srpc::BinaryReadArchive ar(srpc::make_source_proxy_buffer(&guard->src));
    srpc::Deserialize_::deserialize(resp.result, ar);
}

template <class F>
static void guarded(const char* label, F f) {
    auto t0 = std::chrono::steady_clock::now();
    try {
        f();
        auto ms = std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now() - t0).count();
        OUT("[%s] returned normally after %lld ms\n", label, (long long)ms);
    } catch (const std::exception& e) {
        auto ms = std::chrono::duration_cast<std::chrono::milliseconds>(std::chrono::steady_clock::now() - t0).count();
        OUT("[%s] THREW %s after %lld ms: what()=\"%s\"\n", label, current_exception_type_name(), (long long)ms, e.what());
    } catch (...) {
        OUT("[%s] THREW non-std exception %s\n", label, current_exception_type_name());
    }
}

int main(int argc, char** argv) {
    if (argc < 2) return 2;
    std::string sc = argv[1];
    Rig rig;

    if (sc == "1-good") {
        auto fu = rig.raw_sum(1, 2, 3);
        Sum::RpcSumResponse resp{};
        resp.result = -999;
        guarded("book snippet, first decode", [&] { book_snippet(fu, resp); });
        OUT("resp.result=%d get_error_code=%d\n", resp.result, fu->get_error_code());
        Sum::RpcSumResponse resp2{};
        resp2.result = -999;
        guarded("book snippet, second decode of same Future", [&] { book_snippet(fu, resp2); });
        OUT("resp2.result=%d\n", resp2.result);
    } else if (sc == "1-err" || sc == "1-err-nocatch") {
        auto fu = rig.raw_sum(-1, 0, 0);      // handler returns Err(5)
        Sum::RpcSumResponse resp{};
        resp.result = -999;
        if (sc == "1-err") {
            guarded("book snippet on error reply", [&] { book_snippet(fu, resp); });
            OUT("afterwards: get_error_code=%d resp.result=%d\n", fu->get_error_code(), resp.result);
        } else {
            OUT("running book snippet on error reply with no try/catch\n");
            book_snippet(fu, resp);
            OUT("snippet returned; resp.result=%d\n", resp.result);
        }
    } else if (sc == "1-timeout" || sc == "1-timeout-nocatch") {
        auto fu = rig.raw_park(7);            // defer handler parks the reply forever
        Sum::RpcSumResponse resp{};
        resp.result = -999;
        if (sc == "1-timeout") {
            guarded("book snippet on timed-out future", [&] { book_snippet(fu, resp); });
            OUT("afterwards: get_error_code=%d resp.result=%d\n", fu->get_error_code(), resp.result);
        } else {
            OUT("running book snippet on timed-out future with no try/catch\n");
            book_snippet(fu, resp);
            OUT("snippet returned; resp.result=%d\n", resp.result);
        }
    } else if (sc == "3-errzero") {
        cdc::ProbeProxy proxy(const_cast<srpc::Client*>(rig.client.get()));
        cdc::ProbeProxy::RpcSumRequest req{};
        req.a = -2;                           // handler returns Err(0): code 0, empty body
        auto tf = proxy.async_sum(req).unwrap();
        guarded("resolve() on Err(0) reply", [&] {
            auto r = tf.resolve();
            OUT("resolve is_ok=%d\n", (int)r.is_ok());
            if (r.is_ok()) OUT("result=%d\n", r.unwrap().result);
        });
        OUT("get_error_code=%d\n", tf.get_error_code());
    } else if (sc == "3-twice") {
        cdc::ProbeProxy proxy(const_cast<srpc::Client*>(rig.client.get()));
        cdc::ProbeProxy::RpcSumRequest req{};
        req.a = 1; req.b = 2; req.c = 3;
        auto tf = proxy.async_sum(req).unwrap();
        guarded("resolve() #1", [&] {
            auto r = tf.resolve();
            OUT("#1 is_ok=%d result=%d\n", (int)r.is_ok(), r.is_ok() ? r.unwrap().result : -1);
        });
        guarded("resolve() #2 on the same typed future", [&] {
            auto r = tf.resolve();
            OUT("#2 is_ok=%d result=%d\n", (int)r.is_ok(), r.is_ok() ? r.unwrap().result : -1);
        });
    } else if (sc == "3-utf8-std") {
        cdc::ProbeProxy proxy(const_cast<srpc::Client*>(rig.client.get()));
        for (int mode : {0, 1}) {
            cdc::ProbeProxy::RpcSnRequest req{};
            req.mode = mode;
            auto tf = proxy.async_sn(req).unwrap();
            guarded(mode ? "std::string field, invalid UTF-8" : "std::string field, valid UTF-8", [&] {
                auto r = tf.resolve();
                if (r.is_ok()) {
                    auto v = r.unwrap();
                    OUT("mode=%d is_ok=1 s.size=%zu s[0]=0x%02x n=%d (sentinel 42)\n", mode, v.s.size(),
                        v.s.empty() ? 0 : (unsigned char)v.s[0], v.n);
                } else {
                    OUT("mode=%d is_ok=0 err=%d\n", mode, r.unwrap_err());
                }
            });
        }
    } else if (sc == "3-utf8-user") {
        cdc::AltProxy proxy(const_cast<srpc::Client*>(rig.client.get()));
        for (int mode : {0, 1}) {
            cdc::AltProxy::RpcSnuRequest req{};
            req.mode = mode;
            auto tf = proxy.async_snu(req).unwrap();
            // Manual decode from a COPY of the reply cursor, so resolve() below still sees offset 0.
            {
                auto fu = tf.raw_future();
                OUT("mode=%d get_error_code=%d\n", mode, fu->get_error_code());
                auto guard = fu->get_reply();
                srpc::BufferSource copy = guard->src;
                srpc::BinaryReadArchive ar(srpc::make_source_proxy_buffer(&copy));
                rusty::String s = rusty::String::new_();
                int32_t n = -777;
                srpc::Deserialize_::deserialize(s, ar);
                OUT("mode=%d manual decode (copy): after s: failed()=%d pos=%zu\n", mode, (int)ar.failed(), copy.pos());
                srpc::Deserialize_::deserialize(n, ar);
                OUT("mode=%d manual decode (copy): after n: failed()=%d pos=%zu n=%d (pre-set -777, wire 42)\n",
                    mode, (int)ar.failed(), copy.pos(), n);
            }
            guarded(mode ? "U8Str (rusty::String decode) field, invalid UTF-8: resolve()" : "U8Str (rusty::String decode) field, valid UTF-8: resolve()", [&] {
                auto r = tf.resolve();
                if (r.is_ok()) {
                    auto v = r.unwrap();
                    OUT("mode=%d resolve is_ok=1 s.size=%zu n=%d (wire sentinel 42)\n", mode, v.s.v.size(), v.n);
                } else {
                    OUT("mode=%d resolve is_ok=0 err=%d\n", mode, r.unwrap_err());
                }
            });
        }
    } else {
        OUT("unknown scenario\n");
        return 2;
    }
    return 0;
}
