#include "pre.inc"
namespace gen5 { struct R { int32_t v = 1; void save_to(WA& a) const { w16(7, a); } };
template<class T> auto serialize(const T& v, WA& a) { ++g_user; return v.save_to(a); } }
int main() { ENC("auto catchall R", srpc::Serialize_::serialize(gen5::R{}, a));
  std::printf("has_Serialize<std::vector<R>>=%d\n", (int)srpc::has_Serialize<std::vector<gen5::R>>); }
