<!-- Copyright (C) 2026 Tools-cx-app -->
<!-- SPDX-License-Identifier: GPL-v3-only -->

<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from "vue";
import { MiuixButton, MiuixCard, MiuixProgressIndicator, MiuixText } from "miuix-vue";
import StatusBadge, { type BadgeTone } from "../components/StatusBadge.vue";
import { ApiError, formatBytes } from "../api/types";
import {
  getApiClient,
  markFileRemoved,
  notify,
  reportError,
  session,
} from "../store/session";
import { t } from "../i18n";

const task = computed(() => session.activeTask);
const downloading = ref(false);
const downloadedBytes = ref(0);
const totalBytes = ref<number | null>(null);
let abortController: AbortController | null = null;

const phaseText = computed(() => {
  if (!task.value) return "";
  const label = t(task.value.phase === "failed" ? "failed-task" : task.value.phase);
  return task.value.progress != null ? `${label} · ${task.value.progress}%` : label;
});

const statusTone = computed<BadgeTone>(() => {
  if (!task.value) return "neutral";
  if (task.value.status === "completed") return "ok";
  if (task.value.status === "failed") return "danger";
  return "warn";
});

const fileDeleted = computed(() =>
  Boolean(task.value?.file_id && session.removedFiles.includes(task.value.file_id)),
);

const downloadProgress = computed<number | null>(() => {
  if (totalBytes.value && totalBytes.value > 0) {
    return Math.min(1, downloadedBytes.value / totalBytes.value);
  }
  return null;
});

async function handleDownload() {
  const api = getApiClient();
  const current = task.value;
  if (!api || !current?.file_id || session.transferring) return;

  session.transferring = true;
  downloading.value = true;
  downloadedBytes.value = 0;
  totalBytes.value = null;
  abortController = new AbortController();

  try {
    const saved = await api.downloadFile(
      current.file_id,
      current.container,
      (done, total) => {
        downloadedBytes.value = done;
        totalBytes.value = total;
      },
      abortController.signal,
    );
    if (saved.savedPath) {
      notify(t("saved-to", { path: saved.savedPath }));
    } else {
      notify(t("downloaded-file", { name: saved.filename }));
    }
  } catch (err) {
    reportError(err);
  } finally {
    downloading.value = false;
    session.transferring = false;
    abortController = null;
  }
}

function cancelDownload() {
  abortController?.abort("cancelled");
}

async function handleDelete() {
  const api = getApiClient();
  const current = task.value;
  if (!api || !current?.file_id || session.transferring || session.readOnly) return;

  session.transferring = true;
  try {
    await api.delete(`files/${encodeURIComponent(current.file_id)}`);
    markFileRemoved(current.file_id);
    notify(t("deleted"));
  } catch (err) {
    if (err instanceof ApiError && err.code === "missing") {
      reportError(new ApiError("expired", "NOT_FOUND"));
    } else {
      reportError(err);
    }
  } finally {
    session.transferring = false;
  }
}

onBeforeUnmount(() => {
  abortController?.abort("unmount");
});
</script>

<template>
  <div class="kd-container">
    <MiuixText
      v-if="!task && !session.notice"
      type="body2"
      color="var(--m-color-on-surface-variant-summary)"
    >
      {{ t("loading") }}
    </MiuixText>

    <MiuixCard v-else-if="task">
      <div class="kd-card-body">
        <div class="kd-row kd-row--between">
          <MiuixText type="headline2" weight="semibold">{{ task.container }}</MiuixText>
          <StatusBadge
            :label="t(task.status === 'failed' ? 'failed-task' : task.status)"
            :tone="statusTone"
          />
        </div>

        <MiuixProgressIndicator
          v-if="task.status === 'running'"
          type="linear"
          :progress="task.progress != null ? task.progress / 100 : null"
        />

        <div class="kd-kv-list">
          <div class="kd-kv-row">
            <span class="kd-kv-key">{{ t("container") }}</span>
            <span class="kd-kv-val">{{ task.container }}</span>
          </div>
          <div class="kd-kv-row">
            <span class="kd-kv-key">{{ t("operation") }}</span>
            <span class="kd-kv-val">{{ t(task.operation) }}</span>
          </div>
          <div class="kd-kv-row">
            <span class="kd-kv-key">{{ t("phase") }}</span>
            <span class="kd-kv-val">{{ phaseText }}</span>
          </div>
          <div class="kd-kv-row">
            <span class="kd-kv-key">ID</span>
            <span class="kd-kv-val kd-mono">{{ task.id }}</span>
          </div>
          <div v-if="task.error" class="kd-kv-row">
            <span class="kd-kv-key">{{ t("error") }}</span>
            <span class="kd-kv-val kd-error-text">{{ task.error }}</span>
          </div>
        </div>

        <template v-if="task.file_id">
          <div v-if="fileDeleted" class="kd-muted">{{ t("deleted") }}</div>

          <template v-else-if="downloading">
            <div class="kd-muted">
              {{ t("downloading") }} {{ formatBytes(downloadedBytes) }}
              <template v-if="totalBytes"> / {{ formatBytes(totalBytes) }}</template>
            </div>
            <MiuixProgressIndicator type="linear" :progress="downloadProgress" />
            <MiuixButton type="default" @click="cancelDownload">
              {{ t("cancel") }}
            </MiuixButton>
          </template>

          <div v-else class="kd-grid-2">
            <MiuixButton
              type="primary"
              :disabled="session.transferring"
              @click="handleDownload"
            >
              {{ t("download") }}
            </MiuixButton>
            <MiuixButton
              type="default"
              :disabled="session.transferring || session.readOnly"
              @click="handleDelete"
            >
              {{ t("delete") }}
            </MiuixButton>
          </div>
        </template>
      </div>
    </MiuixCard>
  </div>
</template>
