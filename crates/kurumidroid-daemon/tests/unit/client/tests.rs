// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::io::Write as _;
use std::sync::Barrier;

use super::{ActiveEndpoint, ClientLog, choose_active_endpoint};

#[test]
fn prefers_legacy_daemon_only_when_primary_is_empty_and_legacy_has_containers() {
    assert_eq!(choose_active_endpoint(0, 0), ActiveEndpoint::Primary);
    assert_eq!(choose_active_endpoint(1, 0), ActiveEndpoint::Primary);
    assert_eq!(choose_active_endpoint(1, 2), ActiveEndpoint::Primary);
    assert_eq!(choose_active_endpoint(0, 1), ActiveEndpoint::Legacy);
}

#[test]
fn log_overflow_starts_a_new_batch_and_preserves_utf8_boundaries() {
    let prefix = "x".repeat(32 * 1024 - 1);
    assert_eq!(ClientLog::append(&prefix, "y"), format!("{prefix}y"));
    assert_eq!(ClientLog::append(&prefix, "yz"), "yz");
    assert_eq!(
        ClientLog::append("old", &format!("{prefix}\u{20ac}")),
        prefix
    );
}

#[test]
fn concurrent_writes_and_drains_deliver_each_record_once() {
    let start = Barrier::new(5);
    let mut output = String::new();
    std::thread::scope(|scope| {
        for worker in 0..4 {
            let start = &start;
            scope.spawn(move || {
                start.wait();
                for i in 0..64 {
                    let line = format!("{}\n", worker * 64 + i);
                    ClientLog.write_all(line.as_bytes()).unwrap();
                }
            });
        }
        start.wait();
        for _ in 0..64 {
            output.push_str(&ClientLog::take());
            std::thread::yield_now();
        }
    });
    output.push_str(&ClientLog::take());
    let mut records: Vec<u32> = output.lines().map(|line| line.parse().unwrap()).collect();
    records.sort_unstable();
    assert_eq!(records, (0..256).collect::<Vec<_>>());
    assert_eq!(ClientLog::take(), "");
}
