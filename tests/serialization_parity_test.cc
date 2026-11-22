#include <gtest/gtest.h>
#include <unistd.h>
#include <rusty/rusty.hpp>

import std;
import rusty;
import srpc.serializable;
import srpc.any_message;
import srpc.serializable_envelope;

namespace {

struct UnsupportedSerializationField {};
struct NonDefaultDeserializationField final : srpc::Deserialize {
  explicit NonDefaultDeserializationField(int);
  void deserialize(srpc::BinaryReadArchive&) override {}
};
// SerializeAdapter<T> is the trait's generic forwarder, complete for every T, so
// support is the adapter header's concept, not the adapter's completeness.
template<class T> concept HasSerializeAdapter = srpc::serialize_adapter_supported<T>;
template<class T> concept HasDeserializeAdapter = srpc::deserialize_adapter_supported<T>;
static_assert(!HasSerializeAdapter<std::vector<UnsupportedSerializationField>>);
static_assert(!HasDeserializeAdapter<std::map<int32_t, UnsupportedSerializationField>>);
static_assert(!HasDeserializeAdapter<std::string_view>);
static_assert(!HasDeserializeAdapter<std::vector<NonDefaultDeserializationField>>);

template<class T>
std::vector<uint8_t> Encode(const T& value) {
  srpc::BufferSink sink;
  srpc::BinaryWriteArchive archive{srpc::make_sink_proxy_buffer(&sink)};
  srpc::Serialize_::serialize(value, archive);
  return {sink.bytes.data(), sink.bytes.data() + sink.bytes.len()};
}

template<class T>
T Decode(const std::vector<uint8_t>& bytes) {
  auto source = srpc::BufferSource::new_(bytes.data(), bytes.size());
  srpc::BinaryReadArchive archive{srpc::make_source_proxy_buffer(&source)};
  T value{};
  srpc::Deserialize_::deserialize(value, archive);
  EXPECT_EQ(source.remaining(), 0u);
  return value;
}

TEST(SerializationParity, NestedContainersMatchRustWireVector) {
  const std::vector<std::vector<int64_t>> original{{1, 2, 3}, {}, {-9001, INT64_MAX}};
  std::vector<uint8_t> expected{3, 3};
  for (int64_t value : {INT64_C(1), INT64_C(2), INT64_C(3)}) {
    const auto bytes = std::bit_cast<std::array<uint8_t, sizeof(value)>>(value);
    expected.insert(expected.end(), bytes.begin(), bytes.end());
  }
  expected.insert(expected.end(), {0, 2});
  for (int64_t value : {INT64_C(-9001), INT64_MAX}) {
    const auto bytes = std::bit_cast<std::array<uint8_t, sizeof(value)>>(value);
    expected.insert(expected.end(), bytes.begin(), bytes.end());
  }
  EXPECT_EQ(Encode(original), expected);
  EXPECT_EQ(Decode<std::vector<int64_t>>(Encode(original.front())), original.front());
  EXPECT_EQ(Decode<std::vector<std::vector<int64_t>>>(expected), original);
  static_assert(HasSerializeAdapter<std::vector<int64_t>>);
  static_assert(HasDeserializeAdapter<std::vector<int64_t>>);
}

TEST(SerializationParity, ImportedStlAdaptersSupportErasedDispatch) {
  const std::vector<std::string> original{"alpha", std::string{'x', char(0), 'y'}};
  srpc::BufferSink sink;
  srpc::BinaryWriteArchive output{srpc::make_sink_proxy_buffer(&sink)};
  const srpc::SerializeAdapterRef<std::vector<std::string>> writer(original);
  static_cast<const srpc::Serialize&>(writer).serialize(output);
  auto source = srpc::BufferSource::new_(sink.bytes.data(), sink.bytes.len());
  srpc::BinaryReadArchive input{srpc::make_source_proxy_buffer(&source)};
  std::vector<std::string> restored;
  srpc::DeserializeAdapterRefMut<std::vector<std::string>> reader(restored);
  static_cast<srpc::Deserialize&>(reader).deserialize(input);
  EXPECT_EQ(restored, original);
  EXPECT_EQ(source.remaining(), 0u);
}

TEST(SerializationParity, OrderedAndUnorderedContainersPreserveKeys) {
  const std::set<int32_t> ordered_set{3, 1, 3};
  EXPECT_EQ(Decode<std::set<int32_t>>(Encode(ordered_set)), ordered_set);
  const std::map<int32_t, std::vector<int32_t>> ordered_map{{3, {9, 8}}, {1, {5}}};
  EXPECT_EQ((Decode<std::map<int32_t, std::vector<int32_t>>>(Encode(ordered_map))), ordered_map);
  const std::unordered_set<int32_t> unordered_set{3, 3, 1};
  EXPECT_EQ(Decode<std::unordered_set<int32_t>>(Encode(unordered_set)), unordered_set);
  const std::unordered_map<int32_t, std::string> unordered_map{{3, "three"}, {1, "one"}};
  EXPECT_EQ((Decode<std::unordered_map<int32_t, std::string>>(Encode(unordered_map))), unordered_map);
  const std::list<int32_t> sequence{3, 3, 1};
  EXPECT_EQ(Decode<std::list<int32_t>>(Encode(sequence)), sequence);
}

TEST(SerializationParity, RawCppStringsPreserveInvalidUtf8AndNul) {
  const std::string original{char(0xff), char(0), char(0xc0), char(0x80), 'a'};
  const std::vector<uint8_t> expected{5, 0xff, 0, 0xc0, 0x80, 'a'};
  EXPECT_EQ(Encode(original), expected);
  EXPECT_EQ(Encode(std::string_view(original)), expected);
  EXPECT_EQ(Decode<std::string>(expected), original);
  EXPECT_EQ(Decode<std::string>(Encode(std::string{})), std::string{});
}

TEST(SerializationParity, ConcreteStringAdaptersKeepErasedDispatch) {
  std::string original{char(0xff), char(0), 'a'};
  std::string_view view(original);
  const std::vector<uint8_t> expected{3, 0xff, 0, 'a'};
  const auto check_writer = [&](const srpc::Serialize& writer) {
    srpc::BufferSink sink;
    srpc::BinaryWriteArchive output{srpc::make_sink_proxy_buffer(&sink)};
    writer.serialize(output);
    EXPECT_EQ((std::vector<uint8_t>{sink.bytes.data(), sink.bytes.data() + sink.bytes.len()}), expected);
  };
  srpc::SerializeAdapter<std::string> owned_string(original);
  srpc::SerializeAdapter<std::string> moved_string(std::move(owned_string));
  check_writer(moved_string);
  check_writer(srpc::SerializeAdapterRef<std::string>(original));
  check_writer(srpc::SerializeAdapterRefMut<std::string>(original));
  srpc::SerializeAdapter<std::string_view> owned_view(view);
  srpc::SerializeAdapter<std::string_view> moved_view(std::move(owned_view));
  check_writer(moved_view);
  check_writer(srpc::SerializeAdapterRef<std::string_view>(view));
  check_writer(srpc::SerializeAdapterRefMut<std::string_view>(view));

  const auto check_reader = [&](srpc::Deserialize& reader) {
    auto source = srpc::BufferSource::new_(expected.data(), expected.size());
    srpc::BinaryReadArchive input{srpc::make_source_proxy_buffer(&source)};
    reader.deserialize(input);
    EXPECT_EQ(source.remaining(), 0u);
  };
  srpc::DeserializeAdapter<std::string> owned_reader(std::string{});
  srpc::DeserializeAdapter<std::string> moved_reader(std::move(owned_reader));
  check_reader(moved_reader);
  std::string restored;
  srpc::DeserializeAdapterRefMut<std::string> reader(restored);
  check_reader(reader);
  EXPECT_EQ(restored, original);
}

TEST(SerializationParity, BorrowedFdProxiesForwardToCallerOwnedDescriptors) {
  int descriptors[2];
  ASSERT_EQ(::pipe(descriptors), 0);
  {
    srpc::FdSink sink{descriptors[1]};
    srpc::BinaryWriteArchive output{srpc::make_sink_proxy_fd(&sink)};
    srpc::Serialize_::serialize(int32_t{73}, output);
    srpc::FdSource source{descriptors[0]};
    srpc::BinaryReadArchive input{srpc::make_source_proxy_fd(&source)};
    int32_t restored = 0;
    srpc::Deserialize_::deserialize(restored, input);
    EXPECT_EQ(restored, 73);
  }
  EXPECT_EQ(::close(descriptors[0]), 0);
  EXPECT_EQ(::close(descriptors[1]), 0);
}

TEST(SerializationParity, ImportedPairFieldsKeepTupleWireOrder) {
  const std::pair<int32_t, std::string> original{17, "pair"};
  auto expected = Encode(original.first);
  const auto second = Encode(original.second);
  expected.insert(expected.end(), second.begin(), second.end());
  EXPECT_EQ(Encode(original), expected);
  EXPECT_EQ((Decode<std::pair<int32_t, std::string>>(expected)), original);
  static_assert(HasSerializeAdapter<std::pair<int32_t, std::string>>);
  static_assert(HasDeserializeAdapter<std::pair<int32_t, std::string>>);
}

TEST(SerializationParity, MapsKeepFirstDuplicateWireKey) {
  const std::vector<std::pair<int32_t, int32_t>> entries{{3, 30}, {1, 10}, {3, 99}};
  const auto bytes = Encode(entries);
  const std::map<int32_t, int32_t> expected{{1, 10}, {3, 30}};
  EXPECT_EQ((Decode<std::map<int32_t, int32_t>>(bytes)), expected);
  const std::unordered_map<int32_t, int32_t> unordered{{1, 10}, {3, 30}};
  EXPECT_EQ((Decode<std::unordered_map<int32_t, int32_t>>(bytes)), unordered);
}

// C++ types that bring their own ADL serialize/deserialize pair. Color and
// Level convert implicitly to int, so a tag lane reached by conversion would
// write them with the int32_t impl; Bare converts too but has no pair at all.
namespace user_lane {
int serialize_calls = 0;
int deserialize_calls = 0;

enum Color { kRed = 1, kGreen = 2 };
struct Level {
  int value = 0;
  operator int() const { return value; }
};
enum Bare { kBare = 1 };
struct Point {
  int32_t x = 0;
  int64_t y = 0;
  bool operator==(const Point&) const = default;
};

void serialize(const Color& color, srpc::BinaryWriteArchive& archive) {
  ++serialize_calls;
  srpc::Serialize_::serialize(static_cast<uint8_t>(color), archive);
}
void deserialize(Color& color, srpc::BinaryReadArchive& archive) {
  ++deserialize_calls;
  uint8_t value = 0;
  srpc::Deserialize_::deserialize(value, archive);
  color = static_cast<Color>(value);
}
void serialize(const Level& level, srpc::BinaryWriteArchive& archive) {
  ++serialize_calls;
  srpc::Serialize_::serialize(static_cast<uint8_t>(level.value), archive);
}
void deserialize(Level& level, srpc::BinaryReadArchive& archive) {
  ++deserialize_calls;
  uint8_t value = 0;
  srpc::Deserialize_::deserialize(value, archive);
  level.value = value;
}
void serialize(const Point& point, srpc::BinaryWriteArchive& archive) {
  ++serialize_calls;
  srpc::Serialize_::serialize(point.x, archive);
  srpc::Serialize_::serialize(point.y, archive);
}
void deserialize(Point& point, srpc::BinaryReadArchive& archive) {
  ++deserialize_calls;
  srpc::Deserialize_::deserialize(point.x, archive);
  srpc::Deserialize_::deserialize(point.y, archive);
}
}  // namespace user_lane

// A pointer-like handle that brings its own pair, a namespace whose catch-all
// templates deduce their return type from the payload, and a consumer overload
// for a canonical container. Each pair is declared before its type is first
// serialized, as the adapter header's ordering rule requires.
namespace user_handle {
struct Handle {
  user_lane::Point* target = nullptr;
  user_lane::Point* operator->() const { return target; }
  user_lane::Point& operator*() const { return *target; }
};
void serialize(const Handle&, srpc::BinaryWriteArchive& archive) {
  ++user_lane::serialize_calls;
  srpc::Serialize_::serialize(uint8_t{0xEE}, archive);
}
}  // namespace user_handle

namespace user_catchall {
int calls = 0;
struct Record {
  int32_t value = 0;
  void save_to(srpc::BinaryWriteArchive& archive) const { srpc::Serialize_::serialize(value, archive); }
  void load_from(srpc::BinaryReadArchive& archive) { srpc::Deserialize_::deserialize(value, archive); }
};
template<class T> auto serialize(const T& value, srpc::BinaryWriteArchive& archive) {
  ++calls;
  return value.save_to(archive);
}
template<class T> auto deserialize(T& value, srpc::BinaryReadArchive& archive) {
  ++calls;
  return value.load_from(archive);
}
}  // namespace user_catchall

namespace user_override {
struct Tag {
  uint8_t value = 0;
};
void serialize(const Tag& tag, srpc::BinaryWriteArchive& archive) { srpc::Serialize_::serialize(tag.value, archive); }
void serialize(const rusty::Vec<Tag>&, srpc::BinaryWriteArchive& archive) {
  srpc::Serialize_::serialize(uint8_t{0xEE}, archive);
}
}  // namespace user_override

// What the generated dispatcher forwards to: an rvalue or non-const lvalue
// reaches the payload through `serialize(tag, value, archive)`.
template<class T> concept EncodesThroughLane = requires(const T& value, srpc::BinaryWriteArchive& archive) {
  serialize(srpc::Serialize_::impl_::tag{}, value, archive);
};
template<class T> concept DecodesThroughLane = requires(T& value, srpc::BinaryReadArchive& archive) {
  deserialize(srpc::Deserialize_::impl_::tag{}, value, archive);
};

// A type with no serializer gets no lane, even when it converts to a canonical
// implementor, so it cannot become serializable by conversion.
static_assert(!EncodesThroughLane<bool> && !srpc::has_Serialize<bool>);
static_assert(!EncodesThroughLane<char> && !srpc::has_Serialize<char>);
static_assert(!EncodesThroughLane<float> && !srpc::has_Serialize<float>);
static_assert(!EncodesThroughLane<user_lane::Bare> && !srpc::has_Serialize<user_lane::Bare>);
static_assert(!DecodesThroughLane<bool> && !DecodesThroughLane<user_lane::Bare>);
static_assert(!EncodesThroughLane<UnsupportedSerializationField>);
static_assert(!srpc::has_Serialize<std::vector<UnsupportedSerializationField>>);
static_assert(!srpc::has_Serialize<rusty::Vec<UnsupportedSerializationField>>);
static_assert(!srpc::has_Deserialize<std::string_view>);
// Canonical implementors keep their lanes; a type with its own pair, the
// standard strings and STL containers of implementors are implementors too.
static_assert(EncodesThroughLane<int32_t> && EncodesThroughLane<int64_t>);
static_assert(EncodesThroughLane<srpc::v32> && EncodesThroughLane<srpc::v64>);
static_assert(EncodesThroughLane<std::string> && DecodesThroughLane<std::string>);
static_assert(EncodesThroughLane<user_lane::Color> && DecodesThroughLane<user_lane::Color>);
static_assert(srpc::has_Serialize<user_lane::Point> && srpc::has_Deserialize<user_lane::Point>);
static_assert(srpc::has_Serialize<std::vector<user_lane::Point>>);
static_assert(srpc::has_Serialize<rusty::Vec<user_lane::Point>>);
static_assert(srpc::has_Deserialize<rusty::Vec<user_lane::Point>>);
static_assert(srpc::has_Serialize<rusty::BTreeMap<int32_t, user_lane::Point>>);
static_assert(srpc::has_Deserialize<rusty::BTreeMap<int32_t, user_lane::Point>>);
static_assert(srpc::has_Serialize<rusty::Vec<std::string>>);
static_assert(srpc::has_Serialize<user_handle::Handle>);
static_assert(srpc::has_Serialize<rusty::Vec<user_catchall::Record>>);
static_assert(srpc::has_Deserialize<rusty::Vec<user_catchall::Record>>);

template<class Write>
std::vector<uint8_t> EncodeWith(Write write) {
  srpc::BufferSink sink;
  srpc::BinaryWriteArchive archive{srpc::make_sink_proxy_buffer(&sink)};
  write(archive);
  return {sink.bytes.data(), sink.bytes.data() + sink.bytes.len()};
}

template<class T>
std::vector<uint8_t> LittleEndian(T value) {
  const auto bytes = std::bit_cast<std::array<uint8_t, sizeof(value)>>(value);
  return {bytes.begin(), bytes.end()};
}

template<class Write>
void ExpectUserPairWrites(const char* shape, const std::vector<uint8_t>& expected, Write write) {
  SCOPED_TRACE(shape);
  user_lane::serialize_calls = 0;
  EXPECT_EQ(EncodeWith(write), expected);
  EXPECT_EQ(user_lane::serialize_calls, 1);
}

TEST(SerializationParity, ConvertibleUserTypeEncodesThroughItsOwnPair) {
  using user_lane::Color;
  using user_lane::Level;
  const std::vector<uint8_t> one_byte{2};
  ExpectUserPairWrites("enum rvalue", one_byte,
      [](srpc::BinaryWriteArchive& archive) { srpc::Serialize_::serialize(user_lane::kGreen, archive); });
  ExpectUserPairWrites("enum non-const lvalue", one_byte, [](srpc::BinaryWriteArchive& archive) {
    Color color = user_lane::kGreen;
    srpc::Serialize_::serialize(color, archive);
  });
  ExpectUserPairWrites("enum const lvalue", one_byte, [](srpc::BinaryWriteArchive& archive) {
    const Color color = user_lane::kGreen;
    srpc::Serialize_::serialize(color, archive);
  });
  ExpectUserPairWrites("operator int rvalue", one_byte,
      [](srpc::BinaryWriteArchive& archive) { srpc::Serialize_::serialize(Level{2}, archive); });
  ExpectUserPairWrites("operator int non-const lvalue", one_byte, [](srpc::BinaryWriteArchive& archive) {
    Level level{2};
    srpc::Serialize_::serialize(level, archive);
  });
  ExpectUserPairWrites("operator int const lvalue", one_byte, [](srpc::BinaryWriteArchive& archive) {
    const Level level{2};
    srpc::Serialize_::serialize(level, archive);
  });

  user_lane::deserialize_calls = 0;
  EXPECT_EQ(Decode<Color>(one_byte), user_lane::kGreen);
  EXPECT_EQ(Decode<Level>(one_byte).value, 2);
  EXPECT_EQ(user_lane::deserialize_calls, 2);
}

TEST(SerializationParity, CanonicalImplementorsAndContainersOfUserTypesRoundTrip) {
  EXPECT_EQ(Encode(int32_t{7}), LittleEndian(int32_t{7}));
  EXPECT_EQ(Decode<int32_t>(Encode(int32_t{-7})), -7);
  EXPECT_EQ(Encode(int64_t{-2}), LittleEndian(int64_t{-2}));
  EXPECT_EQ(Decode<int64_t>(Encode(INT64_MIN)), INT64_MIN);
  EXPECT_EQ(Encode(srpc::v32{300}), (std::vector<uint8_t>{0x81, 0x2c}));
  EXPECT_EQ(Decode<srpc::v32>(Encode(srpc::v32{300})).get(), 300);
  EXPECT_EQ(Encode(srpc::v64{-5}), (std::vector<uint8_t>{0x7b}));
  EXPECT_EQ(Decode<srpc::v64>(Encode(srpc::v64{-5})).get(), -5);
  std::string text{"abc"};
  const std::vector<uint8_t> text_bytes{3, 'a', 'b', 'c'};
  EXPECT_EQ(EncodeWith([&](srpc::BinaryWriteArchive& archive) { srpc::Serialize_::serialize(text, archive); }),
            text_bytes);
  EXPECT_EQ(EncodeWith([](srpc::BinaryWriteArchive& archive) {
              srpc::Serialize_::serialize(std::string{"abc"}, archive);
            }),
            text_bytes);
  EXPECT_EQ(Decode<std::string>(text_bytes), text);

  const user_lane::Point first{1, 2};
  const user_lane::Point second{3, -4};
  std::vector<uint8_t> first_bytes = LittleEndian(int32_t{1});
  for (uint8_t byte : LittleEndian(int64_t{2})) first_bytes.push_back(byte);
  std::vector<uint8_t> second_bytes = LittleEndian(int32_t{3});
  for (uint8_t byte : LittleEndian(int64_t{-4})) second_bytes.push_back(byte);
  EXPECT_EQ(Encode(first), first_bytes);
  EXPECT_EQ(Decode<user_lane::Point>(first_bytes), first);

  std::vector<uint8_t> two_points{2};
  two_points.insert(two_points.end(), first_bytes.begin(), first_bytes.end());
  two_points.insert(two_points.end(), second_bytes.begin(), second_bytes.end());

  const std::vector<user_lane::Point> std_points{first, second};
  EXPECT_EQ(Encode(std_points), two_points);
  EXPECT_EQ(Decode<std::vector<user_lane::Point>>(two_points), std_points);
  const std::map<int32_t, user_lane::Point> std_map{{7, second}};
  std::vector<uint8_t> map_bytes{1};
  for (uint8_t byte : LittleEndian(int32_t{7})) map_bytes.push_back(byte);
  map_bytes.insert(map_bytes.end(), second_bytes.begin(), second_bytes.end());
  EXPECT_EQ(Encode(std_map), map_bytes);
  EXPECT_EQ((Decode<std::map<int32_t, user_lane::Point>>(map_bytes)), std_map);

  // Canonical rusty containers of a C++ type, and of std::string, reach the
  // generated container impls and write the same bytes as the STL shapes.
  auto points = rusty::Vec<user_lane::Point>::new_();
  points.push(first);
  points.push(second);
  user_lane::serialize_calls = 0;
  EXPECT_EQ(Encode(points), two_points);
  EXPECT_EQ(user_lane::serialize_calls, 2);
  user_lane::deserialize_calls = 0;
  auto points_back = rusty::Vec<user_lane::Point>::new_();
  {
    auto source = srpc::BufferSource::new_(two_points.data(), two_points.size());
    srpc::BinaryReadArchive archive{srpc::make_source_proxy_buffer(&source)};
    srpc::Deserialize_::deserialize(points_back, archive);
    EXPECT_EQ(source.remaining(), 0u);
  }
  EXPECT_EQ(user_lane::deserialize_calls, 2);
  ASSERT_EQ(points_back.len(), 2u);
  EXPECT_EQ(points_back[0], first);
  EXPECT_EQ(points_back[1], second);

  auto point_map = rusty::BTreeMap<int32_t, user_lane::Point>::new_();
  point_map.insert(7, second);
  EXPECT_EQ(Encode(point_map), map_bytes);
  auto point_map_back = rusty::BTreeMap<int32_t, user_lane::Point>::new_();
  {
    auto source = srpc::BufferSource::new_(map_bytes.data(), map_bytes.size());
    srpc::BinaryReadArchive archive{srpc::make_source_proxy_buffer(&source)};
    srpc::Deserialize_::deserialize(point_map_back, archive);
    EXPECT_EQ(source.remaining(), 0u);
  }
  ASSERT_EQ(point_map_back.len(), 1u);
  EXPECT_EQ(point_map_back.get(7).unwrap(), second);

  auto strings = rusty::Vec<std::string>::new_();
  strings.push(std::string{"ab"});
  strings.push(std::string{"c"});
  EXPECT_EQ(Encode(strings), (std::vector<uint8_t>{2, 2, 'a', 'b', 1, 'c'}));
}

TEST(SerializationParity, ExplicitTemplateArgumentReachesTheImplementorsOwnPair) {
  // The generated dispatcher and its explicit-argument overload both accept an
  // rvalue with an explicit argument; only the first may find a lane.
  const user_lane::Point point{3, -4};
  std::vector<uint8_t> point_bytes = LittleEndian(int32_t{3});
  for (uint8_t byte : LittleEndian(int64_t{-4})) point_bytes.push_back(byte);
  ExpectUserPairWrites("explicit Point rvalue", point_bytes, [&](srpc::BinaryWriteArchive& archive) {
    srpc::Serialize_::serialize<user_lane::Point>(user_lane::Point{point}, archive);
  });
  ExpectUserPairWrites("explicit enum rvalue", std::vector<uint8_t>{2}, [](srpc::BinaryWriteArchive& archive) {
    srpc::Serialize_::serialize<user_lane::Color>(user_lane::kGreen, archive);
  });
  EXPECT_EQ(EncodeWith([](srpc::BinaryWriteArchive& archive) {
              srpc::Serialize_::serialize<std::string>(std::string{"ab"}, archive);
            }),
            (std::vector<uint8_t>{2, 'a', 'b'}));
}

TEST(SerializationParity, ErasedHandleWithItsOwnPairIsWrittenByThatPair) {
  // SerializeAdapter<U> dereferences a pointer-like U only when U is not an
  // implementor; a handle with its own pair is one.
  user_lane::Point target{1, 2};
  const user_handle::Handle handle{&target};
  ExpectUserPairWrites("erased handle", std::vector<uint8_t>{0xEE}, [&](srpc::BinaryWriteArchive& archive) {
    srpc::SerializeAdapter<user_handle::Handle> adapter(handle);
    adapter.serialize(archive);
  });
  ExpectUserPairWrites("direct handle", std::vector<uint8_t>{0xEE},
      [&](srpc::BinaryWriteArchive& archive) { srpc::Serialize_::serialize(handle, archive); });
}

TEST(SerializationParity, CanonicalContainerIgnoresConsumerTemplatesAndOverloads) {
  // A catch-all template with a deduced return type in the element's namespace
  // serves the element but is never instantiated for the container.
  auto records = rusty::Vec<user_catchall::Record>::new_();
  records.push(user_catchall::Record{7});
  std::vector<uint8_t> record_bytes{1};
  for (uint8_t byte : LittleEndian(int32_t{7})) record_bytes.push_back(byte);
  user_catchall::calls = 0;
  EXPECT_EQ(Encode(records), record_bytes);
  EXPECT_EQ(user_catchall::calls, 1);
  auto records_back = rusty::Vec<user_catchall::Record>::new_();
  {
    auto source = srpc::BufferSource::new_(record_bytes.data(), record_bytes.size());
    srpc::BinaryReadArchive archive{srpc::make_source_proxy_buffer(&source)};
    srpc::Deserialize_::deserialize(records_back, archive);
    EXPECT_EQ(source.remaining(), 0u);
  }
  EXPECT_EQ(user_catchall::calls, 2);
  ASSERT_EQ(records_back.len(), 1u);
  EXPECT_EQ(records_back[0].value, 7);

  // The canonical impl of a container of implementors wins over a consumer's
  // own overload for that container, as before the trait-lane lowering.
  auto tags = rusty::Vec<user_override::Tag>::new_();
  tags.push(user_override::Tag{5});
  EXPECT_EQ(Encode(tags), (std::vector<uint8_t>{1, 5}));
  EXPECT_EQ(EncodeWith([&](srpc::BinaryWriteArchive& archive) { srpc::Serialize_::serialize(tags, archive); }),
            (std::vector<uint8_t>{1, 5}));
}

struct Payload {
  int64_t value = 0;
  std::vector<int32_t> values;
  void save(srpc::BinaryWriteArchive& archive) const {
    srpc::Serialize_::serialize(value, archive);
    srpc::Serialize_::serialize(values, archive);
  }
  void load(srpc::BinaryReadArchive& archive) {
    srpc::Deserialize_::deserialize(value, archive);
    srpc::Deserialize_::deserialize(values, archive);
  }
  int32_t kind() const { return 61; }
};

struct OtherPayload {
  int64_t value = 0;
  void save(srpc::BinaryWriteArchive& archive) const { srpc::Serialize_::serialize(value, archive); }
  void load(srpc::BinaryReadArchive& archive) { srpc::Deserialize_::deserialize(value, archive); }
  int32_t kind() const { return 62; }
};
struct EnvelopePayloadSet {};

}  // namespace

