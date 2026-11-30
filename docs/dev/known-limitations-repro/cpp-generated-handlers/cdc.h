#pragma once

#include "srpc/srpc.hpp"
#include <rusty/async.hpp>
#include <rusty/arc.hpp>
#include <rusty/box.hpp>
#include <rusty/result.hpp>

#include <errno.h>
#include <memory>


namespace cdc {

class ProbeService {
public:
    // Typed request/response scaffolding generated from RPC signature lists.
    struct RpcSumRequest {
        srpc::i32 a;
        srpc::i32 b;
        srpc::i32 c;
    };
    friend inline void serialize(const RpcSumRequest& o, srpc::BinaryWriteArchive& ar) {
        srpc::Serialize_::serialize(o.a, ar);
        srpc::Serialize_::serialize(o.b, ar);
        srpc::Serialize_::serialize(o.c, ar);
    }
    friend inline srpc::BinaryWriteArchive& operator <<(srpc::BinaryWriteArchive& ar, const RpcSumRequest& o) { serialize(o, ar); return ar; }
    friend inline void deserialize(RpcSumRequest& o, srpc::BinaryReadArchive& ar) {
        srpc::Deserialize_::deserialize(o.a, ar);
        srpc::Deserialize_::deserialize(o.b, ar);
        srpc::Deserialize_::deserialize(o.c, ar);
    }
    friend inline srpc::BinaryReadArchive& operator >>(srpc::BinaryReadArchive& ar, RpcSumRequest& o) { deserialize(o, ar); return ar; }

    struct RpcSumResponse {
        srpc::i32 result;
    };
    friend inline void serialize(const RpcSumResponse& o, srpc::BinaryWriteArchive& ar) {
        srpc::Serialize_::serialize(o.result, ar);
    }
    friend inline srpc::BinaryWriteArchive& operator <<(srpc::BinaryWriteArchive& ar, const RpcSumResponse& o) { serialize(o, ar); return ar; }
    friend inline void deserialize(RpcSumResponse& o, srpc::BinaryReadArchive& ar) {
        srpc::Deserialize_::deserialize(o.result, ar);
    }
    friend inline srpc::BinaryReadArchive& operator >>(srpc::BinaryReadArchive& ar, RpcSumResponse& o) { deserialize(o, ar); return ar; }

    struct RpcFsumRequest {
        srpc::i32 a;
        srpc::i32 b;
        srpc::i32 c;
    };
    friend inline void serialize(const RpcFsumRequest& o, srpc::BinaryWriteArchive& ar) {
        srpc::Serialize_::serialize(o.a, ar);
        srpc::Serialize_::serialize(o.b, ar);
        srpc::Serialize_::serialize(o.c, ar);
    }
    friend inline srpc::BinaryWriteArchive& operator <<(srpc::BinaryWriteArchive& ar, const RpcFsumRequest& o) { serialize(o, ar); return ar; }
    friend inline void deserialize(RpcFsumRequest& o, srpc::BinaryReadArchive& ar) {
        srpc::Deserialize_::deserialize(o.a, ar);
        srpc::Deserialize_::deserialize(o.b, ar);
        srpc::Deserialize_::deserialize(o.c, ar);
    }
    friend inline srpc::BinaryReadArchive& operator >>(srpc::BinaryReadArchive& ar, RpcFsumRequest& o) { deserialize(o, ar); return ar; }

    struct RpcFsumResponse {
        srpc::i32 result;
    };
    friend inline void serialize(const RpcFsumResponse& o, srpc::BinaryWriteArchive& ar) {
        srpc::Serialize_::serialize(o.result, ar);
    }
    friend inline srpc::BinaryWriteArchive& operator <<(srpc::BinaryWriteArchive& ar, const RpcFsumResponse& o) { serialize(o, ar); return ar; }
    friend inline void deserialize(RpcFsumResponse& o, srpc::BinaryReadArchive& ar) {
        srpc::Deserialize_::deserialize(o.result, ar);
    }
    friend inline srpc::BinaryReadArchive& operator >>(srpc::BinaryReadArchive& ar, RpcFsumResponse& o) { deserialize(o, ar); return ar; }

    struct RpcParkRequest {
        srpc::i32 x;
    };
    friend inline void serialize(const RpcParkRequest& o, srpc::BinaryWriteArchive& ar) {
        srpc::Serialize_::serialize(o.x, ar);
    }
    friend inline srpc::BinaryWriteArchive& operator <<(srpc::BinaryWriteArchive& ar, const RpcParkRequest& o) { serialize(o, ar); return ar; }
    friend inline void deserialize(RpcParkRequest& o, srpc::BinaryReadArchive& ar) {
        srpc::Deserialize_::deserialize(o.x, ar);
    }
    friend inline srpc::BinaryReadArchive& operator >>(srpc::BinaryReadArchive& ar, RpcParkRequest& o) { deserialize(o, ar); return ar; }

    struct RpcParkResponse {
        srpc::i32 y;
    };
    friend inline void serialize(const RpcParkResponse& o, srpc::BinaryWriteArchive& ar) {
        srpc::Serialize_::serialize(o.y, ar);
    }
    friend inline srpc::BinaryWriteArchive& operator <<(srpc::BinaryWriteArchive& ar, const RpcParkResponse& o) { serialize(o, ar); return ar; }
    friend inline void deserialize(RpcParkResponse& o, srpc::BinaryReadArchive& ar) {
        srpc::Deserialize_::deserialize(o.y, ar);
    }
    friend inline srpc::BinaryReadArchive& operator >>(srpc::BinaryReadArchive& ar, RpcParkResponse& o) { deserialize(o, ar); return ar; }

