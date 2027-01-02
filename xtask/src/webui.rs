// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{Context, Result, ensure};

pub const ROOT_FILES: &[&str] = &[
    "index.html",
    "manifest.webmanifest",
    "icon.svg",
    "favicon.ico",
    "icon-256.png",
    "icon-512.png",
];

pub fn build(project: &Path, _release: bool) -> Result<PathBuf> {
    if !project.join("node_modules").is_dir() {
        let mut install = Command::new("npm");
        install.current_dir(project);
        if project.join("package-lock.json").is_file() {
            install.arg("ci");
        } else {
            install.arg("install");
        }
        let status = install
            .status()
            .context("Failed to install WebUI npm dependencies")?;
        ensure!(status.success(), "WebUI npm install failed ({status})");
    }

    let status = Command::new("npm")
        .current_dir(project)
        .args(["run", "check"])
        .status()
        .context("Failed to run npm run check in webui/")?;
    ensure!(status.success(), "WebUI build failed ({status})");
    Ok(project.join("dist"))
}

pub fn validate(directory: &Path) -> Result<()> {
    for file in ROOT_FILES {
        let path = directory.join(file);
        ensure!(
            path.is_file() && path.metadata()?.len() > 0,
            "Missing or empty WebUI asset: {}. Build with cargo xtask webui first.",
            path.display()
        );
        eprintln!("WebUI {file}: {} bytes", path.metadata()?.len());
    }
    let assets = directory.join("assets");
    ensure!(
        assets.is_dir(),
        "Missing WebUI assets directory: {}",
        assets.display()
    );
    let mut has_js = false;
    let mut has_css = false;
    for entry in fs::read_dir(&assets)? {
        let entry = entry?;
        let path = entry.path();
        ensure!(
            path.is_file() && entry.metadata()?.len() > 0,
            "Invalid WebUI asset entry: {}",
            path.display()
        );
        let name = entry.file_name();
        let name = name.to_string_lossy();
        ensure!(
            !name.ends_with(".map"),
            "Unexpected source map in WebUI dist: {name}"
        );
        if name.ends_with(".js") || name.ends_with(".mjs") {
            has_js = true;
        } else if name.ends_with(".css") {
            has_css = true;
        }
        eprintln!("WebUI assets/{name}: {} bytes", entry.metadata()?.len());
    }
    ensure!(has_js, "Missing WebUI JavaScript bundle in assets/");
    ensure!(has_css, "Missing WebUI stylesheet bundle in assets/");
    Ok(())
}
