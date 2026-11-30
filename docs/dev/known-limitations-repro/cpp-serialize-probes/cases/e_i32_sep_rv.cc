#include "pre.inc"
#include "types.inc"
int main() {
  srpc::BufferSink sink{}; uint8_t buf[64] = {}; srpc::BufferSource src = srpc::BufferSource::new_(buf, 64);
  { WA a(srpc::make_sink_proxy_buffer(&sink)); RA r(srpc::make_source_proxy_buffer(&src));
    srpc::Serialize_::serialize<int32_t>(cv::SEP::B, a);
  }
  dump("e_i32_sep_rv", sink); std::printf("consumed=%zu de=%d\n", (size_t)src.pos(), g_de);
}
