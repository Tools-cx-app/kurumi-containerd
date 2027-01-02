<!-- Copyright (C) 2026 Tools-cx-app -->
<!-- SPDX-License-Identifier: GPL-v3-only -->

<script setup lang="ts">
import { computed, ref } from "vue";
import {
  MiuixButton,
  MiuixCard,
  MiuixIcon,
  MiuixIconButton,
  MiuixInput,
  MiuixTabRow,
  MiuixText,
} from "miuix-vue";
import { Add, Search, Settings } from "miuix-vue/icons";
import StatusBadge from "../components/StatusBadge.vue";
import ContainerActions from "../components/ContainerActions.vue";
import { isWritable, openPage, session } from "../store/session";
import { t } from "../i18n";

const filterIndex = ref(0);
const query = ref("");

const filterTabs = computed(() => [t("all"), t("running"), t("stopped")]);

const filtered = computed(() => {
  const list = session.containers ?? [];
  const q = query.value.trim().toLowerCase();
  return list.filter((item) => {
    if (filterIndex.value === 1 && !item.active) return false;
    if (filterIndex.value === 2 && item.active) return false;
    if (q && !item.name.toLowerCase().includes(q)) return false;
    return true;
  });
});
</script>

<template>
  <div class="kd-container">
    <div class="kd-row kd-row--between">
      <div class="kd-grow">
        <MiuixTabRow v-model="filterIndex" :tabs="filterTabs" contour />
      </div>
      <MiuixButton
        type="primary"
        :disabled="!isWritable()"
        @click="openPage({ kind: 'config', name: null })"
      >
        <span class="kd-row" style="gap: 6px">
          <MiuixIcon :icon="Add" :size="18" />
          <span>{{ t("create") }}</span>
        </span>
      </MiuixButton>
    </div>

    <MiuixInput v-model="query" :placeholder="t('search')">
      <template #leading>
        <MiuixIcon :icon="Search" :size="18" />
      </template>
    </MiuixInput>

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

    <MiuixCard v-else-if="filtered.length === 0">
      <div class="kd-card-body">
        <MiuixText type="body2" color="var(--m-color-on-surface-variant-summary)">
          {{ t("no-match") }}
        </MiuixText>
      </div>
    </MiuixCard>

    <MiuixCard v-for="item in filtered" :key="item.name">
      <div class="kd-card-body">
        <div class="kd-row kd-row--between">
          <div class="kd-grow">
            <MiuixText type="headline2" weight="semibold">{{ item.name }}</MiuixText>
            <div class="kd-muted kd-mono">PID {{ item.pid ?? "—" }}</div>
          </div>
          <div class="kd-row">
            <StatusBadge
              :label="t(item.active ? 'running' : 'stopped')"
              :tone="item.active ? 'ok' : 'neutral'"
            />
            <MiuixIconButton
              :aria-label="t('config')"
              @click="openPage({ kind: 'config', name: item.name })"
            >
              <MiuixIcon :icon="Settings" :size="20" />
            </MiuixIconButton>
          </div>
        </div>
        <ContainerActions :name="item.name" :active="item.active" />
      </div>
    </MiuixCard>
  </div>
</template>
