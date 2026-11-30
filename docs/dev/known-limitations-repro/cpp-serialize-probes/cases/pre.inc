// Reviewer's own prelude (independent of b11-probes).
#include <cstdio>
#include <cstdint>
#include <string>
#include <string_view>
#include <vector>
#include <map>
#include <set>
#include <list>
#include <unordered_map>
#include <unordered_set>
#include <tuple>
#include <utility>
#include <memory>
#include <rusty/string.hpp>
#include <rusty/arc.hpp>
#include "srpc.hpp"
import rusty;
static int g_ser = 0, g_de = 0, g_user = 0;
using WA = srpc::BinaryWriteArchive;
using RA = srpc::BinaryReadArchive;
static void w16(uint16_t v, WA& a) { srpc::Serialize_::serialize(v, a); }
static uint16_t r16(RA& a) { uint16_t v{}; srpc::Deserialize_::deserialize(v, a); return v; }

struct Out { srpc::BufferSink sink{}; };
static void dump(const char* label, srpc::BufferSink& sink) {
    std::printf("%s bytes=%zu hex=", label, (size_t)sink.bytes.size());
    for (size_t i = 0; i < sink.bytes.size(); ++i) std::printf("%02x", sink.bytes.data()[i]);
    std::printf(" ser=%d user=%d\n", g_ser, g_user);
    g_ser = 0; g_user = 0;
}
#define ENC(label, stmt) do { srpc::BufferSink sink{}; { WA a(srpc::make_sink_proxy_buffer(&sink)); stmt; } dump(label, sink); } while (0)
