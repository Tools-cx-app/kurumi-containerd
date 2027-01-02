// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::fs;
use std::path::{Path, PathBuf};

use kurumidroid_config::IsolationMode;
use kurumidroid_runtime::{ContainerState, InitSystem};
use uuid::Uuid;

use super::*;

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("kurumidroid-bridge-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sample_state(name: &str, rootfs: PathBuf) -> ContainerState {
    ContainerState {
        name: name.to_owned(),
        init_pid: 14_682,
        monitor_pid: 14_680,
        rootfs,
        uuid: Uuid::new_v4(),
        host_boot_id: "boot-id".to_owned(),
        init_start_time: 100,
        pid_namespace_inode: None,
        started_at_unix: 1_700_000_000,
        monitor_start_time: 99,
        init_system: InitSystem::default(),
        generation: 1,
        isolation: IsolationMode::Isolated,
        worker_pid: None,
        worker_start_time: None,
        mount_namespace_inode: None,
        cgroup_path: None,
    }
}

#[test]
fn select_bridge_location_finds_legacy_registry_from_running_rootfs_ancestor() {
    let dir = TestDir::new();
    let app_home = dir.path().join("app-data");
    fs::create_dir_all(&app_home).unwrap();

    let termux_home = dir.path().join("termux-home");
    let legacy_dir = termux_home.join(".kurumi-containerd");
    fs::create_dir_all(&legacy_dir).unwrap();
    let legacy_config = legacy_dir.join("config.json");
    fs::write(
        &legacy_config,
        r#"{"containers":[{"runtime":{},"container":{"name":"arch","rootfs":"arch.rootfs"}}]}"#,
    )
    .unwrap();

    let running = [sample_state("arch", legacy_dir.join("arch.rootfs"))];
    let (home, registry_path) = select_bridge_location(&app_home, true, None, true, &running);
    assert_eq!(home, termux_home);
    assert_eq!(registry_path, legacy_config);
}

#[test]
fn select_bridge_location_keeps_app_home_when_daemon_was_not_running() {
    let dir = TestDir::new();
    let app_home = dir.path().join("app-data");
    let other_home = dir.path().join("other");
    let legacy_dir = other_home.join(".kurumi-containerd");
    fs::create_dir_all(&legacy_dir).unwrap();
    fs::write(
        legacy_dir.join("config.json"),
        r#"{"containers":[{"runtime":{},"container":{"name":"arch","rootfs":"arch.rootfs"}}]}"#,
    )
    .unwrap();

    let running = [sample_state("arch", legacy_dir.join("arch.rootfs"))];
    let (home, registry_path) = select_bridge_location(&app_home, false, None, false, &running);
    assert_eq!(home, app_home);
    assert_eq!(registry_path, app_home.join(CURRENT_CONFIG_REL));
}

#[test]
fn list_configured_entries_tolerates_corrupt_registry_file() {
    let dir = TestDir::new();
    let home = dir.path().to_path_buf();
    let registry_path = home.join(LEGACY_CONFIG_REL);
    fs::create_dir_all(registry_path.parent().unwrap()).unwrap();
    fs::write(&registry_path, "{ not valid json").unwrap();

    let state = BridgeState {
        client: Client::new(dir.path(), false),
        home,
        registry_path,
        writer: Writer::new(),
        stats: Mutex::new(StatsCache::default()),
        terminals: Mutex::new(HashMap::new()),
        mutations: Mutex::new(HashSet::new()),
        tasks: Mutex::new(VecDeque::new()),
    };
    assert!(list_configured_entries(&state).is_empty());
}
