#include "pre.inc"
namespace cg {
struct R { int32_t v = 1; void save_to(WA& a) const { w16(7, a); } void load_from(RA& a) { v = r16(a); } bool operator==(const R&) const = default; };
template<class T> void serialize(const T& v, WA& a) { ++g_user; v.save_to(a); }
template<class T> void deserialize(T& v, RA& a) { ++g_user; v.load_from(a); }
}
int main() { std::printf("has_Serialize<rusty::HashSet<R>>=%d has_Serialize<rusty::BTreeMap<int32_t,R>>=%d\n", (int)srpc::has_Serialize<rusty::HashSet<cg::R>>, (int)srpc::has_Serialize<rusty::BTreeMap<int32_t, cg::R>>); }
