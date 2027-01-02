<!-- Copyright (C) 2026 Tools-cx-app -->
<!-- SPDX-License-Identifier: GPL-v3-only -->

<script setup lang="ts">
import { ref } from "vue";
import {
  MiuixButton,
  MiuixCard,
  MiuixIcon,
  MiuixIconButton,
  MiuixInput,
  MiuixText,
  useTheme,
} from "miuix-vue";
import { Hide, Show, Theme as ThemeIcon, Translate } from "miuix-vue/icons";
import { connect, session } from "../store/session";
import { t, toggleLocale } from "../i18n";

const serverUrl = ref(session.serverUrl);
const token = ref("");
const showToken = ref(false);
const { mode, setThemeMode } = useTheme();

function cycleTheme() {
  const next =
    mode.value === "system" ? "light" : mode.value === "light" ? "dark" : "system";
  setThemeMode(next);
  try {
    localStorage.setItem("kurumidroid.themeMode", next);
  } catch {
    // Ignore storage errors
  }
}

async function handleSubmit() {
  if (!token.value.trim() || session.connecting) return;
  const ok = await connect(token.value, serverUrl.value);
  if (ok) {
    token.value = "";
  }
}
</script>

<template>
  <div class="kd-login-page">
    <MiuixCard class="kd-login-card">
      <form class="kd-card-body" @submit.prevent="handleSubmit">
        <div class="kd-row kd-row--between">
          <img class="kd-login-logo" :src="'./icon.svg'" alt="Kurumidroid" />
          <div class="kd-row">
            <MiuixIconButton :aria-label="t('appearance')" @click="cycleTheme">
              <MiuixIcon :icon="ThemeIcon" :size="20" />
            </MiuixIconButton>
            <MiuixIconButton :aria-label="t('language-label')" @click="toggleLocale">
              <MiuixIcon :icon="Translate" :size="20" />
            </MiuixIconButton>
          </div>
        </div>

        <div>
          <MiuixText type="title2" weight="bold">Kurumidroid</MiuixText>
          <MiuixText type="body2" color="var(--m-color-on-surface-variant-summary)">
            {{ t("sign-in-subtitle") }}
          </MiuixText>
        </div>

        <div class="kd-field">
          <span class="kd-field-label">{{ t("server-url") }}</span>
          <MiuixInput
            v-model="serverUrl"
            :placeholder="t('server-url-hint')"
            :disabled="session.connecting"
          />
        </div>

        <div class="kd-field">
          <span class="kd-field-label">{{ t("api-token") }}</span>
          <label
            class="m-input m-input--with-trailing kd-token-field"
            :class="{ 'm-input--disabled': session.connecting }"
          >
            <span class="m-input__content">
              <input
                v-model="token"
                class="m-input__field kd-token-input"
                :type="showToken ? 'text' : 'password'"
                :placeholder="t('api-token')"
                autocomplete="off"
                autocapitalize="off"
                autocorrect="off"
                spellcheck="false"
                :disabled="session.connecting"
              />
            </span>
            <span class="m-input__icon m-input__icon--trailing">
              <MiuixIconButton
                type="button"
                :aria-label="showToken ? 'Hide token' : 'Show token'"
                @click.prevent="showToken = !showToken"
              >
                <MiuixIcon :icon="showToken ? Hide : Show" :size="20" />
              </MiuixIconButton>
            </span>
          </label>
        </div>

        <div v-if="session.loginError" class="kd-notice" role="alert">
          {{ t(session.loginError) }}
        </div>

        <MiuixButton
          type="primary"
          :disabled="session.connecting || !token.trim()"
          @click="handleSubmit"
        >
          {{ session.connecting ? t("connecting") : t("connect") }}
        </MiuixButton>
      </form>
    </MiuixCard>
  </div>
</template>
