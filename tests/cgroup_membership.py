# Copyright (C) 2026 Tools-cx-app
# SPDX-License-Identifier: GPL-v3-only

"""sudo python3 tests/cgroup_membership.py HOST_TEST_BINARY.

Runs the ignored live membership test inside a disposable cgroup v2 leaf.
Requires a writable host hierarchy; does not move the caller into the group.
"""

import os
from pathlib import Path
import subprocess
import sys


def main():
    assert os.geteuid() == 0, "requires root"
    binary = str(Path(sys.argv[1]).resolve(strict=True))
    test = "cgroup::tests::captures_live_execution_membership_on_delegated_host"
    arguments = [binary, "--exact", test, "--ignored", "--test-threads=1"]
    listed = subprocess.run(arguments + ["--list"], capture_output=True, text=True,
                            check=True, timeout=20)
    assert f"{test}: test" in listed.stdout, "live membership test was not found"
    root = Path("/sys/fs/cgroup")
    assert (root / "cgroup.controllers").is_file(), "requires cgroup v2"
    parent = root / "kurumi-containerd"
    parent.mkdir(exist_ok=True)
    group = parent / f"ci-membership-{os.getpid()}"
    group.mkdir()

    def enter_group():
        (group / "cgroup.procs").write_text(str(os.getpid()))

    try:
        subprocess.run(arguments, preexec_fn=enter_group, check=True, timeout=30)
        print("PASS: live execution membership captured from a delegated cgroup")
    finally:
        group.rmdir()


if __name__ == "__main__":
    main()
