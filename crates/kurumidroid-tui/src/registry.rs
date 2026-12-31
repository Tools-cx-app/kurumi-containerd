// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use kurumidroid_config::ConfigEntry;
use kurumidroid_error::Result;
use kurumidroid_runtime::ContainerInfo;

pub(super) struct Entry {
    pub(super) config: ConfigEntry,
    pub(super) info: Result<ContainerInfo>,
    pub(super) foreground: bool,
    pub(super) install_ready: bool,
}
