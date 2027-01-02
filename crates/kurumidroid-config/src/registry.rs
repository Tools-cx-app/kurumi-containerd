// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::{
    ffi::OsString,
    fs,
    ops::Deref,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

use kurumidroid_error::{config::ErrorContext as _, config_ensure as ensure};
use serde::{Deserialize, Serialize};

use crate::{
    Config, ConfigError, ListenConfig, Result,
    config::{lock_document, valid_name, write_document},
};

/// A named container in the shared JSON configuration file.
#[derive(Debug)]
pub struct ConfigEntry {
    pub name: String,
    pub path: PathBuf,
}

impl ConfigEntry {
    /// Selects an explicit registry file path even before the first container is installed.
    /// # Errors
    /// Returns an error for an invalid container name or non-absolute registry path.
    pub fn at_path(path: impl Into<PathBuf>, name: String) -> Result<Self> {
        ensure!(valid_name(&name), "invalid container name");
        let path = path.into();
        ensure!(
            path.is_absolute(),
            "registry path must be a nonempty absolute path"
        );
        Ok(Self { name, path })
    }

    /// Selects a registry location even before the first container is installed.
    /// # Errors
    /// Returns an error for an invalid home directory or container name.
    pub fn in_home(home: &Path, name: String) -> Result<Self> {
        Self::at_path(path_from_home(Some(home.into()))?, name)
    }

    /// Reads the original entry, without expanding paths, defaults or environment files.
    /// # Errors
    /// Returns a registry read or parse error.
    pub fn source(&self) -> Result<Option<serde_json::Value>> {
        Ok(read_install_document(&self.path, true)?
            .containers
            .into_iter()
            .find(|entry| entry["container"]["name"] == self.name))
    }

    /// Validates a single entry, allowing a rootfs awaiting installation.
    /// # Errors
    /// Returns a syntax, schema, path or configuration error.
    pub fn validate_source(&self, source: &str) -> Result<()> {
        let mut config: Config = serde_json::from_str(source)
            .map_err(|error| ConfigError::Invalid(error.to_string()))?;
        ensure!(
            config.container.name == self.name,
            "container.name must match the selected name"
        );
        // A fresh registry may not have its private directory yet. A sibling
        // install target only needs that directory, which the first write creates.
        let target = config
            .container
            .rootfs
            .as_mut()
            .or(config.container.rootfs_image.as_mut());
        if let Some(target) = target {
            ensure!(
                target.file_name().is_some(),
                "expected a rootfs directory or image path"
            );
            if target.file_name() == Some(target.as_os_str())
                && let Some(parent) = self.path.parent()
                && !parent.try_exists()?
            {
                *target = parent
                    .parent()
                    .context("missing registry parent")?
                    .join(&*target);
            }
        }
        config.resolve_paths(&self.path, true)?;
        config.validate_inner(false)
    }

    /// Atomically creates, updates or removes one entry. Returns false when
    /// another writer has changed it since the caller read the original value.
    /// # Errors
    /// Returns validation, locking or persistence errors.
    pub fn edit(&self, previous: Option<&serde_json::Value>, source: Option<&str>) -> Result<bool> {
        ensure!(valid_name(&self.name), "invalid container name");
        ensure!(
            previous.is_some() || source.is_some(),
            "missing configuration"
        );
        let mut updated = if let Some(source) = source {
            self.validate_source(source)
                .map_err(|error| ConfigError::Invalid(error.to_string()))?;
            Some(
                serde_json::from_str::<serde_json::Value>(source)
                    .map_err(|error| ConfigError::Invalid(error.to_string()))?,
            )
        } else {
            None
        };
        let path = registry_for_write(&self.path)?;
        let _lock = lock_document(&path)?;
        let mut document = read_install_document(&path, true)?;
        let index = document
            .iter()
            .position(|entry| entry["container"]["name"] == self.name);
        if index.map(|i| &document[i]) != previous {
            return Ok(false);
        }
        if let Some(entry) = &mut updated {
            let uuid = &mut entry["container"]["uuid"];
            if let Some(old) = previous
                .map(|v| &v["container"]["uuid"])
                .filter(|v| !v.is_null())
            {
                ensure!(
                    uuid.is_null() || uuid == old,
                    "container.uuid cannot change"
                );
                uuid.clone_from(old);
            } else if uuid.is_null() {
                *uuid = uuid::Uuid::new_v4().to_string().into();
            }
            ensure!(
                !document
                    .iter()
                    .any(|other| other["container"]["name"] != self.name
                        && other["container"]["uuid"] == *uuid),
                "duplicate container.uuid"
            );
        }
        match (index, updated) {
            (None, Some(value)) => document.containers.push(value),
            (Some(i), Some(value)) => document.containers[i] = value,
            (Some(i), None) => {
                document.containers.remove(i);
            }
            (None, None) => return Ok(false),
        }
        write_document(&path, &document)?;
        Ok(true)
    }

