// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    collections::BTreeSet,
    env, fs, io,
    os::{
        fd::AsFd,
        unix::fs::{MetadataExt, symlink},
    },
    path::Path,
    process::Command,
    thread,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use kurumidroid_abi::{
    fs::{MountFlags, mount, unmount},
    process::pidfd_open,
    signal::{Signal, pidfd_send_signal},
    terminal::open_pty,
};
use procfs::process::Process;
use serde_json::json;

use super::{
    ChildGuard, check_mounts, field, live, output, shared_namespaces, stat, wait_file, wait_for,
    shared::{Container, State, build_init, preflight, writable_hierarchy},
};

fn identity(pid: i32) -> Result<Option<u64>> {
    Ok(stat(pid)?.map(|stat| stat.starttime))
}

fn signal_process(pid: i32, start: u64, signal: Signal) -> Result<()> {
    let handle = pidfd_open(pid)?;
    ensure!(identity(pid)? == Some(start), "PID {pid} changed identity");
    Ok(pidfd_send_signal(handle.as_fd(), signal.into())?)
}

struct Snapshot(Vec<(i32, u64)>);

impl Snapshot {
    fn reaped(&self) -> Result<()> {
        // Zombies still have a /proc identity. Wait until they are actually reaped.
        wait_for("all descendants and supervisors reaped", 30, || {
            for &(pid, start) in &self.0 {
                if identity(pid)? == Some(start) {
                    return Ok(false);
                }
            }
            Ok(true)
        })
    }
}

