#pragma once

#include "srpc/srpc.hpp"
#include <rusty/async.hpp>
#include <rusty/arc.hpp>
#include <rusty/box.hpp>
#include <rusty/result.hpp>

#include <errno.h>
#include <memory>

// IDL struct whose field is a C++ unscoped enum that has its own 1-byte serialize/deserialize pair.
namespace idlprobe {

struct erec {
    app::Color col;
    srpc::i32 after;
};

inline void serialize(const erec& o, srpc::BinaryWriteArchive& ar) {
    srpc::Serialize_::serialize(o.col, ar);
    srpc::Serialize_::serialize(o.after, ar);
}

inline srpc::BinaryWriteArchive& operator <<(srpc::BinaryWriteArchive& ar, const erec& o) { serialize(o, ar); return ar; }

inline void deserialize(erec& o, srpc::BinaryReadArchive& ar) {
    srpc::Deserialize_::deserialize(o.col, ar);
    srpc::Deserialize_::deserialize(o.after, ar);
}

inline srpc::BinaryReadArchive& operator >>(srpc::BinaryReadArchive& ar, erec& o) { deserialize(o, ar); return ar; }

} // namespace idlprobe



