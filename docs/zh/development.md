# 开发与验证

[简体中文](../zh/development.md) | [English](../en/development.md)

[文档目录](README.md)

从仓库根目录执行下列命令。使用当前 stable Rust，原生构建还需要 C 工具链和
依赖所需的系统库；跨平台工具链以 [CI](../../.github/workflows/ci.yml) 为准。
crate 职责与修改边界见[运行时架构](architecture.md)及 [AGENTS.md](../../AGENTS.md)。

## Rust 代码风格

根目录的 `rustfmt.toml` 固定使用 2024 格式风格、四空格缩进和 100 列行宽，
并由项目约定决定导入顺序。
源码、测试、基准及 xtask 使用相同约定；执行下列检查前先运行 `cargo fmt --all`。

- 导入依次分为标准库、第三方 crate、当前 crate 内部模块，组间空一行。
  第三方 crate 按名称排序。
- 同一作用域内合并来自同一 crate 的导入；可见性、属性或 `cfg` 条件不同的导入
  保持独立。每层先排 `self`，再排大写开头的名称、小写开头的名称，通配符放最后。
- 包含多个模块路径的外层导入组逐项换行，并保留尾逗号；短的内层分组保持紧凑，
  单一路径不加花括号，函数体仍正常格式化。
- 显式泛型参数的名称放在 `<...>` 中，约束统一放入 `where`，单个短约束也一样。
  `where` 独占一行，每项约束缩进四空格并保留尾逗号；带约束的 `impl` 参数沿用
  相同写法。保留原有约束，无约束生命周期和 const 参数不添加空的 `where`。
- 函数和方法的说明使用 `///`，放在属性之前，私有函数也遵循此规则；函数体内的
  实现说明使用 `//`。必要时说明失败条件，无需重复签名中的错误类型。

## 常规检查

单元测试不需要 root。完整本地检查为：

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

运行 `cargo test -p kurumidroid-api` 可在无特权下验证 HTTP、文件传输、监控和 SSE。
主机能力检查通过后，在 Linux 使用 release 二进制运行
`sudo python3 crates/kurumidroid-api/tests/daemon.py target/release/kurumidroid`，
在独立挂载和 PID 命名空间内验证 API 自动启动、认证、重载和关闭。

缩小测试范围可使用 `cargo test -p kurumidroid-config`，或在包名后追加
测试名称子串。不要在 Cargo 命令中添加 `--locked`。

## Feature 与构建

CLI 包名为 `kurumidroid`，默认不启用可选 feature：

| 构建选项 | 行为 |
| --- | --- |
| 不带 feature | CLI、daemon、默认隔离模式和回环 `/api/v1` HTTP API |
| `--features tui` | 加入终端管理界面和 `tui` 子命令 |
| `--features servicectl` | 加入共享 PID/IPC 配置与运行时支持 |
| `--features tui,servicectl` | 同时启用两项 |

```sh
cargo xtask build --release --with-tui
cargo test --workspace --features tui,servicectl
cargo clippy --workspace --all-targets --features tui,servicectl -- -D warnings
```

`--workspace` 会构建独立 TUI crate，但不等于为 CLI 启用 `tui`。xtask 和 CI 的
release 构建启用 `servicectl`，debug 不启用；Linux 另有 `-with-tui` 产物。
直接使用 Cargo 时仍需显式选择 feature，Cargo profile 不会自动启用它们。
修改受 feature 控制的代码时，检查对应组合。

## 构建原生应用

Linux/Android 跨平台原生图形客户端（`com.hutao.kurumidroid`）位于 `app/`，基于
Native Shell（`nsh` 0.12）、`nsh-miuix`（`0.4`）以及 `app/ext/kurumidroid-native/` 中的
Rust 原生扩展。`crates/` 下的运行时构建与测试完全独立于 `app/`。

本地校验与打包需要 `nsh` 0.12、Clang（`libclang-dev`，供 QuickJS bindgen 使用），
Linux 打包需安装 GTK 4（`libgtk-4-dev`），Android APK 打包另需 JDK 17、Android SDK
API 36 和 Android NDK：

