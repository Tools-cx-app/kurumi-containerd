// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    cell::Cell,
    fs::File,
    io::{Read, Write as _},
    os::fd::{AsFd as _, OwnedFd},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use kurumi_containerd_config::{IsolationMode, NetworkMode};
#[cfg(feature = "servicectl")]
use kurumi_containerd_abi::process::set_child_subreaper;
use kurumi_containerd_abi::{
    fs::{MountFlags, mount},
    process::{
        ForkResult, NamespaceFlags, WaitStatus, current_pid, fork, pipe, setsid, unshare, waitpid,
        write,
    },
    signal::{Signal, kill},
    terminal::{PollEvents, poll},
};
use uuid::Uuid;

#[cfg(feature = "servicectl")]
use super::supervisor::supervise_shared;
use super::supervisor::{
    configure_monitor_signals, ignore_foreground_parent_signals, is_reboot_status,
    read_generation_status, redirect_stdio_to_null, reset_init_signals, wait_status_code,
    waitpid_retry, write_generation_status,
};
#[cfg(target_os = "android")]
use crate::host::android;
use crate::{
    ContainerState, Result, Runtime, RuntimeError, RuntimeOwner, RuntimeRegistry,
    container::init,
    error::{ErrorContext as _, bail, ensure},
    host::{
        binfmt::Binfmt,
        cgroup::Cgroup,
        network::Network,
        process::{
            ProcessHandle, host_boot_id, parent_pid as process_parent, process_start_time,
            require_handle,
        },
        terminal,
    },
    runtime::state::{namespace_inode, store::StateStore, validate_process_identity},
};

impl RuntimeRegistry {
    /// Broadcasts a stop to all monitors and waits for their inherited readers to close.
    ///
    /// # Errors
    /// Returns an error if notification fails or cleanup exceeds the shutdown budget.
    pub fn shutdown(self, timeout: Duration) -> Result<()> {
        let Some((owner, writer)) = self.owner else {
            return Ok(());
        };
        let mut writer = File::from(writer);
        writer.write_all(b"S")?;
        drop(owner);
        let started = Instant::now();
        loop {
            let remaining = timeout.saturating_sub(started.elapsed());
            let millis = i32::try_from(remaining.as_millis()).unwrap_or(i32::MAX);
            match poll([(writer.as_fd(), PollEvents::empty())], millis) {
                Ok([events]) if events.contains(PollEvents::ERROR) => return Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error.into()),
                Ok(_) => bail!("timed out waiting for container monitors to stop"),
            }
        }
    }
}

impl RuntimeOwner {
    fn stopping(&self) -> Result<bool> {
        loop {
            match poll([(self.shutdown.as_fd(), PollEvents::READABLE)], 0) {
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                result => return Ok(result?[0].contains(PollEvents::READABLE)),
            }
        }
    }
}

impl Runtime {
    /// Starts the configured container and returns its live runtime state.
    ///
    /// # Errors
    ///
    /// Returns an error when privileges, namespace support, mounts, rootfs
    /// setup, or init execution are unavailable.
    #[allow(unsafe_code)]
    pub fn start(&self, foreground_override: bool) -> Result<ContainerState> {
        Self::ensure_root()?;
        self.ensure_layout()?;
        let lock = self.lock()?;
        self.start_locked(foreground_override, lock)
    }

