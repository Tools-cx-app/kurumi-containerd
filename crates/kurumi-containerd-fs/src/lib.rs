// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

//! Filesystem image mounts and ephemeral `OverlayFS` preparation.
//!
//! Callers own rootfs configuration, archive I/O, lifecycle locking, privilege
//! checks, and mount namespace isolation. Raw OS interfaces live in ABI.

use kurumi_containerd_error as error;
pub use kurumi_containerd_error::{Result, RuntimeError};

pub mod image;
pub mod overlay;
