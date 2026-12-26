/*
 * Copyright (C) 2026 Tools-cx-app
 * SPDX-License-Identifier: GPL-v3-only
 */

#define _GNU_SOURCE
#include <fcntl.h>
#include <sched.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mount.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>

int main(int argc, char **argv) {
    if (argc > 1 && strcmp(argv[1], "exec-check") == 0) return 0;
    const char *mode = getenv("MODE");
    if (strcmp(mode, "credentials") == 0) {
        if (access("/run/systemd/system/systemd-journald.service.d/kurumi-containerd.conf", F_OK) == 0)
            goto wait;
        if (mkdir("/run/credential-propagation", 0700) < 0) goto wait;
        pid_t child = fork();
        if (child < 0) goto wait;
        if (child == 0) {
            if (unshare(CLONE_NEWNS) < 0) _exit(1);
            if (mount("tmpfs", "/run/credential-propagation", "tmpfs", MS_NOSUID | MS_NODEV, "mode=700") < 0)
                _exit(2);
            int fd = open("/run/credential-propagation/value", O_WRONLY | O_CREAT, 0600);
            if (fd < 0 || write(fd, "credential", 10) != 10) _exit(3);
            close(fd);
            _exit(0);
        }
        int status;
        if (waitpid(child, &status, 0) != child || !WIFEXITED(status) || WEXITSTATUS(status) != 0)
            goto wait;
        int fd = open("/run/credential-propagation/value", O_RDONLY);
        char value[10];
        if (fd < 0 || read(fd, value, sizeof(value)) != 10 || memcmp(value, "credential", 10) != 0)
            goto wait;
        close(fd);
    }
    if (strcmp(mode, "console") == 0) {
        int fd = open("/dev/console", O_RDWR);
        if (fd < 0 || !isatty(fd)) goto wait;
        close(fd);
    }
    if (strcmp(mode, "output") == 0) {
        char buffer[4096];
        memset(buffer, 'x', sizeof(buffer));
        for (int i = 0; i < 256; i++) {
            size_t done = 0;
            while (done < sizeof(buffer)) {
                ssize_t n = write(1, buffer + done, sizeof(buffer) - done);
                if (n <= 0) goto wait;
                done += n;
            }
        }
    }
    close(open("/passed", O_WRONLY | O_CREAT, 0600));
wait:
    for (;;) pause();
}
