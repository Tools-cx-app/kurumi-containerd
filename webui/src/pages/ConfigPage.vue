<!-- Copyright (C) 2026 Tools-cx-app -->
<!-- SPDX-License-Identifier: GPL-v3-only -->

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import {
  MiuixButton,
  MiuixCard,
  MiuixDialog,
  MiuixIcon,
  MiuixIconButton,
  MiuixInput,
  MiuixSmallTitle,
  MiuixSwitchPreference,
  MiuixTabRow,
  MiuixText,
} from "miuix-vue";
import { Add, Delete } from "miuix-vue/icons";
import {
  ApiError,
  validContainerName,
  type ConfigValidation,
} from "../api/types";
import { getApiClient, openPage, reportError, session } from "../store/session";
import { t } from "../i18n";

const props = defineProps<{
  name: string | null;
}>();

type Section = "general" | "network" | "mounts" | "devices" | "resources" | "json";
const SECTION_KEYS: Section[] = ["general", "network", "mounts", "devices", "resources", "json"];
const NETWORK_MODES = ["host", "none", "nat", "gateway", "dhcp"] as const;

type JsonObject = Record<string, unknown>;

const loading = ref(true);
const busy = ref(false);
const valid = ref(false);
const errorMessage = ref<string | null>(null);
const confirmDelete = ref(false);

const sectionIndex = ref(0);
const section = computed<Section>(() => SECTION_KEYS[sectionIndex.value] ?? "general");

const previous = ref<JsonObject | null>(null);
const draft = ref<JsonObject>({ runtime: {}, container: { name: "" } });
const jsonText = ref("");

const sectionTabs = computed(() => [
  t("general"),
  t("network-settings"),
  t("mounts"),
  t("devices"),
  t("resources"),
  t("json"),
]);

const existingName = computed<string | null>(() => {
  const container = previous.value?.container as JsonObject | undefined;
  return typeof container?.name === "string" ? container.name : null;
});

const containerRunning = computed(() =>
  Boolean(
    existingName.value &&
      session.containers?.some((c) => c.name === existingName.value && c.active),
  ),
);

const editable = computed(() => !session.readOnly && !busy.value && !loading.value);
const writable = computed(() => editable.value && !containerRunning.value);