    struct RpcSnRequest {
        srpc::i32 mode;
    };
    friend inline void serialize(const RpcSnRequest& o, srpc::BinaryWriteArchive& ar) {
        srpc::Serialize_::serialize(o.mode, ar);
    }
    friend inline srpc::BinaryWriteArchive& operator <<(srpc::BinaryWriteArchive& ar, const RpcSnRequest& o) { serialize(o, ar); return ar; }
    friend inline void deserialize(RpcSnRequest& o, srpc::BinaryReadArchive& ar) {
        srpc::Deserialize_::deserialize(o.mode, ar);
    }
    friend inline srpc::BinaryReadArchive& operator >>(srpc::BinaryReadArchive& ar, RpcSnRequest& o) { deserialize(o, ar); return ar; }

    struct RpcSnResponse {
        std::string s;
        srpc::i32 n;
    };
    friend inline void serialize(const RpcSnResponse& o, srpc::BinaryWriteArchive& ar) {
        srpc::Serialize_::serialize(o.s, ar);
        srpc::Serialize_::serialize(o.n, ar);
    }
    friend inline srpc::BinaryWriteArchive& operator <<(srpc::BinaryWriteArchive& ar, const RpcSnResponse& o) { serialize(o, ar); return ar; }
    friend inline void deserialize(RpcSnResponse& o, srpc::BinaryReadArchive& ar) {
        srpc::Deserialize_::deserialize(o.s, ar);
        srpc::Deserialize_::deserialize(o.n, ar);
    }
    friend inline srpc::BinaryReadArchive& operator >>(srpc::BinaryReadArchive& ar, RpcSnResponse& o) { deserialize(o, ar); return ar; }

    struct RpcAgetRequest {
        srpc::i32 v;
    };
    friend inline void serialize(const RpcAgetRequest& o, srpc::BinaryWriteArchive& ar) {
        srpc::Serialize_::serialize(o.v, ar);
    }
    friend inline srpc::BinaryWriteArchive& operator <<(srpc::BinaryWriteArchive& ar, const RpcAgetRequest& o) { serialize(o, ar); return ar; }
    friend inline void deserialize(RpcAgetRequest& o, srpc::BinaryReadArchive& ar) {
        srpc::Deserialize_::deserialize(o.v, ar);
    }
    friend inline srpc::BinaryReadArchive& operator >>(srpc::BinaryReadArchive& ar, RpcAgetRequest& o) { deserialize(o, ar); return ar; }

    struct RpcAgetResponse {
        srpc::i32 before;
        srpc::i32 after;
    };
    friend inline void serialize(const RpcAgetResponse& o, srpc::BinaryWriteArchive& ar) {
        srpc::Serialize_::serialize(o.before, ar);
        srpc::Serialize_::serialize(o.after, ar);
    }
    friend inline srpc::BinaryWriteArchive& operator <<(srpc::BinaryWriteArchive& ar, const RpcAgetResponse& o) { serialize(o, ar); return ar; }
    friend inline void deserialize(RpcAgetResponse& o, srpc::BinaryReadArchive& ar) {
        srpc::Deserialize_::deserialize(o.before, ar);
        srpc::Deserialize_::deserialize(o.after, ar);
    }
    friend inline srpc::BinaryReadArchive& operator >>(srpc::BinaryReadArchive& ar, RpcAgetResponse& o) { deserialize(o, ar); return ar; }

    struct RpcDgetRequest {
        srpc::i32 v;
    };
    friend inline void serialize(const RpcDgetRequest& o, srpc::BinaryWriteArchive& ar) {
        srpc::Serialize_::serialize(o.v, ar);
    }
    friend inline srpc::BinaryWriteArchive& operator <<(srpc::BinaryWriteArchive& ar, const RpcDgetRequest& o) { serialize(o, ar); return ar; }
    friend inline void deserialize(RpcDgetRequest& o, srpc::BinaryReadArchive& ar) {
        srpc::Deserialize_::deserialize(o.v, ar);
    }
    friend inline srpc::BinaryReadArchive& operator >>(srpc::BinaryReadArchive& ar, RpcDgetRequest& o) { deserialize(o, ar); return ar; }

    struct RpcDgetResponse {
        srpc::i32 before;
        srpc::i32 after;
    };
    friend inline void serialize(const RpcDgetResponse& o, srpc::BinaryWriteArchive& ar) {
        srpc::Serialize_::serialize(o.before, ar);
        srpc::Serialize_::serialize(o.after, ar);
    }
    friend inline srpc::BinaryWriteArchive& operator <<(srpc::BinaryWriteArchive& ar, const RpcDgetResponse& o) { serialize(o, ar); return ar; }
    friend inline void deserialize(RpcDgetResponse& o, srpc::BinaryReadArchive& ar) {
        srpc::Deserialize_::deserialize(o.before, ar);
        srpc::Deserialize_::deserialize(o.after, ar);
    }
    friend inline srpc::BinaryReadArchive& operator >>(srpc::BinaryReadArchive& ar, RpcDgetResponse& o) { deserialize(o, ar); return ar; }

    struct RpcHoldRequest {
        srpc::i32 x;
    };
    friend inline void serialize(const RpcHoldRequest& o, srpc::BinaryWriteArchive& ar) {
        srpc::Serialize_::serialize(o.x, ar);
    }
    friend inline srpc::BinaryWriteArchive& operator <<(srpc::BinaryWriteArchive& ar, const RpcHoldRequest& o) { serialize(o, ar); return ar; }
    friend inline void deserialize(RpcHoldRequest& o, srpc::BinaryReadArchive& ar) {
        srpc::Deserialize_::deserialize(o.x, ar);
    }
    friend inline srpc::BinaryReadArchive& operator >>(srpc::BinaryReadArchive& ar, RpcHoldRequest& o) { deserialize(o, ar); return ar; }

    struct RpcHoldResponse {
        srpc::i32 y;
    };
    friend inline void serialize(const RpcHoldResponse& o, srpc::BinaryWriteArchive& ar) {
        srpc::Serialize_::serialize(o.y, ar);
    }
    friend inline srpc::BinaryWriteArchive& operator <<(srpc::BinaryWriteArchive& ar, const RpcHoldResponse& o) { serialize(o, ar); return ar; }
    friend inline void deserialize(RpcHoldResponse& o, srpc::BinaryReadArchive& ar) {
        srpc::Deserialize_::deserialize(o.y, ar);
    }
    friend inline srpc::BinaryReadArchive& operator >>(srpc::BinaryReadArchive& ar, RpcHoldResponse& o) { deserialize(o, ar); return ar; }

