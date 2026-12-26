// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    fs::OpenOptions,
    io,
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd},
        unix::fs::OpenOptionsExt,
    },
};

use crate::syscall::cvt;

pub const OPEN_NOCTTY: i32 = libc::O_NOCTTY;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnixSocketKind {
    Stream,
    Listener,
    Datagram,
}

pub fn unix_socket_kind(fd: BorrowedFd<'_>) -> io::Result<UnixSocketKind> {
    let option = |key: libc::c_int| -> io::Result<libc::c_int> {
        let mut value: libc::c_int = 0;
        let mut len = size_of_val(&value) as libc::socklen_t;
        // SAFETY: all keys below return a single int; length and storage are writable.
        let rc = unsafe {
            libc::getsockopt(
                fd.as_raw_fd(),
                libc::SOL_SOCKET,
                key,
                std::ptr::from_mut(&mut value).cast(),
                &mut len,
            )
        };
        if rc == -1 {
            return Err(io::Error::last_os_error());
        }
        if len as usize != size_of_val(&value) {
            return Err(io::Error::other("invalid socket option length"));
        }
        Ok(value)
    };
    match (
        option(libc::SO_DOMAIN)?,
        option(libc::SO_TYPE)?,
        option(libc::SO_ACCEPTCONN)?,
    ) {
        (libc::AF_UNIX, libc::SOCK_STREAM, 0) => Ok(UnixSocketKind::Stream),
        (libc::AF_UNIX, libc::SOCK_STREAM, 1) => Ok(UnixSocketKind::Listener),
        (libc::AF_UNIX, libc::SOCK_DGRAM, 0) => Ok(UnixSocketKind::Datagram),
        _ => Err(io::Error::other("unexpected socket type")),
    }
}

bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct PollEvents: libc::c_short {
        const READABLE = libc::POLLIN;
        const WRITABLE = libc::POLLOUT;
        const HANGUP = libc::POLLHUP;
        const ERROR = libc::POLLERR;
        const INVALID = libc::POLLNVAL;
    }
}

/// Waits for descriptor events; negative timeouts wait indefinitely.
/// Interrupted waits are returned to the caller without retrying.
pub fn poll<const N: usize>(
    descriptors: [(BorrowedFd<'_>, PollEvents); N],
    timeout_ms: libc::c_int,
) -> io::Result<[PollEvents; N]> {
    let mut descriptors = descriptors.map(|(fd, events)| libc::pollfd {
        fd: fd.as_raw_fd(),
        events: events.bits(),
        revents: 0,
    });
    let count = N
        .try_into()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "too many descriptors to poll"))?;
    // SAFETY: the array holds `count` initialized, writable pollfd values;
    // the borrowed descriptors remain live for this call.
    cvt(unsafe { libc::poll(descriptors.as_mut_ptr(), count, timeout_ms) })?;
    Ok(descriptors.map(|fd| PollEvents::from_bits_retain(fd.revents)))
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct WindowSize {
    pub rows: u16,
    pub columns: u16,
    pub x_pixels: u16,
    pub y_pixels: u16,
}

pub struct PtyPair {
    pub master: OwnedFd,
    pub slave: OwnedFd,
}

struct FsIdentityGuard {
    uid: libc::uid_t,
    gid: libc::gid_t,
}

impl FsIdentityGuard {
    fn enter((uid, gid): (libc::uid_t, libc::gid_t)) -> io::Result<Self> {
        // SAFETY: these calls take scalar IDs and return the calling thread's previous IDs.
        let previous = unsafe {
            Self {
                gid: libc::setfsgid(gid) as libc::gid_t,
                uid: libc::setfsuid(uid) as libc::uid_t,
            }
        };
        // The setters return the old ID even on failure. Never allocate under a partial identity.
        if Self::current() != (uid, gid) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "failed to set PTY filesystem identity",
            ));
        }
        Ok(previous)
    }

    fn current() -> (libc::uid_t, libc::gid_t) {
        // SAFETY: the invalid ID -1 queries each filesystem ID without changing it.
        unsafe {
            (
                libc::setfsuid(libc::uid_t::MAX) as libc::uid_t,
                libc::setfsgid(libc::gid_t::MAX) as libc::gid_t,
            )
        }
    }
}

