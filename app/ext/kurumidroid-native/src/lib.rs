// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-3.0-only

//! NSH native module connecting Kurumidroid UI to the daemon over Linux UDS or
//! Android Binder with strict root permission verification.

#[cfg(target_os = "android")]
mod binder_probe;
mod bridge;
#[cfg(target_os = "linux")]
mod uds_probe;

use nsh_core::prelude::*;

/// Native UDS/Binder daemon bridge with root permission verification.
#[module]
pub struct DaemonBridge;

#[module]
impl DaemonBridge {
    /// Returns host platform, expected daemon transport (`uds` or `binder`), and process UIDs as JSON.
    pub fn platform_info() -> String {
        bridge::platform_info_json()
    }

    /// Verifies root permission and connects to the Kurumidroid daemon over UDS or Binder.
    pub async fn connect(
        binary_path: Option<String>,
        home_path: Option<String>,
    ) -> Result<String, String> {
        blocking(move || bridge::connect(binary_path, home_path))
            .await
            .map_err(|error| format!("bridge connect task failed: {error}"))?
    }

    /// Disconnects the root daemon bridge and closes active terminal sessions.
    pub async fn disconnect() -> Result<bool, String> {
        blocking(bridge::disconnect)
            .await
            .map_err(|error| format!("bridge disconnect task failed: {error}"))?
    }

    /// Invokes a JSON-RPC method on the active root-verified UDS/Binder daemon bridge.
    pub async fn call(method: String, params_json: String) -> Result<String, String> {
        blocking(move || bridge::call(&method, &params_json))
            .await
            .map_err(|error| format!("bridge call task failed: {error}"))?
    }

    /// Drains queued terminal output and exit events as a JSON array.
    pub async fn poll_terminal_events(wait_ms: Option<u32>) -> Result<String, String> {
        blocking(move || bridge::poll_terminal_events(wait_ms))
            .await
            .map_err(|error| format!("terminal poll task failed: {error}"))?
    }

    /// Stages a base64-encoded file into a temporary directory and returns its host path.
    pub async fn stage_temp_file(file_name: String, data_b64: String) -> Result<String, String> {
        blocking(move || bridge::stage_temp_file(&file_name, &data_b64))
            .await
            .map_err(|error| format!("file staging task failed: {error}"))?
    }

    /// Reads a local file from disk and returns its base64-encoded contents.
    pub async fn read_file_base64(path: String) -> Result<String, String> {
        blocking(move || bridge::read_file_base64(&path))
            .await
            .map_err(|error| format!("file read task failed: {error}"))?
    }
}

/// Registers the `kurumidroid/native` module for TSX imports.
#[native_module("kurumidroid/native")]
fn native(registry: &mut Registry) {
    registry.module::<DaemonBridge>();
}
