import { Scroll, Text, View } from "nsh";
import { tr } from "../i18n";
import {
  apiVersion,
  containers,
  cpuHistory,
  daemonAvailable,
  formatBytes,
  formatPercent,
  memoryHistory,
  navigateTo,
  readOnly,
  reconnectingCount,
  refreshContainers,
  refreshTasks,
  statsMap,
  tasks,
} from "../state/store";
import { Sparkline, UiBadge, UiButton, UiCard, UiEmpty, UiSectionTitle } from "../ui/primitives";

export function OverviewPage() {
  const totalCount = () => containers().length;
  const activeCount = () => containers().filter((c) => c.active).length;
  const stoppedCount = () => totalCount() - activeCount();

  const latestCpu = () => {
    const arr = cpuHistory();
    return arr[arr.length - 1] ?? null;
  };
  const latestMemory = () => {
    const arr = memoryHistory();
    return arr[arr.length - 1] ?? null;
  };
  const recentTasks = () => tasks().slice(0, 4);
  const topContainers = () => containers().slice(0, 6);

  return (
    <Scroll class="flex-1" contentClass="p-4 gap-4 pb-8">
      <View class="flex-row flex-wrap items-center justify-between gap-2">
        <View class="flex-row flex-wrap items-center gap-2">
          <UiBadge
            label={
              reconnectingCount() > 0
                ? tr("reconnecting")
                : daemonAvailable()
                  ? tr("connected")
                  : tr("offline")
            }
            tone={
              reconnectingCount() > 0
                ? "warning"
                : daemonAvailable()
                  ? "success"
                  : "danger"
            }
          />
          <If when={readOnly()}>
            <UiBadge label={tr("readOnly")} tone="info" />
          </If>
          <If when={apiVersion()}>
            <UiBadge label={`v${apiVersion()}`} tone="neutral" />
          </If>
        </View>
        <UiButton
          label={tr("refresh")}
          variant="outline"
          size="sm"
          icon="refresh"
          onPress={() => {
            refreshContainers().catch(() => {});
            refreshTasks().catch(() => {});
          }}
        />
      </View>

      <View class="flex-row flex-wrap gap-3">
        <UiCard class="flex-1 min-w-[100px] gap-1">
          <Text class="text-xs font-medium text-muted-foreground">{tr("totalContainers")}</Text>
          <Text class="text-2xl font-bold text-foreground">{String(totalCount())}</Text>
        </UiCard>
        <UiCard class="flex-1 min-w-[100px] gap-1">
          <Text class="text-xs font-medium text-muted-foreground">{tr("activeContainers")}</Text>
          <Text class="text-2xl font-bold text-chart-1">{String(activeCount())}</Text>
        </UiCard>
        <UiCard class="flex-1 min-w-[100px] gap-1">
          <Text class="text-xs font-medium text-muted-foreground">{tr("stoppedContainers")}</Text>
          <Text class="text-2xl font-bold text-muted-foreground">{String(stoppedCount())}</Text>
        </UiCard>
      </View>

      <View class="flex-row flex-wrap gap-3">
        <UiCard class="flex-1 min-w-[240px]">
          <View class="flex-row items-center justify-between">
            <Text class="text-xs font-semibold text-muted-foreground">{tr("cpu")}</Text>
            <Text class="text-sm font-bold text-foreground">{formatPercent(latestCpu())}</Text>
          </View>
          <Sparkline values={cpuHistory()} colorToken="chart-1" height={64} />
        </UiCard>

        <UiCard class="flex-1 min-w-[240px]">
          <View class="flex-row items-center justify-between">
            <Text class="text-xs font-semibold text-muted-foreground">{tr("memory")}</Text>
            <Text class="text-sm font-bold text-foreground">{formatBytes(latestMemory())}</Text>
          </View>
          <Sparkline values={memoryHistory()} colorToken="chart-2" height={64} />
        </UiCard>
      </View>

      <UiSectionTitle
        title={tr("containers")}
        right={
          <UiButton
            label={tr("all")}
            variant="ghost"
            size="sm"
            onPress={() => navigateTo({ name: "containers" }, { reset: true })}
          />
        }
      />

      <If
        when={topContainers().length > 0}
        else={<UiEmpty icon="containers" title={tr("empty")} />}
      >
        <View class="gap-2.5">
          <Each of={topContainers()} key={(item) => item.name}>
            {(item) => {
              const metrics = () => statsMap()[item().name];
              return (
                <UiCard onPress={() => navigateTo({ name: "detail", container: item().name })}>
                  <View class="flex-row items-center justify-between gap-2">
                    <Text class="text-base font-semibold text-foreground">{item().name}</Text>
                    <UiBadge
                      label={item().active ? tr("running") : tr("stopped")}
                      tone={item().active ? "success" : "neutral"}
                    />
                  </View>
                  <View class="flex-row flex-wrap items-center gap-4">
                    <Text class="text-xs text-muted-foreground">
                      PID: {item().pid ?? "—"}
                    </Text>
                    <Text class="text-xs text-muted-foreground">
                      {tr("cpu")}: {formatPercent(metrics()?.cpu?.usage_percent)}
                    </Text>
                    <Text class="text-xs text-muted-foreground">
                      {tr("memory")}: {formatBytes(metrics()?.memory?.usage_bytes)}
                    </Text>
                  </View>
                </UiCard>
              );
            }}
          </Each>
        </View>
      </If>

      <UiSectionTitle
        title={tr("recentTasks")}
        right={
          <UiButton
            label={tr("tasks")}
            variant="ghost"
            size="sm"
            onPress={() => navigateTo({ name: "tasks" }, { reset: true })}
          />
        }
      />

      <If
        when={recentTasks().length > 0}
        else={<UiEmpty icon="tasks" title={tr("noTasks")} />}
      >
        <View class="gap-2">
          <Each of={recentTasks()} key={(item) => item.id}>
            {(item) => (
              <UiCard onPress={() => navigateTo({ name: "task", id: item().id })}>
                <View class="flex-row items-center justify-between gap-2">
                  <View class="flex-1 gap-0.5">
                    <Text class="text-sm font-semibold text-foreground">{item().container}</Text>
                    <Text class="text-xs text-muted-foreground">
                      {item().operation} · {item().phase}
                    </Text>
                  </View>
                  <UiBadge
                    label={item().status}
                    tone={
                      item().status === "completed"
                        ? "success"
                        : item().status === "failed"
                          ? "danger"
                          : "info"
                    }
                  />
                </View>
              </UiCard>
            )}
          </Each>
        </View>
      </If>
    </Scroll>
  );
}
