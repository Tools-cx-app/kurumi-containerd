import { List, signal, Text, View } from "nsh";
import { AlertDialog, Input } from "nsh/base";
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
import type { ContainerSummary } from "../api/types";
import { UiBadge, UiButton, UiCard, UiEmpty, UiTabs } from "../ui/primitives";

type FilterKind = "all" | "running" | "stopped";

export function ContainersPage() {
  const filter = signal<FilterKind>("all");
  const query = signal("");

  const filterItems = () =>
    [
      { value: "all", label: tr("all") },
      { value: "running", label: tr("running") },
      { value: "stopped", label: tr("stopped") },
    ] as const satisfies readonly { value: FilterKind; label: string }[];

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

  const confirmAndRun = async (name: string, action: "stop" | "restart") => {
    const result = await AlertDialog.show({
      title: tr(action === "stop" ? "confirmStop" : "confirmRestart", { name }),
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
      await runContainerAction(name, action);
    }
  };

  return (
    <View class="flex-1 gap-3 p-4">
      <View class="flex-row flex-wrap items-center gap-2">
        <View class="flex-1 min-w-[180px]">
          <Input
            value={query()}
            placeholder={tr("search")}
            autoCapitalize="none"
            autoCorrect={false}
            accessibilityLabel={tr("search")}
            testID="containers-search"
            onChange={(e) => query.set(e.value)}
            class="min-h-10 rounded-(--radius) border border-input bg-card px-3 py-2 text-sm text-foreground"
          />
        </View>
        <UiButton
          label={tr("create")}
          variant="primary"
          size="md"
          icon="plus"
          disabled={!canWrite()}
          testID="create-config-button"
          onPress={() => navigateTo({ name: "config", container: null })}
        />
        <UiButton
          label={tr("refresh")}
          variant="outline"
          size="md"
          icon="refresh"
          onPress={() => refreshContainers().catch(() => {})}
        />
      </View>

      <UiTabs
        items={filterItems()}
        value={filter()}
        onChange={(v) => filter.set(v)}
        accessibilityLabel={tr("containers")}
      />

      <List
        each={filtered()}
        keyExtractor={(item) => item.name}
        estimatedItemSize={124}
        class="flex-1"
        contentClass="gap-3 pb-6"
        empty={
          <UiEmpty
            icon="containers"
            title={containersLoaded() ? (containers().length === 0 ? tr("empty") : tr("noMatch")) : tr("loading")}
          />
        }
      >
        {(item) => {
          const metrics = () => statsMap()[item().name];
          const busy = () => isContainerBusy(item().name);
          const writable = () => canWrite(item().name);
          return (
            <UiCard>
              <View
                role="button"
                onPress={() => navigateTo({ name: "detail", container: item().name })}
                class="gap-2"
              >
                <View class="flex-row items-center justify-between gap-2">
                  <Text class="text-base font-semibold text-foreground">{item().name}</Text>
                  <UiBadge
                    label={busy() ? tr("working") : item().active ? tr("running") : tr("stopped")}
                    tone={busy() ? "warning" : item().active ? "success" : "neutral"}
                  />
                </View>

                <View class="flex-row flex-wrap items-center gap-4">
                  <Text class="text-xs text-muted-foreground">PID: {item().pid ?? "—"}</Text>
                  <Text class="text-xs text-muted-foreground">
                    {tr("cpu")}: {formatPercent(metrics()?.cpu?.usage_percent)}
                  </Text>
                  <Text class="text-xs text-muted-foreground">
                    {tr("memory")}: {formatBytes(metrics()?.memory?.usage_bytes)}
                  </Text>
                </View>
              </View>

              <View class="flex-row flex-wrap items-center gap-2 pt-1 border-t border-border/60">
                <If when={!item().active}>
                  <UiButton
                    label={tr("start")}
                    variant="primary"
                    size="sm"
                    icon="play"
                    disabled={!writable()}
                    onPress={() => runContainerAction(item().name, "start")}
                  />
                </If>
                <If when={item().active}>
                  <UiButton
                    label={tr("restart")}
                    variant="secondary"
                    size="sm"
                    icon="restart"
                    disabled={!writable()}
                    onPress={() => confirmAndRun(item().name, "restart").catch(() => {})}
                  />
                  <UiButton
                    label={tr("stop")}
                    variant="destructive"
                    size="sm"
                    icon="stop"
                    disabled={!writable()}
                    onPress={() => confirmAndRun(item().name, "stop").catch(() => {})}
                  />
                </If>
                <UiButton
                  label={tr("details")}
                  variant="ghost"
                  size="sm"
                  onPress={() => navigateTo({ name: "detail", container: item().name })}
                />
              </View>
            </UiCard>
          );
        }}
      </List>
    </View>
  );
}
