import { signal, View } from "nsh";
import {
  ArrowPreference,
  Card,
  HorizontalDivider,
  Icon,
  IconButton,
  MiuixText,
  SmallTitle,
} from "nsh-miuix";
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
  transportLabel,
} from "../state/store";
import { MiuixEmpty, MiuixPage, Sparkline, StatusBadge } from "../ui/miuix";

export function OverviewPage() {
  const refreshing = signal(false);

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

  const doRefresh = () => {
    if (refreshing()) return;
    refreshing.set(true);
    Promise.all([refreshContainers(), refreshTasks()])
      .catch(() => {})
      .finally(() => refreshing.set(false));
  };

  return (
    <MiuixPage
      title={tr("overview")}
      subtitle={transportLabel()}
      primary
      pullToRefresh
      refreshing={refreshing()}
      onRefresh={doRefresh}
      actions={
        <IconButton
          icon="Refresh"
          accessibilityLabel={tr("refresh")}
          onPress={doRefresh}
        />
      }
    >
      <View class="flex-row flex-wrap items-center gap-2 px-1">
        <StatusBadge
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
        <StatusBadge label={transportLabel()} tone="info" />
        <If when={readOnly()}>
          <StatusBadge label={tr("readOnly")} tone="warning" />
        </If>
        <If when={apiVersion()}>
          <StatusBadge label={`v${apiVersion()}`} tone="neutral" />
        </If>
      </View>

      <View class="flex-row flex-wrap gap-3">
        <Card padded class="flex-1 min-w-[100px]">
          <View class="gap-1">
            <MiuixText textType="footnote1" tone="muted">
              {tr("totalContainers")}
            </MiuixText>
            <MiuixText textType="title2" weight="bold">
              {String(totalCount())}
            </MiuixText>
          </View>
        </Card>
        <Card padded class="flex-1 min-w-[100px]">
          <View class="gap-1">
            <MiuixText textType="footnote1" tone="muted">
              {tr("activeContainers")}
            </MiuixText>
            <MiuixText textType="title2" weight="bold" class="text-primary">
              {String(activeCount())}
            </MiuixText>
          </View>
        </Card>
        <Card padded class="flex-1 min-w-[100px]">
          <View class="gap-1">
            <MiuixText textType="footnote1" tone="muted">
              {tr("stoppedContainers")}
            </MiuixText>
            <MiuixText textType="title2" weight="bold" tone="muted">
              {String(stoppedCount())}
            </MiuixText>
          </View>
        </Card>
      </View>

      <View class="flex-row flex-wrap gap-3">
        <Card padded class="flex-1 min-w-[240px]">
          <View class="gap-2">
            <View class="flex-row items-center justify-between">
              <MiuixText textType="footnote1" tone="muted" weight="semibold">
                {tr("cpu")}
              </MiuixText>
              <MiuixText textType="headline2" weight="bold">
                {formatPercent(latestCpu())}
              </MiuixText>
            </View>
            <Sparkline values={cpuHistory()} colorToken="primary" height={60} />
          </View>
        </Card>

        <Card padded class="flex-1 min-w-[240px]">
          <View class="gap-2">
            <View class="flex-row items-center justify-between">
              <MiuixText textType="footnote1" tone="muted" weight="semibold">
                {tr("memory")}
              </MiuixText>
              <MiuixText textType="headline2" weight="bold">
                {formatBytes(latestMemory())}
              </MiuixText>
            </View>
            <Sparkline values={memoryHistory()} colorToken="success" height={60} />
          </View>
        </Card>
      </View>

      <SmallTitle text={tr("containers")} />
      <If
        when={topContainers().length > 0}
        else={<MiuixEmpty icon="Layers" title={tr("empty")} />}
      >
        <Card>
          <Each of={topContainers()} key={(item) => item.name}>
            {(item, index) => {
              const metrics = () => statsMap()[item().name];
              return (
                <View>
                  <If when={index() > 0}>
                    <HorizontalDivider />
                  </If>
                  <ArrowPreference
                    title={item().name}
                    summary={`PID ${item().pid ?? "—"} · ${tr("cpu")} ${formatPercent(metrics()?.cpu?.usage_percent)} · ${tr("memory")} ${formatBytes(metrics()?.memory?.usage_bytes)}`}
                    endText={item().active ? tr("running") : tr("stopped")}
                    startAction={<Icon name="Layers" size="md" />}
                    onPress={() => navigateTo({ name: "detail", container: item().name })}
                  />
                </View>
              );
            }}
          </Each>
          <If when={totalCount() > topContainers().length}>
            <HorizontalDivider />
            <ArrowPreference
              title={tr("all")}
              endText={String(totalCount())}
              onPress={() => navigateTo({ name: "containers" }, { reset: true })}
            />
          </If>
        </Card>
      </If>

      <SmallTitle text={tr("recentTasks")} />
      <If
        when={recentTasks().length > 0}
        else={<MiuixEmpty icon="Tasks" title={tr("noTasks")} />}
      >
        <Card>
          <Each of={recentTasks()} key={(item) => item.id}>
            {(item, index) => (
              <View>
                <If when={index() > 0}>
                  <HorizontalDivider />
                </If>
                <ArrowPreference
                  title={item().container}
                  summary={`${item().operation} · ${item().phase}`}
                  endText={item().status}
                  startAction={<Icon name="Tasks" size="md" />}
                  onPress={() => navigateTo({ name: "task", id: item().id })}
                />
              </View>
            )}
          </Each>
        </Card>
      </If>
    </MiuixPage>
  );
}
