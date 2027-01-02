// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    kurumidroid_webui_lib::run();
}
