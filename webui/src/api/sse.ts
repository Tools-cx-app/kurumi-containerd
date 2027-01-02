// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

import type { ApiClient } from "./transport";
import { ApiError, mapErrorCode, type SseEvent } from "./types";

export interface WatchOptions {
  path: string;
  signal: AbortSignal;
  getCursor?: () => string | undefined;
  onReconnectingChange: (reconnecting: boolean) => void;
  onEvent: (event: SseEvent) => Promise<boolean | void> | boolean | void;
}

function sleep(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal.aborted) {
      reject(new ApiError("cancelled"));
      return;
    }
    const timer = setTimeout(() => {
      signal.removeEventListener("abort", onAbort);
      resolve();
    }, ms);
    const onAbort = () => {
      clearTimeout(timer);
      reject(new ApiError("cancelled"));
    };
    signal.addEventListener("abort", onAbort, { once: true });
  });
}

export async function watchStream(client: ApiClient, options: WatchOptions): Promise<void> {
  let delay = 1000;
  let retrying = false;

  const setRetrying = (next: boolean) => {
    if (retrying !== next) {
      retrying = next;
      options.onReconnectingChange(next);
    }
  };

  try {
    while (!options.signal.aborted) {
      let finished = false;
      try {
        await client.streamSse({
          method: "GET",
          path: options.path,
          lastEventId: options.getCursor?.(),
          signal: options.signal,
          onEvent: async (event) => {
            delay = 1000;
            setRetrying(false);
            if (event.event === "error") {
              let code: string | undefined;
              try {
                code = (JSON.parse(event.data) as { code?: string }).code;
              } catch {
                // Fall back to generic failure
              }
              throw new ApiError(mapErrorCode(code), code);
            }
            const done = await options.onEvent(event);
            if (done === true) {
              finished = true;
            }
          },
        });
        if (finished) {
          return;
        }
        // Stream ended cleanly before completion; treat as disconnect and reconnect.
        throw new ApiError("network");
      } catch (err) {
        if (options.signal.aborted) {
          return;
        }
        const apiError = err instanceof ApiError ? err : new ApiError("network");
        if (
          apiError.code === "unauthorized" ||
          apiError.code === "missing" ||
          apiError.code === "read-only" ||
          apiError.code === "bad-request" ||
          apiError.code === "cancelled"
        ) {
          throw apiError;
        }
        setRetrying(true);
        await sleep(delay, options.signal);
        delay = Math.min(delay * 2, 30_000);
      }
    }
  } finally {
    setRetrying(false);
  }
}
