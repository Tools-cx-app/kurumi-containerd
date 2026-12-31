// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    fs::{self, File},
    io::{self, Read as _, Seek as _},
    os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context as _, Result, ensure};
use axum::body::Bytes;
use kurumidroid_abi::{
    fs::{OPEN_NOFOLLOW, OPEN_NONBLOCK},
    process::effective_uid,
};
use reqwest::{Client, Response, StatusCode, header};
use sha2::{Digest as _, Sha256};
use tokio::{
    fs as async_fs,
    io::{AsyncSeekExt as _, AsyncWriteExt as _},
    sync::OnceCell,
    task,
};

use super::archive::{self, Files, MAX_DOWNLOAD};

// Match the release tag and archive produced by xtask without pinning a
// version in the user's registry when it is rewritten.
const RELEASE_URL: &str = concat!(
    "https://github.com/Tools-cx-app/kurumidroid/releases/download/v",
    env!("CARGO_PKG_VERSION"),
    "/kurumidroid-",
    env!("CARGO_PKG_VERSION"),
    "-webui.tar.xz",
);

pub(super) struct Remote {
    url: String,
    cache: PathBuf,
    files: OnceCell<Files>,
}

impl Remote {
    pub(super) fn new(home: &Path, url: &str) -> Self {
        let url = if url.is_empty() { RELEASE_URL } else { url };
        let key = hex::encode(Sha256::digest(url.as_bytes()));
        Self {
            url: url.to_owned(),
            cache: home.join(".kurumidroid/webui").join(key),
            files: OnceCell::new(),
        }
    }

    pub(super) async fn get(&self, path: &str) -> Result<Option<Bytes>> {
        // Concurrent requests share the first load. A failed or cancelled load
        // leaves the cell empty so the next request resumes the partial file.
        let files = self.files.get_or_try_init(|| self.load()).await?;
        Ok(files.get(path).cloned())
    }

    async fn load(&self) -> Result<Files> {
        let cache = self.cache.clone();
        let prepared = task::spawn_blocking(move || prepare(&cache)).await??;
        let (mut part, mut tag_file, saved) = match prepared {
            Prepared::Cached(files) => return Ok(files),
            Prepared::Partial { file, tag, saved } => (
                async_fs::File::from_std(file),
                async_fs::File::from_std(tag),
                saved,
            ),
        };
        let offset = part.metadata().await?.len();
        let (mut response, range) = request(&self.url, offset, &saved).await?;
        let total = range.or_else(|| response.content_length());
        ensure!(
            total.is_none_or(|size| size <= MAX_DOWNLOAD),
            "WebUI archive too large"
        );
        ensure!(
            response
                .headers()
                .get(header::CONTENT_ENCODING)
                .is_none_or(|value| value == "identity"),
            "unsupported WebUI content encoding"
        );
        if range.is_none() {
            // Range was ignored, or If-Range selected a newer representation.
            part.set_len(0).await?;
            part.rewind().await?;
            let tag = validator(response.headers()).unwrap_or_default();
            tag_file.set_len(0).await?;
            tag_file.rewind().await?;
            tag_file.write_all(tag.as_bytes()).await?;
            tag_file.flush().await?;
        }
        drop(tag_file);
        let mut written = range.map_or(0, |_| offset);
        loop {
            let chunk = response.chunk().await;
            if !matches!(chunk, Ok(Some(_))) {
                // Flush outstanding Tokio writes even on a premature disconnect.
                part.flush().await?;
            }
            let Some(bytes) = chunk.map_err(reqwest::Error::without_url)? else {
                break;
            };
            written += bytes.len() as u64;
            ensure!(
                written <= total.unwrap_or(MAX_DOWNLOAD),
                "WebUI response exceeds its size limit"
            );
            part.write_all(&bytes).await?;
        }
        ensure!(
            total.is_none_or(|size| written == size),
            "incomplete WebUI download"
        );
        part.sync_all().await?;
        let mut file = part.into_std().await;
        let cache = self.cache.clone();
        task::spawn_blocking(move || {
            file.rewind()?;
            let partial = cache.with_extension("part");
            let files = match archive::read(&file) {
                Ok(files) => files,
                Err(error) => {
                    fs::remove_file(partial)?;
                    return Err(error);
                }
            };
            fs::rename(partial, cache.with_extension("tar.xz"))?;
            let _ = fs::remove_file(cache.with_extension("validator"));
            Ok(files)
        })
        .await?
    }
}

enum Prepared {
    Cached(Files),
    Partial {
        file: File,
        tag: File,
        saved: String,
    },
}

