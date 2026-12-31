// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use super::*;

#[test]
fn exact_container_prefix_tail_and_resume() {
    let mut log = History::default();
    log.append(
        "[app] old\n[app2] hidden\n[other] [app] hidden\n[app] ok\r\n",
        "",
    );
    let history = log.read("[app] ", 1, None);
    assert_eq!(history.lines.len(), 1);
    assert_eq!(history.lines[0].message, "ok");
    let cursor = Cursor::parse(&history.lines[0].id).unwrap();
    log.append("[app2] hidden\n[app] next\n", "");
    let next = log.read("[app] ", 0, Some(cursor));
    assert_eq!(next.lines.len(), 1);
    assert_eq!(next.lines[0].message, "next");
    assert!(!next.reset);
    assert!(log.read("", 5, Some(next.cursor)).lines.is_empty());
    assert_eq!(log.read("", 1, None).lines[0].message, "[app] next");
}

#[test]
fn restart_future_and_expired_cursors_reset_to_tail() {
    let mut log = History::default();
    let old = log.read("", 0, None).cursor;
    assert!(History::default().read("", 1, Some(old)).reset);
    let future = Cursor { sequence: 1, ..old };
    assert!(log.read("", 1, Some(future)).reset);
    assert!(Cursor::parse("bad").is_err());
    log.append(&"\n".repeat(MAX_LINES), "");
    log.append("latest", "");
    assert_eq!(log.lines.len(), MAX_LINES);
    let batch = log.read("", 1, Some(old));
    assert!(batch.reset);
    assert_eq!(batch.lines[0].message, "latest");
    let at_limit = "x".repeat(16 * 1024);
    for _ in 0..MAX_BYTES / at_limit.len() {
        log.append(&at_limit, "");
    }
    assert_eq!(log.bytes, MAX_BYTES);
    assert_eq!(log.lines.len(), MAX_BYTES / at_limit.len());
    let first = log.read("", 0, Some(batch.cursor));
    assert!(first.more && !first.reset);
    log.append("after eviction", "");
    assert!(log.read("", 1, Some(batch.cursor)).reset);
    let next = log.read("", 0, Some(first.cursor));
    assert_ne!(first.lines.back().unwrap().id, next.lines[0].id);
    assert!(!next.reset);
}
