// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    fs::{self, DirBuilder, File},
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    os::{
        fd::AsFd,
        unix::{fs::DirBuilderExt, net::UnixStream},
    },
    path::{Path, PathBuf},
    process::{self, Stdio},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use kurumidroid_abi::{
    fs::{MountFlags, mount},
    process::pidfd_open,
    signal::{Signal, pidfd_send_signal},
};
use serde_json::{Value, json};
use uds::UnixStreamExt;

use super::{
    ChildGuard, Cli, SOCKET, SOCKET_DIR, compile, live, stat, wait_file, wait_for, write_registry,
};

pub(super) mod live_reload;
mod migration;

const API_TOKEN_PATH: &str = const_format::concatcp!(SOCKET_DIR, "/api.token");
const STDERR_MARKER: &str = "background stderr marker";

fn daemon_pid() -> Result<i32> {
    let peer = UnixStream::connect(SOCKET)?.initial_peer_credentials()?;
    ensure!(peer.euid() == 0, "expected a root daemon");
    let pid = peer.pid().context("missing daemon peer PID")?.get();
    ensure!(pid > 1, "invalid daemon PID");
    Ok(pid.try_into()?)
}

fn signal_daemon(pid: i32, signal: Signal) -> Result<()> {
    let handle = pidfd_open(pid)?;
    ensure!(daemon_pid()? == pid, "daemon peer changed");
    Ok(pidfd_send_signal(handle.as_fd(), signal.into())?)
}

fn detached() -> Result<i32> {
    let pid = daemon_pid()?;
    let info = stat(pid)?.context("daemon disappeared")?;
    ensure!(
        info.ppid == 1 && info.tty_nr == 0 && info.session != pid,
        "daemon {pid} failed to detach"
    );
    for fd in 0..3 {
        ensure!(fs::read_link(format!("/proc/{pid}/fd/{fd}"))? == Path::new("/dev/null"));
    }
    Ok(pid)
}

fn no_log_files() -> Result<()> {
    for entry in fs::read_dir(SOCKET_DIR)? {
        let path = entry?.path();
        ensure!(
            path.extension().is_none_or(|ext| ext != "log"),
            "unexpected log file {}",
            path.display()
        );
    }
    Ok(())
}

fn lifecycle_lock(pid: i32) -> Result<File> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(format!("/proc/{pid}/fd"))? {
        let path = entry?.path();
        if fs::read_link(&path).is_ok_and(|target| {
            target
                .to_string_lossy()
                .contains("memfd:kurumidroid-lifecycle")
        }) {
            paths.push(path);
        }
    }
    ensure!(paths.len() == 1, "expected one lifecycle lock: {paths:?}");
    let lock = File::options().read(true).write(true).open(&paths[0])?;
    lock.lock()?;
    Ok(lock)
}

fn registry(home: &Path, name: &str, root: &Path) -> Result<()> {
    write_registry(
        home,
        &json!({"name": name, "rootfs": root, "init": "/init", "network": "host"}),
        1,
    )
}

struct Daemon {
    cli: Cli,
    address: SocketAddr,
    name: String,
    root: PathBuf,
}

impl Daemon {
    fn new(binary: &Path, home: &Path) -> Result<Self> {
        let root = home.join("rootfs");
        fs::create_dir(&root)?;
        compile(
            include_str!("fixtures/daemon.c"),
            &root.join("init"),
            &["-static"],
        )?;
        let name = format!("daemon-test-{}", process::id());
        registry(home, &name, &root)?;
        let address = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?.local_addr()?;
        let mut cli = Cli::new(binary, home.into());
        cli.listen = address;
        Ok(Self {
            cli,
            address,
            name,
            root,
        })
    }

