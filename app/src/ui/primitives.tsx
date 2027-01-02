import type { JSX, KeyboardType } from "nsh";
import { Canvas, Scroll, Text, token, View } from "nsh";
import { Button, Input, Progress, Switch, Tab, Tabs } from "nsh/base";
import { Icon, type IconName } from "./icons";

export type ButtonVariant = "primary" | "secondary" | "outline" | "ghost" | "destructive";
export type ButtonSize = "sm" | "md" | "lg";

export function UiButton(props: {
  label: string;
  onPress?: () => void;
  variant?: ButtonVariant;
  size?: ButtonSize;
  disabled?: boolean;
  busy?: boolean;
  icon?: IconName;
  fullWidth?: boolean;
  testID?: string;
  accessibilityLabel?: string;
}) {
  const variant = () => props.variant ?? "primary";
  const size = () => props.size ?? "md";

  const containerClass = () => {
    const base =
      "flex-row items-center justify-center gap-2 rounded-(--radius) transition active:scale-[0.98] disabled:opacity-45";
    const width = props.fullWidth ? "w-full" : "";
    const pad =
      size() === "sm"
        ? "min-h-8 px-3 py-1.5"
        : size() === "lg"
          ? "min-h-12 px-5 py-3"
          : "min-h-10 px-4 py-2";
    switch (variant()) {
      case "primary":
        return `${base} ${width} ${pad} bg-primary hover:opacity-90`;
      case "secondary":
        return `${base} ${width} ${pad} bg-secondary border border-border hover:bg-accent`;
      case "outline":
        return `${base} ${width} ${pad} bg-card border border-border hover:bg-accent`;
      case "ghost":
        return `${base} ${width} ${pad} hover:bg-accent`;
      case "destructive":
        return `${base} ${width} ${pad} bg-destructive/15 border border-destructive/30 hover:bg-destructive/25`;
    }
  };

  const labelClass = () => {
    const textSize = size() === "sm" ? "text-xs" : size() === "lg" ? "text-base" : "text-sm";
    switch (variant()) {
      case "primary":
        return `${textSize} font-semibold text-primary-foreground`;
      case "destructive":
        return `${textSize} font-semibold text-destructive`;
      default:
        return `${textSize} font-medium text-foreground`;
    }
  };

  const iconTint = () => {
    switch (variant()) {
      case "primary":
        return token("primary-foreground");
      case "destructive":
        return token("destructive");
      default:
        return token("foreground");
    }
  };

  return (
    <Button
      testID={props.testID}
      disabled={props.disabled || props.busy}
      busy={props.busy}
      accessibilityLabel={props.accessibilityLabel ?? props.label}
      onPress={props.onPress}
      class={containerClass()}
    >
      <If when={props.icon}>
        {(name) => <Icon name={name()} size={size() === "sm" ? 14 : 16} tint={iconTint()} />}
      </If>
      <Text class={labelClass()}>{props.label}</Text>
    </Button>
  );
}

export function UiField(props: {
  label: string;
  value: string;
  onChange?: (value: string) => void;
  onSubmit?: () => void;
  placeholder?: string;
  masked?: boolean;
  multiline?: boolean;
  readonly?: boolean;
  keyboardType?: KeyboardType;
  autoCapitalize?: "none" | "sentences" | "words" | "characters";
  autoCorrect?: boolean;
  hint?: string;
  error?: string | null;
  testID?: string;
  monospace?: boolean;
}) {
  return (
    <View class="gap-1.5">
      <Text class="text-xs font-semibold text-muted-foreground">{props.label}</Text>
      <Input
        testID={props.testID}
        value={props.value}
        placeholder={props.placeholder ?? ""}
        masked={props.masked}
        multiline={props.multiline}
        readonly={props.readonly}
        keyboardType={props.keyboardType}
        autoCapitalize={props.autoCapitalize ?? "none"}
        autoCorrect={props.autoCorrect ?? false}
        accessibilityLabel={props.label}
        onChange={(e) => props.onChange?.(e.value)}
        onSubmit={() => props.onSubmit?.()}
        class={
          props.multiline
            ? `min-h-40 rounded-(--radius) border border-input bg-background px-3 py-2.5 text-sm text-foreground ${props.monospace ? "font-mono" : ""}`
            : `min-h-11 rounded-(--radius) border border-input bg-background px-3 py-2 text-sm text-foreground ${props.monospace ? "font-mono" : ""}`
        }
      />
      <If when={props.error}>
        {(msg) => <Text class="text-xs font-medium text-destructive">{msg()}</Text>}
      </If>
      <If when={!props.error && props.hint}>
        <Text class="text-xs text-muted-foreground">{props.hint}</Text>
      </If>
    </View>
  );
}

