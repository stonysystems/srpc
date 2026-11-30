#include "common.hpp"
#include <cstdio>
__attribute__((noinline)) const int* leak_local(int v) { volatile int x = v; static const volatile int* keep; keep = &x; return (const int*)keep; }
int main(int argc, char**) {
    auto poll = srpc::PollThread::create();   // proves the srpc runtime links and starts under ASan
    const int* p = leak_local(argc);
    std::printf("about to read dead stack slot\n"); std::fflush(stdout);
    int y = *p;                                 // stack-use-after-return
    std::printf("read %d\n", y);
    poll->shutdown();
    return 0;
}
