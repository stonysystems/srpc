#include "pre.inc"
int main() { using H = ::std_port::hash::compat::DefaultHasher; std::printf("%d\n", (int)sizeof(rusty::HashSet<int32_t, H>)); }
