import { batch, setColorScheme, signal, Storage } from "nsh";
import { NativeClient, readPlatformInfo } from "../api/client";
import {
  ApiError,
  type AppearanceMode,
  type BackupFormat,
  type BridgeHandshake,
  type ContainerAction,
  type ContainerDetail,
  type ContainerStats,
  type ContainerSummary,
  type DaemonStatus,
  type LogLine,
  type LogSource,
  type LogsReadReply,
  type PlatformBridgeInfo,
  type ServiceManager,
  type SystemReport,
  type TaskRecord,
  type ThemeStyleMode,
} from "../api/types";
import { tr, type MessageKey } from "../i18n";

export type Route =
  | { name: "overview" }
  | { name: "containers" }
  | { name: "detail"; container: string }
  | { name: "config"; container: string | null }
  | { name: "services"; container: string; manager: ServiceManager }
  | { name: "terminal"; container: string }
  | { name: "logs"; source: LogSource }
  | { name: "archives" }
  | { name: "tasks" }
  | { name: "task"; id: string }
  | { name: "system" };

export type PrimaryDestination = "overview" | "containers" | "logs" | "tasks";

export interface NoticeState {
  message: string;
  tone: "error" | "info" | "success";
}

const APPEARANCE_STORAGE_KEY = "kurumidroid.appearance";
const THEME_STYLE_STORAGE_KEY = "kurumidroid.themeStyle";
const MONET_ENABLED_STORAGE_KEY = "kurumidroid.monetEnabled";
const MONET_KEY_COLOR_STORAGE_KEY = "kurumidroid.monetKeyColor";
const HISTORY_LEN = 40;
const MAX_LOG_LINES = 1000;

function emptyHistory(): (number | null)[] {
  return Array.from({ length: HISTORY_LEN }, () => null);
}

export function validContainerName(name: string): boolean {
  if (name.length < 1 || name.length > 128 || name === "." || name === "..") {
    return false;
  }
  return /^[A-Za-z0-9._-]+$/.test(name);
}

export function detectServiceManager(detail: ContainerDetail | null): ServiceManager {
  if (detail?.isolation === "shared-pid-ipc") {
    return "servicectl";
  }
  if (detail?.init_system === "openrc" || detail?.init_system === "busybox") {
    return "openrc";
  }
  if (detail?.init_system === "systemd") {
    return "systemd";
  }
  return "servicectl";
}

export function formatBytes(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) {
    return "—";
  }
  let n = value;
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  for (let i = 0; i < units.length; i++) {
    if (n < 1024 || i === units.length - 1) {
      return `${n.toFixed(i === 0 ? 0 : 1)} ${units[i]}`;
    }
    n /= 1024;
  }
  return `${n.toFixed(1)} TiB`;
}

export function formatPercent(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) {
    return "—";
  }
  return `${value.toFixed(1)}%`;
}

