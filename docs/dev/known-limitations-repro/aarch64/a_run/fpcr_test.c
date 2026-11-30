/* aarch64: is FPCR (rounding mode RMode bits 23:22) per fiber context? */
#include <stdint.h>
#include "srpc_fiber.h"
void rt_puts(const char *); void rt_hex64(uint64_t);
static srpc_fiber fib;
static uint64_t get_fpcr(void) { uint64_t v; __asm__ volatile("mrs %0, fpcr" : "=r"(v)); return v; }
static void set_fpcr(uint64_t v) { __asm__ volatile("msr fpcr, %0" :: "r"(v)); }
static void body(void *arg) {
  (void)arg;
  set_fpcr(get_fpcr() | (3ull << 22));   /* RMode = round toward zero */
  rt_puts("fiber: set FPCR="); rt_hex64(get_fpcr()); rt_puts(", yield\n");
  srpc_fiber_yield(&fib);
}
int main(void) {
  rt_puts("main: FPCR before resume="); rt_hex64(get_fpcr()); rt_puts("\n");
  srpc_fiber_init(&fib, 64 * 1024, body, 0);
  srpc_fiber_resume(&fib);
  uint64_t after = get_fpcr();
  rt_puts("main: FPCR after resume returned="); rt_hex64(after); rt_puts("\n");
  srpc_fiber_resume(&fib);
  rt_puts(((after >> 22) & 3) ? "RESULT: fiber's FPCR rounding mode leaked into main\n" : "RESULT: FPCR preserved per context\n");
  return ((after >> 22) & 3) ? 1 : 0;
}
