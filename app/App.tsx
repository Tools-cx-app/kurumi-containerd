import { cleanup, Image, mount, platform, signal, View } from "nsh";
import { Application } from "nsh/desktop";
import { BackHandler } from "nsh/mobile";
import {
  ArrowPreference,
  Badge,
  BottomSheet,
  Button,
  Card,
  DropdownMenu,
  DropdownMenuItem,
  DropdownMenuSeparator,
  GlassNavigationRail,
  HorizontalDivider,
  Icon,
  IconButton,
  MiuixText,
  NavigationBar,
  NavigationBarItem,
  NavigationRail,
  NavigationRailItem,
  Scaffold,
  Snackbar,
  ThemeScope,
} from "nsh-miuix";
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
  appearance,
  clearNotice,
  connected,
  goBack,
  initPreferences,
  monetEnabled,
  monetKeyColor,
  navigateTo,
  notice,
  primaryDestinationFor,
  route,
  sidebarExpanded,
  signOut,
  tasks,
  themeStyle,
  transportLabel,
} from "./src/state/store";

type NavId = "overview" | "containers" | "logs" | "tasks" | "archives" | "system";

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
    <View class="w-full h-full flex-1 min-h-0 flex-col">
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

function Shell() {
  const moreOpen = signal(false);

  const runningTasksCount = () => tasks().filter((t) => t.status === "running").length;

  const isPrimaryScreen = () => {
    const name = route().name;
    return (
      name === "overview" ||
      name === "containers" ||
      name === "logs" ||
      name === "tasks" ||
      name === "archives" ||
      name === "system"
    );
  };

  const activeNavId = (): NavId => {
    const r = route();
    if (r.name === "archives") return "archives";
    if (r.name === "system") return "system";
    return primaryDestinationFor(r) ?? "overview";
  };

  const selectNav = (id: string) => {
    moreOpen.set(false);
    switch (id) {
      case "overview":
        navigateTo({ name: "overview" }, { reset: true });
        break;
      case "containers":
        navigateTo({ name: "containers" }, { reset: true });
        break;
      case "logs":
        navigateTo({ name: "logs", source: { kind: "daemon" } }, { reset: true });
        break;
      case "tasks":
        navigateTo({ name: "tasks" }, { reset: true });
        break;
      case "archives":
        navigateTo({ name: "archives" }, { reset: true });
        break;
      case "system":
        navigateTo({ name: "system" }, { reset: true });
        break;
    }
  };

  if (typeof BackHandler?.on === "function") {
    const stopBack = BackHandler.on("press", () => {
      if (moreOpen()) {
        moreOpen.set(false);
        return true;
      }
      return goBack();
    });
    cleanup(() => stopBack());
  }

  const glassPrimaryItems = () => [
    { id: "overview", label: tr("overview"), icon: "HomeScreen" },
    { id: "containers", label: tr("containers"), icon: "Layers" },
    { id: "logs", label: tr("logs"), icon: "Log" },
    {
      id: "tasks",
      label: tr("tasks"),
      icon: "Tasks",
      badgeText: runningTasksCount() > 0 ? String(runningTasksCount()) : null,
      badgeDot: false,
    },
  ];

  const glassSecondaryItems = () => [
    { id: "archives", label: tr("archives"), icon: "FilePackage" },
    { id: "system", label: tr("system"), icon: "Settings" },
  ];

  const isOs4 = () => themeStyle() === "os4";

  const renderBottomBar = () => (
    <If
      when={isOs4()}
      else={
        <NavigationBar
          testID="navigation-bar"
          floating={false}
          glass={false}
          displayMode="iconAndText"
        >
          <NavigationBarItem
            label={tr("overview")}
            icon="HomeScreen"
            selected={activeNavId() === "overview"}
            onPress={() => selectNav("overview")}
          />
          <NavigationBarItem
            label={tr("containers")}
            icon="Layers"
            selected={activeNavId() === "containers"}
            onPress={() => selectNav("containers")}
          />
          <NavigationBarItem
            label={tr("logs")}
            icon="Log"
            selected={activeNavId() === "logs"}
            onPress={() => selectNav("logs")}
          />
          <NavigationBarItem
            label={tr("tasks")}
            icon="Tasks"
            badge={
              runningTasksCount() > 0 ? (
                <Badge variant="destructive" text={String(runningTasksCount())} />
              ) : undefined
            }
            selected={activeNavId() === "tasks"}
            onPress={() => selectNav("tasks")}
          />
          <NavigationBarItem
            label={tr("more")}
            icon="More"
            selected={activeNavId() === "archives" || activeNavId() === "system"}
            onPress={() => moreOpen.set(true)}
          />
        </NavigationBar>
      }
    >
      <NavigationBar
        testID="navigation-bar"
        floating={true}
        glass={true}
        displayMode="iconAndText"
        showTrailingAction={true}
        trailingAction={
          <DropdownMenu
            open={moreOpen()}
            placement="top"
            align="end"
            anchorIcon="More"
            onOpenChange={(e) => moreOpen.set(e.open)}
            trigger={
              <IconButton
                icon="More"
                glass={true}
                accessibilityLabel={tr("more")}
                testID="mobile-more-button"
              />
            }
          >
            <DropdownMenuItem
              icon="FilePackage"
              checked={activeNavId() === "archives"}
              onSelect={() => selectNav("archives")}
            >
              {tr("archives")}
            </DropdownMenuItem>
            <DropdownMenuItem
              icon="Settings"
              checked={activeNavId() === "system"}
              onSelect={() => selectNav("system")}
            >
              {tr("system")}
            </DropdownMenuItem>
            <DropdownMenuSeparator />
            <DropdownMenuItem
              icon="Translate"
              onSelect={() => toggleAppLocale()}
            >
              {`${tr("languageLabel")} · ${tr("language")}`}
            </DropdownMenuItem>
            <DropdownMenuSeparator />
            <DropdownMenuItem
              icon="Power"
              destructive
              onSelect={() => {
                moreOpen.set(false);
                signOut();
              }}
            >
              {tr("disconnect")}
            </DropdownMenuItem>
          </DropdownMenu>
        }
      >
        <NavigationBarItem
          label={tr("overview")}
          icon="HomeScreen"
          selected={activeNavId() === "overview"}
          onPress={() => selectNav("overview")}
        />
        <NavigationBarItem
          label={tr("containers")}
          icon="Layers"
          selected={activeNavId() === "containers"}
          onPress={() => selectNav("containers")}
        />
        <NavigationBarItem
          label={tr("logs")}
          icon="Log"
          selected={activeNavId() === "logs"}
          onPress={() => selectNav("logs")}
        />
        <NavigationBarItem
          label={tr("tasks")}
          icon="Tasks"
          badge={
            runningTasksCount() > 0 ? (
              <Badge variant="destructive" text={String(runningTasksCount())} />
            ) : undefined
          }
          selected={activeNavId() === "tasks"}
          onPress={() => selectNav("tasks")}
        />
      </NavigationBar>
    </If>
  );

  const renderClassicRail = () => (
    <NavigationRail
      testID="navigation-rail"
      glass={false}
      width={236}
      header={
        <View class="flex-row items-center gap-2.5 px-3 py-2">
          <Image src={appIcon} class="h-8 w-8 rounded-xl" />
          <View class="flex-1 gap-0.5">
            <MiuixText textType="headline2" weight="bold">
              {tr("appName")}
            </MiuixText>
            <MiuixText textType="footnote2" tone="muted" class="font-mono">
              {transportLabel()}
            </MiuixText>
          </View>
        </View>
      }
      footer={
        <View class="gap-2 px-2 pb-2">
          <Button variant="ghost" size="sm" onPress={toggleAppLocale}>
            {tr("language")}
          </Button>
          <Button
            variant="destructive"
            size="sm"
            testID="disconnect-button"
            onPress={() => signOut()}
          >
            {tr("disconnect")}
          </Button>
        </View>
      }
    >
      <NavigationRailItem
        label={tr("overview")}
        icon="HomeScreen"
        selected={activeNavId() === "overview"}
        onPress={() => selectNav("overview")}
      />
      <NavigationRailItem
        label={tr("containers")}
        icon="Layers"
        selected={activeNavId() === "containers"}
        onPress={() => selectNav("containers")}
      />
      <NavigationRailItem
        label={tr("logs")}
        icon="Log"
        selected={activeNavId() === "logs"}
        onPress={() => selectNav("logs")}
      />
      <NavigationRailItem
        label={tr("tasks")}
        icon="Tasks"
        badge={
          runningTasksCount() > 0 ? (
            <Badge variant="destructive" text={String(runningTasksCount())} />
          ) : undefined
        }
        selected={activeNavId() === "tasks"}
        onPress={() => selectNav("tasks")}
      />
      <HorizontalDivider />
      <NavigationRailItem
        label={tr("archives")}
        icon="FilePackage"
        selected={activeNavId() === "archives"}
        onPress={() => selectNav("archives")}
      />
      <NavigationRailItem
        label={tr("system")}
        icon="Settings"
        selected={activeNavId() === "system"}
        onPress={() => selectNav("system")}
      />
    </NavigationRail>
  );

  return (
    <View class="w-full h-full flex-1 min-h-0 flex-col">
      <Scaffold
        showNavigationRail={platform.desktop}
        floatingNavigationRail={platform.desktop && isOs4()}
        showTopCapsule={false}
        showBottomBar={!platform.desktop && isPrimaryScreen()}
        floatingBottomBar={!platform.desktop && isOs4()}
        glassRail={
          platform.desktop && isOs4() ? (
            <GlassNavigationRail
              expanded={sidebarExpanded()}
              visible={true}
              active={activeNavId()}
              items={glassPrimaryItems()}
              secondaryItems={glassSecondaryItems()}
              showBadges={true}
              onSelect={(e) => selectNav(e.id)}
              onExpandedChange={(e) => sidebarExpanded.set(e.expanded)}
            />
          ) : undefined
        }
        navigationRail={platform.desktop && !isOs4() ? renderClassicRail() : undefined}
        bottomBar={!platform.desktop ? renderBottomBar() : undefined}
        snackbar={
          <Snackbar
            open={notice() !== null}
            message={notice()?.message ?? ""}
            variant={
              notice()?.tone === "success"
                ? "success"
                : notice()?.tone === "error"
                  ? "error"
                  : "default"
            }
            dismissible
            onDismiss={clearNotice}
          />
        }
      >
        <ActivePage />
      </Scaffold>

      <BottomSheet
        open={!isOs4() && moreOpen()}
        title={tr("more")}
        onOpenChange={(e) => moreOpen.set(e.open)}
      >
        <View class="w-full flex-col gap-3 pb-2">
          <Card variant="secondary">
            <ArrowPreference
              title={tr("archives")}
              startAction={<Icon name="FilePackage" size="md" />}
              onPress={() => selectNav("archives")}
            />
            <HorizontalDivider />
            <ArrowPreference
              title={tr("system")}
              startAction={<Icon name="Settings" size="md" />}
              onPress={() => selectNav("system")}
            />
            <HorizontalDivider />
            <ArrowPreference
              title={tr("languageLabel")}
              endText={tr("language")}
              startAction={<Icon name="Translate" size="md" />}
              onPress={() => {
                moreOpen.set(false);
                toggleAppLocale();
              }}
            />
          </Card>
          <MiuixText textType="footnote1" tone="muted" class="text-center">
            {transportLabel()}
          </MiuixText>
          <Button
            variant="destructive"
            size="lg"
            class="w-full"
            onPress={() => {
              moreOpen.set(false);
              signOut();
            }}
          >
            {tr("disconnect")}
          </Button>
        </View>
      </BottomSheet>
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

  const scopedAppearance = () => {
    const mode = appearance();
    return mode === "system" ? undefined : mode;
  };

  return (
    <ThemeScope
      class="w-full h-full flex-1 min-h-0 flex-col"
      appearance={scopedAppearance()}
      themeStyle={themeStyle()}
      monetEnabled={monetEnabled()}
      monetKeyColor={monetKeyColor()}
      monetPaletteStyle={0}
      monetColorSpec={1}
      surface
    >
      <If when={connected()} else={<ConnectPage />}>
        <Shell />
      </If>
    </ThemeScope>
  );
}

mount(App);
