// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{fs, os::unix::fs::PermissionsExt, path::Path, sync::Arc};

use tempfile::tempdir;

use crate::config::{safe_container_path, valid_name};
use super::*;

#[test]
fn loads_init_absolute_symlink_inside_rootfs() {
    let dir = tempdir().unwrap();
    fs::create_dir_all(dir.path().join("rootfs/sbin")).unwrap();
    fs::write(dir.path().join("rootfs/container-test-init"), "init").unwrap();
    std::os::unix::fs::symlink("/container-test-init", dir.path().join("rootfs/sbin/init"))
        .unwrap();
    let path = dir.path().join("config.json");
    fs::write(
        &path,
        r#"[{"runtime": {}, "container": {"name": "test", "rootfs": "rootfs"}}]"#,
    )
    .unwrap();
    assert!(Config::load(&path).is_ok());
    fs::remove_file(dir.path().join("rootfs/container-test-init")).unwrap();
    assert!(Config::load(&path).is_err());
}

#[test]
fn container_path_rejects_escape_and_symlink_loop() {
    let dir = tempdir().unwrap();
    std::os::unix::fs::symlink("../outside", dir.path().join("escape")).unwrap();
    std::os::unix::fs::symlink("loop", dir.path().join("loop")).unwrap();
    assert!(resolve_container_path(dir.path(), Path::new("/escape")).is_err());
    assert!(resolve_container_path(dir.path(), Path::new("/loop")).is_err());
}

#[test]
fn loads_json_and_resolves_relative_host_paths() {
    let dir = tempdir().unwrap();
    fs::create_dir_all(dir.path().join("rootfs/sbin")).unwrap();
    fs::write(dir.path().join("rootfs/sbin/init"), "").unwrap();
    fs::write(
        dir.path().join("config.json"),
        r#"[{"runtime": {}, "container": {"name": "test-1", "rootfs": "rootfs"}}]"#,
    )
    .unwrap();

    let config = Config::load(&dir.path().join("config.json")).unwrap();
    assert_eq!(config.container.hostname, "test-1");
    assert_eq!(config.container.rootfs, Some(dir.path().join("rootfs")));
}

#[test]
fn malformed_json_keeps_parse_source() {
    use std::error::Error as _;

    let dir = tempdir().unwrap();
    let path = dir.path().join("broken.json");
    fs::write(&path, "[container\n").unwrap();
    let error = Config::load(&path).unwrap_err();
    assert!(matches!(&error, ConfigError::Context { .. }));
    assert!(error.to_string().contains("failed to parse JSON config"));
    assert!(error.source().is_some());
}

#[test]
fn invalid_name_keeps_validation_message() {
    let (_dir, mut config) = test_config();
    config.container.name = "bad/name".to_owned();
    let error = config.validate().unwrap_err();
    assert!(matches!(&error, ConfigError::Invalid(_)));
    assert!(
        error
            .to_string()
            .contains("container name may contain only")
    );
}

#[test]
fn config_can_be_validated_through_trait() {
    let (_dir, mut config) = test_config();
    Validate::validate(&mut config).unwrap();
}

#[test]
fn rejects_removed_workdir_setting() {
    let source =
        r#"[{"runtime": {"workdir": "/tmp"}, "container": {"name": "test", "rootfs": "/tmp"}}]"#;
    assert!(serde_json::from_str::<Vec<Config>>(source).is_err());
}

#[test]
fn loads_missing_directory_for_install() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("config.json");
    fs::write(
        &path,
        r#"[{"runtime": {}, "container": {"name": "test", "rootfs": "rootfs"}}]"#,
    )
    .unwrap();

    let config = Config::load_for_install(&path).unwrap();
    assert_eq!(config.container.rootfs, Some(dir.path().join("rootfs")));
    assert!(Config::load(&path).is_err());
}

#[test]
fn loads_missing_image_for_install() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("config.json");
    fs::write(
        &path,
        r#"[{"runtime": {}, "container": {"name": "test", "rootfs_image": "rootfs.img"}}]"#,
    )
    .unwrap();

    let config = Config::load_for_install(&path).unwrap();
    assert_eq!(
        config.container.rootfs_image,
        Some(dir.path().join("rootfs.img"))
    );
    assert!(Config::load(&path).is_err());
}