    #[allow(unsafe_code)]
    fn start_locked(&self, foreground_override: bool, lock: File) -> Result<ContainerState> {
        ensure!(
            self.state()?.is_none(),
            "container '{}' is already running",
            self.config.container.name
        );

        let (reader, writer) = pipe().context("failed to create startup pipe")?;
        // SAFETY: the CLI is single-threaded at this point and the child immediately enters the monitor path.
        match unsafe { fork() }.context("failed to fork monitor")? {
            ForkResult::Parent { child } => {
                drop(writer);
                let mut file = File::from(reader);
                let mut payload = String::new();
                file.read_to_string(&mut payload)
                    .context("failed to read monitor startup result")?;
                let state: ContainerState = match serde_json::from_str(&payload) {
                    Ok(state) => state,
                    Err(parse_error) if payload.trim_start().starts_with('{') => {
                        return Err(parse_error)
                            .with_context(|| format!("container failed to start: {payload}"));
                    }
                    Err(_) => bail!("container failed to start: {payload}"),
                };
                drop(lock);
                if foreground_override || self.config.container.foreground {
                    ignore_foreground_parent_signals()?;
                    let status = waitpid(child, false).context("failed waiting for monitor")?;
                    ensure!(
                        matches!(status, WaitStatus::Exited(_, 0)),
                        "container exited with {status:?}"
                    );
                }
                Ok(state)
            }
            ForkResult::Child => {
                drop(lock);
                drop(reader);
                let foreground = foreground_override || self.config.container.foreground;
                if !foreground {
                    redirect_stdio_to_null();
                }
                let mut startup = Some(writer);
                let result = self.monitor(&mut startup, foreground);
                if let Err(error) = result {
                    if self.config.container.isolation == IsolationMode::Isolated {
                        self.store.remove_state_for_monitor(current_pid()).ok();
                    }
                    #[cfg(feature = "servicectl")]
                    if self.config.container.isolation == IsolationMode::SharedPidIpc
                        && let Err(cleanup_error) = self.cleanup_shared_monitor_cgroup()
                    {
                        tracing::error!(error = %format_args!("{cleanup_error:#}"), "failed to clean shared monitor cgroup");
                    }
                    let message = format!("{error:#}");
                    if !report_startup_error(startup.as_mut(), &message) {
                        tracing::error!(container = %self.config.container.name, error = %message, "monitor failed");
                    }
                    std::process::exit(1);
                }
                std::process::exit(0);
            }
        }
    }

    #[cfg(feature = "servicectl")]
    fn cleanup_shared_monitor_cgroup(&self) -> Result<()> {
        use crate::host::cgroup::{remove_cgroup, terminate_cgroup};
        let state = self
            .state()?
            .context("shared generation state is unavailable during cleanup")?;
        let Some(directory) = crate::runtime::state::shared_cgroup_directory(&state)? else {
            return Ok(());
        };
        terminate_cgroup(&directory, Duration::from_secs(5))?;
        remove_cgroup(&directory)?;
        self.remove_state_for(&state)
    }

