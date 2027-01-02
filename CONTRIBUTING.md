# Contributing to Kurumidroid

Contributions are welcome: bug reports, fixes, features, tests, and documentation. This guide describes the project layout and the workflow for preparing a change. For user-facing setup and usage, start with the [README](README.md); for development and platform-specific commands, see [Development and verification](docs/en/development.md).

## Before opening a change

Search existing issues and pull requests for related work. For changes to runtime behavior, public APIs, configuration formats, or crate boundaries, discuss the problem and scope before investing in a large implementation.

Bug reports are most useful when they include:

- The exact command, configuration, and steps needed to reproduce the issue.
- Expected and observed behavior, including relevant logs and error output.
- The Git revision, Linux distribution or Android environment, kernel version, architecture, and whether the command ran as root.
- For runtime issues, the rootfs type and relevant namespace, cgroup, mount, or networking capabilities. Redact credentials and other sensitive data.

Kurumidroid is a privileged container runtime, **not a security sandbox**. Do not use untrusted root filesystems or commands to reproduce an issue on a host containing sensitive data.

## Development setup

The workspace uses Rust 2024. Install a current Rust toolchain with `rustfmt` and `clippy`; native builds may also require a C toolchain and system libraries used by dependencies. Android cross-builds require the Android NDK and `cargo-ndk`. Use the versions and target matrix in [CI](.github/workflows/ci.yml) for cross-compilation setup. Do not add `--locked` to Cargo commands.

