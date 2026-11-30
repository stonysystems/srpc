#include "pre.inc"
#include "k_types.inc"
namespace kk {
struct DD : srpc::Deserialize { int32_t v = 7; void deserialize(RA& a) override { srpc::Deserialize_::deserialize(v, a); } };
}
int main() {
  std::printf("DD: has_De=%d de_ad=%d nothrow_dtor=%d default_init=%d\n", (int)srpc::has_Deserialize<kk::DD>, (int)srpc::deserialize_adapter_supported<kk::DD>, (int)std::is_nothrow_destructible_v<kk::DD>, (int)std::default_initializable<kk::DD>);
  std::printf("vector<DD>: de_ad=%d; map<int32_t,DD>: de_ad=%d; pair<DD,int32_t>: de_ad=%d\n", (int)srpc::deserialize_adapter_supported<std::vector<kk::DD>>, (int)srpc::deserialize_adapter_supported<std::map<int32_t, kk::DD>>, (int)srpc::deserialize_adapter_supported<std::pair<kk::DD, int32_t>>);
  std::printf("map<int32_t,D>: ser_ad=%d; pair<D,int32_t>: ser_ad=%d\n", (int)srpc::serialize_adapter_supported<std::map<int32_t, kk::D>>, (int)srpc::serialize_adapter_supported<std::pair<kk::D, int32_t>>);
}
