// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::sync::Arc;

use arc_swap::ArcSwapOption;
use kurumidroid_abi::fs::anonymous_memory_file;
use kurumidroid_abi::process::{effective_uid, parent_pid};
use kurumidroid_abi::terminal::{receive_fds, send_fds};
use kurumidroid_error::{ErrorContext as _, Result, RuntimeError, ensure};
use rsbinder::{
    BinderResult, Caller, Interface, ParcelFileDescriptor, ProcessState, Status, StatusCode,
    Strong, calling_caller, hub, interface,
};

use crate::{MAX_FRAME, WireRequest, WireRequestRef, read_frame};

pub(crate) const ENDPOINT: &str = "kurumidroid";
pub(crate) const LEGACY_ENDPOINT: &str = "kurumi.containerd";
pub(crate) type Listener = UnixStream;

#[interface(descriptor = "kurumidroid.IIdentity")]
pub trait IIdentity {
    fn confirm(&self, owner: i32) -> BinderResult<()>;
}

#[interface(descriptor = "kurumidroid.IDaemon")]
pub trait IDaemon {
    fn identify(&self, callback: &Strong<dyn IIdentity>) -> BinderResult<()>;
    fn submit(
        &self,
        request: &ParcelFileDescriptor,
        stdio: &[ParcelFileDescriptor],
    ) -> BinderResult<ParcelFileDescriptor>;
}

mod legacy {
    use rsbinder::{BinderResult, ParcelFileDescriptor, Strong, interface};

    #[interface(descriptor = "kurumi.containerd.IIdentity")]
    pub trait IIdentity {
        fn confirm(&self, owner: i32) -> BinderResult<()>;
    }

    #[interface(descriptor = "kurumi.containerd.IDaemon")]
    pub trait IDaemon {
        fn identify(&self, callback: &Strong<dyn IIdentity>) -> BinderResult<()>;
        fn submit(
            &self,
            request: &ParcelFileDescriptor,
            stdio: &[ParcelFileDescriptor],
        ) -> BinderResult<ParcelFileDescriptor>;
    }
}

fn root_caller(caller: Option<&Caller>) -> BinderResult<i32> {
    match caller {
        Some(Caller::Kernel { uid: 0, pid, .. }) if *pid > 0 => Ok(*pid),
        _ => Err(StatusCode::PermissionDenied.into()),
    }
}

#[derive(Clone, Default)]
struct Identity(Arc<ArcSwapOption<i32>>);

impl Interface for Identity {}

impl IIdentity for Identity {
    fn confirm(&self, owner: i32) -> BinderResult<()> {
        self.confirm_from(calling_caller().as_ref(), owner)
    }
}

impl legacy::IIdentity for Identity {
    fn confirm(&self, owner: i32) -> BinderResult<()> {
        self.confirm_from(calling_caller().as_ref(), owner)
    }
}

impl Identity {
    fn confirm_from(&self, caller: Option<&Caller>, owner: i32) -> BinderResult<()> {
        root_caller(caller)?;
        if owner <= 1
            || self
                .0
                .compare_and_swap(&None::<Arc<_>>, Some(Arc::new(owner)))
                .is_some()
        {
            return Err(StatusCode::BadValue.into());
        }
        Ok(())
    }
}

enum DaemonService {
    Current(Strong<dyn IDaemon>),
    Legacy(Strong<dyn legacy::IDaemon>),
}

pub(crate) struct Connection {
    pub pid: i32,
    pub endpoint: &'static str,
    service: DaemonService,
}

pub(crate) fn lookup_primary() -> Result<Option<Connection>> {
    ProcessState::init_default().context("failed to initialize Android Binder")?;
    let Some(service) = hub::try_get_interface::<dyn IDaemon>(ENDPOINT)
        .context("failed to look up kurumidroid in Android ServiceManager")?
    else {
        return Ok(None);
    };
    let identity = Identity::default();
    service
        .identify(&BnIdentity::new_binder(identity.clone()))
        .context("daemon Binder identity check failed")?;
    let pid = *identity
        .0
        .load_full()
        .context("missing root Binder callback")?;
    Ok(Some(Connection {
        pid,
        endpoint: ENDPOINT,
        service: DaemonService::Current(service),
    }))
}

pub(crate) fn lookup_legacy() -> Result<Option<Connection>> {
    ProcessState::init_default().context("failed to initialize Android Binder")?;
    let Some(service) = hub::try_get_interface::<dyn legacy::IDaemon>(LEGACY_ENDPOINT)
        .context("failed to look up kurumi.containerd in Android ServiceManager")?
    else {
        return Ok(None);
    };
    let identity = Identity::default();
    service
        .identify(&legacy::BnIdentity::new_binder(identity.clone()))
        .context("legacy daemon Binder identity check failed")?;
    let pid = *identity
        .0
        .load_full()
        .context("missing root Binder callback")?;
    Ok(Some(Connection {
        pid,
        endpoint: LEGACY_ENDPOINT,
        service: DaemonService::Legacy(service),
    }))
}

