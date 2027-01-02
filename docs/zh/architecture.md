# 运行时架构

[简体中文](../zh/architecture.md) | [English](../en/architecture.md)

[文档目录](README.md)

Kurumidroid 用十个应用 crate 分别承担命令呈现、容器策略和宿主资源管理。
本文说明各层边界、资源归属、daemon 通讯和内存状态的进程身份校验。

## 工作区边界

```text
crates/
  kurumidroid-cli/      command parsing, native app bridge, and output
  kurumidroid-api/      Axum HTTP routes, file transfers, tasks and SSE
  kurumidroid-config/   strict JSON schema, path resolution, and validation
  kurumidroid-error/    shared error types, result aliases, and context
  kurumidroid-daemon/   UDS/Binder transport, autostart, live reload, and dispatch
  kurumidroid-abi/      target-aware Linux and Android syscall wrappers
  kurumidroid-fs/       filesystem image and OverlayFS mounts
  kurumidroid-host/     host resources and platform integration
  kurumidroid-runtime/  lifecycle, isolation, and state
  kurumidroid-tui/      ratatui manager and CLI action dispatch
app/
  src/                  Native Shell (nsh 0.12) + nsh-miuix UI screens
  ext/kurumidroid-native/
                        Rust elevation, UDS/Binder probe, and JSON-RPC client
```

CLI 的包名和可执行文件名均为 `kurumidroid`，其他 crate 则划分内部实现职责。
依赖指向较低层服务：CLI 使用 API、TUI、daemon、runtime 输出类型、configuration 和 host；TUI 使用 daemon、runtime
输出类型和 configuration；daemon 使用 runtime、configuration、helper 和 error；runtime 使用 fs、host、configuration、helper 和 error；host 使用
fs、configuration、helper 和 error；fs 使用 ABI 和 error；configuration 使用 error。helper 和 error 不依赖其他
工作区 crate。host 不导入 runtime 的生命周期状态或 init 家族策略；共享所有权记录和关机
回调由 runtime 传入。

CLI 始终包含 [HTTP API](api.md)。daemon 在独立子进程中启动它，确保 Tokio 不进入单线程 daemon
或其 fork 的运行时 worker。API 绑定端口后报告就绪，控制通道关闭后退出。它的 daemon client
校验 root 对端和父进程 PID，不能反向拉起替代 daemon。API 进程仅保留任务、临时文件句柄
和采样快照，唯一的运行时注册表仍由 daemon 管理。

CLI 默认关闭 `tui` feature。执行 `cargo build -p kurumidroid` 时不会引入可选
TUI 依赖及其终端依赖；添加 `--features tui` 才会包含它们及 `tui` 子命令。
TUI 仍然是工作区成员，因此面向整个工作区的构建和测试仍会包含它。

error crate 定义 `ConfigError`、`RuntimeError`、结果类型别名、上下文和错误宏。
configuration 与 runtime 继续重新导出原有错误 API。host 和 runtime 共用
`RuntimeError`，策略回调跨越此边界时不需要转换错误；helper 保留底层 I/O 错误。
error 默认的 `runtime` feature 启用运行时错误、上下文、宏，以及可选的
procfs/JSON/ZIP 错误依赖。工作区关闭该默认 feature；configuration 沿用这一依赖设置，
host 和 runtime 则显式启用 `runtime`。因此，单独构建 configuration 不会通过 error
引入 procfs 或 ZIP。其他关闭默认 feature 的使用方也必须显式启用 `runtime`，才能使用
运行时错误。

公共接口遵循相同分工：configuration 通过 `Validate` 提供会修改配置的验证流程；runtime
通过 `ContainerRuntime` 提供面向用户的操作，通过 `ContainerQuery` 提供只读状态访问；
host 提供 `HostCheck` 和带类型的能力报告。命名空间、挂载、cgroup、进程和状态的内部实现
仍由具体类型承担。CLI 负责格式化宿主能力报告。CLI 和 TUI 也各自在呈现层格式化结构化的
`ContainerInfo` 字段；runtime 的 `Display` 和 `display_lines` 作为兼容 API 保留，
新增格式化行为不应放到这里。

## 配置模块

configuration crate 从 `lib.rs` 导出模式类型。加载与验证保持在一起，环境解析和注册表
选择则分别放在独立模块中：

```text
src/
  lib.rs          public configuration API
  model.rs        serializable configuration schema and defaults
  config.rs       loading, path resolution, and validation
  environment.rs  environment assignment parsing
  registry.rs     configuration registry loading and selection
```

