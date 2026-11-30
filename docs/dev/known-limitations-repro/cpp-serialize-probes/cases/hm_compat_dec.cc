#include "pre.inc"
import std_port;
int main() {
  using H = ::std_port::hash::compat::DefaultHasher;
  auto m = rusty::HashMap<int32_t, int32_t, H>::with_hasher(H::new_());
  uint8_t buf[] = {0x02, 1,0,0,0, 10,0,0,0, 1,0,0,0, 11,0,0,0};
  srpc::BufferSource src = srpc::BufferSource::new_(buf, sizeof buf);
  { RA r(srpc::make_source_proxy_buffer(&src)); srpc::Deserialize_::deserialize(m, r); }
  std::printf("compat HashMap decode len=%zu consumed=%zu value_for_1=%d\n", (size_t)m.len(), (size_t)src.pos(), (int)m.get(1).unwrap());
}
