// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! End-to-end checks for inspecting and validating scene archives.

use std::path::Path;
use std::process::{Command, Output};

fn fixture(command: &str, name: &str) -> Output {
    run_fixture(&[command], name)
}

fn run_fixture(args: &[&str], name: &str) -> Output {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../test_assets/archives")
        .join(name);
    Command::new(env!("CARGO_BIN_EXE_imaging"))
        .args(args)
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

#[test]
fn text_bounds_distinguish_unknown_geometry_from_a_preview_estimate() {
    let output = run_fixture(&["inspect", "--bounds"], "overstory-dashboard.imgscene");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report = String::from_utf8(output.stdout).unwrap();
    assert!(report.contains("Geometric bounds: Unknown"), "{report}");
    assert!(report.contains("Preview estimate: Estimated("), "{report}");
}

#[test]
fn reports_unknown_conservative_bounds_separately_from_the_estimate() {
    let output = run_fixture(
        &["inspect", "--bounds", "--json"],
        "overstory-dashboard.imgscene",
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["schema_version"], 1);
    assert_eq!(
        report["archive"]["frame"],
        serde_json::json!({"width":960, "height":720})
    );
    assert_eq!(report["archive"]["draws"], 91);
    assert_eq!(report["contexts"][0]["command_index"], 88);
    assert_eq!(
        report["bounds"]["conservative"],
        serde_json::json!({"kind":"unknown"})
    );
    assert_eq!(report["bounds"]["estimate"]["kind"], "estimated");
    assert_eq!(
        report["bounds"]["estimate"]["rect"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
}

#[test]
fn inspect_json_preserves_invalid_drawing_context_without_requesting_bounds() {
    let output = run_fixture(&["inspect", "--json"], "validation_error.imgscene");
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(report.get("bounds").is_none());
    let context = &report["contexts"][0];
    assert!(context["subscene"].is_null());
    assert_eq!(context["value"], "validation/root");
    assert_eq!(context["source"]["line"], 7);
    let output = run_fixture(
        &["inspect", "--json", "--bounds"],
        "validation_error.imgscene",
    );
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("validation/root"));
}
