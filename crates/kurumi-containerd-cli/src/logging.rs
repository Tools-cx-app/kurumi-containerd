// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::io::{self, IsTerminal, Write};

use kurumi_containerd_abi::process::effective_uid;
use kurumi_containerd_daemon::ClientLog;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::prelude::*;

const CLIENT_ACTIVITY: &str = "kurumi_client_activity";

fn diagnostic_stream() -> impl Write + IsTerminal {
    #[cfg(debug_assertions)]
    {
        io::stdout()
    }
    #[cfg(not(debug_assertions))]
    {
        io::stderr()
    }
}

pub(super) fn init(verbose: bool, command: &str, name: Option<&str>) {
    let client_layer = (effective_uid() == 0).then(|| {
        tracing_subscriber::fmt::layer()
            .with_target(false)
            .with_ansi(false)
            .with_writer(|| ClientLog)
    });
    let terminal_layer = tracing_subscriber::fmt::layer()
        .with_target(false)
        .with_ansi(diagnostic_stream().is_terminal() && std::env::var_os("NO_COLOR").is_none())
        .with_writer(diagnostic_stream)
        .with_filter(filter_fn(|metadata| {
            metadata.target() != CLIENT_ACTIVITY
                && !metadata.target().starts_with("rsbinder")
                && !metadata.target().starts_with("rsproperties")
        }));
    tracing_subscriber::registry()
        .with(if verbose {
            LevelFilter::DEBUG
        } else {
            LevelFilter::INFO
        })
        .with(terminal_layer)
        .with(client_layer)
        .init();
    tracing::info!(target: CLIENT_ACTIVITY, command, name, pid = std::process::id(), "command started");
}
