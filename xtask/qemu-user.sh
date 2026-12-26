#!/usr/bin/env bash
# Copyright (C) 2026 Tools-cx-app
# SPDX-License-Identifier: GPL-v3-only

set -euo pipefail

host=${1:?expected host architecture: x86_64, aarch64, arm, x86 or riscv64}
case "$host" in
    x86_64) platform=linux/amd64 ;;
    aarch64) platform=linux/arm64 ;;
    arm) platform=linux/arm/v7 ;;
    x86) platform=linux/386 ;;
    riscv64) platform=linux/riscv64 ;;
    *) echo "Unsupported QEMU host: $host" >&2; exit 1 ;;
esac

builder=e29e7d72c9672c8c8bf846655ab149b50e1a62bd
qemu=2e7e8b7eae85ad523378eefefd03bfa7fbbe92f4
output=prebuilt/qemu
mkdir -p "$output"
work=$(mktemp -d "$output/.build-XXXXXXXX")
cache_dir=${QEMU_BUILDX_CACHE_DIR:-}
cache_dir_new=
cleanup() {
    rm -rf -- "$work"
    if [[ -n $cache_dir_new ]]; then
        rm -rf -- "$cache_dir_new"
    fi
}
trap cleanup EXIT

cache_args=()
if [[ -n $cache_dir ]]; then
    cache_dir_new="$cache_dir.new"
    mkdir -p "$cache_dir"
    rm -rf -- "$cache_dir_new"
    cache_args+=(--cache-from "type=local,src=$cache_dir")
    cache_args+=(--cache-to "type=local,dest=$cache_dir_new,mode=max")
fi

git init -q "$work/builder"
git -C "$work/builder" fetch --depth=1 https://github.com/tonistiigi/binfmt.git "$builder"
git -C "$work/builder" checkout -q --detach FETCH_HEAD
git -C "$work/builder" apply < xtask/qemu-user.patch

docker buildx build --platform "$platform" --target binaries \
    --build-arg "QEMU_VERSION=$qemu" --output "type=local,dest=$work/bin" \
    "${cache_args[@]}" \
    "$work/builder"
if [[ -n $cache_dir ]]; then
    rm -rf -- "$cache_dir"
    mv -- "$cache_dir_new" "$cache_dir"
fi
if [[ -d "$output/$host" ]]; then
    mv "$output/$host" "$work/previous"
fi
mv "$work/bin" "$output/$host"
