// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::{self, Command},
};

use anyhow::{Context, Result, ensure};
use kurumi_containerd_abi::{
    fs::{MountFlags, mount, unmount},
    terminal::open_pty,
};
use serde_json::{Value, json};

use super::{Cli, install_login, output, resolve, wait_file, wait_for, write_registry};

#[derive(clap::Args)]
pub struct Args {
    binary: PathBuf,
    interpreter: PathBuf,
    arch: String,
    compiler: PathBuf,
    /// Use embedded QEMU for the second container.
    #[arg(long)]
    embedded: bool,
    /// Extra guest compiler argument (repeatable).
    #[arg(long, allow_hyphen_values = true)]
    cflag: Vec<OsString>,
}

fn check_tree(root: &Path) -> Result<()> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        ensure!(
            !entry.file_name().to_string_lossy().contains("qemu"),
            "interpreter copied into rootfs"
        );
        if entry.file_type()?.is_dir() {
            check_tree(&entry.path())?;
        }
    }
    Ok(())
}

struct Registry<'a> {
    directory: &'a Path,
    interpreter: &'a Path,
    initial: BTreeMap<OsString, Vec<u8>>,
}

impl Registry<'_> {
    fn entries(&self) -> Result<BTreeSet<OsString>> {
        let mut names = BTreeSet::new();
        for entry in fs::read_dir(self.directory)? {
            let name = entry?.file_name();
            if name != "register" && name != "status" {
                names.insert(name);
            }
        }
        Ok(names)
    }

    fn new_entries(&self) -> Result<Vec<OsString>> {
        Ok(self
            .entries()?
            .into_iter()
            .filter(|name| !self.initial.contains_key(name))
            .collect())
    }

    fn cleanup(&self) -> Result<()> {
        // binfmt_misc can be shared with the host. Only remove our unique interpreter.
        let expected = format!("interpreter {}", self.interpreter.display());
        for name in self.new_entries()? {
            let path = self.directory.join(name);
            if fs::read_to_string(&path)?
                .lines()
                .any(|line| line == expected)
            {
                fs::write(path, "-1")?;
            }
        }
        Ok(())
    }

    fn verify(&self) -> Result<()> {
        wait_for("all rule cleanup", 10, || {
            Ok(self.new_entries()?.is_empty())
        })?;
        for (name, content) in &self.initial {
            ensure!(
                fs::read(self.directory.join(name))? == *content,
                "modified existing rule/status: {}",
                name.display()
            );
        }
        Ok(())
    }
}

struct Guest {
    root: PathBuf,
    cli: Cli,
}

impl Guest {
    fn configure(args: &Args, directory: &Path, index: &str, mounts: &Value) -> Result<Self> {
        let root = directory.join(format!("root-{index}"));
        fs::create_dir(&root)?;
        install_login(&root, &directory.join("guest-init"))?;
        let mut binfmt = json!({"arch": args.arch});
        if !args.embedded || index != "1" {
            binfmt["interpreter"] = json!(directory.join("qemu-static"));
        }
        let mut cli = Cli::new(&args.binary, directory.join(format!("home-{index}")));
        cli.timeout = 20;
        write_registry(
            &cli.home,
            &json!({
                "name": format!("binfmt-{}-{index}", process::id()), "rootfs": root,
                "init": "/init", "mounts": mounts, "binfmt": binfmt
            }),
            3,
        )?;
        Ok(Self { root, cli })
    }

    fn boot(&self, registry: &Registry<'_>, count: usize, embedded: bool) -> Result<()> {
        let previous = registry.entries()?;
        self.cli.run(&["start"])?;
        wait_file(&self.root.join("ready"), 10)?;
        ensure!(registry.new_entries()?.len() == count);
        let entries = registry.entries()?;
        let mut added = entries.difference(&previous);
        let rule = added
            .next()
            .context("guest did not register a binfmt rule")?;
        ensure!(added.next().is_none(), "more than one new rule");
        let expected = if embedded {
            "/proc/self/fd/".into()
        } else {
            registry.interpreter.to_string_lossy()
        };
        let text = fs::read_to_string(registry.directory.join(rule))?;
        ensure!(text.contains(&format!("interpreter {expected}")), "{text}");
        check_tree(&self.root)?;
        self.exec()?;
        let pty = open_pty(None, None)?;
        let mut command = self
            .cli
            .command(&["enter", "--shell", "/init exec-check 'hello world'"]);
        let result = output(command.stdin(pty.slave), 20)?;
        result.expect(17).context("foreign enter")?;
        ensure!(result.stdout.contains("foreign-exec-ok"));
        Ok(())
    }

