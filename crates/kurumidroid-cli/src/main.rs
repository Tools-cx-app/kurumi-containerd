// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::path::PathBuf;

use clap::{CommandFactory as _, FromArgMatches as _, Parser, Subcommand};
use kurumidroid_config::ConfigEntry;
use kurumidroid_daemon::{Client, Operation, Request, Response, serve};
use kurumidroid_error::{ErrorContext as _, Result, bail};
use kurumidroid_host::check::{HostCapabilities, HostCheck};

mod bridge;
mod logging;
mod migration;
mod output;

#[derive(Debug, Parser)]
#[command(version, about = "Privileged Linux container runtime")]
struct Cli {
    /// Select a configuration entry by its container name.
    #[arg(long)]
    name: Option<String>,
    /// Include debug diagnostics on the build-selected logger stream.
    #[arg(short, long, default_value = "false")]
    verbose: bool,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Run the daemon process.
    #[command(name = "__daemon", hide = true)]
    Daemon,
    #[cfg(target_os = "android")]
    #[command(name = "__binder", hide = true)]
    Binder,
    /// Try a live upgrade. A cold fallback stops managed containers. Start the daemon if absent.
    DaemonReload {
        /// Require a live upgrade. Never fall back to stopping managed containers.
        #[arg(long)]
        live: bool,
        /// Only check live upgrade compatibility. Never start or restart the daemon.
        #[arg(long)]
        check: bool,
        /// Stop managed containers and restart the daemon without trying a live upgrade.
        #[arg(long, conflicts_with_all = ["live", "check"])]
        cold: bool,
    },
    /// Validate or resume an inherited daemon image.
    #[command(name = "__handoff", hide = true)]
    Handoff {
        mode: String,
        manifest: i32,
        report: Option<i32>,
    },
    #[command(name = "__api", hide = true, about = "Run the daemon-managed HTTP API")]
    Api {
        #[arg(long, env = "KURUMIDROID_API_LISTEN")]
        listen: Option<std::net::SocketAddr>,
        #[arg(long, env = "KURUMIDROID_API_TOKEN_FILE")]
        token_file: Option<PathBuf>,
        #[arg(long, env = "KURUMIDROID_API_READ_ONLY")]
        read_only: bool,
        #[arg(long, env = "KURUMIDROID_API_MAX_CONNECTIONS", default_value_t = 64, value_parser = clap::value_parser!(u16).range(1..=1024))]
        max_connections: u16,
        #[arg(long = "map", env = "KURUMIDROID_API_MAPPINGS", value_delimiter = ',', value_name = "KEY=PATH", value_parser = migration::parse_mapping)]
        mappings: Vec<(String, PathBuf)>,
    },
    /// Run the root-verified UDS/Binder stdio bridge for the native app.
    #[command(name = "__app-bridge", hide = true)]
    AppBridge,
    /// Install a local rootfs archive into the configured target.
    Install {
        /// Local tar or ZIP rootfs archive.
        archive: PathBuf,
        /// Sparse ext4 image size, required only for `rootfs_image` targets.
        #[arg(long, value_parser = parse_size)]
        size: Option<u64>,
        /// Atomically replace an existing rootfs target.
        #[arg(long)]
        force: bool,
    },
    /// Back up a stopped container's rootfs, selecting its container name.
    Backup {
        /// Container ID: the exact name in $HOME/.kurumidroid/config.json.
        container_id: String,
        /// New archive path ending in .zst, .xz, .zip or .tar.
        output: PathBuf,
    },
    /// Export a stopped container and its configuration to a new migration package.
    Export {
        /// Exact name of the registered container.
        container_id: String,
        /// New local package, conventionally ending in .kurumidroid.
        output: PathBuf,
    },
    /// Inspect a migration package or import it as a new stopped container.
    Import {
        package: PathBuf,
        /// Show the package name, checksum and external host paths without installing.
        #[arg(long, conflicts_with_all = ["mappings", "size"])]
        inspect: bool,
        /// Map a host dependency from the manifest to an absolute path. Repeat for each key.
        #[arg(long = "map", value_name = "KEY=PATH", value_parser = migration::parse_mapping)]
        mappings: Vec<(String, PathBuf)>,
        /// Install into a new sparse ext4 image of this size instead of a directory.
        #[arg(long, value_parser = parse_size)]
        size: Option<u64>,
    },
    /// Start the configured container.
    Start {
        /// Attach the container console to this terminal.
        #[arg(short, long)]
        foreground: bool,
    },
    /// Stop the configured container.
    Stop,
    /// Restart the configured container.
    Restart {
        /// Attach the container console to this terminal.
        #[arg(short, long)]
        foreground: bool,
    },
    /// Open an interactive login in the container.
    Enter {
        /// Login user.
        #[arg(default_value = "root")]
        user: String,
        /// Login shell command with an absolute container path and optional arguments; bypasses su.
        #[arg(long, value_name = "COMMAND")]
        shell: Option<String>,
    },
    /// Run a command in the container.
    #[command(visible_alias = "exec")]
    Run {
        #[arg(required = true, trailing_var_arg = true)]
        command: Vec<String>,
    },
    /// Show container status and resource usage.
    Info,
    /// Print the container init PID.
    Pid,
    /// List running containers.
    Show,
    /// Validate containers tracked by daemon memory.
    Scan,
    /// Check host capabilities.
    Check,
    /// Open the interactive container manager.
    #[cfg(feature = "tui")]
    Tui,
}

