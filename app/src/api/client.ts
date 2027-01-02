import { DaemonBridge } from "kurumidroid/native";
import type { MessageKey } from "../i18n";
import {
  ApiError,
  type BridgeHandshake,
  type PlatformBridgeInfo,
  type TerminalBridgeEvent,
} from "./types";

const BASE64_TABLE = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

export function bytesToBase64(bytes: Uint8Array): string {
  let out = "";
  for (let i = 0; i < bytes.length; i += 3) {
    const b0 = bytes[i];
    const has1 = i + 1 < bytes.length;
    const has2 = i + 2 < bytes.length;
    const b1 = has1 ? bytes[i + 1] : 0;
    const b2 = has2 ? bytes[i + 2] : 0;
    const combined = (b0 << 16) | (b1 << 8) | b2;
    out += BASE64_TABLE[(combined >> 18) & 0x3f];
    out += BASE64_TABLE[(combined >> 12) & 0x3f];
    out += has1 ? BASE64_TABLE[(combined >> 6) & 0x3f] : "=";
    out += has2 ? BASE64_TABLE[combined & 0x3f] : "=";
  }
  return out;
}

export function base64ToBytes(input: string): Uint8Array {
  const clean = input.replace(/\s+/g, "");
  if (clean.length === 0 || clean.length % 4 !== 0) {
    return new Uint8Array(0);
  }
  const pad = clean.endsWith("==") ? 2 : clean.endsWith("=") ? 1 : 0;
  const out = new Uint8Array((clean.length / 4) * 3 - pad);
  let pos = 0;
  for (let i = 0; i < clean.length; i += 4) {
    const a = BASE64_TABLE.indexOf(clean[i]);
    const b = BASE64_TABLE.indexOf(clean[i + 1]);
    const c = clean[i + 2] === "=" ? 0 : BASE64_TABLE.indexOf(clean[i + 2]);
    const d = clean[i + 3] === "=" ? 0 : BASE64_TABLE.indexOf(clean[i + 3]);
    if (a < 0 || b < 0 || c < 0 || d < 0) {
      break;
    }
    const combined = (a << 18) | (b << 12) | (c << 6) | d;
    out[pos++] = (combined >> 16) & 0xff;
    if (clean[i + 2] !== "=") {
      out[pos++] = (combined >> 8) & 0xff;
    }
    if (clean[i + 3] !== "=") {
      out[pos++] = combined & 0xff;
    }
  }
  return out;
}

function parseBridgeError(error: unknown): ApiError {
  const raw = error instanceof Error ? error.message : String(error ?? "");
  const colon = raw.indexOf(":");
  const code = colon > 0 ? raw.slice(0, colon).trim() : "BRIDGE_ERROR";
  const detail = colon > 0 ? raw.slice(colon + 1).trim() : raw;
  const lower = raw.toLowerCase();

  let key: MessageKey = "failed";
  if (code === "ROOT_DENIED") {
    key = "unauthorized";
  } else if (code === "BINARY_NOT_FOUND") {
    key = "binaryNotFound";
  } else if (code === "BRIDGE_UNSUPPORTED") {
    key = "bridgeUnsupported";
  } else if (code === "CONFLICT") {
    key = lower.includes("foreground") ? "foreground" : "conflict";
  } else if (code === "NOT_FOUND") {
    key = "missing";
  } else if (code === "BUSY") {
    key = "busy";
  } else if (code === "TIMEOUT") {
    key = "timeout";
  } else if (code === "BAD_REQUEST") {
    key = "badRequest";
  } else if (code === "NOT_CONNECTED") {
    key = "network";
  } else if (
    lower.includes("root permission") ||
    lower.includes("euid") ||
    lower.includes("permission denied")
  ) {
    key = "unauthorized";
  }
  return new ApiError(code, key, detail || raw);
}

export function readPlatformInfo(): PlatformBridgeInfo {
  try {
    const parsed = JSON.parse(DaemonBridge.platformInfo()) as PlatformBridgeInfo;
    if (parsed && (parsed.transport === "uds" || parsed.transport === "binder")) {
      return parsed;
    }
  } catch {
    // Fallback used only if native info is unavailable.
  }
  return {
    os: "linux",
    transport: "uds",
    endpoint: "/var/kurumidroid/socket.sock",
    uid: 1000,
    euid: 1000,
    is_root: false,
    default_binary: "",
    default_home: "/root",
  };
}

export class NativeClient {
  readonly handshake: BridgeHandshake;

  constructor(handshake: BridgeHandshake) {
    this.handshake = handshake;
  }

  static async connect(binaryPath?: string, homePath?: string): Promise<NativeClient> {
    try {
      const raw = await DaemonBridge.connect(
        binaryPath?.trim() || undefined,
        homePath?.trim() || undefined,
      );
      const handshake = JSON.parse(raw) as BridgeHandshake;
      if (!handshake || handshake.root_verified !== true || handshake.euid !== 0) {
        throw new ApiError("ROOT_DENIED", "unauthorized", "Root permission verification failed");
      }
      return new NativeClient(handshake);
    } catch (error) {
      if (error instanceof ApiError) {
        throw error;
      }
      throw parseBridgeError(error);
    }
  }

  async disconnect(): Promise<void> {
    await DaemonBridge.disconnect().catch(() => {});
  }

  async call<T>(method: string, params?: Record<string, unknown>): Promise<T> {
    try {
      const raw = await DaemonBridge.call(method, JSON.stringify(params ?? {}));
      return JSON.parse(raw) as T;
    } catch (error) {
      throw parseBridgeError(error);
    }
  }

  async pollTerminalEvents(waitMs = 120): Promise<TerminalBridgeEvent[]> {
    try {
      const raw = await DaemonBridge.pollTerminalEvents(waitMs);
      const parsed = JSON.parse(raw);
      return Array.isArray(parsed) ? (parsed as TerminalBridgeEvent[]) : [];
    } catch {
      return [];
    }
  }

  async stageArchiveFile(fileName: string, bytes: Uint8Array): Promise<string> {
    try {
      return await DaemonBridge.stageTempFile(fileName, bytesToBase64(bytes));
    } catch (error) {
      throw parseBridgeError(error);
    }
  }

  async readArchiveFile(path: string): Promise<Uint8Array> {
    try {
      const b64 = await DaemonBridge.readFileBase64(path);
      return base64ToBytes(b64);
    } catch (error) {
      throw parseBridgeError(error);
    }
  }
}
