# CLI 使用

[简体中文](../zh/usage.md) | [English](../en/usage.md)

[文档目录](README.md)

本文介绍如何选择已配置的容器、安装 rootfs、管理生命周期，以及导出和恢复容器。
Kurumidroid 需要执行特权主机操作；请只运行可信的 rootfs 和命令。

<a id="invocation"></a>
## 调用与容器选择

```text
kurumidroid [--name NAME] [--verbose] COMMAND
```

登记文件为 `$HOME/.kurumidroid/config.json`，内容是非空 JSON 列表，各项包含完整配置，
且 `container.name` 必须唯一。大多数命令在只有一项时自动选择该项。存在多项时，
在命令之前传入 `--name NAME`；名称必须完全匹配，区分大小写。
`backup` 和 `export` 使用位置参数 `CONTAINER_ID` 选择 `container.name`。`import` 的 `--name`
指定新容器的名称。`check`、`show`、`scan`、`daemon-reload` 和 `import --inspect` 可独立于配置文件运行。

本文示例使用 `sudo -H`，因此使用 root 的 HOME 下的登记文件。`install` 可自动创建
登记文件及缺失项。更改 HOME 就会选择另一份登记文件。大多数操作需要 root 来创建
namespace、挂载、设备、cgroup 或网络接口。
JSON 和路径规则见[配置参考](configuration.md)，已删除的配置入口见
[迁移指南](migration-config-pointer.md)。

```text
install ARCHIVE [--size SIZE] [--force]
backup CONTAINER_ID OUTPUT
export CONTAINER_ID PACKAGE
import PACKAGE [--inspect | [--map KEY=PATH]... [--size SIZE]]
start [--foreground]
stop
restart [--foreground]
enter [USER] [--shell COMMAND]
run COMMAND...          # 别名：exec
info
pid
show
scan
daemon-reload [--cold | [--live] [--check]]
check
tui
```

只有启用下文所述可选 feature 的构建才提供 `tui`。

<a id="output-and-diagnostics"></a>
## 输出与诊断

命令结果和成功提示以纯文本输出到 stdout，不带时间戳或日志级别。`pid` 只输出 init PID 和换行：

```bash
pid=$(sudo -H kurumidroid pid)
```

debug 构建将诊断日志写入 stdout，release 构建写入 stderr。默认级别是 INFO；
`--verbose` 或 `-v` 还会启用 DEBUG。只有日志流连接终端且未设置 `NO_COLOR` 时才使用颜色。
失败会包含完整错误原因链并返回非零状态；`run` 和 `enter` 保留所执行命令的退出状态。
关闭读取命令结果的管道不会引起 panic。

前台 start/restart 在容器退出后报告完成；后台 start/restart 在启动成功后报告 init PID。
TUI 会捕获非交互操作的结果和诊断输出。

