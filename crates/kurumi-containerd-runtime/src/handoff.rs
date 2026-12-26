// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

//! Descriptor layout for a daemon image change. Never snapshot or lock live records here.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::sync::Arc;

use kurumi_containerd_abi::process::inherit::{Access, access};
use serde::{Deserialize, Serialize};

use crate::error::ensure;
use crate::{Result, RuntimeOwner, RuntimeRegistry, StateStore, host};

/// Exact read AND write compatibility with every generation still sharing the registry.
pub const STATE_PROTOCOL: u32 = 1;
pub const SERVICECTL: bool = cfg!(feature = "servicectl");

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegistryFiles {
    stores: Vec<(String, [RawFd; 3])>,
    owner: Option<[RawFd; 3]>,
    network: Option<[RawFd; 2]>,
    #[cfg(target_os = "android")]
    selinux: Option<RawFd>,
}

impl RuntimeRegistry {
    /// Includes even idle stores and stores held solely for an in-flight archive operation.
    pub fn handoff<'a, F>(&'a self, mut slot: F) -> RegistryFiles
    where
        F: FnMut(BorrowedFd<'a>) -> RawFd,
    {
        RegistryFiles {
            stores: self
                .stores
                .iter()
                .map(|(name, store)| (name.clone(), store.descriptors().map(&mut slot)))
                .collect(),
            owner: self.owner.as_ref().map(|(owner, writer)| {
                [
                    owner.process.as_fd(),
                    owner.shutdown.as_fd(),
                    writer.as_fd(),
                ]
                .map(&mut slot)
            }),
            network: self
                .network
                .as_ref()
                .map(|network| network.descriptors().map(&mut slot)),
            #[cfg(target_os = "android")]
            selinux: self.selinux.as_ref().map(|state| slot(state.descriptor())),
        }
    }

    /// Reconstructs the registry on the very same kernel objects used by existing monitors.
    /// # Errors
    /// Rejects incomplete, aliased or incorrectly typed resources.
    pub fn inherit<F>(files: &RegistryFiles, pid: i32, mut take: F) -> Result<Self>
    where
        F: FnMut(RawFd) -> Result<OwnedFd>,
    {
        let active = !files.stores.is_empty();
        ensure!(
            files.owner.is_some() == active && files.network.is_some() == active,
            "incomplete registry"
        );
        #[cfg(target_os = "android")]
        ensure!(
            files.selinux.is_some() == active,
            "incomplete SELinux state"
        );
        let mut stores = BTreeMap::new();
        let mut identities = BTreeSet::new();
        for (name, [records, lifecycle, stop]) in &files.stores {
            ensure!(
                Self::valid_name(name) && !stores.contains_key(name),
                "invalid or duplicate registry name"
            );
            let descriptors = [take(*records)?, take(*lifecycle)?, take(*stop)?];
            for fd in &descriptors {
                let metadata = std::fs::metadata(format!("/proc/self/fd/{}", fd.as_raw_fd()))?;
                ensure!(
                    identities.insert((metadata.dev(), metadata.ino())),
                    "aliased registry file"
                );
            }
            stores.insert(name.clone(), StateStore::inherit(descriptors)?);
        }
        let owner = if let Some([process, read, write]) = files.owner {
            let process = host::process::ProcessHandle::inherit(pid, take(process)?)?;
            let read = File::from(take(read)?);
            let write = File::from(take(write)?);
            let a = read.metadata()?;
            let b = write.metadata()?;
            ensure!(
                a.file_type().is_fifo()
                    && a.dev() == b.dev()
                    && a.ino() == b.ino()
                    && access(read.as_fd())? == Access::Read
                    && access(write.as_fd())? == Access::Write,
                "invalid shutdown pipe"
            );
            Some((
                Arc::new(RuntimeOwner {
                    process,
                    shutdown: read.into(),
                }),
                write.into(),
            ))
        } else {
            None
        };
        Ok(Self {
            stores,
            owner,
            network: files
                .network
                .map(|[records, operations]| {
                    host::network::NetworkState::inherit([take(records)?, take(operations)?])
                })
                .transpose()?,
            #[cfg(target_os = "android")]
            selinux: files
                .selinux
                .map(|fd| host::android::SelinuxState::inherit(take(fd)?))
                .transpose()?,
        })
    }

    #[must_use]
    pub fn valid_name(name: &str) -> bool {
        !name.is_empty()
            && name.len() <= 255
            && name != "."
            && name != ".."
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    }
}

#[cfg(test)]
#[path = "../tests/unit/handoff/tests.rs"]
mod tests;
