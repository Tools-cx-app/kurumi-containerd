// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::os::unix::fs::symlink;

use super::*;

#[test]
fn changed_device_uses_mount_identity_without_following_links() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let metadata = fs::metadata(root).unwrap();
    let source = SourceFilesystem {
        // Exercise the different-device path used for nested Btrfs subvolumes.
        device: metadata.dev() ^ 1,
        mount_id: mount_id(&File::open(root).unwrap()).unwrap(),
    };
    fs::write(root.join("file"), b"contents").unwrap();
    fs::create_dir(root.join("directory")).unwrap();
    symlink("missing", root.join("dangling")).unwrap();
    symlink("/proc", root.join("absolute")).unwrap();
    for relative in ["file", "directory", "dangling", "absolute"] {
        let path = root.join(relative);
        assert!(
            source
                .contains(&path, &fs::symlink_metadata(&path).unwrap())
                .unwrap()
        );
    }
    let other = SourceFilesystem {
        device: source.device,
        mount_id: source.mount_id ^ 1,
    };
    assert!(!other.contains(root, &metadata).unwrap());
}
