// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    ffi::{CStr, CString, OsString},
    fs::{File, OpenOptions},
    io,
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd},
        unix::{ffi::OsStringExt, fs::OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

use crate::syscall::{cvt, path_cstring};

pub const OPEN_CLOEXEC: i32 = libc::O_CLOEXEC;
pub const OPEN_NOFOLLOW: i32 = libc::O_NOFOLLOW;
pub const OPEN_NONBLOCK: i32 = libc::O_NONBLOCK;

const LOOP_ATTACH_ATTEMPTS: usize = 8;

#[derive(Clone, Copy)]
pub enum OpenAt {
    Directory,
    Read,
    ReadNonblocking,
    Truncate,
    CreateOrTruncate,
}

/// Opens one entry without following symlinks. `.` and `..` are allowed.
pub fn open_at(directory: BorrowedFd<'_>, path: &Path, access: OpenAt) -> io::Result<File> {
    let path = entry_name(path)?;
    let flags = match access {
        OpenAt::Directory => libc::O_RDONLY | libc::O_DIRECTORY,
        OpenAt::Read => libc::O_RDONLY,
        OpenAt::ReadNonblocking => libc::O_RDONLY | libc::O_NONBLOCK,
        OpenAt::Truncate => libc::O_WRONLY | libc::O_TRUNC,
        OpenAt::CreateOrTruncate => libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC,
    } | libc::O_NOFOLLOW
        | libc::O_CLOEXEC;
    // SAFETY: the directory and string remain live. The variadic mode is promoted
    // to int even on 32-bit Android, where mode_t is only 16 bits.
    let fd = cvt(unsafe { libc::openat(directory.as_raw_fd(), path.as_ptr(), flags, 0o666) })?;
    // SAFETY: successful openat returns a new descriptor owned by this File.
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn entry_name(path: &Path) -> io::Result<CString> {
    if path.as_os_str().as_encoded_bytes().contains(&b'/') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a single entry name",
        ));
    }
    path_cstring(path)
}

/// Creates a directory entry relative to an open directory.
pub fn create_directory_at(
    directory: BorrowedFd<'_>,
    path: &Path,
    mode: libc::mode_t,
) -> io::Result<()> {
    let path = entry_name(path)?;
    // SAFETY: directory remains live and path is a live NUL-terminated string.
    cvt(unsafe { libc::mkdirat(directory.as_raw_fd(), path.as_ptr(), mode) }).map(drop)
}

/// Removes an empty directory relative to an open directory.
pub fn remove_directory_at(directory: BorrowedFd<'_>, path: &Path) -> io::Result<()> {
    let path = entry_name(path)?;
    // SAFETY: directory remains live, path is NUL-terminated, and AT_REMOVEDIR requests rmdir semantics.
    cvt(unsafe { libc::unlinkat(directory.as_raw_fd(), path.as_ptr(), libc::AT_REMOVEDIR) })
        .map(drop)
}

/// Lists possible child directories. Open each candidate with `OpenAt::Directory`
/// to handle filesystems without `d_type` and entries replaced during the scan.
pub fn child_directories(directory: BorrowedFd<'_>) -> io::Result<Vec<(OsString, u64)>> {
    // A duplicate would share the caller's directory offset across scans.
    let file = open_at(directory, Path::new("."), OpenAt::Directory)?;
    // SAFETY: file owns a newly opened directory, transferred only on success.
    let stream = unsafe { libc::fdopendir(file.as_raw_fd()) };
    if stream.is_null() {
        return Err(io::Error::last_os_error());
    }
    std::mem::forget(file);
    // SAFETY: libc supplies the calling thread's errno slot for this synchronous scan.
    #[cfg(target_os = "android")]
    let errno = unsafe { libc::__errno() };
    #[cfg(not(target_os = "android"))]
    let errno = unsafe { libc::__errno_location() };
    let mut entries = Vec::new();
    loop {
        // SAFETY: this thread owns the stream and errno. Null means EOF only if errno is zero.
        let entry = unsafe {
            *errno = 0;
            libc::readdir64(stream)
        };
        if entry.is_null() {
            // SAFETY: save errno before releasing the stream and its descriptor exactly once.
            let error = unsafe { *errno };
            let closed = unsafe { libc::closedir(stream) };
            if error != 0 {
                return Err(io::Error::from_raw_os_error(error));
            }
            cvt(closed)?;
            return Ok(entries);
        }
        // SAFETY: the record contains these fields and a terminating NUL until
        // the next readdir64. Its storage may be shorter than a full dirent64.
        let (kind, ino, name) = unsafe {
            (
                (*entry).d_type,
                (*entry).d_ino,
                CStr::from_ptr((&raw const (*entry).d_name).cast()),
            )
        };
        if matches!(kind, libc::DT_DIR | libc::DT_UNKNOWN)
            && !matches!(name.to_bytes(), b"." | b"..")
        {
            entries.push((OsString::from_vec(name.to_bytes().to_vec()), ino));
        }
    }
}

