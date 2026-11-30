#include "pre.inc"
namespace late { struct Q { int32_t v = 5; }; struct P { int32_t a = 1, b = 2; };
struct H { P* p = nullptr; P* operator->() const { return p; } P& operator*() const { return *p; } }; }
static void early(WA& a, RA& r) { (void)a; (void)r; std::vector<late::Q> v{late::Q{}}; srpc::Serialize_::serialize(v, a); }
namespace late {
inline void serialize(const Q& x, WA& a) { ++g_user; w16(static_cast<uint16_t>(x.v), a); }
inline void deserialize(Q& x, RA& a) { ++g_user; x.v = r16(a); }
inline void serialize(const P& x, WA& a) { srpc::Serialize_::serialize(x.a, a); srpc::Serialize_::serialize(x.b, a); }
inline void serialize(const H&, WA& a) { ++g_user; w16(0xEEEE, a); }
}
int main() {
  uint8_t buf[64]; for (auto& b : buf) b = 1;
  { srpc::BufferSink sink{}; srpc::BufferSource src = srpc::BufferSource::new_(buf, 64);
    { WA a(srpc::make_sink_proxy_buffer(&sink)); RA r(srpc::make_source_proxy_buffer(&src)); early(a, r); }
    dump("early", sink); std::printf("early consumed=%zu\n", (size_t)src.pos()); }
  { srpc::BufferSink sink{}; srpc::BufferSource src = srpc::BufferSource::new_(buf, 64);
    { WA a(srpc::make_sink_proxy_buffer(&sink)); RA r(srpc::make_source_proxy_buffer(&src)); auto v = rusty::Vec<late::Q>::new_(); v.push(late::Q{}); srpc::Serialize_::serialize(v, a); }
    dump("late", sink); std::printf("late consumed=%zu\n", (size_t)src.pos()); }
  std::printf("has_Serialize<Q> at end = %d\n", (int)srpc::has_Serialize<late::Q>);
}
