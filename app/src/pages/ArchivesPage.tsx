import { signal, View } from "nsh";
import {
  BasicComponent,
  Button,
  Card,
  HorizontalDivider,
  Icon,
  MiuixText,
  ProgressIndicator,
  SmallTitle,
  SwitchPreference,
  Tab,
  TabRow,
  TextFieldPreference,
} from "nsh-miuix";
import { pickArchivePath } from "../api/files";
import type { BackupFormat, PackageManifest, TaskRecord } from "../api/types";
import { tr } from "../i18n";
import {
  canWrite,
  containers,
  errorMessage,
  getClient,
  navigateTo,
  showNotice,
  startBackupOrExport,
  transferring,
  upsertTask,
  validContainerName,
} from "../state/store";
import { MiuixEmpty, MiuixKeyValueRow, MiuixPage } from "../ui/miuix";

type UploadMode = "install" | "import";

export function ArchivesPage() {
  const mode = signal<UploadMode>("install");
  const backupFormat = signal<BackupFormat>("zst");

  const installName = signal("");
  const installPath = signal("");
  const installSizeMiB = signal("");
  const installForce = signal(false);

  const importPath = signal("");
  const importManifest = signal<PackageManifest | null>(null);
  const importName = signal("");
  const importSizeMiB = signal("");
  const importMappings = signal<Record<string, string>>({});

  const stoppedContainers = () => containers().filter((c) => !c.active);

  const parseImageSizeBytes = (raw: string): number | undefined => {
    const trimmed = raw.trim();
    if (!trimmed) return undefined;
    const mib = Number(trimmed);
    if (!Number.isFinite(mib) || mib <= 0) {
      throw new Error(tr("badRequest"));
    }
    return Math.round(mib * 1024 * 1024);
  };

  const pickInstallFile = async () => {
    const client = getClient();
    if (!client || !canWrite()) return;
    transferring.set(true);
    try {
      const picked = await pickArchivePath(client);
      if (picked) {
        installPath.set(picked.path);
      }
    } catch (err) {
      showNotice(errorMessage(err));
    } finally {
      transferring.set(false);
    }
  };

  const runInstallFlow = async () => {
    const client = getClient();
    if (!client || !canWrite()) return;
    const name = installName().trim();
    if (!validContainerName(name)) {
      showNotice(tr("invalidName"));
      return;
    }

    let sizeBytes: number | undefined;
    try {
      sizeBytes = parseImageSizeBytes(installSizeMiB());
    } catch (err) {
      showNotice(errorMessage(err));
      return;
    }

    transferring.set(true);
    try {
      let archivePath = installPath().trim();
      if (!archivePath) {
        const picked = await pickArchivePath(client);
        if (!picked) {
          return;
        }
        archivePath = picked.path;
        installPath.set(archivePath);
      }
      const task = await client.call<TaskRecord>("archives.install", {
        name,
        archive_path: archivePath,
        size_bytes: sizeBytes,
        force: installForce(),
      });
      upsertTask(task);
      navigateTo({ name: "task", id: task.id });
    } catch (err) {
      showNotice(errorMessage(err));
    } finally {
      transferring.set(false);
    }
  };

  const pickAndInspectPackage = async (overridePath?: string) => {
    const client = getClient();
    if (!client || !canWrite()) return;

    transferring.set(true);
    try {
      let packagePath = (overridePath ?? "").trim();
      if (!packagePath) {
        const picked = await pickArchivePath(client);
        if (!picked) {
          return;
        }
        packagePath = picked.path;
        importPath.set(packagePath);
      }
      const manifest = await client.call<PackageManifest>("archives.inspect", {
        package_path: packagePath,
      });
      const initialMap: Record<string, string> = {};
      for (const key of manifest.external_paths) {
        initialMap[key] = "";
      }
      importManifest.set(manifest);
      importName.set(manifest.name);
      importMappings.set(initialMap);
    } catch (err) {
      showNotice(errorMessage(err));
    } finally {
      transferring.set(false);
    }
  };

  const submitImport = async () => {
    const client = getClient();
    const packagePath = importPath().trim();
    if (!client || !packagePath || !canWrite()) return;

    const target = importName().trim();
    if (target && !validContainerName(target)) {
      showNotice(tr("invalidName"));
      return;
    }

    let sizeBytes: number | undefined;
    try {
      sizeBytes = parseImageSizeBytes(importSizeMiB());
    } catch (err) {
      showNotice(errorMessage(err));
      return;
    }

    const cleanedMappings: Record<string, string> = {};
    for (const [k, v] of Object.entries(importMappings())) {
      if (v.trim()) {
        cleanedMappings[k] = v.trim();
      }
    }

    transferring.set(true);
    try {
      const task = await client.call<TaskRecord>("archives.import", {
        package_path: packagePath,
        name: target || undefined,
        size_bytes: sizeBytes,
        mappings: cleanedMappings,
      });
      importManifest.set(null);
      upsertTask(task);
      navigateTo({ name: "task", id: task.id });
    } catch (err) {
      showNotice(errorMessage(err));
    } finally {
      transferring.set(false);
    }
  };

  return (
    <MiuixPage title={tr("archives")} primary>
      <If when={transferring()}>
        <Card padded>
          <View class="flex-col gap-2">
            <MiuixText textType="footnote1" tone="muted">
              {tr("uploading")}
            </MiuixText>
            <ProgressIndicator indeterminate />
          </View>
        </Card>
      </If>

      <TabRow
        variant="contour"
        value={mode()}
        accessibilityLabel={tr("archives")}
        onChange={(e) => {
          if (e.value === "install" || e.value === "import") {
            mode.set(e.value);
          }
        }}
      >
        <Tab value="install">{tr("install")}</Tab>
        <Tab value="import">{tr("importPackage")}</Tab>
      </TabRow>

      <If when={mode() === "install"}>
        <Card>
          <TextFieldPreference
            title={tr("targetName")}
            value={installName()}
            placeholder={tr("targetNamePlaceholder")}
            onChange={(e) => installName.set(e.value)}
          />
          <HorizontalDivider />
          <TextFieldPreference
            title={tr("archivePath")}
            value={installPath()}
            placeholder={tr("archivePathPlaceholder")}
            onChange={(e) => installPath.set(e.value)}
          />
          <HorizontalDivider />
          <TextFieldPreference
            title={tr("imageSizeMiB")}
            value={installSizeMiB()}
            placeholder={tr("imageSizePlaceholder")}
            onChange={(e) => installSizeMiB.set(e.value)}
          />
          <HorizontalDivider />
          <SwitchPreference
            title={tr("forceInstall")}
            checked={installForce()}
            disabled={!canWrite()}
            onChange={(e) => installForce.set(e.checked)}
          />
          <HorizontalDivider />
          <View class="flex-row flex-wrap items-center gap-2 px-4 py-3">
            <Button
              variant="default"
              size="sm"
              disabled={!canWrite()}
              loading={transferring()}
              onPress={() => pickInstallFile().catch(() => {})}
            >
              {tr("pickArchive")}
            </Button>
            <Button
              variant="primary"
              size="sm"
              disabled={!canWrite()}
              loading={transferring()}
              onPress={() => runInstallFlow().catch(() => {})}
            >
              {tr("install")}
            </Button>
          </View>
        </Card>
      </If>

      <If when={mode() === "import"}>
        <View class="flex-col gap-3">
          <Card>
            <TextFieldPreference
              title={tr("archivePath")}
              value={importPath()}
              placeholder={tr("archivePathPlaceholder")}
              onChange={(e) => importPath.set(e.value)}
            />
            <HorizontalDivider />
            <View class="flex-row flex-wrap items-center gap-2 px-4 py-3">
              <Button
                variant="default"
                size="sm"
                disabled={!canWrite()}
                loading={transferring()}
                onPress={() => pickAndInspectPackage().catch(() => {})}
              >
                {tr("pickArchive")}
              </Button>
              <If when={importPath().trim().length > 0}>
                <Button
                  variant="ghost"
                  size="sm"
                  disabled={!canWrite()}
                  loading={transferring()}
                  onPress={() => pickAndInspectPackage(importPath()).catch(() => {})}
                >
                  {tr("inspectPackage")}
                </Button>
              </If>
            </View>
          </Card>

          <If when={importManifest()}>
            {(manifest) => (
              <View class="flex-col gap-3">
                <SmallTitle text={tr("packageManifest")} />
                <Card>
                  <MiuixKeyValueRow
                    label={tr("packageManifest")}
                    value={`v${manifest().version}`}
                    mono
                  />
                  <HorizontalDivider />
                  <MiuixKeyValueRow
                    label="SHA-256"
                    value={manifest().rootfs_sha256.slice(0, 24)}
                    mono
                  />
                  <HorizontalDivider />
                  <TextFieldPreference
                    title={tr("targetName")}
                    value={importName()}
                    onChange={(e) => importName.set(e.value)}
                  />
                  <HorizontalDivider />
                  <TextFieldPreference
                    title={tr("imageSizeMiB")}
                    value={importSizeMiB()}
                    placeholder={tr("imageSizePlaceholder")}
                    onChange={(e) => importSizeMiB.set(e.value)}
                  />
                  <If when={manifest().external_paths.length > 0}>
                    <Each of={manifest().external_paths} key={(key) => key}>
                      {(pathKey) => (
                        <View>
                          <HorizontalDivider />
                          <TextFieldPreference
                            title={pathKey()}
                            summary={tr("externalPaths")}
                            value={importMappings()[pathKey()] ?? ""}
                            placeholder={tr("aliasPlaceholder")}
                            onChange={(e) =>
                              importMappings.update((prev) => ({
                                ...prev,
                                [pathKey()]: e.value,
                              }))
                            }
                          />
                        </View>
                      )}
                    </Each>
                  </If>
                  <HorizontalDivider />
                  <View class="flex-row justify-end px-4 py-3">
                    <Button
                      variant="primary"
                      size="sm"
                      disabled={!canWrite()}
                      loading={transferring()}
                      onPress={() => submitImport().catch(() => {})}
                    >
                      {tr("importPackage")}
                    </Button>
                  </View>
                </Card>
              </View>
            )}
          </If>
        </View>
      </If>

      <SmallTitle text={tr("archiveTitle")} />
      <TabRow
        variant="contour"
        value={backupFormat()}
        accessibilityLabel={tr("backupFormat")}
        onChange={(e) => {
          if (e.value === "zst" || e.value === "xz" || e.value === "tar" || e.value === "zip") {
            backupFormat.set(e.value);
          }
        }}
      >
        <Tab value="zst">.tar.zst</Tab>
        <Tab value="xz">.tar.xz</Tab>
        <Tab value="tar">.tar</Tab>
        <Tab value="zip">.zip</Tab>
      </TabRow>

      <If
        when={stoppedContainers().length > 0}
        else={<MiuixEmpty icon="Backup" title={tr("noStopped")} />}
      >
        <View class="flex-col gap-3">
          <Each of={stoppedContainers()} key={(item) => item.name}>
            {(item) => (
              <Card>
                <BasicComponent
                  title={item().name}
                  summary={tr("stopped")}
                  interactive={false}
                  startAction={<Icon name="FilePackage" size="md" />}
                />
                <HorizontalDivider />
                <View class="flex-row flex-wrap items-center gap-2 px-4 py-3">
                  <Button
                    variant="default"
                    size="sm"
                    disabled={!canWrite(item().name)}
                    onPress={() =>
                      startBackupOrExport(item().name, "backup", backupFormat()).catch(() => {})
                    }
                  >
                    {tr("backup")}
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    disabled={!canWrite(item().name)}
                    onPress={() => startBackupOrExport(item().name, "export").catch(() => {})}
                  >
                    {tr("exportPackage")}
                  </Button>
                </View>
              </Card>
            )}
          </Each>
        </View>
      </If>
    </MiuixPage>
  );
}