impl Drop for FsIdentityGuard {
    fn drop(&mut self) {
        // SAFETY: this private guard stays on the thread that saved both IDs.
        unsafe {
            libc::setfsuid(self.uid);
            libc::setfsgid(self.gid);
        }
        // Continuing privileged work with the wrong filesystem credentials is unsafe.
        if Self::current() != (self.uid, self.gid) {
            std::process::abort();
        }
    }
}

/// Allocates a Unix98 PTY, optionally using the supplied filesystem IDs for devpts creation.
pub fn open_pty(
    size: Option<&WindowSize>,
    owner: Option<(libc::uid_t, libc::gid_t)>,
) -> io::Result<PtyPair> {
    #[cfg(target_os = "android")]
    const UNLOCK_REQUEST: libc::Ioctl = libc::_IOW::<libc::c_int>(b'T' as libc::c_uint, 0x31);
    #[cfg(target_os = "android")]
    const PEER_REQUEST: libc::Ioctl = libc::_IO(b'T' as libc::c_uint, 0x41);
    #[cfg(not(target_os = "android"))]
    const UNLOCK_REQUEST: libc::Ioctl = libc::TIOCSPTLCK;
    #[cfg(not(target_os = "android"))]
    const PEER_REQUEST: libc::Ioctl = libc::TIOCGPTPEER;
    let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
    let master = {
        // devpts creates the slave inode during this open, before it is unlocked.
        let _identity = owner.map(FsIdentityGuard::enter).transpose()?;
        OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOCTTY | libc::O_CLOEXEC)
            .open("/dev/ptmx")?
    };
    let unlock = 0;
    // SAFETY: unlock points to a live c_int and master is an open PTY master.
    if unsafe { libc::ioctl(master.as_raw_fd(), UNLOCK_REQUEST, &unlock) } == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: TIOCGPTPEER consumes an integer open flag value and returns a new descriptor.
    let peer = unsafe { libc::ioctl(master.as_raw_fd(), PEER_REQUEST, flags) };
    let slave: OwnedFd = if peer >= 0 {
        // SAFETY: TIOCGPTPEER returned a newly owned descriptor.
        unsafe { OwnedFd::from_raw_fd(peer) }
    } else {
        let path = format!("/dev/pts/{}", pty_number(master.as_fd())?);
        OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOCTTY | libc::O_CLOEXEC)
            .open(path)?
            .into()
    };
    if let Some(size) = size {
        set_terminal_size(slave.as_fd(), size)?;
    }
    Ok(PtyPair {
        master: master.into(),
        slave,
    })
}

pub fn socket_pair() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [-1; 2];
    // SAFETY: fds has room for two descriptors.
    let result = unsafe {
        libc::socketpair(
            libc::AF_UNIX,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC,
            0,
            fds.as_mut_ptr(),
        )
    };
    cvt(result)?;
    // SAFETY: socketpair returned two newly owned descriptors.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

