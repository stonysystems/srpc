#include "pre.inc"
#include "k_types.inc"
int main() {
  std::printf("LMap: has_Ser=%d has_De=%d ser_ad=%d de_ad=%d\n", (int)srpc::has_Serialize<LMap>, (int)srpc::has_Deserialize<LMap>, (int)srpc::serialize_adapter_supported<LMap>, (int)srpc::deserialize_adapter_supported<LMap>);
  std::printf("HMap: has_Ser=%d has_De=%d ser_ad=%d de_ad=%d\n", (int)srpc::has_Serialize<HMap>, (int)srpc::has_Deserialize<HMap>, (int)srpc::serialize_adapter_supported<HMap>, (int)srpc::deserialize_adapter_supported<HMap>);
  std::printf("D: has_Ser=%d ser_ad=%d; vector<D>: has_Ser=%d ser_ad=%d\n", (int)srpc::has_Serialize<kk::D>, (int)srpc::serialize_adapter_supported<kk::D>, (int)srpc::has_Serialize<std::vector<kk::D>>, (int)srpc::serialize_adapter_supported<std::vector<kk::D>>);
}
