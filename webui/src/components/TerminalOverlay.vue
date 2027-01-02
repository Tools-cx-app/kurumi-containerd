<!-- Copyright (C) 2026 Tools-cx-app -->
<!-- SPDX-License-Identifier: GPL-v3-only -->

<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue";
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { MiuixButton } from "miuix-vue";
import { ApiError, mapErrorCode } from "../api/types";
import { closeTerminal, getApiClient, reportError } from "../store/session";
import { t } from "../i18n";

const props = defineProps<{
  name: string;
}>();

const screenRef = ref<HTMLDivElement | null>(null);
const containerStyle = ref<Record<string, string>>({});
const statusNote = ref("");
const exited = ref(false);

type TerminalPayload =
  | { write: number[] }
  | { resize: { rows: number; columns: number } };

const QUICK_KEYS: Array<[string, string]> = [
  ["Esc", "\x1b"],
  ["Tab", "\t"],
  ["Ctrl+C", "\x03"],
  ["Ctrl+D", "\x04"],
  ["←", "\x1b[D"],
  ["↑", "\x1b[A"],
  ["↓", "\x1b[B"],
  ["→", "\x1b[C"],
];

let term: Terminal | null = null;
let fitAddon: FitAddon | null = null;
let resizeObserver: ResizeObserver | null = null;
let abortController: AbortController | null = null;
let sessionId: string | null = null;
let queue: TerminalPayload[] = [];
let wakeInput: (() => void) | null = null;
let flushing = false;
const encoder = new TextEncoder();

function syncViewport() {
  const vp = window.visualViewport;
  if (!vp) {
    containerStyle.value = {};
    return;
  }
  containerStyle.value = {
    height: `${vp.height}px`,
    top: `${vp.offsetTop}px`,
    bottom: "auto",
  };
  fitAddon?.fit();
}

function enqueue(message: TerminalPayload) {
  if (exited.value || abortController?.signal.aborted) return;
  const last = queue[queue.length - 1];
  if (last && "resize" in last && "resize" in message) {
    last.resize = message.resize;
    return;
  }
  if (
    last &&
    "write" in last &&
    "write" in message &&
    last.write.length + message.write.length <= 8192
  ) {
    last.write.push(...message.write);
    return;
  }
  if (queue.length >= 128) {
    reportError(new ApiError("busy"));
    handleClose();
    return;
  }
  queue.push(message);
  wakeInput?.();
  wakeInput = null;
}

function sendBytes(bytes: Uint8Array) {
  for (let offset = 0; offset < bytes.length; offset += 8192) {
    enqueue({ write: Array.from(bytes.subarray(offset, offset + 8192)) });
  }
}

function sendQuickKey(seq: string) {
  sendBytes(encoder.encode(seq));
  term?.focus();
}

async function pumpInput(signal: AbortSignal) {
  const api = getApiClient();
  if (!api || !sessionId || flushing) return;
  flushing = true;
  const path = `terminals/${encodeURIComponent(sessionId)}`;
  try {
    while (!signal.aborted && !exited.value) {
      if (queue.length === 0) {
        await new Promise<void>((resolve) => {
          wakeInput = resolve;
          signal.addEventListener("abort", () => resolve(), { once: true });
        });
        if (signal.aborted || exited.value) break;
      }
      const next = queue.shift();
      if (!next) continue;
      await api.post<boolean>(path, next, signal);
    }
  } catch (err) {
    if (!signal.aborted && !exited.value) {
      reportError(err);
      handleClose();
    }
  } finally {
    flushing = false;
  }
}

function handleClose() {
  const id = sessionId;
  sessionId = null;
  abortController?.abort("closed");
  const api = getApiClient();
  if (id && api) {
    void api.delete(`terminals/${encodeURIComponent(id)}`).catch(() => undefined);
  }
  closeTerminal();
}

