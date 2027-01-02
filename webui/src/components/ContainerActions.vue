<!-- Copyright (C) 2026 Tools-cx-app -->
<!-- SPDX-License-Identifier: GPL-v3-only -->

<script setup lang="ts">
import { computed, ref } from "vue";
import { MiuixButton, MiuixDialog, MiuixText } from "miuix-vue";
import type { ContainerAction } from "../api/types";
import { isWritable, openPage, operateContainer, session } from "../store/session";
import { t } from "../i18n";

const props = withDefaults(
  defineProps<{
    name: string;
    active: boolean;
    showDetails?: boolean;
  }>(),
  {
    showDetails: true,
  },
);

const pendingAction = ref<ContainerAction | null>(null);
const dialogOpen = computed({
  get: () => pendingAction.value !== null,
  set: (v: boolean) => {
    if (!v) pendingAction.value = null;
  },
});

const busy = computed(() => session.busyContainers.includes(props.name));
const writable = computed(() => isWritable(props.name));

const confirmTitle = computed(() => {
  if (pendingAction.value === "stop") {
    return t("confirm-stop", { name: props.name });
  }
  if (pendingAction.value === "restart") {
    return t("confirm-restart", { name: props.name });
  }
  return "";
});

function confirmExecute() {
  const action = pendingAction.value;
  pendingAction.value = null;
  if (action) {
    void operateContainer(props.name, action);
  }
}
</script>

<template>
  <div class="kd-row">
    <MiuixButton
      v-if="showDetails"
      type="default"
      @click="openPage({ kind: 'detail', name })"
    >
      {{ t("details") }}
    </MiuixButton>

    <MiuixText v-if="busy" type="footnote1" color="var(--m-color-on-surface-variant-summary)">
      {{ t("working") }}
    </MiuixText>

    <template v-else-if="active">
      <MiuixButton
        type="default"
        :disabled="!writable"
        @click="pendingAction = 'restart'"
      >
        {{ t("restart") }}
      </MiuixButton>
      <MiuixButton
        type="default"
        :disabled="!writable"
        @click="pendingAction = 'stop'"
      >
        {{ t("stop") }}
      </MiuixButton>
    </template>

    <MiuixButton
      v-else
      type="primary"
      :disabled="!writable"
      @click="operateContainer(name, 'start')"
    >
      {{ t("start") }}
    </MiuixButton>

    <MiuixDialog v-model="dialogOpen" :title="confirmTitle">
      <div class="kd-dialog-actions">
        <MiuixButton type="default" @click="pendingAction = null">
          {{ t("cancel") }}
        </MiuixButton>
        <MiuixButton
          class="kd-danger-btn"
          type="primary"
          :disabled="!writable || !active"
          @click="confirmExecute"
        >
          {{ pendingAction ? t(pendingAction) : "" }}
        </MiuixButton>
      </div>
    </MiuixDialog>
  </div>
</template>
