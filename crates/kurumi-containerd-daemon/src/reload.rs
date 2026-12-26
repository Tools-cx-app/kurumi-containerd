// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

//! Live daemon replacement. The single dispatch thread is the serialization point.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::os::unix::net::{UnixDatagram, UnixStream};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use kurumi_containerd_abi::fs::{OpenAt, check_memory_file, open_at, sealed_memory_file};
use kurumi_containerd_abi::process::inherit::{Access, access, exec_image, take_inherited};
use kurumi_containerd_abi::process::{
    ForkResult, WaitStatus, current_pid, effective_uid, fork, parent_pid, waitpid,
};
use kurumi_containerd_abi::signal::{Signal, SignalMask, kill};
use kurumi_containerd_abi::terminal::{UnixSocketKind, unix_socket_kind};
use kurumi_containerd_error::{ErrorContext as _, Result, bail, ensure};
use kurumi_containerd_host::logs::{set_console_channel, validate_socket_directory};
use kurumi_containerd_host::process::{parent_pid as process_parent, process_start_time};
use kurumi_containerd_runtime::{RuntimeRegistry, handoff};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uds::UnixStreamExt;

#[cfg(target_os = "android")]
use super::check_binder;
use super::{
    Role, SHUTDOWN, STOPPING, Server, Service, Worker, Workers, event_loop, initialize,
    remove_endpoint,
};
use crate::{MAX_FRAME, Response, read_frame, transport, write_frame};

const NAME: &str = "kurumi-handoff";
const MAX_FILES: usize = 16_384;
const PREFLIGHT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonStatus {
    pub pid: i32,
    pub start_time: u64,
    pub build: String,
    pub upgrades: u64,
}

// Exact equality is intentional: even after N upgrades, monitors and frontends
// from the first image may still read and write these protocols.
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Protocol {
    format: String,
    version: u32,
    platform: String,
    state: u32,
    host: u32,
    frontend: u32,
    servicectl: bool,
}

impl Protocol {
    fn current() -> Self {
        Self {
            format: NAME.into(),
            version: 1,
            platform: format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS),
            state: handoff::STATE_PROTOCOL,
            host: 1,
            frontend: 1,
            servicectl: handoff::SERVICECTL,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Child {
    role: Role,
    pid: i32,
    control: RawFd,
}

// Typed fields are the slot table: each field names exactly one owned FD.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    protocol: Protocol,
    source: DaemonStatus,
    target: String,
    installation: PathBuf,
    sequence: u64,
    verbose: bool,
    old_image: RawFd,
    lock: RawFd,
    listener: RawFd,
    diagnostics: RawFd,
    client_log: RawFd,
    console: RawFd,
    request: RawFd,
    client_pid: u32,
    children: Vec<Child>,
    registry: handoff::RegistryFiles,
}

fn build_id(file: &File) -> Result<String> {
    let mut digest = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    let mut offset = 0;
    loop {
        let count = file.read_at(&mut buffer, offset)?;
        if count == 0 {
            return Ok(hex::encode(digest.finalize()));
        }
        digest.update(&buffer[..count]);
        offset += u64::try_from(count)?;
    }
}

pub(crate) fn running_build() -> Result<String> {
    build_id(&File::open("/proc/self/exe")?)
}

fn check_image_permissions(uid: u32, mode: u32) -> Result<()> {
    let reason = if uid != 0 {
        "file must be owned by root (uid=0)"
    } else if mode & 0o6000 != 0 {
        "setuid and setgid bits must be clear"
    } else if mode & 0o022 != 0 {
        "group and others must not have write permission"
    } else if mode & 0o100 == 0 {
        "owner execute permission is missing"
    } else {
        return Ok(());
    };
    bail!("uid={uid}, mode={:04o}: {reason}", mode & 0o7777)
}

fn trusted_image(file: &File) -> Result<()> {
    let meta = file.metadata()?;
    ensure!(meta.is_file(), "expected a regular file");
    check_image_permissions(meta.uid(), meta.mode())?;
    let mut magic = [0; 4];
    file.read_exact_at(&mut magic, 0)?;
    ensure!(magic == *b"\x7fELF", "expected an ELF executable");
    Ok(())
}

// Never execute a path from the request, PATH, or an environment override.
fn open_target(path: &Path) -> Result<File> {
    let mut parts = path.components().enumerate().peekable();
    ensure!(
        parts.next() == Some((0, Component::RootDir)),
        "invalid installation path"
    );
    let mut dir = File::open("/")?;
    while let Some((index, part)) = parts.next() {
        let Component::Normal(name) = part else {
            bail!("invalid installation component")
        };
        if parts.peek().is_none() {
            let image = open_at(dir.as_fd(), Path::new(name), OpenAt::ReadNonblocking)?;
            trusted_image(&image)?;
            return Ok(image);
        }
        let directory = || path.components().take(index + 1).collect::<PathBuf>();
        dir = open_at(dir.as_fd(), Path::new(name), OpenAt::Directory).with_context(|| {
            format!(
                "cannot open installation directory {}",
                directory().display()
            )
        })?;
        let meta = dir.metadata()?;
        let trusted = meta.uid() == 0 && meta.mode() & 0o022 == 0;
        #[cfg(target_os = "android")]
        // Android's /data is system:system 0771. Only trust that specific parent
        // for the root-managed /data/adb module installation.
        let trusted = trusted
            || (index == 1
                && path.starts_with("/data/adb")
                && name == "data"
                && meta.uid() == 1000
                && meta.gid() == 1000
                && meta.mode() & 0o002 == 0);
        ensure!(
            trusted,
            "untrusted installation directory {} (uid={}, gid={}, mode={:04o}): use a root-owned directory without group or other write permission",
            directory().display(),
            meta.uid(),
            meta.gid(),
            meta.mode() & 0o7777
        );
    }
    bail!("missing installation name")
}

struct Transfer<'a> {
    manifest: File,
    keep: Vec<BorrowedFd<'a>>,
}

