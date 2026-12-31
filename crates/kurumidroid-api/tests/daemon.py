# Copyright (C) 2026 Tools-cx-app
# SPDX-License-Identifier: GPL-v3-only

"""Privileged Linux smoke test for the daemon-managed HTTP API."""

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


DIRECTORY = Path("/var/kurumidroid")


def daemon_pid():
    with socket.socket(socket.AF_UNIX) as stream:
        stream.connect(str(DIRECTORY / "socket.sock"))
        peer = stream.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12)
        return struct.unpack("3i", peer)[0]


def check(port, path, token=None, expected=200):
    client = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    try:
        headers = {} if token is None else {"Authorization": f"Bearer {token}"}
        client.request("GET", "/api/v1" + path, headers=headers)
        response = client.getresponse()
        body = json.loads(response.read())
        assert response.status == expected, (path, response.status, body)
        return body
    finally:
        client.close()


def exercise(binary, home):
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
    env = {key: value for key, value in os.environ.items() if not key.startswith("KURUMIDROID_API_")}
    env.update(HOME=home, KURUMIDROID_API_LISTEN=f"127.0.0.1:{port}")
    subprocess.run([binary, "show"], env=env, check=True, timeout=30)
    pid = daemon_pid()
    try:
        token_file = DIRECTORY / "api.token"
        assert token_file.stat().st_mode & 0o777 == 0o600
        token = token_file.read_text().strip()
        assert len(token) >= 32
        check(port, "/health", expected=401)
        check(port, "/check", expected=401)
        check(port, "/logs/daemon", expected=401)
        assert not list(DIRECTORY.glob("*.log"))
        assert check(port, "/logs/boot", token)["data"] == []
        daemon = check(port, "/logs/daemon", token)["data"]
        assert any(line["message"].startswith("[client] ") and 'command="show"' in line["message"]
                   for line in daemon)
        assert any("daemon started" in line["message"] for line in daemon)
        assert any("API listening" in line["message"] for line in daemon)
        assert check(port, "/health", token)["data"]["status"] == "ok"
        assert check(port, "/daemon/status", token)["data"]["available"]
        report = check(port, "/check", token)["data"]
        assert report["host"] == "linux"
        capabilities = {item["name"]: item for item in report["capabilities"]}
        for item in capabilities.values():
            assert isinstance(item["available"], bool) and item["detail"]
        mount = capabilities["Mount namespace"]["available"]
        uts = capabilities["UTS namespace"]["available"]
        assert report["required_namespaces_available"] is (mount and uts)
        assert "Seccomp filter" in capabilities
        assert check(port, "/containers", token)["data"] == []
        assert check(port, "/stats", token)["data"] == []
        check(port, "/logs/missing/boot", token, expected=404)
        registry = Path(home) / ".kurumidroid"
        registry.mkdir(exist_ok=True)
        configured_token = "short token"
        (registry / "config.json").write_text(json.dumps({
            "listen": {"token": configured_token},
            "containers": [{"runtime": {}, "container": {"name": "app", "rootfs": "/tmp/rootfs"}}],
        }))
        assert check(port, "/logs/app/boot", token) == check(port, "/containers/app/logs", token)
        env["KURUMIDROID_API_READ_ONLY"] = "true"
        subprocess.run([binary, "daemon-reload", "--cold"], env=env, check=True, timeout=45)
        previous, pid = pid, daemon_pid()
        assert previous != pid
        check(port, "/health", token, expected=401)
        token = configured_token
        assert not list(DIRECTORY.glob("*.log"))
        assert not any('command="show"' in line["message"]
                       for line in check(port, "/logs/daemon", token)["data"])
        assert check(port, "/daemon/status", token)["data"]["available"]
        assert check(port, "/check", token)["data"]["capabilities"]
    finally:
        os.kill(pid, signal.SIGTERM)
    for _ in range(100):
        with socket.socket() as probe:
            if not (DIRECTORY / "socket.sock").exists() and probe.connect_ex(("127.0.0.1", port)):
                return
        time.sleep(0.1)
    raise AssertionError("daemon did not release both listeners")


def main(binary):
    if "--inside" not in sys.argv:
        subprocess.run(["unshare", "--mount", "--propagation", "private", "--pid", "--fork",
                        "--mount-proc", sys.executable, __file__, binary, "--inside"], check=True)
        return
    DIRECTORY.mkdir(mode=0o700, exist_ok=True)
    subprocess.run(["mount", "-t", "tmpfs", "-o", "mode=700", "tmpfs", str(DIRECTORY)], check=True)
    with tempfile.TemporaryDirectory() as home:
        exercise(binary, home)


if __name__ == "__main__":
    main(str(Path(sys.argv[1]).resolve(strict=True)))
