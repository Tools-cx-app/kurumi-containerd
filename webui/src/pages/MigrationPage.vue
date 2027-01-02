<!-- Copyright (C) 2026 Tools-cx-app -->
<!-- SPDX-License-Identifier: GPL-v3-only -->

<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from "vue";
import {
  MiuixButton,
  MiuixCard,
  MiuixDialog,
  MiuixInput,
  MiuixProgressIndicator,
  MiuixSmallTitle,
  MiuixSwitchPreference,
  MiuixTabRow,
  MiuixText,
} from "miuix-vue";
import {
  ApiError,
  validContainerName,
  type ImportManifest,
  type TaskRecord,
} from "../api/types";
import { getApiClient, isWritable, openPage, reportError, session } from "../store/session";
import { t } from "../i18n";

type ArchiveOp = "install" | "import" | "backup" | "export";

const BACKUP_FORMATS = ["zst", "xz", "tar", "zip"] as const;

const stoppedContainers = computed(
  () => session.containers?.filter((c) => !c.active) ?? [],
);

const canStartGlobal = computed(() => isWritable() && session.containers !== null);

const activeOp = ref<ArchiveOp | null>(null);
const targetName = ref("");
const containerName = ref("");
const selectedFile = ref<File | null>(null);
const imageSizeMiB = ref("");
const forceOverwrite = ref(false);
const backupFormatIndex = ref(0);
const confirmOverwrite = ref(false);

const working = ref(false);
const uploadPercent = ref(0);
const phaseLabel = ref("");
const localError = ref("");

const uploadedFileId = ref<string | null>(null);
const manifest = ref<ImportManifest | null>(null);
const aliasMap = ref<Record<string, string>>({});

let activeAbort: AbortController | null = null;

const dialogOpen = computed({
  get: () => activeOp.value !== null,
  set: (v: boolean) => {
    if (!v) void cancelDialog();
  },
});

const dialogTitle = computed(() => {
  if (!activeOp.value) return "";
  return targetName.value ? `${t(activeOp.value)} · ${targetName.value}` : t(activeOp.value);
});

function openOperation(op: ArchiveOp, target = "") {
  activeOp.value = op;
  targetName.value = target;
  containerName.value = target;
  selectedFile.value = null;
  imageSizeMiB.value = "";
  forceOverwrite.value = false;
  backupFormatIndex.value = 0;
  confirmOverwrite.value = false;
  working.value = false;
  uploadPercent.value = 0;
  phaseLabel.value = "";
  localError.value = "";
  uploadedFileId.value = null;
  manifest.value = null;
  aliasMap.value = {};
}

async function cleanupUploadedFile(fileId: string | null) {
  if (!fileId) return;
  const api = getApiClient();
  if (!api) return;
  try {
    await api.delete(`files/${encodeURIComponent(fileId)}`);
  } catch (err) {
    if (err instanceof ApiError && (err.code === "unauthorized" || err.code === "read-only")) {
      reportError(err);
    }
  }
}

async function cancelDialog() {
  activeAbort?.abort("cancelled");
  activeAbort = null;
  const leftover = uploadedFileId.value;
  uploadedFileId.value = null;
  activeOp.value = null;
  working.value = false;
  session.transferring = false;
  if (leftover) {
    await cleanupUploadedFile(leftover);
  }
}

function handleFileChange(event: Event) {
  const input = event.target as HTMLInputElement;
  selectedFile.value = input.files?.[0] ?? null;
  localError.value = "";
}

function parseSizeBytes(): number | undefined {
  const trimmed = imageSizeMiB.value.trim();
  if (!trimmed) return undefined;
  const num = Number(trimmed);
  if (!Number.isFinite(num) || num < 1) {
    throw new Error(t("bad-request"));
  }
  return Math.floor(num * 1048576);
}

function checkConflict(name: string) {
  const active = session.containers?.some((c) => c.name === name && c.active);
  if (active || session.busyContainers.includes(name)) {
    throw new ApiError("conflict", "CONFLICT");
  }
}

