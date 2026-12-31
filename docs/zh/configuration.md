# 配置参考

[简体中文](../zh/configuration.md) | [English](../en/configuration.md)

[文档目录](README.md)

<a id="file-location-and-container-selection"></a>

## 文件位置与容器选择

CLI 和 TUI 读取 `$HOME/.kurumidroid/config.json`。`HOME` 必须是绝对路径，
以运行进程的环境为准；使用 `sudo -H` 时通常是 root 的 HOME。
普通命令要求登记文件已存在；`install` 可以在解包前创建缺失的登记文件或新增指定名称的
条目，详见[安装说明](usage.md#install-a-local-rootfs)。JSON 无效、未知字段或非法值
都会报错，不会被兜底配置覆盖。

顶层是配置对象，包含全局的 `listen` 和非空的 `containers` 列表：

```json
{
  "listen": {
    "port": 8080,
    "webui": {"url": "", "enable": true}
  },
  "containers": [
    {
      "runtime": {},
      "container": {
        "name": "debian",
        "rootfs": "/srv/kurumidroid/debian/rootfs"
      }
    }
  ]
}
```

`listen` 是整个 daemon 的 HTTP API 设置。每个容器条目必须包含 `runtime` 和
`container`。名称区分大小写，且不能重复。
只有一项时自动选择；有多项时，在子命令前写 `--name NAME`。
`backup CONTAINER_ID OUTPUT` 使用位置参数 ID 匹配 `container.name`，不允许同时指定
`--name`。TUI 列出全部条目。`check` 不读取 HOME 或配置。

不再支持外层 `name`/`file` 指针、独立 TOML 加载、`-c/--config` 或
`KURUMIDROID_CONFIG`。旧安装请参阅[迁移指南](migration-config-pointer.md)。

<a id="paths-and-persistent-identity"></a>

## 路径与持久化身份

以下相对主机路径以 `config.json` 所在目录为基准：`rootfs`、`rootfs_image`、
bind mount 的 `source`、`environment_file`、`binfmt.interpreter`。路径不会展开 `~` 或环境变量。
`init` 和挂载 `target` 是容器内部路径，即使以 `/` 开头也不是主机路径。

普通运行时命令会为选中条目补写缺失的 UUID。原子重写保留其他条目、文件所有者、权限，
以及指向配置文件的符号链接。已有 UUID 保持不变。安装、备份和 TUI 的只读刷新不会补写
UUID。请在 rootfs 归档之外单独备份这份 JSON。

<a id="listen-settings"></a>

## HTTP API 监听设置

顶层的 `listen` 描述 daemon 的 HTTP API。省略时使用默认值。
配置 `listen.token` 时，请将配置文件设为仅 root 可读写。

| `listen` 字段 | 默认值 | 含义与校验 |
| --- | --- | --- |
| `port` | `8080` | 回环地址上的 TCP 端口，必须大于零 |
| `token` | 自动生成的 `/var/kurumidroid/api.token` 或 `/dev/kurumidroid/api.token` | API 直接使用配置的字符串作为 Bearer 令牌。省略或设为空字符串时使用默认文件 |
| `webui.url` | `""` | 可信的 `kurumidroid-<版本>-webui.tar.xz` 资源包下载直链。留空或省略时从 GitHub Releases 下载与程序版本一致的资源包 |
| `webui.enable` | `true` | 设为 `false` 时关闭 `/ui/` 和资源下载，保留需要认证的 API 和事件流 |

原生安装包不包含 WebUI 文件。默认下载地址为
`https://github.com/Tools-cx-app/kurumidroid/releases/download/v<版本>/kurumidroid-<版本>-webui.tar.xz`。
对应版本尚未发布或无法访问 GitHub 时，可将 `listen.webui.url` 设为可信镜像或本机服务的直链，例如 `http://127.0.0.1:9000/webui.tar.xz`。
使用 HTTPS 或回环地址上的 HTTP，链接不能包含用户名、密码或片段。下载的前端会处理登录令牌，请只使用可信来源。
监听配置在 daemon 启动时生效，浏览器始终访问 API 监听地址下的 `/ui/`。

启动 daemon 和调用 API 都不会下载前端。首次访问 `/ui/` 时，资源包下载到 `$HOME/.kurumidroid/webui/`。
对应版本缺包或下载失败时页面返回 HTTP 503，API 仍可用。刷新页面可断点续传，daemon 重启后也可继续。
下载服务器不支持 Range 时重新下载完整文件。完整包按 URL 缓存，升级程序后默认链接自动切换到新版本。
使用镜像时请在更新前端时更换链接。
打包方式见[构建 WebUI](development.md#构建-webui)。

<a id="runtime-settings"></a>

## 运行时设置

| `runtime` 字段 | 默认值 | 含义与校验 |
| --- | --- | --- |
| `stop_timeout_seconds` | `15` | 优雅停止超时，单位秒；必须大于零 |

运行时文件在 Linux 上位于 `/run/kurumidroid`，在 Android 上位于
`$TMP/kurumidroid`。目录必须归 root 所有，不能允许组或其他用户写入，
也不能是符号链接。没有可配置的工作目录字段。

<a id="container-settings"></a>

## 容器设置

| `container` 字段 | 默认值 | 含义与校验 |
| --- | --- | --- |
| `name` | 必填 | 仅 ASCII 字母、数字、`.`、`_`、`-`；非空，不能为 `.` 或 `..` |
| `uuid` | 未设置 | 持久化 UUID；普通运行时加载时补写缺失值 |
| `rootfs` | 未设置 | 主机目录；与 `rootfs_image` 必须且只能配置一个 |
| `rootfs_image` | 未设置 | 主机文件系统镜像或块设备路径 |
| `hostname` | 容器名称 | 省略或为空时使用 `name` |
| `init` | 隔离模式 `/sbin/init`；共享模式内置进程 | 如指定，须为 rootfs 内的绝对路径 |
| `binfmt` | 未设置 / `null` | 可选的外来 ELF 架构与主机静态解释器，见下文 |
| `isolation` | `isolated` | 默认独立隔离；启用 `servicectl` feature 后可用可信共享模式 `shared-pid-ipc` |
| `foreground` | `false` | start/restart 使用前台控制台 |
| `volatile` | `false` | 将 OverlayFS 可写层放在 tmpfs，修改会被丢弃 |
| `network` | `host` | `host`、`none`、`nat`、`gateway` 或 `dhcp` |
| `network_options` | 见下文 | 网络地址、网桥、DNS 和端口转发 |
| `resources` | 不配置限制 | 下文的 cgroup 限制 |
| `security` | 见下文 | 内核视图和嵌套 user namespace |
| `environment` | `{}` | 字符串形式的环境变量 |
| `environment_file` | 未设置 | 主机环境变量文件路径 |
| `mounts` | `[]` | 下文的 bind mount |
| `android` | 所有开关为 `false` | 下文的 Android 主机集成 |

普通加载要求 rootfs 已存在；目录 rootfs 还要求配置的 init 路径存在。
`install` 允许目标缺失：将本地归档安装到 `rootfs`，或通过 `--size SIZE`
创建稀疏 ext4 `rootfs_image`。覆盖已有目标需要 `--force`。
参阅[安装 rootfs](usage.md#install-a-local-rootfs)。

下列示例是合并到选中条目的对象片段，不是完整配置文件。
[config.example.json](../../config.example.json) 提供较完整的示例；
请调整其中的路径，并删除不需要的挂载。

<a id="cross-architecture-execution-with-binfmt_misc"></a>

## 使用 binfmt_misc 运行其他架构

当 rootfs 内的程序使用其他架构时，设置 `container.binfmt`。例如，在 ARM64
Linux/Android 主机上通过静态 x86-64 QEMU 用户态模拟器运行 x86-64 rootfs：

```json
{
  "container": {
    "binfmt": {
      "arch": "x86_64"
    }
  }
}
```

省略 `interpreter` 或设为 `null` 时，Kurumidroid 使用当前构建内嵌的静态 musl QEMU
用户态解释器。仅将目标架构对应的程序解压到匿名内存文件，注册后由内核固定打开。
主机须允许执行 memfd。若构建未包含所需的解释器，启动会提示指定路径。

显式设置 `"interpreter": "/usr/bin/qemu-x86_64-static"` 时始终使用该**主机路径**，
相对路径以 `config.json` 所在目录为基准；必须是主机架构的、可执行的静态链接 ELF
普通文件。路径无效时不会回退到内嵌版本。两种模式均不在运行时下载解释器或复制到 rootfs。
内核必须支持 `CONFIG_BINFMT_MISC` 和 `F` 标志（Linux 4.8 及更新版本）；不支持或注册表
被禁用时启动会报告错误。原生容器省略 `binfmt` 或设为 `null`；目标为运行时自身架构时
会拒绝注册。

CI 和 Release 的 64 位主机版本内嵌 `aarch64`、`arm`、`i386`、`loongarch64`、
`mips64`、`mips64el`、`ppc64le`、`riscv64`、`s390x` 和 `x86_64` 中的非原生目标。
32 位 ARM 主机内嵌 `i386`，32 位 x86 主机内嵌 `arm`。本地构建见[开发说明](development.md#内嵌-qemu)。

可配置的 ELF 架构与 [ruri](https://github.com/RuriOSS/ruri) 一致：`aarch64`、`alpha`、`arm`、
`armeb`、`cris`、`hexagon`、`hppa`、`i386`、`loongarch64`、`m68k`、`microblaze`、
`mips`、`mips64`、`mips64el`、`mipsel`、`mipsn32`、`mipsn32el`、`ppc`、`ppc64`、
`ppc64le`、`riscv32`、`riscv64`、`s390x`、`sh4`、`sh4eb`、`sparc`、`sparc32plus`、
`sparc64`、`x86_64`、`xtensa`、`xtensaeb`。也接受 `arm64`/`armv8`、
`armhf`/`arm32`/`armel`/`armv7`、`x86`、`amd64`、`loong64`/`loongarch` 等别名。

监控进程通过 ELF 魔数和掩码注册 `OCF` 规则：固定打开解释器，由内核传递目标文件描述符
及其凭据，QEMU 使用常规参数布局。此机制覆盖 init、后续 `run`/`enter` 和容器内部重启。
每个监控进程拥有唯一的 `kurumidroid-*` 条目，在正常停止或启动失败时仅注销自身规则，
保留其他注册项，不会清空或全局启用注册表。

规则在主机 user namespace 内共享；旧内核没有 binfmt_misc 的 user namespace 隔离。
其他进程也可能使用此解释器，最新匹配的规则优先。同一目标架构的并发容器应使用兼容的
解释器。若监控进程被 `SIGKILL` 强制结束，析构清理无法执行，规则可能保留到手动通过
主机 binfmt_misc 文件系统注销，或主机重启。

特权回归命令会编译最小外来架构静态 init，验证启动、`run`、带 PTY 的 `enter`、
重启、并发注册，以及停止和启动失败时的清理。在已准备相应 QEMU 与交叉编译器的
ARM64 主机上运行：

```sh
cargo xtask build --release
sudo target/release/kurumidroid check
sudo target/debug/xtask test binfmt target/release/kurumidroid \
  /usr/bin/qemu-x86_64-static x86_64 x86_64-linux-gnu-gcc
```

该命令使用临时 rootfs 和独立挂载命名空间。额外编译器参数可通过重复的
`--cflag=OPTION` 传入。

<a id="pid-and-ipc-isolation"></a>

## PID 与 IPC 隔离

`container.isolation` 默认 `isolated`，创建独立 PID/IPC namespace。
启用 `servicectl` Cargo feature 后，还接受显式的 `shared-pid-ipc`。
CI 只为 release 产物启用该 feature；本地构建需指定 `--features servicectl`，
与 debug/release profile 无关。未知值报错，namespace 创建失败不会自动降级。

```json
{
  "listen": {"port": 8080},
  "containers": [
    {
      "runtime": {},
      "container": {
        "name": "debian-services",
        "rootfs": "/srv/kurumidroid/debian/rootfs",
        "isolation": "shared-pid-ipc"
      }
    }
  ]
}
```

共享模式省略 `init` 时，Kurumidroid 用内置进程保持容器运行，`info` 显示 `builtin`。
即使 rootfs 已有 `/sbin/init` 也不会执行它。无需安装 supervisor；内置进程不会自动
启动或重启服务。以下命令只要求 rootfs 提供 `/bin/sh`：

```sh
sudo -H kurumidroid --name debian-services start
sudo -H kurumidroid --name debian-services run /bin/sh -c 'echo ready'
sudo -H kurumidroid --name debian-services stop
```

共享模式继承 Kurumidroid 所在环境的 PID/IPC 空间，包括外层容器的空间。
mount/UTS namespace、私有 `/run`、`/dev`、`/dev/shm`、procfs 和安全过滤仍需可用。
`network: "host"` 使用已有的 `/proc/self/ns/net` 句柄，无需创建新的 network namespace。

无论是否设置资源限制，共享模式都要求专属可写的 cgroup v2 子树，且能创建根在 init
叶节点的 cgroup namespace。Kurumidroid 创建空的 namespace 根，将内置进程或 supervisor 放到
`bootstrap` 子节点。只在设置限制时要求对应 controller；不支持 cgroup v1。
无需 `cgroup.kill`，旧内核使用反复枚举和可信进程句柄清理。
允许缺失 PID/IPC namespace 的 procfs 接口。

共享模式暴露主机可见进程，共享 SysV IPC 和 POSIX 消息队列，仅用于可信工作负载。
私有 `/dev/shm` 不代表 IPC namespace 隔离。服务只能清理自己的 IPC 对象，Kurumidroid
不会全局删除共享 IPC。普通 systemd 系统实例和其他依赖 PID 1 的 init 不受支持。
如需复用 rootfs 中的服务管理器，显式指定 `init`，例如 `/usr/local/sbin/kurumidroid-services`。
自定义入口必须作为前台 supervisor，处理 SIGTERM 并在清理后退出，不能调用宿主关机、
`kill(-1)`、全局 `killall` 或全局 IPC 清理；任意脚本无法被完整静态检查。
init 与 exec/login 均继承 reboot syscall 拒绝策略。重启使用 Kurumidroid `restart`，
不使用 namespace reboot 或 SIGHUP。

[Dinit + s6/servicectl 示例](servicectl.md)提供部署步骤；依赖位于 rootfs，
Kurumidroid 不依赖 Go。只支持已实现的 unit 指令，不提供 `PrivateIPC=` 或完整 systemd
发行版启动语义。实际隔离模式按运行代次持久化，修改 JSON 不改变已有实例的
`run`、`enter`、`info`、`stop` 或 `scan`，新设置在下次启动生效。
`check` 不依赖 HOME/配置，按模式报告能力；`start` 检查实际所选配置。

<a id="networking"></a>

## 网络

| 模式 | 行为 |
| --- | --- |
| `host` | 共享主机网络 |
| `none` | 使用隔离的 network namespace |
| `nat` | 配置私有网络、主机 NAT 以及可选端口转发 |
| `gateway` | 将 veth 接入已有 `gateway_bridge`，使用静态地址 |
| `dhcp` | 接入已有 `gateway_bridge`，在 rootfs 内运行 DHCP 客户端 |

```json
{
  "container": {
    "network": "nat",
    "network_options": {
      "address": "172.28.0.2",
      "gateway": "172.28.0.1",
      "prefix": 16,
      "bridge": "kurumidroid-br0",
      "gateway_bridge": "",
      "dns": ["1.1.1.1", "8.8.8.8"],
      "ports": [{"host": 8080, "container": 80, "protocol": "tcp"}]
    }
  }
}
```

以上地址、前缀、网桥名称和 DNS 为默认值，`ports` 默认为空列表。
`address` 和 `gateway` 必须是 IPv4 地址；DNS 条目必须是 IP 地址。
前缀不能大于 32。每条转发规则必须提供非零的 16 位 `host` 和 `container` 端口；
`protocol` 为 `tcp`（默认）或 `udp`。同一协议内不允许重复的主机端口或容器端口。
不支持端口范围。

NAT 和网桥配置使用宿主和 rootfs 内的 `ip`，NAT 还使用宿主的 `iptables`。
`gateway` 和 `dhcp` 要求 `gateway_bridge` 是有效的已有网桥名称；运行时不会创建或管理
该网桥。DHCP 按顺序使用 rootfs 内找到的第一个客户端：`udhcpc`、`dhclient`、`dhcpcd`。

```json
{
  "container": {
    "network": "dhcp",
    "network_options": {"gateway_bridge": "br0"}
  }
}
```

网络和资源设置的修改在下次启动后生效。`enter` 和 `run` 加入正在运行的容器实际使用的
namespace 和 cgroup。

<a id="resource-limits-and-security"></a>

## 资源限制与安全

```json
{
  "container": {
    "resources": {
      "memory_bytes": 536870912,
      "cpu_quota": 100000,
      "cpu_period": 100000,
      "pids": 512
    },
    "security": {
      "read_only_sys": true,
      "allow_user_namespaces": false
    }
  }
}
```

资源字段均为可选的无符号整数。独立隔离模式可用时使用 cgroup v2，否则使用 cgroup v1；
共享模式始终要求 cgroup v2。
`memory_bytes` 至少为 4194304（4 MiB）。CPU quota 和 period 的单位是微秒，
必须同时配置；`cpu_quota` 至少为 1000，`cpu_period` 必须大于零。
`pids` 必须在 1 到 4194304 之间。请求的 controller 不可用时会报错。

`read_only_sys` 默认为 `true`，`allow_user_namespaces` 默认为 `false`。
只有需要非特权 user namespace 的可信工作负载才应开启后者，例如 Docker userns-remap、
Podman、Flatpak 或 Bubblewrap。保留正常加固的 `/proc`、`/sys`，另外提供全新的
`/run/kurumidroid/proc`（可写）和 `/run/kurumidroid/sys`（只读）挂载。
额外的 proc 视图可能暴露主机内核 sysctl，从而削弱隔离。容器 root 保留 capabilities，
因此这里不构成针对恶意工作负载的安全边界。

<a id="environment-and-bind-mounts"></a>

## 环境变量与 bind mount

```json
{
  "container": {
    "environment_file": "./container.env",
    "environment": {"LANG": "C.UTF-8"},
    "mounts": [
      {"source": "./shared", "target": "/mnt/shared", "read_only": false}
    ]
  }
}
```

环境变量文件支持 `KEY=VALUE`、可选的 `export`、注释、带引号或空的值，以及包含 `=`
的值。内联配置覆盖文件中的同名变量。键必须是有效的环境变量名，值不能包含 NUL 字节。
环境变量文件必须存在。

每个挂载需要已存在的主机 `source`，以及绝对、非根路径、没有父目录跳转的容器 `target`。
`read_only` 默认为 `false`。Bind mount 将主机数据暴露给容器，rootfs 备份不包含其源路径。

<a id="android-integration"></a>

## Android 集成

`container.android` 的所有字段都是布尔值，默认为 `false`：

| 字段 | 主机资源或效果 |
| --- | --- |
| `storage` | 将 `/storage/emulated/0` 绑定挂载到容器 |
| `gpu` | 暴露匹配的 DRI render、KGSL、Mali 和 video 设备 |
| `binder` | 暴露 `/dev/binder`、`/dev/hwbinder` 和 `/dev/vndbinder` |
| `termux_x11` | 将 Termux X11 的 `X5` socket 绑定到 `/tmp/.X11-unix/X5` |
| `virgl` | 将 Termux 的 `.virgl_test` socket 绑定到 `/tmp/.virgl_test` |
| `pulse_audio` | 将 Termux 的 `.pulse-socket` 绑定到 `/tmp/.pulse-socket` |
| `selinux_permissive` | 请求在容器生命周期内使用 permissive SELinux 处理 |

这些选项需要 Android 构建和相应主机资源；不支持的主机或缺失的所需资源会报错。
它们用于暴露资源，不会安装或监管 Android 应用或对应的主机服务。
安装与开机启动见 [Android root 模块](android-module.md)。
