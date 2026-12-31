// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;

use serde_json::json;

use super::*;
use crate::rootfs::Rootfs;

#[test]
fn package_digests_match_sha256_vectors() {
    assert_eq!(
        HashWriter::new(io::sink()).digest(),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    let mut writer = HashWriter::new(io::sink());
    writer.write_all(b"a").unwrap();
    writer.write_all(b"bc").unwrap();
    assert_eq!(
        writer.digest(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

fn package(directory: &Path) -> PathBuf {
    let root = directory.join("source");
    fs::create_dir_all(root.join("sbin")).unwrap();
    fs::write(root.join("sbin/init"), b"init body").unwrap();
    fs::set_permissions(root.join("sbin/init"), fs::Permissions::from_mode(0o755)).unwrap();
    symlink("sbin/init", root.join("link")).unwrap();
    let data = directory.join("external-data");
    fs::create_dir(&data).unwrap();
    fs::write(data.join("private"), "external contents").unwrap();
    let config = serde_json::from_value(json!({"runtime": {}, "container": {
        "name": "original", "rootfs": root, "uuid": uuid::Uuid::new_v4(), "network": "none",
        "mounts": [{"source": data, "target": "/data", "read_only": true}]
    }}))
    .unwrap();
    let path = directory.join("system.kurumidroid");
    ContainerPackage::export(&root, &path, config).unwrap();
    path
}

#[test]
fn exports_private_portable_package_and_installs_verified_rootfs() {
    let directory = tempfile::tempdir().unwrap();
    let path = package(directory.path());
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    let mut package = ContainerPackage::open(&path).unwrap();
    let config = package.manifest.config.clone();
    assert_eq!(config.container.name, "original");
    assert!(config.container.uuid.is_none() && config.container.rootfs.is_none());
    assert_eq!(
        config.external_paths()[0].mount.unwrap().target,
        Path::new("/data")
    );
    let archive = package.verified_rootfs(directory.path()).unwrap();
    let restored = directory.path().join("restored");
    Rootfs::from_paths(Some(&restored), None, directory.path())
        .install(archive.path(), None, false, |_| Ok(()))
        .unwrap();
    assert_eq!(fs::read(restored.join("sbin/init")).unwrap(), b"init body");
    assert_eq!(
        fs::read_link(restored.join("link")).unwrap(),
        Path::new("sbin/init")
    );
    assert!(!restored.join("data/private").exists());
    let root = directory.path().join("source");
    assert!(ContainerPackage::export(&root, &path, config.clone()).is_err());
    assert!(ContainerPackage::export(&root, &root.join("self.kurumidroid"), config).is_err());
}

#[test]
fn rejects_corrupt_payload_and_manifest_before_install() {
    let directory = tempfile::tempdir().unwrap();
    let path = package(directory.path());
    let mut bytes = fs::read(&path).unwrap();
    let original = bytes.clone();
    bytes[525] ^= 1;
    fs::write(&path, &bytes).unwrap();
    let mut package = ContainerPackage::open(&path).unwrap();
    assert!(
        package
            .verified_rootfs(directory.path())
            .unwrap_err()
            .to_string()
            .contains("SHA-256")
    );
    let mut bytes = original;
    let name = bytes
        .windows(8)
        .position(|window| window == b"original")
        .unwrap();
    bytes[name] = b'x';
    fs::write(&path, &bytes).unwrap();
    assert!(
        ContainerPackage::open(&path)
            .err()
            .unwrap()
            .to_string()
            .contains("manifest SHA-256")
    );
    fs::write(&path, &bytes[..600]).unwrap();
    assert!(ContainerPackage::open(&path).is_err());
}

fn portable_manifest() -> serde_json::Value {
    json!({
        "version": 1,
        "config": {"runtime": {}, "container": {"name": "portable"}},
        "rootfs_sha256": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    })
}

fn write_package_members(path: &Path, members: &[(&str, &[u8])]) {
    let mut archive = tar::Builder::new(fs::File::create(path).unwrap());
    for (name, contents) in members {
        let mut header = tar::Header::new_gnu();
        header.set_mode(0o600);
        header.set_size(u64::try_from(contents.len()).unwrap());
        header.set_cksum();
        archive.append_data(&mut header, name, *contents).unwrap();
    }
    archive.finish().unwrap();
}

#[test]
fn rejects_unsupported_or_machine_specific_manifests_even_with_valid_checksums() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("invalid.kurumidroid");
    for (field, value, message) in [
        (
            "/version",
            json!(2),
            "unsupported container package version",
        ),
        ("/rootfs_sha256", json!("bad"), "invalid rootfs SHA-256"),
        (
            "/rootfs_sha256",
            json!("A".repeat(64)),
            "invalid rootfs SHA-256",
        ),
        (
            "/rootfs_sha256",
            json!("g".repeat(64)),
            "invalid rootfs SHA-256",
        ),
        (
            "/config/container/rootfs",
            json!("/host/rootfs"),
            "machine-specific",
        ),
        (
            "/config/container/rootfs_image",
            json!("/host/disk.img"),
            "machine-specific",
        ),
        (
            "/config/container/uuid",
            json!(uuid::Uuid::new_v4()),
            "machine-specific",
        ),
        (
            "/unknown",
            json!(true),
            "invalid container package manifest",
        ),
    ] {
        let mut manifest = portable_manifest();
        // Insert missing leaf fields while keeping the surrounding manifest valid.
        let (parent, key) = field.rsplit_once('/').unwrap();
        manifest.pointer_mut(parent).unwrap()[key] = value;
        let metadata = serde_json::to_vec(&manifest).unwrap();
        let checksum = hex::encode(Sha256::digest(&metadata));
        write_package_members(
            &path,
            &[
                (PAYLOAD, b"abc"),
                (MANIFEST, &metadata),
                (MANIFEST_HASH, checksum.as_bytes()),
            ],
        );
        let error = ContainerPackage::open(&path).err().unwrap();
        assert!(error.to_string().contains(message), "{field}: {error}");
    }
}

#[test]
fn rejects_missing_reordered_duplicate_and_oversized_package_members() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("layout.kurumidroid");
    let metadata = serde_json::to_vec(&portable_manifest()).unwrap();
    let checksum = hex::encode(Sha256::digest(&metadata));
    let payload = (PAYLOAD, b"abc".as_slice());
    let manifest = (MANIFEST, metadata.as_slice());
    let hash = (MANIFEST_HASH, checksum.as_bytes());
    write_package_members(&path, &[payload, manifest, hash]);
    assert!(ContainerPackage::open(&path).is_ok());

    let oversized = vec![b' '; usize::try_from(MAX_MANIFEST + 1).unwrap()];
    for (members, message) in [
        (vec![manifest, hash], "expected regular package member"),
        (
            vec![payload, hash, manifest],
            "expected regular package member",
        ),
        (vec![payload, manifest], "missing package member"),
        (
            vec![payload, manifest, hash, manifest],
            "unexpected package member",
        ),
        (
            vec![(PAYLOAD, b"".as_slice()), manifest, hash],
            "empty package rootfs",
        ),
        (
            vec![payload, (MANIFEST, oversized.as_slice()), hash],
            "manifest exceeds 1 MiB",
        ),
        (
            vec![payload, manifest, (MANIFEST_HASH, b"short".as_slice())],
            "invalid manifest checksum length",
        ),
    ] {
        write_package_members(&path, &members);
        let error = ContainerPackage::open(&path).err().unwrap();
        assert!(error.to_string().contains(message), "{message}: {error}");
    }
}