    enum {
        SUM = 0x3f7f2bd3,
        FSUM = 0x4ccdb886,
        PARK = 0x5612608c,
        SN = 0x2bfcde02,
        AGET = 0x36342a71,
        DGET = 0x549032d8,
        HOLD = 0x48096605,
    };
    // Registers RPC IDs with server using service index
    // @unsafe - calls srpc::Server::reg_rpc / unreg (not borrow-checked)
    int __reg_to__(srpc::Server& svr, size_t svc_index) {
        int ret = 0;
        if ((ret = svr.reg_rpc(SUM, svc_index)) != 0) {
            goto err;
        }
        if ((ret = svr.reg_fast_rpc(FSUM, svc_index)) != 0) {
            goto err;
        }
        if ((ret = svr.reg_rpc(PARK, svc_index)) != 0) {
            goto err;
        }
        if ((ret = svr.reg_rpc(SN, svc_index)) != 0) {
            goto err;
        }
        if ((ret = svr.reg_fast_rpc(AGET, svc_index)) != 0) {
            goto err;
        }
        if ((ret = svr.reg_rpc(DGET, svc_index)) != 0) {
            goto err;
        }
        if ((ret = svr.reg_rpc(HOLD, svc_index)) != 0) {
            goto err;
        }
        return 0;
    err:
        svr.unreg(SUM);
        svr.unreg(FSUM);
        svr.unreg(PARK);
        svr.unreg(SN);
        svr.unreg(AGET);
        svr.unreg(DGET);
        svr.unreg(HOLD);
        return ret;
    }
    // @safe - Dispatch for RPC requests
    void __dispatch__(srpc::i32 rpc_id, rusty::Box<srpc::Request> req, srpc::WeakServerConnection weak_sconn) const {
        switch (rpc_id) {
        case SUM: __sum__wrapper__(std::move(req), weak_sconn); break;
        case FSUM: __fsum__wrapper__(std::move(req), weak_sconn); break;
        case PARK: __park__wrapper__(std::move(req), weak_sconn); break;
        case SN: __sn__wrapper__(std::move(req), weak_sconn); break;
        case AGET: __aget__wrapper__(std::move(req), weak_sconn); break;
        case DGET: __dget__wrapper__(std::move(req), weak_sconn); break;
        case HOLD: hold(std::move(req), weak_sconn); break;
        default: break;  // Unknown RPC ID, ignore
        }
    }
    // typed service signatures
    // @safe
    virtual rusty::Result<RpcSumResponse, srpc::i32> sum(const RpcSumRequest& req) const = 0;
    // @safe
    virtual rusty::Result<RpcFsumResponse, srpc::i32> fsum(const RpcFsumRequest& req) const = 0;
    // @safe
    virtual void park(const RpcParkRequest& req, RpcParkResponse& resp, srpc::DeferredReply defer) const = 0;
    // @safe
    virtual rusty::Result<RpcSnResponse, srpc::i32> sn(const RpcSnRequest& req) const = 0;
    // @safe
    virtual rusty::Task<rusty::Result<RpcAgetResponse, srpc::i32>> aget(const RpcAgetRequest& req) const = 0;
    // @safe
    virtual void dget(const RpcDgetRequest& req, RpcDgetResponse& resp, srpc::DeferredReply defer) const = 0;
    // these RPC handler functions need to be implemented by user
    // for 'raw' handlers, req is rusty::Box (auto-cleaned); weak_sconn requires lock() before use
    // @safe
    virtual void hold(rusty::Box<srpc::Request> req, srpc::WeakServerConnection weak_sconn) const = 0;
private:
    // @safe
    void __sum__wrapper__(rusty::Box<srpc::Request> req, srpc::WeakServerConnection weak_sconn) const {
        // @unsafe
        {
            RpcSumRequest __typed_req__;
            srpc::BinaryReadArchive __req_ar__(srpc::make_source_proxy_buffer(&req->src));
            srpc::Deserialize_::deserialize(__typed_req__.a, __req_ar__);
            srpc::Deserialize_::deserialize(__typed_req__.b, __req_ar__);
            srpc::Deserialize_::deserialize(__typed_req__.c, __req_ar__);
            if (__req_ar__.failed()) {
                srpc::reject_malformed_request(*req, weak_sconn);
                return;
            }
            auto __typed_result__ = this->sum(__typed_req__);
            auto sconn_opt = weak_sconn.upgrade();
            if (sconn_opt.is_some()) {
                auto sconn = sconn_opt.unwrap();
                if (__typed_result__.is_err()) {
                    const_cast<srpc::ServerConnection&>(*sconn).reply(*req, __typed_result__.unwrap_err(), srpc::ServerReplyFn{});
                } else {
                    auto __typed_resp__ = __typed_result__.unwrap();
                    const_cast<srpc::ServerConnection&>(*sconn).reply(*req, 0, [&](srpc::BinaryWriteArchive& m) {
                        srpc::Serialize_::serialize(__typed_resp__.result, m);
                    });
                }
            }
            // req automatically cleaned up by rusty::Box
        }
    }
    // @safe
    void __fsum__wrapper__(rusty::Box<srpc::Request> req, srpc::WeakServerConnection weak_sconn) const {
        // @unsafe
        {
            RpcFsumRequest __typed_req__;
            srpc::BinaryReadArchive __req_ar__(srpc::make_source_proxy_buffer(&req->src));
            srpc::Deserialize_::deserialize(__typed_req__.a, __req_ar__);
            srpc::Deserialize_::deserialize(__typed_req__.b, __req_ar__);
            srpc::Deserialize_::deserialize(__typed_req__.c, __req_ar__);
            if (__req_ar__.failed()) {
                srpc::reject_malformed_request(*req, weak_sconn);
                return;
            }
            auto __typed_result__ = this->fsum(__typed_req__);
            auto sconn_opt = weak_sconn.upgrade();
            if (sconn_opt.is_some()) {
                auto sconn = sconn_opt.unwrap();
                if (__typed_result__.is_err()) {
                    const_cast<srpc::ServerConnection&>(*sconn).reply(*req, __typed_result__.unwrap_err(), srpc::ServerReplyFn{});
                } else {
                    auto __typed_resp__ = __typed_result__.unwrap();
                    const_cast<srpc::ServerConnection&>(*sconn).reply(*req, 0, [&](srpc::BinaryWriteArchive& m) {
                        srpc::Serialize_::serialize(__typed_resp__.result, m);
                    });
                }
            }
            // req automatically cleaned up by rusty::Box
        }
    }
    // @safe
    void __park__wrapper__(rusty::Box<srpc::Request> req, srpc::WeakServerConnection weak_sconn) const {
        // @unsafe
        {
            RpcParkRequest __typed_req__;
            srpc::BinaryReadArchive __req_ar__(srpc::make_source_proxy_buffer(&req->src));
            srpc::Deserialize_::deserialize(__typed_req__.x, __req_ar__);
            if (__req_ar__.failed()) {
                srpc::reject_malformed_request(*req, weak_sconn);
                return;
            }
            auto __typed_resp__ = std::make_shared<RpcParkResponse>();
            auto __defer__ = srpc::DeferredReply::new_(
                std::move(req),
                weak_sconn,
                [__typed_resp__](srpc::BinaryWriteArchive& m) {
                    srpc::Serialize_::serialize(__typed_resp__->y, m);
                },
                []() {});
            this->park(__typed_req__, *__typed_resp__, std::move(__defer__));
        }
    }
    // @safe
    void __sn__wrapper__(rusty::Box<srpc::Request> req, srpc::WeakServerConnection weak_sconn) const {
        // @unsafe
        {
            RpcSnRequest __typed_req__;
            srpc::BinaryReadArchive __req_ar__(srpc::make_source_proxy_buffer(&req->src));
            srpc::Deserialize_::deserialize(__typed_req__.mode, __req_ar__);
            if (__req_ar__.failed()) {
                srpc::reject_malformed_request(*req, weak_sconn);
                return;
            }
            auto __typed_result__ = this->sn(__typed_req__);
            auto sconn_opt = weak_sconn.upgrade();
            if (sconn_opt.is_some()) {
                auto sconn = sconn_opt.unwrap();
                if (__typed_result__.is_err()) {
                    const_cast<srpc::ServerConnection&>(*sconn).reply(*req, __typed_result__.unwrap_err(), srpc::ServerReplyFn{});
                } else {
                    auto __typed_resp__ = __typed_result__.unwrap();
                    const_cast<srpc::ServerConnection&>(*sconn).reply(*req, 0, [&](srpc::BinaryWriteArchive& m) {
                        srpc::Serialize_::serialize(__typed_resp__.s, m);
                        srpc::Serialize_::serialize(__typed_resp__.n, m);
                    });
                }
            }
            // req automatically cleaned up by rusty::Box
        }
    }
    // @safe
    void __aget__wrapper__(rusty::Box<srpc::Request> req, srpc::WeakServerConnection weak_sconn) const {
        // @unsafe
        {
            RpcAgetRequest __typed_req__;
            srpc::BinaryReadArchive __req_ar__(srpc::make_source_proxy_buffer(&req->src));
            srpc::Deserialize_::deserialize(__typed_req__.v, __req_ar__);
            if (__req_ar__.failed()) {
                srpc::reject_malformed_request(*req, weak_sconn);
                return;
            }
            auto __async_req__ = std::move(req);
            auto __async_weak_sconn__ = weak_sconn;
            auto __async_task__ = this->aget(__typed_req__);
            srpc::reactor_spawn_stackless_task_with_result(*srpc::Reactor::get_reactor(), std::move(__async_task__), [__async_req__ = std::move(__async_req__), __async_weak_sconn__](auto __typed_result__) mutable {
                auto sconn_opt = __async_weak_sconn__.upgrade();
                if (sconn_opt.is_some()) {
                    auto sconn = sconn_opt.unwrap();
                    if (__typed_result__.is_err()) {
                        const_cast<srpc::ServerConnection&>(*sconn).reply(*__async_req__, __typed_result__.unwrap_err(), srpc::ServerReplyFn{});
                    } else {
                        auto __typed_resp__ = __typed_result__.unwrap();
                        const_cast<srpc::ServerConnection&>(*sconn).reply(*__async_req__, 0, [&](srpc::BinaryWriteArchive& m) {
                            srpc::Serialize_::serialize(__typed_resp__.before, m);
                            srpc::Serialize_::serialize(__typed_resp__.after, m);
                        });
                    }
                }
            });
        }
    }
    // @safe
    void __dget__wrapper__(rusty::Box<srpc::Request> req, srpc::WeakServerConnection weak_sconn) const {
        // @unsafe
        {
            RpcDgetRequest __typed_req__;
            srpc::BinaryReadArchive __req_ar__(srpc::make_source_proxy_buffer(&req->src));
            srpc::Deserialize_::deserialize(__typed_req__.v, __req_ar__);
            if (__req_ar__.failed()) {
                srpc::reject_malformed_request(*req, weak_sconn);
                return;
            }
            auto __typed_resp__ = std::make_shared<RpcDgetResponse>();
            auto __defer__ = srpc::DeferredReply::new_(
                std::move(req),
                weak_sconn,
                [__typed_resp__](srpc::BinaryWriteArchive& m) {
                    srpc::Serialize_::serialize(__typed_resp__->before, m);
                    srpc::Serialize_::serialize(__typed_resp__->after, m);
                },
                []() {});
            this->dget(__typed_req__, *__typed_resp__, std::move(__defer__));
        }
    }
};

class ProbeProxy {
protected:
    srpc::Client* __cl__;
public:
    ProbeProxy(srpc::Client* cl): __cl__(cl) { }
    // Alias typed request/response structs from the sibling Service class.
    using RpcSumRequest = ProbeService::RpcSumRequest;
    using RpcSumResponse = ProbeService::RpcSumResponse;
    using RpcFsumRequest = ProbeService::RpcFsumRequest;
    using RpcFsumResponse = ProbeService::RpcFsumResponse;
    using RpcParkRequest = ProbeService::RpcParkRequest;
    using RpcParkResponse = ProbeService::RpcParkResponse;
    using RpcSnRequest = ProbeService::RpcSnRequest;
    using RpcSnResponse = ProbeService::RpcSnResponse;
    using RpcAgetRequest = ProbeService::RpcAgetRequest;
    using RpcAgetResponse = ProbeService::RpcAgetResponse;
    using RpcDgetRequest = ProbeService::RpcDgetRequest;
    using RpcDgetResponse = ProbeService::RpcDgetResponse;
    using RpcHoldRequest = ProbeService::RpcHoldRequest;
    using RpcHoldResponse = ProbeService::RpcHoldResponse;
    class sumTypedFuture {
    private:
        rusty::Arc<srpc::Future> __fu__;
    public:
        explicit sumTypedFuture(rusty::Arc<srpc::Future> fu): __fu__(std::move(fu)) { }
        bool ready() const {
            return __fu__->ready();
        }
        void wait() const {
            __fu__->wait();
        }
        srpc::i32 get_error_code() const {
            return __fu__->get_error_code();
        }
        rusty::Arc<srpc::Future> raw_future() const {
            return __fu__;
        }
        rusty::Result<RpcSumResponse, srpc::i32> resolve() const {
            srpc::i32 __ret__ = __fu__->get_error_code();
            if (__ret__ != 0) {
                return rusty::Result<RpcSumResponse, srpc::i32>::Err(__ret__);
            }
            RpcSumResponse __typed_resp__;
            auto __reply_guard__ = __fu__->get_reply();
            srpc::BinaryReadArchive __reply_ar__(srpc::make_source_proxy_buffer(&__reply_guard__->src));
            srpc::Deserialize_::deserialize(__typed_resp__.result, __reply_ar__);
            return rusty::Result<RpcSumResponse, srpc::i32>::Ok(__typed_resp__);
        }
    };
    rusty::Result<sumTypedFuture, srpc::i32> async_sum(const RpcSumRequest& req, const srpc::FutureAttr& __fu_attr__ = srpc::FutureAttr()) {
        auto __fu_result__ = __cl__->request(ProbeService::SUM, __fu_attr__, [&](srpc::BinaryWriteArchive& __m__) {
            srpc::Serialize_::serialize(req.a, __m__);
            srpc::Serialize_::serialize(req.b, __m__);
            srpc::Serialize_::serialize(req.c, __m__);
        });
        if (__fu_result__.is_err()) {
            return rusty::Result<sumTypedFuture, srpc::i32>::Err(__fu_result__.unwrap_err());
        }
        return rusty::Result<sumTypedFuture, srpc::i32>::Ok(sumTypedFuture(__fu_result__.unwrap()));
    }
    rusty::Result<RpcSumResponse, srpc::i32> sum(const RpcSumRequest& req) {
        auto __typed_fu_result__ = this->async_sum(req);
        if (__typed_fu_result__.is_err()) {
            return rusty::Result<RpcSumResponse, srpc::i32>::Err(__typed_fu_result__.unwrap_err());
        }
        return __typed_fu_result__.unwrap().resolve();
    }
    class fsumTypedFuture {
    private:
        rusty::Arc<srpc::Future> __fu__;
    public:
        explicit fsumTypedFuture(rusty::Arc<srpc::Future> fu): __fu__(std::move(fu)) { }
        bool ready() const {
            return __fu__->ready();
        }
        void wait() const {
            __fu__->wait();
        }
        srpc::i32 get_error_code() const {
            return __fu__->get_error_code();
        }
        rusty::Arc<srpc::Future> raw_future() const {
            return __fu__;
        }
        rusty::Result<RpcFsumResponse, srpc::i32> resolve() const {
            srpc::i32 __ret__ = __fu__->get_error_code();
            if (__ret__ != 0) {
                return rusty::Result<RpcFsumResponse, srpc::i32>::Err(__ret__);
            }
            RpcFsumResponse __typed_resp__;
            auto __reply_guard__ = __fu__->get_reply();
            srpc::BinaryReadArchive __reply_ar__(srpc::make_source_proxy_buffer(&__reply_guard__->src));
            srpc::Deserialize_::deserialize(__typed_resp__.result, __reply_ar__);
            return rusty::Result<RpcFsumResponse, srpc::i32>::Ok(__typed_resp__);
        }
    };
    rusty::Result<fsumTypedFuture, srpc::i32> async_fsum(const RpcFsumRequest& req, const srpc::FutureAttr& __fu_attr__ = srpc::FutureAttr()) {
        auto __fu_result__ = __cl__->request(ProbeService::FSUM, __fu_attr__, [&](srpc::BinaryWriteArchive& __m__) {
            srpc::Serialize_::serialize(req.a, __m__);
            srpc::Serialize_::serialize(req.b, __m__);
            srpc::Serialize_::serialize(req.c, __m__);
        });
        if (__fu_result__.is_err()) {
            return rusty::Result<fsumTypedFuture, srpc::i32>::Err(__fu_result__.unwrap_err());
        }
        return rusty::Result<fsumTypedFuture, srpc::i32>::Ok(fsumTypedFuture(__fu_result__.unwrap()));
    }
    rusty::Result<RpcFsumResponse, srpc::i32> fsum(const RpcFsumRequest& req) {
        auto __typed_fu_result__ = this->async_fsum(req);
        if (__typed_fu_result__.is_err()) {
            return rusty::Result<RpcFsumResponse, srpc::i32>::Err(__typed_fu_result__.unwrap_err());
        }
        return __typed_fu_result__.unwrap().resolve();
    }
    class parkTypedFuture {
    private:
        rusty::Arc<srpc::Future> __fu__;
    public:
        explicit parkTypedFuture(rusty::Arc<srpc::Future> fu): __fu__(std::move(fu)) { }
        bool ready() const {
            return __fu__->ready();
        }
        void wait() const {
            __fu__->wait();
        }
        srpc::i32 get_error_code() const {
            return __fu__->get_error_code();
        }
        rusty::Arc<srpc::Future> raw_future() const {
            return __fu__;
        }
        rusty::Result<RpcParkResponse, srpc::i32> resolve() const {
            srpc::i32 __ret__ = __fu__->get_error_code();
            if (__ret__ != 0) {
                return rusty::Result<RpcParkResponse, srpc::i32>::Err(__ret__);
            }
            RpcParkResponse __typed_resp__;
            auto __reply_guard__ = __fu__->get_reply();
            srpc::BinaryReadArchive __reply_ar__(srpc::make_source_proxy_buffer(&__reply_guard__->src));
            srpc::Deserialize_::deserialize(__typed_resp__.y, __reply_ar__);
            return rusty::Result<RpcParkResponse, srpc::i32>::Ok(__typed_resp__);
        }
    };
    rusty::Result<parkTypedFuture, srpc::i32> async_park(const RpcParkRequest& req, const srpc::FutureAttr& __fu_attr__ = srpc::FutureAttr()) {
        auto __fu_result__ = __cl__->request(ProbeService::PARK, __fu_attr__, [&](srpc::BinaryWriteArchive& __m__) {
            srpc::Serialize_::serialize(req.x, __m__);
        });
        if (__fu_result__.is_err()) {
            return rusty::Result<parkTypedFuture, srpc::i32>::Err(__fu_result__.unwrap_err());
        }
        return rusty::Result<parkTypedFuture, srpc::i32>::Ok(parkTypedFuture(__fu_result__.unwrap()));
    }
    rusty::Result<RpcParkResponse, srpc::i32> park(const RpcParkRequest& req) {
        auto __typed_fu_result__ = this->async_park(req);
        if (__typed_fu_result__.is_err()) {
            return rusty::Result<RpcParkResponse, srpc::i32>::Err(__typed_fu_result__.unwrap_err());
        }
        return __typed_fu_result__.unwrap().resolve();
    }
    class snTypedFuture {
    private:
        rusty::Arc<srpc::Future> __fu__;
    public:
        explicit snTypedFuture(rusty::Arc<srpc::Future> fu): __fu__(std::move(fu)) { }
        bool ready() const {
            return __fu__->ready();
        }
        void wait() const {
            __fu__->wait();
        }
        srpc::i32 get_error_code() const {
            return __fu__->get_error_code();
        }
        rusty::Arc<srpc::Future> raw_future() const {
            return __fu__;
        }
        rusty::Result<RpcSnResponse, srpc::i32> resolve() const {
            srpc::i32 __ret__ = __fu__->get_error_code();
            if (__ret__ != 0) {
                return rusty::Result<RpcSnResponse, srpc::i32>::Err(__ret__);
            }
            RpcSnResponse __typed_resp__;
            auto __reply_guard__ = __fu__->get_reply();
            srpc::BinaryReadArchive __reply_ar__(srpc::make_source_proxy_buffer(&__reply_guard__->src));
            srpc::Deserialize_::deserialize(__typed_resp__.s, __reply_ar__);
            srpc::Deserialize_::deserialize(__typed_resp__.n, __reply_ar__);
            return rusty::Result<RpcSnResponse, srpc::i32>::Ok(__typed_resp__);
        }
    };
    rusty::Result<snTypedFuture, srpc::i32> async_sn(const RpcSnRequest& req, const srpc::FutureAttr& __fu_attr__ = srpc::FutureAttr()) {
        auto __fu_result__ = __cl__->request(ProbeService::SN, __fu_attr__, [&](srpc::BinaryWriteArchive& __m__) {
            srpc::Serialize_::serialize(req.mode, __m__);
        });
        if (__fu_result__.is_err()) {
            return rusty::Result<snTypedFuture, srpc::i32>::Err(__fu_result__.unwrap_err());
        }
        return rusty::Result<snTypedFuture, srpc::i32>::Ok(snTypedFuture(__fu_result__.unwrap()));
    }
    rusty::Result<RpcSnResponse, srpc::i32> sn(const RpcSnRequest& req) {
        auto __typed_fu_result__ = this->async_sn(req);
        if (__typed_fu_result__.is_err()) {
            return rusty::Result<RpcSnResponse, srpc::i32>::Err(__typed_fu_result__.unwrap_err());
        }
        return __typed_fu_result__.unwrap().resolve();
    }
    class agetTypedFuture {
    private:
        rusty::Arc<srpc::Future> __fu__;
    public:
        explicit agetTypedFuture(rusty::Arc<srpc::Future> fu): __fu__(std::move(fu)) { }
        bool ready() const {
            return __fu__->ready();
        }
        void wait() const {
            __fu__->wait();
        }
        srpc::i32 get_error_code() const {
            return __fu__->get_error_code();
        }
        rusty::Arc<srpc::Future> raw_future() const {
            return __fu__;
        }
        rusty::Result<RpcAgetResponse, srpc::i32> resolve() const {
            srpc::i32 __ret__ = __fu__->get_error_code();
            if (__ret__ != 0) {
                return rusty::Result<RpcAgetResponse, srpc::i32>::Err(__ret__);
            }
            RpcAgetResponse __typed_resp__;
            auto __reply_guard__ = __fu__->get_reply();
            srpc::BinaryReadArchive __reply_ar__(srpc::make_source_proxy_buffer(&__reply_guard__->src));
            srpc::Deserialize_::deserialize(__typed_resp__.before, __reply_ar__);
            srpc::Deserialize_::deserialize(__typed_resp__.after, __reply_ar__);
            return rusty::Result<RpcAgetResponse, srpc::i32>::Ok(__typed_resp__);
        }
    };
    rusty::Result<agetTypedFuture, srpc::i32> async_aget(const RpcAgetRequest& req, const srpc::FutureAttr& __fu_attr__ = srpc::FutureAttr()) {
        auto __fu_result__ = __cl__->request(ProbeService::AGET, __fu_attr__, [&](srpc::BinaryWriteArchive& __m__) {
            srpc::Serialize_::serialize(req.v, __m__);
        });
        if (__fu_result__.is_err()) {
            return rusty::Result<agetTypedFuture, srpc::i32>::Err(__fu_result__.unwrap_err());
        }
        return rusty::Result<agetTypedFuture, srpc::i32>::Ok(agetTypedFuture(__fu_result__.unwrap()));
    }
    rusty::Result<RpcAgetResponse, srpc::i32> aget(const RpcAgetRequest& req) {
        auto __typed_fu_result__ = this->async_aget(req);
        if (__typed_fu_result__.is_err()) {
            return rusty::Result<RpcAgetResponse, srpc::i32>::Err(__typed_fu_result__.unwrap_err());
        }
        return __typed_fu_result__.unwrap().resolve();
    }
    class dgetTypedFuture {
    private:
        rusty::Arc<srpc::Future> __fu__;
    public:
        explicit dgetTypedFuture(rusty::Arc<srpc::Future> fu): __fu__(std::move(fu)) { }
        bool ready() const {
            return __fu__->ready();
        }
        void wait() const {
            __fu__->wait();
        }
        srpc::i32 get_error_code() const {
            return __fu__->get_error_code();
        }
        rusty::Arc<srpc::Future> raw_future() const {
            return __fu__;
        }
        rusty::Result<RpcDgetResponse, srpc::i32> resolve() const {
            srpc::i32 __ret__ = __fu__->get_error_code();
            if (__ret__ != 0) {
                return rusty::Result<RpcDgetResponse, srpc::i32>::Err(__ret__);
            }
            RpcDgetResponse __typed_resp__;
            auto __reply_guard__ = __fu__->get_reply();
            srpc::BinaryReadArchive __reply_ar__(srpc::make_source_proxy_buffer(&__reply_guard__->src));
            srpc::Deserialize_::deserialize(__typed_resp__.before, __reply_ar__);
            srpc::Deserialize_::deserialize(__typed_resp__.after, __reply_ar__);
            return rusty::Result<RpcDgetResponse, srpc::i32>::Ok(__typed_resp__);
        }
    };
    rusty::Result<dgetTypedFuture, srpc::i32> async_dget(const RpcDgetRequest& req, const srpc::FutureAttr& __fu_attr__ = srpc::FutureAttr()) {
        auto __fu_result__ = __cl__->request(ProbeService::DGET, __fu_attr__, [&](srpc::BinaryWriteArchive& __m__) {
            srpc::Serialize_::serialize(req.v, __m__);
        });
        if (__fu_result__.is_err()) {
            return rusty::Result<dgetTypedFuture, srpc::i32>::Err(__fu_result__.unwrap_err());
        }
        return rusty::Result<dgetTypedFuture, srpc::i32>::Ok(dgetTypedFuture(__fu_result__.unwrap()));
    }
    rusty::Result<RpcDgetResponse, srpc::i32> dget(const RpcDgetRequest& req) {
        auto __typed_fu_result__ = this->async_dget(req);
        if (__typed_fu_result__.is_err()) {
            return rusty::Result<RpcDgetResponse, srpc::i32>::Err(__typed_fu_result__.unwrap_err());
        }
        return __typed_fu_result__.unwrap().resolve();
    }
    srpc::FutureResult async_hold(const srpc::i32& x, const srpc::FutureAttr& __fu_attr__ = srpc::FutureAttr()) {
        return __cl__->request(ProbeService::HOLD, __fu_attr__, [&](srpc::BinaryWriteArchive& __m__) {
            srpc::Serialize_::serialize(x, __m__);
        });
    }
    srpc::i32 hold(const srpc::i32& x, srpc::i32* y) {
        auto __fu_result__ = this->async_hold(x);
        if (__fu_result__.is_err()) {
            return __fu_result__.unwrap_err();  // Return error code
        }
        auto __fu__ = __fu_result__.unwrap();
        srpc::i32 __ret__ = __fu__->get_error_code();
        if (__ret__ == 0) {
            auto __reply_guard__ = __fu__->get_reply();
            srpc::BinaryReadArchive __reply_ar__(srpc::make_source_proxy_buffer(&__reply_guard__->src));
            srpc::Deserialize_::deserialize(*y, __reply_ar__);
        }
        // Arc auto-released
        return __ret__;
    }
};

class AltService {
public:
    // Typed request/response scaffolding generated from RPC signature lists.
    struct RpcSnuRequest {
        srpc::i32 mode;
    };
    friend inline void serialize(const RpcSnuRequest& o, srpc::BinaryWriteArchive& ar) {
        srpc::Serialize_::serialize(o.mode, ar);
    }
    friend inline srpc::BinaryWriteArchive& operator <<(srpc::BinaryWriteArchive& ar, const RpcSnuRequest& o) { serialize(o, ar); return ar; }
    friend inline void deserialize(RpcSnuRequest& o, srpc::BinaryReadArchive& ar) {
        srpc::Deserialize_::deserialize(o.mode, ar);
    }
    friend inline srpc::BinaryReadArchive& operator >>(srpc::BinaryReadArchive& ar, RpcSnuRequest& o) { deserialize(o, ar); return ar; }

