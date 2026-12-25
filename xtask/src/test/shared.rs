// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

//! Fixtures shared by the isolation checks and lifecycle benchmark.

use std::{
    fs,
    io::{Read, Write},
    os::unix::{fs::MetadataExt, net::UnixStream},
    path::{Path, PathBuf},
    process::{self, Command},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use kurumi_containerd_abi::process::effective_uid;
use serde::Deserialize;
use serde_json::{Value, json};
use uds::UnixStreamExt;

use super::{Cli, SOCKET, compile, output, write_registry};

pub(super) fn preflight(directory: &Path) -> Result<bool> {
    if effective_uid() != 0 {
        println!("SKIP: shared lifecycle requires root");
        return Ok(false);
    }
    if which::which("unshare").is_err() || which::which("mount").is_err() {
        println!("SKIP: mount/UTS capability probe requires util-linux unshare and mount");
        return Ok(false);
    }
    let probe = output(
        Command::new("unshare")
            .args([
                "--mount",
                "--uts",
                "--propagation",
                "private",
                "sh",
                "-ec",
                r#"mount -t tmpfs tmpfs "$1"; umount "$1""#,
                "sh",
            ])
            .arg(directory),
        30,
    )?;
    if !probe.status.success() {
        println!(
            "SKIP: mount/UTS namespace or mount privileges unavailable: {}",
            probe.stderr.trim()
        );
        return Ok(false);
    }
    Ok(true)
}

pub(super) fn writable_hierarchy() -> Result<bool> {
    let root = Path::new("/sys/fs/cgroup");
    if !root.join("cgroup.controllers").is_file() {
        println!("SKIP: shared PID/IPC needs cgroup v2");
        return Ok(false);
    }
    let probe = root.join(format!("kurumi-probe-{}", process::id()));
    if let Err(error) = fs::create_dir(&probe).and_then(|()| fs::remove_dir(&probe)) {
        println!("SKIP: shared PID/IPC needs a writable cgroup v2 subtree: {error}");
        return Ok(false);
    }
    let hierarchy = fs::metadata(root)?;
    if hierarchy.uid() != 0 || hierarchy.mode() & 0o022 != 0 {
        println!(
            "SKIP: shared lifecycle requires a root-owned cgroup hierarchy without group/world write permission"
        );
        return Ok(false);
    }
    Ok(true)
}

pub(super) fn build_init(directory: &Path) -> Result<bool> {
    if which::which("cc").is_err() {
        println!("SKIP: static mini supervisor requires a C compiler");
        return Ok(false);
    }
    compile(
        include_str!("fixtures/shared_isolation.c"),
        &directory.join("init"),
        &["-static", "-O2"],
    )?;
    Ok(true)
}

#[derive(Debug, Deserialize)]
pub(super) struct State {
    pub name: String,
    pub isolation: String,
    pub init_system: String,
    pub init_pid: i32,
    pub init_start_time: u64,
    pub monitor_pid: i32,
    pub monitor_start_time: u64,
    pub worker_pid: Option<i32>,
    pub cgroup_path: Option<String>,
}

pub(super) struct Container {
    pub cli: Cli,
    pub config: Value,
    pub root: PathBuf,
    pub group: PathBuf,
    pub name: String,
}

impl Container {
    pub fn new(binary: &Path, directory: &Path, suffix: &str) -> Result<Self> {
        let name = format!("shared-{}-{suffix}", process::id());
        let root = directory.join(suffix);
        fs::create_dir(&root)?;
        let init = directory.join("init");
        fs::copy(&init, root.join("supervisor"))?;
        super::install_login(&root, &init)?;
        let mut cli = Cli::new(binary, directory.join(format!("{suffix}-home")));
        cli.name = Some(name.clone());
        let config = json!({"name": name, "rootfs": root, "init": "/supervisor",
            "isolation": "shared-pid-ipc", "network": "host"});
        let group = Path::new("/sys/fs/cgroup/kurumi-containerd").join(&name);
        let container = Self {
            cli,
            config,
            root,
            group,
            name,
        };
        container.save()?;
        Ok(container)
    }

    pub fn save(&self) -> Result<()> {
        write_registry(&self.cli.home, &self.config, 3)
    }

    pub fn set_builtin(&mut self) -> Result<()> {
        self.config
            .as_object_mut()
            .context("invalid container fixture")?
            .remove("init");
        fs::remove_file(self.root.join("supervisor"))?;
        self.save()
    }

    pub fn set_default(&mut self) -> Result<()> {
        self.config
            .as_object_mut()
            .context("invalid container fixture")?
            .remove("isolation");
        self.save()
    }

    /// Inspect the running binary's wire response without starting a replacement daemon.
    pub fn state_record(&self) -> Result<Option<State>> {
        let mut stream = UnixStream::connect(SOCKET)?;
        ensure!(
            stream.initial_peer_credentials()?.euid() == 0,
            "expected a root daemon"
        );
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        let request =
            br#"{"request":{"config":null,"operation":{"operation":"list"}},"attach_stdio":false}"#;
        stream.write_all(&u32::try_from(request.len())?.to_be_bytes())?;
        stream.write_all(request)?;
        let mut length = [0; 4];
        stream.read_exact(&mut length)?;
        let length = u32::from_be_bytes(length);
        ensure!(length <= 4 * 1024 * 1024, "oversized daemon frame");
        let mut bytes = vec![0; usize::try_from(length)?];
        stream.read_exact(&mut bytes)?;
        let mut response: Value = serde_json::from_slice(&bytes)?;
        ensure!(response["result"] == "containers", "{response}");
        let states: Vec<State> = serde_json::from_value(response["value"].take())?;
        Ok(states.into_iter().find(|state| state.name == self.name))
    }

    pub fn state(&self) -> Result<State> {
        self.state_record()?
            .with_context(|| format!("missing running state for {}", self.name))
    }

    pub fn close(&self) -> Result<()> {
        let result = self.cli.output(&["stop"])?;
        ensure!(
            !self.group.try_exists()?,
            "cleanup failed for {}: {}",
            self.name,
            result.text()
        );
        Ok(())
    }
}
