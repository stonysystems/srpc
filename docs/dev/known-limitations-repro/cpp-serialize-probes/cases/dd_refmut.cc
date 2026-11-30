#include "pre.inc"
#include "k_types.inc"
namespace kk { struct DD : srpc::Deserialize { int32_t v = 7; void deserialize(RA& a) override { srpc::Deserialize_::deserialize(v, a); } }; }
int main() { kk::DD d; srpc::DeserializeAdapterRefMut<kk::DD> ad(d); uint8_t b[] = {5,0,0,0}; srpc::BufferSource src = srpc::BufferSource::new_(b, sizeof b);
  { RA r(srpc::make_source_proxy_buffer(&src)); ad.deserialize(r); } std::printf("DeserializeAdapterRefMut<DD> v=%d consumed=%zu\n", d.v, (size_t)src.pos()); }
