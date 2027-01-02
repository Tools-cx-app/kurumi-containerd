import { cleanup, platform, signal, Text, View } from "nsh";
import { Terminal, type TerminalRef } from "nsh/base";
import { base64ToBytes, bytesToBase64 } from "../api/client";
import { tr } from "../i18n";
import { errorMessage, getClient, goBack, showNotice } from "../state/store";
import { UiBadge, UiButton } from "../ui/primitives";

const MAX_WRITE_CHUNK = 4096;

export function TerminalPage(props: { container: string }) {
  const sessionId = signal<string | null>(null);
  const status = signal<"connecting" | "open" | "closed">("connecting");
  const exitCode = signal<number | null>(null);
  const cols = signal<number>(80);
  const rows = signal<number>(24);

  let termRef: TerminalRef | null = null;
  let encoder = new TextEncoder();
  let writeQueue: Promise<void> = Promise.resolve();
  let resizeTimer: number | undefined;
  let started = false;
  let disposed = false;
  let pollGeneration = 0;

  const closeRemoteSession = (id: string | null) => {
    const client = getClient();
    if (client && id) {
      client.call("terminal.close", { id }).catch(() => {});
    }
  };

  const stopSession = () => {
    pollGeneration += 1;
    if (resizeTimer !== undefined) {
      clearTimeout(resizeTimer);
      resizeTimer = undefined;
    }
    const id = sessionId();
    sessionId.set(null);
    closeRemoteSession(id);
  };

  const startSession = () => {
    stopSession();
    const client = getClient();
    if (!client) {
      status.set("closed");
      return;
    }

    started = true;
    status.set("connecting");
    exitCode.set(null);

    const generation = ++pollGeneration;
    const decoder = new TextDecoder("utf-8");

    client
      .call<{ id: string }>("terminal.open", {
        name: props.container,
        rows: Math.max(1, Math.min(512, rows())),
        columns: Math.max(2, Math.min(1024, cols())),
      })
      .then((opened) => {
        if (disposed || generation !== pollGeneration) {
          client.call("terminal.close", { id: opened.id }).catch(() => {});
          return;
        }
        sessionId.set(opened.id);
        status.set("open");
        termRef?.focus();

        const pollLoop = async () => {
          while (!disposed && generation === pollGeneration && sessionId() === opened.id) {
            const events = await client.pollTerminalEvents(120);
            if (disposed || generation !== pollGeneration) {
              return;
            }
            for (const ev of events) {
              if (!ev?.data || ev.data.id !== opened.id) {
                continue;
              }
              if (ev.event === "terminal.output" && ev.data.data_b64) {
                const bytes = base64ToBytes(ev.data.data_b64);
                if (bytes.length > 0) {
                  const text = decoder.decode(bytes, { stream: true });
                  if (text) {
                    termRef?.write(text);
                  }
                }
              } else if (ev.event === "terminal.exit") {
                const rest = decoder.decode();
                if (rest) {
                  termRef?.write(rest);
                }
                exitCode.set(typeof ev.data.status === "number" ? ev.data.status : null);
                status.set("closed");
                sessionId.set(null);
                return;
              }
            }
          }
        };
        pollLoop().catch(() => {
          if (!disposed && generation === pollGeneration) {
            status.set("closed");
            sessionId.set(null);
          }
        });
      })
      .catch((err) => {
        if (disposed || generation !== pollGeneration) return;
        status.set("closed");
        sessionId.set(null);
        showNotice(errorMessage(err));
      });
  };

  const sendInput = (text: string) => {
    const id = sessionId();
    const client = getClient();
    if (!id || !client || !text) return;
    const bytes = encoder.encode(text);
    for (let offset = 0; offset < bytes.length; offset += MAX_WRITE_CHUNK) {
      const slice = bytes.subarray(offset, offset + MAX_WRITE_CHUNK);
      const data_b64 = bytesToBase64(slice);
      writeQueue = writeQueue
        .then(() => client.call("terminal.write", { id, data_b64 }).then(() => {}))
        .catch(() => {});
    }
  };

  const sendResize = (nextCols: number, nextRows: number) => {
    const clampedCols = Math.max(2, Math.min(1024, Math.floor(nextCols)));
    const clampedRows = Math.max(1, Math.min(512, Math.floor(nextRows)));
    cols.set(clampedCols);
    rows.set(clampedRows);

    if (!started) {
      startSession();
      return;
    }

    const id = sessionId();
    const client = getClient();
    if (!id || !client) return;

    if (resizeTimer !== undefined) {
      clearTimeout(resizeTimer);
    }
    resizeTimer = setTimeout(() => {
      client
        .call("terminal.resize", { id, rows: clampedRows, columns: clampedCols })
        .catch(() => {});
    }, 120);
  };

  cleanup(() => {
    disposed = true;
    stopSession();
  });

  const fallbackTimer = setTimeout(() => {
    if (!started && !disposed) {
      startSession();
    }
  }, 150);

  cleanup(() => {
    clearTimeout(fallbackTimer);
  });

  return (
    <View class="flex-1 bg-background p-3 gap-2.5 pb-[env(keyboard-inset-height)]">
      <View class="flex-row flex-wrap items-center justify-between gap-2">
        <View class="flex-row items-center gap-2">
          <Text class="text-base font-bold text-foreground">
            {tr("terminal")} · {props.container}
          </Text>
          <UiBadge
            label={
              status() === "open"
                ? tr("connected")
                : status() === "connecting"
                  ? tr("connecting")
                  : exitCode() !== null
                    ? `${tr("exitCode")} ${exitCode()}`
                    : tr("disconnected")
            }
            tone={
              status() === "open"
                ? "success"
                : status() === "connecting"
                  ? "warning"
                  : "danger"
            }
          />
        </View>
        <View class="flex-row items-center gap-2">
          <If when={status() === "closed"}>
            <UiButton
              label={tr("reconnect")}
              variant="primary"
              size="sm"
              icon="restart"
              onPress={() => {
                termRef?.reset();
                startSession();
              }}
            />
          </If>
          <UiButton
            label={tr("clear")}
            variant="outline"
            size="sm"
            onPress={() => termRef?.reset()}
          />
          <UiButton
            label={tr("close")}
            variant="destructive"
            size="sm"
            icon="close"
            onPress={() => {
              stopSession();
              goBack();
            }}
          />
        </View>
      </View>

      <View class="flex-1 overflow-hidden rounded-xl border border-border bg-card">
        <Terminal
          ref={(node) => {
            termRef = node;
          }}
          accessibilityLabel={`${tr("terminal")} ${props.container}`}
          fontSize={platform.desktop ? 13 : 12}
          lineHeight={platform.desktop ? 18 : 17}
          scrollback={2000}
          cursorBlink
          readOnly={status() === "closed"}
          onData={(e) => sendInput(e.data)}
          onResize={(e) => sendResize(e.cols, e.rows)}
          class="flex-1 bg-card p-2"
        />
      </View>

      <If when={!platform.desktop}>
        <View class="flex-row items-center gap-1.5">
          <UiButton
            label="Esc"
            variant="secondary"
            size="sm"
            onPress={() => {
              termRef?.clearInput();
              sendInput("\x1b");
            }}
          />
          <UiButton
            label="Tab"
            variant="secondary"
            size="sm"
            onPress={() => {
              termRef?.clearInput();
              sendInput("\t");
            }}
          />
          <UiButton
            label="Ctrl+C"
            variant="secondary"
            size="sm"
            onPress={() => {
              termRef?.clearInput();
              sendInput("\x03");
            }}
          />
          <UiButton
            label="Ctrl+D"
            variant="secondary"
            size="sm"
            onPress={() => {
              termRef?.clearInput();
              sendInput("\x04");
            }}
          />
          <UiButton
            label="Ctrl+L"
            variant="secondary"
            size="sm"
            onPress={() => {
              termRef?.clearInput();
              sendInput("\x0c");
            }}
          />
        </View>
      </If>
    </View>
  );
}
