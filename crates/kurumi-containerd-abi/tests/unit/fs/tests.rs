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
fn writable_state_accepts_kernel_noexec_seals_but_not_data_restrictions() {
    use super::valid_memory_seals;

    for seals in [
        libc::F_SEAL_SEAL,
        libc::F_SEAL_EXEC,
        libc::F_SEAL_SEAL | libc::F_SEAL_EXEC,
    ] {
        assert!(valid_memory_seals(seals, false));
        assert!(!valid_memory_seals(seals, true));
        for restriction in [
            libc::F_SEAL_GROW,
            libc::F_SEAL_SHRINK,
            libc::F_SEAL_WRITE,
            libc::F_SEAL_FUTURE_WRITE,
        ] {
            assert!(!valid_memory_seals(seals | restriction, false));
        }
    }
    assert!(!valid_memory_seals(0, false));
}

#[test]
fn writable_state_remains_resizable_and_cannot_gain_write_seals() {
    use std::os::unix::fs::FileExt as _;

    let file = super::writable_memory_file("state").unwrap();
    super::check_memory_file(&file, "state", false).unwrap();
    assert!(super::seal_memory_file(file.try_clone().unwrap(), libc::F_SEAL_WRITE).is_err());
    file.write_all_at(b"state", 0).unwrap();
    file.set_len(2).unwrap();
    assert_eq!(file.metadata().unwrap().len(), 2);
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
