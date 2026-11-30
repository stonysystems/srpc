#pragma once

#include "srpc/srpc.hpp"
#include <rusty/async.hpp>
#include <rusty/arc.hpp>
#include <rusty/box.hpp>
#include <rusty/result.hpp>

#include <errno.h>
#include <memory>


namespace rawrs {

class RawRsService {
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
        SNR = 0x3e34819e,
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
        case SNR: snr(std::move(req), weak_sconn); break;
        default: break;  // Unknown RPC ID, ignore
        }
    }
    // typed service signatures
    // these RPC handler functions need to be implemented by user
    // for 'raw' handlers, req is rusty::Box (auto-cleaned); weak_sconn requires lock() before use
    // @safe
    virtual void snr(rusty::Box<srpc::Request> req, srpc::WeakServerConnection weak_sconn) const = 0;
private:
};

class RawRsProxy {
protected:
    srpc::Client* __cl__;
public:
    RawRsProxy(srpc::Client* cl): __cl__(cl) { }
    // Alias typed request/response structs from the sibling Service class.
    using RpcSnrRequest = RawRsService::RpcSnrRequest;
    using RpcSnrResponse = RawRsService::RpcSnrResponse;
    srpc::FutureResult async_snr(const srpc::i32& mode, const srpc::FutureAttr& __fu_attr__ = srpc::FutureAttr()) {
        return __cl__->request(RawRsService::SNR, __fu_attr__, [&](srpc::BinaryWriteArchive& __m__) {
            srpc::Serialize_::serialize(mode, __m__);
        });
    }
    srpc::i32 snr(const srpc::i32& mode, rusty::String* s, srpc::i32* n) {
        auto __fu_result__ = this->async_snr(mode);
        if (__fu_result__.is_err()) {
            return __fu_result__.unwrap_err();  // Return error code
        }
        auto __fu__ = __fu_result__.unwrap();
        srpc::i32 __ret__ = __fu__->get_error_code();
        if (__ret__ == 0) {
            auto __reply_guard__ = __fu__->get_reply();
            srpc::BinaryReadArchive __reply_ar__(srpc::make_source_proxy_buffer(&__reply_guard__->src));
            srpc::Deserialize_::deserialize(*s, __reply_ar__);
            srpc::Deserialize_::deserialize(*n, __reply_ar__);
        }
        // Arc auto-released
        return __ret__;
    }
};

} // namespace rawrs



