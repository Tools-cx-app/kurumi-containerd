// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

#![cfg(target_arch = "wasm32")]

mod api;
mod app;
mod components;
mod pages;
mod state;

#[allow(dead_code, unused_imports, clippy::all)]
mod res {
    include!(concat!(env!("OUT_DIR"), "/tessera_assets.rs"));
}

use tessera_components::fonts::{Font, Fonts};
use tessera_i18n::langid;
use tessera_ui::{
    EntryPoint,
    renderer::{TesseraConfig, WebConfig},
};
use wasm_bindgen::prelude::*;

#[tessera_ui::entry]
pub fn run() -> EntryPoint {
    let language = web_sys::window()
        .unwrap()
        .navigator()
        .language()
        .unwrap_or_default();
    let locale = if language.starts_with("zh") {
        langid!("zh")
    } else {
        langid!("en")
    };
    EntryPoint::new(app::root)
        .config(TesseraConfig {
            web: WebConfig::default().with_canvas_id(env!("CARGO_CRATE_NAME")),
            ..res::application()
        })
        .package(res::i18n().locale(locale))
        .package(tessera_components::ComponentsPackage)
        .package(Fonts(&[
            Font {
                asset: res::NOTOSANSSC_OTF,
                family: "Noto Sans SC",
                fallback: &[(0x3000, 0x9fff), (0xff01, 0xff5e)],
                coverage: &[],
            },
            Font {
                asset: res::FIRAMONO_TTF,
                family: "Fira Mono",
                fallback: &[],
                coverage: &[],
            },
        ]))
}

#[wasm_bindgen(start)]
pub fn start() -> Result<(), JsValue> {
    run()
        .run_web()
        .map_err(|err| JsValue::from_str(&err.to_string()))
}