impl Server<'_> {
    pub(super) fn status(&self) -> Result<DaemonStatus> {
        let pid = current_pid();
        Ok(DaemonStatus {
            pid,
            start_time: process_start_time(pid)?,
            build: running_build()?,
            upgrades: self.upgrades,
        })
    }

    fn transfer<'a>(
        &'a self,
        request: &'a UnixStream,
        client_pid: u32,
        old: &'a File,
        source: &DaemonStatus,
        target: &str,
    ) -> Result<Transfer<'a>> {
        #[cfg(target_os = "android")]
        check_binder(&self.workers.0)?;
        let mut keep = Vec::new();
        let mut slot = |fd: BorrowedFd<'a>| {
            keep.push(fd);
            fd.as_raw_fd()
        };
        let data = Manifest {
            protocol: Protocol::current(),
            source: source.clone(),
            target: target.to_owned(),
            installation: self.installation.clone(),
            sequence: self.sequence,
            verbose: self.verbose,
            old_image: slot(old.as_fd()),
            lock: slot(self.lock.as_fd()),
            listener: slot(self.listener.as_fd()),
            diagnostics: slot(self.diagnostics.as_fd()),
            client_log: slot(self.client_log.as_fd()),
            console: slot(self.console.as_fd()),
            request: slot(request.as_fd()),
            client_pid,
            children: self
                .workers
                .0
                .iter()
                .map(|child| Child {
                    role: child.role,
                    pid: child.pid,
                    control: slot(child.control.as_fd()),
                })
                .collect(),
            registry: self.service.registry.handoff(slot),
        };
        ensure!(
            keep.len() <= MAX_FILES,
            "handoff descriptor budget exceeded"
        );
        let mut bytes = Vec::new();
        write_frame(&mut bytes, &data)?;
        Ok(Transfer {
            manifest: sealed_memory_file(NAME, &bytes)?,
            keep,
        })
    }

    pub(super) fn reload(
        &mut self,
        request: &UnixStream,
        client_pid: Option<u32>,
        check: bool,
        expected: DaemonStatus,
        target: String,
    ) -> Result<Response> {
        let client_pid = client_pid.context("missing reload peer PID")?;
        ensure!(
            self.status()? == expected,
            "daemon changed since status query"
        );
        ensure!(self.upgrades < u64::MAX, "upgrade counter exhausted");
        let old = File::open("/proc/self/exe").context("cannot open running daemon executable")?;
        trusted_image(&old).with_context(|| {
            format!(
                "live reload: running daemon executable {}",
                self.installation.display()
            )
        })?;
        let image = open_target(&self.installation).with_context(|| {
            format!(
                "live reload: replacement executable {}",
                self.installation.display()
            )
        })?;
        ensure!(
            build_id(&image)? == target,
            "installed daemon does not match the invoking binary"
        );
        let probe = self.transfer(request, client_pid, &old, &expected, &target)?;
        preflight(&image, &probe, &target)?;
        drop(probe);
        ensure!(!STOPPING.load(Ordering::Relaxed), "daemon shutting down");
        if check {
            return Ok(Response::LiveReload {
                status: expected,
                target,
            });
        }
        // Dispatch is paused; only child exits can change the descriptor graph.
        self.workers.reap();
        let transfer = self.transfer(request, client_pid, &old, &expected, &target)?;
        let _mask = SignalMask::block(&SHUTDOWN)?;
        ensure!(
            !STOPPING.load(Ordering::Relaxed) && !SignalMask::pending(&SHUTDOWN)?,
            "daemon shutting down"
        );
        execute(&image, &transfer.manifest, &transfer.keep, "resume", None)?;
        unreachable!("exec_image only returns on failure")
    }
}

