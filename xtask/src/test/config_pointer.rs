// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{fs, path::Path, process::Command};

use anyhow::{Result, ensure};
use serde_json::json;

use super::output;

pub(super) fn run(binary: &Path) -> Result<()> {
    let mut command = Command::new(binary);
    command.env("NO_COLOR", "1").env_remove("HOME").arg("check");
    let check = output(&mut command, 20)?.text();
    ensure!(
        !check.contains("HOME") && !check.contains("config.json"),
        "{check}"
    );

    let missing = output(
        Command::new(binary)
            .env("NO_COLOR", "1")
            .env_remove("HOME")
            .arg("info"),
        20,
    )?;
    missing.failed()?;
    ensure!(missing.text().contains("HOME"), "{}", missing.text());

    let home = super::temporary("kurumi-json-")?;
    let registry = home.path().join(".kurumi-containerd");
    let path = registry.join("config.json");
    let reject = |args: &[&str], expected: &str| -> Result<String> {
        let mut command = Command::new(binary);
        command.env("NO_COLOR", "1").args(args);
        command.env("HOME", home.path()).env(
            "KURUMI_CONTAINERD_CONFIG",
            home.path().join("obsolete.toml"),
        );
        let result = output(&mut command, 20)?;
        result.failed()?;
        let text = result.text();
        ensure!(
            text.contains(expected),
            "{args:?}: expected {expected:?} in {text}"
        );
        Ok(text)
    };
    let diagnostic = reject(&["info"], &path.to_string_lossy())?;
    ensure!(!diagnostic.contains("obsolete.toml"), "{diagnostic}");
    fs::create_dir(&registry)?;
    fs::write(&path, r#"[{"name":"old","file":"old.toml"}]"#)?;
    reject(&["info"], "container.name")?;

    let mut entries =
        vec![json!({"runtime": {}, "container": {"name": "bad/name", "rootfs": "rootfs"}})];
    fs::write(&path, serde_json::to_vec(&entries)?)?;
    reject(
        &[
            "install",
            &home.path().join("missing.tar").to_string_lossy(),
        ],
        "container name",
    )?;
    entries[0]["container"]["name"] = json!("debian");
    entries.push(json!({"runtime": {}, "container": {"name": "other", "rootfs": "other-rootfs"}}));
    let original = serde_json::to_string(&entries)?;
    fs::write(&path, &original)?;
    let other = registry.join("other-rootfs").display().to_string();
    let backup = home.path().join("backup.tar").display().to_string();
    reject(&["info"], "--name")?;
    reject(&["--name", "other", "info"], &other)?;
    reject(&["--name", "missing", "info"], "no container named")?;
    reject(&["backup", "other", &backup], &other)?;
    reject(&["backup", "Other", &backup], "no container named")?;
    reject(
        &["--name", "debian", "backup", "other", &backup],
        "do not supply --name",
    )?;
    ensure!(
        fs::read_to_string(&path)? == original,
        "read-only commands rewrote JSON"
    );
    for flag in ["-c", "--config"] {
        reject(&[flag, "old.toml", "info"], "unexpected argument")?;
    }
    println!(
        "PASS: HOME lookup, check bypass, legacy rejection, unified JSON name and backup selection"
    );
    Ok(())
}
