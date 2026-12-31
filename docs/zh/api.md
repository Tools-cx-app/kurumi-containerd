# HTTP API v1

[简体中文](../zh/api.md) | [English](../en/api.md)

[文档目录](README.md)

CLI 在 daemon 不存在时自动启动它（Linux 使用 Unix socket，Android 使用 Binder）。daemon 启动独立的 Axum 子进程，并在退出时关闭它。
API 使用 daemon 启动时的 `HOME` 查找容器配置，不能通过请求切换注册表。无需单独运行 HTTP 命令。
若端口被占用、令牌文件不安全或 API 启动失败，可在启动 daemon 的 CLI 中查看诊断。本地命令仍可使用。

## 访问

首次访问 `http://127.0.0.1:8080/ui/` 时，daemon 默认从 GitHub Releases 下载同版本的 Tessera WebUI 并缓存到本地。
可通过 `listen.webui.url` 配置[可信镜像直链](configuration.md#listen-settings)，或将 `listen.webui.enable` 设为 `false` 关闭前端及下载，仅提供 API。
使用支持 WebGPU 的本机浏览器打开 `/ui/`，
输入 API 令牌即可管理容器、查看资源和日志、执行系统检查、传输归档与跟踪任务。
页面仅在内存中保存令牌，刷新后需重新登录。访问登录页和静态资源无需携带 `Authorization` 请求头。
登录表单和管理页面由 Tessera 在 WebAssembly 中渲染。

`/api/v1` 下的所有接口（包括事件流）都需要 `Authorization: Bearer <token>`。
Linux 默认令牌路径是 `/var/kurumidroid/api.token`，
Android 是 `/dev/kurumidroid/api.token`。首次启动自动创建，文件权限为 `0600`。请将令牌视作 root 管理权限，
仅在可信设备上使用，不要通过代理公开端口。仅安装或导入可信归档，容器不是安全沙箱。

以下示例在 Linux root shell 中执行，使用标准输入向 curl 传递认证头：

```sh
kurumidroid show
api() {
  printf 'Authorization: Bearer %s\n' "$(cat /var/kurumidroid/api.token)" |
    curl -sS --noproxy '*' -H @- "$@"
}
base=http://127.0.0.1:8080/api/v1
api "$base/check"
api "$base/containers"
api -X POST "$base/containers/debian/start"
api -N "$base/containers/debian/stats/stream"
```

`listen.port` 和 `listen.token` 写入配置文件顶层；环境变量在 daemon 启动时生效并覆盖
对应的配置值。`daemon-reload` 默认先尝试热升级，成功后 API 仍使用原设置。
要应用新的 API 设置，请使用 `daemon-reload --cold`。冷重启会停止所有受管容器。

| 变量 | 默认值及约束 |
| --- | --- |
| `KURUMIDROID_API_LISTEN` | `127.0.0.1:8080`，仅允许回环 IP |
| `KURUMIDROID_API_TOKEN_FILE` | 不设置时自动生成；自定义文件需已存在、root 私有、单硬链接、32 至 1024 字节可打印非空白 ASCII |
| `KURUMIDROID_API_READ_ONLY` | `false`；设为 `true` 时仅允许 GET 和 HEAD |
| `KURUMIDROID_API_MAX_CONNECTIONS` | `64`，范围 1 至 1024，包括 SSE |
| `KURUMIDROID_API_MAPPINGS` | 预先批准的导入路径别名，如 `data=/srv/data,env=/etc/example.env` |

## 路由

以下路径均以 `/api/v1` 开头。JSON 成功响应为 `{"data":...}`，失败为 `{"error":{"code":"...","message":"..."}}`。
普通请求等待 60 秒，上传最长 1 小时。超时不表示后台操作已取消，重试前先核对状态。

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| GET | `/health`、`/version`、`/daemon/status` | HTTP 存活、程序版本、所属 daemon 是否可用（`available`）及 API 只读状态（`read_only`） |
| GET | `/check` | 与 CLI `check` 相同的主机能力探测，支持只读模式，无需容器配置 |
| GET | `/containers`、`/containers/{name}`、`/containers/{name}/pid` | 已注册容器、详情、运行中的 PID |
| POST | `/containers/{name}/start`、`/containers/{name}/stop`、`/containers/{name}/restart` | 后台操作，前台启动配置会被拒绝 |
| POST | `/files` | 原始文件内容，非 multipart，返回 `201` 和 `data.file_id` |
| GET / DELETE | `/files/{id}` | 下载二进制文件或删除文件（204） |
| POST | `/containers/{name}/install` | `{"file_id":"UUID","force":false}`，镜像安装另传 `size_bytes` |
| POST | `/containers/{name}/backup` | 备份已停止容器，`{"format":"zst"}`，也支持 `xz`、`tar`、`zip` |
| POST | `/containers/{name}/export` | 导出已停止容器的配置及 rootfs 为 `.kurumidroid` |
| POST | `/containers/import/inspect` | `{"file_id":"UUID"}`，校验清单并列出所需映射键 |
| POST | `/containers/import` | `{"file_id":"UUID","name":"copy","mappings":{"mount.0":"data"}}`，可选 `size_bytes`；映射值只能使用预设别名 |
| GET | `/tasks`、`/tasks/{id}`、`/tasks/{id}/stream` | 任务列表、详情和任务 SSE |
| GET | `/stats`、`/stats/stream` | 全部容器资源快照和 SSE |
| GET | `/containers/{name}/stats`、`/containers/{name}/stats/stream` | 单容器资源快照和 SSE |
| GET | `/logs/daemon` | daemon、API 和运行时事件，CLI 诊断带有 `[client]` 前缀 |
| GET | `/logs/boot` | 全部容器的启动日志，每条记录以 `[容器名]` 开头 |
| GET | `/logs/{container}/boot` | 按容器名精确筛选的启动日志，移除容器名前缀 |
| GET | `/events` | 初始 `snapshot` 以及 `container.started`、`container.stopped`、`container.restarted` |

## 配置、服务与终端

在**容器**页新建配置，或点击容器的设置按钮。表单和 JSON 编辑器共享草稿。设备页可配置 Android 选项，
也可向绑定挂载列表添加设备路径。运行中容器的详情页提供服务和终端入口。

| 方法 | 路径 | 请求或结果 |
| --- | --- | --- |
| GET | `/configs/{name}` | 单个容器的原始配置，包含内联环境变量。监听设置和环境文件内容保留在服务端。 |
| POST | `/configs/{name}/validate` | `source` 是包含 `runtime` 和 `container` 的单项 JSON 字符串，返回 `valid` 及错误信息 `error`。 |
| POST / PUT | `/configs/{name}` | 创建时传 `source`。更新时另传 `previous`，值为 GET 返回的原始 `data` 对象。 |
| DELETE | `/configs/{name}` | 传入 `previous`，只删除注册项，保留 rootfs。 |
| POST | `/containers/{name}/services` | `{"manager":"openrc","action":"list"}` 或 `{"manager":"systemd","action":"status","unit":"sshd.service"}`，返回退出码 `status` 和命令输出 `output`。 |
| POST | `/containers/{name}/terminal` | `{"rows":24,"columns":80}` 以 root 登录容器，返回 SSE 事件流。 |
| POST / DELETE | `/terminals/{id}` | 发送 `{"write":[108,115,13]}` 或 `{"resize":{"rows":40,"columns":120}}`。DELETE 关闭会话。 |

配置请求上限为 1 MiB，容器名称须与 URL 一致。校验允许尚待安装的 rootfs。保存时请检查 `data.valid`。
更新或删除前需停止容器。原配置已变化、名称重复或操作冲突时返回 HTTP 409。

服务页根据容器的 init 和隔离配置选择标签页。BusyBox 默认选中 OpenRC，共享 PID/IPC 的容器默认选中
servicectl，也可以手动切换。API 的可选字段 `manager` 支持 `servicectl`（默认）、`openrc` 和 `systemd`。
`list` 省略单元名，`status`、`start`、`stop`、`restart`、`enable`、`disable` 每次传入一个 `unit`。

OpenRC 和 systemd 查询列表成功后，`data.units` 包含 `unit`、`runtime_state`、`enabled_state` 和可选的
`description`。OpenRC 使用 `rc-status` 的 INI 输出和 `rc-service` 管理服务，通过 `rc-update` 将服务加入或移出
`default` 运行级别。systemd 需要 `systemctl` 支持 JSON 输出，API 请求需提供完整的 `.service` 名称。两者均在
`data.output` 中返回原生状态文本。[servicectl](servicectl.md) 的列表和状态查询在 `data.output` 中返回原始 `--json` 输出。

每条命令在容器内执行，超时为 45 秒，输出上限为 256 KiB。只读模式会禁止所有服务命令、终端会话以及配置的 POST、PUT 和 DELETE 请求。

终端的 `open` 事件返回会话 UUID，`output` 返回字节数组，`exit` 返回退出码或关闭时的 `null`。
事件流和输入请求均使用携带认证头的 Fetch，按顺序发送输入，每次最多 8192 字节。服务器最多同时开启
四个会话。关闭事件流或连续 30 分钟没有输入及窗口变化时释放 PTY。每个 Web 终端会话优先在私有
devpts 实例中分配连接 daemon 的 PTY。失败时 API 改用宿主 PTY，能获取调用者属主信息时沿用该身份。
登录 shell 使用容器内的 `/dev/pts`。

## 主机能力检查

`GET /api/v1/check` 返回 `data.host`（`linux` 或 `android`）和 `data.capabilities` 数组。
每项包含能力名称 `name`、是否可用 `available` 和说明 `detail`。
当 mount 和 UTS 命名空间都可创建时，`data.required_namespaces_available` 为 `true`。
缺少任一必需命名空间时，接口仍以 HTTP 200 返回完整报告，该字段为 `false`。收集报告失败时返回 HTTP 500。

## 归档与实时数据

```sh
api -T rootfs.tar.zst -X POST "$base/files"
api -H 'Content-Type: application/json' -d '{"file_id":"上传返回的 UUID"}' "$base/containers/debian/install"
api -N "$base/tasks/任务UUID/stream"
api -X POST "$base/containers/debian/export"
api -o debian.kurumidroid "$base/files/导出任务返回的文件UUID"
```

安装、备份、导入、导出返回 `202` 和 `data.id`。监听 `task.updated`、`task.completed`、`task.failed` 或轮询详情。
任务报告阶段，百分比未知时为 `null`。导入校验 rootfs 校验和，安装成功后才发布配置。下载前等任务完成并取 `file_id`。
最多同时两个任务，同一容器一个，保留最近 128 条任务。最多 8 个临时文件，每个上传或发布文件限制 8 GiB，
输出文件在生成后检查大小，解包和归档期间要预留额外空间。临时文件存放在启动用户的 HOME 私有子目录，1 小时后过期。
文件 ID 和任务状态不跨进程重启保留。

`stats` 事件按需每秒共享采样。CPU 按累计用时差计算，满载单核为 100%，首次采样及重启后首次值为 `null`。
内存、Swap、I/O 以字节计，缺失的控制器和无限额字段返回 `null`。生命周期变化由快照对比产生，短暂状态可能被跳过。

## 内存日志

`/api/v1/logs/` 下的所有接口均需要 Bearer 令牌。历史响应的
`data` 按时间从早到晚列出 `{"id":"…","message":"…"}`。在任一日志路径后加 `/stream`
可订阅 SSE。使用上面的 `api` 函数查询或跟踪日志。

```sh
api "$base/logs/boot"
api "$base/logs/debian/boot"
api "$base/logs/daemon?tail=20"
api -N "$base/logs/boot/stream?tail=0"
api -N "$base/logs/debian/boot/stream"
```

`boot` 从容器启动开始持续收集后台控制台输出。默认返回内存中保留的全部记录，单容器查询按名称筛选。
同名容器的多次启动可能出现在同一次查询中。`daemon` 和原有的 `/containers/{name}/logs` 默认返回最近 200 条。
两类日志各保留最多 4 MiB 文本和 16,384 条记录，超过任一上限就淘汰最旧记录。所有容器共享 `boot` 额度。
API 进程退出（包括 daemon 重启）后历史清空。通道拥塞时可能丢弃日志，monitor 会继续读取 PTY。

可选参数 `tail` 取值 0 到 1000。SSE 默认先发送最近 100 条，`tail=0` 仅跟踪新增记录。
重连时将最后一条记录的 `id` 作为 `Last-Event-ID` 请求头，继续接收 `log` 事件。
游标过期或进程重启后先发送 `reset`，再按 `tail` 返回当前记录。
