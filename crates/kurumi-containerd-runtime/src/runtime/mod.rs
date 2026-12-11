// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

//! Runtime orchestration, execution, and in-memory state.

mod backup;
mod boot;
mod execute;
mod install;
mod lifecycle;
pub(crate) mod query;
pub(crate) mod state;
mod supervisor;

impl crate::Runtime {
    fn isolate_archive_mounts(&self) -> crate::Result<()> {
        use kurumi_containerd_abi::fs::{MountFlags, mount};
        use kurumi_containerd_abi::process::{NamespaceFlags, unshare};

        use crate::error::ErrorContext as _;

        if self.config.container.rootfs_image.is_some() {
            // A cancelled archive job may exit without running Rust destructors.
            // Keep image mounts private so the kernel tears them down on exit;
            // the loop device already uses autoclear at its ABI boundary.
            unshare(NamespaceFlags::MOUNT).context("failed to isolate archive image mounts")?;
            mount(
                None,
                std::path::Path::new("/"),
                None,
                MountFlags::REC | MountFlags::PRIVATE,
                None,
            )
            .context("failed to make archive image mounts private")?;
        }
        Ok(())
    }
}
