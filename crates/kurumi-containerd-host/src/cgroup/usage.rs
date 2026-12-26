// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::fs::File;

use serde::{Deserialize, Serialize};

use super::{CgroupMembership, read_cgroup_file};

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct ResourceUsage {
    pub cpu_usec: Option<u64>,
    pub quota_usec: Option<u64>,
    pub period_usec: Option<u64>,
    pub memory_bytes: Option<u64>,
    pub memory_limit: Option<u64>,
    pub swap_bytes: Option<u64>,
    pub swap_limit: Option<u64>,
    pub pids: Option<u64>,
    pub pids_limit: Option<u64>,
    pub read_bytes: Option<u64>,
    pub write_bytes: Option<u64>,
}

impl CgroupMembership {
    #[must_use]
    pub fn usage(&self) -> ResourceUsage {
        let mut usage = ResourceUsage::default();
        for directory in &self.directories {
            usage.collect(directory);
        }
        usage
    }
}

impl ResourceUsage {
    fn collect(&mut self, directory: &File) {
        let read = |name: &str| read_cgroup_file(directory, name).ok();
        let number = |name: &str| read(name)?.trim().parse::<u64>().ok();
        if let Some(stat) = read("cpu.stat") {
            self.cpu_usec = stat
                .lines()
                .find_map(|line| line.strip_prefix("usage_usec ")?.parse().ok())
                .or(self.cpu_usec);
        }
        if let Some(max) = read("cpu.max") {
            let mut parts = max.split_whitespace();
            self.quota_usec = parts.next().and_then(|part| part.parse().ok());
            self.period_usec = parts.next().and_then(|part| part.parse().ok());
        } else {
            self.cpu_usec = self
                .cpu_usec
                .or_else(|| number("cpuacct.usage").map(|ns| ns / 1000));
            self.quota_usec = self.quota_usec.or_else(|| number("cpu.cfs_quota_us"));
            self.period_usec = self.period_usec.or_else(|| number("cpu.cfs_period_us"));
        }
        self.pids = self.pids.or_else(|| number("pids.current"));
        self.pids_limit = self.pids_limit.or_else(|| number("pids.max"));
        if let Some(current) = number("memory.current") {
            self.memory_bytes = Some(current);
            self.memory_limit = number("memory.max");
            self.swap_bytes = number("memory.swap.current");
            self.swap_limit = number("memory.swap.max");
        } else if let Some(current) = number("memory.usage_in_bytes") {
            self.memory_bytes = Some(current);
            self.memory_limit = number("memory.limit_in_bytes").filter(|limit| *limit < (1 << 60));
            self.swap_bytes =
                number("memory.memsw.usage_in_bytes").map(|total| total.saturating_sub(current));
        }
        if let Some(stat) =
            read("io.stat").or_else(|| read("blkio.throttle.io_service_bytes_recursive"))
        {
            for line in stat.lines() {
                let mut parts = line.split_whitespace().skip(1);
                while let Some(part) = parts.next() {
                    let (key, value) = match part.split_once('=') {
                        Some(pair) => pair,
                        None => (part, parts.next().unwrap_or_default()),
                    };
                    let field = match key {
                        "rbytes" | "Read" => &mut self.read_bytes,
                        "wbytes" | "Write" => &mut self.write_bytes,
                        _ => continue,
                    };
                    if let Ok(bytes) = value.parse::<u64>() {
                        *field = Some(field.unwrap_or_default().saturating_add(bytes));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/cgroup/usage.rs"]
mod tests;
