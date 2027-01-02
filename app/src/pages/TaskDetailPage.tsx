import { basename } from "path";
import { Clipboard, View } from "nsh";
import {
  BasicComponent,
  Button,
  Card,
  HorizontalDivider,
  Icon,
  MiuixText,
  ProgressIndicator,
} from "nsh-miuix";
import { saveArchiveCopy } from "../api/files";
import { tr } from "../i18n";
import {
  activeTask,
  errorMessage,
  getClient,
  showNotice,
  transferring,
} from "../state/store";
import { MiuixEmpty, MiuixKeyValueRow, MiuixPage, StatusBadge } from "../ui/miuix";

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
    <MiuixPage title={tr("task")}>
      <If when={task()} else={<MiuixEmpty icon="Tasks" title={tr("loading")} />}>
        {(item) => (
          <View class="flex-col gap-3">
            <Card>
              <BasicComponent
                title={item().container}
                summary={item().operation}
                interactive={false}
                startAction={<Icon name="Tasks" size="md" />}
                endAction={
                  <StatusBadge
                    label={item().status}
                    tone={
                      item().status === "completed"
                        ? "success"
                        : item().status === "failed"
                          ? "danger"
                          : "info"
                    }
                  />
                }
              />
              <HorizontalDivider />
              <MiuixKeyValueRow label="ID" value={item().id} mono />
              <HorizontalDivider />
              <MiuixKeyValueRow label={tr("operation")} value={item().operation} />
              <HorizontalDivider />
              <MiuixKeyValueRow label={tr("phase")} value={item().phase} />
              <If when={item().output_path}>
                {(path) => (
                  <View>
                    <HorizontalDivider />
                    <MiuixKeyValueRow label={tr("outputPath")} value={path()} mono />
                  </View>
                )}
              </If>
              <If when={item().error}>
                {(err) => (
                  <View>
                    <HorizontalDivider />
                    <MiuixKeyValueRow label={tr("error")} value={err()} />
                  </View>
                )}
              </If>
              <If when={item().status === "running"}>
                <HorizontalDivider />
                <View class="px-4 py-3 gap-2">
                  <MiuixText textType="footnote1" tone="muted">
                    {item().phase}
                  </MiuixText>
                  <ProgressIndicator
                    value={item().progress ?? 0}
                    indeterminate={item().progress === null}
                  />
                </View>
              </If>
            </Card>

            <If when={transferring()}>
              <Card padded>
                <View class="flex-col gap-2">
                  <MiuixText textType="footnote1" tone="muted">
                    {tr("downloading")}
                  </MiuixText>
                  <ProgressIndicator indeterminate />
                </View>
              </Card>
            </If>

            <If when={item().output_path}>
              {(path) => (
                <Card padded>
                  <View class="flex-row flex-wrap items-center gap-2">
                    <Button
                      variant="primary"
                      size="sm"
                      disabled={transferring()}
                      onPress={() => exportCopy(path()).catch(() => {})}
                    >
                      {tr("download")}
                    </Button>
                    <Button
                      variant="default"
                      size="sm"
                      onPress={() => {
                        Clipboard.writeText(path())
                          .then(() => showNotice(tr("copied"), "success"))
                          .catch(() => {});
                      }}
                    >
                      {tr("copyOutput")}
                    </Button>
                  </View>
                </Card>
              )}
            </If>
          </View>
        )}
      </If>
    </MiuixPage>
  );
}
