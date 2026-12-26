// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use super::*;

#[test]
fn recognizes_supported_image_signatures() {
    let directory = tempfile::tempdir().unwrap();
    let image = directory.path().join("rootfs.img");
    let mut header = vec![0_u8; 0x10048];
    header[0x10040..0x10048].copy_from_slice(b"_BHRfS_M");
    fs::write(&image, &header).unwrap();
    assert_eq!(detect_filesystem(&image).unwrap(), Filesystem::Btrfs);
    header.fill(0);
    header[0x438..0x43a].copy_from_slice(&[0x53, 0xef]);
    fs::write(&image, &header).unwrap();
    assert_eq!(detect_filesystem(&image).unwrap(), Filesystem::Ext4);
}

#[test]
fn unsupported_images_do_not_create_mountpoints() {
    let directory = tempfile::tempdir().unwrap();
    let image = directory.path().join("rootfs.img");
    let mountpoint = directory.path().join("mount");
    for header in [vec![], b"_BHRfS_M".to_vec(), vec![0_u8; 0x10048]] {
        fs::write(&image, header).unwrap();
        assert!(ImageMount::mount(&image, &mountpoint).is_err());
        assert!(!mountpoint.exists());
    }
}
