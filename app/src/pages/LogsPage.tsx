import { Clipboard, List, View } from "nsh";
import { Card, IconButton, MiuixText, Tab, TabRow } from "nsh-miuix";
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
import { MiuixBanner, MiuixEmpty, MiuixFixedPage } from "../ui/miuix";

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
    <MiuixFixedPage
      title={tr("logs")}
      primary
      actions={
        <View class="flex-row items-center gap-1">
          <IconButton
            icon={logFollow() ? "PauseCircle" : "Play"}
            accessibilityLabel={logFollow() ? tr("pause") : tr("follow")}
            onPress={() => setLogFollowing(!logFollow())}
          />
          <IconButton
            icon="Refresh"
            accessibilityLabel={tr("refresh")}
            onPress={() => {
              if (logFollow()) {
                startLogs(logSource());
              } else {
                fetchLogHistory(logSource()).catch(() => {});
              }
            }}
          />
          <IconButton
            icon="Copy"
            disabled={logLines().length === 0}
            accessibilityLabel={tr("copyOutput")}
            onPress={() => {
              const text = logLines()
                .map((line) => line.message)
                .join("\n");
              Clipboard.writeText(text)
                .then(() => showNotice(tr("copied"), "success"))
                .catch(() => {});
            }}
          />
          <IconButton
            icon="Cleanup"
            disabled={logLines().length === 0}
            accessibilityLabel={tr("clear")}
            onPress={() => logLines.set([])}
          />
        </View>
      }
    >
      <View class="flex-1 min-h-0 flex-col px-3 py-2.5 gap-2.5">
        <TabRow
          variant="contour"
          scrollable
          value={sourceKey(logSource())}
          accessibilityLabel={tr("logs")}
          onChange={(e) => startLogs(parseSourceKey(e.value))}
        >
          <Each of={sourceItems()} key={(item) => item.value}>
            {(item) => <Tab value={item().value}>{item().label}</Tab>}
          </Each>
        </TabRow>

        <If when={!logsAvailable()}>
          <MiuixBanner message={tr("logsUnavailable")} tone="info" />
        </If>

        <Card class="flex-1 min-h-0 overflow-hidden">
          <List
            each={logLines()}
            keyExtractor={(item) => item.id}
            estimatedItemSize={22}
            maintainVisibleContentPosition={{ autoscrollToBottomThreshold: 40 }}
            class="flex-1"
            contentClass="p-3 gap-1"
            empty={
              <MiuixEmpty
                icon="Log"
                title={logLoading() ? tr("loading") : tr("noLogs")}
              />
            }
          >
            {(line) => (
              <MiuixText textType="footnote1" class="font-mono">
                {line().message}
              </MiuixText>
            )}
          </List>
        </Card>
      </View>
    </MiuixFixedPage>
  );
}
