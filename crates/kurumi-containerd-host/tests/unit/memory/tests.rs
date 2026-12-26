// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::io::Read as _;
use std::sync::Barrier;

use super::*;

#[test]
fn concurrent_initializers_share_one_file_after_a_failed_attempt() {
    let slot = ArcSwapOption::empty();
    assert!(shared_files(&slot, || Err(io::Error::other("failed"))).is_err());
    let ready = Barrier::new(4);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let files = shared_files(&slot, || {
                    // Ensure every contender observes an empty slot before publication.
                    ready.wait();
                    MemoryFile::new("memory-init-test")
                })
                .unwrap();
                assert!(Arc::ptr_eq(&files, slot.load().as_ref().unwrap()));
            });
        }
    });
    shared_files(&slot, || panic!("already initialized")).unwrap();
}

#[test]
fn independent_descriptions_contend_until_lock_is_dropped() {
    let memory = MemoryFile::new("memory-lock-test").unwrap();
    let lock = memory.lock().unwrap();
    assert!(memory.try_lock().unwrap().is_none());
    drop(lock);
    let lock = memory.try_lock().unwrap().unwrap();
    assert!(memory.try_lock().unwrap().is_none());
    drop(lock);
    assert!(memory.try_lock().unwrap().is_some());
}

#[test]
fn updates_initialize_defaults_and_truncate_shorter_replacements() {
    let memory = MemoryFile::new("memory-update-test").unwrap();
    memory
        .update::<Vec<String>, _>(|values| {
            assert_eq!(*values, Vec::<String>::new());
            values.push("long original value".into());
            Ok(())
        })
        .unwrap();
    let previous = memory
        .update::<Vec<String>, _>(|values| Ok(values.pop().unwrap()))
        .unwrap();
    assert_eq!(previous, "long original value");
    let mut contents = String::new();
    memory
        .lock()
        .unwrap()
        .read_to_string(&mut contents)
        .unwrap();
    assert_eq!(contents, "[]");
    memory
        .update::<Vec<String>, _>(|values| {
            assert_eq!(*values, Vec::<String>::new());
            Ok(())
        })
        .unwrap();
}

#[test]
fn failed_updates_preserve_the_last_committed_value() {
    let memory = MemoryFile::new("memory-rollback-test").unwrap();
    memory
        .update::<u64, _>(|value| {
            *value = 42;
            Ok(())
        })
        .unwrap();
    let error = memory
        .update::<u64, ()>(|value| {
            *value = 99;
            kurumi_containerd_error::bail!("operation failed")
        })
        .unwrap_err();
    assert_eq!(error.to_string(), "operation failed");
    assert_eq!(memory.update::<u64, _>(|value| Ok(*value)).unwrap(), 42);
    assert!(memory.try_lock().unwrap().is_some());
}

#[test]
fn malformed_state_is_not_replaced_with_a_default() {
    let memory = MemoryFile::new("memory-invalid-test").unwrap();
    memory.lock().unwrap().write_all(b"broken JSON").unwrap();
    let error = memory
        .update::<u64, ()>(|_| panic!("must not run on malformed state"))
        .unwrap_err();
    assert!(matches!(
        error,
        kurumi_containerd_error::RuntimeError::Json(_)
    ));
    let mut contents = String::new();
    memory
        .lock()
        .unwrap()
        .read_to_string(&mut contents)
        .unwrap();
    assert_eq!(contents, "broken JSON");
}

#[test]
fn concurrent_updates_do_not_lose_commits() {
    let memory = MemoryFile::new("memory-concurrent-test").unwrap();
    let barrier = Barrier::new(4);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                barrier.wait();
                for _ in 0..32 {
                    memory
                        .update::<u64, _>(|value| {
                            *value += 1;
                            Ok(())
                        })
                        .unwrap();
                }
            });
        }
    });
    assert_eq!(memory.update::<u64, _>(|value| Ok(*value)).unwrap(), 128);
}
