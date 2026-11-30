#include "pre.inc"
#include "types.inc"
int main() {
  srpc::BufferSink sink{}; uint8_t buf[64] = {}; srpc::BufferSource src = srpc::BufferSource::new_(buf, 64);
  { WA a(srpc::make_sink_proxy_buffer(&sink)); RA r(srpc::make_source_proxy_buffer(&src));
    cv::SEP e = cv::SEP::B; srpc::Serialize_::serialize<uint8_t>(e, a);
  }
  dump("e_u8_sep", sink); std::printf("consumed=%zu de=%d\n", (size_t)src.pos(), g_de);
}
