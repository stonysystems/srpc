#include "pre.inc"
namespace gen3 { struct R { int32_t v = 1; void save_to(WA& a) const { w16(7, a); } void load_from(RA& a) { v = r16(a); } };
template<class T> auto serialize(const T& v, WA& a) { ++g_user; return v.save_to(a); }
template<class T> auto deserialize(T& v, RA& a) { ++g_user; return v.load_from(a); } }
int main() { auto v = rusty::Vec<gen3::R>::new_(); v.push(gen3::R{}); ENC("catchall rusty::Vec<R>", srpc::Serialize_::serialize(v, a));
  ENC("catchall tuple<R,int32_t>", srpc::Serialize_::serialize(std::tuple<gen3::R, int32_t>{}, a));
  ENC("catchall std::vector<R>", srpc::Serialize_::serialize(std::vector<gen3::R>{gen3::R{}}, a)); }
