// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::fs;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::Arc;

use arc_swap::ArcSwapOption;
use kurumidroid_abi::process::current_pid;
use procfs::process::Process;
use serde::{Deserialize, Serialize};

use super::super::process::{host_boot_id, process_start_time};
use crate::Result;
use crate::memory::{MemoryFile, shared_files};

/// Shared NAT ownership for all monitors belonging to one daemon.
#[derive(Clone)]
pub struct NetworkState(Arc<NetworkFiles>);

struct NetworkFiles {
    records: MemoryFile,
    operations: MemoryFile,
}

impl NetworkFiles {
    fn new() -> std::io::Result<Self> {
        Ok(Self {
            records: MemoryFile::new("kurumidroid-network")?,
            operations: MemoryFile::new("kurumidroid-network-operations")?,
        })
    }
}

impl NetworkState {
    #[must_use]
    pub fn descriptors(&self) -> [BorrowedFd<'_>; 2] {
        [self.0.records.as_fd(), self.0.operations.as_fd()]
    }

    /// Restores the existing NAT lease and operations lock.
    /// # Errors
    /// Returns an error for invalid shared files.
    pub fn inherit([records, operations]: [OwnedFd; 2]) -> Result<Self> {
        Ok(Self(Arc::new(NetworkFiles {
            records: MemoryFile::inherit(records, "kurumidroid-network")?,
            operations: MemoryFile::inherit(operations, "kurumidroid-network-operations")?,
        })))
    }

    /// Creates empty, anonymous network ownership state.
    /// # Errors
    /// Returns an error when anonymous memory cannot be allocated.
    pub fn new() -> Result<Self> {
        Ok(Self(Arc::new(NetworkFiles::new()?)))
    }

    pub(super) fn lock(&self) -> Result<std::fs::File> {
        Ok(self.0.operations.lock()?)
    }

    pub(super) fn global() -> Result<Self> {
        static STATE: ArcSwapOption<NetworkFiles> = ArcSwapOption::const_empty();
        Ok(Self(shared_files(&STATE, NetworkFiles::new)?))
    }
}

#[derive(Debug, Default, Deserialize, Serialize)]
pub(super) struct NatLease {
    #[serde(default)]
    pub(super) owners: Vec<NatLeaseOwner>,
    pub(super) restore_disabled: bool,
}

#[derive(Debug, Deserialize, PartialEq, Serialize)]
pub(super) struct NatLeaseOwner {
    pub(super) host_boot_id: String,
    pub(super) pid: i32,
    pub(super) start_time: u64,
}

impl NatLeaseOwner {
    pub(super) fn current() -> Result<Self> {
        let pid = current_pid();
        Ok(Self {
            host_boot_id: host_boot_id()?,
            pid,
            start_time: process_start_time(pid)?,
        })
    }

    pub(super) fn is_live(&self, current_boot_id: &str) -> bool {
        self.host_boot_id == current_boot_id
            && Process::new(self.pid).is_ok_and(|process| {
                process
                    .stat()
                    .is_ok_and(|stat| stat.starttime == self.start_time && stat.state != 'Z')
            })
    }
}

pub(super) fn acquire_nat_lease(state: &NetworkState) -> Result<()> {
    state.0.records.update(|lease: &mut NatLease| {
        let owner = NatLeaseOwner::current()?;
        lease
            .owners
            .retain(|candidate| candidate.is_live(&owner.host_boot_id));
        if lease.owners.is_empty() {
            lease.restore_disabled =
                fs::read_to_string("/proc/sys/net/ipv4/ip_forward")?.trim() == "0";
        }
        if !lease.owners.contains(&owner) {
            lease.owners.push(owner);
        }
        fs::write("/proc/sys/net/ipv4/ip_forward", "1")?;
        Ok(())
    })
}

pub(super) fn release_nat_lease(state: &NetworkState) -> Result<()> {
    state.0.records.update(|lease: &mut NatLease| {
        let owner = NatLeaseOwner::current()?;
        lease
            .owners
            .retain(|candidate| candidate != &owner && candidate.is_live(&owner.host_boot_id));
        if lease.owners.is_empty() && lease.restore_disabled {
            fs::write("/proc/sys/net/ipv4/ip_forward", "0")?;
            lease.restore_disabled = false;
        }
        Ok(())
    })
}
