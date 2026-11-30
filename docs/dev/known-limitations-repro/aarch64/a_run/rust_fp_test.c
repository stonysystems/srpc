#include <stdint.h>
#include "srpc_fiber.h"
void rt_puts(const char *); void rt_dec(long);
extern void rust_body_a(void *); extern void rust_body_b(void *);
extern double rust_scheduler(srpc_fiber *, srpc_fiber *);
extern volatile double RUST_OUT_A, RUST_OUT_B;
static srpc_fiber fa, fb;
static int report(const char *n, double got, double want) {
  rt_puts(n); rt_puts(": got "); rt_dec((long)got); rt_puts(" want "); rt_dec((long)want);
  rt_puts(got == want ? "  ok\n" : "  CORRUPTED\n"); return got != want;
}
int main(void) {
  srpc_fiber_init(&fa, 64 * 1024, rust_body_a, &fa);
  srpc_fiber_init(&fb, 64 * 1024, rust_body_b, &fb);
  double m = rust_scheduler(&fa, &fb);
  int bad = report("rust fiber A    ", RUST_OUT_A, 1111.0)
          + report("rust fiber B    ", RUST_OUT_B, 2222.0)
          + report("rust scheduler  ", m, 3333.0);
  rt_puts(bad ? "RESULT: d8-d15 NOT preserved across fiber switches (Rust code)\n" : "RESULT: all FP values preserved (Rust code)\n");
  return bad;
}
