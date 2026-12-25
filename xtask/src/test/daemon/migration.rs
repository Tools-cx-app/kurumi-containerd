// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{fs, os::unix::fs::PermissionsExt, path::Path};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use super::Daemon;
use crate::test::Cli;

fn verify_import(cli: &Cli, args: &[&str], name: &str, source: &Value, root: &Path) -> Result<()> {
    let registry = cli.home.join(".kurumi-containerd/config.json");
    let before = fs::read(&registry)?;
    let document: Value = serde_json::from_slice(&before)?;
    let entries = document["containers"]
        .as_array()
        .context("missing imported registry")?;
    ensure!(
        entries.len() == 1,
        "unexpected imported registry: {document}"
    );
    let restored = &entries[0]["container"];
    ensure!(restored["name"] == name && restored["uuid"] != source["uuid"]);
    ensure!(
        restored["mounts"]
            == json!([{"source": cli.home.join("data"), "target": "/data", "read_only": true}])
    );
    let target = Path::new(
        restored["rootfs"]
            .as_str()
            .context("missing imported rootfs")?,
    );
    ensure!(fs::read(target.join("init"))? == fs::read(root.join("init"))?);
    ensure!(
        !target.join("data/external-only").exists(),
        "export included external data"
    );
    cli.output(&["pid"])?.failed()?;
    cli.output(args)?.failed()?;
    ensure!(
        fs::read(registry)? == before,
        "duplicate import changed registry"
    );
    cli.run(&["start"])?;
    let result = (|| -> Result<()> {
        let pid = cli.pid()?;
        ensure!(
            fs::read_to_string(format!("/proc/{pid}/root/data/local-marker"))?
                == "destination data"
        );
        cli.output(&["run", "/init", "exit"])?.expect(23)
    })();
    cli.run(&["stop"])?;
    result
}

pub(super) fn check(daemon: &Daemon) -> Result<()> {
    let cli = &daemon.cli;
    let registry = cli.home.join(".kurumi-containerd/config.json");
    let mut document: Value = serde_json::from_slice(&fs::read(&registry)?)?;
    let external = cli.home.join("source-data");
    fs::create_dir(&external)?;
    fs::write(external.join("external-only"), "separate data")?;
    document["containers"][0]["container"]["mounts"] = json!([{
        "source": external, "target": "/data", "read_only": true
    }]);
    fs::write(&registry, document.to_string())?;
    let bundle = cli.home.join("export.kurumi");
    let bundle_path = bundle.to_string_lossy();
    let export = ["export", &daemon.name, &bundle_path];
    cli.run(&export)?;
    ensure!(fs::metadata(&bundle)?.permissions().mode() & 0o777 == 0o600);
    cli.output(&export)?.failed()?;
    let destination = Cli {
        home: cli.home.join("new-host"),
        ..cli.clone()
    };
    fs::create_dir(&destination.home)?;
    let preview = destination.run(&["import", &bundle_path, "--inspect"])?;
    ensure!(
        preview.contains("mount.0") && preview.contains("/data (ro)"),
        "{preview}"
    );
    let registry = destination.home.join(".kurumi-containerd");
    ensure!(!registry.try_exists()?);
    let name = format!("{}-copy", daemon.name);
    destination
        .output(&["--name", &name, "import", &bundle_path])?
        .failed()?;
    let data = destination.home.join("data");
    fs::create_dir(&data)?;
    fs::write(data.join("local-marker"), "destination data")?;
    let mapping = format!("mount.0={}", data.display());
    let damaged = cli.home.join("damaged.kurumi");
    let mut bytes = fs::read(&bundle)?;
    *bytes
        .get_mut(525)
        .context("export too short for corruption check")? ^= 1;
    fs::write(&damaged, bytes)?;
    let failed = destination.output(&[
        "--name",
        &name,
        "import",
        &damaged.to_string_lossy(),
        "--map",
        &mapping,
    ])?;
    failed.failed()?;
    ensure!(failed.text().contains("SHA-256"), "{}", failed.text());
    ensure!(!registry.join("config.json").try_exists()?);
    if registry.try_exists()? {
        for entry in fs::read_dir(registry)? {
            ensure!(
                !entry?
                    .file_name()
                    .to_string_lossy()
                    .starts_with(&format!("{name}-")),
                "failed import left a rootfs"
            );
        }
    }
    let args = ["--name", &name, "import", &bundle_path, "--map", &mapping];
    destination.run(&args)?;
    verify_import(
        &destination,
        &args,
        &name,
        &document["containers"][0]["container"],
        &daemon.root,
    )?;
    println!(
        "PASS: package export, preview, corruption rejection, host path remap, import and boot"
    );
    Ok(())
}