Only native GUI builds require the [Native app build tools](docs/en/development.md#native-app-builds). The API, daemon, and CLI build and test independently. Build and package through `cargo xtask` when you need the project’s release configuration or distribution artifacts:

```sh
cargo xtask build
cargo xtask build --release --with-tui
cargo xtask dist --target x86_64-unknown-linux-gnu --release
```

Direct Cargo builds are useful for focused development. The CLI package and binary are named `kurumidroid`. Optional CLI features are disabled by default: `tui` enables the terminal manager, and `servicectl` enables shared PID/IPC support. See [Development and verification](docs/en/development.md#features-and-builds) for feature combinations, cross-compilation, and packaging.

## Project layout

The workspace is organized by responsibility. Keep policy in its owning crate and use the existing crate APIs rather than duplicating functionality across boundaries.

| Crate or path | Responsibility |
| --- | --- |
| `crates/kurumidroid-cli` | CLI parsing, command dispatch, native app bridge (`__app-bridge`), and terminal-facing output; package/binary name `kurumidroid` |
| `crates/kurumidroid-tui` | Terminal UI, its state, and subprocess presentation |
| `crates/kurumidroid-daemon` | Local transport, daemon lifecycle, live reload, request dispatch, and in-memory runtime registry |
| `crates/kurumidroid-api` | Loopback Axum HTTP API served by the daemon |
| `crates/kurumidroid-runtime` | Container lifecycle, isolation policy, execution, and runtime state coordination |
| `crates/kurumidroid-host` | Host resources, rootfs installation and archives, networking, and logging |
| `crates/kurumidroid-fs` | Filesystem images, loop-backed mounts, and volatile OverlayFS preparation |
| `crates/kurumidroid-config` | Strict JSON configuration, path resolution, validation, and migration |
| `crates/kurumidroid-abi` | Linux/Android syscall and ABI wrappers |
| `crates/kurumidroid-error` | Shared configuration/runtime errors and context helpers |
| `app/` | Native Shell (`nsh` 0.12) + `nsh-miuix` cross-platform Linux/Android GUI app (`com.hutao.kurumidroid`) |
| `app/ext/kurumidroid-native` | Rust native extension for root elevation, UDS/Binder probing, and JSON-RPC bridge sessions |
| `xtask` | Development builds and packaging orchestration |
| `xtask/src/test/` | Linux integration checks and lifecycle benchmarks under `cargo xtask test` |

The repository guide in [AGENTS.md](AGENTS.md) records detailed ownership and runtime invariants. In particular, keep raw OS calls and FFI in `kurumidroid-abi`; do not add `nix` or `rustix`. Keep configuration independent of runtime/host state, and keep runtime independent of host-owned resource implementations.

## Implementation guidelines

- Make the smallest cohesive change that fixes the underlying issue. Preserve existing crate boundaries, visibility, platform gates, and test locations unless the change requires otherwise.
- Keep configuration strict. Relative host paths resolve from the configuration file; init, mount, and device paths are container paths. Use `Config::load` in tests that must not rewrite configuration files.
- Treat persisted runtime state and process identity as security-sensitive. Use the private `StateStore` for state and locking; preserve restrictive permissions, no-follow access, atomic replacement, and PID identity checks.
- Preserve daemon transport boundaries and lifecycle behavior: the daemon owns the in-memory registry and terminates tracked containers on shutdown. Keep root peer verification, socket/log directory protections, framed message limits, and stdio descriptor passing intact.
- Keep Linux/Android-specific code under the narrowest applicable `cfg` gates. A successful host build does not verify Android code; follow the CI matrix for affected code.
- Do not weaken workspace lint settings or expose a safe ABI wrapper unless callers cannot violate its invariants. Document unavoidable unsafe invariants at the call site; raw unsafe OS details belong in the ABI crate.
- Avoid unrelated formatting, release bookkeeping, or dependency changes. If a dependency is necessary, explain why and update `Cargo.lock`.

## Tests and verification

Run checks from the workspace root. For routine Rust changes, use the relevant package or test filter while iterating. Before submitting, run the checks covering the changed code; the standard workspace checks are:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Examples of focused checks:

```sh
cargo test -p kurumidroid-config
cargo test -p kurumidroid-runtime configured_environment_overrides_session_environment
cargo test -p kurumidroid-api
```

When changing optional features, check the affected feature combination, for example:

```sh
cargo test --workspace --features tui,servicectl
cargo clippy --workspace --all-targets --features tui,servicectl -- -D warnings
```

For changes under `app/`, also run the native app checks:

```sh
cargo fmt --manifest-path app/ext/kurumidroid-native/Cargo.toml --all -- --check
cargo clippy --manifest-path app/ext/kurumidroid-native/Cargo.toml --all-targets -- -D warnings
nsh check app
nsh test app
```

Do not claim privileged or platform coverage from unit tests. Runtime acceptance commands require a suitable root Linux host and are separate from `cargo test`. Check host capabilities before manual runtime acceptance:

```sh
cargo xtask build --release
sudo target/release/kurumidroid check
sudo target/debug/xtask test p1-runtime target/release/kurumidroid
```

The runtime script requires root, namespace/mount support, a static-link-capable C toolchain, and suitable cgroup v2 controllers; missing controllers are reported as `SKIP`, not verified coverage. Follow [Development and verification](docs/en/development.md#privileged-integration) for additional lifecycle, shared-isolation, Android, and daemon API checks. Report commands run and any checks that could not be run in the pull request.

## Documentation and generated files

Update the English and Chinese user documentation together when a change affects user-visible behavior, CLI commands, configuration, or platform setup. Follow existing Markdown style and verify relative links, anchors, command examples, and JSON examples against the implementation.

Do not hand-edit generated build/package output such as `target/`, `dist/`, or generated artifacts. Include source assets and lockfile changes when they are required by the change.

## Commits and pull requests

Keep each commit focused. Use this subject format:

```text
<area>/<topic>: <imperative description>
```

Use two short, lowercase path-like labels separated by `/`. Choose labels that identify the affected subsystem and specific concern; do not add a change-type prefix. Keep the description specific and concise, preferably within 72 characters for the full subject. Examples:

```text
runtime/restart: preserve container state
android/transport: use Binder for daemon requests
fs/image-mount: isolate mount handling
config/paths: resolve host paths from the config file
docs/contributing: describe commit conventions
```

Pull requests should explain:

1. The problem and the resulting behavior.
2. The relevant validation commands and their results, including platform or privilege limits.
3. Compatibility or configuration changes and any required migration.
4. Related issues and documentation updates, where applicable.

For user-visible changes, include a before/after example or screenshots when useful. Keep review discussion focused on the implementation and its observable behavior.

## License

By contributing, you agree that your contributions are licensed under the project’s [GPL-3.0-only license](LICENSE).