调用方使用 `kurumidroid_config` 的公共 API，不依赖这一私有布局。

## 生命周期

启动时先验证配置并取得容器生命周期锁，再准备 rootfs、分配长期资源并创建 monitor。
每一代通过中间 worker 创建 mount/UTS 和可选 network namespace 后 fork init。
默认 `isolated` 模式还创建 PID/IPC namespace；显式 `shared-pid-ipc` 继承它们。

init 检测按 rootfs 内实际的 `/sbin/init` 解析，遵循容器内符号链接语义；安装其他 init
软件包不会改变识别结果。systemd 停机在容器的 mount/PID namespace 和根目录中运行
容器内的 `systemctl --no-block --job-mode=replace-irreversibly start halt.target`，
避免宿主与容器 libc 的实时信号编号差异。控制客户端超时为五秒；客户端缺失或失败时，
停止操作会报告警告，并保留配置的等待时间后再强制终止。

monitor 在内部重启期间持有 rootfs 挂载、控制台 PTY、cgroup 和适用的 Android SELinux
状态。init/monitor 身份包含宿主 boot ID 和进程启动时间。独立模式还验证 PID namespace
inode；共享模式持久化实际模式、worker 身份、mount namespace 和专属 cgroup 路径，
允许缺少 PID/IPC namespace 接口。数值 PID 本身不可信；可用时使用 pidfd 发送信号和等待。

停止与重启共用每容器生命周期锁。停止操作在等待监控进程时，还会持有独立的停止请求锁。
内部重启会等待普通生命周期锁持有者，仅在停止请求处于活动状态时取消。关闭停止请求的
描述符就会清除请求，即使调用方崩溃也一样。

进入运行中容器的命令会捕获 init 实际使用的网络与 cgroup 命名空间及 cgroup 成员关系，
不会根据当前 JSON 重新推导。它们通过已验证监控进程的挂载视图打开 cgroup 目录，因此
仍能访问在私有命名空间中引导建立的层级；命令加入所捕获容器分组下的执行叶节点，不改变
资源限制。修改网络或资源配置只影响下一次启动，不影响进入当前启动代次的命令。

共享模式即使未设限制，也分配专属 cgroup v2 子树。init、服务和 exec 叶节点位于其中，
monitor 和 worker 位于外部。worker 是 child subreaper，持有 cgroup 目录句柄和 monitor
生命周期管道；EOF 触发清理。supervisor 优雅停止后，递归终止剩余成员并等待 cgroup 为空、
子进程已回收，才发布停止状态或允许下一代。无 `cgroup.kill` 时反复枚举并使用可信进程
句柄。清理失败保留可恢复记录，不报告成功停止。

共享 rootfs 只看到委派的 cgroup 子树，保留私有 mount/UTS 和运行目录，但能看到宿主 PID，
并共享 SysV IPC/POSIX 消息队列。init 和进入容器的命令均禁止 reboot syscall。
共享 supervisor 的 SIGHUP 表示退出，不表示 namespace reboot。
[服务栈示例](servicectl.md)在 rootfs 内管理 Dinit/s6，不向 Kurumidroid 引入 Go 依赖。

## 运行时模块

运行时代码按职责分组：

```text
src/
  container/  behavior and policy applied inside the container
  runtime/    lifecycle orchestration, execution, state, and supervision
```

下表路径相对于 runtime crate 的 `src/`：

| 模块 | 职责 |
| --- | --- |
| `runtime/lifecycle.rs` | 启动、监控、启动代次、关机和清理 |
| `runtime/boot.rs` | 命名空间内部挂载、根目录切换、嵌套沙箱挂载、环境和 init 执行 |
| `runtime/supervisor.rs` | 等待与重试、信号策略和子进程监督辅助逻辑 |
| `runtime/query.rs` | 为详情、PID 和存活容器列表提供只读 `ContainerQuery` 接口 |
| `runtime/state/mod.rs` | 公共状态类型、进程身份和恢复策略 |
| `runtime/state/store.rs` | 私有 `StateStore`：匿名内存状态与生命周期锁 |
| `runtime/state/info.rs` | 状态和资源用量 |
| `runtime/execute.rs` | 命名空间进入、命令执行和交互登录 |
| `runtime/install.rs` | rootfs 安装的生命周期协调 |
| `runtime/backup.rs` | root 权限检查、生命周期加锁和仅限停止状态的 rootfs 导出 |
| `container/environment.rs` | 确定性的 init 与会话环境 |
| `container/init.rs` | init 家族检测和关机协议 |
| `container/security.rs` | seccomp 和受保护的内核视图 |