fn filesystem_magic(stat: &libc::statfs) -> i64 {
    // Bionic and musl use an unsigned word. Widen it before reinterpreting
    // the bits so a 32-bit magic with its high bit set stays positive.
    #[cfg(any(target_os = "android", target_env = "musl"))]
    {
        u64::from(stat.f_type).cast_signed()
    }
    #[cfg(not(any(target_os = "android", target_env = "musl")))]
    {
        i64::from(stat.f_type)
    }
}

/// Returns the filesystem magic for an open file or directory.
pub fn filesystem_type_fd(fd: BorrowedFd<'_>) -> io::Result<i64> {
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: fd is live and stat provides writable storage for the target's struct statfs.
    cvt(unsafe { libc::fstatfs(fd.as_raw_fd(), stat.as_mut_ptr()) })?;
    // SAFETY: successful fstatfs initialized the structure.
    let stat = unsafe { stat.assume_init() };
    Ok(filesystem_magic(&stat))
}

/// Returns the mount ID from mountinfo for an open file or directory.
pub fn mount_id(fd: BorrowedFd<'_>) -> io::Result<u64> {
    // Linux UAPI statx is not exported by libc on every musl target.
    #[repr(C)]
    struct Statx {
        mask: u32,
        before_mount_id: [u8; 140],
        mount_id: u64,
        remaining: [u8; 104],
    }
    const STATX_MNT_ID: u32 = 0x1000;
    let mut stat = std::mem::MaybeUninit::<Statx>::zeroed();
    // SAFETY: fd is live, the empty path is NUL-terminated, and stat is writable
    // storage matching the Linux UAPI statx layout (256 bytes, mount_id at byte 144).
    let result = unsafe {
        libc::syscall(
            libc::SYS_statx,
            fd.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH,
            STATX_MNT_ID,
            stat.as_mut_ptr(),
        )
    };
    if result == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful statx initialized the structure.
    let stat = unsafe { stat.assume_init() };
    if stat.mask & STATX_MNT_ID == 0 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "kernel did not return STATX_MNT_ID",
        ));
    }
    Ok(stat.mount_id)
}

/// Changes the owner and group of an open file or directory.
pub fn set_file_owner(
    fd: BorrowedFd<'_>,
    owner: libc::uid_t,
    group: libc::gid_t,
) -> io::Result<()> {
    // SAFETY: fd remains live and fchown changes ownership through the descriptor.
    cvt(unsafe { libc::fchown(fd.as_raw_fd(), owner, group) }).map(drop)
}

bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct MountFlags: libc::c_ulong {
        const BIND = libc::MS_BIND;
        const DIRSYNC = libc::MS_DIRSYNC;
        const NODEV = libc::MS_NODEV;
        const NODIRATIME = libc::MS_NODIRATIME;
        const NOATIME = libc::MS_NOATIME;
        const NOEXEC = libc::MS_NOEXEC;
        const NOSUID = libc::MS_NOSUID;
        const RELATIME = libc::MS_RELATIME;
        const STRICTATIME = libc::MS_STRICTATIME;
        const NOSYMFOLLOW = libc::MS_NOSYMFOLLOW;
        const PRIVATE = libc::MS_PRIVATE;
        const RDONLY = libc::MS_RDONLY;
        const REC = libc::MS_REC;
        const REMOUNT = libc::MS_REMOUNT;
        const SHARED = libc::MS_SHARED;
    }
}