async function submitDialog() {
  const api = getApiClient();
  const op = activeOp.value;
  if (!api || !op || working.value) return;
  localError.value = "";

  // Backup or Export
  if (op === "backup" || op === "export") {
    working.value = true;
    session.transferring = true;
    activeAbort = new AbortController();
    try {
      const body =
        op === "backup"
          ? { format: BACKUP_FORMATS[backupFormatIndex.value] ?? "zst" }
          : {};
      const task = await api.post<TaskRecord>(
        `containers/${encodeURIComponent(targetName.value)}/${op}`,
        body,
        activeAbort.signal,
      );
      activeOp.value = null;
      openPage({ kind: "task", id: task.id });
    } catch (err) {
      handleTaskError(err);
    } finally {
      working.value = false;
      session.transferring = false;
      activeAbort = null;
    }
    return;
  }

  // Step 2 of Import: manifest already inspected
  if (op === "import" && manifest.value && uploadedFileId.value) {
    const name = containerName.value.trim();
    if (!validContainerName(name)) {
      localError.value = t("invalid-name");
      return;
    }
    let sizeBytes: number | undefined;
    try {
      sizeBytes = parseSizeBytes();
    } catch (err) {
      localError.value = err instanceof Error ? err.message : t("bad-request");
      return;
    }

    working.value = true;
    session.transferring = true;
    phaseLabel.value = t("working");
    activeAbort = new AbortController();
    const fileId = uploadedFileId.value;
    uploadedFileId.value = null;

    try {
      checkConflict(name);
      const mappings: Record<string, string> = {};
      for (const key of manifest.value.external_paths) {
        mappings[key] = (aliasMap.value[key] ?? "").trim();
      }
      const task = await api.post<TaskRecord>(
        "containers/import",
        {
          file_id: fileId,
          name,
          size_bytes: sizeBytes,
          mappings,
        },
        activeAbort.signal,
      );
      await cleanupUploadedFile(fileId);
      activeOp.value = null;
      openPage({ kind: "task", id: task.id });
    } catch (err) {
      await cleanupUploadedFile(fileId);
      handleTaskError(err);
    } finally {
      working.value = false;
      session.transferring = false;
      activeAbort = null;
    }
    return;
  }

  // Upload step for Install or Import
  if (!selectedFile.value) {
    localError.value = t("choose-file");
    return;
  }

  if (op === "install") {
    const name = containerName.value.trim();
    if (!validContainerName(name)) {
      localError.value = t("invalid-name");
      return;
    }
    if (forceOverwrite.value && !confirmOverwrite.value) {
      confirmOverwrite.value = true;
      return;
    }
  }

  let sizeBytes: number | undefined;
  if (op === "install") {
    try {
      sizeBytes = parseSizeBytes();
    } catch (err) {
      localError.value = err instanceof Error ? err.message : t("bad-request");
      return;
    }
  }

  working.value = true;
  session.transferring = true;
  uploadPercent.value = 0;
  phaseLabel.value = t("uploading");
  activeAbort = new AbortController();

  let uploadedId: string | null = null;
  try {
    const uploaded = await api.uploadFile(
      selectedFile.value,
      (pct) => {
        uploadPercent.value = pct;
      },
      activeAbort.signal,
    );
    uploadedId = uploaded.file_id;

    if (op === "import") {
      phaseLabel.value = t("inspecting-package");
      const info = await api.post<ImportManifest>(
        "containers/import/inspect",
        { file_id: uploadedId },
        activeAbort.signal,
      );
      uploadedFileId.value = uploadedId;
      uploadedId = null;
      manifest.value = info;
      containerName.value = info.name;
      const nextAliases: Record<string, string> = {};
      for (const key of info.external_paths) {
        nextAliases[key] = "";
      }
      aliasMap.value = nextAliases;
      phaseLabel.value = "";
      working.value = false;
      session.transferring = false;
      return;
    }

    const name = containerName.value.trim();
    checkConflict(name);
    phaseLabel.value = t("working");
    const task = await api.post<TaskRecord>(
      `containers/${encodeURIComponent(name)}/install`,
      {
        file_id: uploadedId,
        size_bytes: sizeBytes,
        force: forceOverwrite.value,
      },
      activeAbort.signal,
    );
    await cleanupUploadedFile(uploadedId);
    uploadedId = null;
    activeOp.value = null;
    openPage({ kind: "task", id: task.id });
  } catch (err) {
    if (uploadedId) {
      await cleanupUploadedFile(uploadedId);
    }
    handleTaskError(err);
  } finally {
    working.value = false;
    session.transferring = false;
    activeAbort = null;
  }
}

function handleTaskError(err: unknown) {
  let mapped = err instanceof ApiError ? err : new ApiError("failed");
  if (mapped.code === "missing") {
    mapped = new ApiError("expired", "NOT_FOUND");
  }
  if (mapped.code === "cancelled") return;
  activeOp.value = null;
  if (mapped.code === "timeout" || mapped.code === "conflict") {
    openPage({ kind: "tasks" });
  }
  reportError(mapped);
}

onBeforeUnmount(() => {
  if (activeAbort || uploadedFileId.value) {
    void cancelDialog();
  }
});
</script>

