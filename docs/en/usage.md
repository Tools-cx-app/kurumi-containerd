# CLI usage

[简体中文](../zh/usage.md) | [English](../en/usage.md)

[Documentation](README.md)

Use this guide to select a configured container, install its rootfs, manage its
lifecycle, and export or recover it. Kurumidroid requires privileged host
operations; run only root filesystems and commands you trust.

## Invocation

```text
kurumidroid [--name NAME] [--verbose] COMMAND
```

The registry is `$HOME/.kurumidroid/config.json`: a nonempty JSON list of
complete configurations with unique `container.name` values. Most commands select
the only entry automatically. With multiple entries, put `--name NAME` before the
command. Names are case-sensitive. For `backup` and `export`, omit `--name` and
pass `container.name` as the positional `CONTAINER_ID`. For `import`, `--name`
supplies the new container's name. `check`, `show`, `scan`, `daemon-reload` and
`import PACKAGE --inspect` work independently of the configuration file.

The examples use `sudo -H`, selecting the registry under root's HOME. Both
`install` and `import` can create the registry. Changing HOME selects
a different registry. Most operations need root to create namespaces, mounts,
devices, cgroups, or network interfaces. See the [configuration
reference](configuration.md) for JSON and path rules and the [migration
guide](migration-config-pointer.md) for the removed configuration entry points.

```text
install ARCHIVE [--size SIZE] [--force]
backup CONTAINER_ID OUTPUT
export CONTAINER_ID PACKAGE
import PACKAGE [--inspect | [--map KEY=PATH]... [--size SIZE]]
start [--foreground]
stop
restart [--foreground]
enter [USER] [--shell COMMAND]
run COMMAND...          # alias: exec
info
pid
show
scan
daemon-reload [--cold | [--live] [--check]]
check
tui
```

`tui` is available only in builds with the optional feature described below.

## Output and diagnostics

Results and success confirmations are plain stdout text without timestamps or
log levels. `pid` prints just the init PID and a newline:

```bash
pid=$(sudo -H kurumidroid pid)
```

Diagnostic logs use stdout in debug builds and stderr in release builds. INFO is
the default level; `--verbose` or `-v` enables DEBUG too. Logs use color only when
their stream is a terminal and `NO_COLOR` is unset. Failures include the chain of
error causes and return nonzero; `run` and `enter` preserve the executed command's
exit status. Closing a pipe that reads command results does not cause a panic.

Foreground start/restart reports completion when the container exits. Background
start/restart confirms startup with the init PID. The TUI captures results and
diagnostics for noninteractive actions.