    #[allow(unsafe_code)]
    #[allow(clippy::too_many_lines)]
    fn monitor(&self, startup: &mut Option<OwnedFd>, foreground: bool) -> Result<()> {
        // The monitor owns console forwarding through passed descriptors. Keep
        // it outside the request worker's group even for foreground startup so
        // cancelling a request cannot kill the monitor during resource cleanup.
        setsid().context("failed to detach monitor session")?;
        configure_monitor_signals()?;
        let console = terminal::Console::open()?;
        #[cfg(target_os = "android")]
        let _selinux =
            android::SelinuxGuard::apply_in_memory(&self.config.container.android, &self.selinux)?;
        let isolation = self.config.container.isolation;
        #[cfg(feature = "servicectl")]
        let shared = isolation == IsolationMode::SharedPidIpc;
        #[cfg(not(feature = "servicectl"))]
        let shared = false;
        let host_netns =
            File::open("/proc/self/ns/net").context("failed to capture host network namespace")?;
        let mut monitor_flags = NamespaceFlags::UTS | NamespaceFlags::MOUNT;
        if !shared {
            monitor_flags |= NamespaceFlags::IPC;
        }
        unshare(monitor_flags).context("failed to create monitor namespaces")?;
        mount(
            None,
            Path::new("/"),
            None,
            MountFlags::REC | MountFlags::PRIVATE,
            None,
        )
        .context("failed to make monitor mount tree private")?;
        let rootfs = self.rootfs.prepare()?;
        self.init.prepare(rootfs.as_ref())?;
        let _binfmt = self
            .config
            .container
            .binfmt
            .as_ref()
            .map(|config| Binfmt::register(config, &self.workdir))
            .transpose()?;
        let init_system = self.init.detect(rootfs.as_ref());
        #[cfg(feature = "servicectl")]
        if shared {
            self.init.validate_shared(rootfs.as_ref())?;
        }
        let mut cgroup = match isolation {
            #[cfg(feature = "servicectl")]
            IsolationMode::SharedPidIpc => Cgroup::create_shared(
                &self.workdir,
                &self.config.container.name,
                &self.config.container.resources,
            )?,
            IsolationMode::Isolated => Cgroup::create(
                &self.workdir,
                &self.config.container.name,
                &self.config.container.resources,
                init_system == init::InitSystem::Systemd,
                true,
            )?,
        };
        #[cfg(feature = "servicectl")]
        let shared_directory = if shared {
            Some(cgroup.directory()?)
        } else {
            None
        };
        #[cfg(not(feature = "servicectl"))]
        let shared_directory: Option<File> = None;
        let uuid = self.config.container.uuid.unwrap_or_else(Uuid::new_v4);
        let host_boot_id = host_boot_id()?;
        let monitor_pid = current_pid();
        let monitor_start_time = process_start_time(monitor_pid)?;
        let mut generation = 0_u64;
        let mut first_boot = true;
        let mut generation_lock = None;

        loop {
            if let Some(owner) = &self.owner {
                ensure!(
                    !owner.process.wait_for_exit(Duration::ZERO)? && !owner.stopping()?,
                    "daemon stopped before container startup"
                );
            }
            let (boot_reader, boot_writer) = pipe().context("failed to create boot pipe")?;
            let (network_reader, network_writer) =
                pipe().context("failed to create network pipe")?;
            let (pid_reader, mut pid_writer) = pipe().context("failed to create PID pipe")?;
            let (result_reader, result_writer) = pipe().context("failed to create result pipe")?;
            let (lifetime_reader, lifetime_writer) =
                pipe().context("failed to create monitor lifetime pipe")?;

            // SAFETY: the single-threaded monitor forks a generation worker which only unshares and forks init.
            let intermediate = match unsafe { fork() }
                .context("failed to fork generation worker")?
            {
                ForkResult::Parent { child } => child,
                ForkResult::Child => {
                    drop(startup.take());
                    drop(generation_lock.take());
                    drop(pid_reader);
                    drop(result_reader);
                    drop(lifetime_writer);
                    #[cfg(feature = "servicectl")]
                    if shared {
                        set_child_subreaper().unwrap_or_else(|error| {
                            tracing::error!(%error, "failed to configure shared child reaper");
                            std::process::exit(125);
                        });
                    }
                    let mut flags = if shared {
                        NamespaceFlags::EMPTY
                    } else {
                        NamespaceFlags::PID
                    };
                    if self.config.container.network != NetworkMode::Host {
                        flags |= NamespaceFlags::NETWORK;
                    }
                    if !flags.is_empty() {
                        unshare(flags).unwrap_or_else(|error| {
                            tracing::error!(container = %self.config.container.name, %error, "failed to create generation namespaces");
                            std::process::exit(125);
                        });
                    }
                    // SAFETY: the generation worker is single-threaded and the child immediately boots.
                    match unsafe { fork() }.unwrap_or_else(|error| {
                            tracing::error!(container = %self.config.container.name, %error, "failed to fork init");
                            std::process::exit(125);
                        }) {
                            ForkResult::Parent { child } => {
                                drop(network_reader);
                                drop(network_writer);
                                drop(boot_writer);
                                drop(boot_reader);
                                write(&mut pid_writer, &child.to_ne_bytes())
                                    .unwrap_or_else(|_| std::process::exit(125));
                                drop(pid_writer);
                                if !foreground {
                                    redirect_stdio_to_null();
                                }
                                let status = match isolation {
                                    #[cfg(feature = "servicectl")]
                                    IsolationMode::SharedPidIpc => supervise_shared(
                                        child,
                                        &lifetime_reader,
                                        &mut cgroup,
                                        &self.store,
                                    ),
                                    IsolationMode::Isolated => waitpid_retry(child).map_err(RuntimeError::from),
                                }.unwrap_or_else(|error| {
                                    tracing::error!(error = %format_args!("{error:#}"), "generation cleanup failed");
                                    std::process::exit(125);
                                });
                                write_generation_status(&result_writer, status)
                                    .unwrap_or_else(|_| std::process::exit(125));
                                std::process::exit(wait_status_code(status));
                            }
                            ForkResult::Child => {
                                drop(pid_writer);
                                drop(result_writer);
                                drop(network_writer);
                                drop(boot_reader);
                                drop(lifetime_reader);
                                reset_init_signals();
                                self.boot(
                                    &boot_writer,
                                    network_reader,
                                    rootfs.as_ref(),
                                    Some(&console),
                                    init_system,
                                    cgroup.unified(),
                                    uuid,
                                    shared_directory.as_ref(),
                                )
                                .unwrap_or_else(|error| {
                                    let message = format!("{error:#}");
                                    if write(&boot_writer, message.as_bytes()).is_err() {
                                        tracing::error!(container = %self.config.container.name, error = %message, "container boot failed");
                                    }
                                    std::process::exit(127);
                                });
                                #[cfg(feature = "servicectl")]
                                {
                                    drop(shared_directory);
                                    drop(boot_writer);
                                    loop {
                                        std::thread::park();
                                    }
                                }
                                #[cfg(not(feature = "servicectl"))]
                                unreachable!();
                            }
                        }
                }
            };

            let mut processes = GenerationProcesses {
                worker: Some(intermediate),
                init: None,
                network_writer: Some(network_writer),
                shared: shared_directory.as_ref(),
            };
            drop(pid_writer);
            drop(result_writer);
            drop(network_reader);
            drop(boot_writer);
            drop(lifetime_reader);
            let mut pid_bytes = [0_u8; std::mem::size_of::<i32>()];
            File::from(pid_reader)
                .read_exact(&mut pid_bytes)
                .context("generation worker failed to report init PID")?;
            let init_pid = i32::from_ne_bytes(pid_bytes);
            let init_process = ProcessHandle::open(init_pid)?;
            if process_parent(init_pid).ok() != Some(intermediate) {
                bail!("reported init PID is no longer a child of the generation worker");
            }
            processes.init = Some(init_process);
            let init_process = processes.init.as_ref().expect("init handle was captured");

            let network = Network::setup_host_in_memory(
                &self.config.container.name,
                self.config.container.network,
                &self.config.container.network_options,
                init_pid,
                &host_netns,
                &self.network,
            )?;
            if !shared {
                cgroup.attach(init_pid)?;
            }
            write(
                processes
                    .network_writer
                    .as_ref()
                    .expect("network handshake is pending"),
                network.peer_name().as_bytes(),
            )
            .context("failed to complete generation network handshake")?;
            drop(processes.network_writer.take());
            let mut boot_status = String::new();
            File::from(boot_reader)
                .read_to_string(&mut boot_status)
                .context("failed to read boot status")?;
            if !boot_status.is_empty() {
                bail!("{boot_status}");
            }

            let state = ContainerState {
                name: self.config.container.name.clone(),
                init_pid,
                monitor_pid,
                rootfs: rootfs.as_ref().to_path_buf(),
                uuid,
                host_boot_id: host_boot_id.clone(),
                init_start_time: process_start_time(init_pid)?,
                pid_namespace_inode: if shared {
                    None
                } else {
                    Some(namespace_inode(init_pid, "pid")?)
                },
                started_at_unix: SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
                monitor_start_time,
                init_system,
                generation,
                isolation,
                worker_pid: shared.then_some(intermediate),
                worker_start_time: if shared {
                    Some(process_start_time(intermediate)?)
                } else {
                    None
                },
                mount_namespace_inode: if shared {
                    Some(namespace_inode(init_pid, "mnt")?)
                } else {
                    None
                },
                cgroup_path: match isolation {
                    #[cfg(feature = "servicectl")]
                    IsolationMode::SharedPidIpc => Some(shared_cgroup_path(init_pid)?),
                    IsolationMode::Isolated => None,
                },
            };
            if let Err(error) = self.write_state(&state) {
                self.remove_state_for(&state).ok();
                return Err(error);
            }
            drop(generation_lock.take());
            if first_boot {
                if let Some(startup) = startup.as_mut() {
                    let report = serde_json::to_vec(&state)
                        .map_err(RuntimeError::from)
                        .and_then(|payload| {
                            write(startup, &payload).context("failed to report container PID")
                        });
                    if let Err(error) = report {
                        self.remove_state_for(&state).ok();
                        return Err(error);
                    }
                }
                drop(startup.take());
                first_boot = false;
                if !foreground {
                    redirect_stdio_to_null();
                }
            }

            let stopping = Cell::new(None::<Instant>);
            let timeout = Duration::from_secs(self.config.runtime.stop_timeout_seconds);
            let check_owner = || -> Result<()> {
                let Some(owner) = &self.owner else {
                    return Ok(());
                };
                let timed_out = stopping
                    .get()
                    .is_some_and(|start| start.elapsed() >= timeout);
                if timed_out || owner.process.wait_for_exit(Duration::ZERO)? {
                    let _ = init_process.send_signal(Signal::Kill);
                } else if stopping.get().is_none() && owner.stopping()? {
                    if let Err(error) = init::request_shutdown(init_process, init_system) {
                        tracing::warn!(%error, "daemon shutdown request failed; waiting before forced termination");
                    }
                    stopping.set(Some(Instant::now()));
                }
                Ok(())
            };
            let status = if foreground {
                terminal::proxy_with_check(
                    &console.master,
                    intermediate,
                    Some((init_process, &|| {
                        init::request_shutdown(init_process, init_system)
                    })),
                    &check_owner,
                )
                .context("foreground console proxy failed")
            } else {
                terminal::log_background(
                    &console.master,
                    intermediate,
                    &self.config.container.name,
                    &check_owner,
                )
            };
            drop(lifetime_writer);
            let status = match status {
                Ok(status) => status,
                Err(error) => {
                    network.cleanup();
                    if !shared {
                        self.remove_state_for(&state).ok();
                    }
                    cgroup.remove().ok();
                    return Err(error);
                }
            };
            // The console wait has reaped this direct child. Never signal a recycled PID.
            processes.worker = None;
            let init_status = read_generation_status(&result_reader, init_pid, status);
            network.cleanup();
            let init_status = match init_status {
                Ok(status) => status,
                Err(error) => {
                    let _ = init_process.send_signal(Signal::Kill);
                    if !shared {
                        self.remove_state_for(&state).ok();
                    }
                    cgroup.remove().ok();
                    return Err(error);
                }
            };
            let daemon_stopping = stopping.get().is_some();
            if !shared && is_reboot_status(init_status) {
                let reboot_lock = if daemon_stopping {
                    None
                } else {
                    wait_for_reboot_lock(&self.store)?
                };
                let Some(reboot_lock) = reboot_lock else {
                    self.remove_state_for(&state)?;
                    cgroup.remove()?;
                    return Ok(());
                };
                generation = generation
                    .checked_add(1)
                    .context("reboot generation overflow")?;
                generation_lock = Some(reboot_lock);
                continue;
            }

            let stop_requested = daemon_stopping || self.store.stop_requested()?;
            cgroup.remove()?;
            self.remove_state_for(&state)?;
            return container_exit_result(init_status, stop_requested);
        }
    }

