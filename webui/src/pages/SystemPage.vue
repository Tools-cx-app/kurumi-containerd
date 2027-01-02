<!-- Copyright (C) 2026 Tools-cx-app -->
<!-- SPDX-License-Identifier: GPL-v3-only -->

<script setup lang="ts">
import { MiuixCard, MiuixSmallTitle, MiuixText } from "miuix-vue";
import StatusBadge from "../components/StatusBadge.vue";
import { session } from "../store/session";
import { t } from "../i18n";
</script>

<template>
  <div class="kd-container">
    <MiuixCard>
      <div class="kd-card-body">
        <div class="kd-kv-list">
          <div class="kd-kv-row">
            <span class="kd-kv-key">{{ t("version") }}</span>
            <span class="kd-kv-val kd-mono">{{ session.version || "—" }}</span>
          </div>
          <div v-if="session.report" class="kd-kv-row">
            <span class="kd-kv-key">{{ t("host") }}</span>
            <span class="kd-kv-val">{{ session.report.host }}</span>
          </div>
          <div v-if="session.report" class="kd-kv-row">
            <span class="kd-kv-key">{{ t("namespaces") }}</span>
            <StatusBadge
              :label="t(session.report.required_namespaces_available ? 'available' : 'unavailable')"
              :tone="session.report.required_namespaces_available ? 'ok' : 'danger'"
            />
          </div>
        </div>
      </div>
    </MiuixCard>

    <MiuixSmallTitle :text="t('capabilities')" />

    <MiuixText
      v-if="!session.report && !session.notice"
      type="body2"
      color="var(--m-color-on-surface-variant-summary)"
    >
      {{ t("loading") }}
    </MiuixText>

    <template v-else-if="session.report">
      <MiuixCard v-for="cap in session.report.capabilities" :key="cap.name">
        <div class="kd-card-body kd-card-body--tight">
          <div class="kd-row kd-row--between">
            <MiuixText type="headline2" weight="semibold">{{ cap.name }}</MiuixText>
            <StatusBadge
              :label="t(cap.available ? 'available' : 'unavailable')"
              :tone="cap.available ? 'ok' : 'danger'"
            />
          </div>
          <div class="kd-muted">{{ cap.detail }}</div>
        </div>
      </MiuixCard>
    </template>
  </div>
</template>