宿主资源位于 host crate 的 `src/`：

| 模块 | 职责 |
| --- | --- |
| `process.rs` | pidfd 句柄和 procfs 进程身份辅助逻辑 |
| `terminal.rs` | PTY 分配、描述符传递和控制台代理 |
| `rootfs/mod.rs`、`rootfs/install.rs` | rootfs 准备、备份入口和归档安装 |
| `archive.rs`、`archive/backup.rs` | 私有归档解包和流式导出 |
| `network/mod.rs` | veth、网桥、NAT、转发和回滚 |
| `network/state.rs` | 内存网络状态与 NAT 租约 |
| `cgroup.rs` | cgroup v1/v2 限制和层级检测 |
| `android.rs` | Android 宿主集成，仅在 Android 目标上公开 |

fs crate 包含 `image.rs` 和 `overlay.rs`，通过 `Filesystem` 枚举识别 ext4/Btrfs，
通过 `ImageMount` 管理镜像 loop 或块设备挂载、同步和卸载，并负责临时 OverlayFS 准备。
host 和 runtime 直接调用 fs；host 不重新导出 fs API。fs 只依赖 ABI 和共享错误 crate。
rootfs 配置、归档安装、备份和可移植包仍归 host；原始 OS 操作仍在 ABI，生命周期和挂载
命名空间策略仍在 runtime。

宿主资源 API 只接收实际需要的配置：`Rootfs` 接收 rootfs 路径；网络设置接收容器名、网络
模式和网络选项。接收完整 Config 的构造方法作为 runtime 以外调用方的兼容适配器保留。
资源归属仍由父模块管理；网络持久化与网络设置、清理的协调逻辑分离。

终端代理通过 helper 的安全 `terminal::poll` 包装轮询描述符。helper 处理目标原生的
`pollfd`、事件标志和经过检查的 `nfds_t` 数量，并返回事件和等待中断；host 负责
100 ms 等待、中断重试、输入缓冲、关机回调和后台 PTY 排空策略。后台输出即使被丢弃也必须
持续读取，否则 PTY 缓冲区填满后可能阻塞 init 或其服务。

目录模块用于容纳相关生产子模块：host 的 `network`、`rootfs`，以及 runtime 的
`container`、`runtime` 和 `runtime/state`。内聚的叶模块使用 `<module>.rs`；终端、
配置和 TUI 渲染辅助逻辑在共享生命周期或渲染状态时保持在一起。测试文件通过必要的显式
路径保留其原有位置和可见性。

### 原生图形应用与 Root 桥接

Linux/Android 跨平台原生应用（`com.hutao.kurumidroid`）位于 `app/`，采用
Native Shell（`nsh` 0.12）与 `nsh-miuix`。应用不直接通过回环 HTTP API 通信，
而是由 Rust 原生扩展（`app/ext/kurumidroid-native`）完成 root 校验或提权
（Android 使用 `su -M`/`su`，Linux 使用 `sudo -n`/`pkexec`），随后拉起内置的
`kurumidroid __app-bridge`（Android 位于 `lib/<abi>/libkurumidroid.so`，Linux
位于 `nsh/assets/bin/kurumidroid`）。

桥接进程强制校验 `euid == 0`，通过平台原生 UDS/Binder 连接 daemon；未检测到运行中的
daemon 时，自动以应用数据目录作为默认 `HOME` 启动内置 daemon。连接到已有 daemon（包括
更名前的 `kurumi-containerd` 实例）时，桥接进程通过 `ConfigEntry::at_path`/`list_at`
同时在 `.kurumidroid/config.json` 与 `.kurumi-containerd/config.json` 中查找匹配
注册表，并在配置文件损坏时仍继续返回 daemon 的实时运行容器。

### TUI 后端与呈现

TUI 将渲染、输入状态和操作验证与私有后端分离。`registry.rs` 仅定义 `Entry` 模型。
`backend.rs` 负责加载与刷新配置，不持久化 UUID；它通过 daemon client 获取运行时状态，
再通过图形终端或同一 CLI 可执行文件的输出捕获子进程分派操作。

`CommandTask` 同时持有子进程和输出文件。轮询返回退出状态，以及最多 1 MiB 的合并
stdout/stderr，使用有损 UTF-8 解码。临时文件与轮询 I/O 错误向上传播；启动子进程失败则
作为可恢复的界面反馈。应用负责单个可选任务、忙碌状态、刷新时机和反馈，不自行构造命令
或读取捕获文件。后端沿用 [CLI 用法](usage.md)中说明的 CLI 参数和终端选择行为。

