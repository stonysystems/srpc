#include "pre.inc"
#include <typeinfo>
int main() {
  using HS = rusty::HashSet<int32_t>;
  using HM = rusty::HashMap<int32_t, int32_t>;
  std::printf("impls_Serialize<HS>=%d impls_Deserialize<HS>=%d\n", (int)srpc::impls_Serialize<HS>::value, (int)srpc::impls_Deserialize<HS>::value);
  std::printf("impls_Serialize<HM>=%d impls_Deserialize<HM>=%d\n", (int)srpc::impls_Serialize<HM>::value, (int)srpc::impls_Deserialize<HM>::value);
  std::printf("has_Serialize<BTreeSet<i32>>=%d has_Serialize<Vec<i32>>=%d\n", (int)srpc::has_Serialize<rusty::BTreeSet<int32_t>>, (int)srpc::has_Serialize<rusty::Vec<int32_t>>);
  std::printf("lane callable HS ser=%d\n", (int)requires(const HS& h, WA& a) { srpc::Serialize_::impl_::serialize(srpc::Serialize_::impl_::tag{}, h, a); });
  std::printf("lane callable HS de=%d\n", (int)requires(HS& h, RA& a) { srpc::Deserialize_::impl_::deserialize(srpc::Deserialize_::impl_::tag{}, h, a); });
  std::printf("typeid HS=%s\n", typeid(HS).name());
}
