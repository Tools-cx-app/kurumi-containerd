// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::os::unix::fs::PermissionsExt;

use super::*;

fn create(root: &Path, path: &str, content: &[u8]) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

#[test]
fn detects_supported_init_families() {
    for (path, expected) in [
        ("usr/lib/systemd/systemd", InitSystem::Systemd),
        ("sbin/procd", InitSystem::Procd),
        ("sbin/openrc-init", InitSystem::Openrc),
        ("sbin/runit", InitSystem::Runit),
        ("bin/s6-svscan", InitSystem::S6),
    ] {
        let root = tempfile::tempdir().unwrap();
        create(root.path(), path, b"init");
        fs::create_dir_all(root.path().join("sbin")).unwrap();
        std::os::unix::fs::symlink(format!("/{path}"), root.path().join("sbin/init")).unwrap();
        assert_eq!(detect(root.path(), Path::new("/sbin/init")), expected);
    }
}

#[test]
fn detects_busybox_pid_one_with_openrc_services() {
    let root = tempfile::tempdir().unwrap();
    create(root.path(), "sbin/openrc", b"service manager");
    create(root.path(), "bin/busybox", b"init");
    std::os::unix::fs::symlink("/bin/busybox", root.path().join("sbin/init")).unwrap();
    assert_eq!(
        detect(root.path(), Path::new("/sbin/init")),
        InitSystem::Busybox
    );
}

#[test]
fn distinguishes_busybox_sysv_and_nix_wrappers() {
    let busybox = tempfile::tempdir().unwrap();
    create(busybox.path(), "sbin/init", b"#!/bin/sh\nexec busybox init");
    assert_eq!(
        detect(busybox.path(), Path::new("/sbin/init")),
        InitSystem::Busybox
    );

    let sysv = tempfile::tempdir().unwrap();
    create(sysv.path(), "sbin/init", b"binary init");
    assert_eq!(
        detect(sysv.path(), Path::new("/sbin/init")),
        InitSystem::Sysvinit
    );

    let nix = tempfile::tempdir().unwrap();
    create(
        nix.path(),
        "sbin/init",
        b"#!/bin/sh\nexec /nix/store/abc-finit",
    );
    assert_eq!(
        detect(nix.path(), Path::new("/sbin/init")),
        InitSystem::Unknown
    );
}

