<!-- Copyright (C) 2026 Tools-cx-app -->
<!-- SPDX-License-Identifier: GPL-v3-only -->

<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { MiuixButton, MiuixCard, MiuixInput, MiuixTabRow, MiuixText } from "miuix-vue";
import StatusBadge from "../components/StatusBadge.vue";
import {
  ApiError,
  type ServiceManager,
  type ServiceReply,
  type ServiceUnit,
  type ServicectlSummary,
} from "../api/types";
import { getApiClient, openPage, reportError, session } from "../store/session";
import { t } from "../i18n";

const props = defineProps<{
  name: string;
  manager: ServiceManager;
}>();

const MANAGERS: ServiceManager[] = ["servicectl", "openrc", "systemd"];
const MANAGER_LABELS = ["servicectl", "OpenRC", "systemd"];

const loading = ref(true);
const busy = ref(false);
const query = ref("");
const units = ref<ServiceUnit[]>([]);
const selectedUnit = ref<string | null>(null);
const summary = ref<ServicectlSummary | null>(null);
const message = ref("");

const tabIndex = computed({
  get: () => {
    const idx = MANAGERS.indexOf(props.manager);
    return idx >= 0 ? idx : 0;
  },
  set: (idx: number) => {
    const next = MANAGERS[idx] ?? "servicectl";
    if (next !== props.manager) {
      openPage({ kind: "services", name: props.name, manager: next });
    }
  },
});

const controlsEnabled = computed(() => !session.readOnly && !busy.value && !loading.value);

const filteredUnits = computed(() => {
  const q = query.value.trim().toLowerCase();
  if (!q) return units.value;
  return units.value.filter((u) => u.unit.toLowerCase().includes(q));
});

function formatReplyMessage(reply: ServiceReply, manager: ServiceManager): string {
  if (reply.status === 126 || reply.status === 127) {
    if (manager === "servicectl") return t("no-servicectl");
    if (manager === "openrc") return t("no-openrc");
    return t("no-systemd");
  }
  const trimmed = reply.output.trim().slice(0, 2048);
  if (!trimmed) {
    return `${t("exit-code")} ${reply.status}`;
  }
  if (reply.status === 0) {
    return trimmed;
  }
  return `${t("exit-code")} ${reply.status} · ${trimmed}`;
}

function validUnitName(unit: string, manager: ServiceManager): boolean {
  if (
    unit.length === 0 ||
    unit.length > 255 ||
    !/^[A-Za-z0-9][A-Za-z0-9._@:-]*$/.test(unit)
  ) {
    return false;
  }
  if (manager === "systemd" && !unit.endsWith(".service")) {
    return false;
  }
  return true;
}

async function callService(action: string, unit?: string): Promise<ServiceReply> {
  const api = getApiClient();
  if (!api) throw new ApiError("unauthorized");
  return api.post<ServiceReply>(`containers/${encodeURIComponent(props.name)}/services`, {
    manager: props.manager,
    action,
    unit: unit ?? null,
  });
}

async function fetchList(): Promise<{ units: ServiceUnit[]; message: string }> {
  const reply = await callService("list");
  if (reply.status !== 0) {
    return { units: [], message: formatReplyMessage(reply, props.manager) };
  }
  if (props.manager === "servicectl") {
    try {
      const parsed = JSON.parse(reply.output) as { units?: ServiceUnit[] };
      return { units: parsed.units ?? [], message: "" };
    } catch {
      throw new ApiError("invalid");
    }
  }
  if (!reply.units) {
    throw new ApiError("invalid-service-list");
  }
  return { units: reply.units, message: "" };
}

async function load() {
  if (session.readOnly) {
    reportError(new ApiError("read-only"));
    loading.value = false;
    return;
  }
  loading.value = true;
  selectedUnit.value = null;
  summary.value = null;
  message.value = "";
  units.value = [];

  try {
    const result = await fetchList();
    units.value = result.units;
    message.value = result.message;
  } catch (err) {
    reportError(err);
  } finally {
    loading.value = false;
  }
}

watch(
  () => [props.name, props.manager],
  () => {
    void load();
  },
  { immediate: true },
);

