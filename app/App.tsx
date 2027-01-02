import { cleanup, Image, mount, platform, signal, Text, token, View } from "nsh";
import { Application } from "nsh/desktop";
import {
  BackHandler,
  Icon as MobileTabIcon,
  isAvailable as mobileTabBarAvailable,
  TabBar,
} from "nsh/mobile";
import appIcon from "./assets/icon.svg";
import { loadSavedLocale, toggleAppLocale, tr } from "./src/i18n";
import { ArchivesPage } from "./src/pages/ArchivesPage";
import { ConfigEditorPage } from "./src/pages/ConfigEditorPage";
import { ConnectPage } from "./src/pages/ConnectPage";
import { ContainerDetailPage } from "./src/pages/ContainerDetailPage";
import { ContainersPage } from "./src/pages/ContainersPage";
import { LogsPage } from "./src/pages/LogsPage";
import { OverviewPage } from "./src/pages/OverviewPage";
import { ServicesPage } from "./src/pages/ServicesPage";
import { SystemPage } from "./src/pages/SystemPage";
import { TaskDetailPage } from "./src/pages/TaskDetailPage";
import { TasksPage } from "./src/pages/TasksPage";
import { TerminalPage } from "./src/pages/TerminalPage";
import {
  bridgeInfo,
  canGoBack,
  clearNotice,
  connected,
  daemonAvailable,
  goBack,
  initPreferences,
  navigateTo,
  notice,
  primaryDestinationFor,
  reconnectingCount,
  route,
  signOut,
  tasks,
  type PrimaryDestination,
  type Route,
} from "./src/state/store";
import { Icon, iconSvg, type IconName } from "./src/ui/icons";
import { UiBadge, UiButton, UiNotice } from "./src/ui/primitives";

const PRIMARY_TABS: readonly {
  id: PrimaryDestination;
  icon: IconName;
  route: () => Route;
}[] = [
  { id: "overview", icon: "overview", route: () => ({ name: "overview" }) },
  { id: "containers", icon: "containers", route: () => ({ name: "containers" }) },
  { id: "logs", icon: "logs", route: () => ({ name: "logs", source: { kind: "daemon" } }) },
  { id: "tasks", icon: "tasks", route: () => ({ name: "tasks" }) },
];

function ActivePage() {
  const current = () => route();
  const detailRoute = () => {
    const r = current();
    return r.name === "detail" ? r : null;
  };
  const configRoute = () => {
    const r = current();
    return r.name === "config" ? r : null;
  };
  const servicesRoute = () => {
    const r = current();
    return r.name === "services" ? r : null;
  };
  const terminalRoute = () => {
    const r = current();
    return r.name === "terminal" ? r : null;
  };
  const taskRoute = () => {
    const r = current();
    return r.name === "task" ? r : null;
  };
  return (
    <View class="flex-1">
      <If when={current().name === "overview"}>
        <OverviewPage />
      </If>
      <If when={current().name === "containers"}>
        <ContainersPage />
      </If>
      <If when={detailRoute()}>
        {(r) => <ContainerDetailPage name={r().container} />}
      </If>
      <If when={configRoute()}>
        {(r) => <ConfigEditorPage container={r().container} />}
      </If>
      <If when={servicesRoute()}>
        {(r) => <ServicesPage container={r().container} initialManager={r().manager} />}
      </If>
      <If when={terminalRoute()}>
        {(r) => <TerminalPage container={r().container} />}
      </If>
      <If when={current().name === "logs"}>
        <LogsPage />
      </If>
      <If when={current().name === "archives"}>
        <ArchivesPage />
      </If>
      <If when={current().name === "tasks"}>
        <TasksPage />
      </If>
      <If when={taskRoute()}>
        {(r) => <TaskDetailPage id={r().id} />}
      </If>
      <If when={current().name === "system"}>
        <SystemPage />
      </If>
    </View>
  );
}

function NavRailItem(props: {
  label: string;
  icon: IconName;
  active: boolean;
  badge?: string | null;
  testID?: string;
  onPress: () => void;
}) {
  const iconTint = () =>
    props.active ? token("primary-foreground") : token("muted-foreground");

  return (
    <View
      role="button"
      testID={props.testID}
      accessibilityLabel={props.label}
      onPress={props.onPress}
      class={`flex-row items-center justify-between gap-2 rounded-lg px-3 py-2.5 ${
        props.active ? "bg-primary" : "bg-transparent active:bg-accent"
      }`}
    >
      <View class="flex-row items-center gap-2.5">
        <Icon name={props.icon} size={17} tint={iconTint()} />
        <Text
          class={`text-sm font-medium ${
            props.active ? "text-primary-foreground" : "text-foreground"
          }`}
        >
          {props.label}
        </Text>
      </View>
      <If when={props.badge}>
        {(val) => (
          <View class="rounded-full bg-secondary px-1.5 py-0.5">
            <Text class="text-xs font-semibold text-secondary-foreground">{val()}</Text>
          </View>
        )}
      </If>
    </View>
  );
}

