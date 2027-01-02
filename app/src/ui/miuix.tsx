import type { JSX } from "nsh";
import { Canvas, platform, token, View } from "nsh";
import {
  Badge,
  BasicComponent,
  Card,
  Icon,
  IconButton,
  MiuixText,
  ScrollArea,
  ScrollSync,
  TopAppBar,
} from "nsh-miuix";
import { tr } from "../i18n";
import { canGoBack, goBack, sidebarExpanded, themeStyle } from "../state/store";

export type SemanticTone = "neutral" | "success" | "warning" | "danger" | "info";

export function MiuixPage(props: {
  title: string;
  subtitle?: string;
  primary?: boolean;
  showBack?: boolean;
  onBack?: () => void;
  actions?: JSX.Element;
  bottom?: JSX.Element;
  bottomHeight?: number;
  pullToRefresh?: boolean;
  refreshing?: boolean;
  onRefresh?: () => void;
  children?: JSX.Element;
}) {
  const isGlass = () => themeStyle() === "os4";
  const isLarge = () => !platform.desktop;
  const hasSubtitle = () => Boolean(props.subtitle && props.subtitle.trim().length > 0);
  const hideTitle = () =>
    Boolean(props.primary && platform.desktop && isGlass() && !sidebarExpanded());

  const topInset = () => {
    if (!isGlass()) return 0;
    const base = platform.desktop ? 58 : hasSubtitle() ? 128 : 106;
    return base + (props.bottomHeight ?? 0);
  };

  const renderBack = () => {
    const visible = props.showBack ?? (!props.primary && canGoBack());
    if (!visible) return undefined;
    return (
      <IconButton
        icon={isGlass() ? "ChevronBackward" : "Back"}
        accessibilityLabel={tr("back")}
        testID="top-bar-back"
        onPress={() => (props.onBack ? props.onBack() : goBack())}
      />
    );
  };

  return (
    <ScrollSync class="flex-1 min-h-0">
      <If when={!isGlass()}>
        <TopAppBar
          title={props.title}
          subtitle={props.subtitle}
          large={isLarge()}
          glass={false}
          hideTitle={hideTitle()}
          navigation={renderBack()}
          actions={props.actions}
          bottom={props.bottom}
        />
      </If>

      <ScrollArea
        topInset={topInset()}
        autoInsets
        emitScroll={false}
        pullToRefresh={props.pullToRefresh}
        refreshing={props.refreshing}
        onRefresh={props.onRefresh}
      >
        <View
          class={
            isGlass()
              ? "w-full px-[12px] pb-[24px] flex-col gap-[12px]"
              : "w-full px-[12px] pt-[8px] pb-[24px] flex-col gap-[12px]"
          }
        >
          {props.children}
        </View>
      </ScrollArea>

      <If when={isGlass()}>
        <View class="absolute top-0 left-0 right-0">
          <TopAppBar
            title={props.title}
            subtitle={props.subtitle}
            large={isLarge()}
            glass={true}
            progressiveBlur={true}
            hideTitle={hideTitle()}
            navigation={renderBack()}
            actions={props.actions}
            bottom={props.bottom}
          />
        </View>
      </If>
    </ScrollSync>
  );
}

export function MiuixFixedPage(props: {
  title: string;
  subtitle?: string;
  primary?: boolean;
  showBack?: boolean;
  onBack?: () => void;
  actions?: JSX.Element;
  bottom?: JSX.Element;
  children?: JSX.Element;
}) {
  const isGlass = () => themeStyle() === "os4";
  const hideTitle = () =>
    Boolean(props.primary && platform.desktop && isGlass() && !sidebarExpanded());

  const renderBack = () => {
    const visible = props.showBack ?? (!props.primary && canGoBack());
    if (!visible) return undefined;
    return (
      <IconButton
        icon={isGlass() ? "ChevronBackward" : "Back"}
        accessibilityLabel={tr("back")}
        testID="top-bar-back"
        onPress={() => (props.onBack ? props.onBack() : goBack())}
      />
    );
  };

  const bodyClass = () => {
    const leftPad = platform.desktop && isGlass() && sidebarExpanded() ? "pl-[262px]" : "";
    const bottomPad = !platform.desktop && isGlass() && props.primary ? "pb-[88px]" : "";
    return `flex-1 min-h-0 flex-col ${leftPad} ${bottomPad}`;
  };

  return (
    <View class="flex-1 min-h-0 flex-col">
      <TopAppBar
        title={props.title}
        subtitle={props.subtitle}
        large={false}
        glass={false}
        hideTitle={hideTitle()}
        navigation={renderBack()}
        actions={props.actions}
        bottom={props.bottom}
      />
      <View
        class={
          !platform.desktop && isGlass() && props.primary
            ? "flex-1 min-h-0 flex-col pb-[env(safe-area-inset-bottom)]"
            : "flex-1 min-h-0 flex-col"
        }
      >
        <View class={bodyClass()}>{props.children}</View>
      </View>
    </View>
  );
}

