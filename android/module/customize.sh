#!/system/bin/sh
# Copyright (C) 2026 Tools-cx-app
# SPDX-License-Identifier: GPL-v3-only

# Sourced by the manager after default extraction and permission setup.
[ "$BOOTMODE" = true ] || abort "Install from Magisk, KernelSU or APatch Manager."
[ "$API" -ge 29 ] || abort "Android API 29 or newer is required for Binder IPC."
case "$ARCH" in
  arm64) abi=arm64-v8a ;;
  arm) abi=armeabi-v7a ;;
  x64) abi=x86_64 ;;
  x86) abi=x86 ;;
  *) abort "Unsupported architecture: $ARCH" ;;
esac
timeout_path=$(command -v timeout 2>/dev/null)
[ -n "$timeout_path" ] && [ -x "$timeout_path" ] || abort "Missing timeout command."
if [ -d "$MODPATH/binaries" ]; then
  [ -f "$MODPATH/binaries/$abi/kurumidroid" ] || abort "Missing binary: $abi"
  mv "$MODPATH/binaries/$abi/kurumidroid" "$MODPATH/bin/kurumidroid.bin" || abort "Cannot install binary."
  rm -rf "$MODPATH/binaries"
fi
[ -f "$MODPATH/bin/kurumidroid.bin" ] || abort "Missing runtime binary."
set_perm "$MODPATH/bin/kurumidroid.bin" 0 0 0755
set_perm "$MODPATH/bin/kurumidroid" 0 0 0755
set_perm "$MODPATH/system/bin/kurumidroid" 0 0 0755
set_perm "$MODPATH/service.sh" 0 0 0755
data=${KURUMIDROID_HOME:-/data/adb/kurumidroid}
umask 077
[ ! -L "$data" ] || abort "Persistent directory must not be a symlink."
[ ! -L "$data/.kurumidroid" ] || abort "Persistent state directory must not be a symlink."
mkdir -p "$data/.kurumidroid" || abort "Cannot create persistent directory."
set_perm "$data" 0 0 0700
set_perm "$data/.kurumidroid" 0 0 0700
if [ ! -e "$data/autostart.txt" ]; then
  printf '# One registered container name per line. Use foreground = false.\n' > "$data/autostart.txt"
fi
ui_print "Installed $abi. Persistent HOME: $data"
ui_print "Configure .kurumidroid/config.json and autostart.txt under that HOME."
