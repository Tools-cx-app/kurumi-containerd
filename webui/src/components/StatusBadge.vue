<!-- Copyright (C) 2026 Tools-cx-app -->
<!-- SPDX-License-Identifier: GPL-v3-only -->

<script setup lang="ts">
export type BadgeTone = "ok" | "warn" | "danger" | "neutral";

withDefaults(
  defineProps<{
    label: string;
    tone?: BadgeTone;
    dot?: boolean;
  }>(),
  {
    tone: "neutral",
    dot: true,
  },
);
</script>

<template>
  <span class="kd-badge" :class="`kd-badge--${tone}`">
    <span v-if="dot" class="kd-badge__dot" />
    <span>{{ label }}</span>
  </span>
</template>
