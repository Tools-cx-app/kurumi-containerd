import { List, Text, View } from "nsh";
import { tr } from "../i18n";
import { navigateTo, refreshTasks, tasks, tasksLoaded } from "../state/store";
import { UiBadge, UiButton, UiCard, UiEmpty, UiProgress } from "../ui/primitives";

function statusTone(status: string): "success" | "danger" | "info" | "neutral" {
  if (status === "completed") return "success";
  if (status === "failed") return "danger";
  if (status === "running") return "info";
  return "neutral";
}

export function TasksPage() {
  return (
    <View class="flex-1 p-4 gap-3">
      <View class="flex-row items-center justify-between gap-2">
        <Text class="text-lg font-bold text-foreground">{tr("tasks")}</Text>
        <UiButton
          label={tr("refresh")}
          variant="outline"
          size="sm"
          icon="refresh"
          onPress={() => refreshTasks().catch(() => {})}
        />
      </View>

      <List
        each={tasks()}
        keyExtractor={(item) => item.id}
        estimatedItemSize={96}
        class="flex-1"
        contentClass="gap-2.5 pb-6"
        empty={
          <UiEmpty
            icon="tasks"
            title={tasksLoaded() ? tr("noTasks") : tr("loading")}
          />
        }
      >
        {(item) => (
          <UiCard onPress={() => navigateTo({ name: "task", id: item().id })}>
            <View class="flex-row items-center justify-between gap-2">
              <View class="flex-1 gap-0.5">
                <Text class="text-base font-semibold text-foreground">{item().container}</Text>
                <Text class="text-xs text-muted-foreground">
                  {item().operation} · {item().phase}
                </Text>
              </View>
              <UiBadge label={item().status} tone={statusTone(item().status)} />
            </View>
            <If when={item().status === "running"}>
              <UiProgress
                value={item().progress ?? 0}
                indeterminate={item().progress === null}
              />
            </If>
            <If when={item().error}>
              {(err) => <Text class="text-xs text-destructive">{err()}</Text>}
            </If>
          </UiCard>
        )}
      </List>
    </View>
  );
}
