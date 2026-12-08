// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! End-to-end checks for inspecting and validating scene archives.

use std::path::Path;
use std::process::{Command, Output};

fn fixture(command: &str, name: &str) -> Output {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../test_assets/archives")
        .join(name);
    Command::new(env!("CARGO_BIN_EXE_imaging"))
        .arg(command)
        .arg(path)
        .output()
        .unwrap()
}

#[test]
fn lists_the_overstory_inventory() {
    let output = fixture("inspect", "overstory-dashboard.imgscene");
    assert!(output.status.success());
    let inventory = String::from_utf8(output.stdout).unwrap();
    for line in [
        "Format: .imgscene v1",
        "Frame: 960 × 720 px",
        "Subscenes: 1",
        "Commands: 97",
        "Draws: 91",
        "Font resources: 1",
        "Image resources: 1",
        "  root command 88: capture check viewport",
    ] {
        assert!(
            inventory.lines().any(|actual| actual == line),
            "{inventory}"
        );
    }
}

#[test]
fn inspects_the_context_of_an_invalid_drawing() {
    let output = fixture("inspect", "validation_error.imgscene");
    assert!(output.status.success());
    let inventory = String::from_utf8(output.stdout).unwrap();
    assert!(
        inventory.contains(
            "root command 0: validation/root @ test_assets/archives/validation_error:7:3"
        ),
        "{inventory}"
    );
}

#[test]
fn validation_accepts_a_drawing_with_advisory_diagnostics() {
    let output = fixture("validate", "diagnostics.imgscene");
    assert_eq!(output.status.code(), Some(0));
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains("Valid scene archive")
    );
}

#[test]
fn validation_fails_with_authored_context() {
    let output = fixture("validate", "validation_error.imgscene");
    assert_eq!(output.status.code(), Some(1));
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        error.contains("pop_clip without matching push_clip"),
        "{error}"
    );
    assert!(error.contains("validation/root"), "{error}");
    assert!(
        error.contains("test_assets/archives/validation_error:7:3"),
        "{error}"
    );
}

#[test]
fn validation_rejects_an_unreadable_archive() {
    let output = fixture("validate", "README.md");
    assert_eq!(output.status.code(), Some(1));
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("failed to read archive"), "{error}");
    assert!(error.contains("README.md"), "{error}");
}
