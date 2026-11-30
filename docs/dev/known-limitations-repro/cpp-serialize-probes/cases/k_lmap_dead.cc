#include "pre.inc"
#include "k_types.inc"
int main() { LMap m; srpc::DeserializeAdapter<LMap> ad(m); srpc::BufferSource src = srpc::BufferSource::new_(kbuf, sizeof kbuf);
  { RA r(srpc::make_source_proxy_buffer(&src)); ad.deserialize(r); } std::printf("DeserializeAdapter<LMap> consumed=%zu\n", (size_t)src.pos()); }
