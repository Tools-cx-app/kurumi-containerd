// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
import { ApiError, mapErrorCode, type DownloadSaved, type SseEvent, type UploadResult } from "./types";

const REQUEST_TIMEOUT_MS = 65_000;
const UPLOAD_CHUNK_BYTES = 512 * 1024;

function bytesToBase64(bytes: Uint8Array): string {
  let binary = "";
  const step = 0x8000;
  for (let i = 0; i < bytes.length; i += step) {
    binary += String.fromCharCode(...bytes.subarray(i, i + step));
  }
  return btoa(binary);
}

interface BridgeResponse {
  status: number;
  body: string;
}

interface BridgeError {
  code?: string;
  message?: string;
}

type BridgeSseMessage =
  | { kind: "event"; event: string; data: string; id?: string | null }
  | { kind: "closed"; code?: string | null };

interface BridgeDownloadProgress {
  downloaded: number;
  total: number | null;
}

interface BridgeDownloadResult {
  filename: string;
  saved_path: string;
  bytes: number;
}

interface DataEnvelope<T> {
  data: T;
}

interface ErrorEnvelope {
  error?: { code?: string; message?: string };
}

export function runningInTauri(): boolean {
  try {
    return isTauri();
  } catch {
    return false;
  }
}

export function normalizeServerUrl(input: string, nativeBridge: boolean): string {
  const trimmed = input.trim().replace(/\/+$/, "");
  if (!trimmed) {
    return nativeBridge ? "http://127.0.0.1:8080" : "";
  }
  if (/^https?:\/\//i.test(trimmed)) {
    return trimmed;
  }
  const scheme =
    !nativeBridge &&
    typeof window !== "undefined" &&
    window.location.protocol === "https:" &&
    trimmed === window.location.host
      ? "https"
      : "http";
  return `${scheme}://${trimmed}`;
}

function parseErrorBody(status: number, body: string): ApiError {
  if (status === 401) {
    return new ApiError("unauthorized", "UNAUTHORIZED");
  }
  try {
    const parsed = JSON.parse(body) as ErrorEnvelope;
    if (parsed.error?.code) {
      return new ApiError(mapErrorCode(parsed.error.code), parsed.error.code);
    }
  } catch {
    // Non-JSON error body
  }
  if (status === 403) return new ApiError("read-only", "READ_ONLY");
  if (status === 404) return new ApiError("missing", "NOT_FOUND");
  if (status === 409) return new ApiError("conflict", "CONFLICT");
  if (status === 413) return new ApiError("too-large", "FILE_TOO_LARGE");
  if (status === 429) return new ApiError("busy", "BUSY");
  if (status === 503) return new ApiError("offline", "DAEMON_UNAVAILABLE");
  if (status === 504) return new ApiError("timeout", "TIMEOUT");
  return new ApiError("failed");
}

function mapBridgeError(err: unknown): ApiError {
  if (err instanceof ApiError) return err;
  if (err && typeof err === "object" && "code" in err) {
    const code = (err as BridgeError).code;
    return new ApiError(mapErrorCode(code), code);
  }
  return new ApiError("network");
}

function nextId(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return crypto.randomUUID();
  }
  return `${Date.now()}-${Math.random().toString(16).slice(2)}`;
}

export class ApiClient {
  readonly baseUrl: string;
  readonly token: string;
  readonly nativeBridge: boolean;

  constructor(token: string, baseUrl: string) {
    this.token = token;
    this.nativeBridge = runningInTauri();
    this.baseUrl = normalizeServerUrl(baseUrl, this.nativeBridge);
  }

  private browserUrl(path: string): string {
    const clean = path.replace(/^\/+/, "");
    if (
      !this.baseUrl ||
      (typeof window !== "undefined" && this.baseUrl === window.location.origin)
    ) {
      return `/api/v1/${clean}`;
    }
    return `${this.baseUrl}/api/v1/${clean}`;
  }

