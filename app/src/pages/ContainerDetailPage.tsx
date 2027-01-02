import { Scroll, Text, View } from "nsh";
import { AlertDialog } from "nsh/base";
import { tr } from "../i18n";
import {
  canWrite,
  detectServiceManager,
  detailLoading,
  formatBytes,
  formatPercent,
  formatUptime,
  isContainerBusy,
  loadContainerDetail,
  navigateTo,
  runContainerAction,
  selectedDetail,
  statsMap,
} from "../state/store";
import { UiBadge, UiButton, UiCard, UiEmpty, UiKeyValue, UiSectionTitle } from "../ui/primitives";

export function ContainerDetailPage(props: { name: string }) {
  const detail = () => {
    const current = selectedDetail();
    return current && current.name === props.name ? current : null;
  };
  const metrics = () => statsMap()[props.name] ?? null;
  const active = () => detail()?.active ?? false;
  const busy = () => isContainerBusy(props.name);
  const writable = () => canWrite(props.name);

  const confirmAndRun = async (action: "stop" | "restart") => {
    const result = await AlertDialog.show({
      title: tr(action === "stop" ? "confirmStop" : "confirmRestart", { name: props.name }),
      actions: [
        { id: "cancel", label: tr("cancel"), role: "cancel" },
        {
          id: "confirm",
          label: tr(action),
          role: action === "stop" ? "destructive" : "default",
        },
      ],
    });
    if (result.action === "confirm") {
      await runContainerAction(props.name, action);
    }
  };

  return (
    <Scroll class="flex-1" contentClass="p-4 gap-4 pb-8">
      <View class="flex-row flex-wrap items-center justify-between gap-2">
        <View class="flex-row items-center gap-2.5">
          <Text class="text-xl font-bold text-foreground">{props.name}</Text>
          <UiBadge
            label={busy() ? tr("working") : active() ? tr("running") : tr("stopped")}
            tone={busy() ? "warning" : active() ? "success" : "neutral"}
          />
        </View>
        <UiButton
          label={tr("refresh")}
          variant="outline"
          size="sm"
          icon="refresh"
          onPress={() => loadContainerDetail(props.name).catch(() => {})}
        />
      </View>

      <UiCard>
        <View class="flex-row flex-wrap items-center gap-2">
          <If when={!active()}>
            <UiButton
              label={tr("start")}
              variant="primary"
              size="sm"
              icon="play"
              disabled={!writable()}
              onPress={() => runContainerAction(props.name, "start")}
            />
          </If>
          <If when={active()}>
            <UiButton
              label={tr("restart")}
              variant="secondary"
              size="sm"
              icon="restart"
              disabled={!writable()}
              onPress={() => confirmAndRun("restart").catch(() => {})}
            />
            <UiButton
              label={tr("stop")}
              variant="destructive"
              size="sm"
              icon="stop"
              disabled={!writable()}
              onPress={() => confirmAndRun("stop").catch(() => {})}
            />
          </If>
          <UiButton
            label={tr("logs")}
            variant="outline"
            size="sm"
            icon="logs"
            onPress={() => navigateTo({ name: "logs", source: { kind: "container", name: props.name } })}
          />
          <UiButton
            label={tr("config")}
            variant="outline"
            size="sm"
            icon="config"
            onPress={() => navigateTo({ name: "config", container: props.name })}
          />
          <If when={active()}>
            <UiButton
              label={tr("services")}
              variant="outline"
              size="sm"
              icon="services"
              disabled={!writable()}
              onPress={() =>
                navigateTo({
                  name: "services",
                  container: props.name,
                  manager: detectServiceManager(detail()),
                })
              }
            />
            <UiButton
              label={tr("terminal")}
              variant="primary"
              size="sm"
              icon="terminal"
              disabled={!writable()}
              onPress={() => navigateTo({ name: "terminal", container: props.name })}
            />
          </If>
        </View>
      </UiCard>

      <If
        when={detail()}
        else={
          <UiEmpty
            icon="containers"
            title={detailLoading() ? tr("loading") : tr("missing")}
          />
        }
      >
        {(info) => (
          <View class="gap-4">
            <UiSectionTitle title={tr("details")} />
            <UiCard class="gap-1">
              <UiKeyValue label="UUID" value={info().uuid ?? "—"} mono />
              <UiKeyValue label="PID" value={info().pid !== null ? String(info().pid) : "—"} mono />
              <UiKeyValue label={tr("isolation")} value={info().isolation ?? "—"} />
              <UiKeyValue label={tr("init")} value={info().init_system ?? "—"} />
              <UiKeyValue
                label={tr("generation")}
                value={info().generation !== null ? String(info().generation) : "—"}
                mono
              />
              <UiKeyValue
                label={tr("uptime")}
                value={formatUptime(metrics()?.uptime_seconds ?? info().uptime_seconds)}
                mono
              />
            </UiCard>

            <UiSectionTitle title={tr("resources")} />
            <UiCard class="gap-1">
              <UiKeyValue label={tr("cpu")} value={formatPercent(metrics()?.cpu?.usage_percent)} mono />
              <UiKeyValue
                label={tr("memory")}
                value={`${formatBytes(metrics()?.memory?.usage_bytes)} / ${formatBytes(metrics()?.memory?.limit_bytes)}`}
                mono
              />
              <UiKeyValue
                label={tr("swap")}
                value={`${formatBytes(metrics()?.swap?.usage_bytes)} / ${formatBytes(metrics()?.swap?.limit_bytes)}`}
                mono
              />
              <UiKeyValue
                label={tr("pids")}
                value={`${metrics()?.pids?.current ?? info().processes ?? "—"} / ${metrics()?.pids?.limit ?? "—"}`}
                mono
              />
              <UiKeyValue label={tr("read")} value={formatBytes(metrics()?.io?.read_bytes)} mono />
              <UiKeyValue label={tr("write")} value={formatBytes(metrics()?.io?.write_bytes)} mono />
            </UiCard>
          </View>
        )}
      </If>
    </Scroll>
  );
}
