<!-- Copyright (C) 2026 Tools-cx-app -->
<!-- SPDX-License-Identifier: GPL-v3-only -->

<script setup lang="ts">
import { computed, defineAsyncComponent, onBeforeUnmount, onMounted, ref } from "vue";
import {
  MiuixArrowPreference,
  MiuixBottomSheet,
  MiuixCard,
  MiuixDivider,
  MiuixIcon,
  MiuixIconButton,
  MiuixNavigationBar,
  MiuixSmallTitle,
  MiuixSnackbarHost,
  MiuixTabRow,
  MiuixTopAppBar,
  setThemeMode,
  useTheme,
  type MiuixNavigationItem,
  type ThemeMode,
} from "miuix-vue";
import {
  Back,
  Backup,
  GridView,
  Info,
  Layers,
  Lock,
  More,
  Notes,
  Refresh,
  Tasks,
  Theme as ThemeIcon,
  Translate,
} from "miuix-vue/icons";
import LoginPage from "./pages/LoginPage.vue";
import OverviewPage from "./pages/OverviewPage.vue";
import ContainersPage from "./pages/ContainersPage.vue";
import DetailPage from "./pages/DetailPage.vue";
import ConfigPage from "./pages/ConfigPage.vue";
import ServicesPage from "./pages/ServicesPage.vue";
import LogsPage from "./pages/LogsPage.vue";
import MigrationPage from "./pages/MigrationPage.vue";
import TasksPage from "./pages/TasksPage.vue";
import TaskDetailPage from "./pages/TaskDetailPage.vue";
import SystemPage from "./pages/SystemPage.vue";
import StatusBadge, { type BadgeTone } from "./components/StatusBadge.vue";
const TerminalOverlay = defineAsyncComponent(
  () => import("./components/TerminalOverlay.vue"),
);
import type { Page } from "./api/types";
import { logout, openPage, refreshCurrentPage, session } from "./store/session";
import { t, toggleLocale } from "./i18n";

const THEME_STORAGE_KEY = "kurumidroid.themeMode";
const THEME_MODES: ThemeMode[] = ["system", "light", "dark"];

const { mode } = useTheme();
const isDesktop = ref(window.matchMedia("(min-width: 840px)").matches);
const moreSheetOpen = ref(false);

let mediaQuery: MediaQueryList | null = null;
function handleMediaChange(event: MediaQueryListEvent) {
  isDesktop.value = event.matches;
}

onMounted(() => {
  try {
    const saved = localStorage.getItem(THEME_STORAGE_KEY);
    if (saved === "system" || saved === "light" || saved === "dark") {
      setThemeMode(saved);
    } else {
      setThemeMode("system");
    }
  } catch {
    setThemeMode("system");
  }
  mediaQuery = window.matchMedia("(min-width: 840px)");
  isDesktop.value = mediaQuery.matches;
  mediaQuery.addEventListener("change", handleMediaChange);
});

onBeforeUnmount(() => {
  mediaQuery?.removeEventListener("change", handleMediaChange);
});

const themeIndex = computed({
  get: () => {
    const idx = THEME_MODES.indexOf(mode.value);
    return idx >= 0 ? idx : 0;
  },
  set: (idx: number) => {
    const next = THEME_MODES[idx] ?? "system";
    setThemeMode(next);
    try {
      localStorage.setItem(THEME_STORAGE_KEY, next);
    } catch {
      // Ignore storage failures
    }
  },
});

const themeLabels = computed(() => [t("theme-system"), t("theme-light"), t("theme-dark")]);

const primaryItems = computed<MiuixNavigationItem[]>(() => [
  { label: t("overview") },
  { label: t("containers") },
  { label: t("logs") },
  { label: t("tasks") },
]);

const primaryIcons = [GridView, Layers, Notes, Tasks];

const activePrimaryIndex = computed({
  get: () => {
    switch (session.page.kind) {
      case "overview":
        return 0;
      case "containers":
      case "detail":
      case "config":
      case "services":
        return 1;
      case "logs":
        return 2;
      case "tasks":
      case "task":
        return 3;
      default:
        return -1;
    }
  },
  set: (index: number) => {
    if (index === 0) openPage({ kind: "overview" });
    else if (index === 1) openPage({ kind: "containers" });
    else if (index === 2) openPage({ kind: "logs", source: { kind: "daemon" } });
    else if (index === 3) openPage({ kind: "tasks" });
  },
});