async function runAction(rawUnit: string, action: string) {
  const unit = rawUnit.trim();
  if (!controlsEnabled.value) return;
  if (!validUnitName(unit, props.manager)) {
    message.value = t("invalid-unit");
    return;
  }
  session.notice = null;
  busy.value = true;
  selectedUnit.value = unit;
  summary.value = null;
  message.value = "";

  try {
    let statusReply: ServiceReply;
    if (action === "status") {
      statusReply = await callService("status", unit);
    } else {
      const actionReply = await callService(action, unit);
      message.value = formatReplyMessage(actionReply, props.manager);
      const [refreshed, nextStatus] = await Promise.all([
        fetchList(),
        callService("status", unit),
      ]);
      if (!refreshed.message) {
        units.value = refreshed.units;
      } else {
        message.value = [message.value, refreshed.message].filter(Boolean).join("\n");
      }
      statusReply = nextStatus;
    }

    if (props.manager === "servicectl") {
      try {
        const parsed = JSON.parse(statusReply.output) as { summary?: ServicectlSummary };
        if (parsed.summary) {
          summary.value = parsed.summary;
          return;
        }
      } catch {
        // Fall through to plain text output
      }
    }
    const statusText = formatReplyMessage(statusReply, props.manager);
    message.value = [message.value, statusText].filter(Boolean).join("\n");
  } catch (err) {
    reportError(err);
  } finally {
    busy.value = false;
  }
}

function isUnitActive(state: string): boolean {
  return state === "active" || state === "started";
}
</script>

<template>
  <div class="kd-container">
    <MiuixTabRow v-model="tabIndex" :tabs="MANAGER_LABELS" contour />

    <div class="kd-row">
      <div class="kd-grow">
        <MiuixInput v-model="query" :placeholder="t('unit')" :disabled="loading" />
      </div>
      <MiuixButton
        type="primary"
        :disabled="!controlsEnabled || !query.trim()"
        @click="runAction(query, 'status')"
      >
        {{ t("status") }}
      </MiuixButton>
    </div>

    <MiuixText
      v-if="loading || busy"
      type="body2"
      color="var(--m-color-on-surface-variant-summary)"
    >
      {{ loading ? t("loading") : t("working") }}
    </MiuixText>

    <!-- Selected unit panel -->
    <MiuixCard v-if="selectedUnit">
      <div class="kd-card-body">
        <MiuixText type="headline2" weight="semibold">{{ selectedUnit }}</MiuixText>
        <div v-if="manager === 'openrc'" class="kd-muted">{{ t("openrc-runlevel") }}</div>

        <div v-if="summary" class="kd-kv-list">
          <div class="kd-kv-row">
            <span class="kd-kv-key">{{ t("status") }}</span>
            <span class="kd-kv-val">
              {{ summary.runtime_state ?? "—" }} · {{ summary.aggregate_health ?? "—" }} ·
              {{ summary.enabled_state ?? "—" }}
            </span>
          </div>
          <div v-if="summary.main_pid != null" class="kd-kv-row">
            <span class="kd-kv-key">PID</span>
            <span class="kd-kv-val kd-mono">{{ summary.main_pid }}</span>
          </div>
        </div>

        <div class="kd-row">
          <MiuixButton
            v-for="action in ['start', 'stop', 'restart']"
            :key="action"
            type="default"
            :disabled="!controlsEnabled"
            @click="runAction(selectedUnit, action)"
          >
            {{ t(action) }}
          </MiuixButton>
        </div>
        <div class="kd-row">
          <MiuixButton
            v-for="action in ['enable', 'disable']"
            :key="action"
            type="default"
            :disabled="!controlsEnabled"
            @click="runAction(selectedUnit, action)"
          >
            {{ t(action) }}
          </MiuixButton>
        </div>
      </div>
    </MiuixCard>

    <MiuixCard v-if="message">
      <div class="kd-card-body">
        <pre class="kd-pre">{{ message }}</pre>
      </div>
    </MiuixCard>

    <MiuixCard v-if="!loading && !message && units.length === 0">
      <div class="kd-card-body">
        <MiuixText type="body2" color="var(--m-color-on-surface-variant-summary)">
          {{ t("no-services") }}
        </MiuixText>
      </div>
    </MiuixCard>

    <MiuixCard v-for="item in filteredUnits" :key="item.unit">
      <div class="kd-card-body kd-card-body--tight">
        <div v-if="item.description" class="kd-muted">{{ item.description }}</div>
        <div class="kd-row kd-row--between">
          <MiuixButton
            type="default"
            :disabled="!controlsEnabled"
            @click="runAction(item.unit, 'status')"
          >
            {{ item.unit }}
          </MiuixButton>
          <StatusBadge
            :label="`${item.runtime_state} · ${item.enabled_state}`"
            :tone="isUnitActive(item.runtime_state) ? 'ok' : 'neutral'"
          />
        </div>
      </div>
    </MiuixCard>
  </div>
</template>
