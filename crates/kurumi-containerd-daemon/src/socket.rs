use std::fs::{self, Permissions};
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;

use kurumi_containerd_abi::terminal::receive_stream_fds;
use kurumi_containerd_error::{ErrorContext as _, Result, ensure};
use uds::UnixStreamExt;

use crate::{SOCKET_PATH, WireRequest, WireRequestRef, read_frame, write_frame};

pub(crate) const ENDPOINT: &str = SOCKET_PATH;
pub(crate) type Listener = UnixListener;

pub(crate) struct Connection {
    pub pid: i32,
    stream: UnixStream,
}

pub(crate) fn lookup() -> Result<Option<Connection>> {
    let stream = match UnixStream::connect(SOCKET_PATH) {
        Ok(stream) => stream,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(None);
        }
        Err(error) => {
            return Err(error).with_context(|| format!("failed to connect to {SOCKET_PATH}"));
        }
    };
    let peer = stream.initial_peer_credentials()?;
    ensure!(peer.euid() == 0, "daemon socket peer is not root");
    let pid = peer.pid().context("daemon peer PID is unavailable")?;
    Ok(Some(Connection {
        pid: i32::try_from(pid.get())?,
        stream,
    }))
}

impl Connection {
    pub(crate) fn submit(self, wire: &WireRequestRef<'_>) -> Result<UnixStream> {
        write_frame(&self.stream, wire)?;
        if wire.attach_stdio {
            let sent = self
                .stream
                .send_fds(
                    b"P",
                    &[
                        io::stdin().as_raw_fd(),
                        io::stdout().as_raw_fd(),
                        io::stderr().as_raw_fd(),
                    ],
                )
                .context("failed to send command stdio to daemon")?;
            ensure!(sent == 1, "failed to send standard stream marker");
        }
        Ok(self.stream)
    }
}

pub(crate) fn bind() -> Result<Option<Listener>> {
    let path = Path::new(SOCKET_PATH);
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(
                metadata.file_type().is_socket() && metadata.uid() == 0,
                "refusing to replace unexpected socket path {}",
                path.display()
            );
            match UnixStream::connect(path) {
                Ok(_) => return Ok(None),
                Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => {
                    fs::remove_file(path)?;
                }
                Err(error) => return Err(error).context("failed to probe existing daemon socket"),
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let listener = UnixListener::bind(path)?;
    fs::set_permissions(path, Permissions::from_mode(0o600))?;
    Ok(Some(listener))
}

pub(crate) fn accept(listener: &Listener) -> Result<Option<(UnixStream, Option<u32>)>> {
    let (stream, _) = listener.accept()?;
    let credentials = stream.initial_peer_credentials()?;
    let client_pid = credentials.pid().map(std::num::NonZeroU32::get);
    if credentials.euid() != 0 {
        tracing::warn!(client_pid, uid = credentials.euid(), "request rejected");
        return Ok(None);
    }
    Ok(Some((stream, client_pid)))
}

pub(crate) fn read_request(stream: &UnixStream) -> Result<(WireRequest, Vec<OwnedFd>)> {
    let wire: WireRequest = read_frame(stream)?;
    let stdio = if wire.attach_stdio {
        receive_stream_fds(stream, 3)?
    } else {
        Vec::new()
    };
    Ok((wire, stdio))
}
