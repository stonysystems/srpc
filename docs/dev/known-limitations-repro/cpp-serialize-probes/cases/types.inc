namespace geo {
struct Point3 { double x{}; double y{}; double z{}; };
inline void serialize(const Point3& v, WA& a) { ++g_ser; srpc::Serialize_::serialize(v.x, a); srpc::Serialize_::serialize(v.y, a); srpc::Serialize_::serialize(v.z, a); }
inline void deserialize(Point3& v, RA& a) { ++g_de; srpc::Deserialize_::deserialize(v.x, a); srpc::Deserialize_::deserialize(v.y, a); srpc::Deserialize_::deserialize(v.z, a); }
struct DerPt : Point3 { int extra = 9; };
inline bool operator<(const Point3& l, const Point3& r) { return l.x < r.x; }
}
namespace cv {
struct ConvStr { std::string s = "xy"; operator std::string() const { return s; } };
enum UE { UE1 = 1, UE2 = 2 };                         // unscoped, no pair, but a neighbour accepts int
struct FromInt { int v = 2; FromInt() = default; FromInt(int x) : v(x) {} };
inline void serialize(const FromInt& x, WA& a) { ++g_ser; w16(static_cast<uint16_t>(x.v), a); }
inline void deserialize(FromInt& x, RA& a) { ++g_de; x.v = r16(a); }
enum UEP : uint8_t { P1 = 1, P2 = 2 };                 // unscoped with own pair (u16)
inline void serialize(const UEP& x, WA& a) { ++g_user; w16(static_cast<uint16_t>(x), a); }
inline void deserialize(UEP& x, RA& a) { ++g_user; x = static_cast<UEP>(r16(a)); }
enum class SEP : uint8_t { A = 1, B = 2 };             // scoped with own pair (u16)
inline void serialize(const SEP& x, WA& a) { ++g_user; w16(static_cast<uint16_t>(x), a); }
inline void deserialize(SEP& x, RA& a) { ++g_user; x = static_cast<SEP>(r16(a)); }
}
namespace bare {
enum UE { UE1 = 1, UE2 = 2 };
struct ConvInt { int v = 2; operator int() const { return v; } };
}
namespace hd {
struct Handle { geo::Point3* p = nullptr; geo::Point3* operator->() const { return p; } geo::Point3& operator*() const { return *p; } };
inline void serialize(const Handle&, WA& a) { ++g_user; w16(0xEEEE, a); }
}