namespace srpc {
template<> struct PayloadMember<EnvelopePayloadSet, Payload> {
  static constexpr bool value = true;
  static constexpr int32_t KIND = 61;
};
template<> struct PayloadMember<EnvelopePayloadSet, OtherPayload> {
  static constexpr bool value = true;
  static constexpr int32_t KIND = 62;
};
}  // namespace srpc

namespace {

TEST(SerializationParity, AnyMessageRoundTripPreservesValuesAndChecksHolderType) {
  const std::string name = "serialization.parity.payload";
  const std::string other_name = "serialization.parity.other";
  srpc::reg_any_message_as<Payload>(name);
  srpc::reg_any_message_as<OtherPayload>(other_name);
  auto value = rusty::Arc<Payload>::make();
  value.get_mut().unwrap().value = -9001;
  value.get_mut().unwrap().values = {2, 3, 5};
  auto original = srpc::AnyMessage::pack(value);
  ASSERT_TRUE(original.unpack<Payload>().is_some());
  EXPECT_EQ(original.unpack<Payload>().unwrap().get(), value.get());
  EXPECT_TRUE(original.unpack<OtherPayload>().is_none());
  auto restored = Decode<srpc::AnyMessage>(Encode(original));
  ASSERT_TRUE(restored.unpack<Payload>().is_some());
  EXPECT_NE(restored.unpack<Payload>().unwrap().get(), value.get());
  EXPECT_EQ(restored.unpack<Payload>().unwrap()->value, value->value);
  EXPECT_EQ(restored.unpack<Payload>().unwrap()->values, value->values);
  EXPECT_EQ(restored.type_name_, name);

  auto spoof = srpc::AnyMessage::pack_as<Payload>(other_name, value);
  EXPECT_TRUE(spoof.is_a<OtherPayload>());
  EXPECT_TRUE(spoof.unpack<OtherPayload>().is_none());
}

TEST(SerializationParity, ClosedEnvelopeRoundTripPreservesKindValuesAndIdentity) {
  using Envelope = srpc::SerializableEnvelope<EnvelopePayloadSet>;
  auto empty = Envelope::default_();
  EXPECT_FALSE(empty.has_value());
  EXPECT_TRUE(empty.unpack_shared<Payload>().is_none());
  srpc::SerializableRegistry::clear_for_testing();
  srpc::SerializableRegistry::reg<Payload>(61);
  auto value = rusty::Arc<Payload>::make();
  value.get_mut().unwrap().value = -9001;
  value.get_mut().unwrap().values = {2, 3, 5};
  auto original = Envelope::pack_aliased(value);
  EXPECT_EQ(original.kind(), 61);
  EXPECT_EQ(original.unpack_shared<Payload>().unwrap().get(), value.get());
  EXPECT_EQ(original.unpack<OtherPayload>(), nullptr);
  auto restored = Decode<Envelope>(Encode(original));
  EXPECT_EQ(restored.kind(), 61);
  ASSERT_TRUE(restored.unpack_shared<Payload>().is_some());
  EXPECT_NE(restored.unpack_shared<Payload>().unwrap().get(), value.get());
  EXPECT_EQ(restored.unpack<Payload>()->value, value->value);
  EXPECT_EQ(restored.unpack<Payload>()->values, value->values);
  EXPECT_TRUE(restored.unpack_shared<OtherPayload>().is_none());
  srpc::SerializableRegistry::clear_for_testing();
}

TEST(SerializationParity, HolderAndMutableFactoryPreservePayload) {
  Payload original{-9001, {2, 3, 5}};
  auto proxy = srpc::make_serializable_proxy_copy(original);
  EXPECT_EQ(proxy->kind(), 61);
  auto holder = srpc::serializable_holder_of<Payload>(proxy.get());
  ASSERT_NE(holder, nullptr);
  EXPECT_EQ(holder->ptr->value, original.value);
  EXPECT_EQ(holder->ptr->values, original.values);
  EXPECT_EQ(srpc::serializable_holder_of<int64_t>(proxy.get()), nullptr);

  srpc::SerializableRegistry::clear_for_testing();
  srpc::SerializableRegistry::reg<Payload>(61);
  auto fresh = srpc::SerializableRegistry::create(61);
  srpc::BufferSink sink;
  srpc::BinaryWriteArchive writer{srpc::make_sink_proxy_buffer(&sink)};
  proxy->save(writer);
  auto source = srpc::BufferSource::new_(sink.bytes.data(), sink.bytes.len());
  srpc::BinaryReadArchive reader{srpc::make_source_proxy_buffer(&source)};
  fresh.get_mut().unwrap().load(reader);
  auto restored = srpc::serializable_holder_of<Payload>(fresh.get());
  ASSERT_NE(restored, nullptr);
  EXPECT_EQ(restored->ptr->value, original.value);
  EXPECT_EQ(restored->ptr->values, original.values);
  EXPECT_EQ(source.remaining(), 0u);

  srpc::serializable_registry_register_factory(62,
      srpc::SerializableRegistryFactory::from_callable([calls = 0]() mutable {
        auto value = rusty::Arc<Payload>::make();
        value.get_mut().unwrap().value = ++calls;
        return srpc::make_serializable_proxy(std::move(value));
      }));
  for (int64_t expected = 1; expected <= 2; ++expected) {
    auto value = srpc::SerializableRegistry::create(62);
    auto stored = srpc::serializable_holder_of<Payload>(value.get());
    ASSERT_NE(stored, nullptr);
    EXPECT_EQ(stored->ptr->value, expected);
  }
  srpc::SerializableRegistry::clear_for_testing();
}

struct WeakFactoryPayload {
  int32_t value = 7;
  void save(srpc::BinaryWriteArchive&) const {}
  void load(srpc::BinaryReadArchive&) { value = 99; }
  int32_t kind() const { return 196601; }
};

TEST(SerializationParity, FactoryWithWeakPayloadRejectsMutableLoad) {
  auto retained = std::make_shared<rusty::sync::Weak<WeakFactoryPayload>>();
  srpc::serializable_registry_register_factory(196601,
      srpc::SerializableRegistryFactory::from_callable([retained] {
        auto payload = rusty::Arc<WeakFactoryPayload>::make();
        *retained = rusty::downgrade(payload);
        return srpc::make_serializable_proxy(std::move(payload));
      }));
  auto proxy = srpc::SerializableRegistry::create(196601);
  auto source = srpc::BufferSource::new_(nullptr, 0);
  srpc::BinaryReadArchive archive{srpc::make_source_proxy_buffer(&source)};
  bool rejected = false;
  try {
    proxy.get_mut().unwrap().load(archive);
  } catch (const std::runtime_error& error) {
    EXPECT_STREQ(error.what(), "Called unwrap on None");
    rejected = true;
  }
  ASSERT_TRUE(rejected);
  ASSERT_TRUE(retained->upgrade().is_some());
  EXPECT_EQ(retained->upgrade().unwrap()->value, 7);
  retained->reset();
  proxy.get_mut().unwrap().load(archive);
  auto holder = srpc::serializable_holder_of<WeakFactoryPayload>(proxy.get());
  ASSERT_NE(holder, nullptr);
  EXPECT_EQ(holder->ptr->value, 99);
  srpc::SerializableRegistry::clear_for_testing();
}

}  // namespace
