/*
 * Copyright (C) 2026 Tools-cx-app
 * SPDX-License-Identifier: GPL-v3-only
 */

#include <fcntl.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
int main(int argc, char **argv) {
    if (argc != 5 || strcmp(argv[1], "--no-block") ||
        strcmp(argv[2], "--job-mode=replace-irreversibly") ||
        strcmp(argv[3], "start") || strcmp(argv[4], "halt.target")) return 1;
    const char *allow = getenv("SYSTEMD_IGNORE_CHROOT");
    if (!allow || strcmp(allow, "1")) return 2;
    int fd = open("/shutdown-requested", O_WRONLY | O_CREAT, 0600);
    if (fd < 0) return 3;
    close(fd);
    return 0;
}