pub fn send_fds(socket: BorrowedFd<'_>, fds: &[RawFd]) -> io::Result<()> {
    let mut byte = b'P';
    let mut vector = libc::iovec {
        iov_base: std::ptr::from_mut(&mut byte).cast(),
        iov_len: 1,
    };
    let space = cmsg_space(fds.len());
    let mut control = vec![0_u8; space];
    // SAFETY: msghdr is a C POD type and zero is a valid initial state.
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &mut vector;
    message.msg_iovlen = 1;
    message.msg_control = control.as_mut_ptr().cast();
    message.msg_controllen = control
        .len()
        .try_into()
        .map_err(|_| io::Error::other("descriptor control buffer is too large"))?;
    // SAFETY: message owns a control buffer large enough for one SCM_RIGHTS header and all fds.
    unsafe {
        let header = libc::CMSG_FIRSTHDR(&message);
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        (*header).cmsg_len = libc::CMSG_LEN(std::mem::size_of_val(fds) as _) as _;
        std::ptr::copy_nonoverlapping(fds.as_ptr(), libc::CMSG_DATA(header).cast(), fds.len());
        message.msg_controllen = (*header).cmsg_len;
        if libc::sendmsg(socket.as_raw_fd(), &message, 0) == -1 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

pub fn receive_fds(socket: BorrowedFd<'_>, count: usize) -> io::Result<Vec<OwnedFd>> {
    let mut byte = 0_u8;
    let mut vector = libc::iovec {
        iov_base: std::ptr::from_mut(&mut byte).cast(),
        iov_len: 1,
    };
    let mut control = vec![0_u8; cmsg_space(count)];
    // SAFETY: msghdr is a C POD type and zero is a valid initial state.
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &mut vector;
    message.msg_iovlen = 1;
    message.msg_control = control.as_mut_ptr().cast();
    message.msg_controllen = control
        .len()
        .try_into()
        .map_err(|_| io::Error::other("descriptor control buffer is too large"))?;
    // SAFETY: all message pointers reference live writable buffers.
    if unsafe { libc::recvmsg(socket.as_raw_fd(), &mut message, libc::MSG_CMSG_CLOEXEC) } == -1 {
        return Err(io::Error::last_os_error());
    }
    let mut descriptors = Vec::new();
    // SAFETY: recvmsg initialized ancillary headers within message's control buffer.
    let mut header = unsafe { libc::CMSG_FIRSTHDR(&message) };
    while !header.is_null() {
        // SAFETY: CMSG_FIRSTHDR/CMSG_NXTHDR only return headers inside the control buffer.
        let (length, level, kind) = unsafe {
            (
                (*header).cmsg_len as usize,
                (*header).cmsg_level,
                (*header).cmsg_type,
            )
        };
        // SAFETY: CMSG_LEN(0) returns the target ABI's ancillary-header size.
        let header_length = unsafe { libc::CMSG_LEN(0) as usize };
        let control_length = usize::try_from(message.msg_controllen)
            .map_err(|_| io::Error::other("descriptor control length does not fit usize"))?;
        if length < header_length || length > control_length {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid descriptor message length",
            ));
        }
        if level == libc::SOL_SOCKET && kind == libc::SCM_RIGHTS {
            let payload = length - header_length;
            if payload % std::mem::size_of::<RawFd>() != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "unaligned descriptor message",
                ));
            }
            let received = payload / std::mem::size_of::<RawFd>();
            // SAFETY: the validated SCM_RIGHTS payload contains `received` RawFd values.
            let raw = unsafe {
                std::slice::from_raw_parts(libc::CMSG_DATA(header).cast::<RawFd>(), received)
            };
            descriptors.extend(raw.iter().map(|fd| {
                // SAFETY: every descriptor in an SCM_RIGHTS payload is newly owned.
                unsafe { OwnedFd::from_raw_fd(*fd) }
            }));
        }
        // SAFETY: message and the current header describe the live control buffer.
        header = unsafe { libc::CMSG_NXTHDR(&message, header) };
    }
    if message.msg_flags & libc::MSG_CTRUNC != 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "truncated descriptor message",
        ));
    }
    if descriptors.len() != count {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unexpected descriptor count",
        ));
    }
    Ok(descriptors)
}

pub fn is_terminal(fd: BorrowedFd<'_>) -> io::Result<bool> {
    // SAFETY: fd remains live.
    let result = unsafe { libc::isatty(fd.as_raw_fd()) };
    if result == 1 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ENOTTY) {
        Ok(false)
    } else {
        Err(error)
    }
}

pub fn set_nonblocking(fd: BorrowedFd<'_>) -> io::Result<()> {
    // SAFETY: fd remains live and fcntl receives valid command arguments.
    let flags = cvt(unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) })?;
    cvt(unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) }).map(drop)
}

pub struct TerminalSettings(libc::termios);

impl Clone for TerminalSettings {
    fn clone(&self) -> Self {
        Self(self.0)
    }
}

