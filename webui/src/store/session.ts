// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

import { reactive } from "vue";
import { showSnackbar } from "miuix-vue";
import { ApiClient, runningInTauri } from "../api/transport";
import { watchStream } from "../api/sse";
import {
  ApiError,
  logSourcePath,
  type Container,
  type ContainerAction,
  type ContainerChange,
  type DaemonStatus,
  type HealthInfo,
  type HostReport,
  type LogLine,
  type Metrics,
  type Page,
  type RunningState,
  type TaskRecord,
  type VersionInfo,
} from "../api/types";
import { t, type MessageKey } from "../i18n";

const SERVER_URL_KEY = "kurumidroid.serverUrl";
const HISTORY_LEN = 40;
const MAX_LOG_LINES = 1000;

function defaultServerAddress(): string {
  if (!runningInTauri() && typeof window !== "undefined" && window.location.host) {
    return window.location.host;
  }
  return "127.0.0.1:8080";
}

function loadSavedServerUrl(): string {
  try {
    return localStorage.getItem(SERVER_URL_KEY) || defaultServerAddress();
  } catch {
    return defaultServerAddress();
  }
}

function emptyHistory(): Array<number | null> {
  return Array.from({ length: HISTORY_LEN }, () => null);
}

export interface SessionState {
  isTauri: boolean;
  serverUrl: string;
  authenticated: boolean;
  connecting: boolean;
  loginError: MessageKey | null;

  version: string;
  available: boolean;
  readOnly: boolean;
  reconnectingCount: number;
  notice: MessageKey | null;

  page: Page;
  containers: Container[] | null;
  detail: Container | null;
  metricsMap: Record<string, Metrics>;
  cpuHistory: Array<number | null>;
  memoryHistory: Array<number | null>;

  logLines: LogLine[];
  logFollowing: boolean;

  tasks: TaskRecord[] | null;
  activeTask: TaskRecord | null;
  removedFiles: string[];

  report: HostReport | null;

  busyContainers: string[];
  transferring: boolean;
  terminalContainer: string | null;
}

export const session = reactive<SessionState>({
  isTauri: runningInTauri(),
  serverUrl: loadSavedServerUrl(),
  authenticated: false,
  connecting: false,
  loginError: null,

  version: "",
  available: true,
  readOnly: false,
  reconnectingCount: 0,
  notice: null,

  page: { kind: "overview" },
  containers: null,
  detail: null,
  metricsMap: {},
  cpuHistory: emptyHistory(),
  memoryHistory: emptyHistory(),

  logLines: [],
  logFollowing: true,

  tasks: null,
  activeTask: null,
  removedFiles: [],

  report: null,

  busyContainers: [],
  transferring: false,
  terminalContainer: null,
});

let client: ApiClient | null = null;
let pageAbort: AbortController | null = null;

export function getApiClient(): ApiClient | null {
  return client;
}

export function isWritable(containerName = ""): boolean {
  if (!session.available || session.readOnly || session.transferring) {
    return false;
  }
  if (containerName && session.busyContainers.includes(containerName)) {
    return false;
  }
  return true;
}

export function reportError(error: unknown, customKey?: MessageKey) {
  const key: MessageKey =
    customKey ?? (error instanceof ApiError ? error.code : "failed");
  if (key === "cancelled") {
    return;
  }
  if (key === "unauthorized") {
    logout("unauthorized");
    return;
  }
  session.notice = key;
  void showSnackbar({ message: t(key), duration: "short" });
}

export function notify(message: string) {
  void showSnackbar({ message, duration: "short" });
}

function abortPageStreams() {
  if (pageAbort) {
    pageAbort.abort("navigation");
    pageAbort = null;
  }
  session.reconnectingCount = 0;
}