```sh
cargo fmt --manifest-path app/ext/kurumidroid-native/Cargo.toml --all -- --check
cargo clippy --manifest-path app/ext/kurumidroid-native/Cargo.toml --all-targets -- -D warnings
nsh check app
nsh test app
```

Linux 打包时，NSH 0.12.0 依赖 Pango Rust 绑定在 0.22.12 之前的 API。
先运行上面的 `nsh check app` 生成打包工作区，再在该工作区固定 `pango` 版本。
如果重新生成了 `app/.nsh`，需要再次固定版本。

```sh
cargo update --manifest-path app/.nsh/rust-describe/Cargo.toml -p pango --precise 0.22.9
nsh package app --target linux --format deb -o dist/app-linux
```

Android 打包无需固定 Pango 版本：

```sh
nsh package app --target android --abi arm64-v8a -o dist/app-android
```

为了在未检测到运行中守护进程时自动拉起内置守护进程，可使用 `.github/scripts/repack-app.py`
将对应架构的 `kurumidroid` 二进制注入安装包：

- Linux（`repack-app.py linux`）：向 `.tar.gz` 与 `.deb` 写入 `nsh/assets/bin/kurumidroid`。
- Android（`repack-app.py apk`）：向 APK 写入 `lib/<abi>/libkurumidroid.so` 并重新签名（支持 `arm64-v8a`、`armeabi-v7a`、`x86_64`）。

在 CI（`.github/workflows/ci.yml`）与 Release（`.github/workflows/release.yml`）中，
`.github/workflows/app.yml` 以 `raw_only: true` 与 Rust 守护进程构建并行执行，随后由
`.github/workflows/app-repack.yml` 合并守护进程二进制并产出最终应用包。原生应用的格式、
Clippy、`nsh check app` 与 `nsh test app` 在 `.github/workflows/tests.yml` 中运行。

## 内嵌 QEMU

