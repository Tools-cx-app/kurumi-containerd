# Development and verification

[简体中文](../zh/development.md) | [English](../en/development.md)

[Documentation](README.md)

Run these commands from the repository root with current stable Rust. Native
builds also need a C toolchain and system libraries required by dependencies.
Use [CI](../../.github/workflows/ci.yml) for cross-toolchain setup. See
[Architecture](architecture.md) and [AGENTS.md](../../AGENTS.md) for crate ownership.

## Rust style

The root `rustfmt.toml` selects the 2024 formatting style, four-space indentation
and a 100-column limit. It leaves import ordering to the project conventions
below. Use the same conventions in source, tests, benchmarks and xtask. Run
`cargo fmt --all` before the checks below.

- Group imports in this order: standard library, third-party crates, then local
  modules, with a blank line between groups. Order third-party crates by name.
- Merge imports from the same crate within a scope, keeping different visibility,
  attributes and `cfg` conditions separate. Keep `self` first, uppercase-leading
  names before lowercase-leading names, and globs last within each group.
- Expand outer import groups containing several module paths, with one child per
  line and trailing commas. Keep short nested groups compact and single paths
  unwrapped. Function bodies still use normal formatting.
- Keep explicit generic parameter names in `<...>` and put their bounds in a
  `where` clause, including a single short bound. Put `where` on its own line,
  indent each predicate by four spaces, and retain trailing commas. Apply the
  same convention to bounded `impl` parameters. Preserve existing constraints;
  unconstrained lifetimes and const parameters do not need an empty clause.
- Use `///` before attributes for descriptions of functions and methods, including
  private functions. Use `//` for implementation notes inside bodies. Document
  failure conditions when helpful without repeating error types from signatures.

## Routine checks

Unit tests do not require root. The full local check is:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Run `cargo test -p kurumidroid-api` for unprivileged HTTP, file transfer,
monitoring and SSE tests. After the host capability check, run
`sudo python3 crates/kurumidroid-api/tests/daemon.py target/release/kurumidroid`
on Linux with a release binary to test automatic API startup, authentication,
reload and shutdown in private mount and PID namespaces.

Use `cargo test -p kurumidroid-config` for one package, or append a test-name
substring to narrow the run. Do not add `--locked` to Cargo commands.

## Features and builds

The CLI package is `kurumidroid`. Optional features default to off:

| Build option | Behavior |
| --- | --- |
| No features | CLI, daemon, and loopback `/api/v1` HTTP API with default isolation |
| `--features tui` | Terminal manager and `tui` subcommand |
| `--features servicectl` | Shared PID/IPC configuration and runtime support |
| `--features tui,servicectl` | Both optional capabilities |

```sh
cargo xtask build --release --with-tui
cargo test --workspace --features tui,servicectl
cargo clippy --workspace --all-targets --features tui,servicectl -- -D warnings
```

`--workspace` builds the standalone TUI crate without enabling the CLI's `tui`
feature. xtask and CI release builds enable `servicectl`; debug builds omit it.
Linux also provides `-with-tui` artifacts. Direct Cargo builds must select features
explicitly; Cargo profiles do not enable them automatically. Verify the relevant
combinations when changing gated code.

## Native app builds

The cross-platform Linux and Android GUI client (`com.hutao.kurumidroid`) lives in
`app/` and uses Native Shell (`nsh` 0.12) with `nsh-miuix` (`0.4`) and the Rust
native extension in `app/ext/kurumidroid-native/`. Runtime Rust builds and tests in
`crates/` run independently of `app/`.

Local checks and packaging require `nsh` 0.12 (`native-shell/setup-nsh`), Clang
(`libclang-dev` for QuickJS bindgen), GTK 4 (`libgtk-4-dev`) on Linux, and JDK 17
plus Android SDK API 36 and Android NDK for Android APK builds:

```sh
cargo fmt --manifest-path app/ext/kurumidroid-native/Cargo.toml --all -- --check
cargo clippy --manifest-path app/ext/kurumidroid-native/Cargo.toml --all-targets -- -D warnings
nsh check app
nsh test app
```

For Linux, NSH 0.12.0 needs the Pango Rust API from before 0.22.12. Run
`nsh check app` above to generate the packaging workspace, then pin `pango`
in that workspace before packaging. Repeat the pin if you recreate `app/.nsh`.

```sh
cargo update --manifest-path app/.nsh/rust-describe/Cargo.toml -p pango --precise 0.22.9
nsh package app --target linux --format deb -o dist/app-linux
```

Android packaging does not need the Pango pin:

```sh
nsh package app --target android --abi arm64-v8a -o dist/app-android
```

To bundle a matching `kurumidroid` daemon binary into the packaged app so the
app can auto-start the daemon when offline, repack the outputs with
`.github/scripts/repack-app.py`:

- Linux (`repack-app.py linux`): embeds `kurumidroid` at `nsh/assets/bin/kurumidroid` inside `.tar.gz` and `.deb`.
- Android (`repack-app.py apk`): embeds `kurumidroid` at `lib/<abi>/libkurumidroid.so` and re-signs the APK for `arm64-v8a`, `armeabi-v7a`, or `x86_64`.

In CI (`.github/workflows/ci.yml`) and releases (`.github/workflows/release.yml`),
`.github/workflows/app.yml` runs with `raw_only: true` in parallel with the Rust
daemon builds, and `.github/workflows/app-repack.yml` merges the daemon binaries
into the app packages once both complete. Native app formatting, Clippy,
`nsh check app`, and `nsh test app` run in `.github/workflows/tests.yml`.

## Embedding QEMU

