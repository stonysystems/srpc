/* x86_64, native: does the SRPC fiber switch preserve the callee-saved FP
 * control state (MXCSR control bits, x87 control word) per context? Uses the
 * unmodified srpc_fiber.c and fiber_context_x86_64.S. */
#include <fenv.h>
#include <stdint.h>
#include <stdio.h>
#include "srpc_fiber.h"

static srpc_fiber fib;
static uint32_t mxcsr(void) { uint32_t v; __asm__ volatile("stmxcsr %0" : "=m"(v)); return v; }
static uint16_t x87cw(void) { uint16_t v; __asm__ volatile("fnstcw %0" : "=m"(v)); return v; }
static const char *rc(uint32_t m) {
  static const char *n[] = {"nearest", "down", "up", "toward-zero"}; return n[(m >> 13) & 3];
}
static void show(const char *who) {
  printf("%-44s MXCSR=0x%04x (RC=%s) x87CW=0x%04x (RC=%s)\n", who, mxcsr(), rc(mxcsr()),
         x87cw(), rc((uint32_t)x87cw() << 3));
}
static uint32_t fiber_seen_mxcsr; static uint16_t fiber_seen_cw;
static void body(void *arg) {
  (void)arg;
  show("fiber: entered");
  fesetround(FE_TOWARDZERO);
  show("fiber: after fesetround(FE_TOWARDZERO), yield");
  srpc_fiber_yield(&fib);
  fiber_seen_mxcsr = mxcsr(); fiber_seen_cw = x87cw();
  show("fiber: resumed");
}
int main(void) {
  fesetround(FE_TONEAREST);
  show("main: before resume");
  srpc_fiber_init(&fib, 256 * 1024, body, 0);
  srpc_fiber_resume(&fib);
  uint32_t m1 = mxcsr(); uint16_t c1 = x87cw();
  show("main: srpc_fiber_resume returned");
  fesetround(FE_UPWARD);
  show("main: fesetround(FE_UPWARD), resume fiber");
  srpc_fiber_resume(&fib);
  show("main: fiber finished");
  int leak_to_main = ((m1 >> 13) & 3) != 0 || ((c1 >> 10) & 3) != 0;
  int leak_to_fiber = ((fiber_seen_mxcsr >> 13) & 3) != 3 || ((fiber_seen_cw >> 10) & 3) != 3;
  printf("RESULT: fiber's rounding mode leaked into main across resume: %s\n", leak_to_main ? "YES" : "no");
  printf("RESULT: main's rounding mode leaked into the fiber across yield: %s\n", leak_to_fiber ? "YES" : "no");
  srpc_fiber_destroy(&fib);
  return 0;
}