fn members(group: &Path) -> Result<BTreeSet<i32>> {
    let mut result = BTreeSet::new();
    let mut stack = vec![group.to_path_buf()];
    while let Some(path) = stack.pop() {
        let entries = match fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        for entry in entries {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                stack.push(entry.path());
            }
        }
        match fs::read_to_string(path.join("cgroup.procs")) {
            Ok(text) => {
                for pid in text.split_whitespace() {
                    result.insert(pid.parse()?);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(result)
}

impl Container {
    fn snapshot(&self) -> Result<Snapshot> {
        let mut pids = members(&self.group)?;
        if let Some(state) = self.state_record()? {
            pids.extend([state.init_pid, state.monitor_pid]);
            pids.extend(state.worker_pid);
        }
        let mut identities = Vec::new();
        for pid in pids {
            if let Some(start) = identity(pid)? {
                identities.push((pid, start));
            }
        }
        Ok(Snapshot(identities))
    }

    fn check_cgroup(&self, pid: i32, membership: &str) -> Result<()> {
        ensure!(
            membership.ends_with(&format!("/kurumidroid/{}", self.name)),
            "{membership}"
        );
        ensure!(
            self.group.is_dir() && members(&self.group)?.contains(&pid),
            "init outside its cgroup"
        );
        let ns = fs::read_link(format!("/proc/{pid}/ns/cgroup"))?;
        ensure!(
            ns != fs::read_link("/proc/self/ns/cgroup")?,
            "inherited host cgroup namespace"
        );
        let root = Path::new(&format!("/proc/{pid}/root")).join("sys/fs/cgroup");
        let actual = fs::metadata(&root)?;
        let expected = fs::metadata(self.group.join("kurumidroid-init"))?;
        ensure!(
            (actual.dev(), actual.ino()) == (expected.dev(), expected.ino()),
            "incorrect cgroup root"
        );
        ensure!(
            fs::read_to_string(root.join("cgroup.procs"))?
                .trim()
                .is_empty(),
            "namespace root is populated"
        );
        ensure!(
            fs::read_to_string(root.join("bootstrap/cgroup.procs"))?
                .split_whitespace()
                .any(|value| value == pid.to_string())
        );
        let mounts: Vec<_> = Process::new(pid)?
            .mountinfo()?
            .into_iter()
            .filter(|mount| mount.mount_point == Path::new("/sys/fs/cgroup"))
            .collect();
        ensure!(
            mounts.len() == 1 && mounts[0].root == format!("{membership}/kurumidroid-init"),
            "{mounts:?}"
        );
        let result = self.cli.run(&["run", "/init", "cgroup-check"])?;
        ensure!(
            result.trim_end() == format!("{}\n{}", ns.display(), actual.ino()),
            "run did not join the init cgroup namespace and mount"
        );
        Ok(())
    }

    fn running(&self) -> Result<State> {
        let ready = self.root.join("ready");
        let builtin = self.config.get("init").is_none();
        if !builtin {
            wait_file(&ready, 30)?;
        }
        let state = self.state()?;
        ensure!(state.isolation == "shared-pid-ipc", "{state:?}");
        if builtin {
            ensure!(
                state.init_system == "builtin" && !ready.exists(),
                "{state:?}"
            );
        }
        let pid = self.cli.pid()?;
        ensure!(pid == state.init_pid && identity(pid)? == Some(state.init_start_time));
        shared_namespaces(pid)?;
        for ns in ["mnt", "uts"] {
            ensure!(
                fs::read_link(format!("/proc/{pid}/ns/{ns}"))?
                    != fs::read_link(format!("/proc/self/ns/{ns}"))?,
                "inherited host {ns} namespace"
            );
        }
        self.check_cgroup(
            pid,
            state
                .cgroup_path
                .as_deref()
                .context("missing cgroup path")?,
        )?;
        self.cli.run(&["run", "/init", "exec-check"])?;
        ensure!(self.root.join("exec-ready").exists());
        ensure!(self.cli.run(&["info"])?.contains("shared-pid-ipc"));
        Ok(state)
    }

    fn cleaned(&self, snapshot: &Snapshot) -> Result<()> {
        snapshot.reaped()?;
        wait_for("container cgroup removed", 30, || {
            Ok(!self.group.try_exists()?)
        })?;
        ensure!(
            self.state_record()?.is_none(),
            "cleaned generation retained memory state"
        );
        self.cli.output(&["pid"])?.failed()?;
        check_mounts(&self.root)
    }

    fn stop_and_check(&self) -> Result<()> {
        let snapshot = self.snapshot()?;
        self.cli.run(&["stop"])?;
        self.cleaned(&snapshot)
    }

    fn start_again(&self) -> Result<State> {
        fs::remove_file(self.root.join("ready"))?;
        self.cli.run(&["start"])?;
        self.running()
    }
}

fn refusal_without_cgroup(container: &Container) -> Result<()> {
    let root = Path::new("/sys/fs/cgroup");
    if let Err(error) = mount(
        Some(Path::new("tmpfs")),
        root,
        Some("tmpfs"),
        MountFlags::EMPTY,
        None,
    ) {
        println!("SKIP: cannot hide cgroup mount for refusal probe: {error}");
        return Ok(());
    }
    let result = container.cli.output(&["start"]);
    unmount(root, true)?;
    let probe = result?;
    let diagnostic = probe.text();
    ensure!(
        !probe.status.success() && diagnostic.to_lowercase().contains("cgroup"),
        "{diagnostic}"
    );
    ensure!(
        !container.root.join("ready").exists(),
        "workload ran without cgroup v2"
    );
    println!("PASS: missing cgroup v2 explicitly refused before supervisor execution");
    Ok(())
}

fn check_builtin(binary: &Path, directory: &Path) -> Result<()> {
    let mut container = Container::new(binary, directory, "builtin")?;
    container.set_builtin()?;
    fs::remove_file(container.root.join("init"))?;
    let result = (|| -> Result<()> {
        container.cli.run(&["start"])?;
        fs::copy(directory.join("init"), container.root.join("init"))?;
        container.running()?;
        let old = container.snapshot()?;
        fs::create_dir(container.root.join("sbin"))?;
        symlink("/init", container.root.join("sbin/init"))?;
        container.cli.run(&["restart"])?;
        old.reaped()?;
        container.running()?;
        container.stop_and_check()
    })();
    container.close()?;
    result?;
    println!("PASS: built-in shared init without rootfs executables, run, restart and stop");
    Ok(())
}

fn check_default(binary: &Path, directory: &Path) -> Result<()> {
    let mut container = Container::new(binary, directory, "default")?;
    container.set_default()?;
    let result = (|| -> Result<()> {
        let start = container.cli.output(&["start"])?;
        if start.status.success() {
            let state = container.state()?;
            ensure!(state.isolation == "isolated", "{state:?}");
            for ns in ["pid", "ipc"] {
                let child = fs::read_link(format!("/proc/{}/ns/{ns}", state.init_pid))?;
                ensure!(
                    child != fs::read_link(format!("/proc/self/ns/{ns}"))?,
                    "inherited {ns}"
                );
            }
            container.cli.run(&["stop"])?;
        } else {
            ensure!(!container.root.join("ready").exists(), "{}", start.text());
            println!("SKIP: default isolated execution unavailable; no shared downgrade observed");
        }
        Ok(())
    })();
    container.close()?;
    result
}

fn commands(container: &Container) -> Result<()> {
    let cli = &container.cli;
    cli.output(&["run", "/init", "exit", "23"])?.expect(23)?;
    cli.run(&["run", "/init", "exit", "0"])?;
    cli.output(&["run", "/init", "term"])?
        .expect(128 + Signal::Terminate.raw())?;
    let pty = open_pty(None, None)?;
    let mut login = cli.session(&["enter"]);
    login
        .stdin(pty.slave.try_clone()?)
        .stdout(pty.slave.try_clone()?)
        .stderr(pty.slave);
    ensure!(
        ChildGuard::spawn(&mut login)?.wait(15)?.success(),
        "PTY login failed"
    );
    cli.run(&["run", "/init", "orphan", "/exec-orphan"])?;
    let marker = container.root.join("exec-orphan");
    wait_file(&marker, 30)?;
    let orphan: i32 = fs::read_to_string(marker)?.trim().parse()?;
    let nested = container.group.join("nested/service");
    fs::create_dir_all(&nested)?;
    fs::write(nested.join("cgroup.procs"), orphan.to_string())?;
    ensure!(members(&container.group)?.contains(&orphan));
    Ok(())
}

fn recovery(a: &mut Container, b: &Container, first: &State, second: &State) -> Result<()> {
    // A changed configuration cannot redirect or relabel a running generation.
    a.config["isolation"] = json!("isolated");
    a.save()?;
    a.cli.run(&["run", "/init", "exec-check"])?;
    ensure!(a.cli.run(&["info"])?.contains("shared-pid-ipc"));
    a.cli.run(&["scan"])?;
    let recovered = a.state()?;
    ensure!(recovered.isolation == "shared-pid-ipc" && recovered.monitor_pid == first.monitor_pid);
    ensure!(b.cli.pid()? == second.init_pid);
    a.cli.run(&["run", "/init", "storm", "/stop-storm"])?;
    wait_file(&a.root.join("stop-storm"), 30)?;
    a.stop_and_check()?;
    ensure!(
        a.root.join("stopped").exists(),
        "graceful supervisor hook omitted"
    );
    b.cli.run(&["run", "/init", "exec-check"])?;
    a.config["isolation"] = json!("shared-pid-ipc");
    a.save()
}

fn restart(container: &Container) -> Result<()> {
    container.start_again()?;
    let old = container.snapshot()?;
    fs::remove_file(container.root.join("ready"))?;
    let mut concurrent =
        ChildGuard::spawn(&mut container.cli.command(&["run", "/init", "exit", "0"]))?;
    container.cli.run(&["restart"])?;
    container.running()?;
    old.reaped()?;
    let status = concurrent.wait(10)?;
    ensure!(
        matches!(status.code(), Some(0 | 1 | 125 | 137)),
        "unexpected concurrent exec status {status}"
    );
    fs::write(container.root.join("stubborn"), [])?;
    container.stop_and_check()?;
    fs::remove_file(container.root.join("stubborn"))?;
    let state = container.start_again()?;
    let old = container.snapshot()?;
    signal_process(state.init_pid, state.init_start_time, Signal::Hangup)?;
    container.cleaned(&old)?;
    container.cli.output(&["pid"])?.failed()
}

fn failed_boot(container: &mut Container, vm_probe: bool) -> Result<()> {
    let ready = container.root.join("ready");
    fs::remove_file(&ready)?;
    let failure = container.root.join("fail-boot");
    fs::write(&failure, [])?;
    container.cli.output(&["start"])?;
    wait_for("failed startup descendants cleaned", 30, || {
        Ok(!container.group.try_exists()?)
    })?;
    let orphan = container.root.join("orphan");
    if orphan.exists() {
        let pid = fs::read_to_string(orphan)?.trim().parse()?;
        wait_for("failed startup orphan reaped", 30, || {
            Ok(identity(pid)?.is_none())
        })?;
    }
    fs::remove_file(failure)?;
    if ready.exists() {
        fs::remove_file(ready)?;
    }
    if vm_probe {
        container.config["environment"] = json!({"REBOOT_PROBE": "1"});
        container.save()?;
    }
    container.cli.run(&["start"])?;
    container.running()?;
    if vm_probe {
        ensure!(
            container.root.join("filter-probe").exists(),
            "init filter probe did not complete"
        );
        container.cli.run(&["run", "/init", "reboot-probe"])?;
        println!("PASS: VM invalid-magic reboot syscall denied with EPERM");
    } else {
        println!("SKIP: reboot filter probe is VM opt-in; no reboot syscall issued");
    }
    container.stop_and_check()
}

fn lifecycle(a: &mut Container, b: &Container, directory: &Path, vm_probe: bool) -> Result<()> {
    let sentinel = ChildGuard::spawn(Command::new(directory.join("init")).arg("sentinel"))?;
    let sentinel_alive = || -> Result<()> {
        ensure!(live(sentinel.pid()?)?, "host sentinel was terminated");
        Ok(())
    };
    check_builtin(&a.cli.binary, directory)?;
    a.cli.run(&["start"])?;
    let first = a.running()?;
    let has_cgroup_kill = a.group.join("cgroup.kill").exists();
    commands(a)?;
    b.cli.run(&["start"])?;
    let second = b.running()?;
    ensure!(first.cgroup_path != second.cgroup_path);
    ensure!(members(&a.group)?.is_disjoint(&members(&b.group)?));
    let tasks: usize = field(&b.cli.run(&["info"])?, "Tasks: ")?;
    ensure!(
        tasks == members(&b.group)?.len(),
        "incorrect task count: {tasks}"
    );
    check_default(&a.cli.binary, directory)?;
    recovery(a, b, &first, &second)?;
    sentinel_alive()?;
    restart(a)?;
    let state = a.start_again()?;
    a.cli.run(&["run", "/init", "storm", "/storm"])?;
    wait_file(&a.root.join("storm"), 30)?;
    thread::sleep(Duration::from_millis(400));
    let old = a.snapshot()?;
    signal_process(state.monitor_pid, state.monitor_start_time, Signal::Kill)?;
    a.cleaned(&old)?;
    sentinel_alive()?;
    let old = b.snapshot()?;
    signal_process(second.init_pid, second.init_start_time, Signal::Kill)?;
    b.cleaned(&old)?;
    sentinel_alive()?;
    failed_boot(a, vm_probe)?;
    sentinel_alive()?;
    if has_cgroup_kill {
        println!(
            "SKIP: kernel provides cgroup.kill; old-kernel fallback needs a kernel without it"
        );
    } else {
        println!("PASS: lifecycle cleanup on kernel without cgroup.kill");
    }
    if Path::new("/proc/self/ns/pid").exists() && Path::new("/proc/self/ns/ipc").exists() {
        println!("SKIP: CONFIG_PID_NS=n / CONFIG_IPC_NS=n acceptance needs a real matching kernel");
    }
    println!(
        "PASS: shared start/run/enter/status/scan/two instances/stop/restart/crash/monitor loss"
    );
    Ok(())
}

pub(super) fn run(binary: &Path, mut vm_probe: bool) -> Result<()> {
    if vm_probe {
        ensure!(
            env::var("KURUMIDROID_DISPOSABLE_VM").as_deref() == Ok("1"),
            "requires disposable VM acknowledgement"
        );
    }
    let temp = super::temporary("kurumidroid-shared-")?;
    let directory = temp.path();
    if !preflight(directory)? {
        return Ok(());
    }
    let check = output(
        Command::new(binary)
            .arg("check")
            .env("HOME", "relative-invalid"),
        30,
    )?;
    ensure!(
        !check.stderr.contains("HOME") && !check.stderr.contains("config.json"),
        "{}",
        check.stderr
    );
    if !build_init(directory)? {
        return Ok(());
    }
    if vm_probe {
        let baseline = Command::new(directory.join("init"))
            .arg("reboot-probe")
            .status()?;
        if baseline.success() {
            println!(
                "SKIP: VM already denies reboot without Kurumidroid; filter denial cannot be attributed"
            );
            vm_probe = false;
        } else {
            ensure!(
                baseline.code() == Some(99),
                "invalid-magic baseline failed unexpectedly"
            );
        }
    }
    let mut a = Container::new(binary, directory, "a")?;
    super::daemon::isolated(|| refusal_without_cgroup(&a))?;
    if !writable_hierarchy()? {
        return Ok(());
    }
    let b = Container::new(binary, directory, "b")?;
    super::daemon::isolated(|| {
        let result = lifecycle(&mut a, &b, directory, vm_probe);
        result.and(a.close()).and(b.close())
    })
}