    fn exec(&self) -> Result<()> {
        let result = self
            .cli
            .output(&["run", "/init", "exec-check", "hello world"])?;
        result.expect(17).context("foreign run")?;
        ensure!(result.stdout.contains("foreign-exec-ok"));
        Ok(())
    }
}

fn exercise(args: &Args, directory: &Path, registry: &Registry<'_>) -> Result<()> {
    let first = Guest::configure(args, directory, "0", &json!([]))?;
    let second = Guest::configure(args, directory, "1", &json!([]))?;
    let failure = Guest::configure(
        args,
        directory,
        "failure",
        &json!([{
            "source": directory.join("init.c"), "target": "/bad"
        }]),
    )?;
    symlink("/outside", failure.root.join("bad"))?;
    let result = (|| -> Result<()> {
        first.boot(registry, 1, false)?;
        let rules = registry.entries()?;
        let ready = first.root.join("ready");
        fs::remove_file(&ready)?;
        first.cli.output(&["run", "/init", "reboot"])?;
        wait_file(&ready, 10)?;
        ensure!(
            registry.entries()? == rules,
            "reboot changed the monitor's binfmt rule"
        );
        second.boot(registry, 2, args.embedded)?;
        first.cli.run(&["stop"])?;
        wait_for("first rule cleanup", 10, || {
            Ok(registry.new_entries()?.len() == 1)
        })?;
        second.exec()?;
        second.cli.run(&["stop"])?;
        registry.verify()?;
        let failed = failure.cli.output(&["start"])?;
        failed.failed()?;
        ensure!(
            failed.text().contains("bind target traverses symlink"),
            "{}",
            failed.text()
        );
        registry.verify()
    })();
    if result.is_err() {
        for guest in [first, second, failure] {
            let _ = guest.cli.output(&["stop"]);
        }
    }
    registry.cleanup()?;
    result
}

fn mounted(args: &Args, directory: &Path, registry: &Path) -> Result<()> {
    let interpreter = directory.join("qemu-static");
    fs::copy(resolve(&args.interpreter)?, &interpreter)?;
    ensure!(
        fs::read_to_string(registry.join("status"))?.trim() == "enabled",
        "host binfmt_misc is disabled"
    );
    let mut initial = BTreeMap::new();
    for entry in fs::read_dir(registry)? {
        let entry = entry?;
        if entry.file_name() != "register" {
            initial.insert(entry.file_name(), fs::read(entry.path())?);
        }
    }
    let source = directory.join("init.c");
    fs::write(&source, include_str!("fixtures/binfmt.c"))?;
    crate::run(
        Command::new(&args.compiler)
            .arg("-static")
            .args(&args.cflag)
            .arg(source)
            .arg("-o")
            .arg(directory.join("guest-init")),
    )?;
    exercise(
        args,
        directory,
        &Registry {
            directory: registry,
            interpreter: &interpreter,
            initial,
        },
    )
}

pub(super) fn run(mut args: Args) -> Result<()> {
    args.binary = resolve(&args.binary)?;
    crate::run(Command::new(&args.binary).arg("check"))?;
    let temp = super::temporary("kurumi-binfmt-")?;
    let registry = temp.path().join("registry");
    fs::create_dir(&registry)?;
    mount(
        Some(Path::new("binfmt_misc")),
        &registry,
        Some("binfmt_misc"),
        MountFlags::NOSUID | MountFlags::NODEV | MountFlags::NOEXEC,
        None,
    )?;
    // Never recursively remove a directory while binfmt_misc is still mounted there.
    let directory = temp.keep();
    let result = mounted(&args, &directory, &registry);
    unmount(&registry, true)?;
    fs::remove_dir_all(directory)?;
    result?;
    println!(
        "PASS: foreign init, exec, enter, reboot, concurrent rules, shutdown and failed-boot cleanup"
    );
    Ok(())
}
