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
int main() {
    std::printf("numeric static reg returned %d\n", registered_graph);
    auto p = srpc::SerializableRegistry::create(GraphPayload::kKind);
    std::printf("create(60) returned a holder\n");
    return 0;
}
