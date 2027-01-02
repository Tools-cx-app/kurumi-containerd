import { platform, signal, View } from "nsh";
import {
  ArrowPreference,
  BasicComponent,
  Button,
  Card,
  Dialog,
  HorizontalDivider,
  Icon,
  IconButton,
  SmallTitle,
} from "nsh-miuix";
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
import { MiuixEmpty, MiuixKeyValueRow, MiuixPage, StatusBadge } from "../ui/miuix";

export function ContainerDetailPage(props: { name: string }) {
  const pendingAction = signal<"stop" | "restart" | null>(null);

  const detail = () => {
    const current = selectedDetail();
    return current && current.name === props.name ? current : null;
  };
  const metrics = () => statsMap()[props.name] ?? null;
  const active = () => detail()?.active ?? false;
  const busy = () => isContainerBusy(props.name);
  const writable = () => canWrite(props.name);

  return (
    <View class="flex-1 min-h-0 flex-col">
      <MiuixPage
        title={props.name}
        actions={
          <IconButton
            icon="Refresh"
            accessibilityLabel={tr("refresh")}
            onPress={() => loadContainerDetail(props.name).catch(() => {})}
          />
        }
      >
        <Card>
          <BasicComponent
            title={props.name}
            summary={
              detail()?.pid !== null && detail()?.pid !== undefined
                ? `PID ${detail()!.pid}`
                : undefined
            }
            interactive={false}
            startAction={<Icon name="Layers" size="md" />}
            endAction={
              <StatusBadge
                label={busy() ? tr("working") : active() ? tr("running") : tr("stopped")}
                tone={busy() ? "warning" : active() ? "success" : "neutral"}
              />
            }
          />
          <HorizontalDivider />
          <View class="flex-row flex-wrap items-center gap-2 px-4 py-3">
            <If when={!active()}>
              <Button
                variant="primary"
                size="sm"
                disabled={!writable()}
                onPress={() => runContainerAction(props.name, "start").catch(() => {})}
              >
                {tr("start")}
              </Button>
            </If>
            <If when={active()}>
              <Button
                variant="default"
                size="sm"
                disabled={!writable()}
                onPress={() => pendingAction.set("restart")}
              >
                {tr("restart")}
              </Button>
              <Button
                variant="destructive"
                size="sm"
                disabled={!writable()}
                onPress={() => pendingAction.set("stop")}
              >
                {tr("stop")}
              </Button>
            </If>
          </View>
        </Card>

        <SmallTitle text={tr("navigation")} />
        <Card>
          <ArrowPreference
            title={tr("logs")}
            startAction={<Icon name="Log" size="md" />}
            onPress={() =>
              navigateTo({ name: "logs", source: { kind: "container", name: props.name } })
            }
          />
          <HorizontalDivider />
          <ArrowPreference
            title={tr("config")}
            startAction={<Icon name="Edit" size="md" />}
            onPress={() => navigateTo({ name: "config", container: props.name })}
          />
          <If when={active()}>
            <HorizontalDivider />
            <ArrowPreference
              title={tr("services")}
              disabled={!writable()}
              startAction={<Icon name="Tune" size="md" />}
              onPress={() =>
                navigateTo({
                  name: "services",
                  container: props.name,
                  manager: detectServiceManager(detail()),
                })
              }
            />
            <HorizontalDivider />
            <ArrowPreference
              title={tr("terminal")}
              disabled={!writable()}
              startAction={<Icon name="Keyboard" size="md" />}
              onPress={() => navigateTo({ name: "terminal", container: props.name })}
            />
          </If>
        </Card>

        <If
          when={detail()}
          else={
            <MiuixEmpty
              icon="Layers"
              title={detailLoading() ? tr("loading") : tr("missing")}
            />
          }
        >
          {(info) => (
            <View class="flex-col gap-3">
              <SmallTitle text={tr("runtimeInfo")} />
              <Card>
                <MiuixKeyValueRow label="UUID" value={info().uuid ?? "—"} mono />
                <HorizontalDivider />
                <MiuixKeyValueRow
                  label="PID"
                  value={info().pid !== null ? String(info().pid) : "—"}
                  mono
                />
                <HorizontalDivider />
                <MiuixKeyValueRow label={tr("isolation")} value={info().isolation ?? "—"} />
                <HorizontalDivider />
                <MiuixKeyValueRow label={tr("init")} value={info().init_system ?? "—"} />
                <HorizontalDivider />
                <MiuixKeyValueRow
                  label={tr("generation")}
                  value={info().generation !== null ? String(info().generation) : "—"}
                  mono
                />
                <HorizontalDivider />
                <MiuixKeyValueRow
                  label={tr("uptime")}
                  value={formatUptime(metrics()?.uptime_seconds ?? info().uptime_seconds)}
                  mono
                />
              </Card>

              <SmallTitle text={tr("resources")} />
              <Card>
                <MiuixKeyValueRow
                  label={tr("cpu")}
                  value={formatPercent(metrics()?.cpu?.usage_percent)}
                  mono
                />
                <HorizontalDivider />
                <MiuixKeyValueRow
                  label={tr("memory")}
                  value={`${formatBytes(metrics()?.memory?.usage_bytes)} / ${formatBytes(metrics()?.memory?.limit_bytes)}`}
                  mono
                />
                <HorizontalDivider />
                <MiuixKeyValueRow
                  label={tr("swap")}
                  value={`${formatBytes(metrics()?.swap?.usage_bytes)} / ${formatBytes(metrics()?.swap?.limit_bytes)}`}
                  mono
                />
                <HorizontalDivider />
                <MiuixKeyValueRow
                  label={tr("pids")}
                  value={`${metrics()?.pids?.current ?? info().processes ?? "—"} / ${metrics()?.pids?.limit ?? "—"}`}
                  mono
                />
                <HorizontalDivider />
                <MiuixKeyValueRow
                  label={tr("read")}
                  value={formatBytes(metrics()?.io?.read_bytes)}
                  mono
                />
                <HorizontalDivider />
                <MiuixKeyValueRow
                  label={tr("write")}
                  value={formatBytes(metrics()?.io?.write_bytes)}
                  mono
                />
              </Card>
            </View>
          )}
        </If>
      </MiuixPage>

      <Dialog
        open={pendingAction() !== null}
        title={
          pendingAction()
            ? tr(
                pendingAction() === "stop" ? "confirmStop" : "confirmRestart",
                { name: props.name },
              )
            : undefined
        }
        cancelText={tr("cancel")}
        confirmText={pendingAction() ? tr(pendingAction()!) : tr("confirm")}
        destructive={pendingAction() === "stop"}
        centerInContent={platform.desktop}
        onOpenChange={(e) => {
          if (!e.open) pendingAction.set(null);
        }}
        onCancel={() => pendingAction.set(null)}
        onConfirm={() => {
          const action = pendingAction();
          pendingAction.set(null);
          if (action) {
            runContainerAction(props.name, action).catch(() => {});
          }
        }}
      />
    </View>
  );
}