daemon 自动启动 [HTTP API](api.md)，默认监听 `127.0.0.1:8080`，使用启动时的 `HOME`。
日志只保存在 API 进程内存中，[热升级](#live-reload)时保留，冷重启后清空。每个接口都需要 Bearer 令牌。

| GET 路径 | 内容 |
| --- | --- |
| `/api/v1/logs/daemon` | daemon 启动、请求、执行结果、API 和运行时诊断。root CLI 的命令名和诊断带有 `[client]` 前缀。 |
| `/api/v1/logs/boot` | 所有后台容器的启动日志，过滤 ANSI 转义序列，每条记录以 `[容器名]` 开头。 |
| `/api/v1/logs/{container}/boot` | 指定容器的启动日志，包括后台控制台 stdout 和 stderr。 |

在路径后加 `/stream` 可实时跟踪日志。前台控制台以及 `run`、`enter` 会话的输出发送给调用方。
长行或分次写出的行可能拆成多条记录。

冷重启后，重新在后台启动容器即可继续收集控制台日志。

<a id="terminal-manager"></a>
## 终端管理界面

`tui` Cargo feature 默认关闭。构建时启用它以包含管理界面及其依赖：

```bash
cargo build --release -p kurumidroid --features tui,servicectl
sudo -H kurumidroid tui
```

未启用该 feature 时不存在 `tui` 子命令。ratatui 管理界面列出 HOME 登记文件中的所有项，
包括已停止的容器。每个操作都调用同一个 CLI 可执行文件并使用同一个 HOME 登记文件。
可用操作包括 install、backup、start/stop/restart（含前台模式）、enter、run、
info、pid、show、scan、check，以及迁移包的导出、预览和导入。首次使用、登记列表为空时也可预览和导入迁移包。

| 场景 | 按键与行为 |
| --- | --- |
| 容器列表 | `j`/`k` 或上下方向键选择容器。 |
| 操作选择 | `h`/`l` 或左右方向键选择操作；Enter 打开对话框。不可用操作会说明原因。 |
| 面板 | `Tab`/`Shift+Tab` 在容器、详情、输出之间切换焦点。PageUp/PageDown 分别滚动当前聚焦的详情或输出。切换容器会重置详情滚动位置。 |
| 对话框字段 | `Tab`/`Shift+Tab` 切换字段；在 `run` 的最后一个参数处按 Tab 会添加参数。选中 install 的 force 字段时按空格切换。 |
| 提交 | Enter 提交。stop、restart、scan 和强制 install 需要再次按 Enter 确认，确认提示会标明目标。校验错误显示在对话框内。 |
| 导航 | Escape 取消对话框；`r` 重新加载登记文件；没有命令运行时 `q` 退出。 |
| 容器内服务 | 选中运行中的容器，按 `s` 打开服务列表。上下键选择服务，Enter 查看状态，`r` 刷新，Esc 返回。 |

服务页面通过所选容器的 `run` 通道探测 systemd 或 OpenRC，在当前终端显示运行状态、启动配置和命令输出。
按 `s` 启动、`x` 停止、`R` 重启、`e` 启用或 `d` 禁用选中的服务，再按 Enter 确认。操作完成后自动刷新列表。
OpenRC 的启用和禁用只修改 `default` runlevel。systemd 服务可用 `J` 查看最近 100 条 journal 日志。
容器内需要 `/bin/sh` 和相应的管理工具。此页面仅需 `tui` feature，可在无图形桌面的终端中使用。

状态会定期刷新。较窄终端将列表和详情上下排列，过小终端显示调整尺寸提示。
备份时选择已停止的容器，选择 Backup，再输入一个尚不存在、以 `.zst`、`.xz`、`.zip`
或 `.tar` 结尾的路径。所选 `container.name` 用作 ID。`run` 使用独立的可执行文件和
参数字段，不解析 shell 引号或管道。捕获输出最多保留前 1 MiB。
Enter 对话框提供可选的 Shell command 字段：填写 `/bin/ash` 或 `/bin/busybox ash`
可指定 Alpine 登录 shell，留空则使用默认登录方式。

在 Linux 上，交互和前台命令会打开独立图形终端，依次检测 `xterm`、`kitty`、`alacritty`。
可将 `KURUMIDROID_TERMINAL` 设置为其中一个可执行文件名或其路径，覆盖自动检测。
终端会保持打开以便阅读结果，完成后手动关闭。在无图形环境的 Linux 和 Android 上，
这些操作不可用，其他非交互操作仍可使用。若某项配置为 `container.foreground: true`，
普通 start/restart 操作也会使用独立终端。

<a id="install-a-local-rootfs"></a>
## 安装本地 rootfs

`install` 只读取本地归档，不下载 rootfs，也不接受 URL 或 registry 来源。程序通过文件头
而非扩展名识别 tar、gzip 压缩 tar、XZ 压缩 tar、Zstandard 压缩 tar 或 ZIP。
所选配置项使用目录目标时：

```bash
sudo -H kurumidroid install ./debian-rootfs.tar.zst
```

登记文件不存在、列表为空，或 `--name NAME` 指定的项不存在时，`install` 会先保存
默认配置。新项以 NAME 命名；未指定名称且登记为空时使用 `default`。
默认目录为 `$HOME/.kurumidroid/NAME.rootfs`；传入 `--size` 时改用
`NAME.img` 镜像。已有项保留原配置，多项时仍必须指定 `--name`，非法 JSON 不会被覆盖。
配置先于解包保存，因此安装失败后仍可修改配置或重试。

创建稀疏 ext4 镜像时，配置 `container.rootfs_image` 并指定逻辑容量。
支持 `M`、`G`、`MiB`、`GiB` 等二进制容量后缀：

```bash
sudo -H kurumidroid install ./debian-rootfs.tar.zst --size 8G
```

容器必须已停止。现有目标需要 `--force`；替换内容会先暂存，只有提取及 init 校验成功后
才重命名提交。镜像安装还需要 `mke2fs` 或 `mkfs.ext4`、loop 设备和挂载权限。
镜像目标必须指定 `--size`，目录目标则禁止使用它。

归档条目直接安装到 rootfs 顶层：`sbin/init` 外不能再包一层发行版目录。
ZIP 无法可靠保留 UID/GID 或设备节点。系统 rootfs 归档推荐使用 tar；
选择备份格式前，还应阅读下一节的恢复元数据限制。

<a id="back-up-a-container"></a>
## 备份容器

导出前先停止源容器：

```bash
sudo -H kurumidroid --name debian stop
sudo -H kurumidroid backup debian ./debian.zst
```

`CONTAINER_ID` 是 JSON 中精确匹配、区分大小写的 `container.name`，不是 UUID。
即使登记列表包含多项，也直接以此选择目标，无需 `--name`；同时指定 `--name` 会报错。
备份不会改变名称或 UUID。输出后缀决定归档格式：

| 后缀 | 内容 |
| --- | --- |
| `.zst`, `.tar.zst` | Zstandard 压缩 tar |
| `.xz`, `.tar.xz` | XZ 压缩 tar |
| `.zip` | ZIP |
| `.tar` | 未压缩 tar |

备份需要 root 且容器必须停止。导出内容为配置的 rootfs 目录或镜像内部的文件系统，
不是原始镜像。它不包含 config.json、运行状态、bind mount 源目录或已丢弃的临时 OverlayFS
修改。镜像源需要与启动相同的 loop 设备和挂载支持。生命周期锁会阻止此容器在导出期间启动；
同时也应避免外部程序修改源文件系统。

rootfs 挂载内可直接访问的 Btrfs 子卷会一并导出。备份和迁移导出将其内容保存为普通目录，
不保留子卷属性、快照关系或配额。单独挂载的子卷与其他子挂载一样，必须在导出前卸载。

提前在 rootfs 外创建输出目录。任何现有输出路径（包括符号链接）都不会被覆盖。
导出流先写入权限为 `0600` 的私有临时文件，成功后才发布；普通失败会清除不完整文件。
请先卸载 rootfs 内的子挂载。遇到内核文件系统或特殊文件（设备、socket、FIFO）时会拒绝备份，
而不是静默跳过。

Tar 及压缩 tar 保留所有权、权限、时间戳、硬链接、符号链接和 xattr。
ZIP 保留普通权限及安全的相对符号链接，但丢失所有权、时间戳、xattr、特殊权限位和硬链接关系；
命令会对此发出警告。ZIP 遇到绝对或逃逸符号链接、非 UTF-8 或有歧义的路径时会拒绝处理，
不会修改它们。系统 rootfs 备份推荐使用 `.zst`、`.xz` 或 `.tar`。

恢复时选择目标配置项，再使用 `install`：

```bash
sudo -H kurumidroid --name restored install ./debian.zst
```

镜像目标仍需 `--size`，现有目标仍需 `--force`。当前安装器只恢复普通文件的 tar xattr，
其 PAX 读取器无法恢复包含换行的属性值。若需恢复目录或符号链接的 xattr，或含换行的属性值，
请使用启用 xattr 恢复的外部 tar 实现，例如 GNU tar 的 `--xattrs --xattrs-include='*'`。
请单独保存 config.json：备份始终不会将其打包。

<a id="portable-packages"></a>
## 迁移容器到另一台设备

在源设备停止容器并导出，在目标设备预览包。预览只读，无需 root 或已有配置。

```sh
sudo -H kurumidroid --name debian stop
sudo -H kurumidroid export debian ./debian.kurumidroid
# 将文件复制到目标设备后执行
kurumidroid import ./debian.kurumidroid --inspect
```

预览会列出每个外部路径的键、源设备路径，以及绑定挂载的容器路径和读写模式。
请单独迁移外部数据，并为列出的每个键提供目标设备上已存在的绝对路径。没有外部路径时直接运行 `import`。
例如，预览列出了 `mount.0` 和 `environment_file` 时，可执行以下命令。

```sh
sudo -H kurumidroid --name debian-copy import ./debian.kurumidroid \
  --map 'mount.0=/srv/new data' --map environment_file=/etc/kurumidroid/debian.env
```

`mount.0` 对应第一项绑定挂载，后续依次编号。跨架构解释器使用 `binfmt.interpreter`。
默认沿用包中的名称，导入会生成新 UUID，在注册表旁的私有目录安装 rootfs，再登记为已停止的容器。
同名条目会被拒绝。使用 `--size 8G` 可将目标改为稀疏 ext4 镜像。导入期间需为压缩归档和安装后的 rootfs 同时预留空间。

`.kurumidroid` v1 是 tar 容器，内含 `rootfs.tar.zst`、`manifest.json` 和 `manifest.sha256`。
清单携带所选容器的配置和压缩 rootfs 的 SHA-256。预览验证清单，安装前再验证 rootfs。
请只导入可信来源的包。配置中内联的环境变量会随包迁移。宿主环境文件和挂载源的内容需单独保存。
rootfs 元数据、子挂载和易失性改动遵循本页的备份限制。

在 TUI 选中已停止的容器，打开 **Export package**。在目标设备使用 **Inspect package** 查看映射键，
再打开 **Import package**。每个映射字段填写一个 `KEY=/绝对路径`，按 Tab 添加下一项，按两次 Enter 确认导入。
完成后新条目会出现在容器列表中。

<a id="lifecycle"></a>
## 生命周期

```bash
sudo -H kurumidroid start
sudo -H kurumidroid start --foreground
sudo -H kurumidroid restart
sudo -H kurumidroid stop
```

后台 start 会脱离一个 monitor 进程。前台 start 将容器控制台连接到当前终端；
依次按 Escape、Ctrl-Q 可请求关机。`restart` 先停止再启动容器，也接受 `--foreground`。

stop 根据检测到的 init 家族选择关机协议，并在 `runtime.stop_timeout_seconds` 后升级处理。
自定义 init 先收到 `SIGTERM` 以执行清理，超时仍未退出则收到 `SIGKILL`。
Alpine 使用 BusyBox 作为 PID 1 时，即使服务由 OpenRC 管理，也会收到 BusyBox 关机信号。

生命周期回归覆盖 systemd 和 OpenRC 的就绪、执行、重启、优雅停止及清理。
运行命令、环境要求与覆盖范围见[开发与验证](development.md)。

缺少 PID/IPC namespace 的内核可显式选择 `container.isolation: "shared-pid-ipc"`，
省略 `init` 即可启动并使用 `run` 或 `enter`，也可指定前台 supervisor。
该模式需要 `servicectl` feature，不支持普通 systemd 系统实例，
始终要求专属可写的 cgroup v2，但不要求 `cgroup.kill`。它不会替代失败的独立隔离启动。
详见[隔离配置](configuration.md#pid-and-ipc-isolation)和
[Dinit/s6/servicectl 部署](servicectl.md)。共享模式的特权验收命令与环境覆盖限制见
[开发与验证](development.md#特权集成验证)。

<a id="nested-sandboxing"></a>
## 嵌套沙箱

需要创建非特权 user namespace 的工作负载可启用以下选项：

```json
{
  "container": {
    "security": {
      "allow_user_namespaces": true
    }
  }
}
```

适用示例包括 Docker userns-remap、Podman、Flatpak 和 Bubblewrap。运行时保留常规
`/proc` 和 `/sys` 挂载，并额外挂载新的 `/run/kurumidroid/proc`（可写）和
`/run/kurumidroid/sys`（只读）视图。额外的 proc 视图可能暴露主机内核 sysctl，
降低隔离程度。仅应为可信容器启用此选项。

<a id="enter-and-run"></a>
## 进入容器与执行命令

```bash
sudo -H kurumidroid enter
sudo -H kurumidroid enter developer
sudo -H kurumidroid --name alpine enter --shell /bin/ash
sudo -H kurumidroid --name alpine enter --shell '/bin/busybox ash'
sudo -H kurumidroid run uname -a
sudo -H kurumidroid run sh -c 'id && mount'
```

`enter` 以指定用户打开交互式登录，默认用户为 `root`。`run` 直接执行其余参数。
使用管道、重定向或复合命令时，请显式调用 shell。

可使用 `enter --shell /bin/ash` 显式指定登录 shell，例如进入 Alpine。
命令须以容器内的可执行文件绝对路径开头，可带参数，例如 `--shell '/bin/busybox ash'`。
CLI 中需引用整个命令；TUI 的 Shell command 字段直接填写 `/bin/busybox ash`，无需外层引号。
支持用 shell 风格的引号和反斜杠对参数分组，不执行变量展开、命令替换或管道。
路径自身含空格时，需在命令内部引用该路径。指定后跳过 `su` 和 `/etc/passwd` 的 shell 字段，
仍使用所选用户的 UID、GID、附加组、主目录和登录环境。`SHELL` 设为可执行文件路径，
在指定参数后追加 `-l`，因此 BusyBox 实际收到 `busybox ash -l`。
不指定 `--shell` 时，先尝试容器内的 `su -l`，再尝试 `/etc/passwd` 中的 shell。
该选项仅作用于当前会话，不修改 `/etc/passwd` 或 config.json。即使 shell 文件存在，
缺失脚本解释器或动态加载器仍可能导致 `No such file or directory`。
容器 init 和命令直接调用内核 `execve`，避免宿主预加载库（如 `termux-exec`）改写容器路径。
Linux 上可运行 `cargo xtask test exec-interposition`，通过预加载的 `execve` 拦截库验证该行为；
需要 Cargo 和宿主 C 编译器，无需 root。

两者都加入运行中容器实际使用的 namespace 和 cgroup，并以内存记录的实际隔离模式为准。
共享模式不会打开或加入缺失的 PID/IPC namespace 接口。修改 config.json 中的隔离、网络或
资源设置只在下次启动时生效，不会改变进入当前代次的命令所使用的隔离或资源限制。

<a id="inspect-and-recover"></a>
## 查看与恢复状态

```bash
sudo -H kurumidroid info
sudo -H kurumidroid pid
sudo -H kurumidroid show
sudo -H kurumidroid scan
```

`info` 显示容器身份、实际隔离模式、init 与 monitor PID、init 系统、运行时长、内存用量、
进程数、代次、rootfs 和 UUID。`pid` 返回 init PID。共享模式统计专属 cgroup 的递归成员，
而不是宿主总量。`show` 列出 daemon 内存中跟踪的容器，`scan` 校验这些记录的进程身份。
运行状态与恢复元数据均保存在内存。CLI 在 daemon 不存在时自动拉起它。
Linux 使用 `/var/kurumidroid/socket.sock`，Android 使用 `kurumidroid` Binder 服务；
若旧版 `kurumi-containerd` 守护进程仍在后台运行容器，客户端也会在相同 root 校验下回退连接
`/var/kurumi/socket.sock` 或 `kurumi.containerd`。
通过 `/api/v1/logs/daemon` 查看请求日志。daemon 脱离终端并由 PID 1 收养。

`sudo kurumidroid daemon-reload` 默认先尝试[热升级](#live-reload)，保留运行中的容器和会话。
如果 daemon 尚未运行，命令直接启动它。如果旧版不支持交接，或当前实例明确拒绝升级，
命令会显示原因并回退到冷重启。**冷重启会停止所有受管容器。** 不允许中断时请使用 `--live`。
如果无法确认接管结果，命令会报错退出，不会自动冷重启。

使用 `sudo kurumidroid daemon-reload --cold` 可直接冷重启。旧 daemon 并行请求所有容器正常关机，
各容器的 monitor 在 `runtime.stop_timeout_seconds` 到期后强制终止仍在运行的 init。
旧 daemon 最多等待 25 秒让 monitor 完成清理，随后退出。此时仍在运行的容器会被强制终止。
新 daemon 使用空注册表。命令在新 daemon 响应后返回。
配置 JSON 和 rootfs 内容继续保存在磁盘。

<a id="live-reload"></a>
### 热升级

在 daemon 冷启动时的原安装位置用 rename 原子替换可执行文件，再通过新安装的 CLI 执行：

```bash
sudo kurumidroid daemon-reload --check
sudo kurumidroid daemon-reload --live
```

`--check` 与 `--live --check` 等效，只检查兼容性。`--live` 要求热升级成功。
两者都需要正在运行且支持交接的 daemon，失败时不会自动启动或冷重启。
可执行文件及安装目录应由 root 所有，禁止组和其他用户写入。加载器环境覆盖、符号链接、
构建标识不匹配、协议或特性（包括 `servicectl`）不兼容、缺少内核支持都会导致预检失败。
预检输出当前和目标构建的 SHA-256、PID、内核时钟节拍表示的启动时间及升级计数。
正式切换会重新预检，并等待新版通过原连接确认接管。若结果未知，先查看返回的状态或只重复预检，
不要盲目重试升级。

权限校验失败时，提示会标明出错的是运行中的可执行文件、替换文件还是某一级父目录，并显示其路径、
UID 和八进制权限。`sudo` 不会改变文件所有者。如果 daemon 从普通用户的构建目录启动，请把程序安装到
root 管理的目录，在维护窗口从新位置冷重启一次。冷重启会停止运行中的容器。

切换时新请求可能短暂排队。daemon 保留 PID、启动环境、注册表和已有会话，原 monitor、HTTP API、
API 令牌和 Android Binder 前端保持不变。更新前端或修改启动设置需要冷重启。daemon 真正退出时，
仍按原策略清理容器。

<a id="host-checks"></a>
## 主机能力检查

```bash
sudo kurumidroid check
```

`check` 独立于 HOME 和配置文件运行。它探测 namespace、seccomp、PTY、Unix 套接字、
memfd 文件锁和 pidfd，并列出已注册的文件系统、loop 控制设备、可见的 cgroup controller
和网络工具。收集报告失败，或无法创建共用的 mount、UTS namespace 时，命令会报错。
按所选配置核对各项结果。`start` 会实际检查 rootfs、init、挂载和 cgroup 委派。
对应的 Kconfig 选项见[主机内核配置](kernel-features.md)。