    /// Loads the entries under the running process's HOME.
    /// # Errors
    /// Returns an error for invalid HOME, JSON, names, or duplicate entries.
    pub fn load_home() -> Result<Vec<Self>> {
        Self::load(&path_from_home(std::env::var_os("HOME"))?)
    }

    /// Loads the API listener settings, using defaults before the first installation.
    /// # Errors
    /// Returns an error for an invalid registry or listener settings.
    pub fn load_listen_home() -> Result<ListenConfig> {
        let path = path_from_home(std::env::var_os("HOME"))?;
        Ok(read_install_document(&path, true)?.listen)
    }

    /// Loads the API listener settings from an explicit registry path, using defaults when absent.
    /// # Errors
    /// Returns an error for an invalid registry or listener settings.
    pub fn load_listen_at(path: &Path) -> Result<ListenConfig> {
        Ok(read_install_document(path, true)?.listen)
    }

    /// Loads the API listener settings under an explicit home directory, using defaults before installation.
    /// # Errors
    /// Returns an error for an invalid home directory, registry, or listener settings.
    pub fn load_listen_in_home(home: &Path) -> Result<ListenConfig> {
        Self::load_listen_at(&path_from_home(Some(home.into()))?)
    }

    /// Lists available entries, allowing a fresh or empty registry.
    /// # Errors
    /// Returns errors for invalid HOME, malformed registries or I/O failures.
    pub fn list_home() -> Result<Vec<Self>> {
        let path = path_from_home(std::env::var_os("HOME"))?;
        Self::list_at(&path)
    }

    /// Lists available entries from an explicit registry path, allowing a fresh or empty registry.
    /// # Errors
    /// Returns errors for malformed registries or I/O failures.
    pub fn list_at(path: &Path) -> Result<Vec<Self>> {
        Self::entries(path, &read_install_document(path, true)?)
    }

    /// Lists available entries under an explicit home directory, allowing a fresh or empty registry.
    /// # Errors
    /// Returns errors for invalid home directory, malformed registries, or I/O failures.
    pub fn list_in_home(home: &Path) -> Result<Vec<Self>> {
        Self::list_at(&path_from_home(Some(home.into()))?)
    }

    /// Selects an install target under HOME, creating a default entry when absent.
    /// New entries use NAME (or `default`) and a sibling NAME.rootfs or NAME.img.
    /// # Errors
    /// Returns an error for invalid registries, ambiguous names, or failed writes.
    pub fn prepare_install_home(name: Option<&str>, image: bool) -> Result<Self> {
        Self::prepare_install(&path_from_home(std::env::var_os("HOME"))?, name, image)
    }

    /// Selects an install target under an explicit home directory, creating a default entry when absent.
    /// # Errors
    /// Returns an error for an invalid home directory, registry, ambiguous name, or failed write.
    pub fn prepare_install_in_home(home: &Path, name: Option<&str>, image: bool) -> Result<Self> {
        Self::prepare_install(&path_from_home(Some(home.into()))?, name, image)
    }