    /// Gracefully stops the container, then force-kills it after the timeout.
    ///
    /// # Errors
    ///
    /// Returns an error when the container is not running or cannot be
    /// signalled.
    pub fn stop(&self) -> Result<()> {
        Self::ensure_root()?;
        let _lock = self.lock()?;
        self.stop_locked()
    }

    fn stop_locked(&self) -> Result<()> {
        let state = self.state_for_stop()?;
        let _stop_request = self.store.request_stop()?;
        #[cfg(feature = "servicectl")]
        if state.isolation == IsolationMode::SharedPidIpc {
            return self.stop_shared(&state);
        }
        if !validate_process_identity(&state) {
            return self.wait_for_monitor_cleanup(&state);
        }
        let process = require_handle(state.init_pid)?;
        ensure!(
            validate_process_identity(&state),
            "container init identity changed before pidfd validation"
        );
        let init_system = if state.init_system == init::InitSystem::Unknown {
            self.init
                .detect(&PathBuf::from(format!("/proc/{}/root", state.init_pid)))
        } else {
            state.init_system
        };
        shutdown_init(
            &process,
            init_system,
            Duration::from_secs(self.config.runtime.stop_timeout_seconds),
        )?;
        self.wait_for_monitor_cleanup(&state)
    }

    #[cfg(feature = "servicectl")]
    fn stop_shared(&self, state: &ContainerState) -> Result<()> {
        use crate::host::cgroup::terminate_cgroup;
        let directory = crate::runtime::state::shared_cgroup_directory(state)
            .context("failed to capture shared cgroup before stop")?;
        let monitor = if procfs::process::Process::new(state.monitor_pid).is_ok_and(|process| {
            crate::runtime::state::validate_monitor_identity_for(state, &process)
        }) {
            Some(require_handle(state.monitor_pid)?)
        } else {
            None
        };
        if validate_process_identity(state) {
            let process = require_handle(state.init_pid)?;
            ensure!(
                validate_process_identity(state),
                "shared supervisor identity changed before shutdown"
            );
            shutdown_init(
                &process,
                init::InitSystem::Custom,
                Duration::from_secs(self.config.runtime.stop_timeout_seconds),
            )?;
        }
        if monitor.is_none()
            && let Some(directory) = &directory
        {
            terminate_cgroup(directory, Duration::from_secs(5))
                .context("failed to terminate shared cgroup during stop")?;
        }
        if let Some(monitor) = monitor {
            ensure!(
                monitor.wait_for_exit(Duration::from_secs(10))?,
                "shared monitor did not finish cleanup"
            );
        } else if let Some(pid) = state.worker_pid
            && process_start_time(pid).ok() == state.worker_start_time
        {
            let worker = require_handle(pid)?;
            ensure!(
                process_start_time(pid).ok() == state.worker_start_time,
                "shared worker identity changed"
            );
            ensure!(
                worker.wait_for_exit(Duration::from_secs(10))?,
                "shared worker did not finish cleanup"
            );
        }
        self.remove_state_for(state)
    }