fn main() -> std::process::ExitCode {
    let mut matches = Cli::command().get_matches();
    let command = matches.subcommand_name().unwrap_or_default().to_owned();
    let cli = Cli::from_arg_matches_mut(&mut matches).unwrap_or_else(|error| error.exit());
    if let Commands::Handoff {
        mode,
        manifest,
        report,
    } = cli.command
    {
        // SAFETY: this is the first dispatch after exec, before logging, Binder,
        // threads, or any Rust owner of inherited non-standard descriptors.
        #[allow(unsafe_code)]
        return match unsafe { kurumidroid_daemon::handoff_entry(&mode, manifest, report) } {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("daemon handoff failed: {error:#}");
                std::process::ExitCode::FAILURE
            }
        };
    }
    #[cfg(target_os = "android")]
    if matches!(cli.command, Commands::Binder) {
        return match kurumidroid_daemon::serve_binder() {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("Binder frontend failed: {error:#}");
                std::process::ExitCode::FAILURE
            }
        };
    }
    if matches!(cli.command, Commands::Api { .. } | Commands::AppBridge) {
        tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(std::io::stderr)
            .init();
    } else if !matches!(cli.command, Commands::Daemon) {
        logging::init(cli.verbose, &command, cli.name.as_deref());
    }
    let status = match run(cli) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) if output::is_broken_pipe(&error) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(error = %format_args!("{error:#}"), "command failed");
            std::process::ExitCode::FAILURE
        }
    };
    kurumidroid_daemon::ClientLog::finish();
    status
}

