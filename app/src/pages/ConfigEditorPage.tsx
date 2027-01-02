import { Scroll, signal, Text, View } from "nsh";
import { AlertDialog } from "nsh/base";
import { tr } from "../i18n";
import {
  canWrite,
  containers,
  errorMessage,
  getClient,
  goBack,
  navigateTo,
  refreshContainers,
  showNotice,
  validContainerName,
} from "../state/store";
import type { ConfigMutationReply } from "../api/types";
import { UiButton, UiCard, UiField, UiNotice, UiSwitchRow, UiTabs } from "../ui/primitives";

type Section = "general" | "network" | "mounts" | "devices" | "resources" | "json";
type NetworkMode = "host" | "none" | "nat" | "gateway" | "dhcp";

interface PortForward {
  host?: number | string;
  container?: number | string;
  protocol?: "tcp" | "udp";
}

interface BindMount {
  source?: string;
  target?: string;
  read_only?: boolean;
}

interface ConfigDocument {
  runtime: Record<string, unknown>;
  container: {
    name: string;
    uuid?: string;
    rootfs?: string;
    rootfs_image?: string;
    hostname?: string;
    init?: string;
    foreground?: boolean;
    volatile?: boolean;
    network?: NetworkMode;
    network_options?: {
      address?: string;
      gateway?: string;
      prefix?: number | string;
      bridge?: string;
      gateway_bridge?: string;
      dns?: string[];
      ports?: PortForward[];
    };
    android?: {
      storage?: boolean;
      gpu?: boolean;
      binder?: boolean;
      termux_x11?: boolean;
      virgl?: boolean;
      pulse_audio?: boolean;
      selinux_permissive?: boolean;
    };
    resources?: {
      memory_bytes?: number | string;
      cpu_quota?: number | string;
      cpu_period?: number | string;
      pids?: number | string;
    };
    mounts?: BindMount[];
    [key: string]: unknown;
  };
  [key: string]: unknown;
}

function defaultDocument(): ConfigDocument {
  return {
    runtime: { stop_timeout_seconds: 15 },
    container: {
      name: "",
      rootfs: "",
      network: "host",
      network_options: {},
      android: {},
      resources: {},
      mounts: [],
    },
  };
}

function isObject(value: unknown): value is Record<string, unknown> {
  return Boolean(value) && typeof value === "object" && !Array.isArray(value);
}

function parseMaybeNumber(raw: string): number | string | undefined {
  const trimmed = raw.trim();
  if (!trimmed) return undefined;
  const num = Number(trimmed);
  if (Number.isInteger(num) && num >= 0 && String(num) === trimmed) {
    return num;
  }
  return trimmed;
}

function compactObject(value: unknown): unknown {
  if (Array.isArray(value)) {
    return value.map(compactObject);
  }
  if (!isObject(value)) {
    return value;
  }
  const out: Record<string, unknown> = {};
  for (const [key, item] of Object.entries(value)) {
    if (item === undefined || item === null) continue;
    if (typeof item === "string" && item === "" && key !== "name") continue;
    out[key] = compactObject(item);
  }
  return out;
}

function toJsonString(doc: ConfigDocument): string {
  const cleaned = compactObject(doc) as Record<string, unknown>;
  if (!isObject(cleaned.runtime)) cleaned.runtime = {};
  if (!isObject(cleaned.container)) cleaned.container = { name: "" };
  return JSON.stringify(cleaned, null, 2);
}

