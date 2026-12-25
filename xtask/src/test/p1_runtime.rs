// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{fs, os::unix::fs::symlink, path::Path, process};

use anyhow::{Result, ensure};
use serde_json::json;

use super::{Cli, check_mounts, compile, wait_file, write_registry};

fn prepare_systemd(root: &Path) -> Result<()> {
    fs::create_dir(root.join("sbin"))?;
    fs::create_dir_all(root.join("usr/lib/systemd"))?;
    fs::copy(root.join("init"), root.join("usr/lib/systemd/systemd"))?;
    symlink("/usr/lib/systemd/systemd", root.join("sbin/init"))?;
    // The mini init has no bus. Record the guest shutdown request before timeout escalation.
    fs::create_dir_all(root.join("usr/bin"))?;
    compile(
        include_str!("fixtures/systemctl.c"),
        &root.join("usr/bin/systemctl"),
        &["-static"],
    )
}

fn check_running(cli: &Cli, mode: &str, root: &Path, group: &Path) -> Result<()> {
    cli.run(&["start"])?;
    wait_file(&root.join("passed"), 5)?;
    if mode == "credentials" {
        cli.run(&["run", "/init", "exec-check"])?;
        ensure!(
            !root.join("run/credential-propagation/value").try_exists()?,
            "mount leaked to host"
        );
        check_mounts(root)?;
    }
    if mode == "cgroup" {
        for (file, expected) in [
            ("memory.max", "67108864"),
            ("pids.max", "32"),
            ("cpu.max", "10000 100000"),
        ] {
            let actual = fs::read_to_string(group.join(file))?;
            ensure!(
                actual.trim() == expected,
                "{file}: expected {expected}, got {actual}"
            );
        }
        cli.run(&["run", "/init", "exec-check"])?;
        fs::create_dir_all(group.join("nested/service"))?;
    }
    Ok(())
}

fn case(binary: &Path, directory: &Path, mode: &str) -> Result<()> {
    let root = directory.join(mode);
    fs::create_dir(&root)?;
    fs::copy(directory.join("init"), root.join("init"))?;
    let name = format!("p1-review-{}-{mode}", process::id());
    let mut container =
        json!({"name": name, "rootfs": root, "init": "/init", "environment": {"MODE": mode}});
    if mode == "credentials" {
        prepare_systemd(&root)?;
        container["init"] = json!("/sbin/init");
    }
    if mode == "cgroup" {
        container["resources"] = json!({
            "memory_bytes": 67_108_864,
            "pids": 32,
            "cpu_quota": 10_000,
            "cpu_period": 100_000
        });
    }
    let mut cli = Cli::new(binary, directory.join(format!("{mode}-home")));
    cli.timeout = 20;
    write_registry(&cli.home, &container, 1)?;
    let group = Path::new("/sys/fs/cgroup/kurumi-containerd").join(name);
    let result = check_running(&cli, mode, &root, &group);
    let stopped = cli.run(&["stop"]);
    result?;
    stopped?;
    if mode == "cgroup" {
        ensure!(!group.try_exists()?, "nested cgroups survived stop");
    }
    if mode == "credentials" {
        ensure!(
            root.join("shutdown-requested").exists(),
            "guest shutdown client was not invoked"
        );
    }
    Ok(())
}

pub(super) fn run(binary: &Path) -> Result<()> {
    let temp = super::temporary("kurumi-p1-")?;
    compile(
        include_str!("fixtures/p1_runtime.c"),
        &temp.path().join("init"),
        &["-static"],
    )?;
    let mut failures = Vec::new();
    for mode in ["credentials", "cgroup", "console", "output"] {
        if mode == "cgroup" {
            let available = fs::read_to_string("/sys/fs/cgroup/cgroup.controllers")?;
            if !["cpu", "memory", "pids"]
                .iter()
                .all(|name| available.split_whitespace().any(|entry| entry == *name))
            {
                println!("SKIP: cgroup: host does not expose cpu, memory and pids controllers");
                continue;
            }
        }
        match case(binary, temp.path(), mode) {
            Ok(()) => println!("PASS: {mode}"),
            Err(error) => {
                failures.push(mode);
                println!("FAIL: {mode}: {error:#}");
            }
        }
    }
    ensure!(failures.is_empty(), "failed regressions: {failures:?}");
    Ok(())
}
