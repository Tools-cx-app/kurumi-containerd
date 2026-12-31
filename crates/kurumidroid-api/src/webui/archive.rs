// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    collections::HashMap,
    fs::File,
    io::{self, BufReader, Read as _},
    path::Component,
};

use anyhow::{Context as _, Result, ensure};
use axum::body::Bytes;
use xz2::{bufread::XzDecoder, stream::Stream};

use super::content_type;

pub(super) type Files = HashMap<String, Bytes>;
pub(super) const MAX_DOWNLOAD: u64 = 64 * 1024 * 1024;
const MAX_EXPANDED: u64 = 128 * 1024 * 1024;

/// Parse only public assets into memory. No archive path is used for host I/O.
pub(super) fn read(file: &File) -> Result<Files> {
    let length = file.metadata()?.len();
    ensure!(length <= MAX_DOWNLOAD, "WebUI archive too large");
    let stream = Stream::new_stream_decoder(64 * 1024 * 1024, 0)?;
    let decoder = XzDecoder::new_stream(BufReader::new(file), stream);
    let mut archive = tar::Archive::new(decoder.take(MAX_EXPANDED + 1));
    let mut files = Files::new();
    for (index, entry) in archive.entries()?.enumerate() {
        ensure!(index < 1024, "too many WebUI archive entries");
        let mut entry = entry?;
        let path = entry.path()?;
        ensure!(
            path.components()
                .all(|part| matches!(part, Component::Normal(_))),
            "invalid WebUI archive path"
        );
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            continue;
        }
        ensure!(kind.is_file(), "invalid WebUI archive member");
        let path = path.to_str().context("non-UTF-8 WebUI asset name")?;
        if content_type(path).is_none() {
            continue;
        }
        ensure!(
            (1..=MAX_EXPANDED).contains(&entry.size()),
            "invalid WebUI asset size"
        );
        let path = path.to_owned();
        let size = usize::try_from(entry.size())?;
        let mut bytes = Vec::with_capacity(size);
        entry.read_to_end(&mut bytes)?;
        ensure!(bytes.len() == size, "truncated WebUI asset");
        ensure!(
            files.insert(path, bytes.into()).is_none(),
            "duplicate WebUI asset"
        );
    }
    // tar stops at its end marker, before the xz checksum and stream footer.
    let mut decoder = archive.into_inner();
    io::copy(&mut decoder, &mut io::sink())?;
    ensure!(
        decoder.limit() > 0 && decoder.get_ref().total_in() == length,
        "invalid WebUI stream length"
    );
    for path in [
        "index.html",
        "boot.js",
        "files.js",
        "terminal.js",
        "browser.css",
        "xterm.css",
        "xterm.mjs",
        "addon-fit.mjs",
        "app/manifest.webmanifest",
        "app/favicon.ico",
        "app/icon-180.png",
        "app/icon-192.png",
        "app/icon-512.png",
        "pkg-web/kurumidroid_webui.js",
    ] {
        ensure!(files.contains_key(path), "missing WebUI asset {path}");
    }
    for font in ["/NotoSansSC.otf", "/FiraMono.ttf"] {
        ensure!(
            files.keys().any(|path| path.ends_with(font)),
            "missing WebUI font {font}"
        );
    }
    ensure!(
        files
            .get("pkg-web/kurumidroid_webui_bg.wasm")
            .is_some_and(|wasm| wasm.starts_with(b"\0asm\x01\0\0\0")),
        "invalid WebUI WASM module"
    );
    Ok(files)
}
