#include "pre.inc"
#include "k_types.inc"
int main() { kk::D d; srpc::SerializeAdapterRef<kk::D> ad(d); ENC("SerializeAdapterRef<D>", ad.serialize(a)); }
