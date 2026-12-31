// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{env, path::Path};

use anyhow::Result;

#[path = "../../webui/bundle.rs"]
mod webui;

fn main() -> Result<()> {
    let workspace = Path::new("../..");
    let project = workspace.join("webui");
    let release = env::var("PROFILE")? == "release";
    println!("cargo:rerun-if-env-changed=KURUMIDROID_WEBUI_PREBUILT");
    let assets = match env::var_os("KURUMIDROID_WEBUI_PREBUILT") {
        Some(path) if path == "1" => webui::browser_dir(&project, release).join("gen/web"),
        Some(path) if !path.is_empty() && path != "0" => workspace.join(path),
        _ => {
            for input in webui::INPUTS {
                println!("cargo:rerun-if-changed={}", project.join(input).display());
            }
            webui::build(&project, release)?
        }
    };
    webui::validate(&assets)?;
    println!("cargo:rerun-if-changed={}", assets.display());
    println!("cargo:rustc-env=KURUMIDROID_WEBUI_DIR={}", assets.display());
    Ok(())
}
