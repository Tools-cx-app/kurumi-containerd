# Copyright (C) 2026 Tools-cx-app
# SPDX-License-Identifier: GPL-v3-only

"""sudo python3 tests/daemon.py BINARY. Uses a private mount namespace and socket directory."""

import concurrent.futures
import fcntl
import http.client
import json
import os
from pathlib import Path
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import time

SOCKET = Path("/var/kurumi/socket.sock")
INIT = r"""
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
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
    int fd = open("/command-signal", O_WRONLY | O_CREAT | O_TRUNC, 0600);
    unsigned char value = sig;
    if (fd >= 0) { write(fd, &value, 1); close(fd); }
    _exit(128 + sig);
}
int main(int argc, char **argv) {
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
    for (;;) pause();
}
"""


def wait_for(description, predicate):
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        if predicate():
            return
        time.sleep(0.025)
    raise AssertionError("timed out waiting for " + description)


def daemon_pid():
    with socket.socket(socket.AF_UNIX) as stream:
        stream.connect(str(SOCKET))
        return struct.unpack("3i", stream.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))[0]


def live(pid):
    try:
        return Path(f"/proc/{pid}/stat").read_text().split(") ", 1)[1].split()[0] != "Z"
    except FileNotFoundError:
        return False


def migrate_container(cli, directory, rootfs, name):
    registry = directory / ".kurumi-containerd/config.json"
    document = json.loads(registry.read_text())
    source = document["containers"][0]["container"]
    external = directory / "source-data"
    external.mkdir()
    (external / "external-only").write_text("separate data")
    source["mounts"] = [{"source": str(external), "target": "/data", "read_only": True}]
    registry.write_text(json.dumps(document))
    bundle = directory / "export.kurumi"
    cli("export", name, bundle)
    assert bundle.stat().st_mode & 0o777 == 0o600
    assert cli("export", name, bundle, check=False).returncode != 0
    destination = directory / "new-host"
    destination.mkdir()
    preview = cli("import", bundle, "--inspect", registry_home=destination)
    assert "mount.0" in preview.stdout and "/data (ro)" in preview.stdout
    assert not (destination / ".kurumi-containerd").exists()
    new_name = f"{name}-copy"
    arguments = ["--name", new_name, "import", bundle]
    assert cli(*arguments, registry_home=destination, check=False).returncode != 0
    data = destination / "data"
    data.mkdir()
    (data / "local-marker").write_text("destination data")
    arguments.extend(["--map", f"mount.0={data}"])
    damaged = directory / "damaged.kurumi"
    damaged_bytes = bytearray(bundle.read_bytes())
    damaged_bytes[525] ^= 1
    damaged.write_bytes(damaged_bytes)
    failed = cli("--name", new_name, "import", damaged, "--map", f"mount.0={data}",
                 registry_home=destination, check=False)
    assert failed.returncode != 0 and "SHA-256" in failed.stdout + failed.stderr
    assert not (destination / ".kurumi-containerd/config.json").exists()
    assert not list((destination / ".kurumi-containerd").glob(f"{new_name}-*"))
    cli(*arguments, registry_home=destination)
    new_registry = destination / ".kurumi-containerd/config.json"
    restored, = json.loads(new_registry.read_text())["containers"]
    restored = restored["container"]
    assert restored["name"] == new_name and restored["uuid"] != source["uuid"]
    assert restored["mounts"] == [{"source": str(data), "target": "/data", "read_only": True}]
    target = Path(restored["rootfs"])
    assert (target / "init").read_bytes() == (rootfs / "init").read_bytes()
    assert not (target / "data/external-only").exists()
    assert cli("pid", registry_home=destination, check=False).returncode != 0
    before = new_registry.read_bytes()
    assert cli(*arguments, registry_home=destination, check=False).returncode != 0
    assert new_registry.read_bytes() == before
    cli("start", registry_home=destination)
    try:
        pid = int(cli("pid", registry_home=destination).stdout)
        assert Path(f"/proc/{pid}/root/data/local-marker").read_text() == "destination data"
        assert cli("run", "/init", "exit", registry_home=destination, check=False).returncode == 23
    finally:
        cli("stop", registry_home=destination)
    print("PASS: package export, preview, corruption rejection, host path remap, import and boot")