impl MountFlags {
    pub const EMPTY: Self = Self::empty();
}

pub fn mount(
    source: Option<&Path>,
    target: &Path,
    filesystem: Option<&str>,
    flags: MountFlags,
    data: Option<&str>,
) -> io::Result<()> {
    let source = source.map(path_cstring).transpose()?;
    let target = path_cstring(target)?;
    let filesystem = filesystem
        .map(CString::new)
        .transpose()
        .map_err(io::Error::other)?;
    let data = data
        .map(CString::new)
        .transpose()
        .map_err(io::Error::other)?;
    // SAFETY: each optional pointer is null or points to a live NUL-terminated string.
    let result = unsafe {
        libc::mount(
            source
                .as_ref()
                .map_or(std::ptr::null(), |value| value.as_ptr()),
            target.as_ptr(),
            filesystem
                .as_ref()
                .map_or(std::ptr::null(), |value| value.as_ptr()),
            flags.bits(),
            data.as_ref()
                .map_or(std::ptr::null(), |value| value.as_ptr().cast()),
        )
    };
    cvt(result).map(drop)
}

pub fn unmount(path: &Path, detach: bool) -> io::Result<()> {
    let path = path_cstring(path)?;
    // SAFETY: path is NUL-terminated and flags is a valid umount2 bitmask.
    cvt(unsafe { libc::umount2(path.as_ptr(), if detach { libc::MNT_DETACH } else { 0 }) })
        .map(drop)
}

/// Makes a mount and its submounts read-only.
///
/// Preserves other mount attributes. Returns an error on kernels without
/// `mount_setattr` (Linux before 5.12) rather than leaving writable submounts.
pub fn make_mount_tree_read_only(path: &Path) -> io::Result<()> {
    let path = path_cstring(path)?;
    // Linux UAPI mount_attr consists of four __u64 fields on every ABI,
    // including 32-bit Android where libc does not export this structure.
    #[repr(C)]
    struct MountAttributes {
        attr_set: u64,
        attr_clr: u64,
        propagation: u64,
        userns_fd: u64,
    }
    const MOUNT_ATTR_RDONLY: u64 = 1;
    let attributes = MountAttributes {
        attr_set: MOUNT_ATTR_RDONLY,
        attr_clr: 0,
        propagation: 0,
        userns_fd: 0,
    };
    // SAFETY: path is NUL-terminated, attributes matches the kernel UAPI layout,
    // and both remain live for the synchronous call. Flags and size use ABI types.
    let result = unsafe {
        libc::syscall(
            libc::SYS_mount_setattr,
            libc::AT_FDCWD,
            path.as_ptr(),
            libc::AT_RECURSIVE as libc::c_uint,
            &raw const attributes,
            std::mem::size_of::<MountAttributes>(),
        )
    };
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub fn filesystem_type(path: &Path) -> io::Result<i64> {
    let path = path_cstring(path)?;
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: path is NUL-terminated and stat points to writable storage.
    cvt(unsafe { libc::statfs(path.as_ptr(), stat.as_mut_ptr()) })?;
    // SAFETY: statfs succeeded and initialized stat.
    let stat = unsafe { stat.assume_init() };
    Ok(filesystem_magic(&stat))
}

pub const TMPFS_MAGIC: i64 = 0x0102_1994;

#[repr(C)]
struct LoopInfo64 {
    device: u64,
    inode: u64,
    rdevice: u64,
    offset: u64,
    size_limit: u64,
    number: u32,
    encrypt_type: u32,
    encrypt_key_size: u32,
    flags: u32,
    file_name: [u8; 64],
    crypt_name: [u8; 64],
    encrypt_key: [u8; 32],
    init: [u64; 2],
}

const LOOP_SET_FD: libc::Ioctl = 0x4c00;
const LOOP_CLR_FD: libc::Ioctl = 0x4c01;
const LOOP_SET_STATUS64: libc::Ioctl = 0x4c04;
const LOOP_CTL_GET_FREE: libc::Ioctl = 0x4c82;
const LO_FLAGS_AUTOCLEAR: u32 = 4;

pub struct LoopController {
    file: File,
}

impl LoopController {
    pub fn open() -> io::Result<Self> {
        OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_CLOEXEC)
            .open("/dev/loop-control")
            .map(|file| Self { file })
    }

    pub fn attach(&self, backing_path: &Path) -> io::Result<LoopDevice> {
        for _ in 0..LOOP_ATTACH_ATTEMPTS {
            let index = loop_control_get_free(self.file.as_fd())?;
            let path = [
                PathBuf::from(format!("/dev/loop{index}")),
                PathBuf::from(format!("/dev/block/loop{index}")),
            ]
            .into_iter()
            .find(|candidate| candidate.exists())
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "loop device node is unavailable")
            })?;
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(libc::O_CLOEXEC)
                .open(&path)?;
            let backing = OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
                .open(backing_path)?;
            match configure_loop_device(file.as_fd(), backing.as_fd(), backing_path) {
                Ok(()) => {
                    return Ok(LoopDevice {
                        file,
                        path,
                        attached: true,
                    });
                }
                Err(error) => {
                    if error.raw_os_error() != Some(libc::EBUSY) {
                        return Err(error);
                    }
                }
            }
        }
        Err(io::Error::from_raw_os_error(libc::EBUSY))
    }
}

