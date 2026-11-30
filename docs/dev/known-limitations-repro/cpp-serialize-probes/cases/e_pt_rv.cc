#include "pre.inc"
#include "types.inc"
int main() {
  srpc::BufferSink sink{}; uint8_t buf[64] = {}; srpc::BufferSource src = srpc::BufferSource::new_(buf, 64);
  { WA a(srpc::make_sink_proxy_buffer(&sink)); RA r(srpc::make_source_proxy_buffer(&src));
    srpc::Serialize_::serialize<geo::Point3>(geo::Point3{1,2,3}, a);
  }
  dump("e_pt_rv", sink); std::printf("consumed=%zu de=%d\n", (size_t)src.pos(), g_de);
}
