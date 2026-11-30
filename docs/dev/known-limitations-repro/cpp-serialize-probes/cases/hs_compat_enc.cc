#include "pre.inc"
import std_port;
int main() {
  using H = ::std_port::hash::compat::DefaultHasher;
  auto s = rusty::HashSet<int32_t, H>::with_hasher(H::new_());
  s.insert(5);
  ENC("compat HashSet<i32>{5}", srpc::Serialize_::serialize(s, a));
}