export function UiSwitchRow(props: {
  label: string;
  description?: string;
  checked: boolean;
  disabled?: boolean;
  onChange?: (checked: boolean) => void;
  testID?: string;
}) {
  return (
    <View class="flex-row items-center justify-between gap-3 rounded-(--radius) border border-border bg-card px-3.5 py-3">
      <View class="flex-1 gap-0.5">
        <Text class="text-sm font-medium text-foreground">{props.label}</Text>
        <If when={props.description}>
          {(desc) => <Text class="text-xs text-muted-foreground">{desc()}</Text>}
        </If>
      </View>
      <Switch
        testID={props.testID}
        checked={props.checked}
        disabled={props.disabled}
        accessibilityLabel={props.label}
        onChange={(e) => props.onChange?.(e.checked)}
        trackClass="h-6 w-11 rounded-full bg-muted border border-border p-0.5 transition checked:bg-primary checked:border-primary disabled:opacity-45"
        thumbClass="h-[18px] w-[18px] rounded-full bg-card transition checked:translate-x-5"
      />
    </View>
  );
}

export function UiCard(props: {
  children?: JSX.Element;
  class?: string;
  onPress?: () => void;
  testID?: string;
}) {
  return (
    <View
      testID={props.testID}
      onPress={props.onPress}
      role={props.onPress ? "button" : undefined}
      class={`rounded-xl border border-border bg-card p-4 gap-3 ${props.onPress ? "hover:bg-accent/50 active:scale-[0.99] transition" : ""} ${props.class ?? ""}`}
    >
      {props.children}
    </View>
  );
}

export type BadgeTone = "neutral" | "success" | "warning" | "danger" | "info";

export function UiBadge(props: { label: string; tone?: BadgeTone }) {
  const tone = () => props.tone ?? "neutral";
  const boxClass = () => {
    switch (tone()) {
      case "success":
        return "flex-row items-center gap-1.5 rounded-full bg-chart-1/15 px-2.5 py-0.5";
      case "warning":
        return "flex-row items-center gap-1.5 rounded-full bg-chart-4/15 px-2.5 py-0.5";
      case "danger":
        return "flex-row items-center gap-1.5 rounded-full bg-destructive/15 px-2.5 py-0.5";
      case "info":
        return "flex-row items-center gap-1.5 rounded-full bg-chart-2/15 px-2.5 py-0.5";
      default:
        return "flex-row items-center gap-1.5 rounded-full bg-muted px-2.5 py-0.5";
    }
  };
  const dotClass = () => {
    switch (tone()) {
      case "success":
        return "h-2 w-2 rounded-full bg-chart-1";
      case "warning":
        return "h-2 w-2 rounded-full bg-chart-4";
      case "danger":
        return "h-2 w-2 rounded-full bg-destructive";
      case "info":
        return "h-2 w-2 rounded-full bg-chart-2";
      default:
        return "h-2 w-2 rounded-full bg-muted-foreground";
    }
  };
  const textClass = () => {
    switch (tone()) {
      case "success":
        return "text-xs font-semibold text-chart-1";
      case "warning":
        return "text-xs font-semibold text-chart-4";
      case "danger":
        return "text-xs font-semibold text-destructive";
      case "info":
        return "text-xs font-semibold text-chart-2";
      default:
        return "text-xs font-medium text-muted-foreground";
    }
  };
  return (
    <View class={boxClass()}>
      <View class={dotClass()} />
      <Text class={textClass()}>{props.label}</Text>
    </View>
  );
}

export function UiKeyValue(props: { label: string; value: string; mono?: boolean }) {
  return (
    <View class="flex-row items-center justify-between gap-3 py-1 border-b border-border/60">
      <Text class="text-xs font-medium text-muted-foreground">{props.label}</Text>
      <Text
        class={`text-sm font-medium text-foreground ${props.mono ? "font-mono" : ""}`}
        style={{ numberOfLines: 1 }}
      >
        {props.value}
      </Text>
    </View>
  );
}

