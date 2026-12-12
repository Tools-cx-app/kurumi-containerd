// Copyright (C) 2026 Tools-cx-app
// SPDX-License-Identifier: GPL-v3-only

use std::process::Command;

#[test]
fn tui_help_matches_compiled_feature() {
    let binary = env!("CARGO_BIN_EXE_kurumi-containerd");
    let help = Command::new(binary).arg("--help").output().unwrap();
    assert!(help.status.success());
    let help = String::from_utf8(help.stdout).unwrap();
    assert_eq!(
        help.lines()
            .any(|line| line.split_whitespace().next() == Some("tui")),
        cfg!(feature = "tui"),
        "{help}"
    );

    let output = Command::new(binary)
        .args(["tui", "--help"])
        .output()
        .unwrap();
    assert_eq!(output.status.success(), cfg!(feature = "tui"));
    if cfg!(feature = "tui") {
        assert!(
            String::from_utf8(output.stdout)
                .unwrap()
                .contains("interactive container manager")
        );
    } else {
        assert!(
            String::from_utf8(output.stderr)
                .unwrap()
                .contains("unrecognized subcommand 'tui'")
        );
    }
}
