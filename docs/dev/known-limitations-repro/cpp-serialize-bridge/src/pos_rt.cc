// Positive cases that must keep compiling and keep their bytes under any fix:
// canonical types, strings in every call shape, STL containers of a user type
// with an ADL pair (book's Point3), STL cases from serialization_parity_test.cc
// and test_marshal.cc, rusty containers of canonical types, std::tuple.
// Prints one line per case: hex of the encoding and whether decode round-trips.
#include <cstdio>
#include <cstdint>
#include <string>
#include <string_view>
#include <vector>
#include <map>
#include <list>
#include <set>
#include <unordered_map>
#include <unordered_set>
#include <tuple>
#include <rusty/string.hpp>
#include "srpc.hpp"
import rusty;

namespace geometry {
struct Point3 { double x{}, y{}, z{}; bool operator==(const Point3&) const = default; };
inline void serialize(const Point3& v, srpc::BinaryWriteArchive& a) {
    srpc::Serialize_::serialize(v.x, a); srpc::Serialize_::serialize(v.y, a); srpc::Serialize_::serialize(v.z, a);
}
inline void deserialize(Point3& v, srpc::BinaryReadArchive& a) {
    srpc::Deserialize_::deserialize(v.x, a); srpc::Deserialize_::deserialize(v.y, a); srpc::Deserialize_::deserialize(v.z, a);
}
}  // namespace geometry
using geometry::Point3;

static std::string hex(const srpc::BufferSink& s) {
    std::string out; char b[4];
    for (size_t i = 0; i < s.bytes.size(); ++i) { std::snprintf(b, sizeof b, "%02x", s.bytes.data()[i]); out += b; }
    return out;
}
template<class Enc>
static std::string encode(Enc enc) {
    srpc::BufferSink sink{};
    { srpc::BinaryWriteArchive a(srpc::make_sink_proxy_buffer(&sink)); enc(a); }
    return hex(sink);
}
template<class T, class Eq>
static void rt(const char* name, const T& value, Eq eq) {
    srpc::BufferSink sink{};
    { srpc::BinaryWriteArchive a(srpc::make_sink_proxy_buffer(&sink)); srpc::Serialize_::serialize(value, a); }
    auto src = srpc::BufferSource::new_(sink.bytes.data(), sink.bytes.size());
    T back{};
    { srpc::BinaryReadArchive r(srpc::make_source_proxy_buffer(&src)); srpc::Deserialize_::deserialize(back, r); }
    std::printf("%-44s hex=%s %s\n", name, hex(sink).c_str(),
                (eq(back, value) && src.pos() == sink.bytes.size()) ? "ROUND-TRIP OK" : "ROUND-TRIP FAILED");
}
template<class T> static void rt(const char* name, const T& value) { rt(name, value, [](const T& a, const T& b) { return a == b; }); }