    fn prepare_install(path: &Path, name: Option<&str>, image: bool) -> Result<Self> {
        let persistent_path = registry_for_write(path)?;
        let _lock = lock_document(&persistent_path)?;
        let mut document = read_install_document(&persistent_path, true)?;
        let name = match name {
            Some(name) => name,
            None if document.containers.is_empty() => "default",
            None => {
                let index = select_document(&document.containers, None)?;
                return Ok(Self {
                    name: document.containers[index]["container"]["name"]
                        .as_str()
                        .context("missing container.name")?
                        .to_owned(),
                    path: path.to_owned(),
                });
            }
        };
        ensure!(valid_name(name), "invalid container name: {name}");
        if !document
            .containers
            .iter()
            .any(|entry| entry["container"]["name"] == name)
        {
            let mut entry = serde_json::json!({
                "runtime": {},
                "container": {"name": name, "uuid": uuid::Uuid::new_v4().to_string()}
            });
            let (field, extension) = if image {
                ("rootfs_image", "img")
            } else {
                ("rootfs", "rootfs")
            };
            entry["container"][field] = format!("{name}.{extension}").into();
            document.containers.push(entry);
            write_document(&persistent_path, &document)?;
        }
        Ok(Self {
            name: name.to_owned(),
            path: path.to_owned(),
        })
    }

    /// Lists entries without validating individual container settings.
    /// # Errors
    /// Returns an error if the registry or its names are invalid.
    pub fn load(path: &Path) -> Result<Vec<Self>> {
        Self::entries(path, &read_document(path)?.containers)
    }

    fn entries(path: &Path, document: &[serde_json::Value]) -> Result<Vec<Self>> {
        document
            .iter()
            .map(|entry| {
                Ok(Self {
                    name: entry["container"]["name"]
                        .as_str()
                        .context("missing container.name")?
                        .to_owned(),
                    path: path.to_owned(),
                })
            })
            .collect()
    }

    /// Selects the sole entry, or matches the exact container name.
    /// # Errors
    /// Returns an error for unknown names or ambiguous selection.
    pub fn select<'a>(entries: &'a [Self], name: Option<&str>) -> Result<&'a Self> {
        match (entries, name) {
            ([entry], None) => Ok(entry),
            (_, Some(name)) => entries
                .iter()
                .find(|entry| entry.name == name)
                .with_context(|| format!("no container named {name}")),
            (_, None) => Err(ConfigError::Invalid(
                "multiple containers require --name".to_owned(),
            )),
        }
    }

    /// Loads this container without writing the source file.
    /// # Errors
    /// Returns an error for invalid settings or missing host resources.
    pub fn load_config(&self) -> Result<Config> {
        Config::load_selected(&self.path, Some(&self.name), false)
    }

    /// Resolves and validates the source while retaining the original inline environment
    /// and hostname, before defaults or host environment files are merged for execution.
    /// # Errors
    /// Returns an error if the selected configuration or its source paths are invalid.
    pub fn load_for_export(&self) -> Result<Config> {
        let config = Config::read_resolved(&self.path, Some(&self.name), false)?;
        config.clone().validate()?;
        Ok(config)
    }

    /// Loads this container, allowing a missing rootfs target.
    /// # Errors
    /// Returns an error for invalid settings or target paths.
    pub fn load_for_install(&self) -> Result<Config> {
        Config::load_selected(&self.path, Some(&self.name), true)
    }

    /// Loads this container and atomically persists its UUID when absent.
    /// # Errors
    /// Returns an error for invalid settings or a failed persistent write.
    pub fn load_persistent(&self) -> Result<Config> {
        Config::load_persistent_selected(&self.path, Some(&self.name))
    }
}