#[allow(clippy::too_many_lines)]
fn run(cli: Cli) -> Result<()> {
    if matches!(cli.command, Commands::Check) {
        return check();
    }
    #[cfg(feature = "tui")]
    if matches!(cli.command, Commands::Tui) {
        return kurumidroid_tui::run(&std::env::current_exe()?);
    }
    if matches!(cli.command, Commands::Daemon) {
        return serve(cli.verbose);
    }
    if let Commands::Api {
        listen,
        token_file,
        read_only,
        max_connections,
        mappings,
    } = cli.command
    {
        return kurumidroid_api::serve(
            listen,
            token_file.as_deref(),
            read_only,
            max_connections,
            mappings,
        );
    }
    if matches!(cli.command, Commands::AppBridge) {
        return bridge::run(&std::env::current_exe()?, cli.verbose);
    }
    let executable = std::env::current_exe()?;
    let client = Client::new(&executable, cli.verbose);
    if let Commands::Import {
        package,
        inspect,
        mappings,
        size,
    } = cli.command
    {
        return migration::import(
            &client,
            &package,
            cli.name.as_deref(),
            inspect,
            &mappings,
            size,
        );
    }
    if let Commands::Export {
        container_id,
        output,
    } = cli.command
    {
        if cli.name.is_some() {
            bail!("export selects its container by CONTAINER_ID; do not supply --name");
        }
        return migration::export(&client, &container_id, &output);
    }
    if let Commands::DaemonReload { live, check, cold } = cli.command {
        let upgrade = if check || live {
            Some(client.live_reload(check)?)
        } else if cold {
            client.reload_daemon()?;
            None
        } else {
            client.reload_or_restart()?
        };
        if let Some((status, target)) = upgrade {
            let action = if check {
                "Live reload compatible"
            } else {
                "Daemon upgraded"
            };
            output::write(|out| {
                writeln!(
                    out,
                    "{action}: pid={} start={} build={} target={target} upgrades={}",
                    status.pid, status.start_time, status.build, status.upgrades
                )
            })?;
        } else {
            output::write(|out| writeln!(out, "Daemon ready"))?;
        }
        return Ok(());
    }
    if matches!(cli.command, Commands::Show | Commands::Scan) {
        let scan = matches!(cli.command, Commands::Scan);
        let response = client.request_with_stdio(&Request {
            config: None,
            operation: if scan {
                Operation::Scan
            } else {
                Operation::List
            },
        })?;
        let Response::Containers(states) = response else {
            bail!("unexpected daemon response: {response:?}");
        };
        output::write(|out| {
            if scan {
                output::recovered(out, &states)
            } else {
                output::containers(out, &states)
            }
        })?;
        return Ok(());
    }
    if let Commands::Install {
        archive,
        size,
        force,
    } = cli.command
    {
        let entry = ConfigEntry::prepare_install_home(cli.name.as_deref(), size.is_some())?;
        let config = entry.load_for_install()?;
        let target = config
            .container
            .rootfs
            .as_ref()
            .or(config.container.rootfs_image.as_ref())
            .context("rootfs target is not configured")?
            .clone();
        let archive = std::path::absolute(archive)?;
        client.request_with_stdio(&Request {
            config: Some(config),
            operation: Operation::Install {
                archive: archive.clone(),
                size,
                force,
            },
        })?;
        output::write(|out| {
            writeln!(
                out,
                "Rootfs installed: {} -> {}",
                archive.display(),
                target.display()
            )
        })?;
        return Ok(());
    }
    tracing::debug!(name = cli.name.as_deref(), "loading configuration registry");
    let entries = ConfigEntry::load_home()?;
    if let Commands::Backup {
        container_id,
        output,
    } = cli.command
    {
        if cli.name.is_some() {
            bail!("backup selects its container by CONTAINER_ID; do not supply --name");
        }
        let entry = ConfigEntry::select(&entries, Some(&container_id))?;
        let config = entry.load_config()?;
        client.request_with_stdio(&Request {
            config: Some(config),
            operation: Operation::Backup {
                output: std::path::absolute(&output)?,
            },
        })?;
        output::write(|out| {
            writeln!(
                out,
                "Container {container_id} backed up: {}",
                output.display()
            )
        })?;
        return Ok(());
    }
    let entry = ConfigEntry::select(&entries, cli.name.as_deref())?;
    let config = if matches!(
        cli.command,
        Commands::Start { .. } | Commands::Restart { .. }
    ) {
        entry.load_persistent()?
    } else {
        entry.load_config()?
    };
    let operation = match cli.command {
        Commands::Start { foreground } => Operation::Start { foreground },
        Commands::Stop => Operation::Stop,
        Commands::Restart { foreground } => Operation::Restart { foreground },
        Commands::Enter { user, shell } => Operation::Enter { user, shell },
        Commands::Run { command } => Operation::Run { command },
        Commands::Info => Operation::Info,
        Commands::Pid => Operation::Pid,
        _ => unreachable!("command handled before loading configuration"),
    };
    let response = client.request_with_stdio(&Request {
        config: Some(config),
        operation,
    })?;
    match response {
        Response::Done => output::write(|out| writeln!(out, "Container {} stopped", entry.name))?,
        Response::Started { state, foreground } => {
            output::write(|out| output::started(out, &state.name, state.init_pid, foreground))?;
        }
        Response::Status(status) if status != 0 => std::process::exit(status),
        Response::Status(_) => {}
        Response::Info(info) => output::write(|out| output::info(out, &info))?,
        Response::Pid(pid) => output::write(|out| output::pid(out, pid))?,
        response => bail!("unexpected daemon response: {response:?}"),
    }
    Ok(())
}

fn parse_size(value: &str) -> Result<u64, String> {
    let split = value
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(value.len());
    let (number, unit) = value.split_at(split);
    let number = number
        .parse::<u64>()
        .map_err(|_| "size must begin with a positive integer".to_owned())?;
    if number == 0 {
        return Err("size must be greater than zero".to_owned());
    }
    let multiplier = match unit.to_ascii_lowercase().as_str() {
        "" => 1,
        "k" | "kb" | "kib" => 1024,
        "m" | "mb" | "mib" => 1024_u64.pow(2),
        "g" | "gb" | "gib" => 1024_u64.pow(3),
        "t" | "tb" | "tib" => 1024_u64.pow(4),
        _ => return Err(format!("unsupported size unit: {unit}")),
    };
    number
        .checked_mul(multiplier)
        .ok_or_else(|| "size is too large".to_owned())
}

fn check() -> Result<()> {
    output::write(|out| writeln!(out, "Host: {}", std::env::consts::OS))?;
    let report = HostCapabilities.check()?;
    for capability in &report.capabilities {
        print_check(&capability.name, capability.available, &capability.detail)?;
    }
    if !report.required_namespaces_available() {
        bail!("required mount or UTS namespace is unavailable");
    }
    Ok(())
}

fn print_check(capability: &str, available: bool, detail: &str) -> Result<()> {
    output::write(|out| output::check(out, capability, available, detail))?;
    Ok(())
}

#[cfg(test)]
#[path = "../tests/unit/tests.rs"]
mod tests;
