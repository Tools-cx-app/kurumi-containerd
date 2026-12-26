// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

//! Host integration commands. These run the supplied binaries outside the Rust test harness.

use std::{
    fs,
    num::NonZeroUsize,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use kurumi_containerd_abi::{
    fs::{MountFlags, mount},
    process::{NamespaceFlags, effective_uid, unshare},
};
use procfs::{
    ProcError,
    process::{Process, Stat},
};
use serde_json::{Value, json};

use self::cli::{ChildGuard, Cli, output};

mod binfmt;
mod cli;
mod config_pointer;
mod container_lifecycle;
mod daemon;
mod host;
mod p1_runtime;
mod shared;
mod shared_isolation;
mod shared_pid_ipc_bench;

const SOCKET_DIR: &str = "/var/kurumi";
const SOCKET: &str = const_format::concatcp!(SOCKET_DIR, "/socket.sock");

#[derive(Subcommand)]
pub enum Suite {
    /// Check daemon startup, transport, logs, reload and migration (root).
    Daemon { binary: PathBuf },
    /// Upgrade between two different, protocol-compatible builds (root).
    DaemonLiveReload {
        original: PathBuf,
        replacement: PathBuf,
    },
    /// Verify CLI configuration lookup and container selection.
    #[command(alias = "config_pointer")]
    ConfigPointer { binary: PathBuf },
    /// Check descriptor execution with an execve interposer.
    #[command(alias = "exec_interposition")]
    ExecInterposition,
    /// Exercise credentials, console, PTY draining and cgroup limits (root).
    #[command(alias = "p1_runtime")]
    P1Runtime { binary: PathBuf },
    /// Run the host crate's live membership test in a delegated cgroup (root).
    #[command(alias = "cgroup_membership")]
    CgroupMembership { host_test_binary: PathBuf },
    /// Test foreign binaries and interpreter rule ownership (root).
    Binfmt(binfmt::Args),
    /// Install an LXC rootfs and exercise its init system (root).
    #[command(alias = "container_lifecycle")]
    ContainerLifecycle {
        binary: PathBuf,
        rootfs: PathBuf,
        #[arg(value_enum)]
        init: container_lifecycle::Init,
    },
    /// Check shared PID/IPC isolation and process cleanup (root).
    #[command(alias = "shared_isolation")]
    SharedIsolation {
        binary: PathBuf,
        /// Probe the reboot filter with invalid magic in a disposable VM.
        #[arg(long)]
        vm_reboot_filter_probe: bool,
    },
    /// Compare isolated and shared lifecycle latencies (root).
    #[command(alias = "shared_pid_ipc_bench")]
    SharedPidIpcBench {
        binary: PathBuf,
        #[arg(long, default_value = "20")]
        iterations: NonZeroUsize,
    },
}

impl Suite {
    pub fn run(self) -> Result<()> {
        match self {
            Self::ConfigPointer { binary } => config_pointer::run(&resolve(&binary)?),
            Self::ExecInterposition => host::exec_interposition(),
            Self::SharedIsolation {
                binary,
                vm_reboot_filter_probe,
            } => shared_isolation::run(&resolve(&binary)?, vm_reboot_filter_probe),
            Self::SharedPidIpcBench { binary, iterations } => {
                shared_pid_ipc_bench::run(&resolve(&binary)?, iterations.get())
            }
            Self::Daemon { binary } => daemon::run(&resolve(&binary)?),
            Self::DaemonLiveReload {
                original,
                replacement,
            } => daemon::live_reload::run(&resolve(&original)?, &resolve(&replacement)?),
            Self::Binfmt(args) => daemon::isolated(|| binfmt::run(args)),
            Self::P1Runtime { binary } => daemon::isolated(|| p1_runtime::run(&resolve(&binary)?)),
            Self::CgroupMembership { host_test_binary } => {
                require_root()?;
                host::cgroup_membership(&resolve(&host_test_binary)?)
            }
            Self::ContainerLifecycle {
                binary,
                rootfs,
                init,
            } => daemon::isolated(|| {
                container_lifecycle::run(&resolve(&binary)?, &resolve(&rootfs)?, init)
            }),
        }
    }
}

fn resolve(path: &Path) -> Result<PathBuf> {
    path.canonicalize()
        .with_context(|| format!("resolve {}", path.display()))
}

fn require_root() -> Result<()> {
    ensure!(effective_uid() == 0, "requires root");
    Ok(())
}

/// Keep disposable registries and compiled guest programs private to the runner.
fn temporary(prefix: &str) -> Result<tempfile::TempDir> {
    Ok(tempfile::Builder::new()
        .prefix(prefix)
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()?)
}

/// Run before starting any threads or mounting test filesystems.
fn private_mounts() -> Result<()> {
    require_root()?;
    unshare(NamespaceFlags::MOUNT).context("create private mount namespace")?;
    mount(
        None,
        Path::new("/"),
        None,
        MountFlags::REC | MountFlags::PRIVATE,
        None,
    )?;
    Ok(())
}

fn wait_for<F>(description: &str, seconds: u64, mut ready: F) -> Result<()>
where
    F: FnMut() -> Result<bool>,
{
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while !ready()? {
        ensure!(
            Instant::now() < deadline,
            "timed out waiting for {description}"
        );
        thread::sleep(Duration::from_millis(25));
    }
    Ok(())
}

fn wait_file(path: &Path, seconds: u64) -> Result<()> {
    wait_for(&path.display().to_string(), seconds, || {
        Ok(path.try_exists()?)
    })
}

fn compile(source: &str, destination: &Path, flags: &[&str]) -> Result<()> {
    let path = destination.with_extension("c");
    fs::write(&path, source)?;
    crate::run(
        Command::new("cc")
            .args(flags)
            .arg(&path)
            .arg("-o")
            .arg(destination),
    )?;
    fs::remove_file(path)?;
    Ok(())
}

fn write_registry(home: &Path, container: &Value, stop_seconds: u32) -> Result<()> {
    let registry = home.join(".kurumi-containerd");
    fs::create_dir_all(&registry)?;
    let document = json!({"containers": [{
        "runtime": {"stop_timeout_seconds": stop_seconds}, "container": container
    }]});
    fs::write(registry.join("config.json"), serde_json::to_vec(&document)?)?;
    Ok(())
}

fn install_login(root: &Path, init: &Path) -> Result<()> {
    fs::copy(init, root.join("init"))?;
    fs::create_dir(root.join("etc"))?;
    fs::write(root.join("etc/passwd"), "root:x:0:0:root:/:/init\n")?;
    fs::write(root.join("etc/group"), "root:x:0:\n")?;
    Ok(())
}

fn stat(pid: i32) -> Result<Option<Stat>> {
    match Process::new(pid).and_then(|process| process.stat()) {
        Ok(stat) => Ok(Some(stat)),
        Err(ProcError::NotFound(_)) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn live(pid: i32) -> Result<bool> {
    Ok(stat(pid)?.is_some_and(|stat| stat.state != 'Z'))
}

fn shared_namespaces(pid: i32) -> Result<()> {
    for namespace in ["pid", "ipc"] {
        let host = Path::new("/proc/self/ns").join(namespace);
        let child = PathBuf::from(format!("/proc/{pid}/ns/{namespace}"));
        if host.try_exists()? {
            ensure!(
                fs::read_link(host)? == fs::read_link(child)?,
                "{namespace} namespace differs"
            );
        } else {
            ensure!(!child.try_exists()?, "unexpected {namespace} namespace");
            println!("PASS: {namespace} namespace interface absent");
        }
    }
    Ok(())
}

fn check_mounts(root: &Path) -> Result<()> {
    for mount in Process::myself()?.mountinfo()? {
        ensure!(
            !mount.mount_point.starts_with(root),
            "mount leaked into host: {}",
            mount.mount_point.display()
        );
    }
    Ok(())
}

fn field<T>(info: &str, label: &str) -> Result<T>
where
    T: std::str::FromStr,
    T::Err: std::error::Error + Send + Sync + 'static,
{
    let value = info
        .lines()
        .find_map(|line| line.strip_prefix(label))
        .with_context(|| format!("missing {label} in {info}"))?;
    Ok(value.trim().parse()?)
}
