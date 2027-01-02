#!/usr/bin/env python3
# Copyright (C) 2026 Tools-cx-app
# SPDX-License-Identifier: GPL-v3-only

"""Repackage NSH Linux and Android app packages with prebuilt kurumidroid binaries."""

from __future__ import annotations

import argparse
import hashlib
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from pathlib import Path

BUNDLED_LINUX_REL = Path("nsh/assets/bin/kurumidroid")
ANDROID_SIGNATURE_SUFFIXES = (".sf", ".rsa", ".dsa", ".ec", ".sig")


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def run(cmd: list[str], *, check: bool = True) -> subprocess.CompletedProcess[str]:
    result = subprocess.run(cmd, text=True, capture_output=True)
    if check and result.returncode != 0:
        sys.stderr.write(f"Command failed ({result.returncode}): {' '.join(cmd)}\n")
        if result.stdout:
            sys.stderr.write(result.stdout)
        if result.stderr:
            sys.stderr.write(result.stderr)
        raise SystemExit(result.returncode)
    return result


def find_single_app_root(root: Path) -> Path:
    matches = sorted(root.rglob("nsh/bundle.nshc"))
    if len(matches) != 1:
        found = [str(p.relative_to(root)) for p in matches]
        raise SystemExit(
            f"expected exactly one nsh/bundle.nshc under {root}, found {len(matches)}: {found}"
        )
    return matches[0].parent.parent


def install_executable(src: Path, dst: Path) -> None:
    dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(src, dst)
    os.chmod(dst, 0o755)


def repack_tarball(raw_tar: Path, binary: Path, out_tar: Path) -> None:
    expected_sha = sha256_file(binary)
    with tempfile.TemporaryDirectory(prefix="kurumidroid-repack-tar-") as tmp:
        stage = Path(tmp) / "extract"
        stage.mkdir()
        run(["tar", "-xzf", str(raw_tar), "-C", str(stage)])

        app_root = find_single_app_root(stage)
        install_executable(binary, app_root / BUNDLED_LINUX_REL)

        top_entries = sorted(p.name for p in stage.iterdir())
        if not top_entries:
            raise SystemExit(f"extracted tarball {raw_tar} is empty")

        out_tar.parent.mkdir(parents=True, exist_ok=True)
        run(["tar", "-czf", str(out_tar), "-C", str(stage), *top_entries])

    with tarfile.open(out_tar, "r:gz") as tf:
        hits = [
            member
            for member in tf.getmembers()
            if member.isfile()
            and (
                member.name == str(BUNDLED_LINUX_REL)
                or member.name.endswith(f"/{BUNDLED_LINUX_REL}")
            )
        ]
        if len(hits) != 1:
            raise SystemExit(f"missing {BUNDLED_LINUX_REL} in repacked tarball {out_tar}")
        member = hits[0]
        if (member.mode & 0o111) == 0:
            raise SystemExit(f"bundled binary {member.name} in {out_tar} is not executable")
        extracted = tf.extractfile(member)
        assert extracted is not None
        actual_sha = sha256_bytes(extracted.read())
        if actual_sha != expected_sha:
            raise SystemExit(f"checksum mismatch for {member.name} in {out_tar}")

    print(f"Repacked Linux tarball: {out_tar} (bundled {hits[0].name})")


def repack_deb(raw_deb: Path, binary: Path, out_deb: Path) -> None:
    with tempfile.TemporaryDirectory(prefix="kurumidroid-repack-deb-") as tmp:
        stage = Path(tmp) / "deb"
        run(["dpkg-deb", "-R", str(raw_deb), str(stage)])

        app_root = find_single_app_root(stage)
        bundled = app_root / BUNDLED_LINUX_REL
        install_executable(binary, bundled)

        control_path = stage / "DEBIAN" / "control"
        if control_path.is_file():
            total_kib = 0
            for path in stage.rglob("*"):
                if "DEBIAN" in path.relative_to(stage).parts:
                    continue
                if path.is_file() and not path.is_symlink():
                    total_kib += (path.stat().st_size + 1023) // 1024
            control_text = control_path.read_text(encoding="utf-8")
            updated = re.sub(
                r"^Installed-Size:.*$",
                f"Installed-Size: {total_kib}",
                control_text,
                flags=re.MULTILINE,
            )
            if updated != control_text:
                control_path.write_text(updated, encoding="utf-8")

        md5sums_path = stage / "DEBIAN" / "md5sums"
        if md5sums_path.is_file():
            rel = bundled.relative_to(stage).as_posix()
            md5 = hashlib.md5(bundled.read_bytes()).hexdigest()
            lines = [
                line
                for line in md5sums_path.read_text(encoding="utf-8").splitlines()
                if not line.endswith(f"  {rel}")
            ]
            lines.append(f"{md5}  {rel}")
            md5sums_path.write_text("\n".join(sorted(lines)) + "\n", encoding="utf-8")

        out_deb.parent.mkdir(parents=True, exist_ok=True)
        run(["dpkg-deb", "--root-owner-group", "-b", str(stage), str(out_deb)])

    listing = run(["dpkg-deb", "-c", str(out_deb)]).stdout
    expected_suffix = f"/{BUNDLED_LINUX_REL}"
    if not any(
        line.rstrip().endswith(expected_suffix) and "x" in line.split()[0]
        for line in listing.splitlines()
        if line.strip()
    ):
        raise SystemExit(f"missing executable {expected_suffix} in repacked deb {out_deb}")

    print(f"Repacked Linux deb: {out_deb}")