export async function connect(token: string, serverUrl?: string): Promise<boolean> {
  const trimmedToken = token.trim();
  if (!trimmedToken || session.connecting) return false;
  const targetUrl = (serverUrl ?? session.serverUrl).trim();
  session.serverUrl = targetUrl;
  try {
    if (targetUrl) {
      localStorage.setItem(SERVER_URL_KEY, targetUrl);
    } else {
      localStorage.removeItem(SERVER_URL_KEY);
    }
  } catch {
    // Ignore storage failures
  }
  session.connecting = true;
  session.loginError = null;
  const nextClient = new ApiClient(trimmedToken, targetUrl);

  try {
    const [health, version, status] = await Promise.all([
      nextClient.get<HealthInfo>("health"),
      nextClient.get<VersionInfo>("version"),
      nextClient.get<DaemonStatus>("daemon/status"),
    ]);
    if (health.status !== "ok") {
      throw new ApiError("invalid");
    }
    client = nextClient;
    session.authenticated = true;
    session.version = version.version;
    session.available = status.available;
    session.readOnly = Boolean(status.read_only);
    session.notice = null;
    session.loginError = null;
    session.removedFiles = [];
    session.busyContainers = [];
    session.transferring = false;
    openPage({ kind: "overview" });
    return true;
  } catch (err) {
    client = null;
    session.authenticated = false;
    session.loginError = err instanceof ApiError ? err.code : "network";
    return false;
  } finally {
    session.connecting = false;
  }
}

export function logout(reason: MessageKey | null = null) {
  abortPageStreams();
  client = null;
  session.authenticated = false;
  session.connecting = false;
  session.loginError = reason;
  session.terminalContainer = null;
  session.notice = null;
  session.containers = null;
  session.detail = null;
  session.metricsMap = {};
  session.cpuHistory = emptyHistory();
  session.memoryHistory = emptyHistory();
  session.logLines = [];
  session.tasks = null;
  session.activeTask = null;
  session.report = null;
  session.busyContainers = [];
  session.transferring = false;
  session.removedFiles = [];
}

function applySnapshot(running: Record<string, RunningState>) {
  if (!session.containers) return;
  for (const item of session.containers) {
    const state = running[item.name];
    item.active = Boolean(state);
    item.pid = state ? state.pid : null;
    item.generation = state ? state.generation : null;
  }
}

function applyChange(change: ContainerChange) {
  if (!session.containers) return;
  const item = session.containers.find((c) => c.name === change.name);
  if (!item) return;
  const state = change.state ?? null;
  item.active = Boolean(state);
  item.pid = state ? state.pid : null;
  item.generation = state ? state.generation : null;
}

function recordStatsSample(items: Metrics[]) {
  const nextMap: Record<string, Metrics> = {};
  for (const item of items) {
    nextMap[item.name] = item;
  }
  session.metricsMap = nextMap;

  const active = items.filter((item) => item.active);
  let cpuSum: number | null = null;
  let memSum: number | null = null;
  if (active.length > 0) {
    let cpuValid = true;
    let cpuTotal = 0;
    let memValid = true;
    let memTotal = 0;
    for (const item of active) {
      if (item.cpu.usage_percent == null) {
        cpuValid = false;
      } else {
        cpuTotal += item.cpu.usage_percent;
      }
      if (item.memory.usage_bytes == null) {
        memValid = false;
      } else {
        memTotal += item.memory.usage_bytes;
      }
    }
    cpuSum = cpuValid ? cpuTotal : null;
    memSum = memValid ? memTotal : null;
  }

  session.cpuHistory = [...session.cpuHistory.slice(1), cpuSum];
  session.memoryHistory = [...session.memoryHistory.slice(1), memSum];
}

function appendLogLine(line: LogLine) {
  const last = session.logLines[session.logLines.length - 1];
  if (last && last.id === line.id) return;
  if (session.logLines.length >= MAX_LOG_LINES) {
    session.logLines.shift();
  }
  session.logLines.push(line);
}

async function fetchDaemonStatus(api: ApiClient, allowOffline: boolean, signal: AbortSignal): Promise<boolean> {
  const status = await api.get<DaemonStatus>("daemon/status", signal);
  session.available = status.available;
  session.readOnly = Boolean(status.read_only);
  if (!status.available) {
    session.notice = "offline";
    if (!allowOffline) {
      throw new ApiError("offline", "DAEMON_UNAVAILABLE");
    }
  }
  return status.available;
}

