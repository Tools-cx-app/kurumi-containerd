// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    fs::{self, File},
    io::Read,
    os::{fd::AsFd, unix::fs::FileTypeExt},
    path::{Path, PathBuf},
};

use kurumi_containerd_abi::fs::{
    LoopController, LoopDevice, MountFlags, mount, sync_filesystem, unmount,
};

use crate::{
    Result,
    error::{ErrorContext as _, bail},
};

/// Filesystems supported by the image mount layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filesystem {
    Ext4,
    Btrfs,
}

impl Filesystem {
    /// Returns the filesystem name accepted by the kernel's mount interface.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ext4 => "ext4",
            Self::Btrfs => "btrfs",
        }
    }
}

/// Owns a filesystem image mount and its optional loop device.
///
/// Drop detaches the mount and releases the loop device. The caller must own
/// the mount namespace and prevent concurrent replacement of its mountpoint.
pub struct ImageMount {
    path: PathBuf,
    loop_device: Option<LoopDevice>,
    mounted: bool,
}

impl ImageMount {
    /// Mounts an ext4 or Btrfs image, or a filesystem on a block device.
    ///
    /// # Errors
    /// Returns errors for unsupported filesystems, loop setup, or mount failures.
    pub fn mount(image: &Path, mountpoint: &Path) -> Result<Self> {
        let filesystem = detect_filesystem(image)?;
        fs::create_dir_all(mountpoint)?;
        let metadata = fs::metadata(image)?;
        let (source, mut loop_device) = if metadata.file_type().is_block_device() {
            (image.to_path_buf(), None)
        } else {
            let device = LoopController::open()
                .context("failed to open /dev/loop-control")?
                .attach(image)
                .context("failed to attach filesystem image")?;
            (device.path().to_path_buf(), Some(device))
        };
        if let Err(error) = mount(
            Some(&source),
            mountpoint,
            Some(filesystem.as_str()),
            MountFlags::NOATIME | MountFlags::NODIRATIME,
            None,
        ) {
            if let Some(device) = &mut loop_device {
                let _ = device.clear();
            }
            let _ = fs::remove_dir(mountpoint);
            return Err(error).context("failed to mount filesystem image");
        }
        Ok(Self {
            path: mountpoint.to_path_buf(),
            loop_device,
            mounted: true,
        })
    }

    /// Returns the mounted filesystem's root.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Synchronizes writes and unmounts before an image is published or replaced.
    ///
    /// # Errors
    /// Returns errors from synchronization, unmounting, or loop-device cleanup.
    pub fn finish(&mut self) -> Result<()> {
        if self.mounted {
            let root = File::open(&self.path)?;
            sync_filesystem(root.as_fd())?;
            drop(root);
            unmount(&self.path, false).context("failed to unmount filesystem image")?;
            self.mounted = false;
        }
        if let Some(device) = &mut self.loop_device {
            device.clear()?;
        }
        self.loop_device.take();
        fs::remove_dir(&self.path)?;
        Ok(())
    }
}

impl AsRef<Path> for ImageMount {
    fn as_ref(&self) -> &Path {
        self.path()
    }
}

impl Drop for ImageMount {
    fn drop(&mut self) {
        if self.mounted {
            let _ = unmount(&self.path, true);
        }
        self.loop_device.take();
        let _ = fs::remove_dir(&self.path);
    }
}

/// Identifies the ext4 or Btrfs filesystem in an image or block device.
///
/// # Errors
/// Returns errors for unreadable paths or unsupported filesystem signatures.
pub fn detect_filesystem(path: &Path) -> Result<Filesystem> {
    let mut file = File::open(path)?;
    let mut header = vec![0_u8; 0x10048];
    let read = file.read(&mut header)?;
    if read >= 0x43a && header[0x438..0x43a] == [0x53, 0xef] {
        return Ok(Filesystem::Ext4);
    }
    if read >= 0x10048 && &header[0x10040..0x10048] == b"_BHRfS_M" {
        return Ok(Filesystem::Btrfs);
    }
    bail!("unsupported rootfs image filesystem; expected ext4 or btrfs")
}

#[cfg(test)]
#[path = "../tests/unit/image/tests.rs"]
mod tests;
