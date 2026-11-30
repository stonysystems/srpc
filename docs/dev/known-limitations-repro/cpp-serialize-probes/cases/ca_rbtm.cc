#include "pre.inc"
namespace cg {
struct R { int32_t v = 1; void save_to(WA& a) const { w16(7, a); } void load_from(RA& a) { v = r16(a); } };
template<class T> void serialize(const T& v, WA& a) { ++g_user; v.save_to(a); }
template<class T> void deserialize(T& v, RA& a) { ++g_user; v.load_from(a); }
}
int main() { auto m = rusty::BTreeMap<int32_t, cg::R>::new_(); m.insert(1, cg::R{}); ENC("rusty::BTreeMap<int32_t,R>", srpc::Serialize_::serialize(m, a)); }
