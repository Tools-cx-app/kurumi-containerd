// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

//! Explicit descriptor inheritance for single-threaded program replacement.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CString;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::{fs, io, ptr};

use crate::syscall::{cvt, cvt_long};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
    ReadWrite,
}

pub fn access(fd: BorrowedFd<'_>) -> io::Result<Access> {
    // SAFETY: F_GETFL takes no additional arguments, and fd remains live.
    let flags = cvt(unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) })?;
    match flags & (libc::O_ACCMODE | libc::O_PATH) {
        libc::O_RDONLY => Ok(Access::Read),
        libc::O_WRONLY => Ok(Access::Write),
        libc::O_RDWR => Ok(Access::ReadWrite),
        _ => Err(io::Error::other("invalid descriptor access mode")),
    }
}

fn flags(fd: RawFd) -> io::Result<libc::c_int> {
    // SAFETY: F_GETFD only queries the descriptor number.
    cvt(unsafe { libc::fcntl(fd, libc::F_GETFD) })
}

fn set_flags(fd: RawFd, value: libc::c_int) -> io::Result<()> {
    // SAFETY: F_SETFD takes only integer descriptor flags.
    cvt(unsafe { libc::fcntl(fd, libc::F_SETFD, value) }).map(drop)
}

fn descriptors() -> io::Result<Vec<RawFd>> {
    let mut result = Vec::new();
    for entry in fs::read_dir("/proc/self/fd")? {
        let fd: RawFd = entry?
            .file_name()
            .to_string_lossy()
            .parse()
            .map_err(io::Error::other)?;
        if fd > libc::STDERR_FILENO {
            result.push(fd);
        }
    }
    Ok(result)
}

/// Claims only descriptors explicitly left open across exec, restoring CLOEXEC.
///
/// # Safety
/// Call once at process entry, single-threaded, before taking ownership of any
/// inherited non-standard descriptor. No other code may use or close them.
pub unsafe fn take_inherited() -> io::Result<BTreeMap<RawFd, OwnedFd>> {
    let mut files = BTreeMap::new();
    for fd in descriptors()? {
        match flags(fd) {
            Ok(old) if old & libc::FD_CLOEXEC == 0 => {
                set_flags(fd, old | libc::FD_CLOEXEC)?;
                // SAFETY: fcntl confirmed this descriptor is live, and the caller
                // guarantees exclusive ownership. procfs lists each number once.
                files.insert(fd, unsafe { OwnedFd::from_raw_fd(fd) });
            }
            Ok(_) => (),
            // The directory descriptor closed at the end of descriptors().
            Err(error) if error.raw_os_error() == Some(libc::EBADF) => (),
            Err(error) => return Err(error),
        }
    }
    Ok(files)
}

#[derive(Default)]
struct RestoreFlags(Vec<(RawFd, libc::c_int)>);

impl Drop for RestoreFlags {
    fn drop(&mut self) {
        for &(fd, old) in &self.0 {
            let _ = set_flags(fd, old);
        }
    }
}

/// Executes a pinned image, passing only stdio and the named descriptors.
/// Unlike container exec, a failed attempt must restore the original FD table.
///
/// # Safety
/// The process must be single-threaded and no signal handler may change the FD table.
pub unsafe fn exec_image(
    image: BorrowedFd<'_>,
    arguments: &[CString],
    environment: &[CString],
    keep: &[BorrowedFd<'_>],
) -> io::Result<()> {
    let pointers = |values: &[CString]| {
        values
            .iter()
            .map(|value| value.as_ptr())
            .chain([ptr::null()])
            .collect::<Vec<_>>()
    };
    let argv = pointers(arguments);
    let envp = pointers(environment);
    let mut allowed = keep.iter().map(AsRawFd::as_raw_fd).collect::<BTreeSet<_>>();
    if allowed.len() != keep.len() {
        return Err(io::Error::other("duplicate inherited descriptor"));
    }
    let mut restore = RestoreFlags::default();
    for fd in descriptors()? {
        let old = match flags(fd) {
            Err(error) if error.raw_os_error() == Some(libc::EBADF) => continue,
            result => result?,
        };
        let new = if allowed.remove(&fd) {
            old & !libc::FD_CLOEXEC
        } else {
            old | libc::FD_CLOEXEC
        };
        if new != old {
            restore.0.push((fd, old));
            set_flags(fd, new)?;
        }
    }
    if !allowed.is_empty() {
        return Err(io::Error::other("missing inherited descriptor"));
    }
    // SAFETY: the image stays borrowed, the empty path selects that file, and
    // both pointer arrays and their NUL-terminated strings outlive the syscall.
    cvt_long(unsafe {
        libc::syscall(
            libc::SYS_execveat,
            image.as_raw_fd(),
            c"".as_ptr(),
            argv.as_ptr(),
            envp.as_ptr(),
            libc::AT_EMPTY_PATH,
        )
    })
    .map(drop)
}