function isPlainObject(value: unknown): value is JsonObject {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function formCompatible(value: unknown): boolean {
  if (!isPlainObject(value)) return false;
  const container = value.container;
  if (!isPlainObject(container)) return false;
  for (const key of ["network_options", "android", "resources"]) {
    const field = container[key];
    if (field !== undefined && !isPlainObject(field)) return false;
  }
  const mounts = container.mounts;
  if (mounts !== undefined && (!Array.isArray(mounts) || !mounts.every(isPlainObject))) {
    return false;
  }
  const net = container.network_options as JsonObject | undefined;
  const ports = net?.ports;
  if (ports !== undefined && (!Array.isArray(ports) || !ports.every(isPlainObject))) {
    return false;
  }
  return true;
}

function markChanged() {
  valid.value = false;
  errorMessage.value = null;
}

function containerObj(): JsonObject {
  if (!isPlainObject(draft.value.container)) {
    draft.value.container = {};
  }
  return draft.value.container as JsonObject;
}

function ensureSubObject(parent: JsonObject, key: string): JsonObject {
  if (!isPlainObject(parent[key])) {
    parent[key] = {};
  }
  return parent[key] as JsonObject;
}

function getField(group: "container" | "network" | "android" | "resources", key: string): unknown {
  const c = containerObj();
  if (group === "container") return c[key];
  const subKey = group === "network" ? "network_options" : group;
  const sub = c[subKey];
  return isPlainObject(sub) ? sub[key] : undefined;
}

function setField(group: "container" | "network" | "android" | "resources", key: string, value: unknown) {
  if (!editable.value) return;
  markChanged();
  const c = containerObj();
  const target =
    group === "container"
      ? c
      : ensureSubObject(c, group === "network" ? "network_options" : group);
  if (value === null || value === undefined || value === "") {
    delete target[key];
  } else {
    target[key] = value;
  }
}

function stringValue(group: "container" | "network" | "android" | "resources", key: string): string {
  const v = getField(group, key);
  if (v === undefined || v === null) return "";
  return String(v);
}

function setNumberField(group: "container" | "network" | "resources", key: string, text: string) {
  const trimmed = text.trim();
  if (!trimmed) {
    setField(group, key, null);
  } else if (/^\d+$/.test(trimmed)) {
    setField(group, key, Number(trimmed));
  } else {
    setField(group, key, trimmed);
  }
}

function boolValue(group: "container" | "android", key: string): boolean {
  return getField(group, key) === true;
}

const dnsText = computed({
  get: () => {
    const val = getField("network", "dns");
    if (Array.isArray(val)) return val.map(String).join(", ");
    return val == null ? "" : String(val);
  },
  set: (text: string) => {
    const parts = text
      .split(/[,\s]+/)
      .map((s) => s.trim())
      .filter(Boolean);
    setField("network", "dns", parts);
  },
});

const networkModeIndex = computed({
  get: () => {
    const mode = String(getField("container", "network") ?? "host");
    const idx = NETWORK_MODES.indexOf(mode as (typeof NETWORK_MODES)[number]);
    return idx >= 0 ? idx : 0;
  },
  set: (idx: number) => {
    const mode = NETWORK_MODES[idx] ?? "host";
    setField("container", "network", mode);
  },
});

const portsList = computed<JsonObject[]>(() => {
  const net = containerObj().network_options;
  if (!isPlainObject(net) || !Array.isArray(net.ports)) return [];
  return net.ports as JsonObject[];
});

const mountsList = computed<JsonObject[]>(() => {
  const m = containerObj().mounts;
  return Array.isArray(m) ? (m as JsonObject[]) : [];
});

function addPort() {
  if (!editable.value) return;
  markChanged();
  const net = ensureSubObject(containerObj(), "network_options");
  if (!Array.isArray(net.ports)) net.ports = [];
  (net.ports as JsonObject[]).push({ protocol: "tcp" });
}

function removePort(index: number) {
  if (!editable.value) return;
  markChanged();
  const net = containerObj().network_options;
  if (isPlainObject(net) && Array.isArray(net.ports)) {
    net.ports.splice(index, 1);
  }
}

function setPortField(index: number, key: "host" | "container" | "protocol", value: string | boolean) {
  if (!editable.value) return;
  markChanged();
  const row = portsList.value[index];
  if (!row) return;
  if (key === "protocol") {
    row.protocol = value ? "udp" : "tcp";
  } else {
    const text = String(value).trim();
    if (!text) {
      delete row[key];
    } else if (/^\d+$/.test(text)) {
      row[key] = Number(text);
    } else {
      row[key] = text;
    }
  }
}

function addMount(source = "", target = "") {
  if (!editable.value) return;
  markChanged();
  const c = containerObj();
  if (!Array.isArray(c.mounts)) c.mounts = [];
  const item: JsonObject = {};
  if (source) item.source = source;
  if (target) item.target = target;
  (c.mounts as JsonObject[]).push(item);
}

function addDeviceMount() {
  addMount("/dev/", "/dev/");
  handleSwitchTab(SECTION_KEYS.indexOf("mounts"));
}

function removeMount(index: number) {
  if (!editable.value) return;
  markChanged();
  const c = containerObj();
  if (Array.isArray(c.mounts)) {
    c.mounts.splice(index, 1);
  }
}

function setMountField(index: number, key: "source" | "target" | "read_only", value: string | boolean) {
  if (!editable.value) return;
  markChanged();
  const row = mountsList.value[index];
  if (!row) return;
  if (key === "read_only") {
    row.read_only = Boolean(value);
  } else if (!String(value)) {
    delete row[key];
  } else {
    row[key] = String(value);
  }
}

function handleSwitchTab(nextIndex: number) {
  if (nextIndex === sectionIndex.value || busy.value) return;
  const nextSection = SECTION_KEYS[nextIndex];
  if (nextSection === "json") {
    jsonText.value = JSON.stringify(draft.value, null, 2);
  } else if (section.value === "json") {
    try {
      const parsed = JSON.parse(jsonText.value) as unknown;
      if (!formCompatible(parsed)) {
        errorMessage.value = t("config-shape");
        return;
      }
      draft.value = parsed as JsonObject;
      errorMessage.value = null;
    } catch (err) {
      errorMessage.value = err instanceof Error ? err.message : t("config-shape");
      return;
    }
  }
  sectionIndex.value = nextIndex;
}

async function loadConfig(name: string | null) {
  const api = getApiClient();
  if (!api) return;
  loading.value = true;
  valid.value = false;
  errorMessage.value = null;
  sectionIndex.value = 0;

  try {
    if (name) {
      const loaded = await api.get<JsonObject>(`configs/${encodeURIComponent(name)}`);
      previous.value = structuredClone(loaded);
      draft.value = structuredClone(loaded);
    } else {
      previous.value = null;
      draft.value = { runtime: {}, container: { name: "" } };
    }
    if (!formCompatible(draft.value)) {
      jsonText.value = JSON.stringify(draft.value, null, 2);
      sectionIndex.value = SECTION_KEYS.indexOf("json");
    }
  } catch (err) {
    reportError(err);
  } finally {
    loading.value = false;
  }
}

watch(
  () => props.name,
  (next) => {
    void loadConfig(next);
  },
  { immediate: true },
);

function resolveTargetName(source: string | undefined): string {
  if (existingName.value) return existingName.value;
  let obj: unknown = draft.value;
  if (section.value === "json") {
    obj = JSON.parse(source ?? "");
  }
  const name = isPlainObject(obj) && isPlainObject(obj.container) ? obj.container.name : "";
  if (typeof name !== "string" || !validContainerName(name)) {
    throw new Error(t("invalid-name"));
  }
  return name;
}

async function submit(action: "validate" | "save" | "delete") {
  const api = getApiClient();
  if (!api || !editable.value) return;
  if (action !== "validate" && !writable.value) return;

  session.notice = null;
  valid.value = false;
  errorMessage.value = null;

  let source: string | undefined;
  let targetName: string;
  try {
    if (action !== "delete") {
      source = section.value === "json" ? jsonText.value : JSON.stringify(draft.value);
    }
    targetName = resolveTargetName(source);
  } catch (err) {
    errorMessage.value = err instanceof Error ? err.message : t("invalid-name");
    return;
  }

  const encoded = encodeURIComponent(targetName);
  let method: "POST" | "PUT" | "DELETE";
  let path = `configs/${encoded}`;
  const payload: Record<string, unknown> = {};

  if (action === "delete") {
    if (!previous.value) {
      errorMessage.value = t("missing");
      return;
    }
    method = "DELETE";
    payload.previous = previous.value;
  } else if (action === "validate") {
    method = "POST";
    path = `configs/${encoded}/validate`;
    payload.source = source;
  } else if (previous.value) {
    method = "PUT";
    payload.previous = previous.value;
    payload.source = source;
  } else {
    method = "POST";
    payload.source = source;
  }

  busy.value = true;
  try {
    const result = await api.json<ConfigValidation>(method, path, payload);
    valid.value = Boolean(result.valid);
    errorMessage.value = result.error ?? null;
    if (result.valid && action !== "validate") {
      openPage({ kind: "containers" });
    }
  } catch (err) {
    if (err instanceof ApiError && err.code === "conflict") {
      reportError(err, "config-conflict");
    } else {
      reportError(err);
    }
  } finally {
    busy.value = false;
  }
}

const ANDROID_FLAGS: Array<[string, Parameters<typeof t>[0]]> = [
  ["storage", "android-storage"],
  ["gpu", "gpu"],
  ["binder", "binder"],
  ["termux_x11", "x11"],
  ["virgl", "virgl"],
  ["pulse_audio", "pulse"],
  ["selinux_permissive", "selinux"],
];
</script>

<template>
  <div class="kd-container">
    <MiuixText
      v-if="loading && !session.notice"
      type="body2"
      color="var(--m-color-on-surface-variant-summary)"
    >
      {{ t("loading") }}
    </MiuixText>

    <template v-else>
      <div class="kd-tab-scroll">
        <MiuixTabRow
          :model-value="sectionIndex"
          :tabs="sectionTabs"
          contour
          @update:model-value="handleSwitchTab"
        />
      </div>

      <!-- General -->
      <MiuixCard v-if="section === 'general'">
        <div class="kd-card-body">
          <div class="kd-field">
            <span class="kd-field-label">{{ t("container-name") }}</span>
            <MiuixInput
              :model-value="stringValue('container', 'name')"
              :placeholder="t('container-name')"
              :readonly="!editable || existingName !== null"
              @update:model-value="setField('container', 'name', $event)"
            />
          </div>
          <div class="kd-field">
            <span class="kd-field-label">{{ t("rootfs-dir") }}</span>
            <MiuixInput
              :model-value="stringValue('container', 'rootfs')"
              :placeholder="t('rootfs-dir')"
              :readonly="!editable"
              @update:model-value="setField('container', 'rootfs', $event)"
            />
          </div>
          <div class="kd-field">
            <span class="kd-field-label">{{ t("rootfs-image") }}</span>
            <MiuixInput
              :model-value="stringValue('container', 'rootfs_image')"
              :placeholder="t('rootfs-image')"
              :readonly="!editable"
              @update:model-value="setField('container', 'rootfs_image', $event)"
            />
          </div>
          <div class="kd-field">
            <span class="kd-field-label">{{ t("hostname") }}</span>
            <MiuixInput
              :model-value="stringValue('container', 'hostname')"
              :placeholder="t('hostname')"
              :readonly="!editable"
              @update:model-value="setField('container', 'hostname', $event)"
            />
          </div>
          <div class="kd-field">
            <span class="kd-field-label">{{ t("init-path") }}</span>
            <MiuixInput
              :model-value="stringValue('container', 'init')"
              :placeholder="t('init-path')"
              :readonly="!editable"
              @update:model-value="setField('container', 'init', $event)"
            />
          </div>
          <MiuixSwitchPreference
            :model-value="boolValue('container', 'foreground')"
            :title="t('foreground-mode')"
            :disabled="!editable"
            @update:model-value="setField('container', 'foreground', $event)"
          />
          <MiuixSwitchPreference
            :model-value="boolValue('container', 'volatile')"
            :title="t('volatile')"
            :disabled="!editable"
            @update:model-value="setField('container', 'volatile', $event)"
          />
        </div>
      </MiuixCard>

      <!-- Network -->
      <template v-else-if="section === 'network'">
        <MiuixCard>
          <div class="kd-card-body">
            <MiuixText type="footnote1" color="var(--m-color-on-surface-variant-summary)">
              {{ t("network-mode") }}
            </MiuixText>
            <div class="kd-tab-scroll">
              <MiuixTabRow
                v-model="networkModeIndex"
                :tabs="[...NETWORK_MODES]"
                contour
              />
            </div>
            <div class="kd-field">
              <span class="kd-field-label">{{ t("address") }}</span>
              <MiuixInput
                :model-value="stringValue('network', 'address')"
                :placeholder="t('address')"
                :readonly="!editable"
                @update:model-value="setField('network', 'address', $event)"
              />
            </div>
            <div class="kd-field">
              <span class="kd-field-label">{{ t("gateway-address") }}</span>
              <MiuixInput
                :model-value="stringValue('network', 'gateway')"
                :placeholder="t('gateway-address')"
                :readonly="!editable"
                @update:model-value="setField('network', 'gateway', $event)"
              />
            </div>
            <div class="kd-field">
              <span class="kd-field-label">{{ t("prefix") }}</span>
              <MiuixInput
                :model-value="stringValue('network', 'prefix')"
                :placeholder="t('prefix')"
                :readonly="!editable"
                @update:model-value="setNumberField('network', 'prefix', $event)"
              />
            </div>
            <div class="kd-field">
              <span class="kd-field-label">{{ t("bridge") }}</span>
              <MiuixInput
                :model-value="stringValue('network', 'bridge')"
                :placeholder="t('bridge')"
                :readonly="!editable"
                @update:model-value="setField('network', 'bridge', $event)"
              />
            </div>
            <div class="kd-field">
              <span class="kd-field-label">{{ t("gateway-bridge") }}</span>
              <MiuixInput
                :model-value="stringValue('network', 'gateway_bridge')"
                :placeholder="t('gateway-bridge')"
                :readonly="!editable"
                @update:model-value="setField('network', 'gateway_bridge', $event)"
              />
            </div>
            <div class="kd-field">
              <span class="kd-field-label">{{ t("dns") }}</span>
              <MiuixInput
                v-model="dnsText"
                :placeholder="t('dns')"
                :readonly="!editable"
              />
            </div>
          </div>
        </MiuixCard>

        <MiuixSmallTitle :text="t('port-forwarding')" />

        <MiuixCard v-for="(port, idx) in portsList" :key="`port-${idx}`">
          <div class="kd-card-body">
            <div class="kd-field">
              <span class="kd-field-label">{{ t("host-port") }}</span>
              <MiuixInput
                :model-value="port.host == null ? '' : String(port.host)"
                :placeholder="t('host-port')"
                :readonly="!editable"
                @update:model-value="setPortField(idx, 'host', $event)"
              />
            </div>
            <div class="kd-field">
              <span class="kd-field-label">{{ t("container-port") }}</span>
              <MiuixInput
                :model-value="port.container == null ? '' : String(port.container)"
                :placeholder="t('container-port')"
                :readonly="!editable"
                @update:model-value="setPortField(idx, 'container', $event)"
              />
            </div>
            <MiuixSwitchPreference
              :model-value="port.protocol === 'udp'"
              :title="t('udp')"
              :disabled="!editable"
              @update:model-value="setPortField(idx, 'protocol', $event)"
            />
            <div class="kd-row">
              <MiuixButton type="default" :disabled="!editable" @click="removePort(idx)">
                {{ t("remove") }}
              </MiuixButton>
            </div>
          </div>
        </MiuixCard>

        <MiuixButton type="default" :disabled="!editable" @click="addPort">
          <span class="kd-row" style="gap: 6px">
            <MiuixIcon :icon="Add" :size="18" />
            <span>{{ t("add-port") }}</span>
          </span>
        </MiuixButton>
      </template>

      <!-- Mounts -->
      <template v-else-if="section === 'mounts'">
        <MiuixCard v-if="mountsList.length === 0">
          <div class="kd-card-body">
            <MiuixText type="body2" color="var(--m-color-on-surface-variant-summary)">
              {{ t("no-mounts") }}
            </MiuixText>
          </div>
        </MiuixCard>

        <MiuixCard v-for="(mount, idx) in mountsList" :key="`mount-${idx}`">
          <div class="kd-card-body">
            <div class="kd-field">
              <span class="kd-field-label">{{ t("mount-source") }}</span>
              <MiuixInput
                :model-value="mount.source == null ? '' : String(mount.source)"
                :placeholder="t('mount-source')"
                :readonly="!editable"
                @update:model-value="setMountField(idx, 'source', $event)"
              />
            </div>
            <div class="kd-field">
              <span class="kd-field-label">{{ t("mount-target") }}</span>
              <MiuixInput
                :model-value="mount.target == null ? '' : String(mount.target)"
                :placeholder="t('mount-target')"
                :readonly="!editable"
                @update:model-value="setMountField(idx, 'target', $event)"
              />
            </div>
            <MiuixSwitchPreference
              :model-value="mount.read_only === true"
              :title="t('read-only')"
              :disabled="!editable"
              @update:model-value="setMountField(idx, 'read_only', $event)"
            />
            <div class="kd-row">
              <MiuixButton type="default" :disabled="!editable" @click="removeMount(idx)">
                {{ t("remove") }}
              </MiuixButton>
            </div>
          </div>
        </MiuixCard>

        <MiuixButton type="default" :disabled="!editable" @click="addMount()">
          <span class="kd-row" style="gap: 6px">
            <MiuixIcon :icon="Add" :size="18" />
            <span>{{ t("add-mount") }}</span>
          </span>
        </MiuixButton>
      </template>

      <!-- Devices -->
      <template v-else-if="section === 'devices'">
        <MiuixCard>
          <div class="kd-card-body kd-card-body--tight">
            <MiuixSwitchPreference
              v-for="[fieldKey, labelKey] in ANDROID_FLAGS"
              :key="fieldKey"
              :model-value="boolValue('android', fieldKey)"
              :title="t(labelKey)"
              :disabled="!editable"
              @update:model-value="setField('android', fieldKey, $event)"
            />
          </div>
        </MiuixCard>

        <MiuixButton type="default" :disabled="!editable" @click="addDeviceMount">
          <span class="kd-row" style="gap: 6px">
            <MiuixIcon :icon="Add" :size="18" />
            <span>{{ t("add-device") }}</span>
          </span>
        </MiuixButton>
      </template>

      <!-- Resources -->
      <MiuixCard v-else-if="section === 'resources'">
        <div class="kd-card-body">
          <div class="kd-field">
            <span class="kd-field-label">{{ t("memory-limit") }}</span>
            <MiuixInput
              :model-value="stringValue('resources', 'memory_bytes')"
              :placeholder="t('memory-limit')"
              :readonly="!editable"
              @update:model-value="setNumberField('resources', 'memory_bytes', $event)"
            />
          </div>
          <div class="kd-field">
            <span class="kd-field-label">{{ t("cpu-quota") }}</span>
            <MiuixInput
              :model-value="stringValue('resources', 'cpu_quota')"
              :placeholder="t('cpu-quota')"
              :readonly="!editable"
              @update:model-value="setNumberField('resources', 'cpu_quota', $event)"
            />
          </div>
          <div class="kd-field">
            <span class="kd-field-label">{{ t("cpu-period") }}</span>
            <MiuixInput
              :model-value="stringValue('resources', 'cpu_period')"
              :placeholder="t('cpu-period')"
              :readonly="!editable"
              @update:model-value="setNumberField('resources', 'cpu_period', $event)"
            />
          </div>
          <div class="kd-field">
            <span class="kd-field-label">{{ t("pid-limit") }}</span>
            <MiuixInput
              :model-value="stringValue('resources', 'pids')"
              :placeholder="t('pid-limit')"
              :readonly="!editable"
              @update:model-value="setNumberField('resources', 'pids', $event)"
            />
          </div>
        </div>
      </MiuixCard>

      <!-- JSON -->
      <MiuixCard v-else>
        <div class="kd-card-body">
          <textarea
            v-model="jsonText"
            class="kd-textarea"
            :readonly="!editable"
            spellcheck="false"
            :aria-label="t('json')"
            @input="markChanged"
          />
        </div>
      </MiuixCard>

      <!-- Controls -->
      <MiuixCard>
        <div class="kd-card-body">
          <div v-if="errorMessage" class="kd-error-text">{{ errorMessage }}</div>
          <div v-else-if="busy" class="kd-muted">{{ t("working") }}</div>
          <div v-else-if="valid" class="kd-success-text">{{ t("valid-config") }}</div>
          <div v-else-if="containerRunning" class="kd-muted">{{ t("stop-to-edit") }}</div>

          <div class="kd-row kd-row--between">
            <div>
              <MiuixIconButton
                v-if="existingName"
                :disabled="!writable"
                :aria-label="t('delete-config')"
                @click="confirmDelete = true"
              >
                <MiuixIcon :icon="Delete" :size="20" color="var(--kd-danger)" />
              </MiuixIconButton>
            </div>
            <div class="kd-row">
              <MiuixButton type="default" :disabled="!editable" @click="submit('validate')">
                {{ t("validate") }}
              </MiuixButton>
              <MiuixButton type="primary" :disabled="!writable" @click="submit('save')">
                {{ t("save") }}
              </MiuixButton>
            </div>
          </div>
        </div>
      </MiuixCard>

      <MiuixDialog
        v-model="confirmDelete"
        :title="existingName ? t('confirm-delete-config', { name: existingName }) : ''"
      >
        <div class="kd-dialog-actions">
          <MiuixButton type="default" @click="confirmDelete = false">
            {{ t("cancel") }}
          </MiuixButton>
          <MiuixButton
            class="kd-danger-btn"
            type="primary"
            :disabled="!writable"
            @click="
              confirmDelete = false;
              submit('delete');
            "
          >
            {{ t("delete-config") }}
          </MiuixButton>
        </div>
      </MiuixDialog>
    </template>
  </div>
</template>
