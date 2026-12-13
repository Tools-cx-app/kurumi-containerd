#!/usr/bin/env bash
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
trap 'rm -rf -- "$work"' EXIT

git init -q "$work/builder"
git -C "$work/builder" fetch --depth=1 https://github.com/tonistiigi/binfmt.git "$builder"
git -C "$work/builder" checkout -q --detach FETCH_HEAD
git -C "$work/builder" apply < xtask/qemu-user.patch

docker buildx build --no-cache --platform "$platform" --target binaries \
    --build-arg "QEMU_VERSION=$qemu" --output "type=local,dest=$work/bin" \
    "$work/builder"
if [[ -d "$output/$host" ]]; then
    mv "$output/$host" "$work/previous"
fi
mv "$work/bin" "$output/$host"
