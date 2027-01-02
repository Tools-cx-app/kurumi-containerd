import { platform, signal, View } from "nsh";
import {
  BasicComponent,
  Button,
  Card,
  Dialog,
  HorizontalDivider,
  Icon,
  IconButton,
  SearchBar,
  Tab,
  TabRow,
} from "nsh-miuix";
import type { ContainerSummary } from "../api/types";
import { tr } from "../i18n";
import {
  canWrite,
  containers,
  containersLoaded,
  formatBytes,
  formatPercent,
  isContainerBusy,
  navigateTo,
  refreshContainers,
  runContainerAction,
  statsMap,
} from "../state/store";
import { MiuixEmpty, MiuixPage, StatusBadge } from "../ui/miuix";

type FilterKind = "all" | "running" | "stopped";

export function ContainersPage() {
  const filter = signal<FilterKind>("all");
  const query = signal("");
  const refreshing = signal(false);
  const pendingAction = signal<{ name: string; action: "stop" | "restart" } | null>(null);

  const filtered = (): ContainerSummary[] => {
    const q = query().trim().toLowerCase();
    const f = filter();
    return containers().filter((item) => {
      if (f === "running" && !item.active) return false;
      if (f === "stopped" && item.active) return false;
      if (q && !item.name.toLowerCase().includes(q)) return false;
      return true;
    });
  };

  const doRefresh = () => {
    if (refreshing()) return;
    refreshing.set(true);
    refreshContainers()
      .catch(() => {})
      .finally(() => refreshing.set(false));
  };

  return (
    <View class="flex-1 min-h-0 flex-col">
      <MiuixPage
        title={tr("containers")}
        primary
        pullToRefresh
        refreshing={refreshing()}
        onRefresh={doRefresh}
        actions={
          <View class="flex-row items-center gap-1.5">
            <IconButton
              icon="Add"
              disabled={!canWrite()}
              accessibilityLabel={tr("create")}
              testID="create-config-button"
              onPress={() => navigateTo({ name: "config", container: null })}
            />
            <IconButton
              icon="Refresh"
              accessibilityLabel={tr("refresh")}
              onPress={doRefresh}
            />
          </View>
        }
      >
        <SearchBar
          value={query()}
          placeholder={tr("search")}
          cancelText={tr("cancel")}
          testID="containers-search"
          onChange={(e) => query.set(e.value)}
        />

        <TabRow
          variant="contour"
          value={filter()}
          accessibilityLabel={tr("containers")}
          onChange={(e) => {
            if (e.value === "all" || e.value === "running" || e.value === "stopped") {
              filter.set(e.value);
            }
          }}
        >
          <Tab value="all">{tr("all")}</Tab>
          <Tab value="running">{tr("running")}</Tab>
          <Tab value="stopped">{tr("stopped")}</Tab>
        </TabRow>

        <If
          when={filtered().length > 0}
          else={
            <MiuixEmpty
              icon="Layers"
              title={
                containersLoaded()
                  ? containers().length === 0
                    ? tr("empty")
                    : tr("noMatch")
                  : tr("loading")
              }
            />
          }
        >
          <View class="flex-col gap-3">
            <Each of={filtered()} key={(item) => item.name}>
              {(item) => {
                const metrics = () => statsMap()[item().name];
                const busy = () => isContainerBusy(item().name);
                const writable = () => canWrite(item().name);
                return (
                  <Card>
                    <BasicComponent
                      title={item().name}
                      summary={`PID ${item().pid ?? "—"} · ${tr("cpu")} ${formatPercent(metrics()?.cpu?.usage_percent)} · ${tr("memory")} ${formatBytes(metrics()?.memory?.usage_bytes)}`}
                      startAction={<Icon name="Layers" size="md" />}
                      endAction={
                        <StatusBadge
                          label={
                            busy()
                              ? tr("working")
                              : item().active
                                ? tr("running")
                                : tr("stopped")
                          }
                          tone={busy() ? "warning" : item().active ? "success" : "neutral"}
                        />
                      }
                      onPress={() => navigateTo({ name: "detail", container: item().name })}
                    />
                    <HorizontalDivider />
                    <View class="flex-row flex-wrap items-center gap-2 px-4 py-3">
                      <If when={!item().active}>
                        <Button
                          variant="primary"
                          size="sm"
                          disabled={!writable()}
                          onPress={() => runContainerAction(item().name, "start").catch(() => {})}
                        >
                          {tr("start")}
                        </Button>
                      </If>
                      <If when={item().active}>
                        <Button
                          variant="default"
                          size="sm"
                          disabled={!writable()}
                          onPress={() =>
                            pendingAction.set({ name: item().name, action: "restart" })
                          }
                        >
                          {tr("restart")}
                        </Button>
                        <Button
                          variant="destructive"
                          size="sm"
                          disabled={!writable()}
                          onPress={() =>
                            pendingAction.set({ name: item().name, action: "stop" })
                          }
                        >
                          {tr("stop")}
                        </Button>
                      </If>
                      <Button
                        variant="ghost"
                        size="sm"
                        onPress={() => navigateTo({ name: "detail", container: item().name })}
                      >
                        {tr("details")}
                      </Button>
                    </View>
                  </Card>
                );
              }}
            </Each>
          </View>
        </If>
      </MiuixPage>

      <Dialog
        open={pendingAction() !== null}
        title={
          pendingAction()
            ? tr(
                pendingAction()!.action === "stop" ? "confirmStop" : "confirmRestart",
                { name: pendingAction()!.name },
              )
            : undefined
        }
        cancelText={tr("cancel")}
        confirmText={pendingAction() ? tr(pendingAction()!.action) : tr("confirm")}
        destructive={pendingAction()?.action === "stop"}
        centerInContent={platform.desktop}
        onOpenChange={(e) => {
          if (!e.open) pendingAction.set(null);
        }}
        onCancel={() => pendingAction.set(null)}
        onConfirm={() => {
          const pending = pendingAction();
          pendingAction.set(null);
          if (pending) {
            runContainerAction(pending.name, pending.action).catch(() => {});
          }
        }}
      />
    </View>
  );
}
