import { Image, Scroll, signal, Text, View } from "nsh";
import appIcon from "../../assets/icon.svg";
import type { AppearanceMode } from "../api/types";
import { toggleAppLocale, tr } from "../i18n";
import {
  appearance,
  binaryPathPref,
  connectDaemon,
  connecting,
  homePathPref,
  loginError,
  platformInfo,
  updateAppearance,
} from "../state/store";
import {
  UiBadge,
  UiButton,
  UiCard,
  UiField,
  UiKeyValue,
  UiNotice,
  UiTabs,
} from "../ui/primitives";

export function ConnectPage() {
  const binaryDraft = signal(binaryPathPref());
  const homeDraft = signal(homePathPref());

  const info = () => platformInfo();
  const isBinder = () => info().transport === "binder";

  const submit = () => {
    if (connecting()) return;
    connectDaemon(binaryDraft(), homeDraft()).catch(() => {});
  };

  const appearanceItems = () =>
    [
      { value: "system", label: tr("themeSystem") },
      { value: "light", label: tr("themeLight") },
      { value: "dark", label: tr("themeDark") },
    ] as const satisfies readonly { value: AppearanceMode; label: string }[];

  return (
    <View class="flex-1 bg-background pt-[env(safe-area-inset-top)] pr-[env(safe-area-inset-right)] pb-[env(safe-area-inset-bottom)] pl-[env(safe-area-inset-left)]">
      <View class="flex-row items-center justify-end gap-2 px-4 py-3">
        <UiButton
          label={tr("language")}
          variant="ghost"
          size="sm"
          icon="globe"
          testID="connect-language-toggle"
          onPress={toggleAppLocale}
        />
      </View>

      <Scroll class="flex-1" contentClass="grow items-center justify-center px-5 pb-10">
        <View class="w-full max-w-[460px] gap-5">
          <View class="items-center gap-3">
            <Image src={appIcon} class="h-16 w-16 rounded-2xl" />
            <View class="items-center gap-1">
              <Text class="text-2xl font-bold text-foreground">{tr("appName")}</Text>
              <Text class="text-sm text-muted-foreground">{tr("appSubtitle")}</Text>
            </View>
          </View>

          <UiCard class="p-5 gap-4">
            <View class="flex-row items-center justify-between gap-2">
              <Text class="text-base font-semibold text-foreground">{tr("signIn")}</Text>
              <UiBadge
                label={info().is_root ? tr("rootVerified") : tr("rootRequired")}
                tone={info().is_root ? "success" : "warning"}
              />
            </View>

            <Text class="text-xs text-muted-foreground">{tr("rootElevationHint")}</Text>

            <View class="rounded-lg bg-muted/60 px-3 py-2 gap-0.5">
              <UiKeyValue
                label={tr("transport")}
                value={isBinder() ? tr("transportBinder") : tr("transportUds")}
              />
              <UiKeyValue label={tr("endpoint")} value={info().endpoint} mono />
              <UiKeyValue
                label={tr("rootStatus")}
                value={`uid=${info().uid} / euid=${info().euid}`}
                mono
              />
            </View>

            <If when={loginError()}>
              {(msg) => (
                <UiNotice
                  message={msg()}
                  tone="error"
                  onDismiss={() => loginError.set(null)}
                />
              )}
            </If>

            <UiField
              label={tr("binaryPath")}
              value={binaryDraft()}
              placeholder={tr("binaryPathPlaceholder")}
              monospace
              testID="binary-path"
              onChange={(val) => {
                binaryDraft.set(val);
                if (loginError()) loginError.set(null);
              }}
              onSubmit={submit}
            />

            <UiField
              label={tr("homePath")}
              value={homeDraft()}
              placeholder={tr("homePathPlaceholder")}
              monospace
              testID="home-path"
              onChange={(val) => {
                homeDraft.set(val);
                if (loginError()) loginError.set(null);
              }}
              onSubmit={submit}
            />

            <UiButton
              label={connecting() ? tr("connecting") : tr("rootConnect")}
              variant="primary"
              size="lg"
              fullWidth
              busy={connecting()}
              testID="connect-button"
              onPress={submit}
            />
          </UiCard>

          <View class="items-center gap-2">
            <UiTabs
              items={appearanceItems()}
              value={appearance()}
              onChange={updateAppearance}
              accessibilityLabel={tr("appearance")}
            />
          </View>
        </View>
      </Scroll>
    </View>
  );
}
