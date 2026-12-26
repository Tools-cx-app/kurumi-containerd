// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use super::*;

#[test]
fn failed_first_open_leaves_an_empty_registry_ready_for_handoff_and_retry() {
    let config: kurumi_containerd_config::Config = serde_json::from_value(serde_json::json!({
        "runtime": {}, "container": {"name": "demo", "rootfs": "/rootfs"}
    }))
    .unwrap();
    let mut registry = RuntimeRegistry::default();
    let failed =
        registry.open_with_owner(config.clone(), || host::process::ProcessHandle::open(-1));
    assert!(failed.is_err());

    let layout = registry.handoff(|_| panic!("failed open published a descriptor"));
    let pid = kurumi_containerd_abi::process::current_pid();
    let mut restored =
        RuntimeRegistry::inherit(&layout, pid, |_| panic!("unexpected slot")).unwrap();
    let runtime = restored.open(config.clone()).unwrap();
    let _lock = runtime.store.lock().unwrap();
    assert!(
        restored
            .open(config)
            .unwrap()
            .store
            .try_lock()
            .unwrap()
            .is_none()
    );
}

#[test]
fn registry_rewraps_even_idle_stores_without_requesting_shutdown() {
    use kurumi_containerd_abi::process::{current_pid, pipe, write};
    use kurumi_containerd_abi::terminal::{PollEvents, poll};

    let pid = current_pid();
    let (shutdown, writer) = pipe().unwrap();
    let owner = RuntimeOwner {
        process: host::process::ProcessHandle::open(pid).unwrap(),
        shutdown,
    };
    let original = RuntimeRegistry {
        stores: BTreeMap::from([
            ("idle".into(), StateStore::new().unwrap()),
            ("archive".into(), StateStore::new().unwrap()),
        ]),
        owner: Some((Arc::new(owner), writer)),
        network: Some(host::network::NetworkState::new().unwrap()),
        #[cfg(target_os = "android")]
        selinux: Some(host::android::SelinuxState::new().unwrap()),
    };
    let _lock = original.stores["archive"].lock().unwrap();
    let mut fds = BTreeMap::new();
    let layout = original.handoff(|fd| {
        fds.insert(fd.as_raw_fd(), fd.try_clone_to_owned().unwrap());
        fd.as_raw_fd()
    });
    let restored =
        RuntimeRegistry::inherit(&layout, pid, |fd| Ok(fds.remove(&fd).unwrap())).unwrap();
    assert!(fds.is_empty());
    assert_eq!(restored.stores.len(), 2);
    assert!(restored.stores["archive"].try_lock().unwrap().is_none());
    assert!(restored.stores["idle"].try_lock().unwrap().is_some());
    let monitor = &original.owner.as_ref().unwrap().0;
    let pending = || poll([(monitor.shutdown.as_fd(), PollEvents::READABLE)], 0).unwrap()[0];
    assert!(pending().is_empty());
    let (_, writer) = restored.owner.unwrap();
    write(&writer, b"S").unwrap();
    assert!(pending().contains(PollEvents::READABLE));
}
