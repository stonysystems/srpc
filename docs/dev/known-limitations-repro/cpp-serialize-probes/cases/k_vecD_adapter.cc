#include "pre.inc"
#include "k_types.inc"
int main() { std::vector<kk::D> v(1); srpc::SerializeAdapter<std::vector<kk::D>> ad(v);
  ENC("SerializeAdapter<vector<D>>", ad.serialize(a)); }
