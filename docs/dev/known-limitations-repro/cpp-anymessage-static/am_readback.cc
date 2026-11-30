#include <cstdio>
#include <typeindex>
#include <rusty/arc.hpp>
#include <rusty/box.hpp>
#include <rusty/option.hpp>
#include <string>
#include "srpc.hpp"

struct GraphPayload {
    static constexpr int32_t kKind = 60;
    int32_t node_count{0};
    std::string label;

    void save(srpc::BinaryWriteArchive& archive) const {
        srpc::Serialize_::serialize(node_count, archive);
        srpc::Serialize_::serialize(label, archive);
    }
    void load(srpc::BinaryReadArchive& archive) {
        srpc::Deserialize_::deserialize(node_count, archive);
        srpc::Deserialize_::deserialize(label, archive);
    }
    int32_t kind() const { return kKind; }
};

static int registered_graph =
    srpc::SerializableRegistry::reg<GraphPayload>(GraphPayload::kKind);
import srpc.any_message;
static size_t name_len_in_static = [] {
    srpc::reg_any_message_as<GraphPayload>("demo.GraphPayload");
    return (size_t)srpc::any_message_registry::name_for_type_owned(std::type_index(typeid(GraphPayload))).len();
}();
int main() {
    size_t now = srpc::any_message_registry::name_for_type_owned(std::type_index(typeid(GraphPayload))).len();
    std::printf("name length read back inside the static initializer: %zu; in main: %zu\n", name_len_in_static, now);
    return 0;
}
