// Claim 4, C++ lane: Client::close() runs FutureAttr callbacks (and
// request_async callbacks) with 107 synchronously on the thread calling close().
// Control: a normally delivered reply runs the FutureAttr callback on the poll thread.
#include <sys/socket.h>
#include <netinet/in.h>
#include <arpa/inet.h>
#include <unistd.h>
#include <rusty/arc.hpp>
#include <rusty/box.hpp>
#include <rusty/function.hpp>
#include "srpc.hpp"

import std;
import srpc.serializable;

using namespace srpc;

namespace {
constexpr i32 kEcho = 0x00e00101;
constexpr i32 kSilent = 0x00e00102;

class Svc final : public Service {
public:
    i32 __reg_to__(Server& server, size_t index) override {
        i32 a = server.reg_fast_rpc(kEcho, index);
        i32 b = server.reg_fast_rpc(kSilent, index);
        return a != 0 ? a : b;
    }
    void __dispatch__(i32 rpc, rusty::Box<Request> request,
                      WeakServerConnection connection) const override {
        if (rpc != kEcho) return;  // kSilent: never reply
        auto owner = connection.upgrade();
        if (owner.is_none()) return;
        owner.unwrap()->reply(*request, 0, ServerReplyFn{[](BinaryWriteArchive& out) {
            Serialize_::serialize(i64{42}, out);
        }});
    }
};

int free_port() {
    int fd = ::socket(AF_INET, SOCK_STREAM, 0);
    sockaddr_in a{};
    a.sin_family = AF_INET;
    a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    a.sin_port = 0;
    ::bind(fd, reinterpret_cast<sockaddr*>(&a), sizeof(a));
    socklen_t len = sizeof(a);
    ::getsockname(fd, reinterpret_cast<sockaddr*>(&a), &len);
    int port = ntohs(a.sin_port);
    ::close(fd);
    return port;
}

std::string tid_str(std::thread::id id) {
    std::ostringstream os;
    os << id;
    return os.str();
}
}  // namespace

int main() {
    const auto main_tid = std::this_thread::get_id();
    std::mutex m;
    std::vector<std::string> records;
    std::atomic<int> fired{0};
    std::atomic<bool> inside_close{false};

    int port = free_port();
    std::string addr = "127.0.0.1:" + std::to_string(port);
    auto poll = PollThread::create();
    std::unique_ptr<Server> server(new Server(Server::new_(rusty::Some(poll.clone()))));
    server->reg_service_typed(rusty::make_box<Svc>());
    int src = server->start(reinterpret_cast<const int8_t*>(addr.c_str()));
    auto client = Client::create(poll.clone());
    int crc = client->connect(reinterpret_cast<const int8_t*>(addr.c_str()), true);
    std::printf("[c4-cpp] server.start=%d client.connect=%d main thread=%s\n", src, crc,
                tid_str(main_tid).c_str());

    auto make_attr = [&](const char* tag) {
        return FutureAttr{FutureCallback::from_callable([&, tag](rusty::Arc<Future> f) {
            int err = f->get_error_code();
            auto me = std::this_thread::get_id();
            std::lock_guard<std::mutex> g(m);
            records.push_back(std::string("FutureAttr callback [") + tag + "] err=" +
                              std::to_string(err) + " thread=" + tid_str(me) +
                              " same_as_close_caller=" + (me == main_tid ? "true" : "false") +
                              " while_inside_close()=" + (inside_close.load() ? "true" : "false"));
            fired.fetch_add(1);
        })};
    };

    // Control: a delivered reply.
    auto echo = client->request(kEcho, make_attr("echo-reply"), [](BinaryWriteArchive&) {});
    std::printf("[c4-cpp] request(kEcho) ok=%d\n", echo.is_ok() ? 1 : 0);
    for (int i = 0; i < 400 && fired.load() < 1; ++i)
        std::this_thread::sleep_for(std::chrono::milliseconds(5));

    // Pending work that the server never answers.
    auto silent = client->request(kSilent, make_attr("pending-at-close"), [](BinaryWriteArchive&) {});
    auto sent = client->request_async(kSilent, [](BinaryWriteArchive&) {},
        AsyncReplyCallback{[&](i32 error, const uint8_t*, size_t size) {
            auto me = std::this_thread::get_id();
            std::lock_guard<std::mutex> g(m);
            records.push_back(std::string("request_async callback err=") + std::to_string(error) +
                              " size=" + std::to_string(size) + " thread=" + tid_str(me) +
                              " same_as_close_caller=" + (me == main_tid ? "true" : "false") +
                              " while_inside_close()=" + (inside_close.load() ? "true" : "false"));
        }});
    std::printf("[c4-cpp] request(kSilent) ok=%d request_async(kSilent) ok=%d\n",
                silent.is_ok() ? 1 : 0, sent.is_ok() ? 1 : 0);
    std::this_thread::sleep_for(std::chrono::milliseconds(300));
    {
        std::lock_guard<std::mutex> g(m);
        std::printf("[c4-cpp] before close: %zu callback record(s)\n", records.size());
    }

    inside_close.store(true);
    client->close();
    inside_close.store(false);
    {
        std::lock_guard<std::mutex> g(m);
        std::printf("[c4-cpp] immediately after client->close() returned:\n");
        for (auto& r : records) std::printf("[c4-cpp]   %s\n", r.c_str());
    }
    std::this_thread::sleep_for(std::chrono::milliseconds(300));
    {
        std::lock_guard<std::mutex> g(m);
        std::printf("[c4-cpp] +300ms: total records=%zu\n", records.size());
    }
    std::fflush(stdout);
    server.reset();
    poll->shutdown();
    return 0;
}
