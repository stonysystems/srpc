#include "pre.inc"
namespace cg {
struct R { int32_t v = 1; void save_to(WA& a) const { w16(7, a); } void load_from(RA& a) { v = r16(a); } };
template<class T> void serialize(const T& v, WA& a) { ++g_user; v.save_to(a); }
template<class T> void deserialize(T& v, RA& a) { ++g_user; v.load_from(a); }
}
int main() { rusty::HashSet<cg::R>* p = nullptr; ENC("rusty::HashSet<R>", if (p) srpc::Serialize_::serialize(*p, a)); }