#[allow(unsafe_code)]
fn execute(
    image: &File,
    manifest: &File,
    files: &[BorrowedFd<'_>],
    mode: &str,
    report: Option<&UnixStream>,
) -> Result<()> {
    let mut keep = files.to_vec();
    keep.push(manifest.as_fd());
    let mut args = vec![
        CString::new("kurumi-containerd")?,
        CString::new("__handoff")?,
        CString::new(mode)?,
        CString::new(manifest.as_raw_fd().to_string())?,
    ];
    if let Some(report) = report {
        keep.push(report.as_fd());
        args.push(CString::new(report.as_raw_fd().to_string())?);
    }
    let mut env = Vec::new();
    for (key, value) in std::env::vars_os() {
        let key = key.as_encoded_bytes();
        ensure!(
            !key.starts_with(b"LD_") && key != b"GLIBC_TUNABLES",
            "loader overrides prevent live reload"
        );
        env.push(CString::new(
            [key, b"=", value.as_encoded_bytes()].concat(),
        )?);
    }
    // SAFETY: only the single-threaded daemon (or its private probe) executes
    // here. Its shutdown handler sets an atomic and never changes descriptors.
    unsafe { exec_image(image.as_fd(), &args, &env, &keep) }.context("pinned execveat failed")
}

#[allow(unsafe_code)]
fn preflight(image: &File, transfer: &Transfer<'_>, target: &str) -> Result<()> {
    let (parent, report) = UnixStream::pair()?;
    // SAFETY: dispatch is single-threaded. The probe execs or exits without
    // unwinding any daemon-owned shutdown guards.
    let child = match unsafe { fork() }? {
        ForkResult::Parent { child } => child,
        ForkResult::Child => {
            let error = execute(
                image,
                &transfer.manifest,
                &transfer.keep,
                "probe",
                Some(&report),
            )
            .unwrap_err();
            let _ = write_frame(report, &Err::<String, _>(format!("{error:#}")));
            std::process::exit(1);
        }
    };
    drop(report);
    let status = wait_probe(child, PREFLIGHT_TIMEOUT)?;
    parent.set_nonblocking(true)?;
    match read_frame::<Result<String, String>>(parent)
        .with_context(|| format!("live reload preflight failed: {status:?}"))?
    {
        Ok(build) if build == target && status == WaitStatus::Exited(child, 0) => Ok(()),
        Err(reason) => bail!("live reload preflight failed: {reason}"),
        _ => bail!("unexpected preflight response"),
    }
}

fn wait_probe(child: i32, timeout: Duration) -> Result<WaitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        match waitpid(child, true) {
            Ok(WaitStatus::StillAlive) => (),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => return Ok(result?),
        }
        if Instant::now() >= deadline || STOPPING.load(Ordering::Relaxed) {
            // Unreaped direct child: this PID cannot have been recycled.
            let _ = kill(child, Signal::Kill);
            while matches!(waitpid(child, false), Err(e) if e.kind() == io::ErrorKind::Interrupted)
            {
            }
            bail!("live reload preflight timed out or shutdown requested");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

type Files = BTreeMap<RawFd, File>;

// Duplicate only while staging. Originals stay intact for one rollback; the
// probe performs exactly the same allocations, including descriptor headroom.
struct Slots<'a>(BTreeMap<RawFd, &'a File>);

impl<'a> Slots<'a> {
    fn take(&mut self, fd: RawFd) -> Result<&'a File> {
        self.0
            .remove(&fd)
            .with_context(|| format!("missing or duplicate handoff slot {fd}"))
    }

    fn socket(&mut self, fd: RawFd, kind: UnixSocketKind) -> Result<OwnedFd> {
        let file = self.take(fd)?;
        ensure!(
            access(file.as_fd())? == Access::ReadWrite && unix_socket_kind(file.as_fd())? == kind,
            "invalid socket in slot {fd}"
        );
        Ok(file.try_clone()?.into())
    }

    fn stream(&mut self, fd: RawFd, peer: i32) -> Result<UnixStream> {
        let stream = UnixStream::from(self.socket(fd, UnixSocketKind::Stream)?);
        let cred = stream.initial_peer_credentials()?;
        ensure!(
            cred.euid() == 0
                && cred.pid().map(std::num::NonZeroU32::get) == Some(u32::try_from(peer)?),
            "unexpected handoff peer"
        );
        Ok(stream)
    }

    fn datagram(&mut self, fd: RawFd) -> Result<UnixDatagram> {
        Ok(self.socket(fd, UnixSocketKind::Datagram)?.into())
    }
}

