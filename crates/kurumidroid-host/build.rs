// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::env;

fn main() {
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    println!("cargo:rustc-env=KURUMIDROID_QEMU_HOST={arch}");
    println!("cargo:rerun-if-changed=../../prebuilt/qemu");
}
