/* Two SRPC fibers and the scheduler (main) each hold a double live across a
 * switch. Uses the unmodified reactor/srpc_fiber.h API; links against the
 * unmodified srpc_fiber.c and fiber_context_aarch64.S (or the fix candidate).
 * Expected with a correct switch: A=1111 B=2222 main=3333. */
#include <stdint.h>
#include "srpc_fiber.h"

void rt_puts(const char *); void rt_hex64(uint64_t); void rt_dec(long);

static srpc_fiber fa, fb;
static volatile double in_a = 1111.0, in_b = 2222.0, in_main = 3333.0;
static volatile double out_a, out_b, out_main;

__attribute__((noinline)) static void body_a(void *arg) {
  (void)arg;
  double v = in_a;          /* live across the yield */
  srpc_fiber_yield(&fa);
  out_a = v;
}
__attribute__((noinline)) static void body_b(void *arg) {
  (void)arg;
  double v = in_b;          /* live across the yield */
  srpc_fiber_yield(&fb);
  out_b = v;
}

static int report(const char *name, double got, double want) {
  rt_puts(name); rt_puts(": got "); rt_dec((long)got);
  rt_puts(" want "); rt_dec((long)want);
  int ok = got == want;
  rt_puts(ok ? "  ok\n" : "  CORRUPTED\n");
  return ok ? 0 : 1;
}

int main(void) {
  double m = in_main;       /* scheduler side: live across every resume */
  srpc_fiber_init(&fa, 64 * 1024, body_a, 0);
  srpc_fiber_init(&fb, 64 * 1024, body_b, 0);
  srpc_fiber_resume(&fa);   /* A loads 1111, yields */
  srpc_fiber_resume(&fb);   /* B loads 2222, yields */
  srpc_fiber_resume(&fa);   /* A resumes, stores its value, finishes */
  srpc_fiber_resume(&fb);   /* B resumes, stores its value, finishes */
  out_main = m;
  int bad = 0;
  bad += report("fiber A ", out_a, 1111.0);
  bad += report("fiber B ", out_b, 2222.0);
  bad += report("main    ", out_main, 3333.0);
  rt_puts("states: A="); rt_dec(fa.state); rt_puts(" B="); rt_dec(fb.state); rt_puts("\n");
  rt_puts(bad ? "RESULT: d8-d15 NOT preserved across fiber switches\n" : "RESULT: all FP values preserved\n");
  return bad;
}