def parse_version_tuple(name: str) -> tuple[int, ...]:
    nums = [int(part) for part in re.findall(r"\d+", name)]
    return tuple(nums) if nums else (0,)


def find_android_build_tool(tool_name: str) -> str:
    for env_var in ("ANDROID_HOME", "ANDROID_SDK_ROOT"):
        sdk = os.environ.get(env_var)
        if not sdk:
            continue
        build_tools = Path(sdk) / "build-tools"
        if not build_tools.is_dir():
            continue
        candidates = sorted(
            (p for p in build_tools.iterdir() if p.is_dir()),
            key=lambda p: parse_version_tuple(p.name),
            reverse=True,
        )
        for version_dir in candidates:
            candidate = version_dir / tool_name
            if candidate.is_file() and os.access(candidate, os.X_OK):
                return str(candidate)
    found = shutil.which(tool_name)
    if found:
        return found
    raise SystemExit(f"Android build tool not found: {tool_name}")


def is_apk_signature_entry(name: str) -> bool:
    if not name.startswith("META-INF/"):
        return False
    rest = name[len("META-INF/") :]
    if "/" in rest:
        return False
    lower = rest.lower()
    return lower == "manifest.mf" or lower.endswith(ANDROID_SIGNATURE_SUFFIXES)


def ensure_keystore(
    keystore: Path | None, key_alias: str, keystore_password: str, tmp_dir: Path
) -> tuple[Path, str, str]:
    if keystore is not None:
        if not keystore.is_file():
            raise SystemExit(f"keystore not found: {keystore}")
        return keystore, key_alias, keystore_password

    default_debug = Path.home() / ".android" / "debug.keystore"
    if default_debug.is_file():
        return default_debug, key_alias, keystore_password

    default_debug.parent.mkdir(parents=True, exist_ok=True)
    generated = default_debug
    keytool = shutil.which("keytool")
    if not keytool:
        raise SystemExit("keytool not found in PATH")
    run(
        [
            keytool,
            "-genkeypair",
            "-noprompt",
            "-keystore",
            str(generated),
            "-storepass",
            keystore_password,
            "-keypass",
            keystore_password,
            "-alias",
            key_alias,
            "-keyalg",
            "RSA",
            "-keysize",
            "2048",
            "-validity",
            "10000",
            "-dname",
            "CN=Android Debug,O=Android,C=US",
        ]
    )
    return generated, key_alias, keystore_password


def verify_extract_native_libs(aapt2: str, apk_path: Path) -> None:
    xmltree = run([aapt2, "dump", "xmltree", str(apk_path), "--file", "AndroidManifest.xml"]).stdout
    for line in xmltree.splitlines():
        if "extractNativeLibs" in line:
            lower = line.lower()
            if re.search(r"=(?:\(type\s+0x12\))?(?:false|0x0)\b", lower):
                raise SystemExit(
                    f"APK {apk_path} has android:extractNativeLibs=false: {line.strip()}"
                )
            return
    raise SystemExit(
        f'APK {apk_path} is missing android:extractNativeLibs="true" in AndroidManifest.xml'
    )


