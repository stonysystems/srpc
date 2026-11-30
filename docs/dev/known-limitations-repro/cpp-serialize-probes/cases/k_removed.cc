#include "pre.inc"
namespace idl { struct Pt { int32_t x = 1; }; inline void serialize(const Pt& p, WA& a) { srpc::Serialize_::serialize(p.x, a); } inline void deserialize(Pt& p, RA& a) { srpc::Deserialize_::deserialize(p.x, a); } }
int main() {
  std::printf("Pt: ser_ad=%d de_ad=%d\n", (int)srpc::serialize_adapter_supported<idl::Pt>, (int)srpc::deserialize_adapter_supported<idl::Pt>);
  auto vs = rusty::Vec<std::string>::new_(); vs.push(std::string("ab"));
  auto vp = rusty::Vec<idl::Pt>::new_(); vp.push(idl::Pt{});
  ENC("rusty::Vec<std::string>", srpc::Serialize_::serialize(vs, a));
  ENC("rusty::Vec<Pt>", srpc::Serialize_::serialize(vp, a));
  uint8_t b[] = {0x01, 0x02, 'a', 'b'}; srpc::BufferSource src = srpc::BufferSource::new_(b, sizeof b);
  auto ds = rusty::Vec<std::string>::new_(); { RA r(srpc::make_source_proxy_buffer(&src)); srpc::Deserialize_::deserialize(ds, r); }
  uint8_t c[] = {0x01, 5,0,0,0}; srpc::BufferSource src2 = srpc::BufferSource::new_(c, sizeof c);
  auto dp = rusty::Vec<idl::Pt>::new_(); { RA r(srpc::make_source_proxy_buffer(&src2)); srpc::Deserialize_::deserialize(dp, r); }
  std::printf("decoded string len=%zu x=%d\n", (size_t)ds[0].size(), (int)dp[0].x);
}