export function formatUptime(seconds: number | null | undefined): string {
  if (seconds === null || seconds === undefined || !Number.isFinite(seconds)) {
    return "—";
  }
  const total = Math.max(0, Math.floor(seconds));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

export function errorMessage(error: unknown): string {
  if (error instanceof ApiError) {
    if (error.messageKey === "daemonNotRunning") {
      return tr("daemonNotRunning");
    }
    if (
      error.message &&
      (error.messageKey === "unauthorized" || error.messageKey === "bridgeUnsupported")
    ) {
      return `${tr(error.messageKey)} (${error.message})`;
    }
    return error.message && error.messageKey === "failed" ? error.message : tr(error.messageKey);
  }
  if (error instanceof Error && error.message) {
    return error.message;
  }
  return tr("failed");
}

// Persistent preferences & native transport state
const initialPlatform = readPlatformInfo();
export const platformInfo = signal<PlatformBridgeInfo>(initialPlatform);
export const appearance = signal<AppearanceMode>("system");
export const themeStyle = signal<ThemeStyleMode>("os4");
export const monetEnabled = signal<boolean>(false);
export const monetKeyColor = signal<number>(1);
export const sidebarExpanded = signal<boolean>(true);

export const connected = signal<boolean>(false);
export const connecting = signal<boolean>(false);
export const loginError = signal<string | null>(null);
export const bridgeInfo = signal<BridgeHandshake | null>(null);

export const apiVersion = signal<string>("");
export const daemonAvailable = signal<boolean>(true);
export const readOnly = signal<boolean>(false);
export const reconnectingCount = signal<number>(0);

export const route = signal<Route>({ name: "overview" });
export const historyStack = signal<Route[]>([]);

export const containers = signal<ContainerSummary[]>([]);
export const containersLoaded = signal<boolean>(false);
export const statsMap = signal<Record<string, ContainerStats>>({});
export const cpuHistory = signal<(number | null)[]>(emptyHistory());
export const memoryHistory = signal<(number | null)[]>(emptyHistory());

export const selectedDetail = signal<ContainerDetail | null>(null);
export const detailLoading = signal<boolean>(false);

export const tasks = signal<TaskRecord[]>([]);
export const tasksLoaded = signal<boolean>(false);
export const activeTask = signal<TaskRecord | null>(null);

export const systemReport = signal<SystemReport | null>(null);
export const systemLoading = signal<boolean>(false);

export const logSource = signal<LogSource>({ kind: "daemon" });
export const logLines = signal<LogLine[]>([]);
export const logFollow = signal<boolean>(true);
export const logLoading = signal<boolean>(false);
export const logsAvailable = signal<boolean>(true);

export const busyContainers = signal<string[]>([]);
export const transferring = signal<boolean>(false);
export const notice = signal<NoticeState | null>(null);

let activeClient: NativeClient | null = null;
let pollTimer: number | undefined;
let logPollTimer: number | undefined;
let taskPollTimer: number | undefined;
let pollInFlight = false;

export function getClient(): NativeClient | null {
  return activeClient;
}

export function isContainerBusy(name: string): boolean {
  return busyContainers().includes(name);
}

export function canWrite(containerName?: string): boolean {
  if (!connected() || !daemonAvailable() || readOnly() || transferring()) {
    return false;
  }
  if (containerName && isContainerBusy(containerName)) {
    return false;
  }
  return true;
}

export function showNotice(message: string, tone: NoticeState["tone"] = "error"): void {
  notice.set({ message, tone });
}

export function clearNotice(): void {
  notice.set(null);
}

export async function initPreferences(): Promise<void> {
  platformInfo.set(readPlatformInfo());
  try {
    const [savedAppearance, savedStyle, savedMonet, savedKeyColor] = await Promise.all([
      Storage.getItem(APPEARANCE_STORAGE_KEY),
      Storage.getItem(THEME_STYLE_STORAGE_KEY),
      Storage.getItem(MONET_ENABLED_STORAGE_KEY),
      Storage.getItem(MONET_KEY_COLOR_STORAGE_KEY),
    ]);
    if (savedAppearance === "system" || savedAppearance === "light" || savedAppearance === "dark") {
      appearance.set(savedAppearance);
      setColorScheme(savedAppearance);
    }
    if (savedStyle === "os4" || savedStyle === "os3") {
      themeStyle.set(savedStyle);
    }
    if (savedMonet === "true" || savedMonet === "false") {
      monetEnabled.set(savedMonet === "true");
    }
    if (savedKeyColor !== null) {
      const parsed = Number.parseInt(savedKeyColor, 10);
      if (Number.isInteger(parsed) && parsed >= 0 && parsed <= 7) {
        monetKeyColor.set(parsed);
      }
    }
  } catch {
    // Ignore initial storage read failures.
  }
}

export function updateAppearance(mode: AppearanceMode): void {
  appearance.set(mode);
  setColorScheme(mode);
  Storage.setItem(APPEARANCE_STORAGE_KEY, mode).catch(() => {});
}

export function updateThemeStyle(style: ThemeStyleMode): void {
  themeStyle.set(style);
  Storage.setItem(THEME_STYLE_STORAGE_KEY, style).catch(() => {});
}

export function updateMonetEnabled(enabled: boolean): void {
  monetEnabled.set(enabled);
  Storage.setItem(MONET_ENABLED_STORAGE_KEY, String(enabled)).catch(() => {});
}

export function updateMonetKeyColor(color: number): void {
  const clamped = Math.max(0, Math.min(7, Math.trunc(color)));
  monetKeyColor.set(clamped);
  Storage.setItem(MONET_KEY_COLOR_STORAGE_KEY, String(clamped)).catch(() => {});
}

export function transportLabel(): string {
  const info = bridgeInfo();
  if (!info) {
    return platformInfo().transport === "binder" ? "Binder · root" : "UDS · root";
  }
  return info.transport === "binder" ? "Binder · root" : "UDS · root";
}

export function primaryDestinationFor(r: Route): PrimaryDestination | null {
  switch (r.name) {
    case "overview":
      return "overview";
    case "containers":
    case "detail":
    case "config":
    case "services":
    case "terminal":
      return "containers";
    case "logs":
      return "logs";
    case "tasks":
    case "task":
      return "tasks";
    default:
      return null;
  }
}

export function canGoBack(): boolean {
  return historyStack().length > 0;
}

export function navigateTo(next: Route, options?: { reset?: boolean }): void {
  const prev = route();
  clearNotice();
  if (options?.reset) {
    historyStack.set([]);
  } else if (prev.name !== next.name || JSON.stringify(prev) !== JSON.stringify(next)) {
    historyStack.update((stack) => [...stack.slice(-15), prev]);
  }
  route.set(next);
  onRouteEntered(next);
}

export function goBack(): boolean {
  const stack = historyStack();
  if (stack.length === 0) {
    return false;
  }
  const previous = stack[stack.length - 1];
  historyStack.set(stack.slice(0, -1));
  clearNotice();
  route.set(previous);
  onRouteEntered(previous);
  return true;
}

function stopLogPolling(): void {
  if (logPollTimer !== undefined) {
    clearInterval(logPollTimer);
    logPollTimer = undefined;
  }
}

function stopTaskPolling(): void {
  if (taskPollTimer !== undefined) {
    clearInterval(taskPollTimer);
    taskPollTimer = undefined;
  }
}

function stopSessionPolling(): void {
  if (pollTimer !== undefined) {
    clearInterval(pollTimer);
    pollTimer = undefined;
  }
  pollInFlight = false;
}

function onRouteEntered(next: Route): void {
  if (next.name !== "logs") {
    stopLogPolling();
  }
  if (next.name !== "task") {
    stopTaskPolling();
  }
  if (!activeClient) {
    return;
  }
  switch (next.name) {
    case "overview":
    case "containers":
      refreshContainers().catch(() => {});
      refreshTasks().catch(() => {});
      break;
    case "detail":
      loadContainerDetail(next.container).catch(() => {});
      break;
    case "logs":
      logSource.set(next.source);
      startLogs(next.source);
      break;
    case "tasks":
      refreshTasks().catch(() => {});
      break;
    case "task":
      loadAndStreamTask(next.id);
      break;
    case "system":
      loadSystemReport().catch(() => {});
      break;
    default:
      break;
  }
}

export async function connectDaemon(): Promise<boolean> {
  if (connecting()) return false;
  loginError.set(null);
  connecting.set(true);

  try {
    const client = await NativeClient.connect();
    const [statusResp, listResp] = await Promise.all([
      client.call<DaemonStatus>("daemon.status"),
      client.call<ContainerSummary[]>("containers.list"),
    ]);

    activeClient = client;

    batch(() => {
      bridgeInfo.set(client.handshake);
      apiVersion.set(statusResp.version ?? client.handshake.version ?? "");
      daemonAvailable.set(statusResp.available);
      readOnly.set(statusResp.read_only);
      containers.set(listResp);
      containersLoaded.set(true);
      statsMap.set({});
      cpuHistory.set(emptyHistory());
      memoryHistory.set(emptyHistory());
      historyStack.set([]);
      route.set({ name: "overview" });
      connected.set(true);
      connecting.set(false);
      loginError.set(null);
      notice.set(null);
    });

    startSessionPolling(client);
    refreshTasks().catch(() => {});
    return true;
  } catch (err) {
    connecting.set(false);
    loginError.set(errorMessage(err));
    return false;
  }
}

export function signOut(errorKey?: MessageKey): void {
  stopSessionPolling();
  stopLogPolling();
  stopTaskPolling();

  const client = activeClient;
  activeClient = null;
  client?.disconnect().catch(() => {});

  batch(() => {
    connected.set(false);
    connecting.set(false);
    reconnectingCount.set(0);
    bridgeInfo.set(null);
    containers.set([]);
    containersLoaded.set(false);
    statsMap.set({});
    cpuHistory.set(emptyHistory());
    memoryHistory.set(emptyHistory());
    selectedDetail.set(null);
    tasks.set([]);
    tasksLoaded.set(false);
    activeTask.set(null);
    systemReport.set(null);
    logLines.set([]);
    logsAvailable.set(true);
    busyContainers.set([]);
    transferring.set(false);
    historyStack.set([]);
    route.set({ name: "overview" });
    notice.set(null);
    loginError.set(errorKey ? tr(errorKey) : null);
  });
}

function pushSample(items: ContainerStats[]): void {
  const nextMap: Record<string, ContainerStats> = {};
  let cpuSum = 0;
  let cpuValid = true;
  let activeCount = 0;
  let memSum = 0;
  let memValid = true;

  for (const item of items) {
    nextMap[item.name] = item;
    if (item.active) {
      activeCount++;
      if (item.cpu?.usage_percent !== null && item.cpu?.usage_percent !== undefined) {
        cpuSum += item.cpu.usage_percent;
      } else {
        cpuValid = false;
      }
      if (item.memory?.usage_bytes !== null && item.memory?.usage_bytes !== undefined) {
        memSum += item.memory.usage_bytes;
      } else {
        memValid = false;
      }
    }
  }

  const nextCpu = activeCount === 0 ? 0 : cpuValid ? cpuSum : null;
  const nextMem = activeCount === 0 ? 0 : memValid ? memSum : null;

  batch(() => {
    statsMap.set(nextMap);
    cpuHistory.update((arr) => [...arr.slice(1), nextCpu]);
    memoryHistory.update((arr) => [...arr.slice(1), nextMem]);
  });
}

function startSessionPolling(client: NativeClient): void {
  stopSessionPolling();
  const sample = async () => {
    if (pollInFlight || activeClient !== client) return;
    pollInFlight = true;
    try {
      const [listResp, statsResp] = await Promise.all([
        client.call<ContainerSummary[]>("containers.list"),
        client.call<ContainerStats[]>("containers.stats"),
      ]);
      if (activeClient !== client) return;
      batch(() => {
        reconnectingCount.set(0);
        daemonAvailable.set(true);
        containers.set(listResp);
        containersLoaded.set(true);
      });
      pushSample(statsResp);
      const currentDetail = selectedDetail();
      if (currentDetail) {
        const summary = listResp.find((item) => item.name === currentDetail.name);
        if (summary && (summary.active !== currentDetail.active || summary.pid !== currentDetail.pid)) {
          selectedDetail.set({
            ...currentDetail,
            active: summary.active,
            pid: summary.pid,
          });
        }
      }
    } catch {
      if (activeClient === client) {
        reconnectingCount.set(1);
      }
    } finally {
      pollInFlight = false;
    }
  };
  sample().catch(() => {});
  pollTimer = setInterval(() => {
    sample().catch(() => {});
  }, 2000);
}

export async function refreshContainers(): Promise<void> {
  const client = activeClient;
  if (!client) return;
  try {
    const [statusResp, listResp] = await Promise.all([
      client.call<DaemonStatus>("daemon.status"),
      client.call<ContainerSummary[]>("containers.list"),
    ]);
    batch(() => {
      daemonAvailable.set(statusResp.available);
      readOnly.set(statusResp.read_only);
      containers.set(listResp);
      containersLoaded.set(true);
    });
  } catch (err) {
    showNotice(errorMessage(err));
  }
}

export async function loadContainerDetail(name: string): Promise<void> {
  const client = activeClient;
  if (!client) return;
  detailLoading.set(true);
  try {
    const detail = await client.call<ContainerDetail>("containers.info", { name });
    selectedDetail.set(detail);
  } catch (err) {
    showNotice(errorMessage(err));
  } finally {
    detailLoading.set(false);
  }
}

export async function runContainerAction(name: string, action: ContainerAction): Promise<void> {
  const client = activeClient;
  if (!client || !canWrite(name)) return;

  busyContainers.update((list) => [...list, name]);
  clearNotice();
  try {
    await client.call(`containers.${action}`, { name });
    await refreshContainers();
    const current = route();
    if (current.name === "detail" && current.container === name) {
      await loadContainerDetail(name);
    }
  } catch (err) {
    showNotice(errorMessage(err));
  } finally {
    busyContainers.update((list) => list.filter((item) => item !== name));
  }
}

export async function refreshTasks(): Promise<void> {
  const client = activeClient;
  if (!client) return;
  try {
    const list = await client.call<TaskRecord[]>("tasks.list");
    batch(() => {
      tasks.set(list);
      tasksLoaded.set(true);
    });
  } catch (err) {
    showNotice(errorMessage(err));
  }
}

export function upsertTask(task: TaskRecord): void {
  activeTask.set(task);
  tasks.update((list) => {
    const index = list.findIndex((item) => item.id === task.id);
    if (index === -1) {
      return [task, ...list];
    }
    const next = [...list];
    next[index] = task;
    return next;
  });
}

export function loadAndStreamTask(id: string): void {
  stopTaskPolling();
  const client = activeClient;
  if (!client) return;

  const existing = tasks().find((item) => item.id === id) ?? null;
  activeTask.set(existing);

  const fetchTask = async () => {
    if (activeClient !== client) {
      stopTaskPolling();
      return;
    }
    try {
      const task = await client.call<TaskRecord>("tasks.detail", { id });
      upsertTask(task);
      if (task.status !== "running") {
        stopTaskPolling();
        if (task.status === "completed") {
          refreshContainers().catch(() => {});
        }
      }
    } catch (err) {
      stopTaskPolling();
      if (err instanceof ApiError && err.code === "NOT_FOUND") {
        showNotice(tr("taskMissing"));
      } else {
        showNotice(errorMessage(err));
      }
    }
  };

  fetchTask().catch(() => {});
  taskPollTimer = setInterval(() => {
    fetchTask().catch(() => {});
  }, 1000);
}

export async function startBackupOrExport(
  containerName: string,
  kind: "backup" | "export",
  format?: BackupFormat,
): Promise<void> {
  const client = activeClient;
  if (!client || !canWrite(containerName)) return;

  busyContainers.update((list) => [...list, containerName]);
  clearNotice();
  try {
    const task =
      kind === "backup"
        ? await client.call<TaskRecord>("archives.backup", {
            name: containerName,
            format: format ?? "zst",
          })
        : await client.call<TaskRecord>("archives.export", {
            name: containerName,
          });
    upsertTask(task);
    navigateTo({ name: "task", id: task.id });
  } catch (err) {
    showNotice(errorMessage(err));
  } finally {
    busyContainers.update((list) => list.filter((item) => item !== containerName));
  }
}

export async function loadSystemReport(): Promise<void> {
  const client = activeClient;
  if (!client) return;
  systemLoading.set(true);
  try {
    const [statusResp, report] = await Promise.all([
      client.call<DaemonStatus>("daemon.status"),
      client.call<SystemReport>("system.check"),
    ]);
    batch(() => {
      daemonAvailable.set(statusResp.available);
      readOnly.set(statusResp.read_only);
      systemReport.set(report);
    });
  } catch (err) {
    showNotice(errorMessage(err));
  } finally {
    systemLoading.set(false);
  }
}

export async function reloadDaemon(): Promise<void> {
  const client = activeClient;
  if (!client) return;
  try {
    await client.call("daemon.reload", { mode: "auto" });
    await loadSystemReport();
    showNotice(tr("daemonReloaded"), "success");
  } catch (err) {
    showNotice(errorMessage(err));
  }
}

function logParams(source: LogSource): Record<string, unknown> {
  switch (source.kind) {
    case "daemon":
      return { source: "daemon", tail: 250 };
    case "boot":
      return { source: "boot", tail: 250 };
    case "container":
      return { source: "boot", container: source.name, tail: 250 };
  }
}

export async function fetchLogHistory(source: LogSource): Promise<void> {
  const client = activeClient;
  if (!client) return;
  logLoading.set(true);
  try {
    const reply = await client.call<LogsReadReply>("logs.read", logParams(source));
    batch(() => {
      logsAvailable.set(reply.available);
      logLines.set((reply.lines ?? []).slice(-MAX_LOG_LINES));
    });
  } catch (err) {
    showNotice(errorMessage(err));
  } finally {
    logLoading.set(false);
  }
}

export function startLogs(source: LogSource): void {
  stopLogPolling();
  const client = activeClient;
  if (!client) return;

  logSource.set(source);
  logLines.set([]);
  fetchLogHistory(source).catch(() => {});

  if (logFollow()) {
    logPollTimer = setInterval(() => {
      if (activeClient !== client || !logFollow()) {
        stopLogPolling();
        return;
      }
      client
        .call<LogsReadReply>("logs.read", logParams(source))
        .then((reply) => {
          if (activeClient !== client) return;
          batch(() => {
            logsAvailable.set(reply.available);
            logLines.set((reply.lines ?? []).slice(-MAX_LOG_LINES));
          });
        })
        .catch(() => {});
    }, 2000);
  }
}

export function setLogFollowing(follow: boolean): void {
  logFollow.set(follow);
  if (route().name === "logs") {
    startLogs(logSource());
  }
}
