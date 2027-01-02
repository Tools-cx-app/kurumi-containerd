import { Image, View } from "nsh";
import {
  BasicComponent,
  Button,
  Card,
  HorizontalDivider,
  Icon,
  MiuixText,
  ScrollArea,
  SmallTitle,
  Tab,
  TabRow,
  TextButton,
} from "nsh-miuix";
import appIcon from "../../assets/icon.svg";
import type { AppearanceMode } from "../api/types";
import { toggleAppLocale, tr } from "../i18n";
import {
  appearance,
  connectDaemon,
  connecting,
  loginError,
  platformInfo,
  updateAppearance,
} from "../state/store";
import { MiuixBanner, MiuixKeyValueRow, StatusBadge } from "../ui/miuix";

export function ConnectPage() {
  const info = () => platformInfo();
  const isBinder = () => info().transport === "binder";

  const submit = () => {
    if (connecting()) return;
    connectDaemon().catch(() => {});
  };

  return (
    <View class="w-full h-full flex-1 min-h-0 flex-col pt-[env(safe-area-inset-top)] pb-[env(safe-area-inset-bottom)]">
      <View class="flex-row items-center justify-end px-4 py-2.5">
        <TextButton
          variant="primary"
          size="sm"
          testID="connect-language-toggle"
          onPress={toggleAppLocale}
        >
          {tr("language")}
        </TextButton>
      </View>

      <ScrollArea autoInsets={false} emitScroll={false}>
        <View class="w-full items-center px-4 pb-10 pt-2">
          <View class="w-full max-w-[460px] flex-col gap-4">
            <View class="items-center gap-3 py-2">
              <Image src={appIcon} class="h-16 w-16 rounded-[18px]" />
              <View class="items-center gap-1">
                <MiuixText textType="title2" weight="bold">
                  {tr("appName")}
                </MiuixText>
                <MiuixText textType="body2" tone="muted">
                  {tr("appSubtitle")}
                </MiuixText>
              </View>
            </View>

            <View class="flex-col gap-1">
              <SmallTitle text={tr("signIn")} />
              <Card>
                <BasicComponent
                  title={tr("rootStatus")}
                  summary={`uid=${info().uid} / euid=${info().euid}`}
                  interactive={false}
                  startAction={
                    <Icon name={info().is_root ? "SecurityCheck" : "Shield"} size="md" />
                  }
                  endAction={
                    <StatusBadge
                      label={info().is_root ? tr("rootVerified") : tr("rootRequired")}
                      tone={info().is_root ? "success" : "warning"}
                    />
                  }
                />
                <HorizontalDivider />
                <MiuixKeyValueRow
                  label={tr("transport")}
                  value={isBinder() ? tr("transportBinder") : tr("transportUds")}
                  icon="Link"
                />
                <HorizontalDivider />
                <MiuixKeyValueRow
                  label={tr("endpoint")}
                  value={info().endpoint}
                  icon="Device"
                  mono
                />
                <If when={info().data_dir}>
                  {(dir) => (
                    <View>
                      <HorizontalDivider />
                      <MiuixKeyValueRow
                        label={tr("dataDir")}
                        value={dir()}
                        icon="Folder"
                        mono
                      />
                    </View>
                  )}
                </If>
              </Card>
            </View>

            <MiuixText textType="footnote1" tone="muted" class="px-2">
              {tr("rootElevationHint")}
            </MiuixText>

            <If when={loginError()}>
              {(msg) => (
                <MiuixBanner
                  message={msg()}
                  tone="error"
                  onDismiss={() => loginError.set(null)}
                />
              )}
            </If>

            <Button
              variant="primary"
              size="lg"
              loading={connecting()}
              testID="connect-button"
              class="w-full"
              onPress={submit}
            >
              {connecting() ? tr("connecting") : tr("rootConnect")}
            </Button>

            <View class="pt-2">
              <TabRow
                variant="glassSegmented"
                value={appearance()}
                accessibilityLabel={tr("appearance")}
                onChange={(e) => {
                  if (e.value === "system" || e.value === "light" || e.value === "dark") {
                    updateAppearance(e.value as AppearanceMode);
                  }
                }}
              >
                <Tab value="system">{tr("themeSystem")}</Tab>
                <Tab value="light">{tr("themeLight")}</Tab>
                <Tab value="dark">{tr("themeDark")}</Tab>
              </TabRow>
            </View>
          </View>
        </View>
      </ScrollArea>
    </View>
  );
}