onMounted(async () => {
  const api = getApiClient();
  if (!api || !screenRef.value) {
    closeTerminal();
    return;
  }

  abortController = new AbortController();
  const signal = abortController.signal;

  term = new Terminal({
    cursorBlink: true,
    scrollback: 3000,
    fontSize: 14,
    fontFamily: 'ui-monospace, "Fira Mono", Menlo, Consolas, monospace',
    theme: {
      background: "#0d1117",
      foreground: "#e6edf3",
      cursor: "#34d399",
    },
  });
  fitAddon = new FitAddon();
  term.loadAddon(fitAddon);
  term.open(screenRef.value);
  syncViewport();
  fitAddon.fit();
  term.focus();

  term.onData((data) => sendBytes(encoder.encode(data)));
  term.onBinary((data) => {
    const bytes = new Uint8Array(data.length);
    for (let i = 0; i < data.length; i++) {
      bytes[i] = data.charCodeAt(i) & 0xff;
    }
    sendBytes(bytes);
  });
  term.onResize(({ rows, cols }) => {
    if (rows >= 1 && cols >= 2) {
      enqueue({ resize: { rows, columns: cols } });
    }
  });

  resizeObserver = new ResizeObserver(() => fitAddon?.fit());
  resizeObserver.observe(screenRef.value);
  window.visualViewport?.addEventListener("resize", syncViewport);
  window.visualViewport?.addEventListener("scroll", syncViewport);

  let buffered = 0;
  try {
    const rows = Math.max(1, Math.min(512, term.rows || 24));
    const columns = Math.max(2, Math.min(1024, term.cols || 80));
    await api.streamSse({
      method: "POST",
      path: `containers/${encodeURIComponent(props.name)}/terminal`,
      body: { rows, columns },
      signal,
      onEvent: async (event) => {
        if (event.event === "open") {
          sessionId = JSON.parse(event.data) as string;
          void pumpInput(signal);
        } else if (event.event === "output") {
          const bytes = new Uint8Array(JSON.parse(event.data) as number[]);
          buffered += bytes.length;
          if (buffered < 65536) {
            term?.write(bytes);
          } else {
            await new Promise<void>((resolve) => {
              if (!term) {
                resolve();
                return;
              }
              term.write(bytes, resolve);
            });
            buffered = 0;
          }
        } else if (event.event === "exit") {
          const code = JSON.parse(event.data) as number | null;
          exited.value = true;
          sessionId = null;
          statusNote.value =
            code == null ? t("disconnected") : `${t("exit-code")} ${code}`;
          if (term) {
            term.options.disableStdin = true;
          }
        } else if (event.event === "error") {
          const parsed = JSON.parse(event.data) as { code?: string };
          throw new ApiError(mapErrorCode(parsed.code), parsed.code);
        }
      },
    });
    if (!exited.value && !signal.aborted) {
      exited.value = true;
      statusNote.value = t("disconnected");
    }
  } catch (err) {
    if (!signal.aborted) {
      reportError(err);
      handleClose();
    }
  }
});

onBeforeUnmount(() => {
  window.visualViewport?.removeEventListener("resize", syncViewport);
  window.visualViewport?.removeEventListener("scroll", syncViewport);
  resizeObserver?.disconnect();
  resizeObserver = null;
  const id = sessionId;
  sessionId = null;
  abortController?.abort("unmount");
  const api = getApiClient();
  if (id && api) {
    void api.delete(`terminals/${encodeURIComponent(id)}`).catch(() => undefined);
  }
  term?.dispose();
  term = null;
  fitAddon = null;
  queue = [];
  wakeInput?.();
  wakeInput = null;
});
</script>

<template>
  <div class="kd-terminal-backdrop" :style="containerStyle" role="dialog" :aria-label="name">
    <div class="kd-terminal-header">
      <div class="kd-terminal-title">
        {{ name }}<template v-if="statusNote"> · {{ statusNote }}</template>
      </div>
      <MiuixButton type="default" @click="handleClose">
        {{ t("close") }}
      </MiuixButton>
    </div>
    <div ref="screenRef" class="kd-terminal-screen" />
    <div v-if="!exited" class="kd-terminal-keys">
      <button
        v-for="[label, seq] in QUICK_KEYS"
        :key="label"
        type="button"
        class="kd-terminal-key"
        @click="sendQuickKey(seq)"
      >
        {{ label }}
      </button>
    </div>
  </div>
</template>
