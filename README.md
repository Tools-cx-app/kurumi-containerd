# Kurumidroid

[[zh](README_CN.md) / [en](README.md)]

Kurumidroid is a privileged Linux/Android container runtime, command-line tool,
and native management application written in Rust and Native Shell (`nsh`). It
manages lightweight system containers with Linux namespaces, mounts, cgroups,
networking, and a persistent JSON configuration.

The name **Kurumidroid** combines the Japanese romanization of 胡桃 (“walnut”)
with “droid”, reflecting the project's Linux and Android focus.

This repository contains the Rust runtime/CLI/daemon/API workspace (`crates/`)
and the cross-platform Linux and Android native GUI application (`app/`, package
ID `com.hutao.kurumidroid`) built with `nsh` 0.12 and `nsh-miuix`. The native
app bundles `kurumidroid`, connects locally over root-verified UDS (Linux) or
Binder (Android), and can attach to an existing daemon or automatically start
its bundled daemon in the app data directory.

> Kurumidroid is a container runtime, not a security sandbox. Run only root
> filesystems and commands you trust.

## Features

- Directory, ext4 image, btrfs image, and block-device root filesystems
- Local tar/ZIP rootfs installation into directories or sparse ext4 images
- CLI/TUI rootfs backup for stopped containers in `.zst`, `.xz`, `.zip`, or `.tar`
- Mount, PID, UTS, IPC, and optional network namespaces
- Explicit shared PID/IPC mode for trusted services on kernels without those namespaces
- Host, isolated, NAT, and existing-bridge networking
- cgroup v1 and v2 memory, CPU, and process limits
- Bind mounts and volatile OverlayFS
- Background monitoring and foreground PTY consoles
- Container entry and command execution without an external `nsenter`
- Persistent, PID-reuse-resistant runtime state
- Seccomp filtering and read-only kernel views
- Optional user-namespace support for nested Docker, Podman, Flatpak, and Bubblewrap workloads
- Optional Android host integration (`storage`, `gpu`, `binder`, Termux X11/VirGL/PulseAudio, SELinux)
- Native Linux and Android GUI app (`app/`, `com.hutao.kurumidroid`) over root-verified UDS/Binder
- Magisk, KernelSU, and APatch module with container boot startup

## Requirements

- A Linux or Android host kernel with the facilities listed in [Host kernel requirements](docs/en/kernel-features.md)
- Root privileges
- Rust 1.85 or newer for the 2024 edition
- `ip` for NAT or bridge networking, plus host `iptables` for NAT
- cgroup v1/v2 for isolated resource limits; writable exclusive cgroup v2 always in shared mode
- A prepared Linux root filesystem containing an init executable

Run the host capability checks before starting a container:

```bash
sudo cargo run --release -p kurumidroid --features servicectl -- check
```

## Build