export function UiSectionTitle(props: { title: string; right?: JSX.Element }) {
  return (
    <View class="flex-row items-center justify-between gap-2 pt-1">
      <Text class="text-sm font-semibold text-foreground">{props.title}</Text>
      {props.right}
    </View>
  );
}

export function UiNotice(props: { message: string; tone?: "error" | "info" | "success"; onDismiss?: () => void }) {
  const tone = () => props.tone ?? "error";
  const boxClass = () =>
    tone() === "success"
      ? "flex-row items-center justify-between gap-3 rounded-(--radius) border border-chart-1/35 bg-chart-1/10 px-3.5 py-2.5"
      : tone() === "info"
        ? "flex-row items-center justify-between gap-3 rounded-(--radius) border border-chart-2/35 bg-chart-2/10 px-3.5 py-2.5"
        : "flex-row items-center justify-between gap-3 rounded-(--radius) border border-destructive/35 bg-destructive/10 px-3.5 py-2.5";
  const textClass = () =>
    tone() === "success"
      ? "flex-1 text-xs font-medium text-chart-1"
      : tone() === "info"
        ? "flex-1 text-xs font-medium text-chart-2"
        : "flex-1 text-xs font-medium text-destructive";

  return (
    <View class={boxClass()}>
      <Text class={textClass()}>{props.message}</Text>
      <If when={props.onDismiss}>
        {(dismiss) => (
          <Button
            onPress={() => dismiss()()}
            accessibilityLabel="Dismiss"
            class="rounded p-1 hover:bg-accent"
          >
            <Icon name="close" size={14} tint={token("muted-foreground")} />
          </Button>
        )}
      </If>
    </View>
  );
}

export function UiTabs<T extends string>(props: {
  items: readonly { value: T; label: string }[];
  value: T;
  onChange: (value: T) => void;
  accessibilityLabel?: string;
}) {
  return (
    <Scroll horizontal scrollbar={false} class="w-full">
      <Tabs
        orientation="horizontal"
        accessibilityLabel={props.accessibilityLabel}
        indicatorClass="inset-y-1 rounded-md bg-card border border-border"
        class="flex-row items-center gap-1 rounded-(--radius) bg-muted p-1"
      >
        <Each of={props.items} key={(item) => item.value}>
          {(item) => (
            <Tab
              selected={props.value === item().value}
              onPress={() => props.onChange(item().value)}
              class="min-h-8 items-center justify-center rounded-md px-3 py-1.5"
            >
              <Text
                class={
                  props.value === item().value
                    ? "text-xs font-semibold text-foreground"
                    : "text-xs font-medium text-muted-foreground"
                }
              >
                {item().label}
              </Text>
            </Tab>
          )}
        </Each>
      </Tabs>
    </Scroll>
  );
}

export function UiProgress(props: { value?: number; indeterminate?: boolean; label?: string }) {
  return (
    <View class="gap-1.5">
      <If when={props.label}>
        {(label) => <Text class="text-xs text-muted-foreground">{label()}</Text>}
      </If>
      <Progress
        value={props.value ?? 0}
        indeterminate={props.indeterminate}
        accessibilityLabel={props.label ?? "Progress"}
        trackClass="h-2 w-full overflow-hidden rounded-full bg-muted"
        indicatorClass={
          props.indeterminate
            ? "h-2 w-1/3 rounded-full bg-primary"
            : "h-2 rounded-full bg-primary"
        }
      />
    </View>
  );
}

export function UiEmpty(props: { icon: IconName; title: string; subtitle?: string }) {
  return (
    <View class="items-center justify-center gap-2 rounded-xl border border-dashed border-border bg-card/50 px-6 py-10">
      <Icon name={props.icon} size={28} tint={token("muted-foreground")} />
      <Text class="text-sm font-semibold text-foreground">{props.title}</Text>
      <If when={props.subtitle}>
        {(subtitle) => <Text class="text-xs text-muted-foreground text-center">{subtitle()}</Text>}
      </If>
    </View>
  );
}

export function Sparkline(props: {
  values: readonly (number | null)[];
  colorToken?: "chart-1" | "chart-2" | "chart-3" | "chart-4";
  height?: number;
}) {
  return (
    <Canvas
      style={{ width: "100%", height: props.height ?? 56 }}
      draw={(cx, { width, height }) => {
        const series = props.values;
        const stroke = token(props.colorToken ?? "chart-1");
        const grid = token("border");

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
