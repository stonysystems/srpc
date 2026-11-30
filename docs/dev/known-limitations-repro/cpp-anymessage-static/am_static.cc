#include <typeindex>
#include <cstdio>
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
static int registered_graph_name =
    srpc::reg_any_message_as<GraphPayload>("demo.GraphPayload");
int main() {
    auto n = srpc::any_message_registry::name_for_type_owned(std::type_index(typeid(GraphPayload)));
    std::printf("static reg returned %d; name empty after main starts: %d\n", registered_graph_name, (int)(n.len() == 0));
    return 0;
}