impl Connection {
    pub(crate) fn submit_with(
        self,
        wire: &WireRequestRef<'_>,
        streams: [BorrowedFd<'_>; 3],
    ) -> Result<UnixStream> {
        let mut payload = anonymous_memory_file("kurumidroid-request")?;
        wire.write(&mut payload)?;
        payload.rewind()?;
        let stdio = if wire.attach_stdio {
            streams
                .into_iter()
                .map(|fd| fd.try_clone_to_owned().map(ParcelFileDescriptor::new))
                .collect::<io::Result<Vec<_>>>()?
        } else {
            Vec::new()
        };
        let reply = match &self.service {
            DaemonService::Current(service) => service.submit(&payload.into(), &stdio),
            DaemonService::Legacy(service) => service.submit(&payload.into(), &stdio),
        }
        .context("Binder transaction failed")?;
        Ok(UnixStream::from(OwnedFd::from(reply)))
    }
}

struct Daemon {
    owner: i32,
}

impl Interface for Daemon {}

impl IDaemon for Daemon {
    fn identify(&self, callback: &Strong<dyn IIdentity>) -> BinderResult<()> {
        root_caller(calling_caller().as_ref())?;
        callback.confirm(self.owner)
    }

    fn submit(
        &self,
        request: &ParcelFileDescriptor,
        stdio: &[ParcelFileDescriptor],
    ) -> BinderResult<ParcelFileDescriptor> {
        let pid = root_caller(calling_caller().as_ref())?;
        forward(io::stdout().lock().as_fd(), pid, request, stdio)
            .map(ParcelFileDescriptor::new)
            .map_err(|error| Status::new_service_specific_error(1, Some(error.to_string())))
    }
}

fn forward(
    control: BorrowedFd<'_>,
    pid: i32,
    request: &ParcelFileDescriptor,
    stdio: &[ParcelFileDescriptor],
) -> Result<UnixStream> {
    ensure!(matches!(stdio.len(), 0 | 3), "invalid Binder stdio count");
    let (mut client, worker) = UnixStream::pair()?;
    client.write_all(&pid.to_be_bytes())?;
    client.write_all(&[u8::try_from(stdio.len())?])?;
    let mut descriptors = vec![request.as_raw_fd()];
    descriptors.extend(stdio.iter().map(AsRawFd::as_raw_fd));
    send_fds(client.as_fd(), &descriptors)?;
    send_fds(control, &[worker.as_raw_fd()])?;
    Ok(client)
}

/// Runs the Binder pool in a separate child of the single-threaded daemon.
///
/// # Errors
/// Returns registration, privilege or parent control channel failures.
pub fn serve_binder() -> Result<()> {
    let owner = parent_pid();
    ensure!(
        effective_uid() == 0 && owner > 1,
        "Binder frontend requires a root daemon"
    );
    tracing_subscriber::fmt()
        .with_max_level(tracing::level_filters::LevelFilter::INFO)
        .with_target(false)
        .with_ansi(false)
        .with_writer(io::stderr)
        .try_init()
        .map_err(|error| {
            RuntimeError::Message(format!("failed to initialize Binder logging: {error}"))
        })?;
    ProcessState::init_default().context("failed to initialize Android Binder")?;
    ProcessState::try_start_thread_pool().context("failed to start Binder threads")?;
    {
        let mut control = io::stdout().lock();
        hub::add_service(ENDPOINT, BnDaemon::new_binder(Daemon { owner }))
            .context("failed to register kurumidroid with Android ServiceManager")?;
        control.write_all(b"R")?;
        control.flush()?;
    }
    ensure!(
        io::stdin().read(&mut [0])? == 0,
        "unexpected daemon control message"
    );
    Ok(())
}

pub(crate) fn accept(listener: &Listener) -> Result<Option<(UnixStream, Option<u32>)>> {
    let mut descriptors =
        receive_fds(listener.as_fd(), 1).context("Binder frontend disconnected")?;
    let mut stream = UnixStream::from(descriptors.pop().context("missing Binder reply channel")?);
    let mut pid = [0; 4];
    stream.read_exact(&mut pid)?;
    Ok(Some((stream, Some(u32::from_be_bytes(pid)))))
}

pub(crate) fn read_request(mut stream: &UnixStream) -> Result<(WireRequest, Vec<OwnedFd>)> {
    let mut count = [0];
    stream.read_exact(&mut count)?;
    ensure!(matches!(count[0], 0 | 3), "invalid Binder stdio count");
    let mut descriptors = receive_fds(stream.as_fd(), 1 + usize::from(count[0]))?;
    let payload = File::from(descriptors.remove(0));
    let metadata = payload.metadata()?;
    ensure!(
        metadata.is_file() && metadata.len() <= u64::try_from(MAX_FRAME + 4)?,
        "invalid Binder payload"
    );
    let wire: WireRequest = read_frame(payload)?;
    ensure!(
        wire.attach_stdio == (count[0] == 3),
        "inconsistent Binder stdio"
    );
    Ok((wire, descriptors))
}

#[cfg(test)]
#[path = "../tests/unit/binder/tests.rs"]
mod tests;
