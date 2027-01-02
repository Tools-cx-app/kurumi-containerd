<!-- Copyright (C) 2026 Tools-cx-app -->
<!-- SPDX-License-Identifier: GPL-v3-only -->

<script setup lang="ts">
import { computed } from "vue";
import { MiuixCard, MiuixText } from "miuix-vue";

const props = defineProps<{
  title: string;
  headline: string;
  history: Array<number | null>;
  color: string;
  compact?: boolean;
}>();

interface Segment {
  line: string;
  area: string | null;
  dot: { x: number; y: number } | null;
}

const segments = computed<Segment[]>(() => {
  const vals = props.history;
  let peak = 1;
  for (const v of vals) {
    if (v != null && v > peak) peak = v;
  }
  const result: Segment[] = [];
  let points: Array<{ x: number; y: number }> = [];

  const flush = () => {
    if (points.length === 0) return;
    if (points.length === 1) {
      result.push({ line: "", area: null, dot: points[0] });
    } else {
      const path = points.map((p, idx) => `${idx === 0 ? "M" : "L"}${p.x} ${p.y.toFixed(2)}`).join(" ");
      const first = points[0];
      const last = points[points.length - 1];
      result.push({
        line: path,
        area: `${path} L${last.x} 76 L${first.x} 76 Z`,
        dot: first,
      });
    }
    points = [];
  };

  for (let i = 0; i < vals.length; i++) {
    const val = vals[i];
    if (val == null || !Number.isFinite(val)) {
      flush();
      continue;
    }
    const x = 4 + i * 10;
    const y = 76 - (val / peak) * 68;
    points.push({ x, y });
  }
  flush();
  return result;
});
</script>

<template>
  <MiuixCard>
    <div class="kd-card-body">
      <div class="kd-row kd-row--between">
        <MiuixText type="footnote1" color="var(--m-color-on-surface-variant-summary)">
          {{ title }}
        </MiuixText>
      </div>
      <MiuixText type="title3" weight="semibold">{{ headline }}</MiuixText>
      <svg
        viewBox="0 0 400 80"
        preserveAspectRatio="none"
        :style="{ width: '100%', height: compact ? '60px' : '88px', display: 'block' }"
        aria-hidden="true"
      >
        <path
          d="M0 4 H400 M0 40 H400 M0 76 H400"
          fill="none"
          :stroke="color"
          stroke-opacity="0.18"
          stroke-width="1"
        />
        <template v-for="(seg, idx) in segments" :key="idx">
          <path v-if="seg.area" :d="seg.area" :fill="color" fill-opacity="0.13" />
          <path
            v-if="seg.line"
            :d="seg.line"
            fill="none"
            :stroke="color"
            stroke-width="2.4"
            stroke-linecap="round"
            stroke-linejoin="round"
          />
          <circle v-if="seg.dot" :cx="seg.dot.x" :cy="seg.dot.y" r="2.2" :fill="color" />
        </template>
      </svg>
    </div>
  </MiuixCard>
</template>
