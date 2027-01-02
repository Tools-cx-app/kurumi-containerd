import { Scroll, Text, View } from "nsh";
import type { AppearanceMode } from "../api/types";
import { toggleAppLocale, tr } from "../i18n";
import {
  apiVersion,
  appearance,
  bridgeInfo,
  daemonAvailable,
  loadSystemReport,
  reloadDaemon,
  signOut,
  systemLoading,
  systemReport,
  updateAppearance,
} from "../state/store";
import {
  UiBadge,
  UiButton,
  UiCard,
  UiEmpty,
  UiKeyValue,
  UiSectionTitle,
  UiTabs,
} from "../ui/primitives";

export function SystemPage() {
  const appearanceItems = () =>
    [
      { value: "system", label: tr("themeSystem") },
      { value: "light", label: tr("themeLight") },
      { value: "dark", label: tr("themeDark") },
    ] as const satisfies readonly { value: AppearanceMode; label: string }[];

  const handshake = () => bridgeInfo();

  return (
    <Scroll class="flex-1" contentClass="p-4 gap-4 pb-8">
      <View class="flex-row flex-wrap items-center justify-between gap-2">
        <Text class="text-lg font-bold text-foreground">{tr("system")}</Text>
        <View class="flex-row items-center gap-2">
          <UiButton
            label={tr("reloadDaemon")}
            variant="secondary"
            size="sm"
            icon="restart"
            onPress={() => reloadDaemon().catch(() => {})}
          />
          <UiButton
            label={tr("refresh")}
            variant="outline"
            size="sm"
            icon="refresh"
            onPress={() => loadSystemReport().catch(() => {})}
          />
        </View>
      </View>

      <UiCard class="gap-1">
        <UiKeyValue
          label={tr("transport")}
          value={
            handshake()?.transport === "binder"
              ? tr("transportBinder")
              : tr("transportUds")
          }
        />
        <UiKeyValue label={tr("endpoint")} value={handshake()?.endpoint ?? "—"} mono />
        <UiKeyValue
          label={tr("rootStatus")}
          value={handshake()?.root_verified ? tr("rootVerified") : tr("rootRequired")}
        />
        <UiKeyValue label={tr("elevationMethod")} value={handshake()?.elevation ?? "—"} mono />
        <UiKeyValue label={tr("version")} value={apiVersion() ? `v${apiVersion()}` : "—"} mono />
        <UiKeyValue
          label={tr("daemon")}
          value={daemonAvailable() ? tr("available") : tr("unavailable")}
        />
      </UiCard>

      <UiSectionTitle title={tr("appearance")} />
      <UiCard class="gap-3">
        <UiTabs
          items={appearanceItems()}
          value={appearance()}
          onChange={updateAppearance}
          accessibilityLabel={tr("appearance")}
        />
        <View class="flex-row flex-wrap items-center gap-2">
          <UiButton
            label={tr("language")}
            variant="secondary"
            size="sm"
            icon="globe"
            onPress={toggleAppLocale}
          />
          <UiButton
            label={tr("disconnect")}
            variant="destructive"
            size="sm"
            icon="logout"
            onPress={() => signOut()}
          />
        </View>
      </UiCard>

      <UiSectionTitle title={tr("capabilities")} />
      <If
        when={systemReport()}
        else={
          <UiEmpty
            icon="system"
            title={systemLoading() ? tr("loading") : tr("unavailable")}
          />
        }
      >
        {(report) => (
          <View class="gap-3">
            <UiCard class="gap-1">
              <UiKeyValue label={tr("host")} value={report().host} />
              <UiKeyValue
                label={tr("namespaces")}
                value={report().required_namespaces_available ? tr("available") : tr("unavailable")}
              />
            </UiCard>

            <View class="gap-2">
              <Each of={report().capabilities} key={(cap) => cap.name}>
                {(cap) => (
                  <UiCard class="gap-1.5">
                    <View class="flex-row items-center justify-between gap-2">
                      <Text class="text-sm font-semibold text-foreground">{cap().name}</Text>
                      <UiBadge
                        label={cap().available ? tr("available") : tr("unavailable")}
                        tone={cap().available ? "success" : "danger"}
                      />
                    </View>
                    <If when={cap().detail}>
                      <Text class="text-xs text-muted-foreground">{cap().detail}</Text>
                    </If>
                  </UiCard>
                )}
              </Each>
            </View>
          </View>
        )}
      </If>
    </Scroll>
  );
}
