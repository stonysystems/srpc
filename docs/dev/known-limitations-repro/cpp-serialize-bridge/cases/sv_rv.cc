#include "../src/case_head.inc"
__attribute__((noinline)) void encode_it(srpc::BinaryWriteArchive& a) { using namespace app;  srpc::Serialize_::serialize(std::string_view("abc"), a); }
int main() {
    srpc::BufferSink sink{};
    { srpc::BinaryWriteArchive a(srpc::make_sink_proxy_buffer(&sink)); encode_it(a); }
    std::printf("  bytes=%zu hex=", (size_t)sink.bytes.size());
    for (size_t i = 0; i < sink.bytes.size(); ++i) std::printf("%02x", sink.bytes.data()[i]);
    std::printf("\n");
}
