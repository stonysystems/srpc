#include "pre.inc"
import srpc.reactor;
int main() { std::printf("is_same<srpc::FdSet, rusty::HashSet<int32_t>>=%d\n", (int)std::is_same_v<srpc::FdSet, rusty::HashSet<int32_t>>); }
