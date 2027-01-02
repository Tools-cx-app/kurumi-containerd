import { Image, View } from "nsh";
import {
  BasicComponent,
  Button,
  Card,
  HorizontalDivider,
  Icon,
  MiuixText,
  ScrollArea,
  ScrollSync,
  SmallTitle,
  Tab,
  TabRow,
  TextButton,
  TopAppBar,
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
  themeStyle,
  updateAppearance,
} from "../state/store";
import { MiuixBanner, MiuixKeyValueRow, StatusBadge } from "../ui/miuix";

export function ConnectPage() {
  const info = () => platformInfo();
  const isBinder = () => info().transport === "binder";
  const isGlass = () => themeStyle() === "os4";

  const submit = () => {
    if (connecting()) return;
    connectDaemon().catch(() => {});
  };

  const renderLanguageAction = () => (
    <TextButton
      variant="primary"
      size="sm"
      testID="connect-language-toggle"
      onPress={toggleAppLocale}
    >
      {tr("language")}
    </TextButton>
  );

  return (
    <View class="w-full h-full flex-1 min-h-0 flex-col">
      <ScrollSync class="w-full flex-1 min-h-0">
        <If when={!isGlass()}>
          <TopAppBar
            title=""
            hideTitle={true}
            large={false}
            glass={false}
            actions={renderLanguageAction()}
          />
        </If>

        <ScrollArea
          topInset={isGlass() ? 56 : 0}
          autoInsets={false}
          emitScroll={false}
        >
          <View
            class={
              isGlass()
                ? "w-full items-center px-[12px] pb-[16px]"
                : "w-full items-center px-[12px] pt-[6px] pb-[16px]"
            }
          >
            <View class="w-full max-w-[460px] flex-col gap-[12px]">
              <Card padded>
                <View class="flex-row items-center gap-3.5">
                  <Image src={appIcon} class="h-12 w-12 rounded-[14px]" />
                  <View class="flex-1 min-w-0 flex-col gap-0.5">
                    <MiuixText textType="title3" weight="bold">
                      {tr("appName")}
                    </MiuixText>
                    <MiuixText textType="footnote1" tone="muted">
                      {tr("appSubtitle")}
                    </MiuixText>
                  </View>
                </View>
              </Card>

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
                  stacked
                />
                <HorizontalDivider />
                <MiuixKeyValueRow
                  label={tr("endpoint")}
                  value={info().endpoint}
                  icon="Device"
                  mono
                  stacked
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
                        stacked
                      />
                    </View>
                  )}
                </If>
              </Card>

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
            </View>
          </View>
        </ScrollArea>

        <If when={isGlass()}>
          <View class="absolute top-0 left-0 right-0">
            <TopAppBar
              title=""
              hideTitle={true}
              large={false}
              glass={true}
              progressiveBlur={true}
              actions={renderLanguageAction()}
            />
          </View>
        </If>
      </ScrollSync>

      <View class="w-full items-center px-[12px] pt-[10px] pb-[16px]">
        <View class="w-full max-w-[460px] pb-[env(safe-area-inset-bottom)]">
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
        </View>
      </View>
    </View>
  );
}
