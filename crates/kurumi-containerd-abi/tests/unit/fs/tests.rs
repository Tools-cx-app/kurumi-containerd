// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::fs;

#[test]
fn exchanges_paths_atomically() {
    let directory = tempfile::tempdir().unwrap();
    let left = directory.path().join("left");
    let right = directory.path().join("right");
    fs::write(&left, "left").unwrap();
    fs::write(&right, "right").unwrap();

    super::rename_exchange(&left, &right).unwrap();

    assert_eq!(fs::read_to_string(left).unwrap(), "right");
    assert_eq!(fs::read_to_string(right).unwrap(), "left");
}

#[test]
fn handoff_manifest_cannot_be_changed_or_substituted_for_live_memory() {
    use super::{anonymous_memory_file, check_memory_file, sealed_memory_file};
    let sealed = sealed_memory_file("sealed", b"manifest").unwrap();
    check_memory_file(&sealed, "sealed", true).unwrap();
    assert!(check_memory_file(&sealed, "sealed", false).is_err());
    assert!(sealed.set_len(0).is_err());
    assert!(std::os::unix::fs::FileExt::write_at(&sealed, b"x", 0).is_err());
    let plain = anonymous_memory_file("sealed").unwrap();
    assert!(check_memory_file(&plain, "sealed", true).is_err());
    assert!(check_memory_file(&plain, "other", false).is_err());
}