#[test]
fn install_target_rejects_parent_traversal() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("config.json");
    fs::write(
        &path,
        r#"[{"runtime": {}, "container": {"name": "test", "rootfs": "../rootfs"}}]"#,
    )
    .unwrap();

    assert!(Config::load_for_install(&path).is_err());
}

#[test]
fn rejects_parent_bind_target() {
    assert!(!safe_container_path(Path::new("/opt/../etc")));
}

#[test]
fn rejects_old_root_bind_targets() {
    assert!(!safe_container_path(Path::new("/.old_root")));
    assert!(!safe_container_path(Path::new("/.old_root/etc")));
    assert!(safe_container_path(Path::new("/.old_rootfs")));
}

#[test]
fn persists_stable_uuid_when_missing() {
    let dir = tempdir().unwrap();
    fs::create_dir_all(dir.path().join("rootfs/sbin")).unwrap();
    fs::write(dir.path().join("rootfs/sbin/init"), "").unwrap();
    let path = dir.path().join("config.json");
    fs::write(
        &path,
        r#"[{"runtime": {}, "container": {"name": "test", "rootfs": "rootfs"}}]"#,
    )
    .unwrap();

    let first = Config::load_persistent(&path).unwrap();
    let second = Config::load_persistent(&path).unwrap();
    assert_eq!(first.container.uuid, second.container.uuid);
    assert!(first.container.uuid.is_some());
    assert!(!fs::read_to_string(path).unwrap().contains(".tmp"));
}

