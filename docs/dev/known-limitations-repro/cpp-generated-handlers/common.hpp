// Shared scaffolding for the cpp-doc-claims repro programs.
// Textual includes first, then the generated header (which imports modules).
#pragma once
#include <atomic>
#include <chrono>
#include <coroutine>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <cxxabi.h>
#include <exception>
#include <memory>
#include <mutex>
#include <optional>
#include <pthread.h>
#include <stdexcept>
#include <string>
#include <sys/syscall.h>
#include <thread>
#include <typeinfo>
#include <unistd.h>
#include <vector>

#include <rusty/async.hpp>
#include <rusty/arc.hpp>
#include <rusty/box.hpp>
#include <rusty/panic.hpp>
#include <rusty/string.hpp>
#include "srpc/srpc.hpp"

// A copyable user field type whose decode goes through the canonical
// rusty::String decoder, i.e. the only Deserialize impl that records
// DecodeError::InvalidUtf8. (IDL "string" lowers to std::string, whose C++
// decoder does not validate UTF-8; an IDL "rusty::String" output field makes
// the generated resolve() fail to compile, see rs_compile.log.)
namespace cdcu {
struct U8Str { std::string v; };
inline void serialize(const U8Str& o, srpc::BinaryWriteArchive& ar) { srpc::Serialize_::serialize(o.v, ar); }
inline void deserialize(U8Str& o, srpc::BinaryReadArchive& ar) {
    rusty::String s = rusty::String::new_();
    srpc::Deserialize_::deserialize(s, ar);
    o.v = std::string(s.as_str());
}
}  // namespace cdcu
#include "cdc.h"

using namespace std::chrono_literals;

inline long tid() { return static_cast<long>(::syscall(SYS_gettid)); }

#define OUT(...) do { std::printf(__VA_ARGS__); std::fflush(stdout); } while (0)

inline const char* current_exception_type_name() {
    auto* t = abi::__cxa_current_exception_type();
    if (!t) return "(none)";
    int status = 0;
    char* d = abi::__cxa_demangle(t->name(), nullptr, nullptr, &status);
    return d ? d : t->name();
}

// ---------------------------------------------------------------------------
// A gate a suspended coroutine waits on (same idiom as
// tests/reactor_stackless_battery.cc ManualGate/GateAwaiter).
struct Gate {
    std::mutex mu;
    rusty::Waker waker;
    bool have_waker = false;
    std::atomic<bool> ready{false};
    void open() {
        ready.store(true, std::memory_order_release);
        rusty::Waker copy;
        bool have = false;
        {
            std::lock_guard<std::mutex> g(mu);
            if (have_waker) { copy = waker; have = true; }
        }
        if (have) copy.wake();
    }
    bool parked() { std::lock_guard<std::mutex> g(mu); return have_waker; }
};
struct GateAwaiter {
    Gate* gate;
    bool await_ready() const noexcept { return gate->ready.load(std::memory_order_acquire); }
    void await_suspend(std::coroutine_handle<>) const noexcept {
        rusty::Context* ctx = rusty::current_context();
        if (ctx && ctx->waker) {
            std::lock_guard<std::mutex> g(gate->mu);
            gate->waker = *ctx->waker;
            gate->have_waker = true;
        }
    }
    void await_resume() const noexcept {}
};

// Per-request observation slots for the async handler.
struct AsyncSlot {
    Gate gate;
    std::atomic<bool> entered{false};
    std::atomic<bool> resumed{false};
    uintptr_t req_addr = 0;
    uintptr_t entry_frame = 0;
    uintptr_t resume_frame = 0;
    uintptr_t stack_lo = 0, stack_hi = 0;
    int value_at_entry = 0;
    int value_after_resume = 0;
    long entry_tid = 0, resume_tid = 0;
};
inline AsyncSlot g_slots[8];
inline std::atomic<int> g_slot_next{0};

// Parked deferred replies, raw requests and weak connection handles.
inline std::mutex g_park_mu;
inline std::vector<srpc::DeferredReply> g_parked;
inline std::vector<rusty::Box<srpc::Request>> g_held_reqs;
inline std::vector<srpc::WeakServerConnection> g_held_weak;
inline std::atomic<int> g_held_count{0};

// Defer handler that retains `const Req&` (the hazard the book warns about).
inline std::mutex g_dget_mu;
inline const cdc::ProbeService::RpcDgetRequest* g_dget_req_ptr = nullptr;
inline int g_dget_value_at_entry = 0;

