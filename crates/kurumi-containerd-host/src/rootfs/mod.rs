// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::path::{Path, PathBuf};

use kurumi_containerd_config::Config;
use kurumi_containerd_fs::image::ImageMount;

use crate::{Result, error::ErrorContext as _};

mod install;
#[cfg(test)]
#[path = "../../tests/unit/rootfs/tests.rs"]
mod tests;

#[derive(Debug, Clone)]
pub struct Rootfs {
    configured: Option<PathBuf>,
    image: Option<PathBuf>,
    mountpoint: PathBuf,
}

enum PreparedRootfs {
    Directory(PathBuf),
    Image(ImageMount),
}

impl Rootfs {
    #[must_use]
    pub fn from_paths(configured: Option<&Path>, image: Option<&Path>, mountpoint: &Path) -> Self {
        Self {
            configured: configured.map(Path::to_path_buf),
            image: image.map(Path::to_path_buf),
            mountpoint: mountpoint.to_path_buf(),
        }
    }

    #[must_use]
    pub fn new(config: &Config, mount_dir: &Path) -> Self {
        Self::from_paths(
            config.container.rootfs.as_deref(),
            config.container.rootfs_image.as_deref(),
            &mount_dir.join(&config.container.name),
        )
    }

    /// Prepares the rootfs, keeping image mounts alive until the result is dropped.
    ///
    /// # Errors
    /// Returns errors for missing images, unsupported filesystems, or failed mounts.
    pub fn prepare(&self) -> Result<impl AsRef<Path> + use<>> {
        if let Some(path) = &self.configured {
            return Ok(PreparedRootfs::Directory(path.clone()));
        }
        let image = self
            .image
            .as_ref()
            .context("rootfs image is not configured")?;
        Ok(PreparedRootfs::Image(ImageMount::mount(
            image,
            &self.mountpoint,
        )?))
    }

    /// Exports a stopped rootfs as tar, compressed tar (`.xz`/`.zst`), or ZIP.
    ///
    /// ZIP preserves executable permissions and safe relative symlinks, but not
    /// ownership, timestamps, xattrs, special mode bits, or hardlink identity.
    /// Tar retains xattrs; install currently restores them only on regular files.
    ///
    /// # Errors
    /// Returns errors for unsafe destinations, mounted subtrees, unsupported file
    /// types or metadata, and preparation or archive I/O failures.
    pub fn backup(&self, output: &Path) -> Result<()> {
        let prepared = self.prepare()?;
        crate::archive::backup(prepared.as_ref(), output)
    }
}

impl AsRef<Path> for PreparedRootfs {
    fn as_ref(&self) -> &Path {
        match self {
            Self::Directory(path) => path,
            Self::Image(mounted) => mounted.as_ref(),
        }
    }
}
