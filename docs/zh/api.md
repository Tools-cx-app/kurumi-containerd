# HTTP API v1

[简体中文](../zh/api.md) | [English](../en/api.md)

[文档目录](README.md)

CLI 在 daemon 不存在时自动启动它（Linux 使用 Unix socket，Android 使用 Binder）。daemon 启动独立的 Axum 子进程，并在退出时关闭它。
API 使用 daemon 启动时的 `HOME` 查找容器配置，不能通过请求切换注册表。无需单独运行 HTTP 命令。
若端口被占用、令牌文件不安全或启动失败，API 不可用，本地 CLI 仍可使用；检查 `daemon.log`。

## 访问

所有接口都需要 `Authorization: Bearer <token>`。Linux 默认令牌路径是 `/var/kurumi/api.token`，
Android 是 `/dev/kurumi/api.token`。首次启动自动创建，文件权限为 `0600`。请将令牌视作 root 管理权限，
仅在可信设备上使用，不要通过代理公开端口。仅安装或导入可信归档，容器不是安全沙箱。

以下示例在 Linux root shell 中执行，使用标准输入向 curl 传递认证头：

```sh
kurumi-containerd show
api() {
  printf 'Authorization: Bearer %s\n' "$(cat /var/kurumi/api.token)" |
    curl -sS --noproxy '*' -H @- "$@"
}
base=http://127.0.0.1:8080/api/v1
api "$base/containers"
api -X POST "$base/containers/debian/start"
api -N "$base/containers/debian/stats/stream"
```

`listen.port` 和 `listen.token` 写入配置文件顶层；环境变量在 daemon 启动时生效并覆盖
对应的配置值。`daemon-reload` 会停止现有容器并重启 daemon，不要用它做无中断刷新。

| 变量 | 默认值及约束 |
| --- | --- |
| `KURUMI_API_LISTEN` | `127.0.0.1:8080`，仅允许回环 IP |
| `KURUMI_API_TOKEN_FILE` | 不设置时自动生成；自定义文件需已存在、root 私有、单硬链接、32 至 1024 字节可打印非空白 ASCII |
| `KURUMI_API_READ_ONLY` | `false`；设为 `true` 时仅允许 GET 和 HEAD |
| `KURUMI_API_MAX_CONNECTIONS` | `64`，范围 1 至 1024，包括 SSE |
| `KURUMI_API_MAPPINGS` | 预先批准的导入路径别名，如 `data=/srv/data,env=/etc/example.env` |

## 路由

以下路径均以 `/api/v1` 开头。JSON 成功响应为 `{"data":...}`，失败为 `{"error":{"code":"...","message":"..."}}`。
普通请求等待 60 秒，上传最长 1 小时。超时不表示后台操作已取消，重试前先核对状态。

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| GET | `/health`、`/version`、`/daemon/status` | HTTP 存活、程序版本、所属 daemon 是否可用 |
| GET | `/containers`、`/containers/{name}`、`/containers/{name}/pid` | 已注册容器、详情、运行中的 PID |
| POST | `/containers/{name}/start`、`/containers/{name}/stop`、`/containers/{name}/restart` | 后台操作，前台启动配置会被拒绝 |
| POST | `/files` | 原始文件内容，非 multipart，返回 `201` 和 `data.file_id` |
| GET / DELETE | `/files/{id}` | 下载二进制文件或删除文件（204） |
| POST | `/containers/{name}/install` | `{"file_id":"UUID","force":false}`，镜像安装另传 `size_bytes` |
| POST | `/containers/{name}/backup` | 备份已停止容器，`{"format":"zst"}`，也支持 `xz`、`tar`、`zip` |
| POST | `/containers/{name}/export` | 导出已停止容器的配置及 rootfs 为 `.kurumi` |
| POST | `/containers/import/inspect` | `{"file_id":"UUID"}`，校验清单并列出所需映射键 |
| POST | `/containers/import` | `{"file_id":"UUID","name":"copy","mappings":{"mount.0":"data"}}`，可选 `size_bytes`；映射值只能使用预设别名 |
| GET | `/tasks`、`/tasks/{id}`、`/tasks/{id}/stream` | 任务列表、详情和任务 SSE |
| GET | `/stats`、`/stats/stream` | 全部容器资源快照和 SSE |
| GET | `/containers/{name}/stats`、`/containers/{name}/stats/stream` | 单容器资源快照和 SSE |
| GET | `/containers/{name}/logs`、`/containers/{name}/logs/stream` | 后台控制台历史日志和 SSE，查询参数 `tail=0..1000` |
| GET | `/events` | 初始 `snapshot` 以及 `container.started`、`container.stopped`、`container.restarted` |

## 归档与实时数据

```sh
api -T rootfs.tar.zst -X POST "$base/files"
api -H 'Content-Type: application/json' -d '{"file_id":"上传返回的 UUID"}' "$base/containers/debian/install"
api -N "$base/tasks/任务UUID/stream"
api -X POST "$base/containers/debian/export"
api -o debian.kurumi "$base/files/导出任务返回的文件UUID"
```

安装、备份、导入、导出返回 `202` 和 `data.id`。监听 `task.updated`、`task.completed`、`task.failed` 或轮询详情。
任务报告阶段，百分比未知时为 `null`。导入校验 rootfs 校验和，安装成功后才发布配置。下载前等任务完成并取 `file_id`。
最多同时两个任务，同一容器一个，保留最近 128 条任务。最多 8 个临时文件，每个上传或发布文件限制 8 GiB，
输出文件在生成后检查大小，解包和归档期间要预留额外空间。临时文件存放在启动用户的 HOME 私有子目录，1 小时后过期。
文件 ID 和任务状态不跨进程重启保留。

`stats` 事件按需每秒共享采样。CPU 按累计用时差计算，满载单核为 100%，首次采样及重启后首次值为 `null`。
内存、Swap、I/O 以字节计，缺失的控制器和无限额字段返回 `null`。生命周期变化由快照对比产生，短暂状态可能被跳过。
日志只读取共享 `container.log` 中该名称的完整行，历史在最近 4 MiB 内查找。默认历史 200 行，SSE 初始 100 行。
重连时传 `Last-Event-ID` 恢复 `log` 事件，游标失效后接收 `reset`。日志按名称而非 UUID 区分，重用名称会包含旧记录。
