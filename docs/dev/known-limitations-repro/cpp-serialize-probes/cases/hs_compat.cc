#include "pre.inc"
import std_port;
#include <typeinfo>
int main() {
  using H = ::std_port::hash::compat::DefaultHasher;
  using HS = rusty::HashSet<int32_t, H>;
  using HM = rusty::HashMap<int32_t, int32_t, H>;
  std::printf("compat: has_Serialize<HS>=%d has_Deserialize<HS>=%d has_Serialize<HM>=%d has_Deserialize<HM>=%d\n",
    (int)srpc::has_Serialize<HS>, (int)srpc::has_Deserialize<HS>, (int)srpc::has_Serialize<HM>, (int)srpc::has_Deserialize<HM>);
  std::printf("default: has_Serialize<HS>=%d has_Deserialize<HS>=%d\n", (int)srpc::has_Serialize<rusty::HashSet<int32_t>>, (int)srpc::has_Deserialize<rusty::HashSet<int32_t>>);
  std::printf("is_same(rusty::HashSet<i32>, HS)=%d\n", (int)std::is_same_v<rusty::HashSet<int32_t>, HS>);
  uint8_t buf[] = {0x03, 1,0,0,0, 2,0,0,0, 3,0,0,0};
  srpc::BufferSource src = srpc::BufferSource::new_(buf, sizeof buf);
  HS s = HS::with_hasher(H::new_());
  { RA r(srpc::make_source_proxy_buffer(&src)); srpc::Deserialize_::deserialize(s, r); }
  std::printf("compat HashSet decode len=%zu consumed=%zu\n", (size_t)s.len(), (size_t)src.pos());
}