class ProbeImpl : public cdc::ProbeService {
public:
    rusty::Result<RpcSumResponse, srpc::i32> sum(const RpcSumRequest& req) const override {
        if (req.a == -1) return rusty::Result<RpcSumResponse, srpc::i32>::Err(5);
        if (req.a == -2) return rusty::Result<RpcSumResponse, srpc::i32>::Err(0);
        RpcSumResponse r{};
        r.result = req.a + req.b + req.c;
        return rusty::Result<RpcSumResponse, srpc::i32>::Ok(r);
    }
    rusty::Result<RpcFsumResponse, srpc::i32> fsum(const RpcFsumRequest& req) const override {
        RpcFsumResponse r{};
        r.result = req.a + req.b + req.c;
        return rusty::Result<RpcFsumResponse, srpc::i32>::Ok(r);
    }
    void park(const RpcParkRequest& req, RpcParkResponse& resp, srpc::DeferredReply defer) const override {
        resp.y = req.x * 10;
        std::lock_guard<std::mutex> g(g_park_mu);
        g_parked.push_back(std::move(defer));
    }
    rusty::Result<RpcSnResponse, srpc::i32> sn(const RpcSnRequest& req) const override {
        RpcSnResponse r{};
        r.s = (req.mode == 1) ? std::string("\xff\xfe", 2) : std::string("hello");
        r.n = 42;
        return rusty::Result<RpcSnResponse, srpc::i32>::Ok(r);
    }
    rusty::Task<rusty::Result<RpcAgetResponse, srpc::i32>> aget(const RpcAgetRequest& req) const override {
        AsyncSlot& s = g_slots[g_slot_next.fetch_add(1)];
        s.req_addr = reinterpret_cast<uintptr_t>(&req);
        s.entry_frame = reinterpret_cast<uintptr_t>(__builtin_frame_address(0));
        s.entry_tid = tid();
        {
            pthread_attr_t attr;
            pthread_getattr_np(pthread_self(), &attr);
            void* base = nullptr; size_t size = 0;
            pthread_attr_getstack(&attr, &base, &size);
            pthread_attr_destroy(&attr);
            s.stack_lo = reinterpret_cast<uintptr_t>(base);
            s.stack_hi = s.stack_lo + size;
        }
        const int copy = req.v;          // control: copied before the first suspension
        s.value_at_entry = copy;
        s.entered.store(true);
        while (!s.gate.ready.load(std::memory_order_acquire)) {
            co_await GateAwaiter{&s.gate};
        }
        s.resume_frame = reinterpret_cast<uintptr_t>(__builtin_frame_address(0));
        s.resume_tid = tid();
        // Negative v = control: never touch `req` after the first suspension.
        const int after = (copy < 0) ? copy : req.v;   // read through the reference after the wrapper returned
        s.value_after_resume = after;
        s.resumed.store(true);
        RpcAgetResponse r{};
        r.before = copy;
        r.after = after;
        co_return rusty::Result<RpcAgetResponse, srpc::i32>::Ok(r);
    }
    void dget(const RpcDgetRequest& req, RpcDgetResponse& resp, srpc::DeferredReply defer) const override {
        // Retain the reference (book: "Capturing const Req& after the handler
        // returns leaves a dangling reference") and the reply handle.
        std::lock_guard<std::mutex> g(g_dget_mu);
        g_dget_req_ptr = &req;
        g_dget_value_at_entry = req.v;
        std::lock_guard<std::mutex> g2(g_park_mu);
        g_parked.push_back(std::move(defer));
        (void)resp;
    }
    void hold(rusty::Box<srpc::Request> req, srpc::WeakServerConnection weak_sconn) const override {
        std::lock_guard<std::mutex> g(g_park_mu);
        g_held_reqs.push_back(std::move(req));
        g_held_weak.push_back(weak_sconn);
        g_held_count.fetch_add(1);
    }
};

// A raw service registered at Alt::SNU that writes caller-chosen bytes.
class RawSnr : public srpc::Service {
public:
    int32_t __reg_to__(srpc::Server& server, size_t svc_index) override {
        return server.reg_rpc(cdc::AltService::SNU, svc_index);
    }
    void __dispatch__(int32_t rpc_id, rusty::Box<srpc::Request> req,
                      srpc::WeakServerConnection weak_sconn) const override {
        if (rpc_id != cdc::AltService::SNU) return;
        int32_t mode = 0;
        {
            srpc::BinaryReadArchive ar{.source_ = srpc::make_source_proxy_buffer(&req->src)};
            srpc::Deserialize_::deserialize(mode, ar);
        }
        auto sconn_opt = weak_sconn.upgrade();
        if (sconn_opt.is_none()) return;
        auto sconn = sconn_opt.unwrap();
        const_cast<srpc::ServerConnection&>(*sconn).reply(
            *req, 0, srpc::ServerReplyFn{[mode](srpc::BinaryWriteArchive& out) {
                std::string s = (mode == 1) ? std::string("\xff\xfe", 2) : std::string("hello");
                srpc::Serialize_::serialize(s, out);     // length-prefixed bytes, no UTF-8 check
                int32_t n = 42;                          // sentinel
                srpc::Serialize_::serialize(n, out);
            }});
    }
};

inline std::string addr_for(int32_t port) { return "127.0.0.1:" + std::to_string(port); }
