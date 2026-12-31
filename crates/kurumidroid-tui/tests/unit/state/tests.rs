// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use super::*;

#[test]
fn reverse_form_navigation_wraps_and_clears_confirmation() {
    let mut state = UiState::new(vec![]);
    state.open(ActionKind::Install);
    state.confirming = true;
    state.previous_field();
    assert_eq!(state.field, 2);
    assert!(!state.confirming);
    state.previous_field();
    assert_eq!(state.field, 1);
}

#[test]
fn reload_preserves_selected_name() {
    let mut state = UiState::new(vec!["one".into(), "two".into()]);
    state.selected = 1;
    state.reload(vec!["two".into(), "three".into()]);
    assert_eq!(state.selected_name(), Some("two"));
}

#[test]
fn cancelled_form_cannot_dispatch() {
    let mut state = UiState::new(vec!["one".into()]);
    state.open(ActionKind::Install);
    state.cancel();
    assert!(state.submit().is_err());
}

#[test]
fn package_forms_dispatch_without_selecting_an_import_target() {
    let mut state = UiState::new(vec![]);
    state.open(ActionKind::Inspect);
    assert!(state.submit().is_err());
    state.fields[0] = "file name.kurumidroid".into();
    assert_eq!(
        state.submit().unwrap().unwrap().args("unrelated"),
        ["import", "file name.kurumidroid", "--inspect"]
    );
    state.open(ActionKind::Import);
    state.fields = [
        "file name.kurumidroid",
        "copy",
        "4G",
        "mount.0=/data/files here",
    ]
    .map(String::from)
    .to_vec();
    state.field = 3;
    state.next_field();
    state.fields[state.field] = "environment_file=relative".into();
    assert!(state.submit().is_err());
    state.fields[state.field] = "environment_file=/secrets/env".into();
    assert!(state.submit().unwrap().is_none());
    let action = state.submit().unwrap().unwrap();
    assert!(!action.needs_terminal(true));
    assert_eq!(
        action.args("unrelated"),
        [
            "--name",
            "copy",
            "import",
            "file name.kurumidroid",
            "--size",
            "4G",
            "--map",
            "mount.0=/data/files here",
            "--map",
            "environment_file=/secrets/env"
        ]
    );
    state.open(ActionKind::Export);
    state.fields[0] = "copy.kurumidroid".into();
    assert_eq!(
        state.submit().unwrap().unwrap().args("source"),
        ["export", "source", "copy.kurumidroid"]
    );
}

#[test]
fn required_inputs_are_checked_before_dispatch() {
    let mut state = UiState::new(vec!["one".into()]);
    state.open(ActionKind::Install);
    assert!(state.submit().is_err());
    state.open(ActionKind::Run);
    assert!(state.submit().is_err());
    state.open(ActionKind::Backup);
    state.fields[0] = "   ".into();
    assert!(state.submit().is_err());
}

#[test]
fn destructive_actions_require_confirmation() {
    let mut state = UiState::new(vec!["one".into()]);
    for kind in [ActionKind::Stop, ActionKind::Restart, ActionKind::Scan] {
        state.open(kind);
        assert!(state.submit().unwrap().is_none());
        assert!(state.submit().unwrap().is_some());
    }
    state.open(ActionKind::Install);
    state.fields[0] = "rootfs.tar".into();
    state.force = true;
    assert!(state.submit().unwrap().is_none());
    assert!(state.submit().unwrap().is_some());
}

#[test]
fn tab_on_action_without_fields_keeps_selection_valid() {
    let mut state = UiState::new(vec!["one".into()]);
    state.open(ActionKind::Check);
    state.next_field();
    assert_eq!(state.field, 0);
    assert_eq!(state.submit().unwrap(), Some(Action::Check));
}

#[test]
fn install_force_field_toggles_only_after_inputs() {
    let mut state = UiState::new(vec!["one".into()]);
    state.open(ActionKind::Install);
    state.next_field();
    state.next_field();
    state.toggle_force();
    assert!(state.force);
    state.next_field();
    state.toggle_force();
    assert!(state.force);
}

#[test]
fn enter_form_supports_optional_shell_and_validates_its_path() {
    let mut state = UiState::new(vec!["alpine".into()]);
    state.open(ActionKind::Enter);
    let action = state.submit().unwrap().unwrap();
    assert_eq!(
        action.args("alpine"),
        ["--name", "alpine", "enter", "root"].map(std::ffi::OsString::from)
    );
    state.open(ActionKind::Enter);
    state.next_field();
    assert_eq!(state.field, 1);
    state.fields[state.field] = "ash".into();
    assert!(state.submit().is_err());
    state.fields[state.field] = "/bin/ash '".into();
    assert!(state.submit().is_err());
    state.fields[state.field] = " /bin/busybox ash ".into();
    state.fields[0] = " developer ".into();
    let action = state.submit().unwrap().unwrap();
    assert!(action.needs_terminal(false));
    assert_eq!(
        action.args("alpine"),
        [
            "--name",
            "alpine",
            "enter",
            "developer",
            "--shell",
            "/bin/busybox ash"
        ]
        .map(std::ffi::OsString::from)
    );
}
