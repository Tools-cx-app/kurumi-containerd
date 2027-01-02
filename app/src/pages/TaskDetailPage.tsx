import { basename } from "path";
import { Clipboard, Scroll, Text, View } from "nsh";
import { saveArchiveCopy } from "../api/files";
import { tr } from "../i18n";
import {
  activeTask,
  errorMessage,
  getClient,
  goBack,
  showNotice,
  transferring,
} from "../state/store";
import { UiBadge, UiButton, UiCard, UiEmpty, UiKeyValue, UiProgress } from "../ui/primitives";

export function TaskDetailPage(props: { id: string }) {
  const task = () => {
    const current = activeTask();
    return current && current.id === props.id ? current : null;
  };

  const exportCopy = async (outputPath: string) => {
    const client = getClient();
    if (!client || transferring()) return;
    transferring.set(true);
    try {
      const bytes = await client.readArchiveFile(outputPath);
      const savedPath = await saveArchiveCopy(basename(outputPath), bytes);
      if (savedPath) {
        showNotice(tr("savedTo", { path: savedPath }), "success");
      }
    } catch (err) {
      showNotice(errorMessage(err));
    } finally {
      transferring.set(false);
    }
  };

  return (
    <Scroll class="flex-1" contentClass="p-4 gap-4 pb-8">
      <View class="flex-row items-center justify-between gap-2">
        <Text class="text-lg font-bold text-foreground">{tr("task")}</Text>
        <UiButton label={tr("back")} variant="ghost" size="sm" onPress={() => goBack()} />
      </View>

      <If
        when={task()}
        else={<UiEmpty icon="tasks" title={tr("loading")} />}
      >
        {(item) => (
          <View class="gap-4">
            <UiCard class="gap-2">
              <View class="flex-row items-center justify-between gap-2">
                <Text class="text-base font-bold text-foreground">{item().container}</Text>
                <UiBadge
                  label={item().status}
                  tone={
                    item().status === "completed"
                      ? "success"
                      : item().status === "failed"
                        ? "danger"
                        : "info"
                  }
                />
              </View>
              <UiKeyValue label="ID" value={item().id} mono />
              <UiKeyValue label={tr("operation")} value={item().operation} />
              <UiKeyValue label={tr("phase")} value={item().phase} />
              <If when={item().output_path}>
                {(path) => <UiKeyValue label={tr("outputPath")} value={path()} mono />}
              </If>
              <If when={item().error}>
                {(err) => <UiKeyValue label={tr("error")} value={err()} />}
              </If>
              <If when={item().status === "running"}>
                <UiProgress
                  value={item().progress ?? 0}
                  indeterminate={item().progress === null}
                  label={item().phase}
                />
              </If>
            </UiCard>

            <If when={transferring()}>
              <UiCard>
                <UiProgress indeterminate label={tr("downloading")} />
              </UiCard>
            </If>

            <If when={item().output_path}>
              {(path) => (
                <UiCard>
                  <View class="flex-row flex-wrap items-center gap-2">
                    <UiButton
                      label={tr("download")}
                      variant="primary"
                      icon="download"
                      disabled={transferring()}
                      onPress={() => exportCopy(path()).catch(() => {})}
                    />
                    <UiButton
                      label={tr("copyOutput")}
                      variant="outline"
                      onPress={() => {
                        Clipboard.writeText(path())
                          .then(() => showNotice(tr("copied"), "success"))
                          .catch(() => {});
                      }}
                    />
                  </View>
                </UiCard>
              )}
            </If>
          </View>
        )}
      </If>
    </Scroll>
  );
}
