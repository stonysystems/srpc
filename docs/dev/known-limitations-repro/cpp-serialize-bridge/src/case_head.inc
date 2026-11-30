#include <cstdio>
#include <cstdint>
#include <string>
#include <string_view>
#include "srpc.hpp"
namespace app {
enum Color { Red = 1, Green = 2 };
enum Fixed : int64_t { FA = 1, FB = 2 };
struct Conv { int v = 0; operator int() const { return v; } };
enum Bare { B1 = 1 };   // unscoped enum with NO user overloads
inline void serialize(const Color& x, srpc::BinaryWriteArchive& a) { std::puts("  [user serialize(Color) ran]"); srpc::Serialize_::serialize(static_cast<uint8_t>(x), a); }
inline void serialize(const Fixed& x, srpc::BinaryWriteArchive& a) { std::puts("  [user serialize(Fixed) ran]"); srpc::Serialize_::serialize(static_cast<uint8_t>(x), a); }
inline void serialize(const Conv& x, srpc::BinaryWriteArchive& a) { std::puts("  [user serialize(Conv) ran]"); srpc::Serialize_::serialize(static_cast<uint8_t>(x.v), a); }
}