CI 和 Release 每次都从源码重新编译静态 musl QEMU linux-user。同一次工作流中，
Linux、TUI 和 Android 共用相同主机架构的产物。构建脚本固定了
[QEMU 10.2.3](https://github.com/qemu/qemu/tree/2e7e8b7eae85ad523378eefefd03bfa7fbbe92f4)
和 [tonistiigi/binfmt 构建配方及补丁](https://github.com/tonistiigi/binfmt/tree/e29e7d72c9672c8c8bf846655ab149b50e1a62bd)。

本地使用 Git 和 Docker Buildx。构建容器安装目标架构的开发包时跳过安装脚本，
无需预先注册 QEMU；`llvm-strip` 也在容器内运行。先指定**运行 Kurumidroid 的主机架构**
（`x86_64`、`aarch64`、`arm`、`x86` 或 `riscv64`），再构建 Kurumidroid。例如：

```sh
bash xtask/qemu-user.sh aarch64
cargo xtask build --release --target arm64-v8a
```

`rust-embed` 使用 Zstandard 压缩 `prebuilt/qemu/<主机架构>/qemu-<目标架构>`，
debug 与 release 均在编译时嵌入。只放入可信的静态主机程序。普通 Cargo 构建不下载
QEMU，缺少预编译文件时仍可使用显式 `container.binfmt.interpreter`。

## 跨平台编译

CI 和 Release workflow 仅发布 release 构建。本地 debug 构建去掉 `--release`：

```sh
cargo xtask build --target x86_64-unknown-linux-gnu --release
```

修改 helper 时，必须验证受影响的 Linux target 和 Android ABI，不能用宿主构建代替。
CI 和 Release 的 Linux 产物统一使用 musl，覆盖 x86_64、aarch64、armv7 和 riscv64。
本地无需验证 riscv64。GNU target 仍可用于本地 Debian/RPM 打包检查。
Android 需要 NDK 和 cargo-ndk，ABI 为 `arm64-v8a`、`armeabi-v7a`、`x86_64`、`x86`：

```sh
cargo xtask build --target arm64-v8a --release
```

对其余受影响 ABI 重复构建。实际矩阵和工具链安装步骤以 CI 为准。

## 打包

`xtask` 是仅用于开发的 workspace 成员，运行时构建会排除它。
`dist` 先编译再打包，`package` 仅打包已有二进制：

```sh
cargo xtask dist --target x86_64-unknown-linux-gnu --release --with-tui
cargo xtask package --target x86_64-unknown-linux-gnu --release --with-tui
cargo xtask android-module --binaries artifacts --version-code 42
```

默认使用 workspace 版本，产物写入 `dist/`；可通过 `--output` 和 `--version` 修改。
`package --binary <路径>` 可指定 Cargo 目录外的二进制；未指定时通过 Cargo metadata
查找产物，也支持自定义 target 目录。所有相对路径从 workspace 根目录解析。

模块打包要求四个 ABI 的非空 release 文件都位于
`artifacts/kurumidroid-android-<abi>/kurumidroid`。
模块保留安装、启动脚本，并加入版本信息、许可证和示例配置。
`--version-code` 必须是正的 32 位整数。

GNU Linux 目标还会生成 Debian/RPM 包，需要 `readelf`、`dpkg-deb`、`rpmbuild` 和
`rpm`。依赖从目标 ELF 读取，不执行交叉编译的文件；musl、Android 仅生成 tar.xz。
文件名、debug/TUI 后缀及预发布版本排序沿用原发布规则。

交叉工具链可能设置 `CARGO_BUILD_TARGET`；调用 `cargo xtask` 前先取消该变量，
让任务程序在宿主机运行，再用 `--target` 选择运行时目标。CI 已显式处理。

## Linux 集成测试命令

用 `cargo xtask test --help` 查看所有子命令。普通用户即可运行 CLI 配置和文件描述符执行检查。

```sh
cargo xtask build
cargo xtask test config-pointer target/debug/kurumidroid
cargo xtask test exec-interposition
```

## 特权集成验证

这些命令需要 Linux namespace、挂载权限和相应 rootfs 或静态 C 编译器。
`cargo xtask build --release` 会将宿主测试工具构建到 `target/debug/`，
将运行时构建到 `target/release/`。使用 sudo 检查主机能力并运行特权测试。

```sh
cargo xtask build --release
sudo target/release/kurumidroid check
sudo target/debug/xtask test daemon target/release/kurumidroid
sudo target/debug/xtask test p1-runtime target/release/kurumidroid
sudo target/debug/xtask test shared-isolation target/release/kurumidroid
```

`p1-runtime` 检查 credential 挂载传播、控制台、1 MiB 后台 PTY 输出和 cgroup v2
限制。需要可静态链接的 `cc`，以及可写 cgroup 层级。缺少 controller 时
报告 SKIP。生命周期测试另需匹配主机架构的 LXC rootfs。

```sh
sudo target/debug/xtask test container-lifecycle target/release/kurumidroid ./rootfs.tar.xz systemd
# Alpine 使用 openrc，共享 PID/IPC 的内置 init 使用 builtin。
```

这些验证独立于 `cargo test`。共享模式的真实服务栈、旧内核、禁用 PID/IPC namespace
的内核和 Android 验证要求见[共享模式服务](servicectl.md#privileged-runtime-acceptance)。
SKIP 表示未验证该项，不能记为通过。

## 基准与文档验证

无需 root 的基准：

```sh
cargo bench -p kurumidroid-host --bench archive
cargo bench -p kurumidroid-config --bench config --features servicectl
```

结果位于 `target/criterion/`，比较前后版本时保持同一主机和工具链。
归档基准覆盖生产 Rootfs 安装/导出接口；配置基准覆盖解析、加载和路径解析。
`servicectl` 增加共享模式内置 init 与显式 supervisor 的配置用例。容器生命周期另用
`xtask test shared-pid-ipc-bench` 对比独立模式与这两种共享模式的启动、执行、重启和停止耗时，
详见[基准 workflow](../../.github/workflows/benchmarks.yml)。

纯文档修改应核对中英文主题、相对链接、章节锚点、JSON 语法和示例命令与源码的一致性。
文档中的操作步骤本身不代表已在对应内核或设备上执行验证。
