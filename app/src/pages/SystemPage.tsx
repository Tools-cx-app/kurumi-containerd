import { View } from "nsh";
import {
  ArrowPreference,
  Badge,
  BasicComponent,
  Card,
  Collapsible,
  DropdownPreference,
  HorizontalDivider,
  Icon,
  IconButton,
  SmallTitle,
  SwitchPreference,
} from "nsh-miuix";
import type { AppearanceMode, ThemeStyleMode } from "../api/types";
import { toggleAppLocale, tr } from "../i18n";
import {
  apiVersion,
  appearance,
  bridgeInfo,
  daemonAvailable,
  loadSystemReport,
  monetEnabled,
  monetKeyColor,
  reloadDaemon,
  signOut,
  systemLoading,
  systemReport,
  themeStyle,
  transportLabel,
  updateAppearance,
  updateMonetEnabled,
  updateMonetKeyColor,
  updateThemeStyle,
} from "../state/store";
import { MiuixEmpty, MiuixKeyValueRow, MiuixPage, StatusBadge } from "../ui/miuix";

export function SystemPage() {
  const handshake = () => bridgeInfo();

  const appearanceItems = () => [
    { value: "system", title: tr("themeSystem") },
    { value: "light", title: tr("themeLight") },
    { value: "dark", title: tr("themeDark") },
  ];

  const themeStyleItems = () => [
    { value: "os4", title: tr("themeStyleOs4") },
    { value: "os3", title: tr("themeStyleOs3") },
  ];

  const monetColorItems = () => [
    { value: "0", title: tr("colorDefault") },
    { value: "1", title: tr("colorBlue") },
    { value: "2", title: tr("colorGreen") },
    { value: "3", title: tr("colorPurple") },
    { value: "4", title: tr("colorYellow") },
    { value: "5", title: tr("colorOrange") },
    { value: "6", title: tr("colorPink") },
    { value: "7", title: tr("colorTeal") },
  ];

  return (
    <MiuixPage
      title={tr("system")}
      primary
      actions={
        <IconButton
          icon="Refresh"
          accessibilityLabel={tr("refresh")}
          onPress={() => loadSystemReport().catch(() => {})}
        />
      }
    >
      <SmallTitle text={tr("connection")} />
      <Card>
        <MiuixKeyValueRow
          label={tr("transport")}
          value={
            handshake()?.transport === "binder"
              ? tr("transportBinder")
              : tr("transportUds")
          }
          icon="Link"
        />
        <HorizontalDivider />
        <MiuixKeyValueRow
          label={tr("endpoint")}
          value={handshake()?.endpoint ?? "—"}
          icon="Device"
          mono
        />
        <HorizontalDivider />
        <MiuixKeyValueRow
          label={tr("dataDir")}
          value={handshake()?.home ?? "—"}
          icon="Folder"
          mono
        />
        <HorizontalDivider />
        <MiuixKeyValueRow
          label={tr("rootStatus")}
          value={handshake()?.root_verified ? tr("rootVerified") : tr("rootRequired")}
          icon="SecurityCheck"
        />
        <HorizontalDivider />
        <MiuixKeyValueRow
          label={tr("elevationMethod")}
          value={handshake()?.elevation ?? "—"}
          icon="Shield"
          mono
        />
        <HorizontalDivider />
        <MiuixKeyValueRow
          label={tr("version")}
          value={apiVersion() ? `v${apiVersion()}` : "—"}
          mono
        />
        <HorizontalDivider />
        <BasicComponent
          title={tr("daemon")}
          interactive={false}
          endAction={
            <StatusBadge
              label={daemonAvailable() ? tr("available") : tr("unavailable")}
              tone={daemonAvailable() ? "success" : "danger"}
            />
          }
        />
      </Card>

      <SmallTitle text={tr("appearance")} />
      <Card>
        <DropdownPreference
          title={tr("appearance")}
          items={appearanceItems()}
          value={appearance()}
          startAction={<Icon name="Sun" size="md" />}
          onChange={(e) => {
            if (e.value === "system" || e.value === "light" || e.value === "dark") {
              updateAppearance(e.value as AppearanceMode);
            }
          }}
        />
        <HorizontalDivider />
        <DropdownPreference
          title={tr("themeStyle")}
          items={themeStyleItems()}
          value={themeStyle()}
          startAction={<Icon name="Tune" size="md" />}
          onChange={(e) => {
            if (e.value === "os4" || e.value === "os3") {
              updateThemeStyle(e.value as ThemeStyleMode);
            }
          }}
        />
        <HorizontalDivider />
        <SwitchPreference
          title={tr("monetDynamicColor")}
          summary={tr("monetDynamicColorSummary")}
          checked={monetEnabled()}
          startAction={<Icon name="ColorPicker" size="md" />}
          onChange={(e) => updateMonetEnabled(e.checked)}
        />
        <Collapsible open={monetEnabled()}>
          <HorizontalDivider />
          <DropdownPreference
            title={tr("monetKeyColor")}
            items={monetColorItems()}
            value={String(monetKeyColor())}
            onChange={(e) => {
              if (e.value !== null) {
                const parsed = Number.parseInt(e.value, 10);
                if (!Number.isNaN(parsed)) {
                  updateMonetKeyColor(parsed);
                }
              }
            }}
          />
        </Collapsible>
        <HorizontalDivider />
        <ArrowPreference
          title={tr("languageLabel")}
          endText={tr("language")}
          startAction={<Icon name="Translate" size="md" />}
          onPress={toggleAppLocale}
        />
      </Card>

      <SmallTitle text={tr("session")} />
      <Card>
        <ArrowPreference
          title={tr("reloadDaemon")}
          startAction={<Icon name="Refresh" size="md" />}
          onPress={() => reloadDaemon().catch(() => {})}
        />
        <HorizontalDivider />
        <BasicComponent
          title={tr("disconnect")}
          summary={transportLabel()}
          startAction={<Icon name="Power" size="md" />}
          endAction={<Badge variant="destructive" text={tr("disconnect")} />}
          testID="system-disconnect-row"
          onPress={() => signOut()}
        />
      </Card>

      <SmallTitle text={tr("capabilities")} />
      <If
        when={systemReport()}
        else={
          <MiuixEmpty
            icon="Settings"
            title={systemLoading() ? tr("loading") : tr("unavailable")}
          />
        }
      >
        {(report) => (
          <View class="flex-col gap-3">
            <Card>
              <MiuixKeyValueRow label={tr("host")} value={report().host} />
              <HorizontalDivider />
              <BasicComponent
                title={tr("namespaces")}
                interactive={false}
                endAction={
                  <StatusBadge
                    label={
                      report().required_namespaces_available
                        ? tr("available")
                        : tr("unavailable")
                    }
                    tone={report().required_namespaces_available ? "success" : "danger"}
                  />
                }
              />
            </Card>

            <Card>
              <Each of={report().capabilities} key={(cap) => cap.name}>
                {(cap, index) => (
                  <View>
                    <If when={index() > 0}>
                      <HorizontalDivider />
                    </If>
                    <BasicComponent
                      title={cap().name}
                      summary={cap().detail || undefined}
                      interactive={false}
                      endAction={
                        <StatusBadge
                          label={cap().available ? tr("available") : tr("unavailable")}
                          tone={cap().available ? "success" : "danger"}
                        />
                      }
                    />
                  </View>
                )}
              </Each>
            </Card>
          </View>
        )}
      </If>
    </MiuixPage>
  );
}
