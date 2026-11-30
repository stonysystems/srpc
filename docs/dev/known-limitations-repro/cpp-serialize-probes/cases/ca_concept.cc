#include "pre.inc"
namespace cg {
struct R { int32_t v = 1; void save_to(WA& a) const { w16(7, a); } void load_from(RA& a) { v = r16(a); } };
template<class T> void serialize(const T& v, WA& a) { ++g_user; v.save_to(a); }
template<class T> void deserialize(T& v, RA& a) { ++g_user; v.load_from(a); }
}
int main() { std::printf("has_Serialize<std::vector<R>>=%d has_Deserialize<std::vector<R>>=%d\n", (int)srpc::has_Serialize<std::vector<cg::R>>, (int)srpc::has_Deserialize<std::vector<cg::R>>);
  ENC("tuple<R,int32_t>", srpc::Serialize_::serialize(std::tuple<cg::R, int32_t>{cg::R{}, 0}, a)); }