Local runtime builds and CI both use `cargo xtask`. Native GUI app builds use
`nsh` 0.12 (`app/`); see [Native app builds](docs/en/development.md#native-app-builds).

```bash
cargo xtask build --release
cargo xtask build --release --with-tui
cargo xtask dist --target x86_64-unknown-linux-gnu --release
```

`build` defaults to debug; `--release` also enables `servicectl` for shared PID/IPC
support. `--with-tui` enables the terminal manager on Linux. A host build writes
`target/release/kurumidroid`; `--target` selects a Linux triple or Android
triple/ABI, with output under `target/<triple>/<profile>/`.

`dist` builds and packages into `dist/`. `package` accepts the same options and
packages an existing binary, optionally selected with `--binary <path>`.
GNU Linux targets produce tar.xz, Debian and RPM packages; musl and Android
produce tar.xz. Native packages need `readelf`, `dpkg-deb`, `rpmbuild` and `rpm`.
Android builds need the NDK and cargo-ndk, using API 29 (Android 10).

CI and releases build Linux artifacts for x86_64, aarch64, armv7 and riscv64
with musl; Android artifacts use the NDK for all four CI ABIs and omit TUI.
Linux artifacts include release builds with and without TUI. See [Development](docs/en/development.md)
for module packaging and cross-compilation examples, or run `cargo xtask --help`.
Direct Cargo builds still support `--features tui,servicectl`; both features are
disabled by default and Cargo profiles alone do not enable them.

## Benchmarks

Run the benchmarks without root:

```bash
cargo bench -p kurumidroid-host --bench archive
cargo bench -p kurumidroid-config --bench config --features servicectl
```

The archive suite measures directory rootfs installation (format detection,
decompression, extraction and commit) for tar, gzip, xz, zstd and ZIP, plus backup
and compression for tar, xz, zstd and ZIP through the production `Rootfs` APIs.
It uses two deterministic workloads: 256 files of 4 KiB and four files of 1 MiB,
mixing text with pseudo-random bytes. Throughput counts uncompressed file bytes.
Archive generation and byte-for-byte round-trip checks happen outside the timed
loops. Each iteration uses a fresh destination; temporary directory setup and
cleanup are excluded. Production staging, metadata handling and backup `fsync`
remain timed. Slow archive cases use 10 samples.

Criterion measures JSON parsing, environment parsing (8, 64 and 512 entries),
configuration loading, and container path resolution with direct paths and symlinks.
The `servicectl` feature adds shared-mode JSON parsing and loading with both the
built-in init and an explicit supervisor.
Temporary rootfs and configuration fixtures are prepared outside the timed loops.
Filesystem benchmarks use warm caches and do not measure container startup or
image mounting. Results are saved under `target/criterion/` using Cargo's default
optimized bench profile.
The separate [Benchmarks workflow](.github/workflows/benchmarks.yml) runs these
two suites as parallel jobs and uploads `benchmark-results-archive` and
`benchmark-results-config` artifacts.
Each job also writes mean timings and throughput directly to the Actions Summary.

To compare changes on the same host:

```bash
cargo bench -p kurumidroid-host --bench archive -- --save-baseline before
# Make the change, then compare against the saved baseline.
cargo bench -p kurumidroid-host --bench archive -- --baseline before
```

### PID/IPC lifecycle comparison

On Linux with root, a static C toolchain and writable cgroup v2, compare an
isolated supervisor, a shared supervisor and the shared built-in init:

```bash
cargo xtask build --release
sudo target/release/kurumidroid check
sudo target/debug/xtask test shared-pid-ipc-bench target/release/kurumidroid --iterations 20
```

After one warmup per mode, the benchmark rotates the order and reports median and
P95 CLI latency for `start`, `run`, `restart` and `stop`. All modes execute the
same static probe. Only the two supervisor modes report additional timings to
the readiness marker. Without PID or IPC namespace interfaces, the benchmark skips
the isolated baseline. CI publishes the report in the Actions Summary and as
`benchmark-results-shared-pid-ipc`.

## Releases

Push a version tag matching `[workspace.package].version` in `Cargo.toml`
(for example, `git tag v0.2.1 && git push origin v0.2.1`) to automatically
build and publish a GitHub Release. Tags with a prerelease suffix are marked
as prereleases. Publication waits for all platform builds to succeed.

- musl Linux (x86_64, aarch64, armv7, riscv64) and Android (all four CI ABIs): `.tar.xz`.
- Native GUI app packages repacked with bundled `kurumidroid` daemon binaries: Linux `x86_64` (`.tar.gz`, `.deb`) and Android APKs (`arm64-v8a`, `armeabi-v7a`, `x86_64`).
- Android root module ZIP (`kurumidroid-<version>-android-module.zip`).
- `SHA256SUMS` contains checksums for all release packages.

CI and tagged releases provide release builds only, including Linux builds with TUI.
Debug builds write diagnostic logs to stdout; release builds use stderr.
Both Debian/RPM variants install the same package and executable paths; install one
variant at a time. The Android root module continues to use release binaries.
In CI and releases, `.github/workflows/app.yml` builds base app packages in parallel
with daemon binaries, and `.github/workflows/app-repack.yml` injects the matching
`kurumidroid` binary into each package (and re-signs Android APKs).

To enable Telegram notifications for successful CI builds and published releases,
configure the repository Actions secrets `BOT_TOKEN` and `CHAT_ID`. The bot needs
permission to send messages and documents to the target chat. CI attaches one
`.tar.gz` per platform build, including Linux TUI variants, the repacked Linux
and Android native app packages, and the Android module ZIP. After publication,
the release workflow downloads the published packages, verifies them against
`SHA256SUMS` and attaches both the packages and checksum file.
Chat members can download these files directly from Telegram without GitHub access.
Pull requests and runs missing either secret skip notifications.

Archives contain the executable, license, READMEs and example configuration.
Debian/RPM packages install the executable into `/usr/bin` and documentation
and the example configuration into `/usr/share/doc/kurumidroid`.
GNU packages require the libc version used by the build toolchain or newer;
use the musl archives when a portable Linux binary is needed.

## Quick Start

Create a configuration from the example and update the rootfs path:

```bash
sudo -H sh -c 'mkdir -p "$HOME/.kurumidroid" && exec vi "$HOME/.kurumidroid/config.json"'
```

Save all settings in this file, using [config.example.json](config.example.json) as a reference. Set your rootfs path:

```json
{
  "listen": {"port": 8080},
  "containers": [
    {
      "runtime": {},
      "container": {"name": "debian", "rootfs": "/srv/kurumidroid/debian/rootfs"}
    }
  ]
}
```

```bash
sudo -H ./target/release/kurumidroid install ./rootfs.tar.zst
sudo -H ./target/release/kurumidroid start
sudo -H ./target/release/kurumidroid info
sudo -H ./target/release/kurumidroid enter
sudo -H ./target/release/kurumidroid stop
```

For interactive management of all registered containers, run
`sudo -H ./target/release/kurumidroid tui`. Select a running container and press
`s` to manage its systemd or OpenRC services in the current terminal.
See [CLI usage](docs/en/usage.md) and [service controls](docs/en/usage.md#manage-container-services).

Kernels without PID/IPC namespaces can explicitly use
`"isolation": "shared-pid-ipc"`. Omit `init` to keep the container running for
`run` and `enter` without installing a supervisor. The built-in process does not
start distribution services; specify a foreground supervisor for that. There is no
automatic fallback. This trusted mode shares host-visible PIDs and IPC, requires
cgroup v2 (not `cgroup.kill`), and does not support a normal systemd system instance.
The [deployable Dinit + s6/servicectl example](docs/en/servicectl.md) includes pinned
upstream prerequisites, bootstrap/rollback, a demo unit and smoke commands. Go is
only used to build the rootfs tools, never added to Kurumidroid's Rust dependencies.
Actual isolation is recorded in daemon memory per running generation; editing config does not
change `run`, `enter`, `info`, `stop` or validation `scan`. `check` remains
HOME/config-independent and reports each mode's requirements.


The JSON configuration format and path rules are documented in
[Configuration](docs/en/configuration.md). For migration from the removed
`-c/--config` entry points, see the [migration guide](docs/en/migration-config-pointer.md).

Back up a stopped container with
`sudo -H ./target/release/kurumidroid backup debian ./debian.zst`, or select
Backup in the TUI. The ID is the same `container.name` used by the runtime and TUI.
See [backup and restore](docs/en/usage.md#back-up-a-container) for metadata limits
and configuration files that must be saved separately.

To move the rootfs and configuration together, use `export debian ./debian.kurumidroid`.
On the destination, `import ./debian.kurumidroid --inspect` lists the external paths to map.
The CLI and TUI both support [portable package import](docs/en/usage.md#portable-packages).

The CLI starts a detached daemon automatically when absent. Linux uses
`/var/kurumidroid/socket.sock`. Android uses the `kurumidroid` Binder service
through `rsbinder`, with no socket fallback. For smooth upgrades, clients also
fall back to root-verified pre-rename `kurumi-containerd` endpoints
(`/var/kurumi/socket.sock` on Linux and `kurumi.containerd` on Android) when
containers are already running there. The API keeps logs in memory until restart.
Read daemon and CLI diagnostics at `/api/v1/logs/daemon` and background console output at
`/api/v1/logs/boot` for all containers or `/api/v1/logs/{container}/boot` for one.
Runtime state and recovery metadata
stay in memory. Daemon exit terminates tracked containers and triggers cleanup.

The daemon also launches the built-in [HTTP API](docs/en/api.md) at `127.0.0.1:8080/api/v1`.
All requests require a Bearer token. The default token file is `/var/kurumidroid/api.token`
on Linux and `/dev/kurumidroid/api.token` on Android.
The API uses the daemon's startup `HOME`. Set `KURUMIDROID_API_READ_ONLY=true` or change
`KURUMIDROID_API_LISTEN` to another loopback address before starting the daemon.

## Commands

```text
install ARCHIVE [--size SIZE] [--force]
                        Install a local rootfs archive
backup CONTAINER_ID OUTPUT
                        Back up rootfs by its config.json name
export CONTAINER_ID PACKAGE
                        Export a portable container package
import PACKAGE          Inspect (--inspect) or import a new container
start [--foreground]   Start the configured container
stop                   Gracefully stop it
restart [--foreground] Stop and start it
enter [USER] [--shell COMMAND]
                        Open a login (default root), optionally choosing its shell
run COMMAND...          Run a non-interactive command
info                    Show live state and resource usage
pid                     Print the container init PID
show                    List containers tracked by daemon memory
scan                    Validate containers tracked by daemon memory
daemon-reload           Live-upgrade or cold-restart the running daemon
check                   Probe required host capabilities
```

## Documentation

Start with [Getting started](docs/en/getting-started.md), or browse the full documentation: [[zh](docs/zh/README.md) / [en](docs/en/README.md)].

| Guide | Language |
| --- | --- |
| CLI usage | [[zh](docs/zh/usage.md) / [en](docs/en/usage.md)] |
| Configuration reference | [[zh](docs/zh/configuration.md) / [en](docs/en/configuration.md)] |
| Runtime architecture | [[zh](docs/zh/architecture.md) / [en](docs/en/architecture.md)] |
| Implementation status | [[zh](docs/zh/status.md) / [en](docs/en/status.md)] |
| Android root module | [[zh](docs/zh/android-module.md) / [en](docs/en/android-module.md)] |
| Configuration migration | [[zh](docs/zh/migration-config-pointer.md) / [en](docs/en/migration-config-pointer.md)] |
| Troubleshooting | [[zh](docs/zh/troubleshooting.md) / [en](docs/en/troubleshooting.md)] |
| Development and verification | [[zh](docs/zh/development.md) / [en](docs/en/development.md)] |
| Shared-mode services and privileged acceptance | [[zh](docs/zh/servicectl.md) / [en](docs/en/servicectl.md)] |
| Shared-isolation compatibility notes | [[zh](docs/zh/shared-isolation-release.md) / [en](docs/en/shared-isolation-release.md)] |

## Acknowledgments

Special thanks to the following projects and their contributors:

- [Droidspaces](https://github.com/ravindu644/Droidspaces-OSS)
- [lxc](https://github.com/lxc/lxc)
- [Prslc](https://github.com/Prslc) — for the PTY ownership fix
- [ruri](https://github.com/RuriOSS/ruri) — reference for `binfmt_misc` setup and ELF architecture magic/mask data

## License

Kurumidroid is licensed under the GNU General Public License v3.0 only
(`GPL-3.0-only`). See
[LICENSE](LICENSE).
