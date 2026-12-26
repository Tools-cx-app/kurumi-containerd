/*
 * Copyright (C) 2026 Tools-cx-app
 * SPDX-License-Identifier: GPL-v3-only
 */

#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/reboot.h>
#include <unistd.h>
static void stop(int sig) {
    (void)sig;
    char buffer[4096] = {0};
    for (int chunk = 0; chunk < 32; ++chunk) {
        if (write(1, buffer, sizeof(buffer)) < 0) _exit(1);
    }
    close(open("/stopped", O_WRONLY | O_CREAT, 0600));
    _exit(0);
}
static void command_stop(int sig) {
    // The runner treats the final path's existence as proof of delivery.
    const char *pending = "/command-signal.tmp";
    int fd = open(pending, O_WRONLY | O_CREAT | O_TRUNC, 0600);
    unsigned char value = sig;
    if (fd < 0 || write(fd, &value, 1) != 1 || close(fd) != 0 ||
        rename(pending, "/command-signal") != 0) {
        _exit(1);
    }
    _exit(128 + sig);
}
int main(int argc, char **argv) {
    if (argc > 1 && !strcmp(argv[1], "reboot")) {
        return reboot(RB_AUTOBOOT) < 0 ? 21 : 22;
    }
    if (argc > 1 && (!strcmp(argv[1], "-l") || !strcmp(argv[1], "login"))) {
        close(open(argv[1][0] == '-' ? "/web-ready" : "/login-ready", O_WRONLY | O_CREAT, 0600));
        char line[32];
        return fgets(line, sizeof(line), stdin) && !strcmp(line, "done\n") ? 17 : 18;
    }
    if (argc > 1 && !strcmp(argv[1], "exit")) {
        puts("command stdout"); fputs("command stderr\n", stderr); return 23;
    }
    if (argc > 2 && !strcmp(argv[1], "signal")) {
        return kill(atoi(argv[2]), SIGTERM) == 0 ? 0 : 1;
    }
    if (argc > 1 && (!strcmp(argv[1], "wait") || !strcmp(argv[1], "spawn"))) {
        if (!strcmp(argv[1], "spawn")) {
            if (fork() != 0) return 0;
            int fd = open("/dev/null", O_RDWR);
            for (int i = 0; i < 3; ++i) dup2(fd, i);
            if (fd > 2) close(fd);
        }
        signal(SIGINT, command_stop); signal(SIGTERM, command_stop);
        FILE *ready = fopen("/command-ready", "w");
        fprintf(ready, "%d", getpid()); fclose(ready);
        for (;;) pause();
    }
    signal(SIGTERM, access("/ignore-term", F_OK) == 0 ? SIG_IGN : stop);
    char output[4096]; memset(output, 'x', sizeof(output));
    for (int i = 0; i < 256; ++i) {
        size_t written = 0;
        while (written < sizeof(output)) {
            ssize_t n = write(1, output + written, sizeof(output) - written);
            if (n <= 0) return 1;
            written += n;
        }
    }
    puts("\nbackground stdout marker"); fflush(stdout);
    fputs("\033[0;1;31mbackground stderr marker\033[0m\n", stderr);
    close(open("/ready", O_WRONLY | O_CREAT, 0600));
    while (!access("/emit", F_OK)) {
        puts("live console"); fflush(stdout); usleep(100000);
    }
    for (;;) pause();
}
