// Does a raw method's synchronous proxy with a rusty::String output field hide
// an invalid-UTF-8 reply?  usage: raw_sync
#include "common.hpp"
#include "rawrs.h"

class RawSnrRs : public srpc::Service {
public:
    int32_t __reg_to__(srpc::Server& server, size_t svc_index) override {
        return server.reg_rpc(rawrs::RawRsService::SNR, svc_index);
    }
    void __dispatch__(int32_t rpc_id, rusty::Box<srpc::Request> req,
                      srpc::WeakServerConnection weak_sconn) const override {
        if (rpc_id != rawrs::RawRsService::SNR) return;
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
                srpc::Serialize_::serialize(s, out);
                int32_t n = 42;
                srpc::Serialize_::serialize(n, out);
            }});
    }
};

int main() {
    auto spoll = srpc::PollThread::create();
    auto cpoll = srpc::PollThread::create();
    std::optional<srpc::Server> server;
    auto client = srpc::Client::create(cpoll.clone());
    server.emplace(srpc::Server::new_(rusty::Some(spoll.clone())));
    server->reg_service_typed(rusty::make_box<RawSnrRs>());
    if (server->start(reinterpret_cast<const int8_t*>("127.0.0.1:0")) != 0) { OUT("server start failed\n"); return 3; }
    auto addr = addr_for(server->get_bound_port());
    if (client->connect(reinterpret_cast<const int8_t*>(addr.c_str()), true) != 0) { OUT("connect failed\n"); return 3; }
    rawrs::RawRsProxy proxy(const_cast<srpc::Client*>(client.get()));
    for (int mode : {0, 1}) {
        rusty::String s = rusty::String::from("previous");
        int32_t n = -777;
        int32_t rc = proxy.snr(mode, &s, &n);
        OUT("mode=%d rc=%d s=\"%.*s\" (len %zu) n=%d (pre-set -777, wire 42)\n", mode, rc,
            (int)s.as_str().size(), s.as_str().data(), s.as_str().size(), n);
    }
    client->close();
    server.reset();
    cpoll->shutdown();
    spoll->shutdown();
    return 0;
}