export function ConfigEditorPage(props: { container: string | null }) {
  const isExisting = props.container !== null;
  const section = signal<Section>("general");
  const loading = signal<boolean>(isExisting);
  const busy = signal<boolean>(false);
  const validFlag = signal<boolean>(false);
  const feedback = signal<string | null>(null);
  const previousValue = signal<unknown>(null);
  const doc = signal<ConfigDocument>(defaultDocument());
  const jsonText = signal<string>(toJsonString(defaultDocument()));

  const isRunning = () =>
    isExisting &&
    containers().some((item) => item.name === props.container && item.active);

  const editable = () => canWrite(props.container ?? undefined) && !busy();
  const writable = () => editable() && !isRunning();

  const loadExisting = async () => {
    const client = getClient();
    if (!client || !props.container) return;
    loading.set(true);
    try {
      const value = await client.call<ConfigDocument>("configs.read", {
        name: props.container,
      });
      previousValue.set(value);
      const clone = JSON.parse(JSON.stringify(value)) as ConfigDocument;
      if (!isObject(clone.runtime)) clone.runtime = {};
      if (!isObject(clone.container)) clone.container = { name: props.container };
      doc.set(clone);
      jsonText.set(JSON.stringify(value, null, 2));
    } catch (err) {
      showNotice(errorMessage(err));
    } finally {
      loading.set(false);
    }
  };

  if (isExisting) {
    loadExisting().catch(() => {});
  }

  const markDirty = () => {
    validFlag.set(false);
    feedback.set(null);
  };

  const mutateDoc = (updater: (draft: ConfigDocument) => void) => {
    if (!editable()) return;
    const clone = JSON.parse(JSON.stringify(doc())) as ConfigDocument;
    updater(clone);
    doc.set(clone);
    jsonText.set(toJsonString(clone));
    markDirty();
  };

  const switchSection = (next: Section) => {
    if (section() === "json" && next !== "json") {
      try {
        const parsed = JSON.parse(jsonText());
        if (!isObject(parsed) || !isObject(parsed.container)) {
          feedback.set(tr("configShape"));
          return;
        }
        doc.set(parsed as ConfigDocument);
      } catch {
        feedback.set(tr("configShape"));
        return;
      }
    } else if (section() !== "json" && next === "json") {
      jsonText.set(toJsonString(doc()));
    }
    section.set(next);
  };

  const currentSourceAndName = (): { name: string; source: string } | null => {
    const source = section() === "json" ? jsonText() : toJsonString(doc());
    let targetName = props.container ?? "";
    if (!isExisting) {
      try {
        const parsed = JSON.parse(source) as { container?: { name?: unknown } };
        targetName = typeof parsed?.container?.name === "string" ? parsed.container.name.trim() : "";
      } catch {
        targetName = doc().container.name.trim();
      }
    }
    if (!validContainerName(targetName)) {
      feedback.set(tr("invalidName"));
      return null;
    }
    return { name: targetName, source };
  };

  const validateConfig = async () => {
    const client = getClient();
    const payload = currentSourceAndName();
    if (!client || !payload) return;
    busy.set(true);
    feedback.set(null);
    try {
      const reply = await client.call<ConfigMutationReply>("configs.validate", {
        name: payload.name,
        source: payload.source,
      });
      if (reply.valid) {
        validFlag.set(true);
        feedback.set(null);
      } else {
        validFlag.set(false);
        feedback.set(reply.error ?? tr("badRequest"));
      }
    } catch (err) {
      feedback.set(errorMessage(err));
    } finally {
      busy.set(false);
    }
  };

  const saveConfig = async () => {
    const client = getClient();
    const payload = currentSourceAndName();
    if (!client || !payload || !writable()) return;
    busy.set(true);
    feedback.set(null);
    try {
      const reply = isExisting
        ? await client.call<ConfigMutationReply>("configs.update", {
            name: payload.name,
            previous: previousValue(),
            source: payload.source,
          })
        : await client.call<ConfigMutationReply>("configs.create", {
            name: payload.name,
            source: payload.source,
          });
      if (reply.valid) {
        await refreshContainers();
        showNotice(tr("savedConfig"), "success");
        if (isExisting) {
          await loadExisting();
        } else {
          navigateTo({ name: "detail", container: payload.name });
        }
      } else {
        feedback.set(reply.error ?? tr("configConflict"));
      }
    } catch (err) {
      feedback.set(errorMessage(err));
    } finally {
      busy.set(false);
    }
  };

  const deleteConfig = async () => {
    const client = getClient();
    if (!client || !props.container || !writable()) return;
    const confirmed = await AlertDialog.show({
      title: tr("confirmDeleteConfig", { name: props.container }),
      actions: [
        { id: "cancel", label: tr("cancel"), role: "cancel" },
        { id: "delete", label: tr("deleteConfig"), role: "destructive" },
      ],
    });
    if (confirmed.action !== "delete") return;
    busy.set(true);
    try {
      await client.call("configs.delete", {
        name: props.container,
        previous: previousValue(),
      });
      await refreshContainers();
      navigateTo({ name: "containers" }, { reset: true });
    } catch (err) {
      feedback.set(errorMessage(err));
    } finally {
      busy.set(false);
    }
  };

  const sectionItems = () =>
    [
      { value: "general", label: tr("general") },
      { value: "network", label: tr("networkSettings") },
      { value: "mounts", label: tr("mounts") },
      { value: "devices", label: tr("devices") },
      { value: "resources", label: tr("resources") },
      { value: "json", label: tr("json") },
    ] as const satisfies readonly { value: Section; label: string }[];

  const networkModes = () =>
    [
      { value: "host", label: "host" },
      { value: "none", label: "none" },
      { value: "nat", label: "nat" },
      { value: "gateway", label: "gateway" },
      { value: "dhcp", label: "dhcp" },
    ] as const satisfies readonly { value: NetworkMode; label: string }[];

  return (
    <View class="flex-1 p-4 gap-3">
      <View class="flex-row items-center justify-between gap-2">
        <Text class="text-lg font-bold text-foreground">
          {isExisting ? `${tr("config")} · ${props.container}` : tr("createConfig")}
        </Text>
        <UiButton label={tr("back")} variant="ghost" size="sm" onPress={() => goBack()} />
      </View>

      <UiTabs
        items={sectionItems()}
        value={section()}
        onChange={switchSection}
        accessibilityLabel={tr("config")}
      />

      <If when={loading()}>
        <Text class="text-sm text-muted-foreground">{tr("loading")}</Text>
      </If>

      <If when={!loading()}>
        <Scroll class="flex-1" contentClass="gap-3 pb-4">
          <If when={section() === "general"}>
            <UiCard class="gap-3">
              <UiField
                label={tr("containerName")}
                value={doc().container.name ?? ""}
                readonly={isExisting || !editable()}
                onChange={(val) =>
                  mutateDoc((d) => {
                    d.container.name = val;
                  })
                }
              />
              <UiField
                label={tr("rootfsDir")}
                value={doc().container.rootfs ?? ""}
                readonly={!editable()}
                onChange={(val) =>
                  mutateDoc((d) => {
                    d.container.rootfs = val || undefined;
                  })
                }
              />
              <UiField
                label={tr("rootfsImage")}
                value={doc().container.rootfs_image ?? ""}
                readonly={!editable()}
                onChange={(val) =>
                  mutateDoc((d) => {
                    d.container.rootfs_image = val || undefined;
                  })
                }
              />
              <UiField
                label={tr("hostname")}
                value={doc().container.hostname ?? ""}
                readonly={!editable()}
                onChange={(val) =>
                  mutateDoc((d) => {
                    d.container.hostname = val || undefined;
                  })
                }
              />
              <UiField
                label={tr("initPath")}
                value={doc().container.init ?? ""}
                placeholder="/sbin/init"
                readonly={!editable()}
                onChange={(val) =>
                  mutateDoc((d) => {
                    d.container.init = val || undefined;
                  })
                }
              />
              <UiSwitchRow
                label={tr("foregroundMode")}
                checked={Boolean(doc().container.foreground)}
                disabled={!editable()}
                onChange={(checked) =>
                  mutateDoc((d) => {
                    d.container.foreground = checked;
                  })
                }
              />
              <UiSwitchRow
                label={tr("volatile")}
                checked={Boolean(doc().container.volatile)}
                disabled={!editable()}
                onChange={(checked) =>
                  mutateDoc((d) => {
                    d.container.volatile = checked;
                  })
                }
              />
            </UiCard>
          </If>

          <If when={section() === "network"}>
            <UiCard class="gap-3">
              <UiTabs
                items={networkModes()}
                value={(doc().container.network ?? "host") as NetworkMode}
                onChange={(mode) =>
                  mutateDoc((d) => {
                    d.container.network = mode;
                  })
                }
                accessibilityLabel={tr("networkSettings")}
              />
              <UiField
                label={tr("address")}
                value={doc().container.network_options?.address ?? ""}
                readonly={!editable()}
                onChange={(val) =>
                  mutateDoc((d) => {
                    d.container.network_options = d.container.network_options ?? {};
                    d.container.network_options.address = val || undefined;
                  })
                }
              />
              <UiField
                label={tr("gatewayAddress")}
                value={doc().container.network_options?.gateway ?? ""}
                readonly={!editable()}
                onChange={(val) =>
                  mutateDoc((d) => {
                    d.container.network_options = d.container.network_options ?? {};
                    d.container.network_options.gateway = val || undefined;
                  })
                }
              />
              <UiField
                label={tr("prefix")}
                value={String(doc().container.network_options?.prefix ?? "")}
                keyboardType="numeric"
                readonly={!editable()}
                onChange={(val) =>
                  mutateDoc((d) => {
                    d.container.network_options = d.container.network_options ?? {};
                    d.container.network_options.prefix = parseMaybeNumber(val);
                  })
                }
              />
              <UiField
                label={tr("bridge")}
                value={doc().container.network_options?.bridge ?? ""}
                readonly={!editable()}
                onChange={(val) =>
                  mutateDoc((d) => {
                    d.container.network_options = d.container.network_options ?? {};
                    d.container.network_options.bridge = val || undefined;
                  })
                }
              />
              <UiField
                label={tr("gatewayBridge")}
                value={doc().container.network_options?.gateway_bridge ?? ""}
                readonly={!editable()}
                onChange={(val) =>
                  mutateDoc((d) => {
                    d.container.network_options = d.container.network_options ?? {};
                    d.container.network_options.gateway_bridge = val || undefined;
                  })
                }
              />
              <UiField
                label={tr("dns")}
                value={(doc().container.network_options?.dns ?? []).join(", ")}
                readonly={!editable()}
                onChange={(val) =>
                  mutateDoc((d) => {
                    d.container.network_options = d.container.network_options ?? {};
                    const items = val
                      .split(/[,\s]+/)
                      .map((item) => item.trim())
                      .filter(Boolean);
                    d.container.network_options.dns = items.length > 0 ? items : undefined;
                  })
                }
              />

              <Each of={doc().container.network_options?.ports ?? []} key="index">
                {(port, index) => (
                  <UiCard class="bg-muted/40 gap-2.5">
                    <UiField
                      label={tr("hostPort")}
                      value={String(port().host ?? "")}
                      keyboardType="numeric"
                      readonly={!editable()}
                      onChange={(val) =>
                        mutateDoc((d) => {
                          const ports = d.container.network_options?.ports;
                          if (ports?.[index()]) ports[index()].host = parseMaybeNumber(val);
                        })
                      }
                    />
                    <UiField
                      label={tr("containerPort")}
                      value={String(port().container ?? "")}
                      keyboardType="numeric"
                      readonly={!editable()}
                      onChange={(val) =>
                        mutateDoc((d) => {
                          const ports = d.container.network_options?.ports;
                          if (ports?.[index()]) ports[index()].container = parseMaybeNumber(val);
                        })
                      }
                    />
                    <UiSwitchRow
                      label={tr("udp")}
                      checked={port().protocol === "udp"}
                      disabled={!editable()}
                      onChange={(checked) =>
                        mutateDoc((d) => {
                          const ports = d.container.network_options?.ports;
                          if (ports?.[index()]) ports[index()].protocol = checked ? "udp" : "tcp";
                        })
                      }
                    />
                    <UiButton
                      label={tr("remove")}
                      variant="ghost"
                      size="sm"
                      disabled={!editable()}
                      onPress={() =>
                        mutateDoc((d) => {
                          d.container.network_options?.ports?.splice(index(), 1);
                        })
                      }
                    />
                  </UiCard>
                )}
              </Each>

              <UiButton
                label={tr("addPort")}
                variant="secondary"
                size="sm"
                icon="plus"
                disabled={!editable()}
                onPress={() =>
                  mutateDoc((d) => {
                    d.container.network_options = d.container.network_options ?? {};
                    d.container.network_options.ports = [
                      ...(d.container.network_options.ports ?? []),
                      { protocol: "tcp" },
                    ];
                  })
                }
              />
            </UiCard>
          </If>

          <If when={section() === "mounts"}>
            <View class="gap-3">
              <Each of={doc().container.mounts ?? []} key="index">
                {(mount, index) => (
                  <UiCard class="gap-2.5">
                    <UiField
                      label={tr("mountSource")}
                      value={mount().source ?? ""}
                      readonly={!editable()}
                      onChange={(val) =>
                        mutateDoc((d) => {
                          if (d.container.mounts?.[index()]) d.container.mounts[index()].source = val;
                        })
                      }
                    />
                    <UiField
                      label={tr("mountTarget")}
                      value={mount().target ?? ""}
                      readonly={!editable()}
                      onChange={(val) =>
                        mutateDoc((d) => {
                          if (d.container.mounts?.[index()]) d.container.mounts[index()].target = val;
                        })
                      }
                    />
                    <UiSwitchRow
                      label={tr("readOnlyMount")}
                      checked={Boolean(mount().read_only)}
                      disabled={!editable()}
                      onChange={(checked) =>
                        mutateDoc((d) => {
                          if (d.container.mounts?.[index()]) d.container.mounts[index()].read_only = checked;
                        })
                      }
                    />
                    <UiButton
                      label={tr("remove")}
                      variant="ghost"
                      size="sm"
                      disabled={!editable()}
                      onPress={() =>
                        mutateDoc((d) => {
                          d.container.mounts?.splice(index(), 1);
                        })
                      }
                    />
                  </UiCard>
                )}
              </Each>
              <UiButton
                label={tr("addMount")}
                variant="secondary"
                size="sm"
                icon="plus"
                disabled={!editable()}
                onPress={() =>
                  mutateDoc((d) => {
                    d.container.mounts = [...(d.container.mounts ?? []), { source: "", target: "", read_only: false }];
                  })
                }
              />
            </View>
          </If>

          <If when={section() === "devices"}>
            <View class="gap-2.5">
              <UiSwitchRow
                label={tr("androidStorage")}
                checked={Boolean(doc().container.android?.storage)}
                disabled={!editable()}
                onChange={(checked) =>
                  mutateDoc((d) => {
                    d.container.android = { ...(d.container.android ?? {}), storage: checked };
                  })
                }
              />
              <UiSwitchRow
                label={tr("gpu")}
                checked={Boolean(doc().container.android?.gpu)}
                disabled={!editable()}
                onChange={(checked) =>
                  mutateDoc((d) => {
                    d.container.android = { ...(d.container.android ?? {}), gpu: checked };
                  })
                }
              />
              <UiSwitchRow
                label={tr("binder")}
                checked={Boolean(doc().container.android?.binder)}
                disabled={!editable()}
                onChange={(checked) =>
                  mutateDoc((d) => {
                    d.container.android = { ...(d.container.android ?? {}), binder: checked };
                  })
                }
              />
              <UiSwitchRow
                label={tr("x11")}
                checked={Boolean(doc().container.android?.termux_x11)}
                disabled={!editable()}
                onChange={(checked) =>
                  mutateDoc((d) => {
                    d.container.android = { ...(d.container.android ?? {}), termux_x11: checked };
                  })
                }
              />
              <UiSwitchRow
                label={tr("virgl")}
                checked={Boolean(doc().container.android?.virgl)}
                disabled={!editable()}
                onChange={(checked) =>
                  mutateDoc((d) => {
                    d.container.android = { ...(d.container.android ?? {}), virgl: checked };
                  })
                }
              />
              <UiSwitchRow
                label={tr("pulse")}
                checked={Boolean(doc().container.android?.pulse_audio)}
                disabled={!editable()}
                onChange={(checked) =>
                  mutateDoc((d) => {
                    d.container.android = { ...(d.container.android ?? {}), pulse_audio: checked };
                  })
                }
              />
              <UiSwitchRow
                label={tr("selinux")}
                checked={Boolean(doc().container.android?.selinux_permissive)}
                disabled={!editable()}
                onChange={(checked) =>
                  mutateDoc((d) => {
                    d.container.android = {
                      ...(d.container.android ?? {}),
                      selinux_permissive: checked,
                    };
                  })
                }
              />
              <UiButton
                label={tr("addDevice")}
                variant="secondary"
                size="sm"
                icon="plus"
                disabled={!editable()}
                onPress={() => {
                  mutateDoc((d) => {
                    d.container.mounts = [
                      ...(d.container.mounts ?? []),
                      { source: "/dev/", target: "/dev/", read_only: false },
                    ];
                  });
                  section.set("mounts");
                }}
              />
            </View>
          </If>

          <If when={section() === "resources"}>
            <UiCard class="gap-3">
              <UiField
                label={tr("memoryLimit")}
                value={String(doc().container.resources?.memory_bytes ?? "")}
                keyboardType="numeric"
                readonly={!editable()}
                onChange={(val) =>
                  mutateDoc((d) => {
                    d.container.resources = d.container.resources ?? {};
                    d.container.resources.memory_bytes = parseMaybeNumber(val);
                  })
                }
              />
              <UiField
                label={tr("cpuQuota")}
                value={String(doc().container.resources?.cpu_quota ?? "")}
                keyboardType="numeric"
                readonly={!editable()}
                onChange={(val) =>
                  mutateDoc((d) => {
                    d.container.resources = d.container.resources ?? {};
                    d.container.resources.cpu_quota = parseMaybeNumber(val);
                  })
                }
              />
              <UiField
                label={tr("cpuPeriod")}
                value={String(doc().container.resources?.cpu_period ?? "")}
                keyboardType="numeric"
                readonly={!editable()}
                onChange={(val) =>
                  mutateDoc((d) => {
                    d.container.resources = d.container.resources ?? {};
                    d.container.resources.cpu_period = parseMaybeNumber(val);
                  })
                }
              />
              <UiField
                label={tr("pidLimit")}
                value={String(doc().container.resources?.pids ?? "")}
                keyboardType="numeric"
                readonly={!editable()}
                onChange={(val) =>
                  mutateDoc((d) => {
                    d.container.resources = d.container.resources ?? {};
                    d.container.resources.pids = parseMaybeNumber(val);
                  })
                }
              />
            </UiCard>
          </If>

          <If when={section() === "json"}>
            <UiCard>
              <UiField
                label={tr("json")}
                value={jsonText()}
                multiline
                monospace
                readonly={!editable()}
                onChange={(val) => {
                  jsonText.set(val);
                  markDirty();
                }}
              />
            </UiCard>
          </If>
        </Scroll>
      </If>

      <View class="gap-2 pt-2 border-t border-border">
        <If when={feedback()}>
          {(msg) => <UiNotice message={msg()} tone="error" />}
        </If>
        <If when={!feedback() && validFlag()}>
          <UiNotice message={tr("validConfig")} tone="success" />
        </If>
        <If when={!feedback() && !validFlag() && isRunning()}>
          <UiNotice message={tr("stopToEdit")} tone="info" />
        </If>

        <View class="flex-row flex-wrap items-center justify-end gap-2">
          <If when={isExisting}>
            <UiButton
              label={tr("deleteConfig")}
              variant="destructive"
              size="sm"
              icon="trash"
              disabled={!writable()}
              onPress={() => deleteConfig().catch(() => {})}
            />
          </If>
          <UiButton
            label={tr("validate")}
            variant="secondary"
            size="sm"
            disabled={!editable()}
            busy={busy()}
            onPress={() => validateConfig().catch(() => {})}
          />
          <UiButton
            label={tr("save")}
            variant="primary"
            size="sm"
            icon="check"
            disabled={!writable()}
            busy={busy()}
            onPress={() => saveConfig().catch(() => {})}
          />
        </View>
      </View>
    </View>
  );
}
