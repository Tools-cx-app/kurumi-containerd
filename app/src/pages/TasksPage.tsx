import { signal, View } from "nsh";
import {
  ArrowPreference,
  Card,
  Icon,
  IconButton,
  MiuixText,
  ProgressIndicator,
} from "nsh-miuix";
import { tr } from "../i18n";
import { navigateTo, refreshTasks, tasks, tasksLoaded } from "../state/store";
import { MiuixEmpty, MiuixPage } from "../ui/miuix";

export function TasksPage() {
  const refreshing = signal(false);

  const doRefresh = () => {
    if (refreshing()) return;
    refreshing.set(true);
    refreshTasks()
      .catch(() => {})
      .finally(() => refreshing.set(false));
  };

  return (
    <MiuixPage
      title={tr("tasks")}
      primary
      pullToRefresh
      refreshing={refreshing()}
      onRefresh={doRefresh}
      actions={
        <IconButton
          icon="Refresh"
          accessibilityLabel={tr("refresh")}
          onPress={doRefresh}
        />
      }
    >
      <If
        when={tasks().length > 0}
        else={
          <MiuixEmpty
            icon="Tasks"
            title={tasksLoaded() ? tr("noTasks") : tr("loading")}
          />
        }
      >
        <View class="flex-col gap-3">
          <Each of={tasks()} key={(item) => item.id}>
            {(item) => (
              <Card>
                <ArrowPreference
                  title={item().container}
                  summary={`${item().operation} · ${item().phase}`}
                  endText={item().status}
                  startAction={<Icon name="Tasks" size="md" />}
                  onPress={() => navigateTo({ name: "task", id: item().id })}
                />
                <If when={item().status === "running"}>
                  <View class="px-4 pb-3">
                    <ProgressIndicator
                      value={item().progress ?? 0}
                      indeterminate={item().progress === null}
                    />
                  </View>
                </If>
                <If when={item().error}>
                  {(err) => (
                    <View class="px-4 pb-3">
                      <MiuixText textType="footnote1" class="text-destructive">
                        {err()}
                      </MiuixText>
                    </View>
                  )}
                </If>
              </Card>
            )}
          </Each>
        </View>
      </If>
    </MiuixPage>
  );
}
