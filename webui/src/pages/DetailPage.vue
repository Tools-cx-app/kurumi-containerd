<!-- Copyright (C) 2026 Tools-cx-app -->
<!-- SPDX-License-Identifier: GPL-v3-only -->

<script setup lang="ts">
import { computed } from "vue";
import { MiuixButton, MiuixCard, MiuixText } from "miuix-vue";
import SparklineChart from "../components/SparklineChart.vue";
import StatusBadge from "../components/StatusBadge.vue";
import ContainerActions from "../components/ContainerActions.vue";
import {
  formatBytes,
  formatPercent,
  formatUptime,
  inferServiceManager,
} from "../api/types";
import { isWritable, openPage, openTerminal, session } from "../store/session";
import { t } from "../i18n";

const props = defineProps<{
  name: string;
}>();

const info = computed(() => session.detail);
const metrics = computed(() => session.metricsMap[props.name] ?? null);
const writable = computed(() => isWritable(props.name));

const latestCpu = computed(() =>
  formatPercent(session.cpuHistory[session.cpuHistory.length - 1]),
);
const latestMemory = computed(() =>
  formatBytes(session.memoryHistory[session.memoryHistory.length - 1]),
);

const uptimeText = computed(() =>
  formatUptime(metrics.value?.uptime_seconds ?? info.value?.uptime_seconds),
);

function openServices() {
  if (!info.value) return;
  openPage({
    kind: "services",
    name: props.name,
    manager: inferServiceManager(info.value),
  });
}
</script>

<template>
  <div class="kd-container">
    <MiuixText
      v-if="!info && !session.notice"
      type="body2"
      color="var(--m-color-on-surface-variant-summary)"
    >
      {{ t("loading") }}
    </MiuixText>

    <template v-else-if="info">
      <MiuixCard>
        <div class="kd-card-body">
          <div class="kd-row kd-row--between">
            <StatusBadge
              :label="t(info.active ? 'running' : 'stopped')"
              :tone="info.active ? 'ok' : 'neutral'"
            />
            <ContainerActions :name="name" :active="info.active" :show-details="false" />
          </div>

          <div class="kd-row">
            <MiuixButton
              type="default"
              @click="openPage({ kind: 'logs', source: { kind: 'container', name } })"
            >
              {{ t("logs") }}
            </MiuixButton>
            <MiuixButton
              type="default"
              @click="openPage({ kind: 'config', name })"
            >
              {{ t("config") }}
            </MiuixButton>
            <MiuixButton
              v-if="info.active"
              type="default"
              :disabled="!writable"
              @click="openServices"
            >
              {{ t("services") }}
            </MiuixButton>
            <MiuixButton
              v-if="info.active"
              type="primary"
              :disabled="!writable"
              @click="openTerminal(name)"
            >
              {{ t("terminal") }}
            </MiuixButton>
          </div>
        </div>
      </MiuixCard>

      <div class="kd-grid-2">
        <SparklineChart
          :title="t('cpu')"
          :headline="latestCpu"
          :history="session.cpuHistory"
          color="var(--kd-chart-cpu)"
        />
        <SparklineChart
          :title="t('memory')"
          :headline="latestMemory"
          :history="session.memoryHistory"
          color="var(--kd-chart-mem)"
        />
      </div>

      <MiuixCard>
        <div class="kd-card-body">
          <div class="kd-kv-list">
            <div class="kd-kv-row">
              <span class="kd-kv-key">UUID</span>
              <span class="kd-kv-val kd-mono">{{ info.uuid ?? "—" }}</span>
            </div>
            <div class="kd-kv-row">
              <span class="kd-kv-key">PID</span>
              <span class="kd-kv-val kd-mono">{{ info.pid ?? "—" }}</span>
            </div>
            <div class="kd-kv-row">
              <span class="kd-kv-key">{{ t("isolation") }}</span>
              <span class="kd-kv-val">{{ info.isolation ?? "—" }}</span>
            </div>
            <div class="kd-kv-row">
              <span class="kd-kv-key">{{ t("init") }}</span>
              <span class="kd-kv-val">{{ info.init_system ?? "—" }}</span>
            </div>
            <div class="kd-kv-row">
              <span class="kd-kv-key">{{ t("generation") }}</span>
              <span class="kd-kv-val kd-mono">{{ info.generation ?? "—" }}</span>
            </div>
            <div class="kd-kv-row">
              <span class="kd-kv-key">{{ t("uptime") }}</span>
              <span class="kd-kv-val kd-mono">{{ uptimeText }}</span>
            </div>
            <template v-if="metrics">
              <div class="kd-kv-row">
                <span class="kd-kv-key">{{ t("memory") }}</span>
                <span class="kd-kv-val kd-mono">
                  {{ formatBytes(metrics.memory.usage_bytes) }} /
                  {{ formatBytes(metrics.memory.limit_bytes) }}
                </span>
              </div>
              <div class="kd-kv-row">
                <span class="kd-kv-key">{{ t("swap") }}</span>
                <span class="kd-kv-val kd-mono">
                  {{ formatBytes(metrics.swap.usage_bytes) }} /
                  {{ formatBytes(metrics.swap.limit_bytes) }}
                </span>
              </div>
              <div class="kd-kv-row">
                <span class="kd-kv-key">{{ t("pids") }}</span>
                <span class="kd-kv-val kd-mono">
                  {{ metrics.pids.current ?? info.processes ?? "—" }} /
                  {{ metrics.pids.limit ?? "—" }}
                </span>
              </div>
              <div class="kd-kv-row">
                <span class="kd-kv-key">{{ t("read") }}</span>
                <span class="kd-kv-val kd-mono">{{ formatBytes(metrics.io.read_bytes) }}</span>
              </div>
              <div class="kd-kv-row">
                <span class="kd-kv-key">{{ t("write") }}</span>
                <span class="kd-kv-val kd-mono">{{ formatBytes(metrics.io.write_bytes) }}</span>
              </div>
            </template>
            <div v-else class="kd-kv-row">
              <span class="kd-kv-key">{{ t("pids") }}</span>
              <span class="kd-kv-val kd-mono">{{ info.processes ?? "—" }}</span>
            </div>
          </div>
        </div>
      </MiuixCard>
    </template>
  </div>
</template>
