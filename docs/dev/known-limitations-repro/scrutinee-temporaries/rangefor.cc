// S13, hand-written C++: why the transpiled for loops keep their borrow. The emitter
// lowers reactor/reactor.rs:771 and :779 to a range-for whose initializer takes the
// borrow, in a member form and a UFCS form (srpc.reactor.cppm:7891 and :7900, :9347
// and :9357 at fad6fde). C++23 keeps a range-for initializer's temporaries alive for
// the whole loop, so the borrow is held in the body. The negative control hoists the
// same initializer into a statement of its own, which is what the emitter does with an
// if-let, match or while-let head: its temporaries die at the end of that statement,
// and the body runs with the borrow released. Events as in scrutinee.rs (1 = held).
#include <cstdint>
#include <cstdio>
#include <rusty/rusty.hpp>

static void note(uint32_t scenario, uint32_t event) { std::printf("%u %u\n", scenario, event); }

struct WaitAllLike {
    rusty::RefCell<rusty::Option<uint32_t>> events_{rusty::Option<uint32_t>(4u)};
};

int main() {
    std::printf("# __cplusplus=%ld\n", (long)__cplusplus);
    WaitAllLike w;
    const WaitAllLike& self_ = w;
    for (auto&& e : rusty::for_in(rusty::iter(self_.events_.borrow()))) {
        (void)e;
        note(13, self_.events_.try_borrow_mut().is_err() ? 1 : 0);
    }
    for (auto&& e : rusty::for_in(rusty::iter(rusty::borrow(self_.events_)))) {
        (void)e;
        note(13, self_.events_.try_borrow_mut().is_err() ? 1 : 0);
    }
    {
        auto&& hoisted = rusty::for_in(rusty::iter(self_.events_.borrow()));
        for (auto&& e : hoisted) {
            (void)e;
            note(13, self_.events_.try_borrow_mut().is_err() ? 1 : 0);
        }
    }
    note(0, 1);
    return 0;
}
