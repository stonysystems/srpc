#include "pre.inc"
#include "k_types.inc"
int main() { auto v = rusty::Vec<LMap>::new_(); LMap m; m[kk::LK{3}] = 9; v.push(m);
  ENC("rusty::Vec<LMap>", srpc::Serialize_::serialize(v, a)); }