    /// Use a fresh token after each cold restart. HTTP/1.0 closes after the JSON response.
    fn logs(&self, source: &str) -> Result<String> {
        let token = fs::read_to_string(API_TOKEN_PATH)?;
        let timeout = Duration::from_secs(5);
        let mut client = TcpStream::connect_timeout(&self.address, timeout)?;
        client.set_read_timeout(Some(timeout))?;
        client.set_write_timeout(Some(timeout))?;
        write!(
            client,
            "GET /api/v1/logs/{source} HTTP/1.0\r\nHost: {}\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
            self.address,
            token.trim()
        )?;
        let mut response = String::new();
        client.read_to_string(&mut response)?;
        let (headers, body) = response
            .split_once("\r\n\r\n")
            .context("missing HTTP response")?;
        ensure!(
            headers.split_whitespace().nth(1) == Some("200"),
            "GET logs/{source}: {headers}"
        );
        let document: Value = serde_json::from_str(body)?;
        let lines = document["data"].as_array().context("missing log data")?;
        let messages = lines
            .iter()
            .map(|line| line["message"].as_str().context("missing log message"))
            .collect::<Result<Vec<_>>>()?;
        Ok(messages.join("\n"))
    }

    fn autostart(&self) -> Result<i32> {
        let results = thread::scope(|scope| {
            let clients: Vec<_> = (0..8)
                .map(|_| scope.spawn(|| self.cli.output(&["--verbose", "show"])))
                .collect();
            clients
                .into_iter()
                .map(|client| {
                    let result = client
                        .join()
                        .map_err(|_| anyhow::anyhow!("client thread panicked"))??;
                    result.expect(0)?;
                    Ok(result.text())
                })
                .collect::<Result<Vec<_>>>()
        })?;
        ensure!(results.iter().any(|text| text.contains("starting daemon")));
        let pid = detached()?;
        ensure!(daemon_pid()? == pid);
        no_log_files()?;
        wait_for("client diagnostics", 15, || {
            Ok(self.logs("daemon")?.contains("starting daemon"))
        })?;
        ensure!(self.logs("daemon")?.contains(r#"command="show""#));
        self.cli.output(&["pid"])?.failed()?;
        wait_for("command failure", 15, || {
            Ok(self.logs("daemon")?.contains("command failed"))
        })?;
        Ok(pid)
    }

    fn start(&self) -> Result<i32> {
        self.cli.run(&["start"])?;
        let ready = self.root.join("ready");
        wait_file(&ready, 15)?;
        fs::remove_file(ready)?;
        self.cli.pid()
    }

    fn check_signal(&self, signal: Signal, init: i32) -> Result<()> {
        let ready = self.root.join("command-ready");
        let delivered = self.root.join("command-signal");
        let mut command = ChildGuard::spawn(&mut self.cli.command(&["run", "/init", "wait"]))?;
        wait_file(&ready, 15)?;
        command.signal(signal)?;
        let status = command.wait(10)?;
        let expected = if signal == Signal::Kill {
            Signal::Terminate
        } else {
            ensure!(status.code() == Some(128 + signal.raw()), "{status}");
            signal
        };
        wait_file(&delivered, 15)?;
        ensure!(fs::read(&delivered)? == [u8::try_from(expected.raw())?]);
        ensure!(live(init)?, "command cancellation stopped container init");
        fs::remove_file(ready)?;
        fs::remove_file(delivered)?;
        Ok(())
    }

    fn run_commands(&self, init: i32) -> Result<()> {
        let cli = &self.cli;
        let archive = cli.home.join("running.kurumidroid");
        cli.output(&["export", &self.name, &archive.to_string_lossy()])?
            .failed()?;
        ensure!(!archive.try_exists()?);
        ensure!(cli.run(&["show"])?.contains(&self.name));
        cli.run(&["scan"])?;
        let command = cli.output(&["run", "/init", "exit"])?;
        command.expect(23)?;
        ensure!(
            command.stdout.contains("command stdout") && command.stderr.contains("command stderr")
        );
        for signal in [Signal::Interrupt, Signal::Terminate, Signal::Kill] {
            self.check_signal(signal, init)?;
        }
        println!("PASS: run SIGINT/SIGTERM forwarding and client-disconnect cancellation");
        cli.run(&["run", "/init", "spawn"])?;
        let ready = self.root.join("command-ready");
        wait_for("background command readiness", 15, || {
            Ok(ready.exists() && fs::read_to_string(&ready)?.parse::<u32>().is_ok())
        })?;
        cli.run(&["run", "/init", "signal", &fs::read_to_string(ready)?])?;
        let signal = self.root.join("command-signal");
        wait_file(&signal, 15)?;
        ensure!(fs::read(signal)? == [u8::try_from(Signal::Terminate.raw())?]);
        ensure!(!self.logs("boot")?.contains("command stdout"));
        let logs = self.logs("daemon")?;
        ensure!(!logs.contains("command stdout"));
        ensure!(
            !Path::new("/run/kurumidroid/state")
                .join(format!("{}.json", self.name))
                .exists()
        );
        ensure!(
            logs.contains(r#"operation="start""#)
                && logs.contains("request completed")
                && logs.contains("exit_code=23")
        );
        Ok(())
    }

    fn background(&self, marker: &str) -> Result<()> {
        let ignore = self.root.join("ignore-term");
        fs::write(&ignore, [])?;
        let init = self.start()?;
        wait_for("plain background console line", 15, || {
            Ok(self.logs("boot")?.lines().any(|line| line == marker))
        })?;
        ensure!(
            self.logs("boot")?
                .contains(&format!("[{}] background stdout marker", self.name))
        );
        ensure!(
            self.logs(&format!("{}/boot", self.name))?
                .lines()
                .any(|line| line == STDERR_MARKER)
        );
        no_log_files()?;
        self.run_commands(init)?;
        self.cli.run(&["stop"])?;
        ensure!(!live(init)?);
        ensure!(!self.logs("daemon")?.contains("monitor failed"));
        fs::remove_file(ignore)?;
        println!("PASS: requested SIGKILL shutdown does not report monitor failure");
        Ok(())
    }

    fn blocked_backup(&self, daemon: i32) -> Result<i32> {
        // Hold the lifecycle lock until reload cancels the worker, independent of archive speed.
        let _lock = lifecycle_lock(daemon)?;
        let requests = || -> Result<usize> {
            Ok(self
                .logs("daemon")?
                .matches(r#"operation="backup""#)
                .count())
        };
        let before = requests()?;
        let path = self.cli.home.join("blocked.tar");
        let mut backup = ChildGuard::spawn(
            self.cli
                .command(&["backup", &self.name])
                .arg(&path)
                .stderr(Stdio::null()),
        )?;
        wait_for("blocked backup request", 15, || Ok(requests()? > before))?;
        self.cli.run(&["daemon-reload", "--cold"])?;
        let next = detached()?;
        ensure!(!backup.wait(10)?.success() && !path.try_exists()?);
        ensure!(
            self.logs("boot")?.is_empty(),
            "reload retained console logs"
        );
        println!("PASS: daemon reload cancels a blocked archive worker");
        Ok(next)
    }

    fn foreground(&self) -> Result<()> {
        let output = File::create(self.cli.home.join("foreground-output"))?;
        let mut command = self.cli.session(&["start", "--foreground"]);
        let mut child = ChildGuard::spawn(command.stdout(output.try_clone()?).stderr(output))?;
        let ready = self.root.join("ready");
        wait_file(&ready, 15)?;
        child.signal(Signal::Interrupt)?;
        child.wait(10)?;
        self.cli.output(&["pid"])?.failed()?;
        self.cli.output(&["stop"])?;
        ensure!(
            self.logs("boot")?.is_empty(),
            "foreground console was logged"
        );
        fs::remove_file(ready)?;
        Ok(())
    }

    fn reload(&self, marker: &str) -> Result<()> {
        let init = self.start()?;
        let stopped = self.root.join("stopped");
        if stopped.try_exists()? {
            fs::remove_file(&stopped)?;
        }
        let other = Cli {
            home: self.cli.home.join("other-home"),
            ..self.cli.clone()
        };
        let root = other.home.join("rootfs");
        fs::create_dir_all(&root)?;
        fs::hard_link(self.root.join("init"), root.join("init"))?;
        fs::write(root.join("ignore-term"), [])?;
        let name = format!("{}-other", self.name);
        registry(&other.home, &name, &root)?;
        other.run(&["start"])?;
        wait_file(&root.join("ready"), 15)?;
        let other_pid = other.pid()?;
        wait_for("combined boot logs", 15, || {
            Ok(self
                .logs("boot")?
                .contains(&format!("[{name}] {STDERR_MARKER}")))
        })?;
        ensure!(self.logs("boot")?.contains(marker));
        for container in [&self.name, &name] {
            let log = self.logs(&format!("{container}/boot"))?;
            ensure!(log.lines().filter(|line| *line == STDERR_MARKER).count() == 1);
        }
        let old = detached()?;
        self.cli.run(&["daemon-reload", "--cold"])?;
        ensure!(detached()? != old && !live(old)?);
        ensure!(stopped.exists(), "reload skipped graceful init shutdown");
        ensure!(!live(other_pid)?, "reload left unresponsive init running");
        ensure!(self.logs("boot")?.is_empty());
        ensure!(!live(init)? && !self.cli.run(&["show"])?.contains(&self.name));
        println!("PASS: reload drains shutdown output and stops containers across registries");
        Ok(())
    }

    fn api_loss(&self) -> Result<()> {
        let busy = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let blocked = Cli {
            listen: busy.local_addr()?,
            timeout: 45,
            ..self.cli.clone()
        };
        let reload = blocked.output(&["daemon-reload", "--cold"])?;
        reload.expect(0)?;
        detached()?;
        ensure!(
            reload.stderr.contains("HTTP API unavailable"),
            "{}",
            reload.text()
        );
        drop(busy);
        self.start()?;
        self.cli.run(&["stop"])?;
        no_log_files()?;
        self.cli.run(&["daemon-reload", "--cold"])?;
        detached()?;
        println!(
            "PASS: in-memory logs, foreground separation and continued PTY draining on API loss"
        );
        Ok(())
    }

    fn exercise(&self) -> Result<()> {
        let marker = format!("[{}] {STDERR_MARKER}", self.name);
        let daemon = self.autostart()?;
        self.background(&marker)?;
        let daemon = self.blocked_backup(daemon)?;
        self.foreground()?;
        let init = self.start()?;
        wait_for("console log append", 15, || {
            Ok(self.logs("boot")?.matches(&marker).count() == 1)
        })?;
        signal_daemon(daemon, Signal::Kill)?;
        wait_for("daemon loss container cleanup", 15, || Ok(!live(init)?))?;
        self.cli.run(&["show"])?;
        detached()?;
        self.cli.output(&["pid"])?.failed()?;
        self.reload(&marker)?;
        migration::check(self)?;
        self.api_loss()?;
        let init = self.start()?;
        let handle = pidfd_open(init)?;
        ensure!(self.cli.pid()? == init);
        pidfd_send_signal(handle.as_fd(), Signal::Kill.into())?;
        wait_for("unexpected init SIGKILL diagnostic", 15, || {
            Ok(self
                .logs("daemon")?
                .contains("container terminated by SIGKILL (signal 9, exit status 137)"))
        })?;
        self.cli.output(&["pid"])?.failed()?;
        println!("PASS: unexpected SIGKILL retains its signal diagnostic");
        signal_daemon(daemon_pid()?, Signal::Terminate)?;
        wait_for("daemon socket removal", 15, || {
            Ok(!Path::new(SOCKET).try_exists()?)
        })?;
        fs::remove_file(self.cli.home.join(".kurumidroid/config.json"))?;
        self.cli.run(&["daemon-reload"])?;
        detached()?;
        println!(
            "PASS: concurrent autostart, PPID 1, detached stdio, UDS, request log, run exit status, memory state, daemon-loss cleanup and daemon-reload"
        );
        Ok(())
    }
}

/// Give the supplied runtime its own socket and shut down only that daemon on exit.
pub(super) fn isolated<F>(check: F) -> Result<()>
where
    F: FnOnce() -> Result<()>,
{
    super::private_mounts()?;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(SOCKET_DIR)?;
    mount(
        Some(Path::new("tmpfs")),
        Path::new(SOCKET_DIR),
        Some("tmpfs"),
        MountFlags::EMPTY,
        Some("mode=700"),
    )?;
    let result = check();
    if Path::new(SOCKET).try_exists()? {
        let pid = daemon_pid()?;
        signal_daemon(pid, Signal::Terminate)?;
        wait_for("test daemon exit", 30, || Ok(!live(pid)?))?;
    }
    result
}

pub(super) fn run(binary: &Path) -> Result<()> {
    let temp = super::temporary("kurumidroid-daemon-")?;
    isolated(|| Daemon::new(binary, temp.path())?.exercise())
}
