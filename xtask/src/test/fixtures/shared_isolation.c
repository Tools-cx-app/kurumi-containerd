/*
 * Copyright (C) 2026 Tools-cx-app
 * SPDX-License-Identifier: GPL-v3-only
 */

#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/prctl.h>
#include <sys/reboot.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <unistd.h>

static volatile sig_atomic_t stopping;
static void stop(int sig) { (void)sig; stopping = 1; }
static void marker(const char *path) {
    FILE *f = fopen(path, "w");
    if (!f) _exit(90);
    fprintf(f, "%ld\n", (long)getpid());
    if (fclose(f)) _exit(91);
}
static int orphan(const char *path, int storm) {
    pid_t first = fork();
    if (first < 0) return 92;
    if (!first) {
        if (setsid() < 0) _exit(93);
        pid_t second = fork();
        if (second < 0) _exit(94);
        if (second) _exit(0);
        signal(SIGTERM, SIG_IGN);
        signal(SIGHUP, SIG_IGN);
        close(STDIN_FILENO);
        close(STDOUT_FILENO);
        close(STDERR_FILENO);
        marker(path);
        if (storm) {
            for (int i = 0; i < 16; ++i) {
                pid_t child = fork();
                if (!child) { for (;;) pause(); }
                if (child < 0) _exit(95);
                usleep(20000);
            }
        }
        for (;;) pause();
    }
    int status;
    if (waitpid(first, &status, 0) != first) return 96;
    return WIFEXITED(status) ? WEXITSTATUS(status) : 97;
}
int main(int argc, char **argv) {
    if (argc > 1) {
        if (!strcmp(argv[1], "sentinel")) { for (;;) pause(); }
        if (!strcmp(argv[1], "-l")) return 0;
        if (!strcmp(argv[1], "exit")) return atoi(argv[2]);
        if (!strcmp(argv[1], "orphan")) return orphan(argv[2], 0);
        if (!strcmp(argv[1], "storm")) return orphan(argv[2], 1);
        if (!strcmp(argv[1], "term")) { raise(SIGTERM); return 98; }
        if (!strcmp(argv[1], "reboot-probe")) {
            /* Invalid magic is harmless even if filtering is broken. */
            errno = 0;
            long result = syscall(SYS_reboot, 0, 0, 0, NULL);
            return result == -1 && errno == EPERM ? 0 : 99;
        }
        if (!strcmp(argv[1], "exec-check")) { marker("/exec-ready"); return 0; }
        if (!strcmp(argv[1], "cgroup-check")) {
            char ns[128];
            struct stat root;
            ssize_t length = readlink("/proc/self/ns/cgroup", ns, sizeof(ns) - 1);
            if (length < 0 || stat("/sys/fs/cgroup", &root)) return 86;
            ns[length] = '\0';
            printf("%s\n%llu\n", ns, (unsigned long long)root.st_ino);
            return 0;
        }
        if (!strcmp(argv[1], "login")) return 0;
        return 89;
    }
    signal(SIGTERM, stop);
    signal(SIGINT, stop);
    if (orphan("/orphan", 0)) return 88;
    if (getenv("REBOOT_PROBE")) {
        errno = 0;
        long result = syscall(SYS_reboot, 0, 0, 0, NULL);
        if (result != -1 || errno != EPERM) return 87;
        marker("/filter-probe");
    }
    marker("/ready");
    if (access("/fail-boot", F_OK) == 0) return 42;
    while (!stopping || access("/stubborn", F_OK) == 0) usleep(100000);
    marker("/stopped");
    return 0;
}
