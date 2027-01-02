import { Clipboard, List, Text, View } from "nsh";
import type { LogSource } from "../api/types";
import { tr } from "../i18n";
import {
  containers,
  fetchLogHistory,
  logFollow,
  logLines,
  logLoading,
  logsAvailable,
  logSource,
  setLogFollowing,
  showNotice,
  startLogs,
} from "../state/store";
import { UiButton, UiEmpty, UiNotice, UiTabs } from "../ui/primitives";

function sourceKey(source: LogSource): string {
  return source.kind === "container" ? `container:${source.name}` : source.kind;
}

function parseSourceKey(key: string): LogSource {
  if (key === "daemon") return { kind: "daemon" };
  if (key === "boot") return { kind: "boot" };
  return { kind: "container", name: key.slice("container:".length) };
}

export function LogsPage() {
  const sourceItems = () => {
    const base: { value: string; label: string }[] = [
      { value: "daemon", label: tr("daemon") },
      { value: "boot", label: tr("boot") },
    ];
    for (const item of containers()) {
      base.push({ value: `container:${item.name}`, label: item.name });
    }
    return base;
  };

  return (
    <View class="flex-1 p-4 gap-3">
      <View class="flex-row flex-wrap items-center justify-between gap-2">
        <Text class="text-lg font-bold text-foreground">{tr("logs")}</Text>
        <View class="flex-row flex-wrap items-center gap-2">
          <UiButton
            label={logFollow() ? tr("pause") : tr("follow")}
            variant={logFollow() ? "primary" : "secondary"}
            size="sm"
            onPress={() => setLogFollowing(!logFollow())}
          />
          <UiButton
            label={tr("refresh")}
            variant="outline"
            size="sm"
            icon="refresh"
            onPress={() => {
              if (logFollow()) {
                startLogs(logSource());
              } else {
                fetchLogHistory(logSource()).catch(() => {});
              }
            }}
          />
          <UiButton
            label={tr("copyOutput")}
            variant="outline"
            size="sm"
            disabled={logLines().length === 0}
            onPress={() => {
              const text = logLines()
                .map((line) => line.message)
                .join("\n");
              Clipboard.writeText(text)
                .then(() => showNotice(tr("copied"), "success"))
                .catch(() => {});
            }}
          />
          <UiButton
            label={tr("clear")}
            variant="ghost"
            size="sm"
            disabled={logLines().length === 0}
            onPress={() => logLines.set([])}
          />
        </View>
      </View>

      <UiTabs
        items={sourceItems()}
        value={sourceKey(logSource())}
        onChange={(key) => startLogs(parseSourceKey(key))}
        accessibilityLabel={tr("logs")}
      />

      <If when={!logsAvailable()}>
        <UiNotice message={tr("logsUnavailable")} tone="info" />
      </If>

      <View class="flex-1 overflow-hidden rounded-xl border border-border bg-card">
        <List
          each={logLines()}
          keyExtractor={(item) => item.id}
          estimatedItemSize={22}
          maintainVisibleContentPosition={{ autoscrollToBottomThreshold: 40 }}
          class="flex-1"
          contentClass="p-3 gap-1"
          empty={
            <UiEmpty
              icon="logs"
              title={logLoading() ? tr("loading") : tr("noLogs")}
            />
          }
        >
          {(line) => (
            <Text class="text-xs font-mono text-foreground">{line().message}</Text>
          )}
        </List>
      </View>
    </View>
  );
}