## 嵌套用户命名空间

启用 `container.security.allow_user_namespaces` 后，`runtime/boot.rs` 会在常规容器
文件系统设置之前挂载 `/run`，并在 `pivot_root` 后创建两个额外的文件系统实例：

| 挂载点 | 标志 |
| --- | --- |
| `/run/kurumidroid/proc` | 可写 procfs，带 `nosuid,nodev,noexec` |
| `/run/kurumidroid/sys` | 只读 sysfs，带 `ro,nosuid,nodev,noexec` |

常规 `/proc` 和 `/sys` 仍保留配置的加固和遮罩。这些额外实例用于满足内核可见性要求，
使 Docker、Podman 或其他嵌套沙箱能够从非特权用户命名空间挂载 procfs/sysfs。未遮罩的
proc 视图可能暴露宿主内核 sysctl。只对可信容器启用该选项；它并不构成恶意工作负载的
安全边界。

## 状态与信任

CLI、TUI 与原生应用桥接均使用 `kurumidroid-daemon` 中的客户端。Linux 使用仅 root 可访问的
`/var/kurumidroid/socket.sock`。Android 由独立子进程通过 `rsbinder` 向 ServiceManager 注册
`kurumidroid`，避免在 fork worker 的进程内启动 Binder 线程。服务只接受内核 Binder
确认的 UID 0 调用方。客户端在传递数据前通过同步 Binder 回调验证服务端 UID 并获得 daemon PID。
Binder 传递包含请求帧的 memfd、可选的标准流描述符，并返回用于响应和取消的私有双向通道。
这样无需大体积 Binder 事务就能保留 4 MiB 帧上限，Android 也不再创建文件系统 socket。

为支持从更名前的 `kurumi-containerd` 平滑升级而不中断运行中的容器，`Client` 在保持同等
root 校验的前提下，支持回退查询旧版 `/var/kurumi/socket.sock`（Linux）与
`kurumi.containerd`（Android Binder）端点。若新旧两个 daemon 同时运行且新版为空、旧版仍有
运行中容器，`Client` 自动优先连接旧版。`Client::peer` 直接返回传输握手确认的 daemon PID 与
实际端点；`server::bind()` 的实例锁检查仅面向主端点。

找不到服务时客户端会自动拉起 daemon。daemon 双重 fork、创建独立 session 后由 PID 1 收养，
三个标准流指向 `/dev/null`。root CLI 通过已验证的本地传输发送诊断。daemon 将三个匿名数据报通道
传给 API 子进程，分别传递客户端、daemon 和后台控制台记录。API 在内存中保留有容量限制的
历史记录，通过 JSON 和 SSE 提供访问。日志通道不可用时，monitor 继续读取 PTY。

daemon 持有 `RuntimeRegistry`，每个容器名对应私有 `StateStore`。匿名 memfd 将内存
记录共享给单线程请求 worker 和容器 monitor。状态先写入非活动槽，再在匿名锁保护下提交
活动槽标记。生命周期锁与停止请求锁相互独立。运行状态、恢复元数据、NAT 租约及 Android
SELinux 所有权均保存在内存。配置 JSON 和 rootfs 数据沿用其存储规则。

`show` 和 `scan` 校验 daemon 已跟踪的内存记录，旧 state/recovery 文件会被忽略。
每个运行代次记录实际隔离模式、boot ID、进程启动时间、namespace 身份和共享 cgroup
归属。daemon 退出会触发容器终止和 monitor 清理，新的 daemon 等待旧 monitor 释放实例锁后
使用空注册表启动。

公开的 `Request`、`Operation`、`Response` 和可克隆的 `Client` 供后续前端复用。
Axum handler 可以在 `tokio::task::spawn_blocking` 中调用阻塞的 `Client::request`。
CLI 交互操作通过 `request_with_stdio` 使用 UDS 或 Binder 传递终端描述符。daemon 在独立的
单线程进程内执行 namespace 和 fork 操作。

运行时安装 classic-BPF seccomp 过滤器，也可以通过只读挂载和绑定遮罩保护内核视图。
容器 root 仍保留其 capabilities，特权容器机制仍共享宿主内核。这些控制措施不会让
Kurumidroid 成为面向恶意工作负载的沙箱。请使用可信 rootfs 和命令，并在部署前阅读
[当前限制](status.md#当前限制)。