struct Ready<'a> {
    server: Server<'a>,
    request: UnixStream,
    response: Response,
}

impl Manifest {
    fn read(file: &File) -> Result<Self> {
        check_memory_file(file, NAME, true)?;
        let meta = file.metadata()?;
        ensure!(
            meta.uid() == 0 && meta.len() <= u64::try_from(MAX_FRAME + 4)?,
            "invalid handoff manifest"
        );
        let mut bytes = vec![0; usize::try_from(meta.len())?];
        file.read_exact_at(&mut bytes, 0)?;
        let mut input = bytes.as_slice();
        let data: Self = read_frame(&mut input)?;
        ensure!(
            input.is_empty() && data.protocol == Protocol::current(),
            "incompatible daemon handoff, shared state, frontend protocol or features"
        );
        Ok(data)
    }

    fn children(&self, slots: &mut Slots<'_>) -> Result<Vec<Worker>> {
        let mut pids = BTreeSet::new();
        let mut workers = Vec::new();
        for child in &self.children {
            ensure!(
                child.pid > 1
                    && pids.insert(child.pid)
                    && process_parent(child.pid)? == self.source.pid,
                "invalid daemon child {}",
                child.pid
            );
            ensure!(
                child.role == Role::Supervisor
                    || !workers
                        .iter()
                        .any(|worker: &Worker| worker.role == child.role),
                "duplicate frontend"
            );
            // SO_PEERCRED on these socket pairs records their creator before fork.
            let control = slots.stream(child.control, self.source.pid)?;
            workers.push(Worker {
                role: child.role,
                pid: child.pid,
                control,
            });
        }
        Ok(workers)
    }

    #[cfg(target_os = "linux")]
    fn endpoints(
        &self,
        slots: &mut Slots<'_>,
        _: &[Worker],
    ) -> Result<(transport::Listener, UnixStream)> {
        let listener =
            transport::Listener::from(slots.socket(self.listener, UnixSocketKind::Listener)?);
        ensure!(
            listener.local_addr()?.as_pathname() == Some(Path::new(crate::SOCKET_PATH)),
            "unexpected daemon socket"
        );
        let request = slots.stream(self.request, i32::try_from(self.client_pid)?)?;
        Ok((listener, request))
    }

    #[cfg(target_os = "android")]
    fn endpoints(
        &self,
        slots: &mut Slots<'_>,
        workers: &[Worker],
    ) -> Result<(transport::Listener, UnixStream)> {
        let binder = workers
            .iter()
            .find(|worker| worker.role == Role::Binder)
            .context("missing Binder frontend")?;
        let listener = slots.stream(self.listener, self.source.pid)?;
        let identity = |stream: &UnixStream| -> Result<_> {
            let meta = std::fs::metadata(format!("/proc/self/fd/{}", stream.as_raw_fd()))?;
            Ok((meta.dev(), meta.ino()))
        };
        ensure!(
            identity(&listener)? == identity(&binder.control)?,
            "wrong Binder forwarding channel"
        );
        // Binder validated the root caller and created the private reply pair.
        let request = slots.stream(self.request, binder.pid)?;
        Ok((listener, request))
    }

