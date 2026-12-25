// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::fs;

use anyhow::{Result, ensure};

use crate::{cargo, run, workspace};

pub fn build(release: bool) -> Result<()> {
    let mut command = cargo();
    command
        .current_dir(workspace().join("webui"))
        .env_remove("CARGO_BUILD_TARGET")
        .args(["tessera", "web", "build"]);
    if release {
        command.arg("--release");
    }
    run(&mut command)?;
    validate()
}

pub fn prepare(release: bool) -> Result<()> {
    // Cross-compilation jobs can share a single browser build from the same revision.
    if std::env::var_os("KURUMI_WEBUI_PREBUILT").is_some_and(|value| value == "1") {
        validate()
    } else {
        build(release)
    }
}

fn validate() -> Result<()> {
    let directory = workspace().join("webui/gen/web");
    let host = workspace().join("webui/static");
    let entry = fs::read_to_string(host.join("index.html"))?;
    for reference in ["./boot.js", "./host.css", "./app/manifest.webmanifest"] {
        ensure!(
            entry.contains(reference),
            "Missing relative WebUI reference {reference}"
        );
    }
    for file in [
        "boot.js",
        "files.js",
        "host.css",
        "app/manifest.webmanifest",
        "app/icon-192.png",
        "pkg-web/kurumi_webui.js",
        "pkg-web/kurumi_webui_bg.wasm",
    ] {
        let path = if file.contains('/') {
            directory.join(file)
        } else {
            host.join(file)
        };
        ensure!(
            path.is_file() && path.metadata()?.len() > 0,
            "Missing or empty WebUI asset: {}. Build with cargo xtask webui first.",
            path.display()
        );
        eprintln!("WebUI {file}: {} bytes", path.metadata()?.len());
    }
    let assets = directory.join("tessera/kurumi-webui");
    let mut fonts = Vec::new();
    for version in fs::read_dir(assets)? {
        for hash in fs::read_dir(version?.path())? {
            for file in fs::read_dir(hash?.path())? {
                let file = file?;
                if file.metadata()?.len() > 0 {
                    fonts.push(file.file_name());
                }
            }
        }
    }
    for name in ["NotoSansSC.otf", "FiraMono.ttf"] {
        ensure!(
            fonts.iter().any(|file| file == name),
            "Missing WebUI font {name}"
        );
    }
    Ok(())
}