int main() {
    rt("i8 -128", int8_t{-128});
    rt("i16", int16_t{-32768});
    rt("i32", int32_t{-7});
    rt("i64", int64_t{-9});
    rt("u8", uint8_t{255});
    rt("u16", uint16_t{65535});
    rt("u32", uint32_t{7});
    rt("u64", uint64_t{9});
    rt("double", 1.5);
    rt("v32", srpc::v32{300}, [](const srpc::v32& a, const srpc::v32& b) { return a.get() == b.get(); });
    rt("v64", srpc::v64{-5}, [](const srpc::v64& a, const srpc::v64& b) { return a.get() == b.get(); });
    rt("std::string (raw bytes, NUL, invalid UTF-8)", std::string{char(0xff), char(0), char(0xc0), char(0x80), 'a'});
    rt("std::vector<Point3>", std::vector<Point3>{{1, 2, 3}, {4, 5, 6}});
    rt("std::map<int32_t, Point3>", std::map<int32_t, Point3>{{1, {1, 2, 3}}});
    rt("std::pair<int32_t, Point3>", std::pair<int32_t, Point3>{7, {1, 2, 3}});
    rt("std::vector<std::vector<int64_t>> (parity)", std::vector<std::vector<int64_t>>{{1, 2, 3}, {}, {-9001, INT64_MAX}});
    rt("std::set<int32_t> (parity)", std::set<int32_t>{3, 1});
    rt("std::map<int32_t, std::vector<int32_t>>", std::map<int32_t, std::vector<int32_t>>{{3, {9, 8}}, {1, {5}}});
    rt("std::unordered_map<int32_t, std::string>", std::unordered_map<int32_t, std::string>{{3, "three"}});
    rt("std::list<int32_t>", std::list<int32_t>{3, 3, 1});
    rt("std::pair<int32_t, std::string> (parity)", std::pair<int32_t, std::string>{17, "pair"});
    rt("std::vector<std::string> (marshal)", std::vector<std::string>{"alpha", "beta"});
    rt("std::map<std::string, std::vector<int>> (m.)", std::map<std::string, std::vector<int>>{{"k", {1, 2}}});
    rt("std::unordered_set<std::string> (marshal)", std::unordered_set<std::string>{"x"});
    rt("std::tuple<int32_t, int64_t> (lane)", std::tuple<int32_t, int64_t>{1, 2});
    {
        rusty::Vec<int32_t> v; v.push(1); v.push(2);
        srpc::BufferSink sink{};
        { srpc::BinaryWriteArchive a(srpc::make_sink_proxy_buffer(&sink)); srpc::Serialize_::serialize(v, a); }
        auto src = srpc::BufferSource::new_(sink.bytes.data(), sink.bytes.size());
        rusty::Vec<int32_t> back;
        { srpc::BinaryReadArchive r(srpc::make_source_proxy_buffer(&src)); srpc::Deserialize_::deserialize(back, r); }
        std::printf("%-44s hex=%s %s\n", "rusty::Vec<int32_t> (lane)", hex(sink).c_str(),
                    (back.len() == 2 && back[0] == 1 && back[1] == 2 && src.pos() == sink.bytes.size()) ? "ROUND-TRIP OK" : "ROUND-TRIP FAILED");
    }
    {
        auto m = rusty::BTreeMap<int32_t, int64_t>::new_(); m.insert(1, 10); m.insert(2, 20);
        srpc::BufferSink sink{};
        { srpc::BinaryWriteArchive a(srpc::make_sink_proxy_buffer(&sink)); srpc::Serialize_::serialize(m, a); }
        auto src = srpc::BufferSource::new_(sink.bytes.data(), sink.bytes.size());
        auto back = rusty::BTreeMap<int32_t, int64_t>::new_();
        { srpc::BinaryReadArchive r(srpc::make_source_proxy_buffer(&src)); srpc::Deserialize_::deserialize(back, r); }
        std::printf("%-44s hex=%s %s\n", "rusty::BTreeMap<int32_t, int64_t> (lane)", hex(sink).c_str(),
                    (back.len() == 2 && src.pos() == sink.bytes.size()) ? "ROUND-TRIP OK" : "ROUND-TRIP FAILED");
    }
    {
        rusty::String s = rusty::String::from("hi");
        std::printf("%-44s hex=%s\n", "rusty::String non-const lvalue", encode([&](srpc::BinaryWriteArchive& a) { srpc::Serialize_::serialize(s, a); }).c_str());
    }
    // every call shape of std::string / std::string_view: bytes must be identical
    std::string s("abc"); const std::string cs("abc");
    std::string_view sv("abc"); const std::string_view csv("abc");
    std::printf("%-44s hex=%s\n", "std::string rvalue", encode([](srpc::BinaryWriteArchive& a) { srpc::Serialize_::serialize(std::string("abc"), a); }).c_str());
    std::printf("%-44s hex=%s\n", "std::string non-const lvalue", encode([&](srpc::BinaryWriteArchive& a) { srpc::Serialize_::serialize(s, a); }).c_str());
    std::printf("%-44s hex=%s\n", "std::string const lvalue", encode([&](srpc::BinaryWriteArchive& a) { srpc::Serialize_::serialize(cs, a); }).c_str());
    std::printf("%-44s hex=%s\n", "std::string_view rvalue", encode([](srpc::BinaryWriteArchive& a) { srpc::Serialize_::serialize(std::string_view("abc"), a); }).c_str());
    std::printf("%-44s hex=%s\n", "std::string_view non-const lvalue", encode([&](srpc::BinaryWriteArchive& a) { srpc::Serialize_::serialize(sv, a); }).c_str());
    std::printf("%-44s hex=%s\n", "std::string_view const lvalue", encode([&](srpc::BinaryWriteArchive& a) { srpc::Serialize_::serialize(csv, a); }).c_str());
    return 0;
}
