/*
 * Copyright (C) 2026 Tools-cx-app
 * SPDX-License-Identifier: GPL-v3-only
 */

#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <string.h>
#include <sys/reboot.h>
#include <unistd.h>

static volatile sig_atomic_t stopped;
static void stop(int sig) { (void)sig; stopped = 1; }

int main(int argc, char **argv) {
    if (argc == 4 && strcmp(argv[3], "-l") == 0) argc--;
    if (argc > 1) {
        if (strcmp(argv[1], "reboot") == 0) return reboot(RB_AUTOBOOT) < 0 ? 21 : 22;
        if (strcmp(argv[1], "exec-check") != 0 || argc != 3 ||
            strcmp(argv[2], "hello world") != 0) {
            for (int i = 0; i < argc; ++i) fprintf(stderr, "argv[%d] = %s\n", i, argv[i]);
            return 19;
        }
        puts("foreign-exec-ok");
        return 17;
    }
    if (getpid() != 1) return 20;
    signal(SIGTERM, stop);
    close(open("/ready", O_WRONLY | O_CREAT, 0600));
    while (!stopped) pause();
    return 0;
}
