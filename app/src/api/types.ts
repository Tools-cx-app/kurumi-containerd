import type { MessageKey } from "../i18n";

export type ServiceManager = "servicectl" | "openrc" | "systemd";
export type ContainerAction = "start" | "stop" | "restart";
export type BackupFormat = "zst" | "xz" | "tar" | "zip";
export type AppearanceMode = "system" | "light" | "dark";
export type ThemeStyleMode = "os4" | "os3";
export type TransportKind = "uds" | "binder";

export type LogSource =
  | { kind: "daemon" }
  | { kind: "boot" }
  | { kind: "container"; name: string };

export interface PlatformBridgeInfo {
  os: string;
  transport: TransportKind;
  endpoint: string;
  uid: number;
  euid: number;
  is_root: boolean;
  data_dir?: string;
  bundled_binary?: string | null;
}

export interface DaemonProcessStatus {
  pid: number;
  start_time: number;
  build: string;
  upgrades: number;
}

export interface BridgeHandshake {
  os: string;
  transport: TransportKind;
  endpoint: string;
  euid: number;
  root_verified: boolean;
  version: string;
  daemon_available: boolean;
  daemon_status: DaemonProcessStatus | null;
  home: string;
  elevation: string;
}

export interface DaemonStatus {
  available: boolean;
  read_only: boolean;
  version: string;
  transport: TransportKind;
  endpoint: string;
  euid: number;
  root_verified: boolean;
  status?: DaemonProcessStatus | null;
}

export interface HostCapability {
  name: string;
  available: boolean;
  detail: string;
}

export interface SystemReport {
  host: string;
  required_namespaces_available: boolean;
  capabilities: HostCapability[];
}

export interface ContainerSummary {
  name: string;
  active: boolean;
  pid: number | null;
}

export interface ContainerDetail {
  name: string;
  active: boolean;
  pid: number | null;
  uuid: string | null;
  isolation: string | null;
  init_system: string | null;
  generation: number | null;
  uptime_seconds: number | null;
  memory_kb: number | null;
  processes: number | null;
}

export interface ContainerStats {
  name: string;
  active: boolean;
  uptime_seconds: number | null;
  cpu: {
    usage_percent: number | null;
    usage_usec?: number | null;
    quota_usec?: number | null;
    period_usec?: number | null;
  };
  memory: {
    usage_bytes: number | null;
    limit_bytes: number | null;
    usage_percent?: number | null;
  };
  swap: {
    usage_bytes: number | null;
    limit_bytes: number | null;
  };
  pids: {
    current: number | null;
    limit: number | null;
  };
  io: {
    read_bytes: number | null;
    write_bytes: number | null;
  };
}

export interface LogLine {
  id: string;
  message: string;
}

export interface LogsReadReply {
  available: boolean;
  lines: LogLine[];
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

export interface ServicectlStatusSummary {
  runtime_state?: string | null;
  aggregate_health?: string | null;
  enabled_state?: string | null;
  main_pid?: number | null;
}

export interface TaskRecord {
  id: string;
  container: string;
  operation: string;
  status: "running" | "completed" | "failed" | string;
  phase: string;
  progress: number | null;
  output_path: string | null;
  error: string | null;
}

export interface PackageManifest {
  name: string;
  version: number;
  rootfs_sha256: string;
  external_paths: string[];
}

export interface ConfigMutationReply {
  valid: boolean;
  name?: string;
  error?: string | null;
}

export interface TerminalBridgeEvent {
  event: "terminal.output" | "terminal.exit" | string;
  data: {
    id: string;
    data_b64?: string;
    status?: number | null;
  };
}

export class ApiError extends Error {
  readonly code: string;
  readonly messageKey: MessageKey;

  constructor(code: string, messageKey: MessageKey, rawMessage?: string) {
    super(rawMessage || code);
    this.name = "ApiError";
    this.code = code;
    this.messageKey = messageKey;
  }
}
