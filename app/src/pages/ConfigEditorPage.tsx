import { platform, signal, View } from "nsh";
import { Input } from "nsh/base";
import {
  Button,
  Card,
  Dialog,
  DropdownPreference,
  HorizontalDivider,
  MiuixText,
  SmallTitle,
  SwitchPreference,
  Tab,
  TabRow,
  TextFieldPreference,
} from "nsh-miuix";
import type { ConfigMutationReply } from "../api/types";
import { tr } from "../i18n";
import {
  canWrite,
  containers,
  errorMessage,
  getClient,
  navigateTo,
  refreshContainers,
  showNotice,
  validContainerName,
} from "../state/store";
import { MiuixBanner, MiuixPage } from "../ui/miuix";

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

const NETWORK_MODE_ITEMS = [
  { value: "host", title: "host" },
  { value: "none", title: "none" },
  { value: "nat", title: "nat" },
  { value: "gateway", title: "gateway" },
  { value: "dhcp", title: "dhcp" },
];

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
  const deleteDialogOpen = signal<boolean>(false);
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
        targetName =
          typeof parsed?.container?.name === "string" ? parsed.container.name.trim() : "";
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

  const performDeleteConfig = async () => {
    const client = getClient();
    if (!client || !props.container || !writable()) return;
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

  return (
    <View class="flex-1 min-h-0 flex-col">
      <MiuixPage
        title={isExisting ? `${tr("config")} · ${props.container}` : tr("createConfig")}
      >
        <TabRow
          variant="contour"
          scrollable
          value={section()}
          accessibilityLabel={tr("config")}
          onChange={(e) => {
            const val = e.value;
            if (
              val === "general" ||
              val === "network" ||
              val === "mounts" ||
              val === "devices" ||
              val === "resources" ||
              val === "json"
            ) {
              switchSection(val);
            }
          }}
        >
          <Tab value="general">{tr("general")}</Tab>
          <Tab value="network">{tr("networkSettings")}</Tab>
          <Tab value="mounts">{tr("mounts")}</Tab>
          <Tab value="devices">{tr("devices")}</Tab>
          <Tab value="resources">{tr("resources")}</Tab>
          <Tab value="json">{tr("json")}</Tab>
        </TabRow>

        <If when={loading()}>
          <Card padded>
            <MiuixText textType="body2" tone="muted">
              {tr("loading")}
            </MiuixText>
          </Card>
        </If>

        <If when={!loading()}>
          <View class="flex-col gap-3">
            <If when={section() === "general"}>
              <Card>
                <TextFieldPreference
                  title={tr("containerName")}
                  value={doc().container.name ?? ""}
                  disabled={isExisting || !editable()}
                  onChange={(e) =>
                    mutateDoc((d) => {
                      d.container.name = e.value;
                    })
                  }
                />
                <HorizontalDivider />
                <TextFieldPreference
                  title={tr("rootfsDir")}
                  value={doc().container.rootfs ?? ""}
                  disabled={!editable()}
                  onChange={(e) =>
                    mutateDoc((d) => {
                      d.container.rootfs = e.value || undefined;
                    })
                  }
                />
                <HorizontalDivider />
                <TextFieldPreference
                  title={tr("rootfsImage")}
                  value={doc().container.rootfs_image ?? ""}
                  disabled={!editable()}
                  onChange={(e) =>
                    mutateDoc((d) => {
                      d.container.rootfs_image = e.value || undefined;
                    })
                  }
                />
                <HorizontalDivider />
                <TextFieldPreference
                  title={tr("hostname")}
                  value={doc().container.hostname ?? ""}
                  disabled={!editable()}
                  onChange={(e) =>
                    mutateDoc((d) => {
                      d.container.hostname = e.value || undefined;
                    })
                  }
                />
                <HorizontalDivider />
                <TextFieldPreference
                  title={tr("initPath")}
                  value={doc().container.init ?? ""}
                  placeholder="/sbin/init"
                  disabled={!editable()}
                  onChange={(e) =>
                    mutateDoc((d) => {
                      d.container.init = e.value || undefined;
                    })
                  }
                />
                <HorizontalDivider />
                <SwitchPreference
                  title={tr("foregroundMode")}
                  checked={Boolean(doc().container.foreground)}
                  disabled={!editable()}
                  onChange={(e) =>
                    mutateDoc((d) => {
                      d.container.foreground = e.checked;
                    })
                  }
                />
                <HorizontalDivider />
                <SwitchPreference
                  title={tr("volatile")}
                  checked={Boolean(doc().container.volatile)}
                  disabled={!editable()}
                  onChange={(e) =>
                    mutateDoc((d) => {
                      d.container.volatile = e.checked;
                    })
                  }
                />
              </Card>
            </If>

            <If when={section() === "network"}>
              <View class="flex-col gap-3">
                <Card>
                  <DropdownPreference
                    title={tr("networkMode")}
                    items={NETWORK_MODE_ITEMS}
                    value={(doc().container.network ?? "host") as NetworkMode}
                    disabled={!editable()}
                    onChange={(e) => {
                      if (
                        e.value === "host" ||
                        e.value === "none" ||
                        e.value === "nat" ||
                        e.value === "gateway" ||
                        e.value === "dhcp"
                      ) {
                        const nextMode = e.value;
                        mutateDoc((d) => {
                          d.container.network = nextMode;
                        });
                      }
                    }}
                  />
                  <HorizontalDivider />
                  <TextFieldPreference
                    title={tr("address")}
                    value={doc().container.network_options?.address ?? ""}
                    disabled={!editable()}
                    onChange={(e) =>
                      mutateDoc((d) => {
                        d.container.network_options = d.container.network_options ?? {};
                        d.container.network_options.address = e.value || undefined;
                      })
                    }
                  />
                  <HorizontalDivider />
                  <TextFieldPreference
                    title={tr("gatewayAddress")}
                    value={doc().container.network_options?.gateway ?? ""}
                    disabled={!editable()}
                    onChange={(e) =>
                      mutateDoc((d) => {
                        d.container.network_options = d.container.network_options ?? {};
                        d.container.network_options.gateway = e.value || undefined;
                      })
                    }
                  />
                  <HorizontalDivider />
                  <TextFieldPreference
                    title={tr("prefix")}
                    value={String(doc().container.network_options?.prefix ?? "")}
                    disabled={!editable()}
                    onChange={(e) =>
                      mutateDoc((d) => {
                        d.container.network_options = d.container.network_options ?? {};
                        d.container.network_options.prefix = parseMaybeNumber(e.value);
                      })
                    }
                  />
                  <HorizontalDivider />
                  <TextFieldPreference
                    title={tr("bridge")}
                    value={doc().container.network_options?.bridge ?? ""}
                    disabled={!editable()}
                    onChange={(e) =>
                      mutateDoc((d) => {
                        d.container.network_options = d.container.network_options ?? {};
                        d.container.network_options.bridge = e.value || undefined;
                      })
                    }
                  />
                  <HorizontalDivider />
                  <TextFieldPreference
                    title={tr("gatewayBridge")}
                    value={doc().container.network_options?.gateway_bridge ?? ""}
                    disabled={!editable()}
                    onChange={(e) =>
                      mutateDoc((d) => {
                        d.container.network_options = d.container.network_options ?? {};
                        d.container.network_options.gateway_bridge = e.value || undefined;
                      })
                    }
                  />
                  <HorizontalDivider />
                  <TextFieldPreference
                    title={tr("dns")}
                    value={(doc().container.network_options?.dns ?? []).join(", ")}
                    disabled={!editable()}
                    onChange={(e) =>
                      mutateDoc((d) => {
                        d.container.network_options = d.container.network_options ?? {};
                        const items = e.value
                          .split(/[,\s]+/)
                          .map((item) => item.trim())
                          .filter(Boolean);
                        d.container.network_options.dns = items.length > 0 ? items : undefined;
                      })
                    }
                  />
                </Card>

                <SmallTitle text={tr("portForwarding")} />
                <Each of={doc().container.network_options?.ports ?? []} key="index">
                  {(port, index) => (
                    <Card>
                      <TextFieldPreference
                        title={tr("hostPort")}
                        value={String(port().host ?? "")}
                        disabled={!editable()}
                        onChange={(e) =>
                          mutateDoc((d) => {
                            const ports = d.container.network_options?.ports;
                            if (ports?.[index()]) ports[index()].host = parseMaybeNumber(e.value);
                          })
                        }
                      />
                      <HorizontalDivider />
                      <TextFieldPreference
                        title={tr("containerPort")}
                        value={String(port().container ?? "")}
                        disabled={!editable()}
                        onChange={(e) =>
                          mutateDoc((d) => {
                            const ports = d.container.network_options?.ports;
                            if (ports?.[index()]) {
                              ports[index()].container = parseMaybeNumber(e.value);
                            }
                          })
                        }
                      />
                      <HorizontalDivider />
                      <SwitchPreference
                        title={tr("udp")}
                        checked={port().protocol === "udp"}
                        disabled={!editable()}
                        onChange={(e) =>
                          mutateDoc((d) => {
                            const ports = d.container.network_options?.ports;
                            if (ports?.[index()]) {
                              ports[index()].protocol = e.checked ? "udp" : "tcp";
                            }
                          })
                        }
                      />
                      <HorizontalDivider />
                      <View class="px-4 py-2.5 flex-row justify-end">
                        <Button
                          variant="ghost"
                          size="sm"
                          disabled={!editable()}
                          onPress={() =>
                            mutateDoc((d) => {
                              d.container.network_options?.ports?.splice(index(), 1);
                            })
                          }
                        >
                          {tr("remove")}
                        </Button>
                      </View>
                    </Card>
                  )}
                </Each>

                <View class="flex-row">
                  <Button
                    variant="default"
                    size="sm"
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
                  >
                    {tr("addPort")}
                  </Button>
                </View>
              </View>
            </If>

            <If when={section() === "mounts"}>
              <View class="flex-col gap-3">
                <Each of={doc().container.mounts ?? []} key="index">
                  {(mount, index) => (
                    <Card>
                      <TextFieldPreference
                        title={tr("mountSource")}
                        value={mount().source ?? ""}
                        disabled={!editable()}
                        onChange={(e) =>
                          mutateDoc((d) => {
                            if (d.container.mounts?.[index()]) {
                              d.container.mounts[index()].source = e.value;
                            }
                          })
                        }
                      />
                      <HorizontalDivider />
                      <TextFieldPreference
                        title={tr("mountTarget")}
                        value={mount().target ?? ""}
                        disabled={!editable()}
                        onChange={(e) =>
                          mutateDoc((d) => {
                            if (d.container.mounts?.[index()]) {
                              d.container.mounts[index()].target = e.value;
                            }
                          })
                        }
                      />
                      <HorizontalDivider />
                      <SwitchPreference
                        title={tr("readOnlyMount")}
                        checked={Boolean(mount().read_only)}
                        disabled={!editable()}
                        onChange={(e) =>
                          mutateDoc((d) => {
                            if (d.container.mounts?.[index()]) {
                              d.container.mounts[index()].read_only = e.checked;
                            }
                          })
                        }
                      />
                      <HorizontalDivider />
                      <View class="px-4 py-2.5 flex-row justify-end">
                        <Button
                          variant="ghost"
                          size="sm"
                          disabled={!editable()}
                          onPress={() =>
                            mutateDoc((d) => {
                              d.container.mounts?.splice(index(), 1);
                            })
                          }
                        >
                          {tr("remove")}
                        </Button>
                      </View>
                    </Card>
                  )}
                </Each>
                <View class="flex-row">
                  <Button
                    variant="default"
                    size="sm"
                    disabled={!editable()}
                    onPress={() =>
                      mutateDoc((d) => {
                        d.container.mounts = [
                          ...(d.container.mounts ?? []),
                          { source: "", target: "", read_only: false },
                        ];
                      })
                    }
                  >
                    {tr("addMount")}
                  </Button>
                </View>
              </View>
            </If>

            <If when={section() === "devices"}>
              <View class="flex-col gap-3">
                <SmallTitle text={tr("androidIntegrations")} />
                <Card>
                  <SwitchPreference
                    title={tr("androidStorage")}
                    checked={Boolean(doc().container.android?.storage)}
                    disabled={!editable()}
                    onChange={(e) =>
                      mutateDoc((d) => {
                        d.container.android = { ...(d.container.android ?? {}), storage: e.checked };
                      })
                    }
                  />
                  <HorizontalDivider />
                  <SwitchPreference
                    title={tr("gpu")}
                    checked={Boolean(doc().container.android?.gpu)}
                    disabled={!editable()}
                    onChange={(e) =>
                      mutateDoc((d) => {
                        d.container.android = { ...(d.container.android ?? {}), gpu: e.checked };
                      })
                    }
                  />
                  <HorizontalDivider />
                  <SwitchPreference
                    title={tr("binder")}
                    checked={Boolean(doc().container.android?.binder)}
                    disabled={!editable()}
                    onChange={(e) =>
                      mutateDoc((d) => {
                        d.container.android = { ...(d.container.android ?? {}), binder: e.checked };
                      })
                    }
                  />
                  <HorizontalDivider />
                  <SwitchPreference
                    title={tr("x11")}
                    checked={Boolean(doc().container.android?.termux_x11)}
                    disabled={!editable()}
                    onChange={(e) =>
                      mutateDoc((d) => {
                        d.container.android = {
                          ...(d.container.android ?? {}),
                          termux_x11: e.checked,
                        };
                      })
                    }
                  />
                  <HorizontalDivider />
                  <SwitchPreference
                    title={tr("virgl")}
                    checked={Boolean(doc().container.android?.virgl)}
                    disabled={!editable()}
                    onChange={(e) =>
                      mutateDoc((d) => {
                        d.container.android = { ...(d.container.android ?? {}), virgl: e.checked };
                      })
                    }
                  />
                  <HorizontalDivider />
                  <SwitchPreference
                    title={tr("pulse")}
                    checked={Boolean(doc().container.android?.pulse_audio)}
                    disabled={!editable()}
                    onChange={(e) =>
                      mutateDoc((d) => {
                        d.container.android = {
                          ...(d.container.android ?? {}),
                          pulse_audio: e.checked,
                        };
                      })
                    }
                  />
                  <HorizontalDivider />
                  <SwitchPreference
                    title={tr("selinux")}
                    checked={Boolean(doc().container.android?.selinux_permissive)}
                    disabled={!editable()}
                    onChange={(e) =>
                      mutateDoc((d) => {
                        d.container.android = {
                          ...(d.container.android ?? {}),
                          selinux_permissive: e.checked,
                        };
                      })
                    }
                  />
                </Card>

                <View class="flex-row">
                  <Button
                    variant="default"
                    size="sm"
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
                  >
                    {tr("addDevice")}
                  </Button>
                </View>
              </View>
            </If>

            <If when={section() === "resources"}>
              <Card>
                <TextFieldPreference
                  title={tr("memoryLimit")}
                  value={String(doc().container.resources?.memory_bytes ?? "")}
                  disabled={!editable()}
                  onChange={(e) =>
                    mutateDoc((d) => {
                      d.container.resources = d.container.resources ?? {};
                      d.container.resources.memory_bytes = parseMaybeNumber(e.value);
                    })
                  }
                />
                <HorizontalDivider />
                <TextFieldPreference
                  title={tr("cpuQuota")}
                  value={String(doc().container.resources?.cpu_quota ?? "")}
                  disabled={!editable()}
                  onChange={(e) =>
                    mutateDoc((d) => {
                      d.container.resources = d.container.resources ?? {};
                      d.container.resources.cpu_quota = parseMaybeNumber(e.value);
                    })
                  }
                />
                <HorizontalDivider />
                <TextFieldPreference
                  title={tr("cpuPeriod")}
                  value={String(doc().container.resources?.cpu_period ?? "")}
                  disabled={!editable()}
                  onChange={(e) =>
                    mutateDoc((d) => {
                      d.container.resources = d.container.resources ?? {};
                      d.container.resources.cpu_period = parseMaybeNumber(e.value);
                    })
                  }
                />
                <HorizontalDivider />
                <TextFieldPreference
                  title={tr("pidLimit")}
                  value={String(doc().container.resources?.pids ?? "")}
                  disabled={!editable()}
                  onChange={(e) =>
                    mutateDoc((d) => {
                      d.container.resources = d.container.resources ?? {};
                      d.container.resources.pids = parseMaybeNumber(e.value);
                    })
                  }
                />
              </Card>
            </If>

            <If when={section() === "json"}>
              <Card padded>
                <View class="gap-2">
                  <MiuixText textType="footnote1" tone="muted" weight="semibold">
                    {tr("json")}
                  </MiuixText>
                  <Input
                    value={jsonText()}
                    multiline
                    readonly={!editable()}
                    autoCapitalize="none"
                    autoCorrect={false}
                    accessibilityLabel={tr("json")}
                    onChange={(e) => {
                      jsonText.set(e.value);
                      markDirty();
                    }}
                    class="min-h-64 rounded-[12px] border border-border bg-background px-3 py-2.5 text-xs font-mono text-foreground"
                  />
                </View>
              </Card>
            </If>
          </View>
        </If>

        <If when={feedback()}>
          {(msg) => <MiuixBanner message={msg()} tone="error" />}
        </If>
        <If when={!feedback() && validFlag()}>
          <MiuixBanner message={tr("validConfig")} tone="success" />
        </If>
        <If when={!feedback() && !validFlag() && isRunning()}>
          <MiuixBanner message={tr("stopToEdit")} tone="info" />
        </If>

        <Card padded>
          <View class="flex-row flex-wrap items-center justify-end gap-2">
            <If when={isExisting}>
              <Button
                variant="destructive"
                size="sm"
                disabled={!writable()}
                onPress={() => deleteDialogOpen.set(true)}
              >
                {tr("deleteConfig")}
              </Button>
            </If>
            <Button
              variant="default"
              size="sm"
              disabled={!editable()}
              loading={busy()}
              onPress={() => validateConfig().catch(() => {})}
            >
              {tr("validate")}
            </Button>
            <Button
              variant="primary"
              size="sm"
              disabled={!writable()}
              loading={busy()}
              onPress={() => saveConfig().catch(() => {})}
            >
              {tr("save")}
            </Button>
          </View>
        </Card>
      </MiuixPage>

      <Dialog
        open={deleteDialogOpen()}
        title={
          props.container ? tr("confirmDeleteConfig", { name: props.container }) : undefined
        }
        cancelText={tr("cancel")}
        confirmText={tr("deleteConfig")}
        destructive
        centerInContent={platform.desktop}
        onOpenChange={(e) => deleteDialogOpen.set(e.open)}
        onCancel={() => deleteDialogOpen.set(false)}
        onConfirm={() => {
          deleteDialogOpen.set(false);
          performDeleteConfig().catch(() => {});
        }}
      />
    </View>
  );
}
