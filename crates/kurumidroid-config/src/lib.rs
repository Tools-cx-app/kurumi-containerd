// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

//! Configuration schema, loading, path resolution, and validation for `Kurumidroid`.

mod config;
mod environment;
mod migration;
mod model;
mod registry;

pub use config::{ConfigError, Result, resolve_container_path, valid_name};
pub use environment::parse_environment;
pub use model::{
    AndroidConfig, BindMount, BinfmtArch, BinfmtConfig, Config, ContainerConfig, IsolationMode,
    ListenConfig, NetworkConfig, NetworkMode, PortForward, Protocol, ResourceConfig, RuntimeConfig,
    SecurityConfig, WebUiConfig,
};
pub use registry::ConfigEntry;
pub use migration::{ExternalPath, PendingImport};

/// Validates a configuration value, including any normalization required by
/// the configuration format.
pub trait Validate {
    /// The error returned when validation fails.
    type Error;

    /// Validates and, where required, normalizes the value.
    ///
    /// # Errors
    ///
    /// Returns the validation error for an invalid value.
    fn validate(&mut self) -> std::result::Result<(), Self::Error>;
}

#[cfg(test)]
#[path = "../tests/unit/tests.rs"]
mod tests;
