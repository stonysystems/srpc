#include "pre.inc"
#include "k_types.inc"
int main() { auto v = rusty::Vec<LMap>::new_(); uint8_t b[] = {0x01, 0x01, 3,0,0,0, 9,0,0,0}; srpc::BufferSource src = srpc::BufferSource::new_(b, sizeof b);
  { RA r(srpc::make_source_proxy_buffer(&src)); srpc::Deserialize_::deserialize(v, r); }
  std::printf("rusty::Vec<LMap> decode len=%zu consumed=%zu\n", (size_t)v.len(), (size_t)src.pos()); }
