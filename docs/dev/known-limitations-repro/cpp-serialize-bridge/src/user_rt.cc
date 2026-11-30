// Round trip of types that carry the user's own 1-byte serialize/deserialize
// pair, written exactly as docs/srpc-cpp-book.md "Your own C++ types" says.
// Each user overload bumps a counter, so the output says directly whether the
// user's function ran, not only how many bytes appeared.
#include <cstdio>
#include <cstdint>
#include "srpc.hpp"

static int g_user_ser = 0;
static int g_user_de = 0;

namespace app {
enum Color { Red = 1, Green = 2 };                 // unscoped, no fixed underlying type
enum Fixed : int64_t { FA = 1, FB = 2 };           // unscoped, fixed underlying type int64_t
enum class Scoped : int32_t { SA = 1, SB = 2 };    // control: scoped enum
struct Conv {                                      // class with a non-explicit operator int
    int v = 0;
    operator int() const { return v; }
};

#define USER_PAIR(T, FROM, TO)                                                       \
inline void serialize(const T& x, srpc::BinaryWriteArchive& a) {                     \
    ++g_user_ser;                                                                    \
    srpc::Serialize_::serialize(static_cast<uint8_t>(FROM), a); /* 1 byte */         \
}                                                                                    \
inline void deserialize(T& x, srpc::BinaryReadArchive& a) {                          \
    ++g_user_de;                                                                     \
    uint8_t v = 0; srpc::Deserialize_::deserialize(v, a); x = TO;                    \
}
USER_PAIR(Color, x, static_cast<Color>(v))
USER_PAIR(Fixed, x, static_cast<Fixed>(v))
USER_PAIR(Scoped, x, static_cast<Scoped>(v))
USER_PAIR(Conv, x.v, Conv{v})
}  // namespace app

template<class T> static int as_int(const T& v) { return static_cast<int>(v); }
static int as_int(const app::Conv& c) { return c.v; }

template<class T, class Enc>
static void row(const char* type, const char* shape, Enc enc) {
    g_user_ser = 0; g_user_de = 0;
    srpc::BufferSink sink{};
    { srpc::BinaryWriteArchive a(srpc::make_sink_proxy_buffer(&sink)); enc(a); }
    const size_t written = sink.bytes.size();
    const int user_ser = g_user_ser;
    srpc::BufferSource src = srpc::BufferSource::new_(sink.bytes.data(), sink.bytes.size());
    T back{};
    { srpc::BinaryReadArchive r(srpc::make_source_proxy_buffer(&src)); srpc::Deserialize_::deserialize(back, r); }
    std::printf("%-34s %-16s encode=%zu bytes user_serialize_called=%d | decode consumed=%zu of %zu user_deserialize_called=%d value=%d %s\n",
                type, shape, written, user_ser, (size_t)src.pos(), written, g_user_de, as_int(back),
                (written == (size_t)src.pos()) ? "IN-SYNC" : "DESYNC");
}

int main() {
    using namespace app;
    row<Color>("enum Color (no fixed type)", "rvalue", [](srpc::BinaryWriteArchive& a) { srpc::Serialize_::serialize(Green, a); });
    row<Color>("enum Color (no fixed type)", "non-const lvalue", [](srpc::BinaryWriteArchive& a) { Color c = Green; srpc::Serialize_::serialize(c, a); });
    row<Color>("enum Color (no fixed type)", "const lvalue", [](srpc::BinaryWriteArchive& a) { const Color c = Green; srpc::Serialize_::serialize(c, a); });
    row<Fixed>("enum Fixed : int64_t", "rvalue", [](srpc::BinaryWriteArchive& a) { srpc::Serialize_::serialize(FB, a); });
    row<Fixed>("enum Fixed : int64_t", "non-const lvalue", [](srpc::BinaryWriteArchive& a) { Fixed c = FB; srpc::Serialize_::serialize(c, a); });
    row<Fixed>("enum Fixed : int64_t", "const lvalue", [](srpc::BinaryWriteArchive& a) { const Fixed c = FB; srpc::Serialize_::serialize(c, a); });
    row<Conv>("struct Conv { operator int() }", "rvalue", [](srpc::BinaryWriteArchive& a) { srpc::Serialize_::serialize(Conv{2}, a); });
    row<Conv>("struct Conv { operator int() }", "non-const lvalue", [](srpc::BinaryWriteArchive& a) { Conv c{2}; srpc::Serialize_::serialize(c, a); });
    row<Conv>("struct Conv { operator int() }", "const lvalue", [](srpc::BinaryWriteArchive& a) { const Conv c{2}; srpc::Serialize_::serialize(c, a); });
    row<Scoped>("control: enum class Scoped", "rvalue", [](srpc::BinaryWriteArchive& a) { srpc::Serialize_::serialize(Scoped::SB, a); });
    row<Scoped>("control: enum class Scoped", "non-const lvalue", [](srpc::BinaryWriteArchive& a) { Scoped c = Scoped::SB; srpc::Serialize_::serialize(c, a); });
    row<Scoped>("control: enum class Scoped", "const lvalue", [](srpc::BinaryWriteArchive& a) { const Scoped c = Scoped::SB; srpc::Serialize_::serialize(c, a); });
    return 0;
}
