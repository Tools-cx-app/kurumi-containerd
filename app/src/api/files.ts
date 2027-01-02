import fs from "fs/promises";
import { basename, join } from "path";
import { Picker } from "nsh";
import { FileDialog, isAvailable as desktopAvailable } from "nsh/desktop";
import { tr } from "../i18n";
import type { NativeClient } from "./client";

export interface SelectedArchivePath {
  name: string;
  path: string;
}

const ARCHIVE_FILTERS = [
  {
    name: "Container Archives",
    extensions: ["tar", "gz", "tgz", "xz", "txz", "zst", "tzst", "zip", "kurumidroid"],
  },
];

export async function pickArchivePath(client: NativeClient): Promise<SelectedArchivePath | null> {
  if (desktopAvailable) {
    const selectedPath = await FileDialog.openFile({
      title: tr("pickArchive"),
      filters: ARCHIVE_FILTERS,
    });
    if (!selectedPath) {
      return null;
    }
    return {
      name: basename(selectedPath),
      path: selectedPath,
    };
  }

  const picked = await Picker.pickFiles({
    multiple: false,
    filters: ARCHIVE_FILTERS,
  });
  if (picked.length === 0) {
    return null;
  }
  const first = picked[0];
  if (first.status === "tooLarge" || !first.file) {
    throw new Error(tr("fileTooLargeLocal"));
  }
  const bytes = await first.file.bytes();
  const stagedPath = await client.stageArchiveFile(first.name, bytes);
  return {
    name: first.name,
    path: stagedPath,
  };
}

export async function saveArchiveCopy(
  suggestedName: string,
  bytes: Uint8Array,
): Promise<string | null> {
  const safeName = suggestedName.replace(/[/\\]/g, "_") || "archive.bin";
  if (desktopAvailable) {
    const targetPath = await FileDialog.saveFile({
      title: tr("download"),
      fileName: safeName,
    });
    if (!targetPath) {
      return null;
    }
    await fs.writeFile(targetPath, bytes);
    return targetPath;
  }

  const baseDir = process.dataDir || process.cacheDir || ".";
  const downloadsDir = join(baseDir, "downloads");
  await fs.mkdir(downloadsDir, { recursive: true });
  const destination = join(downloadsDir, safeName);
  await fs.writeFile(destination, bytes);
  return destination;
}