const parentPage = computed<Page | null>(() => {
  const p = session.page;
  switch (p.kind) {
    case "detail":
      return { kind: "containers" };
    case "config":
      return p.name ? { kind: "detail", name: p.name } : { kind: "containers" };
    case "services":
      return { kind: "detail", name: p.name };
    case "task":
      return { kind: "tasks" };
    case "migration":
    case "system":
      return { kind: "overview" };
    case "logs":
      return p.source.kind === "container"
        ? { kind: "detail", name: p.source.name }
        : null;
    default:
      return null;
  }
});

const pageTitle = computed(() => {
  const p = session.page;
  switch (p.kind) {
    case "overview":
      return t("overview");
    case "containers":
      return t("containers");
    case "detail":
      return p.name;
    case "config":
      return p.name ? `${t("config")} · ${p.name}` : t("create-config");
    case "services":
      return `${t("services")} · ${p.name}`;
    case "logs":
      return p.source.kind === "container"
        ? `${t("logs")} · ${p.source.name}`
        : t("logs");
    case "migration":
      return t("migration");
    case "tasks":
      return t("tasks");
    case "task":
      return t("task");
    case "system":
      return t("system");
  }
});

const connectionBadge = computed<{ label: string; tone: BadgeTone }>(() => {
  if (session.reconnectingCount > 0) {
    return { label: t("reconnecting"), tone: "warn" };
  }
  if (!session.available) {
    return { label: t("offline"), tone: "danger" };
  }
  return { label: t("connected"), tone: "ok" };
});

function navigateFromMore(page: Page) {
  moreSheetOpen.value = false;
  openPage(page);
}

function handleSignOut() {
  moreSheetOpen.value = false;
  logout(null);
}
</script>

