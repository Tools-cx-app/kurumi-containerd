// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

import type { MessageKey } from "../i18n";

export type ServiceManager = "servicectl" | "openrc" | "systemd";

export type ContainerAction = "start" | "stop" | "restart";

export type LogSource =
  | { kind: "daemon" }
  | { kind: "boot" }
  | { kind: "container"; name: string };

export type Page =
  | { kind: "overview" }
  | { kind: "containers" }
  | { kind: "detail"; name: string }
  | { kind: "config"; name: string | null }
  | { kind: "services"; name: string; manager: ServiceManager }
  | { kind: "logs"; source: LogSource }
  | { kind: "migration" }
  | { kind: "tasks" }
  | { kind: "task"; id: string }
  | { kind: "system" };

export interface HealthInfo {
  status: string;
}

export interface VersionInfo {
  version: string;
}

export interface DaemonStatus {
  available: boolean;
  read_only: boolean;
}

export interface Container {
  name: string;
  active: boolean;
  pid: number | null;
  uuid?: string | null;
  isolation?: string | null;
  init_system?: string | null;
  processes?: number | null;
  uptime_seconds?: number | null;
  generation?: number | null;
}

export interface Usage {
  usage_bytes: number | null;
  limit_bytes: number | null;
  usage_percent?: number | null;
}

export interface CpuMetrics {
  usage_percent: number | null;
  usage_usec?: number | null;
  quota_usec?: number | null;
  period_usec?: number | null;
}

export interface PidsMetrics {
  current: number | null;
  limit: number | null;
}

export interface IoMetrics {
  read_bytes: number | null;
  write_bytes: number | null;
}

export interface Metrics {
  name: string;
  active: boolean;
  uptime_seconds: number | null;
  cpu: CpuMetrics;
  memory: Usage;
  swap: Usage;
  pids: PidsMetrics;
  io: IoMetrics;
}

export interface Capability {
  name: string;
  available: boolean;
  detail: string;
}

export interface HostReport {
  host: string;
  required_namespaces_available: boolean;
  capabilities: Capability[];
}

export interface RunningState {
  pid: number;
  generation: number;
  started_at_unix?: number;
}

export interface ContainerChange {
  name: string;
  state?: RunningState | null;
}

export interface LogLine {
  id: string;
  message: string;
}

export interface TaskRecord {
  id: string;
  container: string;
  operation: string;
  status: string;
  phase: string;
  progress: number | null;
  file_id: string | null;
  error: string | null;
}

export interface ConfigValidation {
  valid: boolean;
  name?: string;
  error?: string | null;
}

export interface ServiceUnit {
  unit: string;
  runtime_state: string;
  enabled_state: string;
  description?: string | null;
}

export interface ServiceReply {
  status: number;
  output: string;
  units?: ServiceUnit[];
}

export interface ServicectlSummary {
  runtime_state?: string | null;
  aggregate_health?: string | null;
  enabled_state?: string | null;
  main_pid?: number | null;
}

export interface UploadResult {
  file_id: string;
  size_bytes: number;
}

export interface ImportManifest {
  name: string;
  version: number | string;
  rootfs_sha256: string;
  external_paths: string[];
}

export interface SseEvent {
  event: string;
  data: string;
  id?: string;
}

export interface DownloadSaved {
  filename: string;
  savedPath?: string;
  bytes?: number;
}

export class ApiError extends Error {
  readonly code: MessageKey;
  readonly rawCode?: string;

  constructor(code: MessageKey, rawCode?: string) {
    super(code);
    this.name = "ApiError";
    this.code = code;
    this.rawCode = rawCode;
  }
}

export function mapErrorCode(code: string | undefined): MessageKey {
  switch (code) {
    case "UNAUTHORIZED":
      return "unauthorized";
    case "READ_ONLY":
      return "read-only";
    case "FOREGROUND_REQUIRED":
      return "foreground";
    case "CONFLICT":
      return "conflict";
    case "TIMEOUT":
      return "timeout";
    case "DAEMON_UNAVAILABLE":
      return "offline";
    case "NOT_FOUND":
    case "CONTAINER_NOT_FOUND":
      return "missing";
    case "BUSY":
      return "busy";
    case "CANCELLED":
      return "cancelled";
    case "NETWORK":
      return "network";
    case "BAD_REQUEST":
      return "bad-request";
    case "INVALID_SERVICE_LIST":
      return "invalid-service-list";
    case "FILE_TOO_LARGE":
      return "too-large";
    default:
      return "failed";
  }
}

export function inferServiceManager(container: Container): ServiceManager {
  if (container.isolation === "shared-pid-ipc") {
    return "servicectl";
  }
  if (container.init_system === "openrc" || container.init_system === "busybox") {
    return "openrc";
  }
  if (container.init_system === "systemd") {
    return "systemd";
  }
  return "servicectl";
}

export function logSourcePath(source: LogSource): string {
  switch (source.kind) {
    case "daemon":
      return "logs/daemon";
    case "boot":
      return "logs/boot";
    case "container":
      return `logs/${encodeURIComponent(source.name)}/boot`;
  }
}

export function validContainerName(name: string): boolean {
  return (
    name.length >= 1 &&
    name.length <= 128 &&
    name !== "." &&
    name !== ".." &&
    /^[A-Za-z0-9._-]+$/.test(name)
  );
}

export function formatBytes(value: number | null | undefined): string {
  if (value == null || !Number.isFinite(value)) return "—";
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let num = value;
  for (const unit of units) {
    if (num < 1024 || unit === "TiB") {
      return `${num.toFixed(1)} ${unit}`;
    }
    num /= 1024;
  }
  return `${num.toFixed(1)} TiB`;
}

export function formatPercent(value: number | null | undefined): string {
  if (value == null || !Number.isFinite(value)) return "—";
  return `${value.toFixed(1)}%`;
}

export function formatUptime(seconds: number | null | undefined): string {
  if (seconds == null || !Number.isFinite(seconds)) return "—";
  const h = Math.floor(seconds / 3600);
  const m = Math.floor((seconds % 3600) / 60);
  const s = Math.floor(seconds % 60);
  return `${String(h).padStart(2, "0")}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}
