#include "pre.inc"
namespace late { struct Q { int32_t v = 5; }; }
static void early(RA& r) { late::Q q; srpc::Deserialize_::deserialize(q, r); std::printf("q.v=%d\n", q.v); }
namespace late { inline void deserialize(Q& x, RA& a) { ++g_user; x.v = r16(a); } }
int main() { uint8_t buf[8] = {9, 0, 1, 1}; srpc::BufferSource src = srpc::BufferSource::new_(buf, 8);
  { RA r(srpc::make_source_proxy_buffer(&src)); early(r); }
  std::printf("late_dec consumed=%zu user=%d has_De=%d\n", (size_t)src.pos(), g_user, (int)srpc::has_Deserialize<late::Q>); }