def main(binary):
    if "--inside" not in sys.argv:
        assert os.geteuid() == 0, "requires root"
        subprocess.run(["unshare", "--mount", "--propagation", "private", sys.executable,
                        __file__, binary, "--inside"], check=True)
        return
    SOCKET.parent.mkdir(mode=0o700, exist_ok=True)
    subprocess.run(["mount", "-t", "tmpfs", "-o", "mode=700", "tmpfs", str(SOCKET.parent)], check=True)
    current_daemon = None
    with tempfile.TemporaryDirectory(prefix="kurumi-daemon-") as temporary:
        directory = Path(temporary)
        rootfs = directory / "rootfs"
        rootfs.mkdir()
        source = directory / "init.c"
        source.write_text(INIT)
        subprocess.run(["cc", "-static", str(source), "-o", str(rootfs / "init")], check=True)
        registry = directory / ".kurumi-containerd"
        registry.mkdir()
        name = f"daemon-test-{os.getpid()}"
        (registry / "config.json").write_text(json.dumps({"containers": [{
            "runtime": {"stop_timeout_seconds": 1},
            "container": {"name": name, "rootfs": str(rootfs), "init": "/init", "network": "host"}
        }]}))
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            port = listener.getsockname()[1]
        environment = {key: value for key, value in os.environ.items() if not key.startswith("KURUMI_API_")}
        environment.update(HOME=str(directory), NO_COLOR="1", KURUMI_API_LISTEN=f"127.0.0.1:{port}")

        def logs(source):
            token = SOCKET.with_name("api.token").read_text().strip()
            client = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
            try:
                client.request("GET", f"/api/v1/logs/{source}",
                               headers={"Authorization": f"Bearer {token}"})
                response = client.getresponse()
                assert response.status == 200, response.status
                return "\n".join(line["message"] for line in json.loads(response.read())["data"])
            finally:
                client.close()

        def cli(*args, check=True, registry_home=None):
            env = environment if registry_home is None else dict(environment, HOME=str(registry_home))
            result = subprocess.run([binary, *args], env=env, capture_output=True,
                                    text=True, timeout=40)
            if check:
                assert result.returncode == 0, result.stdout + result.stderr
            return result

        def detached():
            pid = daemon_pid()
            fields = Path(f"/proc/{pid}/stat").read_text().split(") ", 1)[1].split()
            assert fields[1] == "1", (pid, fields)
            assert fields[4] == "0" and int(fields[3]) != pid, (pid, fields)
            assert all(os.readlink(f"/proc/{pid}/fd/{fd}") == "/dev/null" for fd in range(3))
            return pid

        try:
            with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
                results = list(pool.map(lambda _: cli("--verbose", "show"), range(8)))
            assert any("starting daemon" in result.stdout + result.stderr for result in results)
            current_daemon = detached()
            assert daemon_pid() == current_daemon
            assert not list(SOCKET.parent.glob("*.log"))
            wait_for("client diagnostics", lambda: "starting daemon" in logs("daemon"))
            assert 'command="show"' in logs("daemon")
            assert cli("pid", check=False).returncode != 0
            wait_for("command failure", lambda: "command failed" in logs("daemon"))
            # Force the first stop to reach its timeout and send SIGKILL.
            (rootfs / "ignore-term").touch()
            cli("start")
            wait_for("background output drained", lambda: (rootfs / "ready").exists())
            marker = f"[{name}] background stderr marker"
            wait_for("plain background console line", lambda: marker in logs("boot").splitlines())
            assert f"[{name}] background stdout marker" in logs("boot")
            assert "background stderr marker" in logs(f"{name}/boot").splitlines()
            assert not list(SOCKET.parent.glob("*.log"))
            live_export = directory / "running.kurumi"
            assert cli("export", name, live_export, check=False).returncode != 0
            assert not live_export.exists()
            init_pid = int(cli("pid").stdout)
            assert name in cli("show").stdout
            cli("scan")
            command = cli("run", "/init", "exit", check=False)
            assert command.returncode == 23 and "command stdout" in command.stdout
            assert "command stderr" in command.stderr
            for requested_signal in [signal.SIGINT, signal.SIGTERM, signal.SIGKILL]:
                (rootfs / "command-ready").unlink(missing_ok=True)
                (rootfs / "command-signal").unlink(missing_ok=True)
                command = subprocess.Popen([binary, "run", "/init", "wait"], env=environment,
                                           stdout=subprocess.PIPE, stderr=subprocess.PIPE)
                try:
                    wait_for("command readiness", lambda: (rootfs / "command-ready").exists())
                    command.send_signal(requested_signal)
                    command.communicate(timeout=10)
                    expected = signal.SIGTERM if requested_signal == signal.SIGKILL else requested_signal
                    if requested_signal != signal.SIGKILL:
                        assert command.returncode == 128 + requested_signal
                    wait_for("command signal delivery", lambda: (rootfs / "command-signal").exists())
                    assert (rootfs / "command-signal").read_bytes() == bytes([expected])
                    assert live(init_pid), "command cancellation stopped container init"
                finally:
                    if command.poll() is None:
                        command.kill()
                    command.communicate(timeout=10)
            print("PASS: run SIGINT/SIGTERM forwarding and client-disconnect cancellation")
            (rootfs / "command-ready").unlink()
            (rootfs / "command-signal").unlink()
            cli("run", "/init", "spawn")
            wait_for("background command readiness", lambda:
                     (rootfs / "command-ready").exists() and
                     (rootfs / "command-ready").read_text().isdigit())
            # A successful run must leave intentionally backgrounded work alive.
            cli("run", "/init", "signal", (rootfs / "command-ready").read_text())
            wait_for("background command termination", lambda: (rootfs / "command-signal").exists())
            assert (rootfs / "command-signal").read_bytes() == bytes([signal.SIGTERM])
            assert "command stdout" not in logs("boot")
            assert "command stdout" not in logs("daemon")
            assert not Path(f"/run/kurumi-containerd/state/{name}.json").exists()
            assert "operation=\"start\"" in logs("daemon")
            assert "request completed" in logs("daemon") and "exit_code=23" in logs("daemon")
            cli("stop")
            assert not live(init_pid)
            assert "monitor failed" not in logs("daemon"), logs("daemon")
            (rootfs / "ignore-term").unlink()
            print("PASS: requested SIGKILL shutdown does not report monitor failure")
            lifecycle, = [fd for fd in Path(f"/proc/{current_daemon}/fd").iterdir()
                          if "memfd:kurumi-lifecycle" in os.readlink(fd)]
            # Block backup on the lifecycle lock without depending on archive
            # size or machine speed. Reload must cancel it while this lock is held.
            with lifecycle.open("r+b") as locked:
                fcntl.flock(locked, fcntl.LOCK_EX)
                before = logs("daemon").count('operation="backup"')
                blocked_output = directory / "blocked.tar"
                backup = subprocess.Popen([binary, "backup", name, str(blocked_output)],
                                          env=environment, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
                try:
                    wait_for("blocked backup request", lambda:
                             logs("daemon").count('operation="backup"') > before)
                    cli("daemon-reload")
                    current_daemon = detached()
                    backup.communicate(timeout=10)
                    assert backup.returncode != 0 and not blocked_output.exists()
                finally:
                    if backup.poll() is None:
                        backup.kill()
                    backup.communicate(timeout=10)
            print("PASS: daemon reload cancels a blocked archive worker")
            assert not logs("boot"), "reload retained console logs"
            (rootfs / "ready").unlink()
            with (directory / "foreground-output").open("w") as output:
                foreground = subprocess.Popen([binary, "start", "--foreground"], env=environment,
                                              stdin=subprocess.DEVNULL, stdout=output, stderr=output,
                                              start_new_session=True)
                try:
                    wait_for("foreground init readiness", lambda: (rootfs / "ready").exists())
                    os.kill(foreground.pid, signal.SIGINT)
                    foreground.wait(timeout=10)
                    assert cli("pid", check=False).returncode != 0
                finally:
                    cli("stop", check=False)
                    if foreground.poll() is None:
                        foreground.kill()
                    foreground.wait(timeout=5)
            assert not logs("boot"), "foreground console was logged"
            (rootfs / "ready").unlink()
            cli("start")
            wait_for("second generation ready", lambda: (rootfs / "ready").exists())
            wait_for("console log append", lambda: logs("boot").count(marker) == 1)
            init_pid = int(cli("pid").stdout)
            os.kill(current_daemon, signal.SIGKILL)
            wait_for("daemon loss container cleanup", lambda: not live(init_pid))
            current_daemon = None
            cli("show")
            current_daemon = detached()
            assert cli("pid", check=False).returncode != 0
            (rootfs / "ready").unlink()
            cli("start")
            wait_for("container ready before reload", lambda: (rootfs / "ready").exists())
            init_pid = int(cli("pid").stdout)
            (rootfs / "stopped").unlink(missing_ok=True)
            other_home = directory / "other-home"
            other_rootfs = other_home / "rootfs"
            other_rootfs.mkdir(parents=True)
            (other_rootfs / "init").hardlink_to(rootfs / "init")
            (other_rootfs / "ignore-term").touch()
            other_registry = other_home / ".kurumi-containerd"
            other_registry.mkdir()
            (other_registry / "config.json").write_text(json.dumps({"containers": [{
                "runtime": {"stop_timeout_seconds": 1},
                "container": {"name": name + "-other", "rootfs": str(other_rootfs),
                              "init": "/init", "network": "host"}
            }]}))
            cli("start", registry_home=other_home)
            wait_for("unresponsive init ready", lambda: (other_rootfs / "ready").exists())
            other_pid = int(cli("pid", registry_home=other_home).stdout)
            wait_for("combined boot logs", lambda: f"[{name}-other] background stderr marker" in logs("boot"))
            assert marker in logs("boot")
            for container in [name, name + "-other"]:
                assert logs(f"{container}/boot").splitlines().count("background stderr marker") == 1
            old_daemon = current_daemon
            cli("daemon-reload")
            current_daemon = detached()
            assert current_daemon != old_daemon and not live(old_daemon)
            assert (rootfs / "stopped").exists(), "reload skipped graceful init shutdown"
            assert not live(other_pid), "reload left unresponsive init running"
            assert not logs("boot")
            assert not live(init_pid) and name not in cli("show").stdout
            print("PASS: reload drains shutdown output and stops containers across registries")
            migrate_container(cli, directory, rootfs, name)
            (rootfs / "ready").unlink(missing_ok=True)
            with socket.socket() as busy:
                busy.bind(("127.0.0.1", 0))
                busy.listen()
                blocked = dict(environment, KURUMI_API_LISTEN=f"127.0.0.1:{busy.getsockname()[1]}")
                reload = subprocess.run([binary, "daemon-reload"], env=blocked, capture_output=True,
                                        text=True, timeout=45, check=True)
                current_daemon = detached()
                assert "HTTP API unavailable" in reload.stderr
            cli("start")
            wait_for("PTY drained with API unavailable", lambda: (rootfs / "ready").exists())
            cli("stop")
            assert not list(SOCKET.parent.glob("*.log"))
            cli("daemon-reload")
            current_daemon = detached()
            print("PASS: in-memory logs, foreground separation and continued PTY draining on API loss")
            (rootfs / "ready").unlink()
            cli("start")
            wait_for("init ready before unexpected kill", lambda: (rootfs / "ready").exists())
            os.kill(int(cli("pid").stdout), signal.SIGKILL)
            wait_for("unexpected init SIGKILL diagnostic", lambda:
                     "container terminated by SIGKILL (signal 9, exit status 137)" in logs("daemon"))
            assert cli("pid", check=False).returncode != 0
            print("PASS: unexpected SIGKILL retains its signal diagnostic")
            os.kill(current_daemon, signal.SIGTERM)
            wait_for("daemon socket removal", lambda: not SOCKET.exists())
            current_daemon = None
            (registry / "config.json").unlink()
            cli("daemon-reload")
            current_daemon = detached()
            print("PASS: concurrent autostart, PPID 1, detached stdio, UDS, request log, run exit status, memory state, daemon-loss cleanup and daemon-reload")
        finally:
            if current_daemon and live(current_daemon):
                cli("stop", check=False)
                os.kill(current_daemon, signal.SIGTERM)
                wait_for("test daemon exit", lambda: not live(current_daemon))


if __name__ == "__main__":
    main(str(Path(sys.argv[1]).resolve(strict=True)))
