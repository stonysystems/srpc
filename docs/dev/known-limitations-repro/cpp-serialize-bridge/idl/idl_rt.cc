// End-to-end: an IDL-generated struct (rpcgen output enumrec.h, unmodified) whose
// field is an unscoped enum carrying the user's own 1-byte serialize/deserialize.
#include <cstdio>
#include <cstdint>
#include "srpc.hpp"
static int g_ser = 0, g_de = 0;
namespace app {
enum Color { Red = 1, Green = 2 };
inline void serialize(const Color& c, srpc::BinaryWriteArchive& a) { ++g_ser; srpc::Serialize_::serialize(static_cast<uint8_t>(c), a); }
inline void deserialize(Color& c, srpc::BinaryReadArchive& a) { ++g_de; uint8_t v = 0; srpc::Deserialize_::deserialize(v, a); c = static_cast<Color>(v); }
}
#include "enumrec.h"
int main() {
    const idlprobe::erec in{app::Green, 0x11223344};
    srpc::BufferSink sink{};
    { srpc::BinaryWriteArchive a(srpc::make_sink_proxy_buffer(&sink)); a << in; }
    std::printf("IDL erec{col=Green, after=0x11223344}: encoded %zu bytes hex=", (size_t)sink.bytes.size());
    for (size_t i = 0; i < sink.bytes.size(); ++i) std::printf("%02x", sink.bytes.data()[i]);
    std::printf(" (user serialize(Color) calls=%d)\n", g_ser);
    srpc::BufferSource src = srpc::BufferSource::new_(sink.bytes.data(), sink.bytes.size());
    idlprobe::erec out{app::Red, 0};
    { srpc::BinaryReadArchive r(srpc::make_source_proxy_buffer(&src)); r >> out; }
    std::printf("decoded col=%d after=0x%08x consumed %zu of %zu (user deserialize(Color) calls=%d) -> %s\n",
                (int)out.col, (unsigned)out.after, (size_t)src.pos(), (size_t)sink.bytes.size(), g_de,
                (out.col == in.col && out.after == in.after && src.pos() == sink.bytes.size()) ? "ROUND-TRIP OK" : "CORRUPTED");
}