CI and release workflows rebuild static musl QEMU linux-user from source on every
run. Linux, TUI and Android builds share the result for the same host architecture
within that run. The script pins [QEMU 10.2.3](https://github.com/qemu/qemu/tree/2e7e8b7eae85ad523378eefefd03bfa7fbbe92f4)
and the [tonistiigi/binfmt build recipe and patches](https://github.com/tonistiigi/binfmt/tree/e29e7d72c9672c8c8bf846655ab149b50e1a62bd).

For a local build, install Git and Docker Buildx. The build container skips
target package scripts so it needs no preinstalled QEMU emulators. It also
runs `llvm-strip` before exporting the binaries. Select the **host that
will run Kurumidroid** (`x86_64`, `aarch64`, `arm`, `x86` or `riscv64`), then build
Kurumidroid. For example:

```sh
bash xtask/qemu-user.sh aarch64
cargo xtask build --release --target arm64-v8a
```

`rust-embed` compresses `prebuilt/qemu/<host>/qemu-<guest>` with Zstandard at
compile time in both debug and release builds. Only stage trusted static host
executables. Ordinary Cargo builds never download QEMU; without prebuilts, set
`container.binfmt.interpreter` explicitly for foreign containers.

## Cross-compilation

CI and release workflows publish release builds only. For a local debug build,
omit `--release`:

```sh
cargo xtask build --target x86_64-unknown-linux-gnu --release
```

Helper changes require builds for every affected Linux target and Android ABI.
A host build alone is insufficient. CI and releases build Linux artifacts for
x86_64, aarch64, armv7 and riscv64 with musl. Local verification may skip
riscv64. GNU targets remain available for local Debian/RPM packaging checks.
Android needs the NDK and cargo-ndk. Its ABIs are `arm64-v8a`, `armeabi-v7a`,
`x86_64` and `x86`:

```sh
cargo xtask build --target arm64-v8a --release
```

Repeat for the other affected ABIs. CI is the source for the current matrix and
toolchain installation steps.

## Packaging

`xtask` is a development-only workspace member; runtime builds exclude it.
`dist` builds and packages, while `package` only packages an existing binary:

```sh
cargo xtask dist --target x86_64-unknown-linux-gnu --release --with-tui
cargo xtask package --target x86_64-unknown-linux-gnu --release --with-tui
cargo xtask android-module --binaries artifacts --version-code 42
```

Packages default to `dist/` and the workspace version. Use `--output` to change
the directory and `--version` to override the version. `package --binary <path>`
selects a binary outside Cargo's target directory. Otherwise the directory is
resolved through Cargo metadata, including custom target-directory settings.
All relative paths are resolved from the workspace root.

The module task requires all four nonempty release payloads at
`artifacts/kurumidroid-android-<abi>/kurumidroid`. It preserves module
scripts and adds version metadata, the license and the example configuration.
`--version-code` must be a positive 32-bit integer.

GNU Linux targets also generate Debian/RPM packages and need `readelf`,
`dpkg-deb`, `rpmbuild` and `rpm`. Dependency detection reads the target ELF without
executing it. musl and Android generate tar.xz only. Package names, debug/TUI
suffixes and prerelease version ordering match the release workflow.

Cross-toolchain setup may set `CARGO_BUILD_TARGET`. Unset it before invoking
`cargo xtask` so the task binary runs on the host; select the runtime target with
`--target`. CI does this explicitly.

## Linux integration commands

Run `cargo xtask test --help` to list the checks. The CLI configuration and
descriptor execution checks run as an ordinary user.

```sh
cargo xtask build
cargo xtask test config-pointer target/debug/kurumidroid
cargo xtask test exec-interposition
```

## Privileged integration

These commands require Linux namespaces, mount privileges and a suitable rootfs
archive or a static C compiler. `cargo xtask build --release` builds the host
runner in `target/debug/` and the runtime in `target/release/`. Run the host
check and privileged commands with sudo.

```sh
cargo xtask build --release
sudo target/release/kurumidroid check
sudo target/debug/xtask test daemon target/release/kurumidroid
sudo target/debug/xtask test p1-runtime target/release/kurumidroid
sudo target/debug/xtask test shared-isolation target/release/kurumidroid
```

`p1-runtime` checks credential mount propagation, consoles, 1 MiB of background
PTY output and cgroup v2 limits. It needs a `cc` toolchain supporting static
linking and a writable cgroup hierarchy. Missing controllers produce SKIP.
The lifecycle check also needs an LXC rootfs matching the host architecture.

```sh
sudo target/debug/xtask test container-lifecycle target/release/kurumidroid ./rootfs.tar.xz systemd
# Use openrc for Alpine or builtin for the shared PID/IPC init.
```

These checks are separate from `cargo test`. See [Shared-mode services](servicectl.md#privileged-runtime-acceptance)
for the real service stack, old kernels, disabled PID/IPC namespace kernels and
Android acceptance requirements. SKIP means unverified coverage.

## Benchmarks and documentation

Run benchmarks without root:

```sh
cargo bench -p kurumidroid-host --bench archive
cargo bench -p kurumidroid-config --bench config --features servicectl
```

Results are under `target/criterion/`. Keep the host and toolchain constant for
comparisons. Archive benchmarks use production Rootfs install/export APIs;
configuration benchmarks cover parsing, loading and path resolution. `servicectl`
adds shared configurations with a built-in init and an explicit supervisor.
The privileged `xtask test shared-pid-ipc-bench` compares start, run, restart and
stop latency for both shared modes and an isolated baseline; see the
[benchmark workflow](../../.github/workflows/benchmarks.yml).

For documentation changes, check matching language topics, relative links,
section anchors, JSON syntax and agreement between commands and source code.
Published instructions alone are not evidence of execution on a kernel or device.
