import { Clipboard, signal, View } from "nsh";
import {
  Badge,
  BasicComponent,
  Button,
  Card,
  HorizontalDivider,
  IconButton,
  MiuixText,
  SmallTitle,
  Tab,
  TabRow,
  TextButton,
  TextField,
} from "nsh-miuix";
import {
  ApiError,
  type ServiceManager,
  type ServiceReply,
  type ServicectlStatusSummary,
  type ServiceUnit,
} from "../api/types";
import { tr } from "../i18n";
import { canWrite, errorMessage, getClient, showNotice } from "../state/store";
import { MiuixBanner, MiuixEmpty, MiuixKeyValueRow, MiuixPage, StatusBadge } from "../ui/miuix";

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
    <MiuixPage
      title={`${tr("services")} · ${props.container}`}
      actions={
        <IconButton
          icon="Refresh"
          disabled={loading()}
          accessibilityLabel={tr("refresh")}
          onPress={() => fetchList(manager()).catch(() => {})}
        />
      }
    >
      <TabRow
        variant="contour"
        value={manager()}
        accessibilityLabel={tr("services")}
        onChange={(e) => {
          if (
            e.value === "servicectl" ||
            e.value === "openrc" ||
            e.value === "systemd"
          ) {
            manager.set(e.value);
            fetchList(e.value).catch(() => {});
          }
        }}
      >
        <Tab value="servicectl">servicectl</Tab>
        <Tab value="openrc">OpenRC</Tab>
        <Tab value="systemd">systemd</Tab>
      </TabRow>

      <If when={manager() === "openrc"}>
        <MiuixBanner message={tr("openrcRunlevel")} tone="info" />
      </If>

      <Card padded>
        <View class="flex-col gap-3">
          <TextField
            value={manualUnit()}
            label={tr("unit")}
            placeholder={tr("unitPlaceholder")}
            onChange={(e) => manualUnit.set(e.value)}
          />
          <View class="flex-row flex-wrap items-center gap-2">
            <Button
              variant="default"
              size="sm"
              disabled={!canWrite(props.container) || !targetUnit()}
              loading={busy()}
              onPress={() => runAction(targetUnit(), "status").catch(() => {})}
            >
              {tr("status")}
            </Button>
            <Button
              variant="primary"
              size="sm"
              disabled={!canWrite(props.container) || !targetUnit()}
              loading={busy()}
              onPress={() => runAction(targetUnit(), "start").catch(() => {})}
            >
              {tr("start")}
            </Button>
            <Button
              variant="default"
              size="sm"
              disabled={!canWrite(props.container) || !targetUnit()}
              loading={busy()}
              onPress={() => runAction(targetUnit(), "restart").catch(() => {})}
            >
              {tr("restart")}
            </Button>
            <Button
              variant="destructive"
              size="sm"
              disabled={!canWrite(props.container) || !targetUnit()}
              loading={busy()}
              onPress={() => runAction(targetUnit(), "stop").catch(() => {})}
            >
              {tr("stop")}
            </Button>
            <Button
              variant="ghost"
              size="sm"
              disabled={!canWrite(props.container) || !targetUnit()}
              loading={busy()}
              onPress={() => runAction(targetUnit(), "enable").catch(() => {})}
            >
              {tr("enable")}
            </Button>
            <Button
              variant="ghost"
              size="sm"
              disabled={!canWrite(props.container) || !targetUnit()}
              loading={busy()}
              onPress={() => runAction(targetUnit(), "disable").catch(() => {})}
            >
              {tr("disable")}
            </Button>
          </View>
        </View>
      </Card>

      <If when={summary()}>
        {(s) => (
          <View class="flex-col gap-1">
            <SmallTitle text={selectedUnit()} />
            <Card>
              <MiuixKeyValueRow label={tr("status")} value={s().runtime_state ?? "—"} />
              <HorizontalDivider />
              <MiuixKeyValueRow label="Health" value={s().aggregate_health ?? "—"} />
              <HorizontalDivider />
              <MiuixKeyValueRow label={tr("enable")} value={s().enabled_state ?? "—"} />
              <HorizontalDivider />
              <MiuixKeyValueRow
                label="PID"
                value={s().main_pid ? String(s().main_pid) : "—"}
                mono
              />
            </Card>
          </View>
        )}
      </If>

      <If when={outputText()}>
        <Card padded>
          <View class="flex-col gap-2">
            <View class="flex-row items-center justify-between">
              <MiuixText textType="footnote1" tone="muted" weight="semibold">
                {tr("status")}
              </MiuixText>
              <TextButton
                variant="primary"
                size="sm"
                onPress={() => {
                  Clipboard.writeText(outputText())
                    .then(() => showNotice(tr("copied"), "success"))
                    .catch(() => {});
                }}
              >
                {tr("copyOutput")}
              </TextButton>
            </View>
            <MiuixText textType="footnote1" class="font-mono">
              {outputText()}
            </MiuixText>
          </View>
        </Card>
      </If>

      <If
        when={units().length > 0}
        else={<MiuixEmpty icon="Tune" title={loading() ? tr("loading") : tr("noServices")} />}
      >
        <View class="flex-col gap-3">
          <Each of={units()} key={(u) => u.unit}>
            {(u) => {
              const active = () =>
                u().runtime_state === "active" ||
                u().runtime_state === "started" ||
                u().runtime_state === "running";
              return (
                <Card>
                  <BasicComponent
                    title={u().unit}
                    summary={u().description ?? undefined}
                    endAction={
                      <View class="flex-row items-center gap-1.5">
                        <StatusBadge
                          label={u().runtime_state}
                          tone={active() ? "success" : "neutral"}
                        />
                        <If when={u().enabled_state}>
                          <Badge variant="default" text={u().enabled_state} />
                        </If>
                      </View>
                    }
                    onPress={() => {
                      selectedUnit.set(u().unit);
                      manualUnit.set(u().unit);
                      runAction(u().unit, "status").catch(() => {});
                    }}
                  />
                  <HorizontalDivider />
                  <View class="flex-row flex-wrap items-center gap-2 px-4 py-2.5">
                    <Button
                      variant="primary"
                      size="sm"
                      disabled={!canWrite(props.container) || busy()}
                      onPress={() => runAction(u().unit, "start").catch(() => {})}
                    >
                      {tr("start")}
                    </Button>
                    <Button
                      variant="default"
                      size="sm"
                      disabled={!canWrite(props.container) || busy()}
                      onPress={() => runAction(u().unit, "restart").catch(() => {})}
                    >
                      {tr("restart")}
                    </Button>
                    <Button
                      variant="destructive"
                      size="sm"
                      disabled={!canWrite(props.container) || busy()}
                      onPress={() => runAction(u().unit, "stop").catch(() => {})}
                    >
                      {tr("stop")}
                    </Button>
                  </View>
                </Card>
              );
            }}
          </Each>
        </View>
      </If>
    </MiuixPage>
  );
}
