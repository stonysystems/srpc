// std::string with NUL and invalid UTF-8, in all three call shapes: rvalue and non-const lvalue go
// through the generated dispatcher into the rusty::String lane (a copy); const lvalue takes the
// non-template std::string overload. Are the bytes identical, and does std::string decode read them back?
#include <cstdio>
#include <string>
#include "srpc.hpp"
static std::string raw() { return std::string{char(0xff), char(0), char(0xc0), char(0x80), 'a'}; }
template<class T = std::string, class F> static void show(const char* n, F f, const T& expect = raw()) {
    srpc::BufferSink sink{};
    { srpc::BinaryWriteArchive a(srpc::make_sink_proxy_buffer(&sink)); f(a); }
    std::printf("%-22s", n); for (size_t i = 0; i < sink.bytes.size(); ++i) std::printf("%02x", sink.bytes.data()[i]);
    auto src = srpc::BufferSource::new_(sink.bytes.data(), sink.bytes.size());
    T back{};
    { srpc::BinaryReadArchive r(srpc::make_source_proxy_buffer(&src)); srpc::Deserialize_::deserialize(back, r); }
    std::printf("  decode %s\n", back == expect && src.pos() == sink.bytes.size() ? "OK" : "MISMATCH");
}
int main() {
    std::string lv = raw(); const std::string clv = raw();
    show("rvalue", [](srpc::BinaryWriteArchive& a) { srpc::Serialize_::serialize(raw(), a); });
    show("non-const lvalue", [&](srpc::BinaryWriteArchive& a) { srpc::Serialize_::serialize(lv, a); });
    show("const lvalue", [&](srpc::BinaryWriteArchive& a) { srpc::Serialize_::serialize(clv, a); });
    std::vector<std::string> v{raw()};
    show<std::vector<std::string>>("vector<string> (elem)", [&](srpc::BinaryWriteArchive& a) { srpc::Serialize_::serialize(v, a); }, v);
}
