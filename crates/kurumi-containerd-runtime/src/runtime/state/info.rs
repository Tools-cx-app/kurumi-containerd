// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use kurumi_containerd_config::IsolationMode;
use procfs::process::all_processes;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{ContainerState, process_namespace_inode};
use crate::{Result, Runtime, container::init::InitSystem, error::ErrorContext as _};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ContainerInfo {
    pub name: String,
    pub active: bool,
    pub isolation: IsolationMode,
    pub init_pid: Option<i32>,
    pub monitor_pid: Option<i32>,
    pub rootfs: PathBuf,
    pub uuid: Option<Uuid>,
    pub init_system: Option<InitSystem>,
    pub generation: Option<u64>,
    pub uptime_seconds: Option<u64>,
    pub memory_kb: Option<u64>,
    pub processes: Option<usize>,
}

impl std::fmt::Display for ContainerInfo {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.display_lines().join("\n"))
    }
}

impl ContainerInfo {
    /// Legacy text presentation retained until a breaking release.
    /// New frontends should format the fields directly.
    #[must_use]
    pub fn display_lines(&self) -> Vec<String> {
        let mut lines = vec![format!("Name: {}", self.name)];
        lines.push(format!("Isolation: {}", self.isolation));
        if self.active {
            lines.extend([
                format!(
                    "Active: {} for {}",
                    if self.init_pid.is_some() {
                        "active (running)"
                    } else {
                        "active (cleanup pending)"
                    },
                    format_duration(self.uptime_seconds.unwrap_or_default())
                ),
                format!(
                    "Main PID: {} ({})",
                    self.init_pid.unwrap_or_default(),
                    self.init_system.unwrap_or_default()
                ),
                format!("Monitor PID: {}", self.monitor_pid.unwrap_or_default()),
                format!("Tasks: {}", self.processes.unwrap_or_default()),
                format!(
                    "Memory: {}",
                    format_memory(self.memory_kb.unwrap_or_default())
                ),
                format!("Generation: {}", self.generation.unwrap_or_default()),
            ]);
        } else {
            lines.push("Active: inactive (dead)".to_owned());
        }
        lines.extend([
            format!("Rootfs: {}", self.rootfs.display()),
            format!(
                "UUID: {}",
                self.uuid
                    .map_or_else(|| "unassigned".to_owned(), |uuid| uuid.to_string())
            ),
        ]);
        lines
    }
}

impl Runtime {
    /// # Errors
    /// Returns an error if the running container identity cannot be confirmed.
    pub fn usage(&self) -> Result<crate::host::cgroup::ResourceUsage> {
        use crate::host::cgroup::Cgroup;
        use super::{validate_monitor_identity_for, validate_process_identity_for};
        use procfs::process::Process;

        let state = self.require_state()?;
        let init = Process::new(state.init_pid)?;
        let monitor = Process::new(state.monitor_pid)?;
        let validate = || -> Result<()> {
            kurumi_containerd_error::ensure!(
                validate_process_identity_for(&state, &init)
                    && validate_monitor_identity_for(&state, &monitor),
                "container identity changed during resource sampling"
            );
            Ok(())
        };
        validate()?;
        let groups = Cgroup::capture_membership(&state.name, &init, &monitor)?;
        validate()?;
        Ok(groups.usage())
    }

    /// Returns the current container state and resource usage.
    ///
    /// # Errors
    ///
    /// Returns an error when state or procfs cannot be read.
    pub fn info(&self) -> Result<ContainerInfo> {
        let Some(state) = self.state()? else {
            let rootfs = self
                .config
                .container
                .rootfs
                .as_ref()
                .or(self.config.container.rootfs_image.as_ref())
                .context("container has no configured rootfs")?
                .clone();
            return Ok(ContainerInfo {
                name: self.config.container.name.clone(),
                active: false,
                isolation: self.config.container.isolation,
                init_pid: None,
                monitor_pid: None,
                rootfs,
                uuid: self.config.container.uuid,
                init_system: None,
                generation: None,
                uptime_seconds: None,
                memory_kb: None,
                processes: None,
            });
        };
        let (memory_kb, processes) = collect_usage(&state)?;
        let init_alive = super::validate_process_identity(&state);
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        Ok(ContainerInfo {
            name: state.name,
            active: true,
            isolation: state.isolation,
            init_pid: init_alive.then_some(state.init_pid),
            monitor_pid: Some(state.monitor_pid),
            rootfs: state.rootfs,
            uuid: Some(state.uuid),
            init_system: Some(state.init_system),
            generation: Some(state.generation),
            uptime_seconds: Some(now.saturating_sub(state.started_at_unix)),
            memory_kb: Some(memory_kb),
            processes: Some(processes),
        })
    }

    /// Returns the validated container init PID.
    ///
    /// # Errors
    ///
    /// Returns an error when the container is not running.
    pub fn pid(&self) -> Result<i32> {
        Ok(self.require_state()?.init_pid)
    }
}

fn collect_usage(state: &ContainerState) -> Result<(u64, usize)> {
    #[cfg(feature = "servicectl")]
    if state.isolation == IsolationMode::SharedPidIpc {
        let Some(directory) = super::shared_cgroup_directory(state)? else {
            return Ok((0, 0));
        };
        let members = crate::host::cgroup::cgroup_processes(&directory)?;
        let mut memory_kb = 0;
        let mut processes = 0;
        for pid in members {
            let Ok(process) = procfs::process::Process::new(pid) else {
                continue;
            };
            if !super::shared_membership_matches(state, &process) {
                continue;
            }
            processes += 1;
            if let Ok(status) = process.status() {
                memory_kb += status.vmrss.unwrap_or(0);
            }
        }
        return Ok((memory_kb, processes));
    }
    let mut memory_kb = 0;
    let mut processes = 0;
    for process in all_processes()? {
        let Ok(process) = process else {
            continue;
        };
        if state.pid_namespace_inode.is_none()
            || process_namespace_inode(&process, "pid").ok() != state.pid_namespace_inode
        {
            continue;
        }
        processes += 1;
        if let Ok(status) = process.status() {
            memory_kb += status.vmrss.unwrap_or(0);
        }
    }
    Ok((memory_kb, processes))
}

fn format_duration(seconds: u64) -> String {
    let days = seconds / 86_400;
    let hours = seconds % 86_400 / 3_600;
    let minutes = seconds % 3_600 / 60;
    let seconds = seconds % 60;
    if days > 0 {
        format!("{days}d {hours:02}h {minutes:02}m {seconds:02}s")
    } else if hours > 0 {
        format!("{hours}h {minutes:02}m {seconds:02}s")
    } else if minutes > 0 {
        format!("{minutes}m {seconds:02}s")
    } else {
        format!("{seconds}s")
    }
}

fn format_memory(kibibytes: u64) -> String {
    if kibibytes >= 1024 * 1024 {
        format_unit(kibibytes, 1024 * 1024, "GiB")
    } else if kibibytes >= 1024 {
        format_unit(kibibytes, 1024, "MiB")
    } else {
        format!("{kibibytes} KiB")
    }
}

fn format_unit(value: u64, unit: u64, suffix: &str) -> String {
    let whole = value / unit;
    let decimal = value % unit * 10 / unit;
    format!("{whole}.{decimal} {suffix}")
}

#[cfg(test)]
#[path = "../../../tests/unit/runtime/state/info/tests.rs"]
mod tests;
