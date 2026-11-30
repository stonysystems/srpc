#include "pre.inc"
#include "k_types.inc"
int main() { kk::D d; srpc::SerializeAdapter<kk::D> ad(d); ENC("SerializeAdapter<D>", ad.serialize(a)); }