    struct RpcSnuResponse {
        cdcu::U8Str s;
        srpc::i32 n;
    };
    friend inline void serialize(const RpcSnuResponse& o, srpc::BinaryWriteArchive& ar) {
        srpc::Serialize_::serialize(o.s, ar);
        srpc::Serialize_::serialize(o.n, ar);
    }
    friend inline srpc::BinaryWriteArchive& operator <<(srpc::BinaryWriteArchive& ar, const RpcSnuResponse& o) { serialize(o, ar); return ar; }
    friend inline void deserialize(RpcSnuResponse& o, srpc::BinaryReadArchive& ar) {
        srpc::Deserialize_::deserialize(o.s, ar);
        srpc::Deserialize_::deserialize(o.n, ar);
    }
    friend inline srpc::BinaryReadArchive& operator >>(srpc::BinaryReadArchive& ar, RpcSnuResponse& o) { deserialize(o, ar); return ar; }

    enum {
        SNU = 0x435505b2,
    };
    // Registers RPC IDs with server using service index
    // @unsafe - calls srpc::Server::reg_rpc / unreg (not borrow-checked)
    int __reg_to__(srpc::Server& svr, size_t svc_index) {
        int ret = 0;
        if ((ret = svr.reg_rpc(SNU, svc_index)) != 0) {
            goto err;
        }
        return 0;
    err:
        svr.unreg(SNU);
        return ret;
    }
    // @safe - Dispatch for RPC requests
    void __dispatch__(srpc::i32 rpc_id, rusty::Box<srpc::Request> req, srpc::WeakServerConnection weak_sconn) const {
        switch (rpc_id) {
        case SNU: __snu__wrapper__(std::move(req), weak_sconn); break;
        default: break;  // Unknown RPC ID, ignore
        }
    }
    // typed service signatures
    // @safe
    virtual rusty::Result<RpcSnuResponse, srpc::i32> snu(const RpcSnuRequest& req) const = 0;
    // these RPC handler functions need to be implemented by user
    // for 'raw' handlers, req is rusty::Box (auto-cleaned); weak_sconn requires lock() before use
private:
    // @safe
    void __snu__wrapper__(rusty::Box<srpc::Request> req, srpc::WeakServerConnection weak_sconn) const {
        // @unsafe
        {
            RpcSnuRequest __typed_req__;
            srpc::BinaryReadArchive __req_ar__(srpc::make_source_proxy_buffer(&req->src));
            srpc::Deserialize_::deserialize(__typed_req__.mode, __req_ar__);
            if (__req_ar__.failed()) {
                srpc::reject_malformed_request(*req, weak_sconn);
                return;
            }
            auto __typed_result__ = this->snu(__typed_req__);
            auto sconn_opt = weak_sconn.upgrade();
            if (sconn_opt.is_some()) {
                auto sconn = sconn_opt.unwrap();
                if (__typed_result__.is_err()) {
                    const_cast<srpc::ServerConnection&>(*sconn).reply(*req, __typed_result__.unwrap_err(), srpc::ServerReplyFn{});
                } else {
                    auto __typed_resp__ = __typed_result__.unwrap();
                    const_cast<srpc::ServerConnection&>(*sconn).reply(*req, 0, [&](srpc::BinaryWriteArchive& m) {
                        srpc::Serialize_::serialize(__typed_resp__.s, m);
                        srpc::Serialize_::serialize(__typed_resp__.n, m);
                    });
                }
            }
            // req automatically cleaned up by rusty::Box
        }
    }
};

class AltProxy {
protected:
    srpc::Client* __cl__;
public:
    AltProxy(srpc::Client* cl): __cl__(cl) { }
    // Alias typed request/response structs from the sibling Service class.
    using RpcSnuRequest = AltService::RpcSnuRequest;
    using RpcSnuResponse = AltService::RpcSnuResponse;
    class snuTypedFuture {
    private:
        rusty::Arc<srpc::Future> __fu__;
    public:
        explicit snuTypedFuture(rusty::Arc<srpc::Future> fu): __fu__(std::move(fu)) { }
        bool ready() const {
            return __fu__->ready();
        }
        void wait() const {
            __fu__->wait();
        }
        srpc::i32 get_error_code() const {
            return __fu__->get_error_code();
        }
        rusty::Arc<srpc::Future> raw_future() const {
            return __fu__;
        }
        rusty::Result<RpcSnuResponse, srpc::i32> resolve() const {
            srpc::i32 __ret__ = __fu__->get_error_code();
            if (__ret__ != 0) {
                return rusty::Result<RpcSnuResponse, srpc::i32>::Err(__ret__);
            }
            RpcSnuResponse __typed_resp__;
            auto __reply_guard__ = __fu__->get_reply();
            srpc::BinaryReadArchive __reply_ar__(srpc::make_source_proxy_buffer(&__reply_guard__->src));
            srpc::Deserialize_::deserialize(__typed_resp__.s, __reply_ar__);
            srpc::Deserialize_::deserialize(__typed_resp__.n, __reply_ar__);
            return rusty::Result<RpcSnuResponse, srpc::i32>::Ok(__typed_resp__);
        }
    };
    rusty::Result<snuTypedFuture, srpc::i32> async_snu(const RpcSnuRequest& req, const srpc::FutureAttr& __fu_attr__ = srpc::FutureAttr()) {
        auto __fu_result__ = __cl__->request(AltService::SNU, __fu_attr__, [&](srpc::BinaryWriteArchive& __m__) {
            srpc::Serialize_::serialize(req.mode, __m__);
        });
        if (__fu_result__.is_err()) {
            return rusty::Result<snuTypedFuture, srpc::i32>::Err(__fu_result__.unwrap_err());
        }
        return rusty::Result<snuTypedFuture, srpc::i32>::Ok(snuTypedFuture(__fu_result__.unwrap()));
    }
    rusty::Result<RpcSnuResponse, srpc::i32> snu(const RpcSnuRequest& req) {
        auto __typed_fu_result__ = this->async_snu(req);
        if (__typed_fu_result__.is_err()) {
            return rusty::Result<RpcSnuResponse, srpc::i32>::Err(__typed_fu_result__.unwrap_err());
        }
        return __typed_fu_result__.unwrap().resolve();
    }
};

} // namespace cdc