def repack_apk(
    raw_apk: Path,
    binary: Path,
    abi: str,
    out_apk: Path,
    keystore: Path | None,
    key_alias: str,
    keystore_password: str,
) -> None:
    expected_sha = sha256_file(binary)
    target_entry = f"lib/{abi}/libkurumidroid.so"

    zipalign = find_android_build_tool("zipalign")
    apksigner = find_android_build_tool("apksigner")
    aapt2 = find_android_build_tool("aapt2")

    verify_extract_native_libs(aapt2, raw_apk)

    with tempfile.TemporaryDirectory(prefix="kurumidroid-repack-apk-") as tmp:
        tmp_dir = Path(tmp)
        unsigned_apk = tmp_dir / "unsigned.apk"
        aligned_apk = tmp_dir / "aligned.apk"

        with (
            zipfile.ZipFile(raw_apk, "r") as in_zf,
            zipfile.ZipFile(unsigned_apk, "w") as out_zf,
        ):
            for info in in_zf.infolist():
                if is_apk_signature_entry(info.filename) or info.filename == target_entry:
                    continue
                data = in_zf.read(info.filename)
                copied = zipfile.ZipInfo(filename=info.filename, date_time=info.date_time)
                copied.compress_type = info.compress_type
                copied.create_system = info.create_system
                copied.external_attr = info.external_attr
                copied.flag_bits = info.flag_bits & 0x800
                out_zf.writestr(copied, data, compress_type=info.compress_type)

            lib_info = zipfile.ZipInfo(filename=target_entry, date_time=(2026, 1, 1, 0, 0, 0))
            lib_info.compress_type = zipfile.ZIP_DEFLATED
            lib_info.create_system = 3
            lib_info.external_attr = 0o100755 << 16
            out_zf.writestr(lib_info, binary.read_bytes(), compress_type=zipfile.ZIP_DEFLATED)

        align_16k = run([zipalign, "-f", "-p", "-P", "16", "4", str(unsigned_apk), str(aligned_apk)], check=False)
        if align_16k.returncode == 0:
            run([zipalign, "-c", "-p", "-P", "16", "4", str(aligned_apk)])
        else:
            run([zipalign, "-f", "-p", "4", str(unsigned_apk), str(aligned_apk)])
            run([zipalign, "-c", "-p", "4", str(aligned_apk)])

        ks_path, alias, password = ensure_keystore(keystore, key_alias, keystore_password, tmp_dir)
        out_apk.parent.mkdir(parents=True, exist_ok=True)
        run(
            [
                apksigner,
                "sign",
                "--ks",
                str(ks_path),
                "--ks-key-alias",
                alias,
                "--ks-pass",
                f"pass:{password}",
                "--key-pass",
                f"pass:{password}",
                "--out",
                str(out_apk),
                str(aligned_apk),
            ]
        )

    run([apksigner, "verify", "--verbose", str(out_apk)])
    verify_extract_native_libs(aapt2, out_apk)
    with zipfile.ZipFile(out_apk, "r") as zf:
        if target_entry not in zf.namelist():
            raise SystemExit(f"missing {target_entry} in signed APK {out_apk}")
        if sha256_bytes(zf.read(target_entry)) != expected_sha:
            raise SystemExit(f"checksum mismatch for {target_entry} in signed APK {out_apk}")

    print(f"Repacked and signed Android APK: {out_apk} (bundled {target_entry})")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="command", required=True)

    linux_cmd = subparsers.add_parser("linux", help="Inject kurumidroid binary into Linux .tar.gz and .deb")
    linux_cmd.add_argument("--tarball", type=Path, required=True)
    linux_cmd.add_argument("--deb", type=Path, required=True)
    linux_cmd.add_argument("--binary", type=Path, required=True)
    linux_cmd.add_argument("--out-tarball", type=Path, required=True)
    linux_cmd.add_argument("--out-deb", type=Path, required=True)

    apk_cmd = subparsers.add_parser("apk", help="Inject kurumidroid jniLib into Android APK, align, and sign")
    apk_cmd.add_argument("--apk", type=Path, required=True)
    apk_cmd.add_argument("--binary", type=Path, required=True)
    apk_cmd.add_argument("--abi", required=True, choices=("arm64-v8a", "armeabi-v7a", "x86_64"))
    apk_cmd.add_argument("--out-apk", type=Path, required=True)
    apk_cmd.add_argument("--keystore", type=Path, default=None)
    apk_cmd.add_argument("--key-alias", default="androiddebugkey")
    apk_cmd.add_argument("--keystore-password", default="android")

    args = parser.parse_args()
    if not args.binary.is_file() or args.binary.stat().st_size == 0:
        raise SystemExit(f"kurumidroid binary missing or empty: {args.binary}")

    if args.command == "linux":
        repack_tarball(args.tarball, args.binary, args.out_tarball)
        repack_deb(args.deb, args.binary, args.out_deb)
    elif args.command == "apk":
        repack_apk(
            args.apk,
            args.binary,
            args.abi,
            args.out_apk,
            args.keystore,
            args.key_alias,
            args.keystore_password,
        )


if __name__ == "__main__":
    main()