function Shell() {
  const moreOpen = signal(false);

  const runningTasksCount = () => tasks().filter((t) => t.status === "running").length;
  const activeTabIndex = () => {
    const dest = primaryDestinationFor(route());
    const idx = PRIMARY_TABS.findIndex((item) => item.id === dest);
    return idx === -1 ? PRIMARY_TABS.length : idx;
  };

  const selectPrimary = (index: number) => {
    moreOpen.set(false);
    const tab = PRIMARY_TABS[index];
    if (tab) {
      navigateTo(tab.route(), { reset: true });
    }
  };

  const transportLabel = () => {
    const info = bridgeInfo();
    if (!info) return "UDS";
    return info.transport === "binder" ? "Binder · root" : "UDS · root";
  };

  const stopBack = BackHandler.on("press", () => {
    if (moreOpen()) {
      moreOpen.set(false);
      return true;
    }
    return goBack();
  });
  cleanup(() => stopBack());

  const tabBarItems = () =>
    PRIMARY_TABS.map((tab) => ({
      title: tr(tab.id),
      icon: <MobileTabIcon svg={iconSvg(tab.icon)} />,
      badge:
        tab.id === "tasks" && runningTasksCount() > 0
          ? String(runningTasksCount())
          : null,
    }));

  if (platform.desktop) {
    return (
      <View class="flex-1 flex-row bg-background">
        <View class="w-56 border-r border-border bg-card p-3 justify-between">
          <View class="gap-4">
            <View class="flex-row items-center gap-2.5 px-1.5 py-1">
              <Image src={appIcon} class="h-8 w-8 rounded-lg" />
              <View class="flex-1 gap-0.5">
                <Text class="text-sm font-bold text-foreground">{tr("appName")}</Text>
                <Text class="text-xs font-mono text-muted-foreground">{transportLabel()}</Text>
              </View>
            </View>

            <View class="gap-1">
              <NavRailItem
                label={tr("overview")}
                icon="overview"
                active={primaryDestinationFor(route()) === "overview"}
                testID="nav-overview"
                onPress={() => selectPrimary(0)}
              />
              <NavRailItem
                label={tr("containers")}
                icon="containers"
                active={primaryDestinationFor(route()) === "containers"}
                testID="nav-containers"
                onPress={() => selectPrimary(1)}
              />
              <NavRailItem
                label={tr("logs")}
                icon="logs"
                active={primaryDestinationFor(route()) === "logs"}
                testID="nav-logs"
                onPress={() => selectPrimary(2)}
              />
              <NavRailItem
                label={tr("tasks")}
                icon="tasks"
                active={primaryDestinationFor(route()) === "tasks"}
                badge={runningTasksCount() > 0 ? String(runningTasksCount()) : null}
                testID="nav-tasks"
                onPress={() => selectPrimary(3)}
              />
            </View>

            <View class="border-t border-border pt-3 gap-1">
              <NavRailItem
                label={tr("archives")}
                icon="archives"
                active={route().name === "archives"}
                testID="nav-archives"
                onPress={() => navigateTo({ name: "archives" }, { reset: true })}
              />
              <NavRailItem
                label={tr("system")}
                icon="system"
                active={route().name === "system"}
                testID="nav-system"
                onPress={() => navigateTo({ name: "system" }, { reset: true })}
              />
            </View>
          </View>

          <View class="border-t border-border pt-3 gap-1.5">
            <UiButton
              label={tr("language")}
              variant="ghost"
              size="sm"
              icon="globe"
              fullWidth
              onPress={toggleAppLocale}
            />
            <UiButton
              label={tr("disconnect")}
              variant="outline"
              size="sm"
              icon="logout"
              fullWidth
              testID="disconnect-button"
              onPress={() => signOut()}
            />
          </View>
        </View>

        <View class="flex-1 bg-background">
          <View class="flex-row items-center justify-between gap-2 border-b border-border bg-card px-4 py-2.5">
            <View class="flex-row items-center gap-2">
              <If when={canGoBack()}>
                <UiButton
                  label={tr("back")}
                  variant="ghost"
                  size="sm"
                  icon="back"
                  onPress={() => goBack()}
                />
              </If>
              <Text class="text-sm font-semibold text-foreground">{tr("appName")}</Text>
            </View>
            <View class="flex-row items-center gap-2">
              <UiBadge
                label={transportLabel()}
                tone="info"
              />
              <UiBadge
                label={
                  !daemonAvailable()
                    ? tr("offline")
                    : reconnectingCount() > 0
                      ? tr("reconnecting")
                      : tr("connected")
                }
                tone={
                  !daemonAvailable()
                    ? "danger"
                    : reconnectingCount() > 0
                      ? "warning"
                      : "success"
                }
              />
            </View>
          </View>

          <If when={notice()}>
            {(item) => (
              <View class="px-4 pt-3">
                <UiNotice
                  message={item().message}
                  tone={item().tone}
                  onDismiss={clearNotice}
                />
              </View>
            )}
          </If>

          <ActivePage />
        </View>
      </View>
    );
  }

  return (
    <View class="flex-1 bg-background pt-[env(safe-area-inset-top)] pr-[env(safe-area-inset-right)] pl-[env(safe-area-inset-left)]">
      <View class="flex-row items-center justify-between gap-2 border-b border-border bg-card px-3 py-2.5">
        <View class="flex-row items-center gap-2">
          <If when={canGoBack()}>
            <UiButton
              label={tr("back")}
              variant="ghost"
              size="sm"
              icon="back"
              onPress={() => goBack()}
            />
          </If>
          <Image src={appIcon} class="h-7 w-7 rounded-lg" />
          <Text class="text-sm font-bold text-foreground">{tr("appName")}</Text>
        </View>
        <View class="flex-row items-center gap-1.5">
          <UiBadge label={transportLabel()} tone="info" />
          <UiButton
            label={tr("more")}
            variant={moreOpen() ? "primary" : "ghost"}
            size="sm"
            icon="more"
            testID="mobile-more-button"
            onPress={() => moreOpen.update((open) => !open)}
          />
        </View>
      </View>

      <If when={moreOpen()}>
        <View class="border-b border-border bg-card px-3 py-2.5 gap-2">
          <View class="flex-row flex-wrap items-center gap-2">
            <UiButton
              label={tr("archives")}
              variant={route().name === "archives" ? "primary" : "secondary"}
              size="sm"
              icon="archives"
              onPress={() => {
                moreOpen.set(false);
                navigateTo({ name: "archives" }, { reset: true });
              }}
            />
            <UiButton
              label={tr("system")}
              variant={route().name === "system" ? "primary" : "secondary"}
              size="sm"
              icon="system"
              onPress={() => {
                moreOpen.set(false);
                navigateTo({ name: "system" }, { reset: true });
              }}
            />
            <UiButton
              label={tr("language")}
              variant="outline"
              size="sm"
              icon="globe"
              onPress={() => {
                moreOpen.set(false);
                toggleAppLocale();
              }}
            />
            <UiButton
              label={tr("disconnect")}
              variant="destructive"
              size="sm"
              icon="logout"
              onPress={() => {
                moreOpen.set(false);
                signOut();
              }}
            />
          </View>
        </View>
      </If>

      <If when={notice()}>
        {(item) => (
          <View class="px-3 pt-2.5">
            <UiNotice message={item().message} tone={item().tone} onDismiss={clearNotice} />
          </View>
        )}
      </If>

      <ActivePage />

      <If
        when={mobileTabBarAvailable}
        else={
          <View class="flex-row items-center justify-around border-t border-border bg-card px-2 py-2 pb-[env(safe-area-inset-bottom)]">
            <Each of={PRIMARY_TABS} key={(tab) => tab.id}>
              {(tab, index) => (
                <View
                  role="button"
                  testID={`tab-${tab().id}`}
                  onPress={() => selectPrimary(index())}
                  class={`flex-1 items-center gap-1 rounded-lg py-1.5 ${
                    activeTabIndex() === index() ? "bg-primary/15" : "bg-transparent"
                  }`}
                >
                  <Icon
                    name={tab().icon}
                    size={18}
                    tint={
                      activeTabIndex() === index()
                        ? token("primary")
                        : token("muted-foreground")
                    }
                  />
                  <Text
                    class={`text-xs font-medium ${
                      activeTabIndex() === index()
                        ? "text-primary"
                        : "text-muted-foreground"
                    }`}
                  >
                    {tr(tab().id)}
                  </Text>
                </View>
              )}
            </Each>
          </View>
        }
      >
        <TabBar
          items={tabBarItems()}
          selectedIndex={activeTabIndex()}
          onChange={(ev) => selectPrimary(ev.index)}
          class="bg-card"
        />
      </If>
    </View>
  );
}

function App() {
  loadSavedLocale().catch(() => {});
  initPreferences().catch(() => {});

  const stopQuit = Application.on("quit", () => {
    signOut();
  });
  cleanup(() => {
    stopQuit();
    signOut();
  });

  return (
    <If when={connected()} else={<ConnectPage />}>
      <Shell />
    </If>
  );
}

mount(App);
