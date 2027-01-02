# Android root module

[简体中文](../zh/android-module.md) | [English](../en/android-module.md)

[Documentation](README.md)

## Requirements and installation

Install `kurumidroid-<version>-android-module.zip` through Magisk,
KernelSU or APatch Manager, then reboot. Android 10 (API 29) or newer and a working
`timeout` command are required. The ZIP contains `arm64-v8a`, `armeabi-v7a`,
`x86_64` and `x86` binaries; installation selects the device architecture.

The module provides the privileged CLI and boot script. Container operations
still require a kernel with the namespace, mount and resource features they use.
Run only trusted rootfs images and commands. For interactive management on
Android, you can also install the companion native APK (`com.hutao.kurumidroid`,
built for `arm64-v8a`, `armeabi-v7a`, and `x86_64`), which bundles
`libkurumidroid.so` and connects over root-verified Android Binder to either the
module's running daemon or an auto-started daemon in the app data directory.

The CLI uses `rsbinder` to reach the `kurumidroid` service (with root-verified
fallback to the pre-rename `kurumi.containerd` service if containers are still
running there). The root domain
must be able to use Binder, register and find the service in Android ServiceManager,
and transfer file descriptors. This is independent of exposing Binder to containers.
As root, run `kurumidroid show` followed by `service check kurumidroid`.
If registration fails, check CLI diagnostics and SELinux denials.
Reboot when upgrading from the Unix socket daemon so the old instance releases its lock.

## Persistent files and commands

The module keeps persistent data outside its installation directory:

```text
/data/adb/kurumidroid/
├── .kurumidroid/config.json
├── autostart.txt
└── tmp/
```

Create `config.json` with complete container entries using the
[configuration reference](configuration.md). The installer creates the private
directories and an initial `autostart.txt`, but does not generate a container
configuration or install a rootfs. Persistent directories must not be symlinks.

From a root shell, use the wrapper:

```sh
/data/adb/modules/kurumidroid/bin/kurumidroid check
/data/adb/modules/kurumidroid/bin/kurumidroid --name debian info
```

The wrapper sets `HOME=/data/adb/kurumidroid` and `TMP`/`TMPDIR` to its
`tmp` directory. `KURUMIDROID_HOME` overrides this persistent base for
the wrapper and boot script. Use the same base when editing configuration.
The convenience `system/bin/kurumidroid` entry is available when the
root manager supports system mounting; otherwise use the full module path.

## Boot startup

Put one exact JSON `container.name` per line in `autostart.txt`. Blank lines
and lines starting with `#` are ignored:

```text
debian
alpine
```

Set `container.foreground` to `false` for every autostart entry. After
`sys.boot_completed=1`, the script processes entries in order, checks whether
each container is already running, and starts stopped containers in the
background. Each CLI attempt has a 120-second timeout. The script reports each failure and
continues with the next entry.

While the API is running, read diagnostics from the script's `pid` and `start`
commands at `/api/v1/logs/daemon` and background consoles at `/api/v1/logs/boot`.
See the [HTTP API guide](api.md).

## Stop or disable startup

Stop a container from a root shell:

```sh
/data/adb/modules/kurumidroid/bin/kurumidroid --name debian stop
```

Removing its line from `autostart.txt` affects future boot attempts. Disabling
the module in the root manager disables boot startup; use `stop` explicitly
to stop a running container. Save `config.json` separately when backing up
rootfs data. Optional storage, GPU, Binder and socket integration is described
in the [configuration reference](configuration.md#android-integration).
