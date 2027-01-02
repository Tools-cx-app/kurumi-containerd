import { expect, open, test } from "nsh/test";

const MOCK_PLATFORM = JSON.stringify({
  os: "linux",
  transport: "uds",
  endpoint: "/var/kurumidroid/socket.sock",
  uid: 1000,
  euid: 1000,
  is_root: false,
  data_dir: "/home/tester/.local/share/nsh/com.hutao.kurumidroid",
  bundled_binary: "/usr/lib/com.hutao.kurumidroid/nsh/assets/bin/kurumidroid",
});

const MOCK_HANDSHAKE = JSON.stringify({
  os: "linux",
  transport: "uds",
  endpoint: "/var/kurumidroid/socket.sock",
  euid: 0,
  root_verified: true,
  version: "1.1.1",
  daemon_available: true,
  daemon_status: { pid: 4242, start_time: 100, build: "test", upgrades: 0 },
  home: "/home/tester/.local/share/nsh/com.hutao.kurumidroid",
  elevation: "pkexec",
});

test("connects to running daemon over root-verified UDS bridge and shows containers", async () => {
  const app = await open("./App.tsx", {
    modules: {
      "kurumidroid/native": {
        "DaemonBridge.platformInfo": MOCK_PLATFORM,
        "DaemonBridge.connect": async () => MOCK_HANDSHAKE,
        "DaemonBridge.disconnect": async () => true,
        "DaemonBridge.pollTerminalEvents": async () => "[]",
        "DaemonBridge.call": async (method: string) => {
          if (method === "daemon.status") {
            return JSON.stringify({
              available: true,
              read_only: false,
              version: "1.1.1",
              transport: "uds",
              endpoint: "/var/kurumidroid/socket.sock",
              euid: 0,
              root_verified: true,
            });
          }
          if (method === "containers.list") {
            return JSON.stringify([{ name: "debian-dev", active: true, pid: 5001 }]);
          }
          if (method === "containers.stats") {
            return JSON.stringify([
              {
                name: "debian-dev",
                active: true,
                uptime_seconds: 120,
                cpu: { usage_percent: 4.5 },
                memory: { usage_bytes: 67108864, limit_bytes: 536870912 },
                swap: { usage_bytes: 0, limit_bytes: 0 },
                pids: { current: 12, limit: 512 },
                io: { read_bytes: 1024, write_bytes: 2048 },
              },
            ]);
          }
          if (method === "tasks.list") {
            return JSON.stringify([]);
          }
          return JSON.stringify({});
        },
      },
    },
  });

  expect(app.shows("/var/kurumidroid/socket.sock")).toBe(true);
  expect(app.shows("/home/tester/.local/share/nsh/com.hutao.kurumidroid")).toBe(true);
  await app.press("id:connect-button");
  await app.waitFor("debian-dev");
  expect(app.shows("UDS · root")).toBe(true);
});

test("reports error when bundled daemon cannot be reached or autostarted", async () => {
  const app = await open("./App.tsx", {
    modules: {
      "kurumidroid/native": {
        "DaemonBridge.platformInfo": MOCK_PLATFORM,
        "DaemonBridge.connect": async () => {
          throw new Error("DAEMON_OFFLINE: failed to reach or auto-start kurumidroid daemon");
        },
        "DaemonBridge.disconnect": async () => true,
      },
    },
  });

  await app.press("id:connect-button");
  await app.waitUntil(() =>
    app.texts().some((line) => line.toLowerCase().includes("automatically start")),
  );
});

test("displays root verification error when elevation is denied", async () => {
  const app = await open("./App.tsx", {
    modules: {
      "kurumidroid/native": {
        "DaemonBridge.platformInfo": MOCK_PLATFORM,
        "DaemonBridge.connect": async () => {
          throw new Error("ROOT_DENIED: permission denied");
        },
        "DaemonBridge.disconnect": async () => true,
      },
    },
  });

  await app.press("id:connect-button");
  await app.waitUntil(() =>
    app.texts().some((line) => line.toLowerCase().includes("permission denied")),
  );
});
