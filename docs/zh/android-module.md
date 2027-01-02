# Android root 模块

[简体中文](../zh/android-module.md) | [English](../en/android-module.md)

[文档目录](README.md)

## 要求与安装

通过 Magisk、KernelSU 或 APatch Manager 安装
`kurumidroid-<version>-android-module.zip`，然后重启。
要求 Android 10（API 29）或更高版本，以及可用的 `timeout` 命令。
ZIP 包含 `arm64-v8a`、`armeabi-v7a`、`x86_64`、`x86` 二进制，
安装时自动选择设备架构。

模块提供特权 CLI 和启动脚本。容器操作仍要求内核支持其使用的 namespace、挂载和资源
管理功能。请只运行可信的 rootfs 和命令。如需在 Android 上进行图形化管理，也可安装配套的
原生 APK（`com.hutao.kurumidroid`，提供 `arm64-v8a`、`armeabi-v7a`、`x86_64`），其内置
`libkurumidroid.so`，通过经 root 校验的 Android Binder 连接模块拉起的 daemon，或在未检测到
运行中 daemon 时以应用数据目录自动拉起内置 daemon。

CLI 通过 `rsbinder` 访问 `kurumidroid` 服务（若更名前的 `kurumi.containerd` 服务上仍有运行中
容器，也会在同等 root 校验下回退连接）。root 所在的 SELinux 域需要能使用
Binder、向 Android ServiceManager 注册和查询该服务，并传递文件描述符。这与是否将
Binder 设备暴露给容器无关。以 root 执行 `kurumidroid show` 后，可用
`service check kurumidroid` 确认注册状态。注册失败时检查 CLI 诊断
和 SELinux 拒绝记录。从旧版 Unix socket daemon 升级时请重启设备，让旧实例释放锁。

## 持久化文件与命令

模块将持久化数据放在模块安装目录之外：

```text
/data/adb/kurumidroid/
├── .kurumidroid/config.json
├── autostart.txt
└── tmp/
```

按照[配置参考](configuration.md)创建 `config.json`，每个条目包含容器的完整配置。
安装器创建私有目录和初始 `autostart.txt`，但不会生成容器配置或安装 rootfs。
持久化目录不能是符号链接。

在 root shell 中使用包装命令：

```sh
/data/adb/modules/kurumidroid/bin/kurumidroid check
/data/adb/modules/kurumidroid/bin/kurumidroid --name debian info
```

包装脚本设置 `HOME=/data/adb/kurumidroid`，并将 `TMP`、`TMPDIR` 指向其下的
`tmp` 目录。`KURUMIDROID_HOME` 可覆盖包装脚本和启动脚本使用的持久化根目录；
编辑配置时必须使用相同目录。root 管理器支持 system 挂载时可使用
`system/bin/kurumidroid` 便捷入口，否则使用上面的模块完整路径。

## 开机启动

在 `autostart.txt` 中每行填写一个精确匹配 JSON `container.name` 的名称。
空行和以 `#` 开头的行会被忽略：

```text
debian
alpine
```

所有自启动条目都应设置 `container.foreground` 为 `false`。
等待 `sys.boot_completed=1` 后，脚本按顺序处理条目：先检查容器是否已运行，
再将停止的容器启动到后台。每次 CLI 调用限时 120 秒。
某个条目失败时脚本会输出提示并继续处理后续条目。

API 运行期间，可通过 `/api/v1/logs/daemon` 查看自启动调用的 `pid` 和 `start` 诊断。
后台控制台输出见 `/api/v1/logs/boot`。参阅 [HTTP API](api.md)。

## 停止容器或禁用自启动

在 root shell 中停止容器：

```sh
/data/adb/modules/kurumidroid/bin/kurumidroid --name debian stop
```

从 `autostart.txt` 删除对应行会影响后续开机启动。在 root 管理器中禁用模块会禁用
开机启动；停止当前运行的容器仍应显式使用 `stop`。
备份 rootfs 时请单独保存 `config.json`。
可选的存储、GPU、Binder 和 socket 集成见[配置参考](configuration.md#android-integration)。
