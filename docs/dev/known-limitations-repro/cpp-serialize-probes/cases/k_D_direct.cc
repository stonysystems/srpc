#include "pre.inc"
#include "k_types.inc"
int main() { kk::D d; ENC("D direct", srpc::Serialize_::serialize(d, a)); }