#[derive(Debug, PartialEq, Serialize)]
pub(crate) struct RegistryDocument {
    pub(crate) listen: ListenConfig,
    pub(crate) containers: Vec<serde_json::Value>,
}

impl Deref for RegistryDocument {
    type Target = [serde_json::Value];

    fn deref(&self) -> &Self::Target {
        &self.containers
    }
}

impl PartialEq<Vec<serde_json::Value>> for RegistryDocument {
    fn eq(&self, other: &Vec<serde_json::Value>) -> bool {
        self.containers == *other
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ParsedRegistryDocument {
    #[serde(default)]
    listen: ListenConfig,
    containers: Vec<serde_json::Value>,
}

pub(crate) fn read_document(path: &Path) -> Result<RegistryDocument> {
    read_install_document(path, false)
}

pub(crate) fn read_install_document(path: &Path, installing: bool) -> Result<RegistryDocument> {
    let source = match fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) if installing && error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(RegistryDocument {
                listen: ListenConfig::default(),
                containers: Vec::new(),
            });
        }
        Err(error) => {
            return Err(error).with_context(|| format!("failed to read config {}", path.display()));
        }
    };
    let mut value: serde_json::Value =
        serde_json::from_str(&source).map_err(|source| ConfigError::Context {
            context: format!("failed to parse JSON config {}", path.display()),
            source: Box::new(source),
        })?;
    let document = match value {
        serde_json::Value::Array(containers) => RegistryDocument {
            listen: ListenConfig::default(),
            containers,
        },
        serde_json::Value::Object(_) => {
            // Older versions wrote listen.webui even with default settings.
            if let Some(serde_json::Value::Object(listen)) = value.get_mut("listen") {
                listen.remove("webui");
            }
            let parsed: ParsedRegistryDocument =
                serde_json::from_value(value).map_err(|source| ConfigError::Context {
                    context: format!("failed to parse JSON config {}", path.display()),
                    source: Box::new(source),
                })?;
            RegistryDocument {
                listen: parsed.listen,
                containers: parsed.containers,
            }
        }
        _ => {
            return Err(ConfigError::Invalid(
                "config must be an object or array".into(),
            ));
        }
    };
    ensure!(
        installing || !document.containers.is_empty(),
        "config {} must not be empty",
        path.display()
    );
    let mut names = std::collections::HashSet::new();
    for entry in &document.containers {
        let name = entry
            .get("container")
            .and_then(|container| container.get("name"))
            .and_then(serde_json::Value::as_str)
            .context("each JSON entry requires container.name")?;
        ensure!(
            valid_name(name),
            "container name may contain only ASCII letters, digits, '.', '_' and '-' (1–128 characters, excluding '.' and '..')"
        );
        ensure!(
            names.insert(name),
            "config {}: container names must be unique",
            path.display()
        );
    }
    Ok(document)
}

pub(crate) fn select_document(entries: &[serde_json::Value], name: Option<&str>) -> Result<usize> {
    match (entries, name) {
        ([_], None) => Ok(0),
        (_, Some(name)) => entries
            .iter()
            .position(|entry| entry["container"]["name"] == name)
            .with_context(|| format!("no container named {name}")),
        (_, None) => Err(ConfigError::Invalid(
            "multiple containers require --name".to_owned(),
        )),
    }
}

pub(crate) fn registry_for_write(path: &Path) -> Result<PathBuf> {
    let parent = path.parent().context("config path has no parent")?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)?;
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(path.canonicalize()?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(parent
            .canonicalize()?
            .join(path.file_name().context("config path has no filename")?)),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn path_from_home(home: Option<OsString>) -> Result<PathBuf> {
    let home = PathBuf::from(home.context("HOME is not set; cannot locate configuration")?);
    ensure!(home.is_absolute(), "HOME must be a nonempty absolute path");
    Ok(home.join(".kurumidroid/config.json"))
}

#[cfg(test)]
#[path = "../tests/unit/registry/tests.rs"]
mod tests;
