#include "pre.inc"
#include <compare>
namespace cg {
struct R { int32_t v = 1; void save_to(WA& a) const { w16(7, a); } void load_from(RA& a) { v = r16(a); } auto operator<=>(const R&) const = default; bool operator==(const R&) const = default; };
template<class T> void serialize(const T& v, WA& a) { ++g_user; v.save_to(a); }
template<class T> void deserialize(T& v, RA& a) { ++g_user; v.load_from(a); }
}
int main() { auto s = rusty::BTreeSet<cg::R>::new_(); s.insert(cg::R{}); ENC("rusty::BTreeSet<R>", srpc::Serialize_::serialize(s, a)); }
