// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use super::*;

#[tokio::test]
async fn failed_sample_restores_the_previous_cache_for_all_waiters() {
    let app = crate::Server::new(Client::for_parent(), [0; 32], true, vec![], "/".into());
    let before = app.monitor.0.load_full();
    app.workers.close();
    let (first, second) = tokio::join!(snapshot(&app), snapshot(&app));
    for result in [first, second] {
        assert!(matches!(result, Err(error) if error.0 == Error::BUSY.0));
    }
    assert!(Arc::ptr_eq(&before, &app.monitor.0.load()));
}

#[test]
fn metrics_distinguish_unavailable_from_zero() {
    let mut usage = ResourceUsage::default();
    let missing = metric("app", &usage, None, None);
    assert_eq!(missing["active"], false);
    assert!(missing["cpu"]["usage_percent"].is_null());
    assert!(missing["memory"]["usage_bytes"].is_null());
    usage.memory_bytes = Some(25);
    usage.memory_limit = Some(100);
    usage.swap_bytes = Some(0);
    let running = metric("app", &usage, Some(150.0), Some(42));
    assert_eq!(running["active"], true);
    assert_eq!(running["cpu"]["usage_percent"], 150.0);
    assert_eq!(running["memory"]["usage_percent"], 25.0);
    assert_eq!(running["swap"]["usage_bytes"], 0);

    usage.memory_bytes = Some(0);
    let idle = metric("app", &usage, Some(0.0), Some(42));
    assert_eq!(idle["memory"]["usage_percent"], 0.0);

    usage.memory_limit = Some(0);
    let zero_limit = metric("app", &usage, Some(0.0), Some(42));
    assert!(zero_limit["memory"]["usage_percent"].is_null());
}
