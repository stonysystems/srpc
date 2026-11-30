#include "pre.inc"
#include "types.inc"
namespace geo {
// a consumer's own overloads for canonical shapes of Point3 (must not be called)
inline void serialize(const rusty::Vec<Point3>&, WA& a) { ++g_user; w16(0xBEEF, a); }
inline void serialize(const std::tuple<Point3, int32_t>&, WA& a) { ++g_user; w16(0xBEEF, a); }
}
using geo::Point3;
template<class T> static void rt(const char* n, const T& v) {
    srpc::BufferSink sink{};
    g_ser = 0; { WA a(srpc::make_sink_proxy_buffer(&sink)); srpc::Serialize_::serialize(v, a); }
    int s = g_ser; g_de = 0;
    T out = [] { if constexpr (requires { T::new_(); }) return T::new_(); else return T{}; }();
    srpc::BufferSource src = srpc::BufferSource::new_(sink.bytes.data(), sink.bytes.size());
    { RA r(srpc::make_source_proxy_buffer(&src)); srpc::Deserialize_::deserialize(out, r); }
    std::printf("RT %s bytes=%zu consumed=%zu ser=%d de=%d\n", n, (size_t)sink.bytes.size(), (size_t)src.pos(), s, g_de);
}
#define C(x) std::printf("%-55s %d\n", #x, (int)(x))
int main() {
    // --- explicit template arguments
    ENC("expl u8<-i32{300}", srpc::Serialize_::serialize<uint8_t>(int32_t{300}, a));
    ENC("expl i32<-true", srpc::Serialize_::serialize<int32_t>(true, a));
    { cv::UEP e = cv::P2; ENC("expl u8<-UEP lvalue (own pair)", srpc::Serialize_::serialize<uint8_t>(e, a)); }
    ENC("expl u8<-UEP rvalue (own pair)", srpc::Serialize_::serialize<uint8_t>(cv::P2, a));
    { cv::UEP e = cv::P2; ENC("deduced UEP lvalue", srpc::Serialize_::serialize(e, a)); }
    { cv::SEP e = cv::SEP::B; ENC("deduced SEP lvalue", srpc::Serialize_::serialize(e, a)); }
    // --- containers
    Point3 p{1, 2, 3};
    rt("Point3", p);
    rt("std::vector<Point3>", std::vector<Point3>{p, p});
    rt("std::list<Point3>", std::list<Point3>{p});
    rt("std::unordered_map<int32_t,Point3>", std::unordered_map<int32_t, Point3>{{1, p}});
    rt("std::pair<Point3,std::string>", std::pair<Point3, std::string>{p, "ab"});
    { auto v = rusty::Vec<Point3>::new_(); v.push(p); v.push(p); rt("rusty::Vec<Point3>", v); }
    { auto v = rusty::Vec<std::string>::new_(); v.push(std::string("ab")); rt("rusty::Vec<std::string>", v); }
    { auto v = rusty::BTreeSet<std::string>::new_(); v.insert(std::string("ab")); rt("rusty::BTreeSet<std::string>", v); }
    { auto m = rusty::BTreeMap<std::string, Point3>::new_(); m.insert(std::string("k"), p); rt("rusty::BTreeMap<std::string,Point3>", m); }
    rt("std::tuple<std::string,Point3>", std::tuple<std::string, Point3>{"ab", p});
    // --- user overloads for canonical shapes are not called
    { auto v = rusty::Vec<Point3>::new_(); v.push(p); ENC("user-ovl rusty::Vec<Point3> nonconst lv", srpc::Serialize_::serialize(v, a));
      const auto& cvr = v; ENC("user-ovl rusty::Vec<Point3> const lv", srpc::Serialize_::serialize(cvr, a)); }
    { std::tuple<Point3, int32_t> t{p, 7}; ENC("user-ovl tuple nonconst lv", srpc::Serialize_::serialize(t, a));
      const auto& ct = t; ENC("user-ovl tuple const lv", srpc::Serialize_::serialize(ct, a));
      ENC("user-ovl tuple rv", srpc::Serialize_::serialize(std::tuple<Point3, int32_t>{p, 7}, a)); }
    // --- conversions / bases
    { geo::DerPt d; d.x = 1; d.y = 2; d.z = 3; ENC("DerPt", srpc::Serialize_::serialize(d, a)); }
    { cv::ConvStr c; ENC("ConvStr", srpc::Serialize_::serialize(c, a)); }
    { cv::UE e = cv::UE2; ENC("cv::UE (neighbour FromInt pair)", srpc::Serialize_::serialize(e, a)); }
    { geo::DerPt d; rt("DerPt roundtrip", d); }
    // --- markers and adapter concepts
    C(srpc::has_Serialize<Point3>); C(srpc::has_Deserialize<Point3>);
    C(srpc::has_Serialize<geo::DerPt>); C(srpc::has_Deserialize<geo::DerPt>);
    C(srpc::has_Serialize<cv::ConvStr>); C(srpc::has_Deserialize<cv::ConvStr>);
    C(srpc::has_Serialize<cv::UE>); C(srpc::has_Deserialize<cv::UE>);
    C(srpc::has_Serialize<bare::UE>); C(srpc::has_Deserialize<bare::UE>);
    C(srpc::has_Serialize<bool>); C(srpc::has_Serialize<int32_t>);
    C(srpc::has_Serialize<std::vector<bool>>); C(srpc::has_Serialize<std::vector<Point3>>);
    C(srpc::has_Serialize<rusty::Vec<Point3>>); C(srpc::has_Deserialize<rusty::Vec<Point3>>);
    C((srpc::has_Serialize<rusty::HashSet<int32_t>>)); C((srpc::has_Deserialize<rusty::HashSet<int32_t>>));
    C((srpc::has_Serialize<rusty::HashMap<int32_t, int32_t>>));
    C(srpc::serialize_adapter_supported<Point3>); C(srpc::deserialize_adapter_supported<Point3>);
    C(srpc::serialize_adapter_supported<std::vector<Point3>>); C(srpc::deserialize_adapter_supported<std::vector<Point3>>);
    C(srpc::serialize_adapter_supported<rusty::Arc<int32_t>>);
    C(srpc::serialize_adapter_supported<hd::Handle>);
    // --- owning adapters on pointer-like types
    { geo::Point3 q{1, 2, 3}; hd::Handle h{&q}; srpc::SerializeAdapter<hd::Handle> ad(h); ENC("SerializeAdapter<Handle w/ pair>", ad.serialize(a)); }
    { srpc::SerializeAdapter<rusty::Arc<int32_t>> ad(rusty::Arc<int32_t>::new_(7)); ENC("SerializeAdapter<Arc<int32_t>>", ad.serialize(a)); }
    { uint8_t buf[4] = {5, 0, 0, 0}; srpc::BufferSource src = srpc::BufferSource::new_(buf, 4);
      srpc::DeserializeAdapter<std::unique_ptr<int32_t>> ad(std::make_unique<int32_t>(0));
      { RA r(srpc::make_source_proxy_buffer(&src)); ad.deserialize(r); }
      std::printf("DeserializeAdapter<unique_ptr<int32_t>> consumed=%zu\n", (size_t)src.pos()); }
}