  async json<T>(method: string, path: string, body?: unknown, signal?: AbortSignal): Promise<T> {
    const payload = body === undefined ? undefined : typeof body === "string" ? body : JSON.stringify(body);

    if (this.nativeBridge) {
      let response: BridgeResponse;
      try {
        response = await invoke<BridgeResponse>("api_request", {
          baseUrl: this.baseUrl,
          token: this.token,
          method,
          path,
          body: payload ?? null,
        });
      } catch (err) {
        throw mapBridgeError(err);
      }
      if (response.status < 200 || response.status >= 300) {
        throw parseErrorBody(response.status, response.body);
      }
      if (response.status === 204 || !response.body) {
        return undefined as T;
      }
      try {
        const envelope = JSON.parse(response.body) as DataEnvelope<T>;
        return envelope.data;
      } catch {
        throw new ApiError("invalid");
      }
    }

    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort("timeout"), REQUEST_TIMEOUT_MS);
    const onAbort = () => controller.abort("cancelled");
    signal?.addEventListener("abort", onAbort, { once: true });

    try {
      const headers: Record<string, string> = {
        Authorization: `Bearer ${this.token}`,
      };
      if (payload !== undefined) {
        headers["Content-Type"] = "application/json";
      }
      const response = await fetch(this.browserUrl(path), {
        method,
        headers,
        body: payload,
        redirect: "error",
        signal: controller.signal,
      });
      const text = await response.text();
      if (!response.ok) {
        throw parseErrorBody(response.status, text);
      }
      if (response.status === 204 || !text) {
        return undefined as T;
      }
      try {
        const envelope = JSON.parse(text) as DataEnvelope<T>;
        return envelope.data;
      } catch {
        throw new ApiError("invalid");
      }
    } catch (err) {
      if (err instanceof ApiError) throw err;
      if (controller.signal.aborted) {
        throw new ApiError(controller.signal.reason === "timeout" ? "timeout" : "cancelled");
      }
      throw new ApiError("network");
    } finally {
      clearTimeout(timer);
      signal?.removeEventListener("abort", onAbort);
    }
  }

  get<T>(path: string, signal?: AbortSignal): Promise<T> {
    return this.json<T>("GET", path, undefined, signal);
  }

  post<T>(path: string, body: unknown = {}, signal?: AbortSignal): Promise<T> {
    return this.json<T>("POST", path, body, signal);
  }

  put<T>(path: string, body: unknown, signal?: AbortSignal): Promise<T> {
    return this.json<T>("PUT", path, body, signal);
  }

  delete<T = void>(path: string, body?: unknown, signal?: AbortSignal): Promise<T> {
    return this.json<T>("DELETE", path, body, signal);
  }

  async streamSse(
    options: {
      method?: "GET" | "POST";
      path: string;
      body?: unknown;
      lastEventId?: string;
      signal: AbortSignal;
      onEvent: (event: SseEvent) => Promise<void> | void;
    },
  ): Promise<void> {
    const method = options.method ?? "GET";
    const payload =
      options.body === undefined
        ? undefined
        : typeof options.body === "string"
          ? options.body
          : JSON.stringify(options.body);

    if (this.nativeBridge) {
      await this.streamSseNative(method, options.path, payload, options.lastEventId, options.signal, options.onEvent);
      return;
    }

    await this.streamSseBrowser(method, options.path, payload, options.lastEventId, options.signal, options.onEvent);
  }

  private async streamSseNative(
    method: string,
    path: string,
    payload: string | undefined,
    lastEventId: string | undefined,
    signal: AbortSignal,
    onEvent: (event: SseEvent) => Promise<void> | void,
  ): Promise<void> {
    if (signal.aborted) {
      throw new ApiError("cancelled");
    }
    const id = nextId();
    const queue: BridgeSseMessage[] = [];
    let wake: (() => void) | null = null;

    const channel = new Channel<BridgeSseMessage>();
    channel.onmessage = (msg) => {
      queue.push(msg);
      wake?.();
      wake = null;
    };

    const closeStream = () => {
      void invoke("api_sse_close", { id }).catch(() => undefined);
    };
    signal.addEventListener("abort", closeStream, { once: true });

    try {
      let openResponse: BridgeResponse;
      try {
        openResponse = await invoke<BridgeResponse>("api_sse_open", {
          id,
          baseUrl: this.baseUrl,
          token: this.token,
          method,
          path,
          body: payload ?? null,
          lastEventId: lastEventId ?? null,
          onEvent: channel,
        });
      } catch (err) {
        throw mapBridgeError(err);
      }

      if (openResponse.status < 200 || openResponse.status >= 300) {
        throw parseErrorBody(openResponse.status, openResponse.body);
      }

      while (true) {
        if (queue.length === 0) {
          await new Promise<void>((resolve) => {
            wake = resolve;
          });
        }
        while (queue.length > 0) {
          const msg = queue.shift()!;
          if (msg.kind === "closed") {
            if (signal.aborted || msg.code === "CANCELLED") {
              throw new ApiError("cancelled");
            }
            if (msg.code) {
              throw new ApiError(mapErrorCode(msg.code), msg.code);
            }
            return;
          }
          await onEvent({
            event: msg.event,
            data: msg.data,
            id: msg.id ?? undefined,
          });
          if (signal.aborted) {
            throw new ApiError("cancelled");
          }
        }
      }
    } finally {
      signal.removeEventListener("abort", closeStream);
      closeStream();
    }
  }

  private async streamSseBrowser(
    method: string,
    path: string,
    payload: string | undefined,
    lastEventId: string | undefined,
    signal: AbortSignal,
    onEvent: (event: SseEvent) => Promise<void> | void,
  ): Promise<void> {
    if (signal.aborted) {
      throw new ApiError("cancelled");
    }
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort("timeout"), REQUEST_TIMEOUT_MS);
    const onAbort = () => controller.abort("cancelled");
    signal.addEventListener("abort", onAbort, { once: true });

    try {
      const headers: Record<string, string> = {
        Authorization: `Bearer ${this.token}`,
      };
      if (lastEventId) {
        headers["Last-Event-ID"] = lastEventId;
      }
      if (payload !== undefined) {
        headers["Content-Type"] = "application/json";
      }
      const response = await fetch(this.browserUrl(path), {
        method,
        headers,
        body: payload,
        redirect: "error",
        signal: controller.signal,
      });
      clearTimeout(timer);

      if (!response.ok) {
        const text = await response.text();
        throw parseErrorBody(response.status, text);
      }
      if (!response.body) {
        throw new ApiError("invalid");
      }

      const reader = response.body.getReader();
      const decoder = new TextDecoder("utf-8");
      let buffer = "";
      let eventType: string | null = null;
      let dataLines: string[] = [];
      let lastId: string | undefined;

      const dispatchLine = async (line: string) => {
        if (line === "") {
          if (dataLines.length > 0) {
            const event: SseEvent = {
              event: eventType ?? "message",
              data: dataLines.join("\n"),
              id: lastId,
            };
            eventType = null;
            dataLines = [];
            await onEvent(event);
          } else {
            eventType = null;
          }
          return;
        }
        if (line.startsWith(":")) return;
        const colon = line.indexOf(":");
        let field = line;
        let value = "";
        if (colon !== -1) {
          field = line.slice(0, colon);
          value = line.slice(colon + 1);
          if (value.startsWith(" ")) value = value.slice(1);
        }
        if (field === "event") {
          eventType = value;
        } else if (field === "data") {
          dataLines.push(value);
        } else if (field === "id" && !value.includes("\0")) {
          lastId = value;
        }
      };

      while (true) {
        const { done, value } = await reader.read();
        if (done) break;
        buffer += decoder.decode(value, { stream: true });
        let start = 0;
        for (let i = 0; i < buffer.length; i++) {
          const ch = buffer[i];
          if (ch === "\r" || ch === "\n") {
            const line = buffer.slice(start, i);
            if (ch === "\r" && buffer[i + 1] === "\n") {
              i++;
            } else if (ch === "\r" && i === buffer.length - 1) {
              // Wait for next chunk in case \r\n splits across chunks.
              break;
            }
            start = i + 1;
            await dispatchLine(line);
            if (signal.aborted) {
              throw new ApiError("cancelled");
            }
          }
        }
        buffer = buffer.slice(start);
      }
    } catch (err) {
      if (err instanceof ApiError) throw err;
      if (controller.signal.aborted) {
        throw new ApiError(controller.signal.reason === "timeout" ? "timeout" : "cancelled");
      }
      throw new ApiError("network");
    } finally {
      clearTimeout(timer);
      signal.removeEventListener("abort", onAbort);
      controller.abort("cancelled");
    }
  }

  async uploadFile(
    file: File,
    onProgress: (percent: number) => void,
    signal: AbortSignal,
  ): Promise<UploadResult> {
    if (this.nativeBridge) {
      return this.uploadFileNative(file, onProgress, signal);
    }
    return this.uploadFileBrowser(file, onProgress, signal);
  }

  private async uploadFileNative(
    file: File,
    onProgress: (percent: number) => void,
    signal: AbortSignal,
  ): Promise<UploadResult> {
    if (signal.aborted) {
      throw new ApiError("cancelled");
    }
    let uploadId: string;
    try {
      uploadId = await invoke<string>("api_upload_start", {
        baseUrl: this.baseUrl,
        token: this.token,
        contentLength: file.size,
      });
    } catch (err) {
      throw mapBridgeError(err);
    }

    const cancelUpload = () => {
      void invoke("api_upload_cancel", { uploadId }).catch(() => undefined);
    };
    signal.addEventListener("abort", cancelUpload, { once: true });

    try {
      let sent = 0;
      const total = file.size;
      while (sent < total) {
        if (signal.aborted) {
          throw new ApiError("cancelled");
        }
        const slice = file.slice(sent, Math.min(sent + UPLOAD_CHUNK_BYTES, total));
        const buffer = await slice.arrayBuffer();
        await invoke("api_upload_chunk", {
          uploadId,
          dataBase64: bytesToBase64(new Uint8Array(buffer)),
        });
        sent += buffer.byteLength;
        if (total > 0) {
          onProgress(Math.min(100, Math.floor((sent / total) * 100)));
        }
      }
      const response = await invoke<BridgeResponse>("api_upload_finish", { uploadId });
      if (response.status !== 201) {
        throw parseErrorBody(response.status, response.body);
      }
      const parsed = JSON.parse(response.body) as DataEnvelope<UploadResult>;
      if (!parsed.data?.file_id) {
        throw new ApiError("invalid");
      }
      return parsed.data;
    } catch (err) {
      cancelUpload();
      throw mapBridgeError(err);
    } finally {
      signal.removeEventListener("abort", cancelUpload);
    }
  }

  private uploadFileBrowser(
    file: File,
    onProgress: (percent: number) => void,
    signal: AbortSignal,
  ): Promise<UploadResult> {
    return new Promise((resolve, reject) => {
      if (signal.aborted) {
        reject(new ApiError("cancelled"));
        return;
      }
      const xhr = new XMLHttpRequest();
      xhr.open("POST", this.browserUrl("files"));
      xhr.setRequestHeader("Authorization", `Bearer ${this.token}`);
      xhr.responseType = "json";
      xhr.timeout = 3_600_000;
      xhr.upload.onprogress = (event) => {
        if (event.lengthComputable && event.total > 0) {
          onProgress(Math.min(100, Math.floor((event.loaded / event.total) * 100)));
        }
      };
      const onAbort = () => xhr.abort();
      const cleanup = () => signal.removeEventListener("abort", onAbort);
      xhr.onload = () => {
        cleanup();
        const body = xhr.response as (DataEnvelope<UploadResult> & ErrorEnvelope) | null;
        if (xhr.status === 201 && body?.data?.file_id) {
          resolve(body.data);
        } else if (xhr.status === 401) {
          reject(new ApiError("unauthorized", "UNAUTHORIZED"));
        } else {
          reject(new ApiError(mapErrorCode(body?.error?.code), body?.error?.code));
        }
      };
      xhr.onerror = () => {
        cleanup();
        reject(new ApiError("network"));
      };
      xhr.ontimeout = () => {
        cleanup();
        reject(new ApiError("timeout"));
      };
      xhr.onabort = () => {
        cleanup();
        reject(new ApiError("cancelled"));
      };
      signal.addEventListener("abort", onAbort, { once: true });
      xhr.send(file);
    });
  }

  async downloadFile(
    fileId: string,
    containerName: string,
    onProgress: (downloaded: number, total: number | null) => void,
    signal: AbortSignal,
  ): Promise<DownloadSaved> {
    if (this.nativeBridge) {
      return this.downloadFileNative(fileId, containerName, onProgress, signal);
    }
    return this.downloadFileBrowser(fileId, containerName, onProgress, signal);
  }

  private async downloadFileNative(
    fileId: string,
    containerName: string,
    onProgress: (downloaded: number, total: number | null) => void,
    signal: AbortSignal,
  ): Promise<DownloadSaved> {
    const downloadId = nextId();
    const channel = new Channel<BridgeDownloadProgress>();
    channel.onmessage = (progress) => {
      onProgress(progress.downloaded, progress.total);
    };
    const cancelDownload = () => {
      void invoke("api_download_cancel", { downloadId }).catch(() => undefined);
    };
    signal.addEventListener("abort", cancelDownload, { once: true });
    try {
      const result = await invoke<BridgeDownloadResult>("api_download_save", {
        downloadId,
        baseUrl: this.baseUrl,
        token: this.token,
        fileId,
        containerName,
        onProgress: channel,
      });
      return {
        filename: result.filename,
        savedPath: result.saved_path,
        bytes: result.bytes,
      };
    } catch (err) {
      const mapped = mapBridgeError(err);
      if (mapped.code === "missing") {
        throw new ApiError("expired", "NOT_FOUND");
      }
      throw mapped;
    } finally {
      signal.removeEventListener("abort", cancelDownload);
    }
  }

  private async downloadFileBrowser(
    fileId: string,
    containerName: string,
    onProgress: (downloaded: number, total: number | null) => void,
    signal: AbortSignal,
  ): Promise<DownloadSaved> {
    let response: Response;
    try {
      response = await fetch(this.browserUrl(`files/${encodeURIComponent(fileId)}`), {
        method: "GET",
        headers: { Authorization: `Bearer ${this.token}` },
        redirect: "error",
        signal,
      });
    } catch {
      throw new ApiError(signal.aborted ? "cancelled" : "network");
    }
    if (!response.ok) {
      const text = await response.text().catch(() => "");
      const parsed = parseErrorBody(response.status, text);
      if (parsed.code === "missing") {
        throw new ApiError("expired", "NOT_FOUND");
      }
      throw parsed;
    }
    const disposition = response.headers.get("Content-Disposition") ?? "";
    const rawExt = disposition.replace(/"+$/, "").split(".").pop() ?? "";
    const ext = ["zst", "xz", "tar", "zip", "kurumidroid"].includes(rawExt) ? rawExt : "archive";
    const filename = `${containerName}.${ext}`;
    const totalHeader = response.headers.get("Content-Length");
    const total = totalHeader ? Number(totalHeader) : null;

    type SaveFilePicker = (opts: { suggestedName: string }) => Promise<{
      createWritable: () => Promise<WritableStream>;
    }>;
    const picker = (window as unknown as { showSaveFilePicker?: SaveFilePicker }).showSaveFilePicker;
    if (picker && response.body) {
      try {
        const handle = await picker({ suggestedName: filename });
        const writable = await handle.createWritable();
        let downloaded = 0;
        const meter = new TransformStream<Uint8Array, Uint8Array>({
          transform(chunk, controller) {
            downloaded += chunk.byteLength;
            onProgress(downloaded, total);
            controller.enqueue(chunk);
          },
        });
        await response.body.pipeThrough(meter).pipeTo(writable, { signal });
        return { filename, bytes: downloaded };
      } catch (err) {
        if (signal.aborted || (err instanceof DOMException && err.name === "AbortError")) {
          throw new ApiError("cancelled");
        }
        throw new ApiError("failed");
      }
    }

    if (!response.body) {
      const blob = await response.blob();
      triggerBlobDownload(blob, filename);
      return { filename, bytes: blob.size };
    }

    const reader = response.body.getReader();
    const parts: BlobPart[] = [];
    let downloaded = 0;
    try {
      while (true) {
        const { done, value } = await reader.read();
        if (done) break;
        const copy = new Uint8Array(value.byteLength);
        copy.set(value);
        parts.push(copy.buffer);
        downloaded += copy.byteLength;
        onProgress(downloaded, total);
      }
    } catch {
      throw new ApiError(signal.aborted ? "cancelled" : "network");
    }
    const blob = new Blob(parts, { type: "application/octet-stream" });
    triggerBlobDownload(blob, filename);
    return { filename, bytes: downloaded };
  }
}

function triggerBlobDownload(blob: Blob, filename: string) {
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = filename;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
}