#[test]
fn validates_init_inside_rootfs() {
    let root = tempfile::tempdir().unwrap();
    create(root.path(), "sbin/init", b"init");
    let init = Init {
        path: Some(PathBuf::from("/sbin/init")),
    };

    assert!(init.prepare(root.path()).is_err());
    fs::set_permissions(
        root.path().join("sbin/init"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    assert!(init.prepare(root.path()).is_ok());
}

#[test]
fn validates_init_symlinks_inside_rootfs() {
    let root = tempfile::tempdir().unwrap();
    create(root.path(), "usr/lib/systemd/systemd", b"init");
    fs::set_permissions(
        root.path().join("usr/lib/systemd/systemd"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    fs::create_dir_all(root.path().join("sbin")).unwrap();
    std::os::unix::fs::symlink("/usr/lib/systemd/systemd", root.path().join("sbin/init")).unwrap();
    let init = Init {
        path: Some(PathBuf::from("/sbin/init")),
    };

    assert!(init.prepare(root.path()).is_ok());
}

#[test]
fn rejects_init_symlink_outside_rootfs() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("sbin")).unwrap();
    std::os::unix::fs::symlink("../../../bin/sh", root.path().join("sbin/init")).unwrap();
    let init = Init {
        path: Some(PathBuf::from("/sbin/init")),
    };

    assert!(init.prepare(root.path()).is_err());
}

#[test]
fn builds_sysvinit_poweroff_request() {
    let request = init_request();
    assert_eq!(
        i32::from_ne_bytes(request[0..4].try_into().unwrap()),
        0x0309_1969
    );
    assert_eq!(i32::from_ne_bytes(request[4..8].try_into().unwrap()), 1);
    assert_eq!(
        i32::from_ne_bytes(request[8..12].try_into().unwrap()),
        i32::from(b'0')
    );
    assert_eq!(request.len(), 384);
}

#[test]
#[cfg(feature = "servicectl")]
fn shared_builtin_ignores_missing_or_pid_one_rootfs_init() {
    let root = tempfile::tempdir().unwrap();
    let mut config: Config = serde_json::from_value(serde_json::json!({
        "runtime": {},
        "container": {"name": "test", "rootfs": root.path(), "isolation": "shared-pid-ipc"}
    }))
    .unwrap();
    let init = Init::new(&config);
    init.prepare(root.path()).unwrap();
    init.validate_shared(root.path()).unwrap();
    assert_eq!(init.detect(root.path()), InitSystem::Builtin);
    create(root.path(), "sbin/init", b"systemd");
    assert_eq!(init.detect(root.path()), InitSystem::Builtin);
    config.container.init = Some("/sbin/init".into());
    assert!(Init::new(&config).validate_shared(root.path()).is_err());
    config.container.init = Some("/services".into());
    let custom = Init::new(&config);
    assert!(custom.prepare(root.path()).is_err());
    assert_eq!(custom.detect(root.path()), InitSystem::Custom);
}

#[test]
#[cfg(feature = "servicectl")]
fn shared_mode_rejects_pid_one_init_through_custom_symlink() {
    let root = tempfile::tempdir().unwrap();
    create(root.path(), "usr/lib/systemd/systemd", b"binary");
    fs::create_dir_all(root.path().join("usr/local/bin")).unwrap();
    std::os::unix::fs::symlink(
        "/usr/lib/systemd/systemd",
        root.path().join("usr/local/bin/manager"),
    )
    .unwrap();
    let init = Init {
        path: Some(PathBuf::from("/usr/local/bin/manager")),
    };
    assert!(init.validate_shared(root.path()).is_err());
    create(
        root.path(),
        "usr/local/bin/services",
        b"#!/bin/sh\nexec dinit --system --container\n",
    );
    let init = Init {
        path: Some(PathBuf::from("/usr/local/bin/services")),
    };
    assert!(init.validate_shared(root.path()).is_ok());
}

#[test]
#[cfg(feature = "servicectl")]
fn shared_mode_rejects_pid_one_target_but_allows_sbin_supervisor() {
    let root = tempfile::tempdir().unwrap();
    create(root.path(), "usr/lib/systemd/systemd", b"binary");
    create(
        root.path(),
        "usr/local/bin/kurumidroid-services",
        b"#!/bin/sh\nexec dinit --system --container\n",
    );
    fs::create_dir_all(root.path().join("sbin")).unwrap();
    std::os::unix::fs::symlink(
        "/usr/lib/systemd/systemd",
        root.path().join("sbin/services"),
    )
    .unwrap();
    let init = Init {
        path: Some(PathBuf::from("/sbin/services")),
    };
    assert!(init.validate_shared(root.path()).is_err());
    std::os::unix::fs::symlink(
        "/usr/local/bin/kurumidroid-services",
        root.path().join("sbin/kurumidroid-services"),
    )
    .unwrap();
    let init = Init {
        path: Some(PathBuf::from("/sbin/kurumidroid-services")),
    };
    assert!(init.validate_shared(root.path()).is_ok());
}

#[test]
fn detects_actual_init_when_other_init_packages_are_installed() {
    let root = tempfile::tempdir().unwrap();
    for path in [
        "usr/lib/systemd/systemd",
        "sbin/openrc-init",
        "sbin/procd",
        "sbin/runit",
        "bin/s6-svscan",
        "bin/busybox",
    ] {
        create(root.path(), path, b"init");
    }
    std::os::unix::fs::symlink("/bin/busybox", root.path().join("sbin/init")).unwrap();
    assert_eq!(
        detect(root.path(), Path::new("/sbin/init")),
        InitSystem::Busybox
    );
    fs::remove_file(root.path().join("sbin/init")).unwrap();
    create(root.path(), "sbin/init", b"sysv init");
    assert_eq!(
        detect(root.path(), Path::new("/sbin/init")),
        InitSystem::Sysvinit
    );
}

#[test]
fn systemd_shutdown_client_reports_failures_and_reaps_timeouts() {
    use std::process::Command;

    for (command, expected) in [
        ("exit 0", None),
        ("exit 7", Some("failed")),
        ("exec sleep 60", Some("timed out")),
    ] {
        let mut client = Command::new("sh").args(["-c", command]).spawn().unwrap();
        let pid = i32::try_from(client.id()).unwrap();
        let result = wait_shutdown_client(pid, Duration::from_millis(100));
        let reaped =
            waitpid(pid, true).is_err_and(|error| error.raw_os_error() == Some(libc::ECHILD));
        let _ = client.kill();
        let _ = client.wait();
        match expected {
            None => result.unwrap(),
            Some(message) => assert!(result.unwrap_err().to_string().contains(message)),
        }
        assert!(reaped, "shutdown client was not reaped");
    }
}

#[test]
fn detects_init_through_relative_symlink_chain_and_ignores_missing_entries() {
    let root = tempfile::tempdir().unwrap();
    create(root.path(), "usr/lib/systemd/systemd", b"init");
    fs::create_dir_all(root.path().join("sbin")).unwrap();
    fs::create_dir_all(root.path().join("lib")).unwrap();
    std::os::unix::fs::symlink("../usr/lib/systemd", root.path().join("lib/systemd")).unwrap();
    std::os::unix::fs::symlink("../lib/systemd/systemd", root.path().join("sbin/init")).unwrap();
    assert_eq!(
        detect(root.path(), Path::new("/sbin/init")),
        InitSystem::Systemd
    );
    fs::remove_file(root.path().join("sbin/init")).unwrap();
    assert_eq!(
        detect(root.path(), Path::new("/sbin/init")),
        InitSystem::Unknown
    );
    assert_eq!(
        detect(root.path(), Path::new("/custom-init")),
        InitSystem::Custom
    );
}
