// Harness for rpc/srpc_connect.c: srpc_tcp_wait_writable_once on a socket
// whose descriptor number is chosen by filling lower descriptors
// contiguously (as a busy process would), the way tcp_connect_socket calls it.
//
// usage: harness <target_fd> <timeout_ms> <accepting|fullbacklog> <devnull|piperd>
//
// Prints one RESULT line.  The call goes through an assembly shim that loads
// known values into the callee-saved rbx and rbp and reports them afterwards,
// so a clobbered callee-saved register is visible directly.
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <time.h>
#include <unistd.h>

int32_t srpc_tcp_wait_writable_once(int32_t fd, int32_t timeout_ms);
int32_t srpc_tcp_last_errno(void);

// int32_t call_wait_checked(int32_t fd, int32_t timeout_ms, uint64_t out[2])
int32_t call_wait_checked(int32_t fd, int32_t timeout_ms, uint64_t* out);
__asm__(
    ".text\n"
    ".globl call_wait_checked\n"
    ".type call_wait_checked,@function\n"
    "call_wait_checked:\n"
    "  push %rbx\n"
    "  push %rbp\n"
    "  push %r12\n"
    "  mov %rdx, %r12\n"
    "  movabs $0x1111111111111111, %rbx\n"
    "  movabs $0x2222222222222222, %rbp\n"
    "  call srpc_tcp_wait_writable_once\n"
    "  mov %rbx, 0(%r12)\n"
    "  mov %rbp, 8(%r12)\n"
    "  pop %r12\n"
    "  pop %rbp\n"
    "  pop %rbx\n"
    "  ret\n"
    ".size call_wait_checked, .-call_wait_checked\n");

static double now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec * 1000.0 + ts.tv_nsec / 1e6;
}

static int lowest_free_fd(void) {
    int probe = fcntl(0, F_DUPFD, 0);
    if (probe >= 0) close(probe);
    return probe;
}

int main(int argc, char** argv) {
    if (argc != 5) {
        fprintf(stderr, "usage: %s <target_fd> <timeout_ms> <accepting|fullbacklog> <devnull|piperd>\n", argv[0]);
        return 2;
    }
    const int target = atoi(argv[1]);
    const int timeout_ms = atoi(argv[2]);
    const int full_backlog = strcmp(argv[3], "fullbacklog") == 0;
    const int pipe_fillers = strcmp(argv[4], "piperd") == 0;
    setvbuf(stdout, NULL, _IONBF, 0);

    struct rlimit limit;
    getrlimit(RLIMIT_NOFILE, &limit);
    limit.rlim_cur = limit.rlim_max;
    if (setrlimit(RLIMIT_NOFILE, &limit) != 0) { perror("setrlimit"); return 3; }

    // Listener on an ephemeral loopback port.
    int listener = socket(AF_INET, SOCK_STREAM, 0);
    struct sockaddr_in address;
    memset(&address, 0, sizeof(address));
    address.sin_family = AF_INET;
    address.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    if (bind(listener, (struct sockaddr*)&address, sizeof(address)) != 0) { perror("bind"); return 3; }
    socklen_t length = sizeof(address);
    getsockname(listener, (struct sockaddr*)&address, &length);
    int queued = -1;
    if (full_backlog) {
        // As native_connect_tests does: a backlog of zero admits one completed
        // connection; keep it queued so the next handshake cannot complete.
        listen(listener, 0);
        queued = socket(AF_INET, SOCK_STREAM, 0);
        if (connect(queued, (struct sockaddr*)&address, sizeof(address)) != 0) { perror("queued connect"); return 3; }
    } else {
        listen(listener, 128);
    }

    // Fill descriptors contiguously until the next one is the target.
    int pipe_fds[2] = {-1, -1};
    if (pipe_fillers && pipe(pipe_fds) != 0) { perror("pipe"); return 3; }
    if (pipe_fillers) close(pipe_fds[1]);  // keep only the read end: never writable
    int null_fd = pipe_fillers ? -1 : open("/dev/null", O_RDWR);
    int seed = pipe_fillers ? pipe_fds[0] : null_fd;
    while (lowest_free_fd() < target) {
        if (dup(seed) < 0) { perror("dup"); return 3; }
    }

    int fd = socket(AF_INET, SOCK_STREAM, 0);
    int flags = fcntl(fd, F_GETFL, 0);
    fcntl(fd, F_SETFL, flags | O_NONBLOCK);
    int connect_result = connect(fd, (struct sockaddr*)&address, sizeof(address));
    int connect_errno = connect_result < 0 ? errno : 0;

    uint64_t regs[2] = {0, 0};
    const double start = now_ms();
    const int ready = call_wait_checked(fd, timeout_ms, regs);
    const double elapsed = now_ms() - start;
    const int wait_errno = srpc_tcp_last_errno();

    int so_error = -1;
    socklen_t so_length = sizeof(so_error);
    getsockopt(fd, SOL_SOCKET, SO_ERROR, &so_error, &so_length);
    struct sockaddr_in peer;
    socklen_t peer_length = sizeof(peer);
    const int peer_result = getpeername(fd, (struct sockaddr*)&peer, &peer_length);
    const int connected = peer_result == 0;

    printf("RESULT target=%d socket_fd=%d timeout_ms=%d listener=%s fillers=%s connect=%d(%s) "
           "wait_ret=%d wait_errno=%d(%s) elapsed_ms=%.1f so_error=%d connected=%s "
           "rbx_after=0x%016llx%s rbp_after=0x%016llx%s\n",
           target, fd, timeout_ms, full_backlog ? "fullbacklog" : "accepting",
           pipe_fillers ? "piperd" : "devnull", connect_result, strerror(connect_errno), ready,
           wait_errno, strerror(wait_errno), elapsed, so_error, connected ? "yes" : "no",
           (unsigned long long)regs[0], regs[0] == 0x1111111111111111ull ? "(intact)" : "(CLOBBERED)",
           (unsigned long long)regs[1], regs[1] == 0x2222222222222222ull ? "(intact)" : "(CLOBBERED)");
    (void)queued;
    return 0;
}
