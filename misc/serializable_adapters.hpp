#pragma once

// Included in the exported module epilogue after the canonical declarations.
// The generic bridges and STL trait adapters provide C++ call dispatch only.
// Canonical Rust functions own byte handling and collection traversal.
namespace srpc {

template<class T> inline constexpr bool stl_deserialize_key = [] {
    if constexpr (requires { typename T::key_compare; }) {
        return std::totally_ordered<typename T::key_type>;
    } else if constexpr (requires { typename T::hasher; }) {
        return std::equality_comparable<typename T::key_type>
            && requires(const typename T::key_type& key) { std::hash<typename T::key_type>{}(key); };
    } else return true;
}();

// A C++ type implements the canonical traits in one of two ways. A canonical
// impl is a generated trait-lane function, `Serialize_::impl_::serialize(
// impl_::tag, const T&, ...)`, marked by a generated `impls_Serialize`
// specialization. A C++ type instead brings its own `serialize` and
// `deserialize`, found by ADL on the payload or archive; the string and STL
// operations of serializable_support.hpp are such a pair. This block makes the
// second kind an implementor as well: it marks the type and gives it a lane
// that forwards to its own pair.
//
// Why the lane matters: the generated variadic dispatcher
// `Serialize_::serialize(S&&, R&&...)` forwards to the tag lane, and it beats
// the generic `Serialize_::serialize<T>(const T&, ...)` for every rvalue and
// non-const lvalue; only a const lvalue reaches the generic. Without an
// exact-type lane, a type that merely converts to a canonical implementor (an
// unscoped enum, bool, char, float, a class with `operator int`) reached the
// int32_t or double impl by implicit conversion. Decoding needs an lvalue of
// the exact type, so it still found the type's own pair: an enum whose pair
// writes one byte was written as four bytes and read as one, and bool, char
// and float encoded although nothing serializes them. So a non-implementor
// gets a deleted exact-type lane. Overload resolution prefers it to any
// conversion, the tag call becomes ill-formed, the dispatcher drops out, and
// the call reaches the bridge, which rejects the type as before.
//
// Why the marker matters: a canonical generic impl such as
// `impl<T: Serialize> Serialize for Vec<T>` is lowered to `requires
// has_Serialize<T>`, so without it a `rusty::Vec`, `BTreeMap` or other
// canonical container of a C++ type or of `std::string` does not compile.
//
// What the marker means: a type is marked when an ADL-found
// `serialize(const T&, BinaryWriteArchive&)` (or `deserialize(T&,
// BinaryReadArchive&)`) is callable, including through an implicit conversion
// or a base class, and it is then written by whichever overload ADL picks. An
// STL shape is an implementor only when its elements are, so container shape
// alone does not make an unsupported element serializable. A shape with a
// generated generic impl keeps the generated marker and is never probed, so
// for a container of implementors the canonical impl is used even when a
// consumer declares its own overload for, say, `rusty::Vec<Pt>`, and a
// consumer's unconstrained catch-all template with a deduced return type is
// never instantiated for the container itself. The erased `SerializeAdapter<U>`
// dereferences a pointer-like U only when U is not marked, so a handle with
// its own pair is written by that pair.
//
// Ordering: a marker, like every concept satisfaction, is fixed by its first
// evaluation in a translation unit, and every `Serialize_::serialize` or
// `Deserialize_::deserialize` call evaluates it for its payload type. Declare
// a type's pair before the type, or anything containing it, is first
// serialized, deserialized or queried with `has_Serialize`/`has_Deserialize`
// in the translation unit, as rpcgen output does. Otherwise a later canonical
// container or `std::tuple` of the type fails to compile. A marker that
// differs between two points of a program is ill-formed, no diagnostic
// required.
//
// Explicit template arguments: each lane takes `int...` first, so
// `serialize<E0>(tag, ...)`, which the generated dispatcher's explicit-argument
// overload forwards, never selects it; otherwise `Serialize_::serialize<Pt>(
// Pt{}, ar)` would be ambiguous between the two dispatchers. An explicit
// argument still converts the payload before any lane sees it, so
// `Serialize_::serialize<uint8_t>(int32_t{300}, ar)` writes one byte. This
// header cannot see that conversion.
namespace adl_impl_ {
void serialize();
void deserialize();

// The shapes srpc.serializable gives a generated generic impl, spelled as its
// `impls_Serialize`/`impls_Deserialize` specializations spell them. A new
// generic impl in misc/serializable.rs belongs here too; a shape missing from
// this list is still served by its generated lane, but is ADL-probed first.
template<class T> inline constexpr bool canonical_generic = false;
template<class T> inline constexpr bool canonical_generic<rusty::Vec<T>> = true;
template<class T> inline constexpr bool canonical_generic<rusty::BTreeSet<T>> = true;
template<class K, class V> inline constexpr bool canonical_generic<rusty::BTreeMap<K, V>> = true;
template<class T> inline constexpr bool canonical_generic<rusty::HashSet<T>> = true;
template<class K, class V> inline constexpr bool canonical_generic<rusty::HashMap<K, V>> = true;
template<class First, class Second> inline constexpr bool canonical_generic<std::tuple<First, Second>> = true;

template<class T> concept adl_serialize =
    requires(const T& value, BinaryWriteArchive& archive) { serialize(value, archive); };
template<class T> concept adl_deserialize =
    requires(T& value, BinaryReadArchive& archive) { deserialize(value, archive); };

template<class T> inline constexpr bool serialize_implementor = [] {
    if constexpr (canonical_generic<T>) {
        return false;
    } else if constexpr (std::is_same_v<T, std::string> || std::is_same_v<T, std::string_view>) {
        return true;
    } else if constexpr (rusty::srpc_stl_pair<T>) {
        return has_Serialize<typename T::first_type> && has_Serialize<typename T::second_type>;
    } else if constexpr (rusty::srpc_stl_map<T>) {
        return has_Serialize<typename T::key_type> && has_Serialize<typename T::mapped_type>;
    } else if constexpr (rusty::srpc_stl_sequence<T>) {
        return has_Serialize<typename T::value_type>;
    } else return adl_serialize<T>;
}();

template<class T> inline constexpr bool deserialize_implementor = [] {
    if constexpr (canonical_generic<T>) {
        return false;
    } else if constexpr (std::is_same_v<T, std::string>) {
        return true;
    } else if constexpr (rusty::srpc_stl_pair<T>) {
        return has_Deserialize<typename T::first_type> && has_Deserialize<typename T::second_type>;
    } else if constexpr (rusty::srpc_stl_map<T>) {
        return has_Deserialize<typename T::key_type> && has_Deserialize<typename T::mapped_type>
            && std::default_initializable<typename T::key_type>
            && std::default_initializable<typename T::mapped_type>
            && stl_deserialize_key<T>;
    } else if constexpr (rusty::srpc_stl_sequence<T>) {
        return has_Deserialize<typename T::value_type>
            && std::default_initializable<typename T::value_type>
            && stl_deserialize_key<T>;
    } else return adl_deserialize<T>;
}();
}

template<class T> requires adl_impl_::serialize_implementor<T>
struct impls_Serialize<T> : std::true_type {};
template<class T> requires adl_impl_::deserialize_implementor<T>
struct impls_Deserialize<T> : std::true_type {};

namespace Serialize_::impl_ {
template<int..., class T> requires adl_impl_::serialize_implementor<T>
void serialize(tag, const T& value, BinaryWriteArchive& archive) {
    rusty::srpc_adl_serialize(value, archive);
}
template<int..., class T> requires (!has_Serialize<T>)
void serialize(tag, const T&, BinaryWriteArchive&) = delete;
}
namespace Deserialize_::impl_ {
template<int..., class T> requires adl_impl_::deserialize_implementor<T>
void deserialize(tag, T& value, BinaryReadArchive& archive) {
    rusty::srpc_adl_deserialize(value, archive);
}
template<int..., class T> requires (!has_Deserialize<T>)
void deserialize(tag, T&, BinaryReadArchive&) = delete;
}

// The bridges take the lane for every implementor, canonical or C++. A
// non-implementor goes through the poison-scoped ADL adapter, whose failure is
// the diagnostic a type without a serializer has always produced. The
// canonical generic `Serialize_::serialize<T>` cannot stand in for the lane
// call: it outranks the lane's dispatcher, so it would call this bridge again.
namespace Serialize_ {
namespace adl_detail_ { void serialize(); }
template<class T>
void adl_serialize_bridge(const T& value, BinaryWriteArchive& archive) {
    if constexpr (has_Serialize<T>) {
        serialize(impl_::tag{}, value, archive);
    } else {
        rusty::srpc_adl_serialize(value, archive);
    }
}
}
namespace Deserialize_ {
namespace adl_detail_ { void deserialize(); }
template<class T>
void adl_deserialize_bridge(T& value, BinaryReadArchive& archive) {
    if constexpr (has_Deserialize<T>) {
        deserialize(impl_::tag{}, value, archive);
    } else {
        rusty::srpc_adl_deserialize(value, archive);
    }
}
}

// Whether a payload reaches the trait through these adapters: a canonical
// impl (`has_Serialize`, the generated implementor marker), a string or an STL
// pair, map or sequence whose elements qualify in turn, or a C++ class that
// derives the interface. The generated `SerializeAdapter<U>` is the trait's
// generic forwarder and is complete for every U, so its completeness proves
// nothing: an unsupported payload would fail only inside the forwarder's body.
// These concepts are the support contract, and they constrain the STL
// specializations below. Container shape alone does not make an unsupported
// element serializable.
template<class T> consteval bool serialize_adapter_element();
template<class T> consteval bool deserialize_adapter_element();

template<class T> inline constexpr bool stl_serialize_adapter = [] {
    if constexpr (std::is_same_v<T, std::string> || std::is_same_v<T, std::string_view>) {
        return true;
    } else if constexpr (rusty::srpc_stl_pair<T>) {
        return serialize_adapter_element<typename T::first_type>()
            && serialize_adapter_element<typename T::second_type>();
    } else if constexpr (rusty::srpc_stl_map<T>) {
        return serialize_adapter_element<typename T::key_type>()
            && serialize_adapter_element<typename T::mapped_type>();
    } else if constexpr (rusty::srpc_stl_sequence<T>) {
        return serialize_adapter_element<typename T::value_type>();
    } else return false;
}();

template<class T> inline constexpr bool stl_deserialize_adapter = [] {
    if constexpr (std::is_same_v<T, std::string>) {
        return true;
    } else if constexpr (rusty::srpc_stl_pair<T>) {
        return deserialize_adapter_element<typename T::first_type>()
            && deserialize_adapter_element<typename T::second_type>();
    } else if constexpr (rusty::srpc_stl_map<T>) {
        return deserialize_adapter_element<typename T::key_type>()
            && deserialize_adapter_element<typename T::mapped_type>()
            && std::default_initializable<typename T::key_type>
            && std::default_initializable<typename T::mapped_type>
            && stl_deserialize_key<T>;
    } else if constexpr (rusty::srpc_stl_sequence<T>) {
        return deserialize_adapter_element<typename T::value_type>()
            && std::default_initializable<typename T::value_type>
            && stl_deserialize_key<T>;
    } else return false;
}();

template<class T> consteval bool serialize_adapter_element() {
    return has_Serialize<T> || stl_serialize_adapter<T> || std::is_base_of_v<Serialize, T>;
}
template<class T> consteval bool deserialize_adapter_element() {
    return has_Deserialize<T> || stl_deserialize_adapter<T> || std::is_base_of_v<Deserialize, T>;
}
template<class T> concept serialize_adapter_supported = serialize_adapter_element<std::remove_cvref_t<T>>();
template<class T> concept deserialize_adapter_supported = deserialize_adapter_element<std::remove_cvref_t<T>>();

template<class T> requires stl_serialize_adapter<T>
class SerializeAdapter<T> final : public Serialize {
    T value_;
public:
    SerializeAdapter(T value) : value_(std::move(value)) {}
    SerializeAdapter(SerializeAdapter&& other) : value_(std::move(other.value_)) {}
    void serialize(BinaryWriteArchive& archive) const override {
        rusty::srpc_adl_serialize(value_, archive);
    }
};

template<class T> requires stl_serialize_adapter<T>
class SerializeAdapterRef<T> final : public Serialize {
    const T& value_;
public:
    explicit SerializeAdapterRef(const T& value) : value_(value) {}
    void serialize(BinaryWriteArchive& archive) const override {
        rusty::srpc_adl_serialize(value_, archive);
    }
};

template<class T> requires stl_serialize_adapter<T>
class SerializeAdapterRefMut<T> final : public Serialize {
    T& value_;
public:
    explicit SerializeAdapterRefMut(T& value) : value_(value) {}
    void serialize(BinaryWriteArchive& archive) const override {
        rusty::srpc_adl_serialize(value_, archive);
    }
};

template<class T> requires stl_deserialize_adapter<T>
class DeserializeAdapter<T> final : public Deserialize {
    T value_;
public:
    DeserializeAdapter(T value) : value_(std::move(value)) {}
    DeserializeAdapter(DeserializeAdapter&& other) : value_(std::move(other.value_)) {}
    void deserialize(BinaryReadArchive& archive) override {
        rusty::srpc_adl_deserialize(value_, archive);
    }
};

template<class T> requires stl_deserialize_adapter<T>
class DeserializeAdapterRef<T> final : public Deserialize {
    const T& value_;
public:
    explicit DeserializeAdapterRef(const T& value) : value_(value) {}
    void deserialize(BinaryReadArchive&) override {
        std::abort();  // A const reference cannot expose mutable trait dispatch.
    }
};

template<class T> requires stl_deserialize_adapter<T>
class DeserializeAdapterRefMut<T> final : public Deserialize {
    T& value_;
public:
    explicit DeserializeAdapterRefMut(T& value) : value_(value) {}
    void deserialize(BinaryReadArchive& archive) override {
        rusty::srpc_adl_deserialize(value_, archive);
    }
};

// Preserve the established non-template entry points and concrete adapter ABI.
// Each body forwards to the same canonical helpers used by the STL templates.
namespace Serialize_ {
void serialize(const std::string& value, BinaryWriteArchive& archive) {
    ::srpc::serialize<BinaryWriteArchive>(value, archive);
}
void serialize(const std::string_view& value, BinaryWriteArchive& archive) {
    ::srpc::serialize<BinaryWriteArchive>(value, archive);
}
}
namespace Deserialize_ {
void deserialize(std::string& value, BinaryReadArchive& archive) {
    ::srpc::deserialize<BinaryReadArchive>(value, archive);
}
}
namespace rusty_ext {
void serialize(const std::string& value, BinaryWriteArchive& archive) {
    Serialize_::serialize(value, archive);
}
void serialize(const std::string_view& value, BinaryWriteArchive& archive) {
    Serialize_::serialize(value, archive);
}
void deserialize(std::string& value, BinaryReadArchive& archive) {
    Deserialize_::deserialize(value, archive);
}
}

template<>
class SerializeAdapter<std::string> final : public Serialize {
    std::string value_;
public:
    SerializeAdapter(std::string value);
    SerializeAdapter(SerializeAdapter&& other);
    void serialize(BinaryWriteArchive& archive) const override;
};
SerializeAdapter<std::string>::SerializeAdapter(std::string value) : value_(std::move(value)) {}
SerializeAdapter<std::string>::SerializeAdapter(SerializeAdapter&& other) : value_(std::move(other.value_)) {}
void SerializeAdapter<std::string>::serialize(BinaryWriteArchive& archive) const { Serialize_::serialize(value_, archive); }

template<>
class SerializeAdapterRef<std::string> final : public Serialize {
    const std::string& value_;
public:
    explicit SerializeAdapterRef(const std::string& value);
    void serialize(BinaryWriteArchive& archive) const override;
};
SerializeAdapterRef<std::string>::SerializeAdapterRef(const std::string& value) : value_(value) {}
void SerializeAdapterRef<std::string>::serialize(BinaryWriteArchive& archive) const { Serialize_::serialize(value_, archive); }

template<>
class SerializeAdapterRefMut<std::string> final : public Serialize {
    std::string& value_;
public:
    explicit SerializeAdapterRefMut(std::string& value);
    void serialize(BinaryWriteArchive& archive) const override;
};
SerializeAdapterRefMut<std::string>::SerializeAdapterRefMut(std::string& value) : value_(value) {}
void SerializeAdapterRefMut<std::string>::serialize(BinaryWriteArchive& archive) const { Serialize_::serialize(value_, archive); }

template<>
class SerializeAdapter<std::string_view> final : public Serialize {
    std::string_view value_;
public:
    SerializeAdapter(std::string_view value);
    SerializeAdapter(SerializeAdapter&& other);
    void serialize(BinaryWriteArchive& archive) const override;
};
SerializeAdapter<std::string_view>::SerializeAdapter(std::string_view value) : value_(std::move(value)) {}
SerializeAdapter<std::string_view>::SerializeAdapter(SerializeAdapter&& other) : value_(std::move(other.value_)) {}
void SerializeAdapter<std::string_view>::serialize(BinaryWriteArchive& archive) const { Serialize_::serialize(value_, archive); }

template<>
class SerializeAdapterRef<std::string_view> final : public Serialize {
    const std::string_view& value_;
public:
    explicit SerializeAdapterRef(const std::string_view& value);
    void serialize(BinaryWriteArchive& archive) const override;
};
SerializeAdapterRef<std::string_view>::SerializeAdapterRef(const std::string_view& value) : value_(value) {}
void SerializeAdapterRef<std::string_view>::serialize(BinaryWriteArchive& archive) const { Serialize_::serialize(value_, archive); }

template<>
class SerializeAdapterRefMut<std::string_view> final : public Serialize {
    std::string_view& value_;
public:
    explicit SerializeAdapterRefMut(std::string_view& value);
    void serialize(BinaryWriteArchive& archive) const override;
};
SerializeAdapterRefMut<std::string_view>::SerializeAdapterRefMut(std::string_view& value) : value_(value) {}
void SerializeAdapterRefMut<std::string_view>::serialize(BinaryWriteArchive& archive) const { Serialize_::serialize(value_, archive); }

template<>
class DeserializeAdapter<std::string> final : public Deserialize {
    std::string value_;
public:
    DeserializeAdapter(std::string value);
    DeserializeAdapter(DeserializeAdapter&& other);
    void deserialize(BinaryReadArchive& archive) override;
};
DeserializeAdapter<std::string>::DeserializeAdapter(std::string value) : value_(std::move(value)) {}
DeserializeAdapter<std::string>::DeserializeAdapter(DeserializeAdapter&& other) : value_(std::move(other.value_)) {}
void DeserializeAdapter<std::string>::deserialize(BinaryReadArchive& archive) { Deserialize_::deserialize(value_, archive); }

template<>
class DeserializeAdapterRef<std::string> final : public Deserialize {
    const std::string& value_;
public:
    explicit DeserializeAdapterRef(const std::string& value);
    void deserialize(BinaryReadArchive& archive) override;
};
DeserializeAdapterRef<std::string>::DeserializeAdapterRef(const std::string& value) : value_(value) {}
void DeserializeAdapterRef<std::string>::deserialize(BinaryReadArchive&) { std::abort(); }

template<>
class DeserializeAdapterRefMut<std::string> final : public Deserialize {
    std::string& value_;
public:
    explicit DeserializeAdapterRefMut(std::string& value);
    void deserialize(BinaryReadArchive& archive) override;
};
DeserializeAdapterRefMut<std::string>::DeserializeAdapterRefMut(std::string& value) : value_(value) {}
void DeserializeAdapterRefMut<std::string>::deserialize(BinaryReadArchive& archive) { Deserialize_::deserialize(value_, archive); }

}  // namespace srpc
