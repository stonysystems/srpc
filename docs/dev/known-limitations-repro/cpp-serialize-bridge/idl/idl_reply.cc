// The server-reply shape rpcgen emits (lang_cpp.py: `auto __typed_resp__ = __typed_result__.unwrap();`
// then `reply(..., [&](srpc::BinaryWriteArchive& m) { srpc::Serialize_::serialize(__typed_resp__.<field>, m); })`):
// the field is a NON-const lvalue, unlike the struct's own serialize(const T& o, ...).
#include <cstdio>
#include <cstdint>
#include "srpc.hpp"
static int g_ser = 0;
namespace app {
enum Color { Red = 1, Green = 2 };
inline void serialize(const Color& c, srpc::BinaryWriteArchive& a) { ++g_ser; srpc::Serialize_::serialize(static_cast<uint8_t>(c), a); }
inline void deserialize(Color& c, srpc::BinaryReadArchive& a) { uint8_t v = 0; srpc::Deserialize_::deserialize(v, a); c = static_cast<Color>(v); }
}
#include "enumrec.h"
int main() {
    auto __typed_resp__ = idlprobe::erec{app::Green, 0x11223344};
    auto reply_fn = [&](srpc::BinaryWriteArchive& m) {
        srpc::Serialize_::serialize(__typed_resp__.col, m);
        srpc::Serialize_::serialize(__typed_resp__.after, m);
    };
    srpc::BufferSink sink{};
    { srpc::BinaryWriteArchive a(srpc::make_sink_proxy_buffer(&sink)); reply_fn(a); }
    std::printf("reply-shape encode: %zu bytes (user serialize(Color) calls=%d) -> %s\n", (size_t)sink.bytes.size(), g_ser,
                sink.bytes.size() == 5 ? "matches the client's decode (1+4)" : "DOES NOT match the client's decode (1+4)");
}
