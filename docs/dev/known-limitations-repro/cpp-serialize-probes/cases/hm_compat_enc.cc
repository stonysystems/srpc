#include "pre.inc"
import std_port;
int main() {
  using H = ::std_port::hash::compat::DefaultHasher;
  auto m = rusty::HashMap<int32_t, std::string, H>::with_hasher(H::new_());
  m.insert(1, std::string("ab"));
  ENC("compat HashMap<i32,string>{1:ab}", srpc::Serialize_::serialize(m, a));
  auto s = rusty::HashSet<std::string, H>::with_hasher(H::new_());
  s.insert(std::string("xy"));
  ENC("compat HashSet<string>{xy}", srpc::Serialize_::serialize(s, a));
  uint8_t buf[] = {0x01, 0x02, 'a', 'b', 0x05, 0, 0, 0};
  srpc::BufferSource src = srpc::BufferSource::new_(buf, 4);
  auto d = rusty::HashSet<std::string, H>::with_hasher(H::new_());
  { RA r(srpc::make_source_proxy_buffer(&src)); srpc::Deserialize_::deserialize(d, r); }
  std::printf("compat HashSet<string> decode len=%zu consumed=%zu\n", (size_t)d.len(), (size_t)src.pos());
}
