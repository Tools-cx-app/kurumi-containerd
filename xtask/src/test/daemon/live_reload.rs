// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::fs::{self, File, Permissions};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use kurumidroid_abi::fs::{MountFlags, mount};
use kurumidroid_abi::signal::Signal;
use kurumidroid_abi::terminal::open_pty;
use serde_json::{Value, json};

use super::{
    ChildGuard, Cli, Daemon, SOCKET_DIR, daemon_pid, isolated, lifecycle_lock, live, registry,
    signal_daemon, stat, wait_file, wait_for,
};

const RELOAD: &[&str] = &["daemon-reload"];
const LIVE: &[&str] = &["daemon-reload", "--live"];
const CHECK: &[&str] = &["daemon-reload", "--check"];

fn install(source: &Path, path: &Path, mode: u32) -> Result<()> {
    let temp = path.with_extension("new");
    fs::copy(source, &temp)?;
    fs::set_permissions(&temp, Permissions::from_mode(mode))?;
    Ok(fs::rename(temp, path)?)
}

fn field<'a>(line: &'a str, key: &str) -> Result<&'a str> {
    line.split_whitespace()
        .find_map(|part| part.strip_prefix(key))
        .with_context(|| format!("missing {key} in {line}"))
}

fn identity(cli: &Cli) -> Result<(i32, u64, i32, u64, u64)> {
    let info = cli.run(&["info"])?;
    let init = cli.pid()?;
    let monitor = field(info.split_once("Monitor PID: ").context("monitor")?.1, "")?.parse()?;
    let generation =
        field(info.split_once("Generation: ").context("generation")?.1, "")?.parse()?;
    Ok((
        init,
        stat(init)?.context("init disappeared")?.starttime,
        monitor,
        stat(monitor)?.context("monitor disappeared")?.starttime,
        generation,
    ))
}

fn post(daemon: &Daemon, route: &str, data: &Value) -> Result<BufReader<TcpStream>> {
    let token = fs::read_to_string(super::API_TOKEN_PATH)?;
    let mut stream = TcpStream::connect(daemon.address)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let body = data.to_string();
    write!(
        stream,
        "POST /api/v1/{route} HTTP/1.0\r\nHost: {}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        daemon.address,
        token.trim(),
        body.len()
    )?;
    let mut stream = BufReader::new(stream);
    let mut status = String::new();
    stream.read_line(&mut status)?;
    ensure!(status.contains(" 200 "), "{status}");
    Ok(stream)
}

fn event(stream: &mut BufReader<TcpStream>, name: &str) -> Result<Value> {
    let mut selected = false;
    for line in stream.lines() {
        let line = line?;
        if let Some(kind) = line.strip_prefix("event:") {
            selected = kind.trim() == name;
        } else if selected && let Some(body) = line.strip_prefix("data:") {
            return Ok(serde_json::from_str(body)?);
        }
    }
    anyhow::bail!("terminal SSE ended before {name}")
}

fn other(daemon: &Daemon, name: &str) -> Result<Cli> {
    let cli = Cli {
        home: daemon.cli.home.join(name),
        ..daemon.cli.clone()
    };
    let root = cli.home.join("rootfs");
    fs::create_dir_all(&root)?;
    fs::hard_link(daemon.root.join("init"), root.join("init"))?;
    registry(&cli.home, name, &root)?;
    Ok(cli)
}

fn expect_permission_error(cli: &Cli, args: &[&str], subject: &str, path: &Path) -> Result<()> {
    let result = cli.output(args)?;
    result.failed()?;
    let message = result.text();
    ensure!(
        message.contains(&format!("{subject} {}", path.display()))
            && message.contains("uid=0")
            && message.contains("mode=0777"),
        "expected permission error for {subject}: {message}"
    );
    Ok(())
}

fn switch(cli: &Cli, pid: i32, count: u64, args: &[&str]) -> Result<()> {
    let start = stat(pid)?.context("daemon disappeared")?.starttime;
    let check = cli.run(CHECK)?;
    let target = field(&check, "target=")?;
    ensure!(field(&check, "upgrades=")? == (count - 1).to_string());
    ensure!(
        field(&check, "build=")? != target,
        "two different builds required"
    );
    let result = cli.run(args)?;
    ensure!(
        field(&result, "upgrades=")? == count.to_string() && field(&result, "build=")? == target
    );
    ensure!(daemon_pid()? == pid && stat(pid)?.context("lost daemon")?.starttime == start);
    let image = fs::metadata(format!("/proc/{pid}/exe"))?;
    let installed = fs::metadata(&cli.binary)?;
    ensure!((image.dev(), image.ino()) == (installed.dev(), installed.ino()));
    Ok(())
}

