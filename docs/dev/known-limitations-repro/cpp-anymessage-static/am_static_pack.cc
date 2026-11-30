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
// File scope, after textual includes:
import srpc.any_message;
static int registered_graph_name =
    srpc::reg_any_message_as<GraphPayload>("demo.GraphPayload");
int main() {
    std::printf("static registration returned %d\n", registered_graph_name);
    std::fflush(stdout);
    GraphPayload payload;
    payload.node_count = 42;
    auto message = srpc::AnyMessage::pack<GraphPayload>(rusty::Arc<GraphPayload>::make(payload));
    std::printf("packed\n");
    return 0;
}
