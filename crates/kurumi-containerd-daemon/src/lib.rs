// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

//! Local daemon transport and typed container operations.

use kurumi_containerd_error::Result;

#[cfg(target_os = "android")]
mod binder;
mod client;
mod server;
mod service;
#[cfg(target_os = "linux")]
mod socket;
mod worker;

#[cfg(target_os = "android")]
use binder as transport;
#[cfg(target_os = "android")]
pub use binder::serve_binder;
pub use client::{Client, ClientLog, CommandHandle};
#[cfg(target_os = "linux")]
pub use kurumi_containerd_host::logs::SOCKET_PATH;
pub use server::{DaemonStatus, LogReceivers, handoff_entry, serve};
pub use service::{Job, Operation, Request, Response, Service};
#[cfg(target_os = "linux")]
use socket as transport;

/// Internal CLI entry point used by the autostart client.
pub const SERVE_COMMAND: &str = "__daemon";

const MAX_FRAME: usize = 4 * 1024 * 1024;

fn read_frame<T>(mut reader: impl std::io::Read) -> Result<T>
where
    T: serde::de::DeserializeOwned,
{
    let mut length = [0; 4];
    reader.read_exact(&mut length)?;
    let length = u32::from_be_bytes(length) as usize;
    kurumi_containerd_error::ensure!(length <= MAX_FRAME, "daemon message exceeds size limit");
    let mut data = vec![0; length];
    reader.read_exact(&mut data)?;
    Ok(serde_json::from_slice(&data)?)
}

fn write_frame(writer: impl std::io::Write, value: &impl serde::Serialize) -> Result<()> {
    write_data(writer, &serde_json::to_vec(value)?)
}

fn write_data(mut writer: impl std::io::Write, data: &[u8]) -> Result<()> {
    kurumi_containerd_error::ensure!(data.len() <= MAX_FRAME, "daemon message exceeds size limit");
    writer.write_all(&u32::try_from(data.len())?.to_be_bytes())?;
    writer.write_all(data)?;
    Ok(())
}

#[derive(serde::Serialize, serde::Deserialize)]
struct WireRequest {
    request: Option<Request>,
    attach_stdio: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    client_log: String,
}

#[derive(serde::Serialize)]
struct WireRequestRef<'a> {
    request: Option<&'a Request>,
    attach_stdio: bool,
    #[serde(skip_serializing_if = "str::is_empty")]
    client_log: &'a str,
}

impl WireRequestRef<'_> {
    fn write(&self, writer: impl std::io::Write) -> Result<()> {
        let data = serde_json::to_vec(self)?;
        // Diagnostics must never push an otherwise valid request over the frame limit.
        if data.len() > MAX_FRAME && !self.client_log.is_empty() {
            return write_frame(
                writer,
                &Self {
                    client_log: "",
                    ..*self
                },
            );
        }
        write_data(writer, &data)
    }
}

#[cfg(test)]
#[path = "../tests/unit/tests.rs"]
mod tests;
