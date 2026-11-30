#include "pre.inc"
int main() { srpc::BufferSink sink{}; { WA a(srpc::make_sink_proxy_buffer(&sink)); auto m = rusty::HashMap<int32_t,int32_t>::new_(); srpc::Serialize_::serialize(m, a); } }