fn prepare(cache: &Path) -> Result<Prepared> {
    let directory = cache.parent().context("missing WebUI cache directory")?;
    for path in [
        directory.parent().context("missing registry directory")?,
        directory,
    ] {
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(path)?;
        let metadata = fs::symlink_metadata(path)?;
        ensure!(
            metadata.is_dir() && metadata.uid() == effective_uid() && metadata.mode() & 0o022 == 0,
            "untrusted WebUI cache directory"
        );
    }
    let complete = cache.with_extension("tar.xz");
    match File::options()
        .read(true)
        .custom_flags(OPEN_NOFOLLOW | OPEN_NONBLOCK)
        .open(&complete)
    {
        Ok(file) => {
            check_file(&file)?;
            match archive::read(&file) {
                Ok(files) => return Ok(Prepared::Cached(files)),
                Err(error) => {
                    tracing::warn!(%error, "discarding invalid WebUI cache");
                    fs::remove_file(complete)?;
                }
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => (),
        Err(error) => return Err(error.into()),
    }
    let mut file = open_private(&cache.with_extension("part"))?;
    file.try_lock()
        .context("WebUI archive download already in progress")?;
    file.seek(io::SeekFrom::End(0))?;
    let mut tag = open_private(&cache.with_extension("validator"))?;
    let mut saved = String::new();
    (&mut tag).take(8192).read_to_string(&mut saved)?;
    Ok(Prepared::Partial { file, tag, saved })
}

fn open_private(path: &Path) -> Result<File> {
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(OPEN_NOFOLLOW | OPEN_NONBLOCK)
        .open(path)?;
    check_file(&file)?;
    Ok(file)
}

fn check_file(file: &File) -> Result<()> {
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file()
            && metadata.uid() == effective_uid()
            && metadata.nlink() == 1
            && metadata.mode().trailing_zeros() >= 6,
        "untrusted WebUI cache file"
    );
    Ok(())
}

fn validator(headers: &header::HeaderMap) -> Option<&str> {
    headers
        .get(header::ETAG)
        .and_then(|tag| tag.to_str().ok())
        .filter(|tag| tag.starts_with('"') && tag.ends_with('"'))
        .or_else(|| headers.get(header::LAST_MODIFIED)?.to_str().ok())
}

/// A suffix response must start at the first missing byte. Never append a
/// mismatched range or a different representation to the partial archive.
fn suffix_length(response: &Response, offset: u64, saved: Option<&str>) -> Option<u64> {
    let headers = response.headers();
    if let (Some(old), Some(new)) = (saved, validator(headers))
        && old != new
    {
        return None;
    }
    let value = headers.get(header::CONTENT_RANGE)?.to_str().ok()?;
    let (range, total) = value.strip_prefix("bytes ")?.split_once('/')?;
    let (start, end) = range.split_once('-')?;
    let total: u64 = total.parse().ok()?;
    (start.parse::<u64>().ok()? == offset
        && offset < total
        && end.parse::<u64>().ok()?.checked_add(1)? == total
        && response
            .content_length()
            .is_none_or(|len| len == total - offset))
    .then_some(total)
}

async fn request(url: &str, offset: u64, saved: &str) -> Result<(Response, Option<u64>)> {
    let client = Client::builder()
        .user_agent(concat!("kurumidroid/", env!("CARGO_PKG_VERSION")))
        .no_proxy()
        .referer(false)
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() > 5 || attempt.url().scheme() != "https" {
                attempt.stop()
            } else {
                attempt.follow()
            }
        }))
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(30))
        .timeout(Duration::from_secs(600))
        .build()?;
    let get = || client.get(url).header(header::ACCEPT_ENCODING, "identity");
    let saved = (!saved.is_empty()).then_some(saved);
    if offset > 0 && offset <= MAX_DOWNLOAD {
        let mut request = get().header(header::RANGE, format!("bytes={offset}-"));
        if let Some(tag) = saved {
            request = request.header(header::IF_RANGE, tag);
        }
        let response = request.send().await.map_err(reqwest::Error::without_url)?;
        match response.status() {
            StatusCode::OK => return Ok((response, None)),
            StatusCode::PARTIAL_CONTENT => {
                if let Some(total) = suffix_length(&response, offset, saved) {
                    return Ok((response, Some(total)));
                }
            }
            StatusCode::RANGE_NOT_SATISFIABLE => (),
            status => anyhow::bail!("WebUI resume failed with {status}"),
        }
    }
    let response = get().send().await.map_err(reqwest::Error::without_url)?;
    ensure!(
        response.status() == StatusCode::OK,
        "WebUI download failed with {}",
        response.status()
    );
    Ok((response, None))
}

#[cfg(test)]
#[path = "../../tests/unit/webui/download/tests.rs"]
mod tests;
