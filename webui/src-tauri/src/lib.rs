// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

mod api;

/// Launches the Tauri desktop or mobile application.
///
/// # Panics
/// Panics if the Tauri application fails to initialize or run.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(api::ApiState::new())
        .setup(|app| {
            if cfg!(debug_assertions) {
                app.handle().plugin(
                    tauri_plugin_log::Builder::default()
                        .level(log::LevelFilter::Info)
                        .build(),
                )?;
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            api::api_request,
            api::api_sse_open,
            api::api_sse_close,
            api::api_upload_start,
            api::api_upload_chunk,
            api::api_upload_finish,
            api::api_upload_cancel,
            api::api_download_save,
            api::api_download_cancel,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