    fn stage<'a>(&self, files: &Files, lock: &'a File, mode: &str) -> Result<Option<Ready<'a>>> {
        let mut slots = Slots(files.iter().map(|(&fd, file)| (fd, file)).collect());
        slots.take(self.old_image)?;
        slots.take(self.lock)?;
        ensure!(access(lock.as_fd())? == Access::Read, "invalid lock access");
        validate_socket_directory(lock)?;
        let workers = self.children(&mut slots)?;
        let (listener, request) = self.endpoints(&mut slots, &workers)?;
        let diagnostics = slots.datagram(self.diagnostics)?;
        let client_log = slots.datagram(self.client_log)?;
        let console = slots.datagram(self.console)?;
        let registry = RuntimeRegistry::inherit(&self.registry, self.source.pid, |fd| {
            Ok(slots.take(fd)?.try_clone()?.into())
        })?;
        ensure!(slots.0.is_empty(), "unclaimed handoff descriptors");
        let rollback = mode == "rollback";
        let mut status = self.source.clone();
        if !rollback {
            status.build.clone_from(&self.target);
            status.upgrades = status
                .upgrades
                .checked_add(1)
                .context("upgrade counter exhausted")?;
        }
        ensure!(
            running_build()? == status.build,
            "unexpected executing build"
        );
        let channel = console.try_clone()?;
        if mode == "probe" {
            let _mask = SignalMask::block(&SHUTDOWN)?;
            let _writer = diagnostics.try_clone()?;
            return Ok(None);
        }
        // No cleanup guard, shared write, or process launch before this commit point.
        initialize(self.verbose, &diagnostics)?;
        set_console_channel(channel)?;
        SignalMask::unblock(&SHUTDOWN)?;
        let response = if rollback {
            Response::Error("new daemon failed to resume; restored previous image".into())
        } else {
            Response::LiveReload {
                status: status.clone(),
                target: self.target.clone(),
            }
        };
        Ok(Some(Ready {
            server: Server {
                lock,
                listener,
                workers: Workers(workers),
                service: Service { registry },
                diagnostics,
                client_log,
                console,
                verbose: self.verbose,
                sequence: self.sequence,
                upgrades: status.upgrades,
                installation: self.installation.clone(),
            },
            request,
            response,
        }))
    }
}

/// Internal entry point for the pinned preflight and the two resume modes.
///
/// # Safety
/// Only call at single-threaded program entry before using inherited non-stdio FDs.
/// # Errors
/// Rejects invalid descriptors, incompatible protocols, or failed recovery.
#[allow(unsafe_code)]
pub unsafe fn handoff_entry(mode: &str, manifest: RawFd, report: Option<RawFd>) -> Result<()> {
    ensure!(
        effective_uid() == 0
            && matches!(mode, "probe" | "resume" | "rollback")
            && (mode == "probe") == report.is_some(),
        "invalid handoff entry"
    );
    // SAFETY: the CLI dispatches this entry before logging or opening any files.
    let mut files: Files = unsafe { take_inherited() }?
        .into_iter()
        .map(|(fd, file)| (fd, file.into()))
        .collect();
    let report = report
        .map(|fd| files.remove(&fd).context("missing probe channel"))
        .transpose()?;
    let manifest = files
        .remove(&manifest)
        .context("missing handoff manifest")?;
    let result = recover(mode, manifest, files);
    if let Some(report) = report {
        let response = match &result {
            Ok(()) => Ok(running_build()?),
            Err(error) => Err(format!("{error:#}")),
        };
        write_frame(report, &response)?;
    }
    result
}

fn recover(mode: &str, manifest: File, files: Files) -> Result<()> {
    ensure!(files.len() <= MAX_FILES, "too many handoff descriptors");
    let data = Manifest::read(&manifest)?;
    let pid = if mode == "probe" {
        parent_pid()
    } else {
        current_pid()
    };
    ensure!(
        pid > 1 && data.source.pid == pid && data.source.start_time == process_start_time(pid)?,
        "daemon identity changed"
    );
    let old = files
        .get(&data.old_image)
        .context("missing previous executable")?;
    trusted_image(old)
        .with_context(|| format!("previous daemon executable {}", data.installation.display()))?;
    ensure!(
        build_id(old)? == data.source.build,
        "unexpected previous image"
    );
    let lock = files
        .get(&data.lock)
        .context("missing daemon lock")?
        .try_clone()?;
    let ready = match data.stage(&files, &lock, mode) {
        Ok(Some(ready)) => ready,
        Ok(None) => return Ok(()),
        Err(error) if mode == "resume" => {
            // Neither the probe nor rollback mode can recurse. The original
            // sealed manifest and every original descriptor are still owned.
            let keep = files.values().map(AsFd::as_fd).collect::<Vec<_>>();
            return execute(old, &manifest, &keep, "rollback", None)
                .with_context(|| format!("resume failed ({error:#}); rollback failed"));
        }
        Err(error) => return Err(error),
    };
    drop(files);
    drop(manifest);
    let result = event_loop(ready.server, Some((ready.request, ready.response)));
    remove_endpoint();
    result
}

#[cfg(test)]
#[path = "../tests/unit/reload/tests.rs"]
mod tests;
