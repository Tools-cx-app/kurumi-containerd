<!-- Copyright (C) 2026 Tools-cx-app -->
<!-- SPDX-License-Identifier: GPL-v3-only -->

<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import { MiuixIcon, MiuixIconButton, MiuixTabRow, MiuixText } from "miuix-vue";
import { Clear, Pause, Play } from "miuix-vue/icons";
import type { LogSource } from "../api/types";
import { openPage, session } from "../store/session";
import { t } from "../i18n";

const props = defineProps<{
  source: LogSource;
}>();

const logBoxRef = ref<HTMLDivElement | null>(null);

const sourceTabs = computed(() => {
  const base = [t("daemon"), t("boot")];
  if (props.source.kind === "container") {
    base.push(props.source.name);
  }
  return base;
});

const tabIndex = computed({
  get: () => {
    if (props.source.kind === "daemon") return 0;
    if (props.source.kind === "boot") return 1;
    return 2;
  },
  set: (idx: number) => {
    if (idx === 0) {
      openPage({ kind: "logs", source: { kind: "daemon" } });
    } else if (idx === 1) {
      openPage({ kind: "logs", source: { kind: "boot" } });
    }
  },
});

watch(
  () => session.logLines.length,
  async () => {
    if (!session.logFollowing) return;
    await nextTick();
    if (logBoxRef.value) {
      logBoxRef.value.scrollTop = logBoxRef.value.scrollHeight;
    }
  },
);

function toggleFollow() {
  session.logFollowing = !session.logFollowing;
  if (session.logFollowing && logBoxRef.value) {
    logBoxRef.value.scrollTop = logBoxRef.value.scrollHeight;
  }
}

function clearView() {
  session.logLines = [];
}
</script>

<template>
  <div class="kd-container kd-container--fill">
    <div class="kd-row kd-row--between">
      <div class="kd-grow kd-tab-scroll">
        <MiuixTabRow v-model="tabIndex" :tabs="sourceTabs" contour />
      </div>
      <div class="kd-row">
        <MiuixIconButton
          :aria-label="t(session.logFollowing ? 'pause' : 'follow')"
          @click="toggleFollow"
        >
          <MiuixIcon :icon="session.logFollowing ? Pause : Play" :size="20" />
        </MiuixIconButton>
        <MiuixIconButton :aria-label="t('clear-logs')" @click="clearView">
          <MiuixIcon :icon="Clear" :size="20" />
        </MiuixIconButton>
      </div>
    </div>

    <div ref="logBoxRef" class="kd-log-box">
      <MiuixText
        v-if="session.logLines.length === 0 && !session.notice"
        type="body2"
        color="var(--m-color-on-surface-variant-summary)"
      >
        {{ t("no-logs") }}
      </MiuixText>
      <div v-for="line in session.logLines" :key="line.id">{{ line.message }}</div>
    </div>
  </div>
</template>