#[test]
fn persistent_load_preserves_permissions() {
    let dir = tempdir().unwrap();
    fs::create_dir_all(dir.path().join("rootfs/sbin")).unwrap();
    fs::write(dir.path().join("rootfs/sbin/init"), "").unwrap();
    let path = dir.path().join("config.json");
    fs::write(
        &path,
        r#"[{"runtime": {}, "container": {"name": "test", "rootfs": "rootfs"}}]"#,
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();

    Config::load_persistent(&path).unwrap();

    assert_eq!(
        fs::metadata(path).unwrap().permissions().mode() & 0o777,
        0o640
    );
}

#[test]
fn persistent_load_preserves_config_symlink() {
    let dir = tempdir().unwrap();
    fs::create_dir_all(dir.path().join("rootfs/sbin")).unwrap();
    fs::write(dir.path().join("rootfs/sbin/init"), "").unwrap();
    let target = dir.path().join("config.target.json");
    fs::write(
        &target,
        r#"[{"runtime": {}, "container": {"name": "test", "rootfs": "rootfs"}}]"#,
    )
    .unwrap();
    let path = dir.path().join("config.json");
    std::os::unix::fs::symlink(&target, &path).unwrap();

    Config::load_persistent(&path).unwrap();

    assert!(fs::symlink_metadata(path).unwrap().file_type().is_symlink());
    assert!(fs::read_to_string(target).unwrap().contains("uuid"));
}

#[test]
fn concurrent_persistent_loads_share_uuid() {
    let dir = tempdir().unwrap();
    fs::create_dir_all(dir.path().join("rootfs/sbin")).unwrap();
    fs::write(dir.path().join("rootfs/sbin/init"), "").unwrap();
    let path = Arc::new(dir.path().join("config.json"));
    fs::write(
        path.as_ref(),
        r#"[{"runtime": {}, "container": {"name": "test", "rootfs": "rootfs"}}]"#,
    )
    .unwrap();
    let loads = (0..2)
        .map(|_| {
            let path = Arc::clone(&path);
            std::thread::spawn(move || Config::load_persistent(&path).unwrap().container.uuid)
        })
        .collect::<Vec<_>>();
    let uuids = loads
        .into_iter()
        .map(|load| load.join().unwrap())
        .collect::<Vec<_>>();

    assert_eq!(uuids[0], uuids[1]);
    assert!(uuids[0].is_some());
}

#[test]
fn parses_environment_file_syntax() {
    let environment =
        parse_environment("# comment\nexport LANG='C.UTF-8'\nEMPTY=\nVALUE=a=b\n").unwrap();
    assert_eq!(environment.get("LANG").map(String::as_str), Some("C.UTF-8"));
    assert_eq!(environment.get("EMPTY").map(String::as_str), Some(""));
    assert_eq!(environment.get("VALUE").map(String::as_str), Some("a=b"));
    assert!(parse_environment("INVALID\n").is_err());
}

#[test]
fn preserves_environment_file_values() {
    let environment = parse_environment(concat!(
        "  # comment\r\n\r\n",
        "  export   LANG='C.UTF-8'  \r\n",
        "EMPTY=\nDOUBLE=\" hello = 世界 \"\n",
        "LITERAL=$HOME\\n # literal\n",
        "UNMATCHED='value\nSPACE=  value  \n",
        "DUP=first\nDUP=last\nexport=value\n",
        "QUOTED_EMPTY=''\nSINGLE_QUOTE='\nFINAL=a=b=c",
    ))
    .unwrap();
    for (key, value) in [
        ("LANG", "C.UTF-8"),
        ("EMPTY", ""),
        ("DOUBLE", " hello = 世界 "),
        ("LITERAL", "$HOME\\n # literal"),
        ("UNMATCHED", "'value"),
        ("SPACE", "  value"),
        ("DUP", "last"),
        ("export", "value"),
        ("QUOTED_EMPTY", ""),
        ("SINGLE_QUOTE", "'"),
        ("FINAL", "a=b=c"),
    ] {
        assert_eq!(environment[key], value, "{key}");
    }
}

#[test]
fn rejects_invalid_environment_entries_with_line_numbers() {
    for (line, message) in [
        ("MISSING", "line 3 has no '='"),
        ("=value", "invalid key on line 3"),
        ("1KEY=value", "invalid key on line 3"),
        ("KEY =value", "invalid key on line 3"),
        ("export\tKEY=value", "invalid key on line 3"),
        ("KÉY=value", "invalid key on line 3"),
        ("KEY=val\0ue", "NUL byte on line 3"),
        ("KEY='\0'", "NUL byte on line 3"),
    ] {
        let error = parse_environment(&format!("# comment\n\n{line}")).unwrap_err();
        assert_eq!(error.to_string(), message);
    }
}

#[test]
fn loads_environment_file_before_inline_overrides() {
    let dir = tempdir().unwrap();
    fs::create_dir_all(dir.path().join("rootfs/sbin")).unwrap();
    fs::write(dir.path().join("rootfs/sbin/init"), "").unwrap();
    fs::write(
        dir.path().join("container.env"),
        "LANG=en_US.UTF-8\nFILE_ONLY=yes\n",
    )
    .unwrap();
    let path = dir.path().join("config.json");
    fs::write(
        &path,
        r#"[{"runtime": {}, "container": {"name": "test", "rootfs": "rootfs", "environment_file": "container.env", "environment": {"LANG": "C.UTF-8"}}}]"#,
    )
    .unwrap();

    let config = Config::load_persistent(&path).unwrap();
    assert_eq!(config.container.environment["LANG"], "C.UTF-8");
    assert_eq!(config.container.environment["FILE_ONLY"], "yes");
    let persisted = fs::read_to_string(path).unwrap();
    assert!(persisted.contains("environment_file"));
    assert!(!persisted.contains("FILE_ONLY"));
}

#[test]
fn rejects_dot_container_names() {
    assert!(!valid_name("."));
    assert!(!valid_name(".."));
    assert!(valid_name("debian.12"));
    assert!(valid_name("a..b"));
}

#[test]
fn rejects_conflicting_ports_within_protocol() {
    let (_directory, mut config) = test_config();
    config.container.network_options.ports = vec![
        PortForward {
            host: 8080,
            container: 80,
            protocol: Protocol::Tcp,
        },
        PortForward {
            host: 8080,
            container: 81,
            protocol: Protocol::Tcp,
        },
    ];
    assert!(config.validate().is_err());

    config.container.network_options.ports[1].protocol = Protocol::Udp;
    assert!(config.validate().is_ok());
}

#[test]
fn dhcp_requires_an_existing_bridge_name() {
    let (_directory, mut config) = test_config();
    config.container.network = NetworkMode::Dhcp;
    config.container.network_options.gateway_bridge.clear();
    assert!(config.validate().is_err());

    config.container.network_options.gateway_bridge = "br0".to_owned();
    assert!(config.validate().is_ok());
}

#[test]
fn validates_resource_limit_ranges() {
    let (_directory, mut config) = test_config();
    config.container.resources.memory_bytes = Some(4 * 1024 * 1024 - 1);
    assert!(config.validate().is_err());

    let (_directory, mut config) = test_config();
    config.container.resources.cpu_quota = Some(1_000);
    assert!(config.validate().is_err());

    let (_directory, mut config) = test_config();
    config.container.resources.cpu_quota = Some(999);
    config.container.resources.cpu_period = Some(100_000);
    assert!(config.validate().is_err());

    let (_directory, mut config) = test_config();
    config.container.resources.pids = Some(0);
    assert!(config.validate().is_err());

    let (_directory, mut config) = test_config();
    config.container.resources.memory_bytes = Some(4 * 1024 * 1024);
    config.container.resources.cpu_quota = Some(1_000);
    config.container.resources.cpu_period = Some(100_000);
    config.container.resources.pids = Some(4_194_304);
    assert!(config.validate().is_ok());
}

fn test_config() -> (tempfile::TempDir, Config) {
    let dir = tempdir().unwrap();
    fs::create_dir_all(dir.path().join("rootfs/sbin")).unwrap();
    fs::write(dir.path().join("rootfs/sbin/init"), "").unwrap();
    let path = dir.path().join("config.json");
    fs::write(
        &path,
        r#"[{"runtime": {}, "container": {"name": "test", "rootfs": "rootfs"}}]"#,
    )
    .unwrap();
    let config = Config::load(&path).unwrap();
    (dir, config)
}

#[test]
fn binfmt_is_optional_strict_and_normalizes_arch_aliases() {
    let (_dir, config) = test_config();
    assert!(config.container.binfmt.is_none());
    let mut value = serde_json::to_value(config).unwrap();
    for (alias, arch) in [
        ("arm64", "aarch64"),
        ("armhf", "arm"),
        ("amd64", "x86_64"),
        ("x86", "i386"),
        ("loong64", "loongarch64"),
    ] {
        value["container"]["binfmt"] = serde_json::json!({"arch": alias, "interpreter": "/qemu"});
        let config: Config = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(
            serde_json::to_value(config).unwrap()["container"]["binfmt"]["arch"],
            arch
        );
    }
    for binfmt in [
        serde_json::json!({"arch": "unknown", "interpreter": "/qemu"}),
        serde_json::json!({"arch": "aarch64", "interpreter": 42}),
        serde_json::json!({"interpreter": "/qemu"}),
        serde_json::json!({"arch": "aarch64", "interpreter": "/qemu", "flags": "F"}),
    ] {
        value["container"]["binfmt"] = binfmt;
        assert!(serde_json::from_value::<Config>(value.clone()).is_err());
    }
}

#[test]
fn binfmt_without_interpreter_has_no_external_path() {
    let (dir, config) = test_config();
    let arch = if BinfmtArch::Aarch64.is_native() {
        "amd64"
    } else {
        "arm64"
    };
    let mut value = serde_json::to_value(config).unwrap();
    let path = dir.path().join("config.json");
    for binfmt in [
        serde_json::json!({"arch": arch}),
        serde_json::json!({"arch": arch, "interpreter": null}),
    ] {
        value["container"]["binfmt"] = binfmt;
        fs::write(&path, serde_json::to_vec(&[&value]).unwrap()).unwrap();
        let config = Config::load(&path).unwrap();
        assert!(config.external_paths().is_empty());
        let serialized = serde_json::to_value(config).unwrap();
        assert!(
            serialized["container"]["binfmt"]
                .get("interpreter")
                .is_none()
        );
    }
}

#[test]
fn binfmt_resolves_host_interpreter_and_validates_paths_and_permissions() {
    let (dir, mut config) = test_config();
    let interpreter = dir.path().join("qemu-static");
    fs::write(&interpreter, b"test interpreter").unwrap();
    fs::set_permissions(&interpreter, fs::Permissions::from_mode(0o755)).unwrap();
    let arch = if BinfmtArch::Aarch64.is_native() {
        BinfmtArch::X86_64
    } else {
        BinfmtArch::Aarch64
    };
    config.container.binfmt = Some(BinfmtConfig {
        arch,
        interpreter: Some("qemu-static".into()),
    });
    let path = dir.path().join("config.json");
    fs::write(&path, serde_json::to_vec(&vec![config]).unwrap()).unwrap();
    let mut config = Config::load(&path).unwrap();
    assert_eq!(config.external_paths()[0].key, "binfmt.interpreter");
    let binfmt = config.container.binfmt.as_mut().unwrap();
    assert_eq!(
        binfmt.interpreter,
        Some(interpreter.canonicalize().unwrap())
    );
    fs::set_permissions(&interpreter, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(
        binfmt
            .validate()
            .unwrap_err()
            .to_string()
            .contains("executable")
    );
    for path in [
        "relative",
        "/bad:path",
        "/bad\npath",
        "/bad\0path",
        "/bad\\path",
    ] {
        binfmt.interpreter = Some(path.into());
        assert!(
            binfmt
                .validate()
                .unwrap_err()
                .to_string()
                .contains("absolute host path")
        );
    }
    binfmt.interpreter = Some(dir.path().into());
    assert!(
        binfmt
            .validate()
            .unwrap_err()
            .to_string()
            .contains("regular file")
    );
    binfmt.interpreter = Some(dir.path().join("missing"));
    assert!(binfmt.validate().is_err());
    binfmt.interpreter = None;
    binfmt.arch = serde_json::from_value(std::env::consts::ARCH.into()).unwrap();
    assert!(
        binfmt
            .validate()
            .unwrap_err()
            .to_string()
            .contains("differ from")
    );
}

#[test]
fn isolation_defaults_and_strict_values_round_trip() {
    let (_, config) = test_config();
    assert_eq!(config.container.isolation, IsolationMode::Isolated);
    let modes = [
        ("isolated", IsolationMode::Isolated),
        #[cfg(feature = "servicectl")]
        ("shared-pid-ipc", IsolationMode::SharedPidIpc),
    ];
    for (name, expected) in modes {
        let mut value = serde_json::to_value(&config).unwrap();
        value["container"]["isolation"] = name.into();
        let parsed: Config = serde_json::from_value(value).unwrap();
        assert_eq!(parsed.container.isolation, expected);
        assert_eq!(parsed.container.isolation.to_string(), name);
        assert_eq!(
            serde_json::to_value(parsed).unwrap()["container"]["isolation"],
            name
        );
    }
    let mut value = serde_json::to_value(config).unwrap();
    value["container"]["isolation"] = "auto".into();
    assert!(serde_json::from_value::<Config>(value).is_err());
}

#[cfg(not(feature = "servicectl"))]
#[test]
fn shared_isolation_requires_servicectl_feature() {
    let (_, config) = test_config();
    let mut value = serde_json::to_value(config).unwrap();
    value["container"]["isolation"] = "shared-pid-ipc".into();
    let error = serde_json::from_value::<Config>(value).unwrap_err();
    assert!(error.to_string().contains("shared-pid-ipc"));
}

#[test]
#[cfg(feature = "servicectl")]
fn shared_mode_needs_no_rootfs_init_unless_explicitly_configured() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("config.json");
    fs::create_dir(dir.path().join("rootfs")).unwrap();
    let mut document = serde_json::json!([{
        "runtime": {},
        "container": {"name": "shared", "rootfs": "rootfs", "isolation": "shared-pid-ipc"}
    }]);
    fs::write(&path, document.to_string()).unwrap();
    let config = Config::load_persistent(&path).unwrap();
    let serialized = serde_json::to_value(config).unwrap();
    assert!(serialized["container"].get("init").is_none());
    let mut restored: Config = serde_json::from_value(serialized).unwrap();
    restored.validate().unwrap();
    restored.container.isolation = IsolationMode::Isolated;
    assert!(restored.validate().is_err());

    for invalid in [
        serde_json::Value::Null,
        "".into(),
        "relative".into(),
        "/missing".into(),
    ] {
        document[0]["container"]["init"] = invalid;
        fs::write(&path, document.to_string()).unwrap();
        assert!(Config::load(&path).is_err());
    }
    fs::write(dir.path().join("rootfs/services"), "").unwrap();
    document[0]["container"]["init"] = "/services".into();
    fs::write(&path, document.to_string()).unwrap();
    assert!(Config::load(&path).is_ok());
}

#[test]
fn loading_shared_isolation_matches_compiled_feature_without_rewriting_config() {
    let (dir, config) = test_config();
    let mut value = serde_json::to_value(config).unwrap();
    value["container"]["isolation"] = "shared-pid-ipc".into();
    let source = serde_json::to_vec(&vec![value]).unwrap();
    let path = dir.path().join("config.json");
    fs::write(&path, &source).unwrap();

    let result = Config::load(&path);
    #[cfg(feature = "servicectl")]
    assert_eq!(
        result.unwrap().container.isolation,
        IsolationMode::SharedPidIpc
    );
    #[cfg(not(feature = "servicectl"))]
    assert!(result.unwrap_err().to_string().contains("shared-pid-ipc"));
    assert_eq!(fs::read(path).unwrap(), source);
}