<template>
  <div class="kd-container">
    <MiuixCard>
      <div class="kd-card-body">
        <div class="kd-grid-2">
          <MiuixButton
            type="primary"
            :disabled="!canStartGlobal"
            @click="openOperation('install')"
          >
            {{ t("install") }}
          </MiuixButton>
          <MiuixButton
            type="default"
            :disabled="!canStartGlobal"
            @click="openOperation('import')"
          >
            {{ t("import") }}
          </MiuixButton>
        </div>
      </div>
    </MiuixCard>

    <MiuixSmallTitle :text="t('archive-title')" />

    <MiuixCard v-if="stoppedContainers.length === 0">
      <div class="kd-card-body">
        <MiuixText type="body2" color="var(--m-color-on-surface-variant-summary)">
          {{ t("no-stopped") }}
        </MiuixText>
      </div>
    </MiuixCard>

    <MiuixCard v-for="item in stoppedContainers" :key="item.name">
      <div class="kd-card-body">
        <MiuixText type="headline2" weight="semibold">{{ item.name }}</MiuixText>
        <div class="kd-row">
          <MiuixButton
            type="default"
            :disabled="!isWritable(item.name)"
            @click="openOperation('backup', item.name)"
          >
            {{ t("backup") }}
          </MiuixButton>
          <MiuixButton
            type="default"
            :disabled="!isWritable(item.name)"
            @click="openOperation('export', item.name)"
          >
            {{ t("export") }}
          </MiuixButton>
        </div>
      </div>
    </MiuixCard>

    <MiuixDialog v-model="dialogOpen" :title="dialogTitle" :close-on-click-modal="!working">
      <div class="kd-card-body" style="padding: 8px 0 0">
        <!-- Backup format -->
        <template v-if="activeOp === 'backup'">
          <MiuixText type="footnote1" color="var(--m-color-on-surface-variant-summary)">
            {{ t("archive-format") }}
          </MiuixText>
          <MiuixTabRow v-model="backupFormatIndex" :tabs="[...BACKUP_FORMATS]" contour />
        </template>

        <!-- Export note -->
        <template v-else-if="activeOp === 'export'">
          <MiuixText type="body2" color="var(--m-color-on-surface-variant-summary)">
            {{ t("package-summary") }}
          </MiuixText>
        </template>

        <!-- Install / Import -->
        <template v-else-if="activeOp === 'install' || activeOp === 'import'">
          <template v-if="!manifest">
            <label class="kd-file-picker">
              <span class="kd-grow" style="font-size: 14px">
                {{ selectedFile ? selectedFile.name : t("choose-file") }}
              </span>
              <input type="file" :disabled="working" @change="handleFileChange" />
            </label>

            <template v-if="activeOp === 'install'">
              <div class="kd-field">
                <span class="kd-field-label">{{ t("container-name") }}</span>
                <MiuixInput
                  v-model="containerName"
                  :placeholder="t('container-name')"
                  :disabled="working"
                />
              </div>
              <div class="kd-field">
                <span class="kd-field-label">{{ t("image-size-mb") }}</span>
                <MiuixInput
                  v-model="imageSizeMiB"
                  :placeholder="t('image-size-mb')"
                  :disabled="working"
                />
              </div>
              <MiuixSwitchPreference
                v-model="forceOverwrite"
                :title="t('overwrite-rootfs')"
                :disabled="working"
                @update:model-value="confirmOverwrite = false"
              />
              <div v-if="confirmOverwrite" class="kd-notice">
                {{ t("confirm-overwrite", { name: containerName.trim() }) }}
              </div>
            </template>
          </template>

          <template v-else>
            <div class="kd-muted kd-mono">
              v{{ manifest.version }} · SHA256 {{ manifest.rootfs_sha256 }}
            </div>
            <div class="kd-field">
              <span class="kd-field-label">{{ t("container-name") }}</span>
              <MiuixInput
                v-model="containerName"
                :placeholder="t('container-name')"
                :disabled="working"
              />
            </div>
            <div class="kd-field">
              <span class="kd-field-label">{{ t("image-size-mb") }}</span>
              <MiuixInput
                v-model="imageSizeMiB"
                :placeholder="t('image-size-mb')"
                :disabled="working"
              />
            </div>
            <div v-for="key in manifest.external_paths" :key="key" class="kd-field">
              <span class="kd-field-label">{{ t("approved-alias", { key }) }}</span>
              <MiuixInput
                :model-value="aliasMap[key] ?? ''"
                :placeholder="t('approved-alias', { key })"
                :disabled="working"
                @update:model-value="aliasMap[key] = $event"
              />
            </div>
          </template>
        </template>

        <template v-if="working">
          <MiuixText type="footnote1" color="var(--m-color-on-surface-variant-summary)">
            {{ phaseLabel }}<template v-if="uploadPercent > 0 && phaseLabel === t('uploading')"> · {{ uploadPercent }}%</template>
          </MiuixText>
          <MiuixProgressIndicator
            type="linear"
            :progress="phaseLabel === t('uploading') ? uploadPercent / 100 : null"
          />
        </template>

        <div v-if="localError" class="kd-error-text">{{ localError }}</div>

        <div class="kd-dialog-actions">
          <MiuixButton type="default" @click="cancelDialog">
            {{ t("cancel") }}
          </MiuixButton>
          <MiuixButton type="primary" :disabled="working" @click="submitDialog">
            {{ confirmOverwrite ? t("overwrite-rootfs") : t("submit") }}
          </MiuixButton>
        </div>
      </div>
    </MiuixDialog>
  </div>
</template>
