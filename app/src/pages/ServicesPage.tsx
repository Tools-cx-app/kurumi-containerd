import { Clipboard, Scroll, signal, Text, View } from "nsh";
import { tr } from "../i18n";
import { canWrite, errorMessage, getClient, showNotice } from "../state/store";
import {
  ApiError,
  type ServiceManager,
  type ServiceReply,
  type ServicectlStatusSummary,
  type ServiceUnit,
} from "../api/types";
import { UiBadge, UiButton, UiCard, UiEmpty, UiField, UiKeyValue, UiNotice, UiTabs } from "../ui/primitives";

function replyMessage(reply: ServiceReply, manager: ServiceManager): string {
  if (reply.status === 126 || reply.status === 127) {
    return tr(
      manager === "servicectl"
        ? "noServicectl"
        : manager === "openrc"
          ? "noOpenrc"
          : "noSystemd",
    );
  }
  const output = (reply.output ?? "").trim().slice(0, 4096);
  if (!output) {
    return `${tr("exitCode")} ${reply.status}`;
  }
  return reply.status === 0 ? output : `${tr("exitCode")} ${reply.status} · ${output}`;
}

export function ServicesPage(props: { container: string; initialManager: ServiceManager }) {
  const manager = signal<ServiceManager>(props.initialManager);
  const units = signal<ServiceUnit[]>([]);
  const selectedUnit = signal<string>("");
  const manualUnit = signal<string>("");
  const summary = signal<ServicectlStatusSummary | null>(null);
  const outputText = signal<string>("");
  const loading = signal<boolean>(false);
  const busy = signal<boolean>(false);

  const managerItems = () =>
    [
      { value: "servicectl", label: "servicectl" },
      { value: "openrc", label: "OpenRC" },
      { value: "systemd", label: "systemd" },
    ] as const satisfies readonly { value: ServiceManager; label: string }[];

  const fetchList = async (mgr: ServiceManager) => {
    const client = getClient();
    if (!client) return;
    loading.set(true);
    outputText.set("");
    summary.set(null);
    try {
      const reply = await client.call<ServiceReply>("services.run", {
        name: props.container,
        manager: mgr,
        action: "list",
      });
      if (reply.status !== 0) {
        units.set([]);
        outputText.set(replyMessage(reply, mgr));
        return;
      }
      if (mgr === "servicectl") {
        const parsed = JSON.parse(reply.output) as { units?: ServiceUnit[] };
        units.set(parsed.units ?? []);
      } else {
        units.set(reply.units ?? []);
      }
    } catch (err) {
      units.set([]);
      outputText.set(errorMessage(err));
    } finally {
      loading.set(false);
    }
  };

  fetchList(props.initialManager).catch(() => {});

  const runAction = async (
    rawUnit: string,
    action: "status" | "start" | "stop" | "restart" | "enable" | "disable",
  ) => {
    const client = getClient();
    if (!client || !canWrite(props.container) || busy()) return;
    let unitName = rawUnit.trim();
    if (!unitName) {
      showNotice(tr("invalidUnit"));
      return;
    }
    const mgr = manager();
    if (mgr === "systemd" && !unitName.includes(".")) {
      unitName = `${unitName}.service`;
    }

    busy.set(true);
    selectedUnit.set(unitName);
    summary.set(null);
    outputText.set("");
    try {
      const messages: string[] = [];
      if (action !== "status") {
        const actReply = await client.call<ServiceReply>("services.run", {
          name: props.container,
          manager: mgr,
          action,
          unit: unitName,
        });
        messages.push(replyMessage(actReply, mgr));
      }
      const statusReply = await client.call<ServiceReply>("services.run", {
        name: props.container,
        manager: mgr,
        action: "status",
        unit: unitName,
      });
      if (mgr === "servicectl") {
        try {
          const parsed = JSON.parse(statusReply.output) as { summary?: ServicectlStatusSummary };
          if (parsed?.summary) {
            summary.set(parsed.summary);
          } else {
            messages.push(replyMessage(statusReply, mgr));
          }
        } catch {
          messages.push(replyMessage(statusReply, mgr));
        }
      } else {
        messages.push(replyMessage(statusReply, mgr));
      }
      outputText.set(messages.filter(Boolean).join("\n"));
      if (action !== "status") {
        await fetchList(mgr);
      }
    } catch (err) {
      if (err instanceof ApiError && err.code === "BAD_REQUEST") {
        showNotice(tr("invalidUnit"));
      } else {
        showNotice(errorMessage(err));
      }
    } finally {
      busy.set(false);
    }
  };

  const targetUnit = () => manualUnit().trim() || selectedUnit();

  return (
    <Scroll class="flex-1" contentClass="p-4 gap-4 pb-8">
      <View class="flex-row items-center justify-between gap-2">
        <Text class="text-lg font-bold text-foreground">
          {tr("services")} · {props.container}
        </Text>
        <UiButton
          label={tr("refresh")}
          variant="outline"
          size="sm"
          icon="refresh"
          busy={loading()}
          onPress={() => fetchList(manager()).catch(() => {})}
        />
      </View>

      <UiTabs
        items={managerItems()}
        value={manager()}
        onChange={(next) => {
          manager.set(next);
          fetchList(next).catch(() => {});
        }}
        accessibilityLabel={tr("services")}
      />

      <If when={manager() === "openrc"}>
        <UiNotice message={tr("openrcRunlevel")} tone="info" />
      </If>

      <UiCard class="gap-3">
        <UiField
          label={tr("unit")}
          value={manualUnit()}
          placeholder={tr("unitPlaceholder")}
          onChange={(v) => manualUnit.set(v)}
        />
        <View class="flex-row flex-wrap items-center gap-2">
          <UiButton
            label={tr("status")}
            variant="secondary"
            size="sm"
            disabled={!canWrite(props.container) || !targetUnit()}
            busy={busy()}
            onPress={() => runAction(targetUnit(), "status").catch(() => {})}
          />
          <UiButton
            label={tr("start")}
            variant="primary"
            size="sm"
            disabled={!canWrite(props.container) || !targetUnit()}
            busy={busy()}
            onPress={() => runAction(targetUnit(), "start").catch(() => {})}
          />
          <UiButton
            label={tr("restart")}
            variant="secondary"
            size="sm"
            disabled={!canWrite(props.container) || !targetUnit()}
            busy={busy()}
            onPress={() => runAction(targetUnit(), "restart").catch(() => {})}
          />
          <UiButton
            label={tr("stop")}
            variant="destructive"
            size="sm"
            disabled={!canWrite(props.container) || !targetUnit()}
            busy={busy()}
            onPress={() => runAction(targetUnit(), "stop").catch(() => {})}
          />
          <UiButton
            label={tr("enable")}
            variant="outline"
            size="sm"
            disabled={!canWrite(props.container) || !targetUnit()}
            busy={busy()}
            onPress={() => runAction(targetUnit(), "enable").catch(() => {})}
          />
          <UiButton
            label={tr("disable")}
            variant="outline"
            size="sm"
            disabled={!canWrite(props.container) || !targetUnit()}
            busy={busy()}
            onPress={() => runAction(targetUnit(), "disable").catch(() => {})}
          />
        </View>
      </UiCard>

      <If when={summary()}>
        {(s) => (
          <UiCard class="gap-1">
            <Text class="text-sm font-semibold text-foreground">{selectedUnit()}</Text>
            <UiKeyValue label={tr("status")} value={s().runtime_state ?? "—"} />
            <UiKeyValue label="Health" value={s().aggregate_health ?? "—"} />
            <UiKeyValue label={tr("enable")} value={s().enabled_state ?? "—"} />
            <UiKeyValue label="PID" value={s().main_pid ? String(s().main_pid) : "—"} mono />
          </UiCard>
        )}
      </If>

      <If when={outputText()}>
        <UiCard class="gap-2">
          <View class="flex-row items-center justify-between">
            <Text class="text-xs font-semibold text-muted-foreground">{tr("status")}</Text>
            <UiButton
              label={tr("copyOutput")}
              variant="ghost"
              size="sm"
              onPress={() => {
                Clipboard.writeText(outputText())
                  .then(() => showNotice(tr("copied"), "success"))
                  .catch(() => {});
              }}
            />
          </View>
          <Text class="text-xs font-mono text-foreground">{outputText()}</Text>
        </UiCard>
      </If>

      <If
        when={units().length > 0}
        else={<UiEmpty icon="services" title={loading() ? tr("loading") : tr("noServices")} />}
      >
        <View class="gap-2.5">
          <Each of={units()} key={(u) => u.unit}>
            {(u) => {
              const active = () =>
                u().runtime_state === "active" ||
                u().runtime_state === "started" ||
                u().runtime_state === "running";
              return (
                <UiCard>
                  <View
                    role="button"
                    onPress={() => {
                      selectedUnit.set(u().unit);
                      manualUnit.set(u().unit);
                      runAction(u().unit, "status").catch(() => {});
                    }}
                    class="gap-1.5"
                  >
                    <View class="flex-row items-center justify-between gap-2">
                      <Text class="text-sm font-semibold text-foreground">{u().unit}</Text>
                      <View class="flex-row items-center gap-1.5">
                        <UiBadge label={u().runtime_state} tone={active() ? "success" : "neutral"} />
                        <If when={u().enabled_state}>
                          <UiBadge label={u().enabled_state} tone="info" />
                        </If>
                      </View>
                    </View>
                    <If when={u().description}>
                      {(desc) => <Text class="text-xs text-muted-foreground">{desc()}</Text>}
                    </If>
                  </View>

                  <View class="flex-row flex-wrap items-center gap-1.5 pt-1 border-t border-border/60">
                    <UiButton
                      label={tr("start")}
                      variant="secondary"
                      size="sm"
                      disabled={!canWrite(props.container) || busy()}
                      onPress={() => runAction(u().unit, "start").catch(() => {})}
                    />
                    <UiButton
                      label={tr("restart")}
                      variant="outline"
                      size="sm"
                      disabled={!canWrite(props.container) || busy()}
                      onPress={() => runAction(u().unit, "restart").catch(() => {})}
                    />
                    <UiButton
                      label={tr("stop")}
                      variant="destructive"
                      size="sm"
                      disabled={!canWrite(props.container) || busy()}
                      onPress={() => runAction(u().unit, "stop").catch(() => {})}
                    />
                  </View>
                </UiCard>
              );
            }}
          </Each>
        </View>
      </If>
    </Scroll>
  );
}
