import { locale as systemLocale, signal, Storage } from "nsh";
import { en, type MessageKey } from "./en";
import { zhCN } from "./zh-CN";

export type AppLocale = "en" | "zh-CN";

const STORAGE_KEY = "kurumidroid.locale";

function detectInitialLocale(): AppLocale {
  const sys = systemLocale().toLowerCase();
  return sys.startsWith("zh") ? "zh-CN" : "en";
}

export const currentLocale = signal<AppLocale>(detectInitialLocale());

export async function loadSavedLocale(): Promise<void> {
  try {
    const saved = await Storage.getItem(STORAGE_KEY);
    if (saved === "en" || saved === "zh-CN") {
      currentLocale.set(saved);
    }
  } catch {
    // Ignore storage read failures on first launch.
  }
}

export function setAppLocale(next: AppLocale): void {
  currentLocale.set(next);
  Storage.setItem(STORAGE_KEY, next).catch(() => {});
}

export function toggleAppLocale(): void {
  setAppLocale(currentLocale() === "en" ? "zh-CN" : "en");
}

export function tr(key: MessageKey, params?: Record<string, string | number>): string {
  const catalog = currentLocale() === "zh-CN" ? zhCN : en;
  let value: string = catalog[key] ?? en[key];
  if (params) {
    for (const [name, replacement] of Object.entries(params)) {
      value = value.replaceAll(`{${name}}`, String(replacement));
    }
  }
  return value;
}

export type { MessageKey };