<template>
  <LoginPage v-if="!session.authenticated" />

  <div v-else class="kd-shell">
    <!-- Desktop Sidebar -->
    <aside v-if="isDesktop" class="kd-sidebar">
      <div class="kd-brand">
        <img class="kd-brand-icon" :src="'./icon.svg'" alt="Kurumidroid" />
        <div class="kd-grow">
          <div class="kd-brand-title">Kurumidroid</div>
          <div class="kd-brand-version kd-mono">v{{ session.version || "—" }}</div>
        </div>
      </div>

      <nav class="kd-nav-section" aria-label="Primary navigation">
        <button
          v-for="(item, idx) in primaryItems"
          :key="idx"
          type="button"
          class="kd-nav-item"
          :class="{ 'kd-nav-item--active': activePrimaryIndex === idx }"
          @click="activePrimaryIndex = idx"
        >
          <MiuixIcon :icon="primaryIcons[idx]" :size="20" />
          <span>{{ item.label }}</span>
        </button>
      </nav>

      <MiuixDivider />

      <nav class="kd-nav-section" aria-label="Secondary navigation">
        <button
          type="button"
          class="kd-nav-item"
          :class="{ 'kd-nav-item--active': session.page.kind === 'migration' }"
          @click="openPage({ kind: 'migration' })"
        >
          <MiuixIcon :icon="Backup" :size="20" />
          <span>{{ t("migration") }}</span>
        </button>
        <button
          type="button"
          class="kd-nav-item"
          :class="{ 'kd-nav-item--active': session.page.kind === 'system' }"
          @click="openPage({ kind: 'system' })"
        >
          <MiuixIcon :icon="Info" :size="20" />
          <span>{{ t("system") }}</span>
        </button>
      </nav>

      <div class="kd-sidebar-footer">
        <div class="kd-row">
          <StatusBadge :label="connectionBadge.label" :tone="connectionBadge.tone" />
          <StatusBadge v-if="session.readOnly" :label="t('read-only')" tone="warn" :dot="false" />
        </div>
        <button type="button" class="kd-nav-item" @click="moreSheetOpen = true">
          <MiuixIcon :icon="ThemeIcon" :size="20" />
          <span>{{ t("appearance") }}</span>
        </button>
        <button type="button" class="kd-nav-item" @click="toggleLocale">
          <MiuixIcon :icon="Translate" :size="20" />
          <span>{{ t("language") }}</span>
        </button>
        <button type="button" class="kd-nav-item" @click="handleSignOut">
          <MiuixIcon :icon="Lock" :size="20" />
          <span>{{ t("logout") }}</span>
        </button>
      </div>
    </aside>

    <!-- Main Column -->
    <div class="kd-main">
      <div class="kd-topbar-wrap">
        <MiuixTopAppBar :title="pageTitle">
          <template #navigation>
            <MiuixIconButton
              v-if="parentPage"
              :aria-label="t('back')"
              @click="openPage(parentPage)"
            >
              <MiuixIcon :icon="Back" :size="22" />
            </MiuixIconButton>
            <img
              v-else-if="!isDesktop"
              class="kd-brand-icon"
              style="width: 28px; height: 28px; border-radius: 7px"
              :src="'./icon.svg'"
              alt="Kurumidroid"
            />
          </template>
          <template #actions>
            <div class="kd-topbar-actions">
              <StatusBadge
                v-if="!isDesktop"
                :label="connectionBadge.label"
                :tone="connectionBadge.tone"
              />
              <MiuixIconButton :aria-label="t('refresh')" @click="refreshCurrentPage">
                <MiuixIcon :icon="Refresh" :size="20" />
              </MiuixIconButton>
              <MiuixIconButton
                v-if="!isDesktop"
                :aria-label="t('more')"
                @click="moreSheetOpen = true"
              >
                <MiuixIcon :icon="More" :size="20" />
              </MiuixIconButton>
            </div>
          </template>
        </MiuixTopAppBar>
      </div>

      <main
        class="kd-scroll"
        :class="{ 'kd-scroll--fill': session.page.kind === 'logs' }"
      >
        <div
          v-if="session.notice || (session.readOnly && !isDesktop)"
          class="kd-container"
          style="margin-bottom: 12px"
        >
          <div v-if="session.readOnly && !isDesktop" class="kd-row">
            <StatusBadge :label="t('read-only')" tone="warn" :dot="false" />
          </div>
          <div v-if="session.notice" class="kd-notice" role="alert">
            <span>{{ t(session.notice) }}</span>
          </div>
        </div>

        <OverviewPage v-if="session.page.kind === 'overview'" />
        <ContainersPage v-else-if="session.page.kind === 'containers'" />
        <DetailPage
          v-else-if="session.page.kind === 'detail'"
          :name="session.page.name"
        />
        <ConfigPage
          v-else-if="session.page.kind === 'config'"
          :name="session.page.name"
        />
        <ServicesPage
          v-else-if="session.page.kind === 'services'"
          :name="session.page.name"
          :manager="session.page.manager"
        />
        <LogsPage
          v-else-if="session.page.kind === 'logs'"
          :source="session.page.source"
        />
        <MigrationPage v-else-if="session.page.kind === 'migration'" />
        <TasksPage v-else-if="session.page.kind === 'tasks'" />
        <TaskDetailPage v-else-if="session.page.kind === 'task'" />
        <SystemPage v-else-if="session.page.kind === 'system'" />
      </main>

      <!-- Mobile Bottom Navigation -->
      <div v-if="!isDesktop" class="kd-bottom-nav">
        <MiuixNavigationBar v-model="activePrimaryIndex" :items="primaryItems">
          <template #icon="{ index, selected }">
            <MiuixIcon
              :icon="primaryIcons[index]"
              :size="22"
              :weight="selected ? 'demibold' : 'regular'"
            />
          </template>
        </MiuixNavigationBar>
      </div>
    </div>

    <!-- More / Preferences Sheet -->
    <MiuixBottomSheet v-model="moreSheetOpen" :title="t('more')">
      <div class="kd-card-body" style="padding: 4px 0 24px">
        <MiuixCard v-if="!isDesktop">
          <MiuixArrowPreference
            :title="t('migration')"
            @click="navigateFromMore({ kind: 'migration' })"
          >
            <template #start>
              <MiuixIcon :icon="Backup" :size="20" />
            </template>
          </MiuixArrowPreference>
          <MiuixDivider />
          <MiuixArrowPreference
            :title="t('system')"
            @click="navigateFromMore({ kind: 'system' })"
          >
            <template #start>
              <MiuixIcon :icon="Info" :size="20" />
            </template>
          </MiuixArrowPreference>
        </MiuixCard>

        <MiuixSmallTitle :text="t('appearance')" />
        <MiuixTabRow v-model="themeIndex" :tabs="themeLabels" contour />

        <MiuixCard>
          <MiuixArrowPreference :title="t('language')" @click="toggleLocale">
            <template #start>
              <MiuixIcon :icon="Translate" :size="20" />
            </template>
          </MiuixArrowPreference>
          <MiuixDivider />
          <MiuixArrowPreference :title="t('logout')" @click="handleSignOut">
            <template #start>
              <MiuixIcon :icon="Lock" :size="20" />
            </template>
          </MiuixArrowPreference>
        </MiuixCard>
      </div>
    </MiuixBottomSheet>

    <TerminalOverlay
      v-if="session.terminalContainer"
      :name="session.terminalContainer"
    />
  </div>

  <MiuixSnackbarHost />
</template>
