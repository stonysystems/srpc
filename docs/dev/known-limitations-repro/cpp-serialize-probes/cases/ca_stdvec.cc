#include "pre.inc"
namespace cg {
struct R { int32_t v = 1; void save_to(WA& a) const { w16(7, a); } void load_from(RA& a) { v = r16(a); } };
template<class T> void serialize(const T& v, WA& a) { ++g_user; v.save_to(a); }
template<class T> void deserialize(T& v, RA& a) { ++g_user; v.load_from(a); }
}
int main() { std::printf("has_Serialize<std::vector<R>>=%d\n", (int)srpc::has_Serialize<std::vector<cg::R>>); ENC("std::vector<R>", srpc::Serialize_::serialize(std::vector<cg::R>{cg::R{}}, a)); }