    /// Stops and starts the configured container.
    ///
    /// # Errors
    ///
    /// Returns any error produced by [`Self::stop`] or [`Self::start`].
    pub fn restart(&self, foreground: bool) -> Result<ContainerState> {
        Self::ensure_root()?;
        self.ensure_layout()?;
        let lock = self.lock()?;
        self.stop_locked()?;
        self.start_locked(foreground, lock)
    }
}

/// Accepts requested shutdown signals while retaining unexpected init failures.
fn container_exit_result(status: WaitStatus, stop_requested: bool) -> Result<()> {
    match status {
        WaitStatus::Exited(_, 0) => Ok(()),
        WaitStatus::Exited(_, code) => bail!("container exited with status {code}"),
        WaitStatus::Signaled(_, signal, _) => {
            if stop_requested
                && [Signal::Kill, Signal::Terminate, Signal::Interrupt]
                    .into_iter()
                    .any(|expected| signal == expected.into())
            {
                return Ok(());
            }
            bail!(
                "container terminated by {} (signal {}, exit status {})",
                signal.name(),
                signal.raw(),
                wait_status_code(status)
            )
        }
        status => bail!("unexpected generation status: {status:?}"),
    }
}

fn wait_for_reboot_lock(store: &StateStore) -> Result<Option<File>> {
    loop {
        if let Some(lock) = store.try_lock()? {
            return Ok(Some(lock));
        }
        if store.stop_requested()? {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn shutdown_init(
    process: &ProcessHandle,
    system: init::InitSystem,
    timeout: Duration,
) -> Result<()> {
    if let Err(error) = init::request_shutdown(process, system) {
        if system != init::InitSystem::Systemd {
            return Err(error);
        }
        // Keep stop usable when the guest control client or bus is unavailable.
        // Wait for any pending shutdown before applying the normal timeout kill.
        tracing::warn!(%error, "systemd shutdown request failed; waiting before forced termination");
    }
    if !process.wait_for_exit(timeout)? {
        process.send_signal(Signal::Kill)?;
        let _ = process.wait_for_exit(Duration::from_secs(5))?;
    }
    Ok(())
}

#[cfg(feature = "servicectl")]
fn shared_cgroup_path(pid: i32) -> Result<String> {
    let groups = procfs::process::Process::new(pid)?.cgroups()?;
    groups
        .0
        .into_iter()
        .find(|group| group.controllers.is_empty())
        .and_then(|group| {
            group
                .pathname
                .strip_suffix("/kurumi-init/bootstrap")
                .map(str::to_owned)
        })
        .context("shared init is not in its dedicated cgroup leaf")
}

fn report_startup_error(startup: Option<&mut OwnedFd>, message: &str) -> bool {
    startup.is_some_and(|pipe| write(pipe, message.as_bytes()).is_ok())
}

struct GenerationProcesses<'a> {
    shared: Option<&'a File>,
    worker: Option<i32>,
    init: Option<ProcessHandle>,
    network_writer: Option<OwnedFd>,
}

impl Drop for GenerationProcesses<'_> {
    fn drop(&mut self) {
        // EOF releases init even if PID capture failed before a trusted handle existed.
        drop(self.network_writer.take());
        if let Some(init) = &self.init
            && let Err(error) = init.send_signal(Signal::Kill)
        {
            tracing::debug!(%error, "generation init is unavailable during cleanup");
        }
        if let Some(init) = &self.init {
            match init.wait_for_exit(Duration::from_secs(5)) {
                Ok(true) => {}
                Ok(false) => tracing::error!("generation init did not exit during cleanup"),
                Err(error) => tracing::error!(%error, "failed to wait for generation init cleanup"),
            }
        }
        #[cfg(not(feature = "servicectl"))]
        debug_assert!(self.shared.is_none());
        #[cfg(feature = "servicectl")]
        if let Some(directory) = self.shared {
            if let Err(error) =
                crate::host::cgroup::terminate_cgroup(directory, Duration::from_secs(5))
            {
                tracing::error!(error = %format_args!("{error:#}"), "failed to clean shared generation");
            }
            if let Some(worker) = self.worker.take()
                && let Err(error) = waitpid_retry(worker)
            {
                tracing::error!(%error, "failed to reap shared generation worker");
            }
            return;
        }
        if let Some(worker) = self.worker.take() {
            match waitpid(worker, true) {
                Ok(WaitStatus::StillAlive) => {}
                Ok(_) => return,
                Err(error) if error.raw_os_error() == Some(libc::ECHILD) => return,
                Err(error) if kurumi_containerd_abi::process::is_interrupted(&error) => {}
                Err(error) => {
                    tracing::error!(%error, "failed to check generation worker before cleanup");
                    return;
                }
            }
            if self.init.is_some()
                && let Err(error) = kill(worker, Signal::Kill)
                && error.raw_os_error() != Some(libc::ESRCH)
            {
                tracing::error!(%error, "failed to terminate generation worker");
            }
            if let Err(error) = waitpid_retry(worker)
                && error.raw_os_error() != Some(libc::ECHILD)
            {
                tracing::error!(%error, "failed to reap generation worker");
            }
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/runtime/lifecycle/tests.rs"]
mod tests;
