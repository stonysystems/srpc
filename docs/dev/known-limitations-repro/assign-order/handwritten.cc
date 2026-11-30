// K161, hand-written group: assigning a value that lives inside what the left side owns.
// The left side's operator= frees its storage before it reads the right side, so each
// *-self-* scenario reads freed memory (run.sh builds this under AddressSanitizer);
// each *-temp-first control moves the right side into a temporary first and runs clean.
//   vec-*       rusty::Vec (vec_port's generated Vec)   v = std::move(v[0].children)
//   stdvec-*    libc++ std::vector, the same assignment, for comparison
//   box-*       rusty::Box (include/rusty/box.hpp)      b = std::move(*b->next)
//   arc-*       rusty::Arc (include/rusty/arc.hpp)      a = *a->next, a the sole owner
//   option-*    rusty::Option (include/rusty/option.hpp)
//   vecdeque-*  rusty::VecDeque (include/rusty/vecdeque.hpp)
// Usage: handwritten <scenario>
#include <rusty/rusty.hpp>
#include <cstdio>
#include <cstring>
#include <optional>
#include <utility>
#include <vector>
import vec_port.vec;

namespace rusty { using ::rusty::port::vec::Vec; }

struct VNode { rusty::Vec<VNode> children; int value = 0; };
struct SNode { std::vector<SNode> children; int value = 0; };
struct BNode { int value = 0; std::optional<rusty::Box<BNode>> next; };
struct ANode { int value = 0; std::optional<rusty::Arc<ANode>> next; };
struct ONode { int value = 0; rusty::Option<rusty::Box<ONode>> next; };
struct QNode { int value = 0; rusty::VecDeque<QNode> kids; };

// [ {children [7, 8], 1}, {children [], 2} ]
static rusty::Vec<VNode> make_vec() {
    rusty::Vec<VNode> grandchildren;
    grandchildren.push(VNode{rusty::Vec<VNode>(), 7});
    grandchildren.push(VNode{rusty::Vec<VNode>(), 8});
    rusty::Vec<VNode> v;
    v.push(VNode{std::move(grandchildren), 1});
    v.push(VNode{rusty::Vec<VNode>(), 2});
    return v;
}

static std::vector<SNode> make_stdvec() {
    std::vector<SNode> grandchildren;
    grandchildren.push_back(SNode{{}, 7});
    grandchildren.push_back(SNode{{}, 8});
    std::vector<SNode> v;
    v.push_back(SNode{std::move(grandchildren), 1});
    v.push_back(SNode{{}, 2});
    return v;
}

// Node 1 owns node 2 through `next`.
static rusty::Box<BNode> make_box() {
    return rusty::Box<BNode>::new_(BNode{1, rusty::Box<BNode>::new_(BNode{2, std::nullopt})});
}

static rusty::Arc<ANode> make_arc() {
    return rusty::Arc<ANode>::new_(ANode{1, rusty::Arc<ANode>::new_(ANode{2, std::nullopt})});
}

int main(int argc, char** argv) {
    const char* w = argc > 1 ? argv[1] : "";
    if (!std::strcmp(w, "vec-self-move")) {
        rusty::Vec<VNode> v = make_vec();
        v = std::move(v[0].children);
        std::printf("vec-self-move: size=%zu first=%d\n", v.size(), v.size() ? v[0].value : -1);
    } else if (!std::strcmp(w, "vec-temp-first")) {
        rusty::Vec<VNode> v = make_vec();
        rusty::Vec<VNode> tmp(std::move(v[0].children));
        v = std::move(tmp);
        std::printf("vec-temp-first: size=%zu first=%d\n", v.size(), v.size() ? v[0].value : -1);
    } else if (!std::strcmp(w, "stdvec-self-move")) {
        std::vector<SNode> v = make_stdvec();
        v = std::move(v[0].children);
        std::printf("stdvec-self-move: size=%zu first=%d\n", v.size(), v.empty() ? -1 : v[0].value);
    } else if (!std::strcmp(w, "box-self-move")) {
        rusty::Box<BNode> b = make_box();
        b = std::move(*b->next);
        std::printf("box-self-move: value=%d\n", b->value);
    } else if (!std::strcmp(w, "box-temp-first")) {
        rusty::Box<BNode> b = make_box();
        rusty::Box<BNode> tmp(std::move(*b->next));
        b = std::move(tmp);
        std::printf("box-temp-first: value=%d\n", b->value);
    } else if (!std::strcmp(w, "arc-self-copy")) {
        rusty::Arc<ANode> a = make_arc();  // the only owner of node 1, which owns node 2
        a = *a->next;
        std::printf("arc-self-copy: value=%d\n", a->value);
    } else if (!std::strcmp(w, "arc-temp-first")) {
        rusty::Arc<ANode> a = make_arc();
        rusty::Arc<ANode> tmp(*a->next);
        a = std::move(tmp);
        std::printf("arc-temp-first: value=%d\n", a->value);
    } else if (!std::strcmp(w, "option-self-move")) {
        rusty::Option<rusty::Box<ONode>> head(rusty::Box<ONode>::new_(ONode{
            1, rusty::Option<rusty::Box<ONode>>(rusty::Box<ONode>::new_(
                   ONode{2, rusty::Option<rusty::Box<ONode>>(rusty::None)}))}));
        head = std::move((*head.unwrap_mut()).next);
        std::printf("option-self-move: %d\n", head.is_some() ? (*head.unwrap_mut()).value : -1);
    } else if (!std::strcmp(w, "vecdeque-self-move")) {
        rusty::VecDeque<QNode> q;
        QNode first{1, rusty::VecDeque<QNode>()};
        first.kids.push_back(QNode{7, rusty::VecDeque<QNode>()});
        q.push_back(std::move(first));
        q = std::move(q[0].kids);
        std::printf("vecdeque-self-move: %zu\n", q.len());
    } else {
        std::fprintf(stderr, "unknown scenario '%s'\n", w);
        return 2;
    }
    return 0;
}