pub struct LoopDevice {
    file: File,
    path: PathBuf,
    attached: bool,
}

impl LoopDevice {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn clear(&mut self) -> io::Result<()> {
        if self.attached {
            clear_loop_device(self.file.as_fd())?;
            self.attached = false;
        }
        Ok(())
    }
}

impl Drop for LoopDevice {
    fn drop(&mut self) {
        let _ = self.clear();
    }
}

pub fn loop_control_get_free(fd: BorrowedFd<'_>) -> io::Result<i32> {
    // SAFETY: LOOP_CTL_GET_FREE takes no variadic argument and fd remains live.
    let result = unsafe { libc::ioctl(fd.as_raw_fd(), LOOP_CTL_GET_FREE) };
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

pub fn configure_loop_device(
    device: BorrowedFd<'_>,
    backing: BorrowedFd<'_>,
    backing_path: &Path,
) -> io::Result<()> {
    // SAFETY: both descriptors remain live and LOOP_SET_FD consumes the integer fd value.
    if unsafe { libc::ioctl(device.as_raw_fd(), LOOP_SET_FD, backing.as_raw_fd()) } == -1 {
        return Err(io::Error::last_os_error());
    }
    let mut info = LoopInfo64 {
        device: 0,
        inode: 0,
        rdevice: 0,
        offset: 0,
        size_limit: 0,
        number: 0,
        encrypt_type: 0,
        encrypt_key_size: 0,
        flags: LO_FLAGS_AUTOCLEAR,
        file_name: [0; 64],
        crypt_name: [0; 64],
        encrypt_key: [0; 32],
        init: [0; 2],
    };
    let name = backing_path.as_os_str().as_encoded_bytes();
    let length = name.len().min(info.file_name.len() - 1);
    info.file_name[..length].copy_from_slice(&name[..length]);
    // SAFETY: info exactly matches Linux's loop_info64 layout on every CI ABI.
    if unsafe { libc::ioctl(device.as_raw_fd(), LOOP_SET_STATUS64, &info) } == -1 {
        let error = io::Error::last_os_error();
        let _ = clear_loop_device(device);
        return Err(error);
    }
    Ok(())
}

pub fn clear_loop_device(fd: BorrowedFd<'_>) -> io::Result<()> {
    // SAFETY: LOOP_CLR_FD takes no variadic argument and fd remains live.
    cvt(unsafe { libc::ioctl(fd.as_raw_fd(), LOOP_CLR_FD) }).map(drop)
}

pub fn rename_exchange(left: &Path, right: &Path) -> io::Result<()> {
    let left = path_cstring(left)?;
    let right = path_cstring(right)?;
    // SAFETY: both paths are live NUL-terminated strings and flags is valid for renameat2.
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            left.as_ptr(),
            libc::AT_FDCWD,
            right.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    };
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub fn sync_filesystem(fd: BorrowedFd<'_>) -> io::Result<()> {
    // SAFETY: SYS_syncfs accepts one live file descriptor and does not retain it.
    let result = unsafe { libc::syscall(libc::SYS_syncfs, fd.as_raw_fd()) };
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Returns the owner of the open file without resolving a pathname.
pub fn file_owner(fd: BorrowedFd<'_>) -> io::Result<(libc::uid_t, libc::gid_t)> {
    let mut stat = std::mem::MaybeUninit::uninit();
    // SAFETY: fd is live and stat provides writable storage for the target's struct stat.
    cvt(unsafe { libc::fstat(fd.as_raw_fd(), stat.as_mut_ptr()) })?;
    // SAFETY: a successful fstat initialized the structure.
    let stat = unsafe { stat.assume_init() };
    Ok((stat.st_uid, stat.st_gid))
}

pub fn set_file_mode(fd: BorrowedFd<'_>, mode: u32) -> io::Result<()> {
    let mode = libc::mode_t::try_from(mode)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "file mode exceeds mode_t"))?;
    // SAFETY: fd remains live and mode has the target's exact mode_t type.
    cvt(unsafe { libc::fchmod(fd.as_raw_fd(), mode) }).map(drop)
}

