// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    fs,
    path::{Path, PathBuf},
    process::{self, Command},
};

use anyhow::{Context, Result, ensure};
use serde_json::Value;

use super::{ChildGuard, compile, output};

/// An exact filter for a renamed test would otherwise report success with zero tests.
fn verify_filter(binary: &Path, args: &[&str]) -> Result<()> {
    let listing = output(Command::new(binary).args(args).arg("--list"), 20)?;
    listing.expect(0)?;
    let expected = format!("{}: test", args[1]);
    ensure!(
        listing.stdout.lines().any(|line| line == expected),
        "missing {expected} in {}",
        binary.display()
    );
    Ok(())
}

pub(super) fn cgroup_membership(binary: &Path) -> Result<()> {
    let args = [
        "--exact",
        "cgroup::tests::captures_live_execution_membership_on_delegated_host",
        "--ignored",
        "--test-threads=1",
    ];
    verify_filter(binary, &args)?;
    let root = Path::new("/sys/fs/cgroup");
    ensure!(
        root.join("cgroup.controllers").is_file(),
        "requires cgroup v2"
    );
    let parent = root.join("kurumi-containerd");
    fs::create_dir_all(&parent)?;
    let group = parent.join(format!("ci-membership-{}", process::id()));
    fs::create_dir(&group)?;
    // Only the child joins the leaf. The shell execs the harness with the same PID.
    let result = ChildGuard::spawn(
        Command::new("sh")
            .args(["-ec", r#"echo "$$" > "$1"; shift; exec "$@""#, "sh"])
            .arg(group.join("cgroup.procs"))
            .arg(binary)
            .args(args),
    )
    .and_then(|mut child| child.wait(30));
    fs::remove_dir(&group)?;
    ensure!(result?.success(), "live membership test failed");
    println!("PASS: live execution membership captured from a delegated cgroup");
    Ok(())
}

fn abi_test_binary() -> Result<PathBuf> {
    let messages = crate::capture(crate::cargo().args([
        "test",
        "-p",
        "kurumi-containerd-abi",
        "--lib",
        "--no-run",
        "--message-format=json",
    ]))?;
    for line in messages.lines() {
        let artifact: Value = serde_json::from_str(line)?;
        if artifact["reason"] == "compiler-artifact"
            && artifact["profile"]["test"] == true
            && artifact["target"]["name"] == "kurumi_containerd_abi"
        {
            return Ok(artifact["executable"]
                .as_str()
                .context("missing ABI test executable")?
                .into());
        }
    }
    anyhow::bail!("Cargo did not report an ABI test executable")
}

pub(super) fn exec_interposition() -> Result<()> {
    let binary = abi_test_binary()?;
    let args = [
        "--exact",
        "process::tests::closes_non_stdio_descriptors_on_exec",
    ];
    verify_filter(&binary, &args)?;
    let directory = super::temporary("kurumi-exec-interposition-")?;
    let library = directory.path().join("interposer.so");
    let probe = directory.path().join("probe");
    compile(
        include_str!("fixtures/exec_interposition.c"),
        &library,
        &["-shared", "-fPIC"],
    )?;
    compile(include_str!("fixtures/exec_probe.c"), &probe, &[])?;
    let status = Command::new(probe).env("LD_PRELOAD", &library).status()?;
    ensure!(
        status.code() == Some(99),
        "execve interposer was not loaded"
    );
    crate::run(
        Command::new(binary)
            .args(args)
            .env("LD_PRELOAD", library)
            .env("KURUMI_FD_EXEC_TEST", "1"),
    )?;
    println!("PASS: helper executes the shell without invoking the host execve interposer");
    Ok(())
}
