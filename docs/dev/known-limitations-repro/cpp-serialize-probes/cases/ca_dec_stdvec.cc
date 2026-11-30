#include "pre.inc"
namespace cg {
struct R { int32_t v = 1; void save_to(WA& a) const { w16(7, a); } void load_from(RA& a) { v = r16(a); } };
template<class T> void serialize(const T& v, WA& a) { ++g_user; v.save_to(a); }
template<class T> void deserialize(T& v, RA& a) { ++g_user; v.load_from(a); }
}
int main() { uint8_t buf[] = {1, 7, 0}; srpc::BufferSource src = srpc::BufferSource::new_(buf, sizeof buf); std::vector<cg::R> v; { RA r(srpc::make_source_proxy_buffer(&src)); srpc::Deserialize_::deserialize(v, r); } std::printf("decoded %zu consumed=%zu\n", v.size(), (size_t)src.pos()); }