The daemon starts the [HTTP API](api.md) on `127.0.0.1:8080` by default, using its
startup `HOME`. Logs stay in API memory across a [live reload](#live-reload).
A cold restart clears them.
All endpoints require a Bearer token.

| GET path | Contents |
| --- | --- |
| `/api/v1/logs/daemon` | Daemon startup, requests, results, API and runtime diagnostics. Root CLI commands and diagnostics start with `[client]`. |
| `/api/v1/logs/boot` | Boot logs from all background containers with ANSI escapes removed. Each record starts with `[container-name]`. |
| `/api/v1/logs/{container}/boot` | Boot logs for one container, including background console stdout and stderr. |

Append `/stream` to any path to follow new records. Foreground consoles and `run` or
`enter` sessions send output to their caller. Long or partially written console lines
can span records.

After a cold restart, start containers in the background again to capture their consoles.

## Terminal manager

The `tui` Cargo feature is disabled by default. Enable it when building to include
the manager and its dependencies:

```bash
cargo build --release -p kurumidroid --features tui,servicectl
sudo -H kurumidroid tui
```

Without that feature, the `tui` subcommand does not exist. The ratatui manager lists
all entries in the HOME registry, including stopped containers. Each action runs
the same CLI executable with the same HOME registry. Available actions are
install, backup, start/stop/restart (including foreground modes), enter, run,
info, pid, show, scan, check, and package export, inspection and import. With a
missing or empty registry, **Check host**, **Inspect package** and **Import package**
are available.

| Context | Keys and behavior |
| --- | --- |
| Container list | `j`/`k` or up/down selects a container. |
| Action selection | `h`/`l` or left/right chooses an action; Enter opens its dialog. Unavailable actions explain why. |
| Panes | `Tab`/`Shift+Tab` changes focus between containers, details, and output. PageUp/PageDown scrolls the focused details or output independently. Selecting another container resets details scrolling. |
| Dialog fields | `Tab`/`Shift+Tab` moves between fields. Tab at the last `run` argument or package import mapping adds another field. Space toggles the selected install force field. |
| Submission | Enter submits. Stop, restart, scan, package import, and forced install require a second Enter to confirm the target. Validation errors stay in the dialog. |
| Navigation | Escape cancels a dialog; `r` reloads the registry; `q` exits when no command is running. |
| Container services | Select a running container and press `s` to open its [service list](#manage-container-services). |

Status refreshes periodically. Narrow terminals stack the list and details;
very small terminals display a resize hint. To back up, select a stopped container,
choose Backup, and provide a new path ending in `.zst`, `.xz`, `.zip`, or `.tar`.
The selected `container.name` supplies the ID. `run` takes an executable and separate
argument fields, without interpreting shell quoting or pipes. Captured output is
limited to the first 1 MiB.
The Enter dialog has an optional Shell command field: use `/bin/ash` or
`/bin/busybox ash` for Alpine, or leave it empty to use the default login behavior.

On Linux, interactive and foreground commands open a separate graphical terminal.
Detection tries `xterm`, `kitty`, then `alacritty`. Set
`KURUMIDROID_TERMINAL` to one of these executable names or its path to
override detection. The terminal stays open for reading the result; close it when
finished. These actions are unavailable on headless Linux and Android; other
noninteractive actions remain usable. An entry with `container.foreground: true`
also sends ordinary start/restart actions to the separate terminal.

### Manage container services

Select a running container and press `s`. The TUI uses the container's `run` command
to detect systemd or OpenRC and list each service's runtime and startup state. This
also works when BusyBox is PID 1 and OpenRC manages the services. The screen works
in a headless terminal with the `tui` feature alone. The container needs `/bin/sh`
and either `systemctl` or the OpenRC tools `rc-service`, `rc-status` and `rc-update`.

| Key | Action |
| --- | --- |
| ↑ / ↓ or `k` / `j` | Select a service. |
| Enter | Show the selected service's status. |
| `s` / `x` / `R` | Start, stop or restart the service. |
| `e` / `d` | Enable or disable startup. For OpenRC, this changes membership in the `default` runlevel. |
| `J` | Show the latest 100 journal entries for the selected systemd unit. Requires `journalctl` in the container. |
| PageUp / PageDown | Scroll command output. |
| `r` / Esc | Refresh the service list or return to the container list. |

Before applying a change, the TUI shows the service and container names. Press Enter
to confirm or Esc to cancel. After the command finishes, the TUI shows its exit
status and output and refreshes the service list.

## Install a local rootfs

`install` reads a local archive only: it does not download rootfs files or accept
URLs or registry sources. File headers, rather than extensions, identify tar,
gzip-compressed tar, XZ-compressed tar, Zstandard-compressed tar, or ZIP content.
For a directory target configured in the selected entry:

```bash
sudo -H kurumidroid install ./debian-rootfs.tar.zst
```

If the registry is missing or empty, or `--name NAME` selects a missing entry,
`install` first saves a default configuration. New entries use NAME, or `default`
when no name is supplied and the registry is empty. The default directory is
`$HOME/.kurumidroid/NAME.rootfs`; supplying `--size` instead selects a
`NAME.img` image. Existing entries retain their settings; multiple entries still
require `--name`, and invalid JSON is never overwritten. Configuration is saved
before extraction, so a failed installation leaves it available for editing or retry.

For a new sparse ext4 image, configure `container.rootfs_image` and supply its
logical size. Binary suffixes include `M`, `G`, `MiB`, and `GiB`:

```bash
sudo -H kurumidroid install ./debian-rootfs.tar.zst --size 8G
```

The container must be stopped. Existing targets require `--force`; replacement is
staged and renamed only after extraction and init validation succeed. Image
installation also needs `mke2fs` or `mkfs.ext4`, loop devices, and mount privileges.
`--size` is mandatory for image targets and rejected for directory targets.

Archive entries go directly into the rootfs top level: `sbin/init` must not sit
inside an extra distribution directory. ZIP cannot reliably preserve UID/GID or
device nodes. Prefer tar for system rootfs archives, and read the restore metadata
limits in the next section before choosing a backup format.

## Back up a container

Stop the source before exporting it:

```bash
sudo -H kurumidroid --name debian stop
sudo -H kurumidroid backup debian ./debian.zst
```

`CONTAINER_ID` is the exact, case-sensitive JSON `container.name`, not a UUID.
It selects an entry even in a multi-entry registry without `--name`; supplying
`--name` with backup is an error. Backup changes neither the name nor the UUID.
The output suffix determines the archive format:

| Suffix | Contents |
| --- | --- |
| `.zst`, `.tar.zst` | Zstandard-compressed tar |
| `.xz`, `.tar.xz` | XZ-compressed tar |
| `.zip` | ZIP |
| `.tar` | Uncompressed tar |

Backup requires root and a stopped container. It exports the configured rootfs
directory or the filesystem inside an image, not the raw image. It excludes
config.json, runtime state, bind-mount sources, and discarded volatile OverlayFS
changes. Image sources need the loop-device and mount support required for
startup. A lifecycle lock prevents this container from starting during export;
also prevent external writes to the source.

Create the output directory in advance, outside the rootfs. Existing output paths,
including symlinks, are never overwritten. Export streams into a private `0600`
temporary file and publishes it only on success; ordinary failures remove the
partial file. Unmount rootfs subtrees first. Kernel filesystems and special files
(devices, sockets, and FIFOs) cause rejection rather than being silently omitted.

Btrfs subvolumes reached within the rootfs mount are included. Backup and migration
export preserve their files as ordinary directories; subvolume properties,
snapshot relationships, and quotas are not retained. Separately mounted subvolumes
must be unmounted before export, like other mounted subtrees.

Tar and compressed tar preserve ownership, permissions, timestamps, hardlinks,
symlinks, and xattrs. ZIP preserves ordinary permissions and safe relative
symlinks, but loses ownership, timestamps, xattrs, special permission bits, and
hardlink identity; the command warns about this loss. ZIP rejects absolute or
escaping symlinks and non-UTF-8 or ambiguous paths instead of modifying them.
Prefer `.zst`, `.xz`, or `.tar` for system rootfs backups.

Restore by selecting the destination entry and using `install`:

```bash
sudo -H kurumidroid --name restored install ./debian.zst
```

Image destinations still require `--size`, and existing targets require `--force`.
The installer currently restores tar xattrs only on regular files; its PAX reader
cannot restore attribute values containing newlines. To restore directory or
symlink xattrs, or newline-containing values, use an external tar implementation
with xattr restoration enabled, such as GNU tar with
`--xattrs --xattrs-include='*'`. Save config.json separately: it is never packaged
by backup.

<a id="portable-packages"></a>
## Migrate a container to another host

Stop the source container and export it to a new file in an existing directory
outside the rootfs. On the destination host, inspection needs only read access
to the copied package and works before you create a registry.

```sh
sudo -H kurumidroid --name debian stop
sudo -H kurumidroid export debian ./debian.kurumidroid
# On the destination after copying the package
kurumidroid import ./debian.kurumidroid --inspect
```

If the preview reports `External host paths: none`, run
`sudo -H kurumidroid import ./debian.kurumidroid`. Otherwise, the preview lists
each key and its source path, plus the container target and access mode for bind
mounts. Transfer bind mount data and environment files separately. Supply one
`--map` per listed key, even when the destination path matches the original.
For a package listing `mount.0` and `environment_file`, the command might be

```sh
sudo -H kurumidroid --name debian-copy import ./debian.kurumidroid \
  --map 'mount.0=/srv/new data' --map environment_file=/etc/kurumidroid/debian.env
```

Each mapping needs an existing absolute path on the destination. Mount keys start
at `mount.0` in configuration order. If `binfmt.interpreter` is listed, map it
to a compatible static emulator on the destination host.

Import uses the name recorded in the package unless you supply `--name` before
`import`. Choose an unused name. Kurumidroid creates a fresh UUID, installs the rootfs
in a private directory beside the registry, and registers the container as
stopped. Add `--size 8G` to install into a sparse ext4 image. Allow space for
both the compressed archive and the restored filesystem during import.

A v1 `.kurumidroid` file is a tar containing `rootfs.tar.zst`, `manifest.json` and `manifest.sha256`.
The manifest holds the selected configuration and the SHA-256 of the compressed rootfs.
Inspection verifies the manifest checksum. Import also verifies the compressed
rootfs before installation. These checks detect corruption. Obtain the package
from a trusted source and protect it if its inline environment values contain
secrets. For rootfs metadata, submounts and volatile OverlayFS changes, see
[Backup and restore](#back-up-a-container).

In the TUI, select a stopped container and choose **Export package**. On the destination,
use **Inspect package** to see the mapping keys, then choose **Import package**.
Enter one `KEY=/absolute/path` per mapping field, press Tab to add another, and confirm
with Enter twice. The container list refreshes after import.

## Lifecycle

```bash
sudo -H kurumidroid start
sudo -H kurumidroid start --foreground
sudo -H kurumidroid restart
sudo -H kurumidroid stop
```

Background start detaches a monitor. Foreground start connects the container
console to the current terminal; press Escape followed by Ctrl-Q to request
shutdown. `restart` stops and starts the container and also accepts `--foreground`.

Stop chooses a shutdown protocol for the detected init family and escalates after
`runtime.stop_timeout_seconds`. A custom init receives `SIGTERM` for cleanup,
then `SIGKILL` if it has not exited by the timeout. Alpine with BusyBox PID 1
receives the BusyBox shutdown signal even when OpenRC manages services.

Lifecycle regression coverage includes systemd and OpenRC readiness, execution,
restart, graceful shutdown and cleanup. See [Development and verification](development.md)
for commands, prerequisites and coverage requirements.

For kernels without PID/IPC namespaces, explicitly select
`container.isolation: "shared-pid-ipc"`. Omit `init` for `run` and `enter` or
specify a foreground supervisor. See [configuration](configuration.md#pid-and-ipc-isolation). A normal systemd
system instance is unsupported. The mode requires exclusive writable cgroup v2
but not `cgroup.kill`; it is for trusted workloads and never silently replaces a
failed isolated start. The deployable [Dinit/s6/servicectl guide](servicectl.md)
includes prerequisites, graceful rollback and exact service smoke commands.

Run the disposable shared-mode acceptance check separately.

```sh
cargo xtask build --release
sudo target/release/kurumidroid check
sudo target/debug/xtask test shared-isolation target/release/kurumidroid
```

Missing mount/UTS privileges or writable cgroup v2 produce explicit SKIP output.
This does not certify a kernel with PID/IPC namespaces disabled, Android, or the
old-kernel cgroup cleanup path unless that environment was actually used. No valid
reboot request is ever issued; an invalid-magic filter probe is disposable-VM-only
and opt-in. See the guide for the acknowledgement and command.


## Nested sandboxing

Enable this option for workloads that create unprivileged user namespaces:

```json
{
  "container": {
    "security": {
      "allow_user_namespaces": true
    }
  }
}
```

Examples include Docker userns-remap, Podman, Flatpak, and Bubblewrap. The runtime
retains its normal `/proc` and `/sys` mounts and adds fresh views at
`/run/kurumidroid/proc` (writable) and `/run/kurumidroid/sys`
(read-only). The extra proc view can expose host kernel sysctls, reducing isolation.
Enable this option only for trusted containers.

## Enter and run

Commands join the running container's actual namespaces and cgroups. Its recorded
isolation mode controls entry; shared mode does not open/join absent PID/IPC
namespace interfaces. Editing isolation, network or resources in config.json
takes effect on the next start, not the running generation.
```bash
sudo -H kurumidroid enter
sudo -H kurumidroid enter developer
sudo -H kurumidroid --name alpine enter --shell /bin/ash
sudo -H kurumidroid --name alpine enter --shell '/bin/busybox ash'
sudo -H kurumidroid run uname -a
sudo -H kurumidroid run sh -c 'id && mount'
```

`enter` opens an interactive login as the specified user, defaulting to `root`.
`run` executes its remaining arguments directly. Invoke a shell explicitly for
pipes, redirection, or compound commands.

Use `enter --shell /bin/ash` to override the login shell, for example on Alpine.
The command starts with an absolute executable path inside the container and may
include arguments, such as `--shell '/bin/busybox ash'`. Quote the whole command
on the CLI; in the TUI Shell command field, enter `/bin/busybox ash` directly.
Shell-style quotes and backslashes group arguments; variables, substitutions and
pipes are not evaluated. Quote paths containing spaces within the command.
An explicit command bypasses `su` and the shell field in `/etc/passwd`; the selected
user's UID, GID, supplementary groups, home directory and login environment still
apply. `SHELL` is set to the executable path and `-l` is appended after the supplied
arguments, so BusyBox receives `busybox ash -l`.
Without `--shell`, `enter` tries the container's `su -l` first, then the account's
shell from `/etc/passwd`. The override applies only to this session and does not
modify `/etc/passwd` or config.json. A missing shell interpreter or dynamic loader
can still cause `No such file or directory` even when the shell file exists.
Container init and commands use the kernel `execve` syscall directly, preventing
host preload libraries such as `termux-exec` from rewriting container paths.
On Linux, `cargo xtask test exec-interposition` verifies this with a preloaded
`execve` interposer; it requires Cargo and a host C compiler, without root.

## Inspect and recover

```bash
sudo -H kurumidroid info
sudo -H kurumidroid pid
sudo -H kurumidroid show
sudo -H kurumidroid scan
```

`info` prints container identity, actual isolation, init and monitor PIDs, init system, uptime, memory use, process count, generation, rootfs, and UUID. `pid` returns the init PID. Shared process/memory statistics cover its recursive dedicated cgroup, not host totals.

`show` lists containers tracked by daemon memory. `scan` validates those records
against process identities. Runtime state and recovery metadata remain in memory.
The CLI automatically starts the daemon when absent. Linux uses
`/var/kurumidroid/socket.sock` and Android uses the `kurumidroid` Binder service,
with root-verified fallback to pre-rename `kurumi-containerd` endpoints
(`/var/kurumi/socket.sock` / `kurumi.containerd`) if containers are already
running there. Read request logs at `/api/v1/logs/daemon`.
The daemon detaches from the terminal and is adopted by PID 1.

`sudo kurumidroid daemon-reload` first tries a [live reload](#live-reload) to keep
containers and sessions running. If the daemon is absent, the command starts it.
If the daemon lacks handoff support or rejects the upgrade, the command reports
why and falls back to a cold restart. **A cold restart stops all managed containers.**
Use `--live` to forbid that fallback. If the takeover outcome is unknown, the
command reports an error and skips the restart.

Use `sudo kurumidroid daemon-reload --cold` to force a restart with an empty registry.
The old daemon requests an orderly shutdown of all containers
in parallel. Each monitor force-stops its init after `runtime.stop_timeout_seconds`.
The old daemon waits up to 25 seconds for monitor cleanup before exiting, which
triggers forced termination of any remaining containers. The command waits until
the new daemon answers. JSON configuration and rootfs contents remain on disk.

### Live reload

Atomically replace the executable at the daemon's original installation path
(install a new file and rename it over the old one). Run the installed new CLI:

```bash
sudo kurumidroid daemon-reload --check
sudo kurumidroid daemon-reload --live
```

`--check` and `--live --check` only check compatibility. `--live` requires a live
upgrade. Both modes require a running daemon that supports handoff. Neither starts
a missing daemon or falls back to a cold restart.
Use a root-owned executable and installation directories not writable by group
or others. Loader overrides, symlinks, mismatched builds or features (including
`servicectl`), incompatible protocols, and unavailable kernel support fail preflight.
The check prints the running and target SHA-256 build IDs, PID, start time in
kernel ticks and upgrade count. The switch repeats preflight and requires an
acknowledgement from the new image. If the outcome is unknown, inspect the
reported status or repeat **only the check** before deciding what to do next.

Permission errors identify the running executable, replacement or parent directory
and show its UID and octal mode. `sudo` does not change file ownership. If the
daemon started from a user-owned build directory, install it in a root-owned
location and schedule a cold restart there. This stops running containers.

The daemon keeps its PID, environment, registry and existing sessions. Requests
can queue briefly. Existing monitors, the HTTP API, API token and Android Binder
frontend stay on the old version. Use a cold restart to update those frontends or
change startup settings. As before, daemon death triggers container cleanup.

## Host checks

```bash
sudo kurumidroid check
```

`check` runs independently of HOME and the registry. It probes namespaces, seccomp,
PTYs, Unix sockets, memfd locking and pidfds, and lists registered filesystems,
loop control, visible cgroup controllers and networking tools. It returns an error
if it cannot collect the report or create the common mount and UTS namespaces.
Use the individual results for your chosen configuration. `start` checks the actual
rootfs, init, mounts and cgroup delegation. See [Host kernel requirements](kernel-features.md).
