// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    env, fs,
    io::ErrorKind,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, ensure};

pub const INPUTS: &[&str] = &[
    "src",
    "assets",
    "locales",
    "icon.svg",
    "tessera.toml",
    "build.rs",
    "Cargo.toml",
    "Cargo.lock",
];

pub fn browser_dir(project: &Path, release: bool) -> PathBuf {
    let profile = if release { "release" } else { "debug" };
    project.join("target/browser").join(profile)
}

pub fn build(project: &Path, release: bool) -> Result<PathBuf> {
    // cargo-tessera writes gen/web next to the manifest. Give each profile its
    // own build directory and share only the source inputs and Cargo cache.
    let browser = browser_dir(project, release);
    fs::create_dir_all(&browser)?;
    for input in INPUTS {
        let dest = browser.join(input);
        if matches!(*input, "Cargo.toml" | "Cargo.lock") {
            fs::copy(project.join(input), dest)?;
            continue;
        }
        let link = Path::new("../../..").join(input);
        if let Err(error) = symlink(&link, &dest)
            && (error.kind() != ErrorKind::AlreadyExists || dest.read_link()? != link)
        {
            return Err(error.into());
        }
    }
    let mut command = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    command
        .current_dir(&browser)
        .env("CARGO_TARGET_DIR", project.join("target").canonicalize()?)
        .env_remove("CARGO_BUILD_TARGET_DIR")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_BUILD_TARGET")
        .args(["tessera", "web", "build"]);
    if release {
        command.arg("--release");
    }
    let status = command
        .status()
        .context("Failed to run cargo tessera web build")?;
    ensure!(status.success(), "WebUI build failed ({status})");
    Ok(browser.join("gen/web"))
}

pub const BROWSER_FILES: &[&str] = &[
    "app/manifest.webmanifest",
    "app/favicon.ico",
    "app/icon-180.png",
    "app/icon-192.png",
    "app/icon-512.png",
    "pkg-web/kurumidroid_webui.js",
    "pkg-web/kurumidroid_webui_bg.wasm",
];

pub fn validate(directory: &Path) -> Result<()> {
    for file in BROWSER_FILES {
        let path = directory.join(file);
        ensure!(
            path.is_file() && path.metadata()?.len() > 0,
            "Missing or empty WebUI asset: {}. Build with cargo xtask webui first.",
            path.display()
        );
        eprintln!("WebUI {file}: {} bytes", path.metadata()?.len());
    }
    let assets = directory.join("tessera/kurumidroid-webui");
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
