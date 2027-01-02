<!-- Copyright (C) 2026 Tools-cx-app -->
<!-- SPDX-License-Identifier: GPL-v3-only -->

<script setup lang="ts">
import { MiuixButton, MiuixCard, MiuixText } from "miuix-vue";
import StatusBadge, { type BadgeTone } from "../components/StatusBadge.vue";
import type { TaskRecord } from "../api/types";
import { openPage, session } from "../store/session";
import { t } from "../i18n";

function phaseText(task: TaskRecord): string {
  const label = t(task.phase === "failed" ? "failed-task" : task.phase);
  return task.progress != null ? `${label} · ${task.progress}%` : label;
}

function statusTone(status: string): BadgeTone {
  if (status === "completed") return "ok";
  if (status === "failed") return "danger";
  return "warn";
}
</script>

<template>
  <div class="kd-container">
    <MiuixText
      v-if="session.tasks === null && !session.notice"
      type="body2"
      color="var(--m-color-on-surface-variant-summary)"
    >
      {{ t("loading") }}
    </MiuixText>

    <MiuixCard v-else-if="session.tasks && session.tasks.length === 0">
      <div class="kd-card-body">
        <MiuixText type="body2" color="var(--m-color-on-surface-variant-summary)">
          {{ t("no-tasks") }}
        </MiuixText>
      </div>
    </MiuixCard>

    <MiuixCard v-for="item in session.tasks ?? []" :key="item.id">
      <div class="kd-card-body">
        <div class="kd-row kd-row--between">
          <div class="kd-grow">
            <MiuixText type="headline2" weight="semibold">{{ item.container }}</MiuixText>
            <div class="kd-muted">{{ t(item.operation) }} · {{ phaseText(item) }}</div>
          </div>
          <div class="kd-row">
            <StatusBadge
              :label="t(item.status === 'failed' ? 'failed-task' : item.status)"
              :tone="statusTone(item.status)"
            />
            <MiuixButton type="default" @click="openPage({ kind: 'task', id: item.id })">
              {{ t("details") }}
            </MiuixButton>
          </div>
        </div>
      </div>
    </MiuixCard>
  </div>
</template>