export function openPage(page: Page) {
  const api = client;
  if (!api) return;
  abortPageStreams();
  session.page = page;
  session.notice = null;
  session.detail = null;
  session.report = null;
  session.activeTask = null;

  if (page.kind === "overview" || page.kind === "detail") {
    session.metricsMap = {};
    session.cpuHistory = emptyHistory();
    session.memoryHistory = emptyHistory();
  }
  if (page.kind === "logs") {
    session.logLines = [];
  }

  const controller = new AbortController();
  pageAbort = controller;
  void loadPage(api, page, controller.signal);
}

export function refreshCurrentPage() {
  openPage(session.page);
}

async function loadPage(api: ApiClient, page: Page, signal: AbortSignal) {
  const allowOffline =
    page.kind === "logs" ||
    page.kind === "tasks" ||
    page.kind === "task" ||
    page.kind === "system";

  const onReconnect = (reconnecting: boolean) => {
    session.reconnectingCount = Math.max(0, session.reconnectingCount + (reconnecting ? 1 : -1));
  };

  try {
    switch (page.kind) {
      case "overview":
      case "containers":
      case "migration": {
        const [, list] = await Promise.all([
          fetchDaemonStatus(api, false, signal),
          api.get<Container[]>("containers", signal),
        ]);
        if (signal.aborted) return;
        session.containers = list;

        const eventsTask = watchStream(api, {
          path: "events",
          signal,
          onReconnectingChange: onReconnect,
          onEvent: (event) => {
            if (event.event === "snapshot") {
              applySnapshot(JSON.parse(event.data) as Record<string, RunningState>);
            } else if (
              event.event === "container.started" ||
              event.event === "container.stopped" ||
              event.event === "container.restarted"
            ) {
              applyChange(JSON.parse(event.data) as ContainerChange);
            }
          },
        });

        if (page.kind === "overview") {
          const statsTask = watchStream(api, {
            path: "stats/stream",
            signal,
            onReconnectingChange: onReconnect,
            onEvent: (event) => {
              if (event.event === "stats") {
                recordStatsSample(JSON.parse(event.data) as Metrics[]);
              }
            },
          });
          await Promise.all([eventsTask, statsTask]);
        } else {
          await eventsTask;
        }
        break;
      }

      case "detail": {
        const encoded = encodeURIComponent(page.name);
        const [, detail] = await Promise.all([
          fetchDaemonStatus(api, false, signal),
          api.get<Container>(`containers/${encoded}`, signal),
        ]);
        if (signal.aborted) return;
        session.detail = detail;

        const statsTask = watchStream(api, {
          path: `containers/${encoded}/stats/stream`,
          signal,
          onReconnectingChange: onReconnect,
          onEvent: (event) => {
            if (event.event === "stats") {
              recordStatsSample([JSON.parse(event.data) as Metrics]);
            }
          },
        });

        const identityTask = watchStream(api, {
          path: "events",
          signal,
          onReconnectingChange: onReconnect,
          onEvent: async (event) => {
            let nextState: RunningState | null | undefined;
            if (event.event === "snapshot") {
              const all = JSON.parse(event.data) as Record<string, RunningState>;
              nextState = all[page.name] ?? null;
            } else if (
              event.event === "container.started" ||
              event.event === "container.restarted" ||
              event.event === "container.stopped"
            ) {
              const change = JSON.parse(event.data) as ContainerChange;
              if (change.name !== page.name) return;
              nextState = change.state ?? null;
            } else {
              return;
            }
            const current = session.detail;
            const nextPid = nextState?.pid ?? null;
            const nextGen = nextState?.generation ?? null;
            if (current && (current.pid !== nextPid || current.generation !== nextGen)) {
              const refreshed = await api.get<Container>(`containers/${encoded}`, signal);
              if (!signal.aborted) {
                session.detail = refreshed;
              }
            }
          },
        });

        await Promise.all([statsTask, identityTask]);
        break;
      }

      case "logs": {
        const streamPath = `${logSourcePath(page.source)}/stream?tail=200`;
        await Promise.all([
          fetchDaemonStatus(api, allowOffline, signal),
          watchStream(api, {
            path: streamPath,
            signal,
            getCursor: () => session.logLines[session.logLines.length - 1]?.id,
            onReconnectingChange: onReconnect,
            onEvent: (event) => {
              if (event.event === "reset") {
                session.logLines = [];
              } else if (event.event === "log") {
                const payload = JSON.parse(event.data) as { message: string };
                appendLogLine({ id: event.id ?? `${Date.now()}`, message: payload.message });
              }
            },
          }),
        ]);
        break;
      }

      case "tasks": {
        const [, list] = await Promise.all([
          fetchDaemonStatus(api, allowOffline, signal),
          api.get<TaskRecord[]>("tasks", signal),
        ]);
        if (!signal.aborted) {
          session.tasks = list;
        }
        break;
      }

      case "task": {
        try {
          await Promise.all([
            fetchDaemonStatus(api, allowOffline, signal),
            watchStream(api, {
              path: `tasks/${encodeURIComponent(page.id)}/stream`,
              signal,
              onReconnectingChange: onReconnect,
              onEvent: (event) => {
                if (
                  event.event === "task.updated" ||
                  event.event === "task.completed" ||
                  event.event === "task.failed"
                ) {
                  const task = JSON.parse(event.data) as TaskRecord;
                  session.activeTask = task;
                  return task.status !== "running";
                }
                return false;
              },
            }),
          ]);
        } catch (err) {
          if (err instanceof ApiError && err.code === "missing") {
            const list = await api.get<TaskRecord[]>("tasks", signal).catch(() => null);
            if (list && !signal.aborted) {
              session.tasks = list;
            }
            throw new ApiError("task-missing");
          }
          throw err;
        }
        break;
      }

      case "system": {
        const available = await fetchDaemonStatus(api, allowOffline, signal);
        if (available && !signal.aborted) {
          const report = await api.get<HostReport>("check", signal);
          if (!signal.aborted) {
            session.report = report;
          }
        }
        break;
      }

      case "config":
      case "services": {
        // Page components own their specialized editing/service state after daemon check.
        await fetchDaemonStatus(api, false, signal);
        break;
      }
    }
  } catch (err) {
    if (signal.aborted) return;
    reportError(err);
  }
}

