// K161, transpiled group: calls the C++ module that run.sh generates from shapes.rs with
// the pinned transpiler (module k161_shapes), with the inputs oracle.rs builds, one
// function per process. Under AddressSanitizer each call stops in its assignment; the
// Rust oracle prints 2, 2 and 7.
// Usage: driver <for-vec|for-hashmap|iflet-box>
#include <rusty/rusty.hpp>
#include <cstdio>
#include <cstring>
#include <utility>
import vec_port.vec;
import std_port;
import k161_shapes;

namespace rusty { using ::rusty::port::vec::Vec; }
namespace rusty { using ::std_port::collections::hash::map::HashMap; }

static Node leaf(int v) { return Node{.value = v, .kids = rusty::Vec<Node>::new_()}; }

static Node with_kids(int v) {
    Node n = leaf(v);
    n.kids.push(leaf(v * 10 + 1));
    n.kids.push(leaf(v * 10 + 2));
    return n;
}

int main(int argc, char** argv) {
    const char* which = argc > 1 ? argv[1] : "";
    if (!std::strcmp(which, "for-vec")) {
        rusty::Vec<Node> v = rusty::Vec<Node>::new_();
        v.push(with_kids(1));
        v.push(with_kids(2));
        std::printf("for-vec: %zu\n", for_vec(std::move(v)));
    } else if (!std::strcmp(which, "for-hashmap")) {
        rusty::HashMap<int32_t, H> inner = rusty::HashMap<int32_t, H>::new_();
        inner.insert(1, H{.value = 1, .inner = rusty::HashMap<int32_t, H>::new_()});
        inner.insert(2, H{.value = 2, .inner = rusty::HashMap<int32_t, H>::new_()});
        // One outer entry, as in oracle.rs.
        rusty::HashMap<int32_t, H> outer = rusty::HashMap<int32_t, H>::new_();
        outer.insert(10, H{.value = 10, .inner = std::move(inner)});
        std::printf("for-hashmap: %zu\n", for_hashmap(std::move(outer)));
    } else if (!std::strcmp(which, "iflet-box")) {
        Tree t = Tree::Node(rusty::Box<Tree>::new_(Tree::Leaf(7)));
        std::printf("iflet-box: %d\n", iflet_box(std::move(t)));
    } else {
        std::fprintf(stderr, "usage: driver <for-vec|for-hashmap|iflet-box>\n");
        return 2;
    }
    return 0;
}