/// The CLI login occupies the only host PTY while the web terminal opens.
/// Any extra host allocation would fail or prevent the login from starting.
fn limit_host_ptys() -> Result<()> {
    mount(
        Some(Path::new("devpts")),
        Path::new("/dev/pts"),
        Some("devpts"),
        MountFlags::NOSUID | MountFlags::NOEXEC,
        Some("newinstance,ptmxmode=0666,max=1"),
    )?;
    let ptmx = Path::new("/dev/pts/ptmx");
    let host = Path::new("/dev/ptmx");
    if fs::metadata(host)?.dev() != fs::metadata(ptmx)?.dev() {
        mount(Some(ptmx), host, None, MountFlags::BIND, None)?;
    }
    Ok(())
}

fn console_instance(init: i32) -> Result<u64> {
    let console = fs::metadata(format!("/proc/{init}/root/dev/console"))?;
    let stdin = fs::metadata(format!("/proc/{init}/fd/0"))?;
    let guest = fs::metadata(format!("/proc/{init}/root/dev/pts"))?;
    ensure!(
        (console.dev(), console.ino()) == (stdin.dev(), stdin.ino()),
        "init stdin and /dev/console refer to different terminals"
    );
    ensure!(
        console.dev() != fs::metadata("/dev/pts")?.dev() && console.dev() != guest.dev(),
        "console shares the host or guest devpts instance"
    );
    Ok(console.dev())
}