export async function operateContainer(name: string, action: ContainerAction) {
  const api = client;
  if (!api || !isWritable(name)) return;
  session.notice = null;
  session.busyContainers.push(name);
  const encoded = encodeURIComponent(name);

  let actionError: unknown = null;
  try {
    await api.post<Container>(`containers/${encoded}/${action}`, {});
  } catch (err) {
    actionError = err;
    if (err instanceof ApiError && (err.code === "unauthorized" || err.code === "read-only")) {
      session.busyContainers = session.busyContainers.filter((item) => item !== name);
      reportError(err);
      return;
    }
  }

  // Always reconcile container state even after conflict or timeout.
  let refreshError: unknown = null;
  try {
    const info = await api.get<Container>(`containers/${encoded}`);
    if (session.page.kind === "detail" && session.page.name === name) {
      session.detail = info;
    }
    if (session.containers) {
      const idx = session.containers.findIndex((c) => c.name === name);
      if (idx !== -1) {
        session.containers[idx] = info;
      }
    }
  } catch (err) {
    refreshError = err;
  } finally {
    session.busyContainers = session.busyContainers.filter((item) => item !== name);
  }

  if (refreshError instanceof ApiError && refreshError.code === "unauthorized") {
    logout("unauthorized");
  } else if (actionError) {
    reportError(actionError);
  } else if (refreshError) {
    reportError(refreshError);
  }
}

export function openTerminal(name: string) {
  if (!client || !isWritable(name)) return;
  session.terminalContainer = name;
}

export function closeTerminal() {
  session.terminalContainer = null;
}

export function markFileRemoved(fileId: string) {
  if (!session.removedFiles.includes(fileId)) {
    session.removedFiles.push(fileId);
  }
}
