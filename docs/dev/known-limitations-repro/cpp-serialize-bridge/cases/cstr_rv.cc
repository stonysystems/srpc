#include "../src/case_head.inc"
__attribute__((noinline)) void encode_it(srpc::BinaryWriteArchive& a) { using namespace app; const char* p = "abc"; srpc::Serialize_::serialize(static_cast<const char*>(p), a); }
int main() {
    srpc::BufferSink sink{};
    { srpc::BinaryWriteArchive a(srpc::make_sink_proxy_buffer(&sink)); encode_it(a); }
    std::printf("  bytes=%zu hex=", (size_t)sink.bytes.size());
    for (size_t i = 0; i < sink.bytes.size(); ++i) std::printf("%02x", sink.bytes.data()[i]);
    std::printf("\n");
}
