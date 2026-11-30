#include "pre.inc"
namespace app { struct Pt { int32_t x = 1, y = 2; };
inline void serialize(const Pt& p, WA& a) { ++g_user; srpc::Serialize_::serialize(p.x, a); srpc::Serialize_::serialize(p.y, a); } }
int main() { ENC("expl i32<-i32{3}", srpc::Serialize_::serialize<int32_t>(int32_t{3}, a));
  ENC("expl Pt<-Pt{}", srpc::Serialize_::serialize<app::Pt>(app::Pt{}, a)); }
