#pragma once

#include "srpc/srpc.hpp"
#include <rusty/async.hpp>
#include <rusty/arc.hpp>
#include <rusty/box.hpp>
#include <rusty/result.hpp>

#include <errno.h>
#include <memory>


namespace typedrs {

class TypedRsService {
public:
    // Typed request/response scaffolding generated from RPC signature lists.
    struct RpcSnrRequest {
        srpc::i32 mode;
    };
    friend inline void serialize(const RpcSnrRequest& o, srpc::BinaryWriteArchive& ar) {
        srpc::Serialize_::serialize(o.mode, ar);
    }
    friend inline srpc::BinaryWriteArchive& operator <<(srpc::BinaryWriteArchive& ar, const RpcSnrRequest& o) { serialize(o, ar); return ar; }
    friend inline void deserialize(RpcSnrRequest& o, srpc::BinaryReadArchive& ar) {
        srpc::Deserialize_::deserialize(o.mode, ar);
    }
    friend inline srpc::BinaryReadArchive& operator >>(srpc::BinaryReadArchive& ar, RpcSnrRequest& o) { deserialize(o, ar); return ar; }

    struct RpcSnrResponse {
        rusty::String s;
        srpc::i32 n;
    };
    friend inline void serialize(const RpcSnrResponse& o, srpc::BinaryWriteArchive& ar) {
        srpc::Serialize_::serialize(o.s, ar);
        srpc::Serialize_::serialize(o.n, ar);
    }
    friend inline srpc::BinaryWriteArchive& operator <<(srpc::BinaryWriteArchive& ar, const RpcSnrResponse& o) { serialize(o, ar); return ar; }
    friend inline void deserialize(RpcSnrResponse& o, srpc::BinaryReadArchive& ar) {
        srpc::Deserialize_::deserialize(o.s, ar);
        srpc::Deserialize_::deserialize(o.n, ar);
    }
    friend inline srpc::BinaryReadArchive& operator >>(srpc::BinaryReadArchive& ar, RpcSnrResponse& o) { deserialize(o, ar); return ar; }

    enum {
        SNR = 0x30d63f01,
    };
    // Registers RPC IDs with server using service index
    // @unsafe - calls srpc::Server::reg_rpc / unreg (not borrow-checked)
    int __reg_to__(srpc::Server& svr, size_t svc_index) {
        int ret = 0;
        if ((ret = svr.reg_rpc(SNR, svc_index)) != 0) {
            goto err;
        }
        return 0;
    err:
        svr.unreg(SNR);
        return ret;
    }
    // @safe - Dispatch for RPC requests
    void __dispatch__(srpc::i32 rpc_id, rusty::Box<srpc::Request> req, srpc::WeakServerConnection weak_sconn) const {
        switch (rpc_id) {
        case SNR: __snr__wrapper__(std::move(req), weak_sconn); break;
        default: break;  // Unknown RPC ID, ignore
        }
    }
    // typed service signatures
    // @safe
    virtual rusty::Result<RpcSnrResponse, srpc::i32> snr(const RpcSnrRequest& req) const = 0;
    // these RPC handler functions need to be implemented by user
    // for 'raw' handlers, req is rusty::Box (auto-cleaned); weak_sconn requires lock() before use
private:
    // @safe
    void __snr__wrapper__(rusty::Box<srpc::Request> req, srpc::WeakServerConnection weak_sconn) const {
        // @unsafe
        {
            RpcSnrRequest __typed_req__;
            srpc::BinaryReadArchive __req_ar__(srpc::make_source_proxy_buffer(&req->src));
            srpc::Deserialize_::deserialize(__typed_req__.mode, __req_ar__);
            if (__req_ar__.failed()) {
                srpc::reject_malformed_request(*req, weak_sconn);
                return;
            }
            auto __typed_result__ = this->snr(__typed_req__);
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

class TypedRsProxy {
protected:
    srpc::Client* __cl__;
public:
    TypedRsProxy(srpc::Client* cl): __cl__(cl) { }
    // Alias typed request/response structs from the sibling Service class.
    using RpcSnrRequest = TypedRsService::RpcSnrRequest;
    using RpcSnrResponse = TypedRsService::RpcSnrResponse;
    class snrTypedFuture {
    private:
        rusty::Arc<srpc::Future> __fu__;
    public:
        explicit snrTypedFuture(rusty::Arc<srpc::Future> fu): __fu__(std::move(fu)) { }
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
        rusty::Result<RpcSnrResponse, srpc::i32> resolve() const {
            srpc::i32 __ret__ = __fu__->get_error_code();
            if (__ret__ != 0) {
                return rusty::Result<RpcSnrResponse, srpc::i32>::Err(__ret__);
            }
            RpcSnrResponse __typed_resp__;
            auto __reply_guard__ = __fu__->get_reply();
            srpc::BinaryReadArchive __reply_ar__(srpc::make_source_proxy_buffer(&__reply_guard__->src));
            srpc::Deserialize_::deserialize(__typed_resp__.s, __reply_ar__);
            srpc::Deserialize_::deserialize(__typed_resp__.n, __reply_ar__);
            return rusty::Result<RpcSnrResponse, srpc::i32>::Ok(__typed_resp__);
        }
    };
    rusty::Result<snrTypedFuture, srpc::i32> async_snr(const RpcSnrRequest& req, const srpc::FutureAttr& __fu_attr__ = srpc::FutureAttr()) {
        auto __fu_result__ = __cl__->request(TypedRsService::SNR, __fu_attr__, [&](srpc::BinaryWriteArchive& __m__) {
            srpc::Serialize_::serialize(req.mode, __m__);
        });
        if (__fu_result__.is_err()) {
            return rusty::Result<snrTypedFuture, srpc::i32>::Err(__fu_result__.unwrap_err());
        }
        return rusty::Result<snrTypedFuture, srpc::i32>::Ok(snrTypedFuture(__fu_result__.unwrap()));
    }
    rusty::Result<RpcSnrResponse, srpc::i32> snr(const RpcSnrRequest& req) {
        auto __typed_fu_result__ = this->async_snr(req);
        if (__typed_fu_result__.is_err()) {
            return rusty::Result<RpcSnrResponse, srpc::i32>::Err(__typed_fu_result__.unwrap_err());
        }
        return __typed_fu_result__.unwrap().resolve();
    }
};

} // namespace typedrs



