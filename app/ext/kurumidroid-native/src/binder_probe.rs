// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-3.0-only

//! Direct Android Binder mutual root-identity probe for the Kurumidroid daemon.

use std::sync::Arc;

use arc_swap::ArcSwapOption;
use rsbinder::{
    BinderResult, Caller, Interface, ParcelFileDescriptor, ProcessState, StatusCode, Strong,
    calling_caller, hub, interface,
};

use crate::bridge::{DirectProbe, effective_uid};

pub(crate) const BINDER_SERVICE: &str = "kurumidroid";
pub(crate) const LEGACY_BINDER_SERVICE: &str = "kurumi.containerd";

#[interface(descriptor = "kurumidroid.IIdentity")]
pub trait IIdentity {
    fn confirm(&self, owner: i32) -> BinderResult<()>;
}

#[interface(descriptor = "kurumidroid.IDaemon")]
pub trait IDaemon {
    fn identify(&self, callback: &Strong<dyn IIdentity>) -> BinderResult<()>;
    fn submit(
        &self,
        request: &ParcelFileDescriptor,
        stdio: &[ParcelFileDescriptor],
    ) -> BinderResult<ParcelFileDescriptor>;
}

mod legacy {
    use rsbinder::{BinderResult, ParcelFileDescriptor, Strong, interface};

    #[interface(descriptor = "kurumi.containerd.IIdentity")]
    pub trait IIdentity {
        fn confirm(&self, owner: i32) -> BinderResult<()>;
    }

    #[interface(descriptor = "kurumi.containerd.IDaemon")]
    pub trait IDaemon {
        fn identify(&self, callback: &Strong<dyn IIdentity>) -> BinderResult<()>;
        fn submit(
            &self,
            request: &ParcelFileDescriptor,
            stdio: &[ParcelFileDescriptor],
        ) -> BinderResult<ParcelFileDescriptor>;
    }
}

fn verify_root_caller(caller: Option<&Caller>) -> BinderResult<i32> {
    match caller {
        Some(Caller::Kernel { uid: 0, pid, .. }) if *pid > 0 => Ok(*pid),
        _ => Err(StatusCode::PermissionDenied.into()),
    }
}

#[derive(Clone, Default)]
struct IdentityCallback(Arc<ArcSwapOption<i32>>);

impl Interface for IdentityCallback {}

impl IdentityCallback {
    fn confirm_owner(&self, owner: i32) -> BinderResult<()> {
        verify_root_caller(calling_caller().as_ref())?;
        if owner <= 1
            || self
                .0
                .compare_and_swap(&None::<Arc<_>>, Some(Arc::new(owner)))
                .is_some()
        {
            return Err(StatusCode::BadValue.into());
        }
        Ok(())
    }
}

impl IIdentity for IdentityCallback {
    fn confirm(&self, owner: i32) -> BinderResult<()> {
        self.confirm_owner(owner)
    }
}

impl legacy::IIdentity for IdentityCallback {
    fn confirm(&self, owner: i32) -> BinderResult<()> {
        self.confirm_owner(owner)
    }
}

/// Verifies local root privilege and probes the Android Binder `"kurumidroid"`
/// (or legacy `"kurumi.containerd"`) service using `IIdentity::confirm`
/// (`Caller::Kernel { uid: 0 }`).
pub(crate) fn probe_daemon() -> Result<Option<DirectProbe>, String> {
    let euid = effective_uid();
    if euid != 0 {
        return Err(format!(
            "direct Binder connection requires root privileges (euid={euid})"
        ));
    }

    ProcessState::init_default().map_err(|e| format!("failed to initialize Binder: {e}"))?;
    if let Some(service) = hub::try_get_interface::<dyn IDaemon>(BINDER_SERVICE)
        .map_err(|e| format!("failed to look up Binder service {BINDER_SERVICE}: {e}"))?
    {
        let identity = IdentityCallback::default();
        service
            .identify(&BnIdentity::new_binder(identity.clone()))
            .map_err(|e| format!("Binder root identity handshake failed: {e}"))?;
        let daemon_pid = *identity.0.load_full().ok_or_else(|| {
            "daemon Binder identity callback did not confirm root owner".to_owned()
        })?;
        return Ok(Some(DirectProbe {
            transport: "binder",
            endpoint: BINDER_SERVICE,
            daemon_pid,
            peer_root_verified: true,
        }));
    }

    let Some(service) = hub::try_get_interface::<dyn legacy::IDaemon>(LEGACY_BINDER_SERVICE)
        .map_err(|e| format!("failed to look up Binder service {LEGACY_BINDER_SERVICE}: {e}"))?
    else {
        return Ok(None);
    };

    let identity = IdentityCallback::default();
    service
        .identify(&legacy::BnIdentity::new_binder(identity.clone()))
        .map_err(|e| format!("legacy Binder root identity handshake failed: {e}"))?;
    let daemon_pid = *identity
        .0
        .load_full()
        .ok_or_else(|| "daemon Binder identity callback did not confirm root owner".to_owned())?;

    Ok(Some(DirectProbe {
        transport: "binder",
        endpoint: LEGACY_BINDER_SERVICE,
        daemon_pid,
        peer_root_verified: true,
    }))
}
