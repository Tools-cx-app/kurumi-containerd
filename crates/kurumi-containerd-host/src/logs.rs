// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::fs::{DirBuilder, File};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::os::unix::net::UnixDatagram;
use std::path::Path;
use std::sync::Arc;

use anstyle_parse::state::{Action, State, state_change};
use arc_swap::ArcSwapOption;
use kurumi_containerd_abi::fs::{OPEN_CLOEXEC, OPEN_NOFOLLOW};
use kurumi_containerd_abi::process::effective_uid;

use crate::Result;
use crate::error::{ErrorContext as _, ensure};

#[cfg(target_os = "android")]
const DIRECTORY: &str = "/dev/kurumi";
#[cfg(target_os = "linux")]
const DIRECTORY: &str = "/var/kurumi";
#[cfg(target_os = "linux")]
pub const SOCKET_PATH: &str = const_format::concatcp!(DIRECTORY, "/socket.sock");
const API_TOKEN_PATH: &str = const_format::concatcp!(DIRECTORY, "/api.token");

/// Opens the private host directory for the daemon and API token.
/// # Errors
/// Returns an error if root cannot create or verify the directory.
pub fn socket_directory() -> Result<File> {
    ensure!(
        effective_uid() == 0,
        "the daemon directory requires root privileges"
    );
    let directory = Path::new(DIRECTORY);
    match DirBuilder::new().mode(0o700).create(directory) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => {
            return Err(error).with_context(|| format!("cannot create {}", directory.display()));
        }
    }
    open_directory(directory)
}

/// Validates the existing directory without creating it or taking another lock.
/// # Errors
/// Rejects a replaced directory or insufficiently private permissions.
pub fn validate_socket_directory(lock: &File) -> Result<()> {
    let current = open_directory(Path::new(DIRECTORY))?.metadata()?;
    let inherited = lock.metadata()?;
    ensure!(
        current.dev() == inherited.dev() && current.ino() == inherited.ino(),
        "daemon directory changed"
    );
    Ok(())
}

fn open_directory(directory: &Path) -> Result<File> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | OPEN_NOFOLLOW | OPEN_CLOEXEC)
        .open(directory)
        .with_context(|| format!("cannot open {}", directory.display()))?;
    let metadata = file.metadata()?;
    ensure!(
        metadata.uid() == 0 && metadata.mode().trailing_zeros() >= 6,
        "daemon directory must be private and owned by root: {}",
        directory.display()
    );
    Ok(file)
}

/// # Errors
/// Returns errors when the private daemon directory or token cannot be provisioned.
pub fn api_token_path() -> Result<std::path::PathBuf> {
    let _directory = socket_directory()?;
    match File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(API_TOKEN_PATH)
    {
        Ok(mut file) => {
            writeln!(
                file,
                "{}{}",
                uuid::Uuid::new_v4().simple(),
                uuid::Uuid::new_v4().simple()
            )?;
            file.sync_all()?;
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    Ok(API_TOKEN_PATH.into())
}

static CONSOLE: ArcSwapOption<UnixDatagram> = ArcSwapOption::const_empty();

/// Installs the console channel before the daemon forks any monitors.
///
/// # Errors
/// Returns an error if the channel is already installed.
pub fn set_console_channel(channel: UnixDatagram) -> Result<()> {
    let previous = CONSOLE.compare_and_swap(&None::<Arc<_>>, Some(Arc::new(channel)));
    ensure!(previous.is_none(), "console channel already installed");
    Ok(())
}

pub(crate) struct ConsoleLog {
    channel: Arc<UnixDatagram>,
    record: Vec<u8>,
    prefix_len: usize,
    escape_state: State,
    congested: bool,
}

impl ConsoleLog {
    pub(crate) fn for_container(name: &str) -> Option<Self> {
        CONSOLE.load_full().map(|channel| Self::new(channel, name))
    }

    fn new(channel: Arc<UnixDatagram>, name: &str) -> Self {
        let record = format!("[{name}] ").into_bytes();
        let prefix_len = record.len();
        Self {
            channel,
            record,
            prefix_len,
            escape_state: State::Ground,
            congested: false,
        }
    }

    pub(crate) fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        const MAX_LINE: usize = 16 * 1024;
        self.congested = false;
        for &byte in bytes {
            if self.escape_state != State::Ground || byte == 0x1b {
                let (next, action) = state_change(self.escape_state, byte);
                if next != State::Anywhere {
                    self.escape_state = next;
                }
                if action != Action::Execute {
                    continue;
                }
            }
            self.record.push(byte);
            if byte == b'\n' || self.record.len() - self.prefix_len == MAX_LINE {
                self.flush()?;
            }
        }
        Ok(())
    }

    pub(crate) fn flush(&mut self) -> io::Result<()> {
        if self.record.len() > self.prefix_len {
            if !self.record.ends_with(b"\n") {
                self.record.push(b'\n');
            }
            // Pay at most one socket timeout per PTY read, even for thousands of short lines.
            if !self.congested
                && let Err(error) = self.channel.send(&self.record)
            {
                if error.kind() != io::ErrorKind::WouldBlock {
                    return Err(error);
                }
                self.congested = true;
            }
            self.record.truncate(self.prefix_len);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../tests/unit/logs/tests.rs"]
mod tests;
