# Copyright (C) 2026 Tools-cx-app
# SPDX-License-Identifier: GPL-v3-only

"""sudo python3 tests/shared_pid_ipc_bench.py BINARY [--iterations 20]."""
import argparse
import math
import os
import shutil
import statistics
import subprocess
import tempfile
import time
from pathlib import Path

from shared_isolation import Container, INIT, preflight


def percentile(values, fraction):
    ordered = sorted(values)
    return ordered[max(0, math.ceil(len(ordered) * fraction) - 1)]


def fixtures(binary, directory):
    modes = ["shared-pid-ipc/supervisor", "shared-pid-ipc/builtin"]
    if all(Path(f"/proc/self/ns/{ns}").exists() for ns in ("pid", "ipc")):
        modes.insert(0, "isolated/supervisor")
    else:
        print("SKIP: isolated baseline requires PID and IPC namespaces")

    containers = {}
    for mode in modes:
        container = Container(binary, directory, mode.replace("/", "-"))
        config = container.entry["container"]
        if mode == "isolated/supervisor":
            config.pop("isolation")
        elif mode == "shared-pid-ipc/builtin":
            config.pop("init")
            (container.root / "supervisor").unlink()
        (container.root / "init").rename(container.root / "probe")
        container.save()
        containers[mode] = container
    return containers


def cycle(container, *, warmup=False):
    config = container.entry["container"]
    ready = container.root / "ready"
    timings = {}
    for command in [("start",), ("run", "/probe", "-l"), ("restart",), ("stop",)]:
        operation = command[0]
        boot = operation in ("start", "restart")
        if boot:
            ready.unlink(missing_ok=True)
        started = time.perf_counter()
        container.cli(*command)
        timings[operation] = time.perf_counter() - started
        if boot and "init" in config:
            deadline = time.monotonic() + 30
            while not ready.exists():
                if time.monotonic() >= deadline:
                    raise TimeoutError(f"{container.name}: supervisor did not become ready")
                time.sleep(0.001)
            timings[f"{operation} to ready"] = time.perf_counter() - started
        if boot and warmup:
            state = container.state_record()
            assert state["isolation"] == config.get("isolation", "isolated"), state
            assert state["init_system"] == ("custom" if "init" in config else "builtin"), state
    return timings


def measure(containers, iterations):
    results = {}
    for mode, container in containers.items():
        results[mode] = {operation: [] for operation in cycle(container, warmup=True)}
    modes = list(containers)
    for iteration in range(iterations):
        offset = iteration % len(modes)
        for mode in modes[offset:] + modes[:offset]:
            for operation, elapsed in cycle(containers[mode]).items():
                results[mode][operation].append(elapsed)
    return results


def report(mode, label, samples):
    median = statistics.median(samples) * 1000
    p95 = percentile(samples, 0.95) * 1000
    print(f"{mode:26} {label:18} median={median:8.2f} ms  p95={p95:8.2f} ms")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=lambda value: str(Path(value).resolve(strict=True)))
    parser.add_argument("--iterations", type=int, default=20)
    args = parser.parse_args()
    if args.iterations < 1:
        parser.error("--iterations must be positive")

    with tempfile.TemporaryDirectory(prefix="kurumi-shared-bench-") as temporary:
        directory = Path(temporary)
        if not preflight(directory):
            return
        if not Path("/sys/fs/cgroup/cgroup.controllers").exists():
            print("SKIP: shared-pid-ipc benchmark requires cgroup v2")
            return
        writable = Path("/sys/fs/cgroup") / f"kurumi-bench-probe-{os.getpid()}"
        try:
            writable.mkdir()
            writable.rmdir()
        except OSError as error:
            print(f"SKIP: shared-pid-ipc benchmark needs a writable cgroup v2 subtree: {error}")
            return
        if not shutil.which("cc"):
            print("SKIP: static mini supervisor benchmark requires a C compiler")
            return
        source = directory / "init.c"
        source.write_text(INIT)
        subprocess.run(["cc", "-static", "-O2", str(source), "-o", str(directory / "init")],
                       check=True)

        containers = fixtures(args.binary, directory)
        try:
            results = measure(containers, args.iterations)
        finally:
            for container in containers.values():
                container.close()

        print(f"Iterations: {args.iterations} per mode after one warmup; times include CLI overhead")
        print("Only supervisor modes have a service readiness marker.")
        print(f"{'Mode/init':26} {'Operation':18} {'Median / P95'}")
        for mode, operations in results.items():
            for operation, samples in operations.items():
                report(mode, operation, samples)


if __name__ == "__main__":
    main()