#[cfg(test)]
#[path = "../tests/unit/fs/tests.rs"]
mod tests;

/// Creates a close-on-exec anonymous memory file with no directory entry.
pub fn anonymous_memory_file(name: &str) -> io::Result<File> {
    memory_file(name, libc::MFD_CLOEXEC)
}

const IMMUTABLE: libc::c_int =
    libc::F_SEAL_SEAL | libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_WRITE;

fn seal_memory_file(file: File, seals: libc::c_int) -> io::Result<File> {
    // SAFETY: the live memfd supports sealing and the mask contains only seal bits.
    cvt(unsafe { libc::fcntl(file.as_raw_fd(), libc::F_ADD_SEALS, seals) })?;
    Ok(file)
}

/// Keeps the file writable and resizable while preventing further seals.
pub fn writable_memory_file(name: &str) -> io::Result<File> {
    let file = memory_file(name, libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING)?;
    seal_memory_file(file, libc::F_SEAL_SEAL)
}

/// Publishes an immutable memory file, readable at offset zero.
pub fn sealed_memory_file(name: &str, bytes: &[u8]) -> io::Result<File> {
    use std::io::{Seek, Write};
    let mut file = memory_file(name, libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING)?;
    file.write_all(bytes)?;
    file.rewind()?;
    seal_memory_file(file, IMMUTABLE)
}

fn valid_memory_seals(seals: libc::c_int, immutable: bool) -> bool {
    if immutable {
        return seals & IMMUTABLE == IMMUTABLE;
    }
    // With vm.memfd_noexec=1 older daemons got F_SEAL_EXEC instead of
    // F_SEAL_SEAL. Neither seal restricts writes or resizing.
    seals != 0 && seals & !(libc::F_SEAL_SEAL | libc::F_SEAL_EXEC) == 0
}

/// Checks for a named anonymous memory file with the requested sealing policy.
pub fn check_memory_file(file: &File, name: &str, immutable: bool) -> io::Result<()> {
    let fd = file.as_raw_fd();
    // SAFETY: F_GET_SEALS only queries the live descriptor.
    let seals = cvt(unsafe { libc::fcntl(fd, libc::F_GET_SEALS) })?;
    let target = std::fs::read_link(format!("/proc/self/fd/{fd}"))?;
    if file.metadata()?.is_file()
        && target == Path::new(&format!("/memfd:{name} (deleted)"))
        && valid_memory_seals(seals, immutable)
    {
        Ok(())
    } else {
        Err(io::Error::other(format!("invalid memory file: {name}")))
    }
}

fn memory_file(name: &str, flags: libc::c_uint) -> io::Result<File> {
    let name = CString::new(name)?;
    // SAFETY: name is a live NUL-terminated string and the flags match the kernel ABI.
    // Calling the syscall also supports Android API levels without the libc symbol.
    let fd = unsafe { libc::syscall(libc::SYS_memfd_create, name.as_ptr(), flags) };
    if fd == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a successful memfd_create returns a new, exclusively owned descriptor.
    Ok(unsafe { File::from_raw_fd(fd as libc::c_int) })
}
