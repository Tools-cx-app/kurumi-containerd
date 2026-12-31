// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process,
};

use anyhow::{Result, ensure};
use clap::ValueEnum;
use serde_json::json;

use super::{Cli, check_mounts, field, live, shared_namespaces, wait_file, wait_for, write_registry};

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Init {
    Systemd,
    Openrc,
    Builtin,
}

impl Init {
    fn name(self) -> &'static str {
        match self {
            Self::Systemd => "systemd",
            Self::Openrc => "openrc",
            Self::Builtin => "builtin",
        }
    }

    fn install_service(self, root: &Path) -> Result<()> {
        match self {
            Self::Systemd => {
                let units = root.join("etc/systemd/system");
                let wants = units.join("multi-user.target.wants");
                fs::create_dir_all(&wants)?;
                fs::write(
                    units.join("kurumidroid-lifecycle.service"),
                    "[Unit]
Description=Kurumidroid lifecycle shutdown witness
[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/bin/touch /var/lib/kurumidroid-lifecycle/ready
ExecStop=/bin/touch /var/lib/kurumidroid-lifecycle/stopped
[Install]
WantedBy=multi-user.target
",
                )?;
                symlink(
                    "../kurumidroid-lifecycle.service",
                    wants.join("kurumidroid-lifecycle.service"),
                )?;
            }
            Self::Openrc => {
                let service = root.join("etc/init.d/kurumidroid-lifecycle");
                fs::write(
                    &service,
                    "#!/sbin/openrc-run
depend() { after localmount; }
start() { touch /var/lib/kurumidroid-lifecycle/ready; }
stop() { touch /var/lib/kurumidroid-lifecycle/stopped; }
",
                )?;
                fs::set_permissions(service, fs::Permissions::from_mode(0o755))?;
                let runlevel = root.join("etc/runlevels/default");
                fs::create_dir_all(&runlevel)?;
                symlink(
                    "/etc/init.d/kurumidroid-lifecycle",
                    runlevel.join("kurumidroid-lifecycle"),
                )?;
            }
            Self::Builtin => {}
        }
        Ok(())
    }
}

struct Lifecycle {
    cli: Cli,
    name: String,
    root: PathBuf,
    markers: PathBuf,
    init: Init,
}

impl Lifecycle {
    fn running(&self) -> Result<[i32; 2]> {
        let cli = &self.cli;
        let ready = self.markers.join("ready");
        if self.init != Init::Builtin {
            wait_file(&ready, 60)?;
        }
        let pid = cli.pid()?;
        ensure!(live(pid)?, "init {pid} is not alive");
        let info = cli.run(&["info"])?;
        ensure!(info.contains("Active: active (running)"), "{info}");
        if self.init == Init::Builtin {
            ensure!(info.contains("Isolation: shared-pid-ipc"), "{info}");
            ensure!(
                info.contains(&format!("Main PID: {pid} (builtin)")),
                "{info}"
            );
            shared_namespaces(pid)?;
        }
        let monitor = field(&info, "Monitor PID: ")?;
        ensure!(live(monitor)?, "monitor {monitor} is not alive");
        ensure!(cli.run(&["show"])?.contains(&self.name));
        cli.run(&[
            "run",
            "/bin/sh",
            "-ec",
            r#"
            test "$(hostname)" = "$1"
            test "$(awk '/^Pid:/ {print $2}' /proc/1/status)" = 1
            test "$2" = builtin || test -f /var/lib/kurumidroid-lifecycle/ready
            printf lifecycle-exec > /var/lib/kurumidroid-lifecycle/exec
        "#,
            "sh",
            &self.name,
            self.init.name(),
        ])?;
        let marker = self.markers.join("exec");
        ensure!(fs::read_to_string(&marker)? == "lifecycle-exec");
        fs::remove_file(marker)?;
        cli.output(&["run", "/bin/sh", "-c", "exit 23"])?
            .expect(23)?;
        match self.init {
            Init::Systemd => wait_for("systemd finishes booting", 60, || {
                let state = cli.output(&["run", "/bin/systemctl", "is-system-running"])?;
                Ok(matches!(state.stdout.trim(), "running" | "degraded"))
            })?,
            Init::Openrc => {
                cli.run(&["run", "/bin/rc-status", "default"])?;
            }
            Init::Builtin => {}
        }
        if self.init != Init::Builtin {
            fs::remove_file(ready)?;
        }
        Ok([pid, monitor])
    }

    fn check_shutdown(&self, [init, monitor]: [i32; 2]) -> Result<()> {
        if self.init != Init::Builtin {
            let stopped = self.markers.join("stopped");
            ensure!(stopped.exists(), "init skipped graceful shutdown hook");
            fs::remove_file(stopped)?;
        }
        wait_for("init and monitor exit", 60, || {
            Ok(!live(init)? && !live(monitor)?)
        })
    }

    fn exercise(&self) -> Result<()> {
        for restart in [true, false] {
            self.cli.run(&["start"])?;
            let mut processes = self.running()?;
            if restart {
                self.cli.run(&["restart"])?;
                self.check_shutdown(processes)?;
                processes = self.running()?;
            }
            self.cli.run(&["stop"])?;
            self.check_shutdown(processes)?;
            ensure!(self.cli.run(&["info"])?.contains("Active: inactive (dead)"));
            self.cli.output(&["pid"])?.failed()?;
            ensure!(!self.cli.run(&["show"])?.contains(&self.name));
            ensure!(
                !Path::new("/sys/fs/cgroup/kurumidroid")
                    .join(&self.name)
                    .try_exists()?
            );
            check_mounts(&self.root)?;
        }
        Ok(())
    }

    fn diagnose(&self) {
        let _ = self.cli.output(&["info"]);
        let _ = self.cli.output(&["show"]);
        let _ = match self.init {
            Init::Systemd => {
                self.cli
                    .output(&["run", "/bin/journalctl", "--no-pager", "-b", "-n", "100"])
            }
            Init::Openrc => self.cli.output(&["run", "/bin/rc-status", "--all"]),
            Init::Builtin => return,
        };
    }
}

pub(super) fn run(binary: &Path, archive: &Path, init: Init) -> Result<()> {
    let directory = super::temporary("kurumidroid-lifecycle-")?;
    let root = directory.path().join("rootfs");
    let name = format!("lifecycle-{}-{}", init.name(), process::id());
    let mut container = json!({"name": name, "hostname": name, "rootfs": root, "network": "none"});
    if init == Init::Builtin {
        container["isolation"] = json!("shared-pid-ipc");
    } else {
        container["init"] = json!("/sbin/init");
    }
    let mut cli = Cli::new(binary, directory.path().join("home"));
    cli.name = Some(name.clone());
    cli.timeout = 90;
    cli.trace = true;
    write_registry(&cli.home, &container, 30)?;
    cli.run(&["install", &archive.to_string_lossy()])?;
    fs::write(root.join("etc/hostname"), format!("{name}\n"))?;
    let markers = root.join("var/lib/kurumidroid-lifecycle");
    fs::create_dir_all(&markers)?;
    init.install_service(&root)?;
    let case = Lifecycle {
        cli,
        name,
        root,
        markers,
        init,
    };
    if let Err(error) = case.exercise() {
        case.diagnose();
        let _ = case.cli.output(&["stop"]);
        return Err(error);
    }
    println!(
        "PASS: {}: install/start/run/restart/stop/start/stop",
        init.name()
    );
    Ok(())
}