fn sessions(daemon: &Daemon, original: &Path, replacement: &Path, pid: i32) -> Result<()> {
    let cli = &daemon.cli;
    let idle = other(daemon, "idle")?;
    idle.output(&["pid"])?.failed()?;
    let lock = lifecycle_lock(pid)?;
    let archive = idle.home.join("blocked.tar");
    let mut backup = ChildGuard::spawn(idle.command(&["backup", "idle"]).arg(&archive))?;
    wait_for("blocked backup", 10, || {
        Ok(daemon.logs("daemon")?.contains(r#"operation="backup""#))
    })?;
    let fg = other(daemon, "foreground")?;
    let mut foreground = ChildGuard::spawn(
        fg.session(&["start", "--foreground"])
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    )?;
    wait_file(&fg.home.join("rootfs/ready"), 15)?;
    let fg_id = identity(&fg)?;
    fs::create_dir(daemon.root.join("etc"))?;
    fs::write(daemon.root.join("etc/passwd"), "root:x:0:0:root:/:/init\n")?;
    fs::write(daemon.root.join("etc/group"), "root:x:0:\n")?;
    fs::write(daemon.root.join("emit"), [])?;
    daemon.start()?;
    let init = identity(cli)?;
    let console = console_instance(init.0)?;
    ensure!(
        console != console_instance(fg_id.0)?,
        "monitors share devpts"
    );
    let mut command = ChildGuard::spawn(&mut cli.command(&["run", "/init", "wait"]))?;
    wait_file(&daemon.root.join("command-ready"), 10)?;
    let pty = open_pty(None, None)?;
    let mut login = ChildGuard::spawn(
        cli.session(&["enter", "--shell", "/init login"])
            .stdin(pty.slave.try_clone()?)
            .stdout(pty.slave.try_clone()?)
            .stderr(pty.slave),
    )?;
    wait_file(&daemon.root.join("login-ready"), 10)?;
    let mut web = post(
        daemon,
        &format!("containers/{}/terminal", daemon.name),
        &json!({"rows":24, "columns":80}),
    )?;
    let id = event(&mut web, "open")?;
    wait_file(&daemon.root.join("web-ready"), 10)?;
    let messages = || -> Result<usize> { Ok(daemon.logs("boot")?.matches("live console").count()) };
    wait_for("console output", 10, || Ok(messages()? > 0))?;
    install(replacement, &cli.binary, 0o777)?;
    expect_permission_error(cli, LIVE, "replacement executable", &cli.binary)?;
    ensure!(identity(cli)? == init && daemon_pid()? == pid);
    fs::set_permissions(&cli.binary, Permissions::from_mode(0o755))?;
    switch(cli, pid, 1, RELOAD)?;
    let fds = || fs::read_dir(format!("/proc/{pid}/fd")).map(Iterator::count);
    let before = fds()?;
    install(original, &cli.binary, 0o755)?;
    switch(cli, pid, 2, LIVE)?;
    ensure!(fds()? <= before, "descriptor leak after repeated upgrade");
    ensure!(identity(cli)? == init && identity(&fg)? == fg_id);
    ensure!(!archive.exists(), "backup escaped the lifecycle lock");
    let previous = messages()?;
    wait_for("live console after upgrade", 10, || {
        Ok(messages()? > previous)
    })?;
    drop(lock);
    ensure!(backup.wait(15)?.success() && archive.exists());
    // Closing the master before the exit status arrives cancels the login.
    let mut master = File::from(pty.master);
    master.write_all(b"done\n")?;
    ensure!(login.wait(10)?.code() == Some(17));
    drop(master);
    post(
        daemon,
        &format!("terminals/{}", id.as_str().context("session id")?),
        &json!({"write":b"done\n"}),
    )?;
    ensure!(event(&mut web, "exit")? == 17);
    command.signal(Signal::Interrupt)?;
    ensure!(command.wait(10)?.code() == Some(130));
    fg.run(&["stop"])?;
    foreground.wait(10)?;
    ensure!(!live(fg_id.0)?);
    ensure!(
        fs::read_link(format!("/proc/{}/ns/pid", init.0))? != fs::read_link("/proc/self/ns/pid")?
    );
    cli.output(&["run", "/init", "reboot"])?;
    wait_file(&daemon.root.join("ready"), 15)?;
    let next = identity(cli)?;
    ensure!(next.0 != init.0 && next.2 == init.2 && next.4 == init.4 + 1);
    ensure!(
        console_instance(next.0)? == console,
        "reboot replaced console devpts"
    );
    cli.output(&["run", "/init", "exit"])?.expect(23)?;
    cli.run(&["restart"])?;
    let restarted = cli.pid()?;
    fs::remove_file(daemon.root.join("stopped"))?;
    signal_daemon(pid, Signal::Terminate)?;
    wait_for("graceful shutdown after upgrade", 20, || {
        Ok(!live(pid)? && !live(restarted)? && daemon.root.join("stopped").exists())
    })?;
    Ok(())
}

pub(crate) fn run(original: &Path, replacement: &Path) -> Result<()> {
    let temp = super::super::temporary("kurumidroid-live-")?;
    isolated(|| {
        limit_host_ptys()?;
        let bin = Path::new(SOCKET_DIR).join("bin");
        fs::create_dir(&bin)?;
        let path = bin.join("kurumidroid");
        install(original, &path, 0o755)?;
        let daemon = Daemon::new(&path, temp.path())?;
        daemon.cli.output(LIVE)?.failed()?;
        daemon.cli.output(CHECK)?.failed()?;
        ensure!(!Path::new(super::super::SOCKET).exists());
        daemon.cli.run(RELOAD)?;
        let original_pid = daemon_pid()?;
        for (subject, target) in [
            ("running daemon executable", &path),
            ("installation directory", &bin),
        ] {
            fs::set_permissions(target, Permissions::from_mode(0o777))?;
            expect_permission_error(&daemon.cli, CHECK, subject, target)?;
            fs::set_permissions(target, Permissions::from_mode(0o755))?;
        }
        ensure!(daemon_pid()? == original_pid);
        // Invoke a trusted binary that differs from the daemon's installed image.
        let other_build = Cli {
            binary: replacement.to_owned(),
            ..daemon.cli.clone()
        };
        other_build.output(CHECK)?.failed()?;
        other_build.output(LIVE)?.failed()?;
        ensure!(daemon_pid()? == original_pid);
        let fallback = other_build.output(RELOAD)?;
        fallback.expect(0)?;
        ensure!(fallback.text().contains("falling back to a cold restart"));
        ensure!(daemon_pid()? != original_pid && !live(original_pid)?);
        daemon.cli.run(&["daemon-reload", "--cold"])?;
        sessions(&daemon, original, replacement, daemon_pid()?)?;
        fs::remove_file(daemon.root.join("ready"))?;
        let init = daemon.start()?;
        let pid = daemon_pid()?;
        install(replacement, &path, 0o755)?;
        switch(&daemon.cli, pid, 1, RELOAD)?;
        signal_daemon(pid, Signal::Kill)?;
        wait_for("owner loss after upgrade", 15, || Ok(!live(init)?))?;
        fs::remove_file(super::super::SOCKET)?;
        println!(
            "PASS: same-PID live upgrades, shared locks, sessions, terminal SSE, reboot and shutdown"
        );
        Ok(())
    })
}
