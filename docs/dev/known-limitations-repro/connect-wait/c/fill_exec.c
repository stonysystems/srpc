// fill_exec <target_fd> <program> [args...]
// Raises the soft RLIMIT_NOFILE to the hard limit, opens /dev/null (no
// close-on-exec) contiguously until the lowest free descriptor is
// <target_fd>, then execs <program>: every descriptor the program opens
// afterwards is numbered from <target_fd> upward.
#define _GNU_SOURCE
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/resource.h>
#include <unistd.h>

int main(int argc, char** argv) {
    if (argc < 3) { fprintf(stderr, "usage: %s <target_fd> <program> [args...]\n", argv[0]); return 2; }
    const int target = atoi(argv[1]);
    struct rlimit limit;
    getrlimit(RLIMIT_NOFILE, &limit);
    limit.rlim_cur = limit.rlim_max;
    if (setrlimit(RLIMIT_NOFILE, &limit) != 0) { perror("setrlimit"); return 3; }
    for (;;) {
        int probe = fcntl(0, F_DUPFD, 0);
        if (probe < 0) { perror("probe"); return 3; }
        close(probe);
        if (probe >= target) break;
        if (open("/dev/null", O_RDWR) < 0) { perror("open"); return 3; }
    }
    execv(argv[2], argv + 2);
    perror("execv");
    return 127;
}
