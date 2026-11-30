/* Minimal freestanding runtime: PL011 output, libc stubs that srpc_fiber.c
 * needs (mmap from a static arena, mprotect/munmap no-ops, sysconf), abort. */
#include <stddef.h>
#include <stdint.h>
#include <sys/mman.h>

extern void semihost_exit(int) __attribute__((noreturn));
__attribute__((aligned(16))) unsigned char tls_area[256];

static void putc_uart(char c) { *(volatile uint32_t *)0x09000000 = (uint32_t)c; }
void rt_puts(const char *s) { while (*s) putc_uart(*s++); }
void rt_hex64(uint64_t v) {
  rt_puts("0x");
  for (int i = 60; i >= 0; i -= 4) putc_uart("0123456789abcdef"[(v >> i) & 0xf]);
}
void rt_dec(long v) {
  char buf[24]; int n = 0;
  if (v < 0) { putc_uart('-'); v = -v; }
  do { buf[n++] = (char)('0' + v % 10); v /= 10; } while (v);
  while (n) putc_uart(buf[--n]);
}
void *memset(void *d, int c, size_t n) {
  volatile unsigned char *p = d; while (n--) *p++ = (unsigned char)c; return d;
}
void *memcpy(void *d, const void *s, size_t n) {
  volatile unsigned char *p = d; const unsigned char *q = s; while (n--) *p++ = *q++; return d;
}
__attribute__((aligned(4096))) static unsigned char arena[4 * 70 * 1024];
static size_t arena_used;
void *mmap(void *a, size_t len, int prot, int flags, int fd, off_t off) {
  (void)a; (void)prot; (void)flags; (void)fd; (void)off;
  len = (len + 4095) & ~(size_t)4095;
  if (arena_used + len > sizeof arena) return MAP_FAILED;
  void *p = arena + arena_used; arena_used += len; return p;
}
int mprotect(void *a, size_t l, int p) { (void)a; (void)l; (void)p; return 0; }
int munmap(void *a, size_t l) { (void)a; (void)l; return 0; }
long sysconf(int n) { (void)n; return 4096; }
long syscall(long n, ...) { (void)n; return 1; }
void abort(void) { rt_puts("ABORT\n"); semihost_exit(134); }