export function StatusBadge(props: { label: string; tone?: SemanticTone }) {
  const variant = () => {
    switch (props.tone ?? "neutral") {
      case "success":
      case "info":
        return "primary" as const;
      case "danger":
        return "destructive" as const;
      case "warning":
        return "default" as const;
      default:
        return "secondary" as const;
    }
  };

  return <Badge variant={variant()} text={props.label} />;
}

export function MiuixKeyValueRow(props: {
  label: string;
  value: string;
  summary?: string;
  icon?: string;
  mono?: boolean;
  stacked?: boolean;
}) {
  const useStacked = () =>
    Boolean(
      props.stacked ||
        (!props.summary && (props.value.includes("/") || props.value.length > 16)),
    );

  return (
    <BasicComponent
      title={props.label}
      summary={useStacked() ? props.value : props.summary}
      interactive={false}
      startAction={props.icon ? <Icon name={props.icon} size="md" /> : undefined}
      endAction={
        useStacked() ? undefined : (
          <MiuixText
            textType="body2"
            tone="muted"
            class={props.mono ? "font-mono" : undefined}
          >
            {props.value}
          </MiuixText>
        )
      }
    />
  );
}

export function MiuixEmpty(props: { icon: string; title: string; subtitle?: string }) {
  return (
    <Card padded>
      <View class="items-center justify-center gap-2 py-8 px-4">
        <Icon name={props.icon} pixelSize={32} />
        <MiuixText textType="headline2" weight="semibold">
          {props.title}
        </MiuixText>
        <If when={props.subtitle}>
          {(subtitle) => (
            <MiuixText textType="footnote1" tone="muted" class="text-center">
              {subtitle()}
            </MiuixText>
          )}
        </If>
      </View>
    </Card>
  );
}

export function MiuixBanner(props: {
  message: string;
  tone?: "error" | "info" | "success";
  onDismiss?: () => void;
}) {
  const iconName = () => {
    const tone = props.tone ?? "info";
    if (tone === "error") return "Error";
    if (tone === "success") return "CheckCircle";
    return "Info";
  };

  const textClass = () => {
    const tone = props.tone ?? "info";
    if (tone === "error") return "flex-1 text-destructive";
    if (tone === "success") return "flex-1 text-primary";
    return "flex-1";
  };

  return (
    <Card variant="secondary" padded>
      <View class="flex-row items-center gap-2.5">
        <Icon name={iconName()} size="sm" />
        <MiuixText textType="footnote1" class={textClass()}>
          {props.message}
        </MiuixText>
        <If when={props.onDismiss}>
          {(dismiss) => (
            <IconButton
              icon="Close"
              size="xs"
              accessibilityLabel={tr("close")}
              onPress={() => dismiss()()}
            />
          )}
        </If>
      </View>
    </Card>
  );
}

export function Sparkline(props: {
  values: readonly (number | null)[];
  colorToken?: "primary" | "chart-1" | "chart-2" | "destructive";
  height?: number;
}) {
  return (
    <Canvas
      style={{ width: "100%", height: props.height ?? 60 }}
      draw={(cx, { width, height }) => {
        const series = props.values;
        const stroke = String(token(props.colorToken ?? "primary"));
        const grid = String(token("border"));

        cx.strokeStyle = grid;
        cx.lineWidth = 1;
        cx.beginPath();
        cx.moveTo(0, height - 1);
        cx.lineTo(width, height - 1);
        cx.stroke();

        const valid = series.filter((v): v is number => v !== null && Number.isFinite(v));
        if (valid.length < 2 || width <= 4 || height <= 4) {
          return;
        }
        const max = Math.max(...valid, 1);
        const step = width / Math.max(series.length - 1, 1);
        cx.strokeStyle = stroke;
        cx.lineWidth = 2;
        cx.lineCap = "round";
        cx.lineJoin = "round";
        cx.beginPath();
        let started = false;
        for (let i = 0; i < series.length; i++) {
          const val = series[i];
          if (val === null || !Number.isFinite(val)) {
            started = false;
            continue;
          }
          const x = i * step;
          const y = height - 4 - (val / max) * (height - 10);
          if (!started) {
            cx.moveTo(x, y);
            started = true;
          } else {
            cx.lineTo(x, y);
          }
        }
        cx.stroke();
      }}
    />
  );
}
