// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::fs;

use super::*;

#[test]
fn samples_unified_limits_and_multiple_devices() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    fs::write(path.join("cpu.stat"), "usage_usec 400\nuser_usec 10").unwrap();
    fs::write(path.join("cpu.max"), "max 100000").unwrap();
    fs::write(path.join("memory.current"), "2048\n").unwrap();
    fs::write(
        path.join("io.stat"),
        "8:1 rbytes=1 wbytes=9\n8:2 rbytes=2 wbytes=3",
    )
    .unwrap();
    let mut usage = ResourceUsage::default();
    usage.collect(&File::open(path).unwrap());
    assert_eq!(usage.cpu_usec, Some(400));
    assert_eq!(usage.quota_usec, None);
    assert_eq!(usage.period_usec, Some(100_000));
    assert_eq!(usage.memory_bytes, Some(2048));
    assert_eq!(usage.swap_bytes, None);
    assert_eq!(usage.read_bytes, Some(3));
    assert_eq!(usage.write_bytes, Some(12));
}

#[test]
fn legacy_counters_and_unlimited_memory() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path();
    fs::write(path.join("cpuacct.usage"), "456000").unwrap();
    fs::write(path.join("memory.usage_in_bytes"), "100").unwrap();
    fs::write(path.join("memory.limit_in_bytes"), "9223372036854771712").unwrap();
    fs::write(path.join("memory.memsw.usage_in_bytes"), "130").unwrap();
    fs::write(
        path.join("blkio.throttle.io_service_bytes_recursive"),
        "8:2 Read 12\n8:2 Write 90\nTotal 102",
    )
    .unwrap();
    let mut usage = ResourceUsage::default();
    usage.collect(&File::open(path).unwrap());
    assert_eq!(usage.cpu_usec, Some(456));
    assert_eq!(usage.memory_limit, None);
    assert_eq!(usage.swap_bytes, Some(30));
    assert_eq!(usage.write_bytes, Some(90));
}
