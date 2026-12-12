// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    fs,
    path::{Path, PathBuf},
};

use kurumi_containerd_abi::fs::{MountFlags, mount};

use crate::{Result, error::ErrorContext as _};

/// Prepares an ephemeral `OverlayFS` root backed by a private tmpfs.
///
/// The caller must own a private mount namespace and keep it alive while using
/// the returned path. Namespace teardown releases these mounts.
///
/// # Errors
/// Returns errors when staging directories or tmpfs/OverlayFS mounts fail.
pub fn prepare(lower: &Path, base: &Path) -> Result<PathBuf> {
    tracing::debug!(lower = %lower.display(), "setting up volatile rootfs");
    fs::create_dir_all(base)?;
    mount(
        Some(Path::new("tmpfs")),
        base,
        Some("tmpfs"),
        MountFlags::NOSUID | MountFlags::NODEV,
        Some("mode=700"),
    )
    .context("failed to mount volatile tmpfs")?;
    let upper = base.join("upper");
    let work = base.join("work");
    let merged = base.join("merged");
    for directory in [&upper, &work, &merged] {
        fs::create_dir_all(directory)?;
    }
    let options = format!(
        "lowerdir={},upperdir={},workdir={}",
        lower.display(),
        upper.display(),
        work.display()
    );
    mount(
        Some(Path::new("overlay")),
        &merged,
        Some("overlay"),
        MountFlags::EMPTY,
        Some(options.as_str()),
    )
    .context("failed to mount volatile overlay")?;
    Ok(merged)
}
