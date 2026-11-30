#include "pre.inc"
#include "k_types.inc"
int main() { LMap m; srpc::BufferSource src = srpc::BufferSource::new_(kbuf, sizeof kbuf);
  { RA r(srpc::make_source_proxy_buffer(&src)); srpc::Deserialize_::deserialize(m, r); }
  std::printf("LMap decode size=%zu consumed=%zu value=%d\n", m.size(), (size_t)src.pos(), m.begin()->second); }
