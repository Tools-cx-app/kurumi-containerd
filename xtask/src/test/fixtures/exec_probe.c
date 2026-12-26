/*
 * Copyright (C) 2026 Tools-cx-app
 * SPDX-License-Identifier: GPL-v3-only
 */

#include <unistd.h>

int main(void) {
    char *args[] = {"true", NULL};
    char *env[] = {NULL};
    return execve("/bin/true", args, env);
}
