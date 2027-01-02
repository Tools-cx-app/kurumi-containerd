<!-- Copyright (C) 2026 Tools-cx-app -->
<!-- SPDX-License-Identifier: GPL-v3-only -->

<script setup lang="ts">
import { computed } from "vue";
import { MiuixCard, MiuixSmallTitle, MiuixText } from "miuix-vue";
import SparklineChart from "../components/SparklineChart.vue";
import StatusBadge from "../components/StatusBadge.vue";
import ContainerActions from "../components/ContainerActions.vue";
import { formatBytes, formatPercent } from "../api/types";
import { session } from "../store/session";
import { t } from "../i18n";

const totalCount = computed(() => session.containers?.length ?? 0);
const activeCount = computed(
  () => session.containers?.filter((c) => c.active).length ?? 0,
);
const stoppedCount = computed(() => totalCount.value - activeCount.value);

const latestCpu = computed(() => {
  const val = session.cpuHistory[session.cpuHistory.length - 1];
  return formatPercent(val);
});

const latestMemory = computed(() => {
  const val = session.memoryHistory[session.memoryHistory.length - 1];
  return formatBytes(val);
});

function resourceSummary(name: string, active: boolean): string {
  if (!active) return t("stopped");
  const metrics = session.metricsMap[name];
  if (!metrics) return t("running");
  return `${t("cpu")} ${formatPercent(metrics.cpu.usage_percent)} · ${t("memory")} ${formatBytes(metrics.memory.usage_bytes)}`;
}
</script>

<template>
  <div class="kd-container">
    <MiuixCard>
      <div class="kd-card-body">
        <div class="kd-grid-3">
          <div class="kd-stat-tile">
            <span class="kd-stat-label">{{ t("all") }}</span>
            <span class="kd-stat-value">{{ totalCount }}</span>
          </div>
          <div class="kd-stat-tile">
            <span class="kd-stat-label">{{ t("running") }}</span>
            <span class="kd-stat-value" style="color: var(--kd-accent)">{{ activeCount }}</span>
          </div>
          <div class="kd-stat-tile">
            <span class="kd-stat-label">{{ t("stopped") }}</span>
            <span class="kd-stat-value">{{ stoppedCount }}</span>
          </div>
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

    <MiuixSmallTitle :text="t('containers')" />

    <MiuixText
      v-if="session.containers === null && !session.notice"
      type="body2"
      color="var(--m-color-on-surface-variant-summary)"
    >
      {{ t("loading") }}
    </MiuixText>

    <MiuixCard v-else-if="session.containers && session.containers.length === 0">
      <div class="kd-card-body">
        <MiuixText type="body2" color="var(--m-color-on-surface-variant-summary)">
          {{ t("empty") }}
        </MiuixText>
      </div>
    </MiuixCard>

    <template v-else-if="session.containers">
      <MiuixCard v-for="item in session.containers" :key="item.name">
        <div class="kd-card-body">
          <div class="kd-row kd-row--between">
            <div class="kd-grow">
              <MiuixText type="headline2" weight="semibold">{{ item.name }}</MiuixText>
              <div class="kd-muted">{{ resourceSummary(item.name, item.active) }}</div>
            </div>
            <StatusBadge
              :label="t(item.active ? 'running' : 'stopped')"
              :tone="item.active ? 'ok' : 'neutral'"
            />
          </div>
          <ContainerActions :name="item.name" :active="item.active" />
        </div>
      </MiuixCard>
    </template>
  </div>
</template>
