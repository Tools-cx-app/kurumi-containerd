import { Scroll, signal, Text, View } from "nsh";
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
import {
  UiButton,
  UiCard,
  UiEmpty,
  UiField,
  UiKeyValue,
  UiProgress,
  UiSectionTitle,
  UiSwitchRow,
  UiTabs,
} from "../ui/primitives";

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

  const modeItems = () =>
    [
      { value: "install", label: tr("install") },
      { value: "import", label: tr("importPackage") },
    ] as const satisfies readonly { value: UploadMode; label: string }[];

  const formatItems = () =>
    [
      { value: "zst", label: ".tar.zst" },
      { value: "xz", label: ".tar.xz" },
      { value: "tar", label: ".tar" },
      { value: "zip", label: ".zip" },
    ] as const satisfies readonly { value: BackupFormat; label: string }[];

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
    <Scroll class="flex-1" contentClass="p-4 gap-4 pb-8">
      <Text class="text-lg font-bold text-foreground">{tr("archives")}</Text>

      <If when={transferring()}>
        <UiCard>
          <UiProgress indeterminate label={tr("uploading")} />
        </UiCard>
      </If>

      <UiTabs
        items={modeItems()}
        value={mode()}
        onChange={(v) => mode.set(v)}
        accessibilityLabel={tr("archives")}
      />

      <If when={mode() === "install"}>
        <UiCard class="gap-3">
          <UiField
            label={tr("targetName")}
            value={installName()}
            placeholder={tr("targetNamePlaceholder")}
            onChange={(v) => installName.set(v)}
          />
          <UiField
            label={tr("archivePath")}
            value={installPath()}
            placeholder={tr("archivePathPlaceholder")}
            monospace
            onChange={(v) => installPath.set(v)}
          />
          <UiField
            label={tr("imageSizeMiB")}
            value={installSizeMiB()}
            placeholder={tr("imageSizePlaceholder")}
            keyboardType="numeric"
            onChange={(v) => installSizeMiB.set(v)}
          />
          <UiSwitchRow
            label={tr("forceInstall")}
            checked={installForce()}
            disabled={!canWrite()}
            onChange={(checked) => installForce.set(checked)}
          />
          <View class="flex-row flex-wrap items-center gap-2">
            <UiButton
              label={tr("pickArchive")}
              variant="secondary"
              icon="upload"
              disabled={!canWrite()}
              busy={transferring()}
              onPress={() => pickInstallFile().catch(() => {})}
            />
            <UiButton
              label={tr("install")}
              variant="primary"
              icon="check"
              disabled={!canWrite()}
              busy={transferring()}
              onPress={() => runInstallFlow().catch(() => {})}
            />
          </View>
        </UiCard>
      </If>

      <If when={mode() === "import"}>
        <UiCard class="gap-3">
          <UiField
            label={tr("archivePath")}
            value={importPath()}
            placeholder={tr("archivePathPlaceholder")}
            monospace
            onChange={(v) => importPath.set(v)}
          />
          <View class="flex-row flex-wrap items-center gap-2">
            <UiButton
              label={tr("pickArchive")}
              variant="secondary"
              icon="upload"
              disabled={!canWrite()}
              busy={transferring()}
              onPress={() => pickAndInspectPackage().catch(() => {})}
            />
            <If when={importPath().trim().length > 0}>
              <UiButton
                label={tr("inspectPackage")}
                variant="outline"
                icon="check"
                disabled={!canWrite()}
                busy={transferring()}
                onPress={() => pickAndInspectPackage(importPath()).catch(() => {})}
              />
            </If>
          </View>

          <If when={importManifest()}>
            {(manifest) => (
              <View class="gap-3 pt-2 border-t border-border">
                <UiKeyValue label={tr("packageManifest")} value={`v${manifest().version}`} mono />
                <UiKeyValue label="SHA-256" value={manifest().rootfs_sha256.slice(0, 24)} mono />
                <UiField
                  label={tr("targetName")}
                  value={importName()}
                  onChange={(v) => importName.set(v)}
                />
                <UiField
                  label={tr("imageSizeMiB")}
                  value={importSizeMiB()}
                  placeholder={tr("imageSizePlaceholder")}
                  keyboardType="numeric"
                  onChange={(v) => importSizeMiB.set(v)}
                />
                <If when={manifest().external_paths.length > 0}>
                  <View class="gap-2">
                    <Text class="text-xs font-semibold text-muted-foreground">
                      {tr("externalPaths")}
                    </Text>
                    <Each of={manifest().external_paths} key={(key) => key}>
                      {(pathKey) => (
                        <UiField
                          label={pathKey()}
                          value={importMappings()[pathKey()] ?? ""}
                          placeholder={tr("aliasPlaceholder")}
                          monospace
                          onChange={(val) =>
                            importMappings.update((prev) => ({
                              ...prev,
                              [pathKey()]: val,
                            }))
                          }
                        />
                      )}
                    </Each>
                  </View>
                </If>
                <UiButton
                  label={tr("importPackage")}
                  variant="primary"
                  icon="check"
                  disabled={!canWrite()}
                  busy={transferring()}
                  onPress={() => submitImport().catch(() => {})}
                />
              </View>
            )}
          </If>
        </UiCard>
      </If>

      <UiSectionTitle title={tr("archiveTitle")} />
      <UiTabs
        items={formatItems()}
        value={backupFormat()}
        onChange={(fmt) => backupFormat.set(fmt)}
        accessibilityLabel={tr("backupFormat")}
      />

      <If
        when={stoppedContainers().length > 0}
        else={<UiEmpty icon="archives" title={tr("noStopped")} />}
      >
        <View class="gap-2.5">
          <Each of={stoppedContainers()} key={(item) => item.name}>
            {(item) => (
              <UiCard>
                <Text class="text-base font-semibold text-foreground">{item().name}</Text>
                <View class="flex-row flex-wrap items-center gap-2">
                  <UiButton
                    label={tr("backup")}
                    variant="secondary"
                    size="sm"
                    icon="download"
                    disabled={!canWrite(item().name)}
                    onPress={() =>
                      startBackupOrExport(item().name, "backup", backupFormat()).catch(() => {})
                    }
                  />
                  <UiButton
                    label={tr("exportPackage")}
                    variant="outline"
                    size="sm"
                    icon="archives"
                    disabled={!canWrite(item().name)}
                    onPress={() => startBackupOrExport(item().name, "export").catch(() => {})}
                  />
                </View>
              </UiCard>
            )}
          </Each>
        </View>
      </If>
    </Scroll>
  );
}
