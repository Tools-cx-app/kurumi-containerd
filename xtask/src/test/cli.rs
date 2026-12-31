// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    env,
    fs::File,
    io::{self, Read, Seek},
    net::{Ipv4Addr, SocketAddr},
    os::fd::AsFd,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use kurumidroid_abi::{
    process::pidfd_open,
    signal::{Signal, kill},
    terminal::{PollEvents, poll},
};

/// Kill and reap any unfinished client when an assertion or timeout interrupts a case.
pub(super) struct ChildGuard(Child);

impl ChildGuard {
    pub fn spawn(command: &mut Command) -> Result<Self> {
        Ok(Self(
            command
                .spawn()
                .with_context(|| format!("spawn {command:?}"))?,
        ))
    }

    pub fn pid(&self) -> Result<i32> {
        Ok(self.0.id().try_into()?)
    }

    pub fn signal(&self, signal: Signal) -> Result<()> {
        // The child cannot be reaped or its PID reused until we wait for it.
        Ok(kill(self.pid()?, signal)?)
    }

    pub fn wait(&mut self, seconds: u64) -> Result<ExitStatus> {
        let deadline = Instant::now() + Duration::from_secs(seconds);
        // Avoid introducing a polling interval into the lifecycle benchmark.
        let handle = pidfd_open(self.pid()?).ok();
        loop {
            if let Some(status) = self.0.try_wait()? {
                return Ok(status);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            ensure!(
                !remaining.is_zero(),
                "child {} timed out after {seconds}s",
                self.0.id()
            );
            if let Some(handle) = &handle {
                let events = [(handle.as_fd(), PollEvents::READABLE)];
                if let Err(error) = poll(events, remaining.as_millis().try_into()?)
                    && error.kind() != io::ErrorKind::Interrupted
                {
                    return Err(error.into());
                }
            } else {
                thread::sleep(Duration::from_millis(1));
            }
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

pub(super) struct Output {
    pub status: ExitStatus,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    pub fn text(&self) -> String {
        format!("{}{}", self.stdout, self.stderr)
    }

    pub fn expect(&self, code: i32) -> Result<()> {
        ensure!(
            self.status.code() == Some(code),
            "expected exit {code}, got {}\n{}",
            self.status,
            self.text()
        );
        Ok(())
    }

    pub fn failed(&self) -> Result<()> {
        ensure!(
            !self.status.success(),
            "command unexpectedly succeeded\n{}",
            self.text()
        );
        Ok(())
    }
}

fn read_output(mut file: File) -> Result<String> {
    file.rewind()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Separate anonymous files let both streams drain even when the client times out.
pub(super) fn output(command: &mut Command, seconds: u64) -> Result<Output> {
    let stdout = tempfile::tempfile()?;
    let stderr = tempfile::tempfile()?;
    command
        .stdout(stdout.try_clone()?)
        .stderr(stderr.try_clone()?);
    let status = ChildGuard::spawn(command)?
        .wait(seconds)
        .with_context(|| format!("{command:?}"))?;
    Ok(Output {
        status,
        stdout: read_output(stdout)?,
        stderr: read_output(stderr)?,
    })
}

#[derive(Clone)]
pub(super) struct Cli {
    pub binary: PathBuf,
    pub home: PathBuf,
    pub name: Option<String>,
    pub listen: SocketAddr,
    pub timeout: u64,
    pub trace: bool,
}

impl Cli {
    pub fn new(binary: &Path, home: PathBuf) -> Self {
        Self {
            binary: binary.into(),
            home,
            name: None,
            listen: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)),
            timeout: 40,
            trace: false,
        }
    }

    pub fn command(&self, args: &[&str]) -> Command {
        self.configure(Command::new(&self.binary), args)
    }

    pub fn session(&self, args: &[&str]) -> Command {
        let mut command = Command::new("setsid");
        command.arg(&self.binary);
        self.configure(command, args)
    }

    fn configure(&self, mut command: Command, args: &[&str]) -> Command {
        command.env("HOME", &self.home).env("NO_COLOR", "1");
        for (key, _) in env::vars_os() {
            if key.as_encoded_bytes().starts_with(b"KURUMIDROID_API_") {
                command.env_remove(key);
            }
        }
        command.env("KURUMIDROID_API_LISTEN", self.listen.to_string());
        if let Some(name) = &self.name {
            command.arg("--name").arg(name);
        }
        command.args(args).stdin(Stdio::null());
        command
    }

    pub fn output(&self, args: &[&str]) -> Result<Output> {
        let result = output(&mut self.command(args), self.timeout)?;
        if self.trace {
            println!("$ {}\n{}", args.join(" "), result.text());
        }
        Ok(result)
    }

    pub fn run(&self, args: &[&str]) -> Result<String> {
        let result = self.output(args)?;
        result
            .expect(0)
            .with_context(|| format!("{}: {}", self.home.display(), args.join(" ")))?;
        Ok(result.stdout)
    }

    pub fn pid(&self) -> Result<i32> {
        let pid = self.run(&["pid"])?.trim().parse()?;
        ensure!(pid > 1, "invalid init PID {pid}");
        Ok(pid)
    }
}