pub fn terminal_settings(fd: BorrowedFd<'_>) -> io::Result<TerminalSettings> {
    let mut settings = std::mem::MaybeUninit::uninit();
    // SAFETY: settings points to writable termios storage.
    cvt(unsafe { libc::tcgetattr(fd.as_raw_fd(), settings.as_mut_ptr()) })?;
    // SAFETY: tcgetattr initialized settings.
    Ok(TerminalSettings(unsafe { settings.assume_init() }))
}

pub fn make_raw(settings: &mut TerminalSettings) {
    // SAFETY: settings points to a valid initialized termios value.
    unsafe { libc::cfmakeraw(&mut settings.0) };
}

pub fn set_terminal_settings(fd: BorrowedFd<'_>, settings: &TerminalSettings) -> io::Result<()> {
    // SAFETY: fd is live and settings is initialized.
    cvt(unsafe { libc::tcsetattr(fd.as_raw_fd(), libc::TCSANOW, &settings.0) }).map(drop)
}

pub fn terminal_size(fd: BorrowedFd<'_>) -> io::Result<WindowSize> {
    let mut size = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: size points to writable winsize storage.
    cvt(unsafe { libc::ioctl(fd.as_raw_fd(), libc::TIOCGWINSZ, &mut size) })?;
    Ok(WindowSize {
        rows: size.ws_row,
        columns: size.ws_col,
        x_pixels: size.ws_xpixel,
        y_pixels: size.ws_ypixel,
    })
}

pub fn set_terminal_size(fd: BorrowedFd<'_>, size: &WindowSize) -> io::Result<()> {
    let size = libc::winsize {
        ws_row: size.rows,
        ws_col: size.columns,
        ws_xpixel: size.x_pixels,
        ws_ypixel: size.y_pixels,
    };
    // SAFETY: size points to a readable winsize value.
    cvt(unsafe { libc::ioctl(fd.as_raw_fd(), libc::TIOCSWINSZ, &size) }).map(drop)
}

pub fn set_controlling_terminal(fd: BorrowedFd<'_>) -> io::Result<()> {
    // SAFETY: TIOCSCTTY takes an integer argument and fd remains live.
    cvt(unsafe { libc::ioctl(fd.as_raw_fd(), libc::TIOCSCTTY, 0) }).map(drop)
}

pub fn pty_number(fd: BorrowedFd<'_>) -> io::Result<u32> {
    let mut number = 0_u32;
    #[cfg(target_os = "android")]
    const REQUEST: libc::Ioctl = libc::_IOR::<libc::c_int>(b'T' as libc::c_uint, 0x30);
    #[cfg(not(target_os = "android"))]
    const REQUEST: libc::Ioctl = libc::TIOCGPTN;
    // SAFETY: number points to writable u32 storage.
    cvt(unsafe { libc::ioctl(fd.as_raw_fd(), REQUEST, &mut number) })?;
    Ok(number)
}

fn cmsg_space(count: usize) -> usize {
    // SAFETY: the requested payload is a bounded count of RawFd values.
    unsafe { libc::CMSG_SPACE(std::mem::size_of::<RawFd>() as u32 * count as u32) as usize }
}

#[cfg(test)]
#[path = "../tests/unit/terminal/tests.rs"]
mod tests;

/// Receives exactly count descriptors using the uds crate and takes ownership of them.
pub fn receive_stream_fds(
    socket: &std::os::unix::net::UnixStream,
    count: usize,
) -> io::Result<Vec<OwnedFd>> {
    use uds::UnixStreamExt;
    let mut descriptors = vec![-1; count];
    let mut marker = [0];
    let (bytes, received) = socket.recv_fds(&mut marker, &mut descriptors)?;
    let descriptors: Vec<_> = descriptors
        .into_iter()
        .take(received)
        .map(|fd| {
            // SAFETY: uds returned new SCM_RIGHTS descriptors owned by this receiver.
            unsafe { OwnedFd::from_raw_fd(fd) }
        })
        .collect();
    if bytes != 1 || marker != *b"P" || descriptors.len() != count {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid standard stream descriptors",
        ));
    }
    Ok(descriptors)
}
