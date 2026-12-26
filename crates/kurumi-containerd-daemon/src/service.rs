// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::path::PathBuf;

use kurumi_containerd_config::Config;
use kurumi_containerd_error::{ErrorContext as _, Result, ensure};
use kurumi_containerd_host::check::{HostCapabilities, HostCheck, HostCheckReport};
use kurumi_containerd_runtime::{ContainerInfo, ContainerState, Runtime, RuntimeRegistry};
use serde::{Deserialize, Serialize};

use crate::DaemonStatus;

/// A transport-independent request with the caller's resolved configuration.
#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub config: Option<Config>,
    pub operation: Operation,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum Operation {
    Install {
        archive: PathBuf,
        size: Option<u64>,
        force: bool,
    },
    Backup {
        output: PathBuf,
    },
    Export {
        output: PathBuf,
    },
    Start {
        foreground: bool,
    },
    Stop,
    Restart {
        foreground: bool,
    },
    Enter {
        user: String,
        shell: Option<String>,
    },
    Run {
        command: Vec<String>,
    },
    Info,
    Stats,
    Pid,
    List,
    Scan,
    Check,
    DaemonStatus,
    LiveReload {
        check: bool,
        expected: DaemonStatus,
        target: String,
    },
}

impl Operation {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::Install { .. } => "install",
            Self::Backup { .. } => "backup",
            Self::Export { .. } => "export",
            Self::Start { .. } => "start",
            Self::Stop => "stop",
            Self::Restart { .. } => "restart",
            Self::Enter { .. } => "enter",
            Self::Run { .. } => "run",
            Self::Info => "info",
            Self::Stats => "stats",
            Self::Pid => "pid",
            Self::List => "list",
            Self::Scan => "scan",
            Self::Check => "check",
            Self::DaemonStatus => "daemon_status",
            Self::LiveReload { .. } => "live_reload",
        }
    }

    pub(crate) fn uses_stdio(&self) -> bool {
        matches!(
            self,
            Self::Start { .. } | Self::Restart { .. } | Self::Run { .. } | Self::Enter { .. }
        )
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "result", content = "value", rename_all = "snake_case")]
pub enum Response {
    Done,
    Started {
        state: ContainerState,
        foreground: bool,
    },
    Status(i32),
    Info(ContainerInfo),
    Stats(kurumi_containerd_host::cgroup::ResourceUsage),
    Pid(i32),
    Containers(Vec<ContainerState>),
    Check(HostCheckReport),
    DaemonStatus(DaemonStatus),
    LiveReload {
        status: DaemonStatus,
        target: String,
    },
    Error(String),
}

#[derive(Default)]
pub struct Service {
    pub(crate) registry: RuntimeRegistry,
}

pub struct Job {
    runtime: Option<Runtime>,
    operation: Operation,
    configured_foreground: bool,
}

impl Service {
    pub(crate) fn shutdown(self) -> Result<()> {
        self.registry.shutdown(std::time::Duration::from_secs(25))
    }

    /// Resolves the request against the daemon's state before handing it to a worker.
    /// # Errors
    /// Returns an error when configuration or in-memory state is unavailable.
    pub fn prepare(&mut self, request: Request) -> Result<Result<Job, Response>> {
        ensure!(
            !matches!(
                request.operation,
                Operation::DaemonStatus | Operation::LiveReload { .. }
            ),
            "daemon control requires the main loop"
        );
        if matches!(request.operation, Operation::List | Operation::Scan) {
            return Ok(Err(Response::Containers(self.registry.list()?)));
        }
        // Host probes fork, so run them in a single-threaded worker without opening a container.
        if matches!(request.operation, Operation::Check) {
            return Ok(Ok(Job {
                runtime: None,
                operation: Operation::Check,
                configured_foreground: false,
            }));
        }
        let config = request
            .config
            .context("container configuration is required")?;
        let name = &config.container.name;
        ensure!(
            RuntimeRegistry::valid_name(name),
            "invalid container name: {name}"
        );
        let configured_foreground = config.container.foreground;
        Ok(Ok(Job {
            runtime: Some(self.registry.open(config)?),
            operation: request.operation,
            configured_foreground,
        }))
    }
}

impl Job {
    pub(crate) fn cancellable(&self) -> bool {
        matches!(self.operation, Operation::Run { .. })
    }

    /// Executes a prepared operation in a dedicated single-threaded process.
    /// Frontends should submit requests through `Client` when running on a threaded executor.
    /// # Errors
    /// Returns container operation failures.
    pub fn execute(self) -> Result<Response> {
        if matches!(self.operation, Operation::Check) {
            return HostCapabilities.check().map(Response::Check);
        }
        let runtime = self.runtime.context("container runtime is required")?;
        Ok(match self.operation {
            Operation::Install {
                archive,
                size,
                force,
            } => {
                runtime.install(&archive, size, force)?;
                Response::Done
            }
            Operation::Backup { output } => {
                runtime.backup(&output)?;
                Response::Done
            }
            Operation::Export { output } => {
                runtime.export(&output)?;
                Response::Done
            }
            Operation::Start { foreground } => Response::Started {
                state: runtime.start(foreground)?,
                foreground: foreground || self.configured_foreground,
            },
            Operation::Restart { foreground } => Response::Started {
                state: runtime.restart(foreground)?,
                foreground: foreground || self.configured_foreground,
            },
            Operation::Stop => {
                runtime.stop()?;
                Response::Done
            }
            Operation::Enter { user, shell } => {
                Response::Status(runtime.enter(&user, shell.as_deref())?)
            }
            Operation::Run { command } => Response::Status(runtime.run(&command)?),
            Operation::Info => Response::Info(runtime.info()?),
            Operation::Stats => Response::Stats(runtime.usage()?),
            Operation::Pid => Response::Pid(runtime.pid()?),
            Operation::List | Operation::Scan => unreachable!("handled by the registry"),
            Operation::Check => unreachable!("handled before container operations"),
            Operation::DaemonStatus | Operation::LiveReload { .. } => {
                unreachable!("main loop only")
            }
        })
    }
}
