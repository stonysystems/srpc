namespace kk {
struct LK { int32_t v = 0; bool operator<(const LK& o) const { return v < o.v; } };
inline void serialize(const LK& x, WA& a) { srpc::Serialize_::serialize(x.v, a); }
inline void deserialize(LK& x, RA& a) { srpc::Deserialize_::deserialize(x.v, a); }
struct HK { int32_t v = 0; bool operator==(const HK& o) const { return v == o.v; } };
struct HKHash { size_t operator()(const HK& k) const { return (size_t)k.v; } };
inline void serialize(const HK& x, WA& a) { srpc::Serialize_::serialize(x.v, a); }
inline void deserialize(HK& x, RA& a) { srpc::Deserialize_::deserialize(x.v, a); }
struct D : srpc::Serialize { int32_t v = 7; void serialize(WA& a) const override { srpc::Serialize_::serialize(v, a); } };
}
using LMap = std::map<kk::LK, int32_t>;
using HMap = std::unordered_map<kk::HK, int32_t, kk::HKHash>;
static uint8_t kbuf[] = {0x01, 3,0,0,0, 9,0,0,0};
