// The C++ side of K162's probe: runs the module the pinned transpiler generates from
// scrutinee.rs and prints one "scenario event" line per probe_note call, the format
// rust_main.rs prints for rustc's build.
#include <cstdint>
#include <cstdio>
#include <rusty/rusty.hpp>
import scrutinee_probe;

extern "C" void probe_note(uint32_t scenario, uint32_t event) {
    std::printf("%u %u\n", scenario, event);
    std::fflush(stdout);
}

int main() {
    std::printf("# __cplusplus=%ld\n", (long)__cplusplus);
    run();
    return 0;
}
