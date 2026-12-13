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
    assert!(report.get("draws").is_none());
    assert!(report.get("resources").is_none());
    assert!(report["contexts"][0].get("parent_command_index").is_none());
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

#[test]
fn follows_viewport_and_glyph_draws_to_their_resources() {
    let output = run_fixture(
        &["inspect", "--draws", "--resources", "--json"],
        "overstory-dashboard.imgscene",
    );
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let draws = report["draws"].as_array().unwrap();
    assert_eq!(draws.len(), 91);
    let resources = report["resources"].as_array().unwrap();
    assert_eq!(resources.len(), 2);
    let font = &resources[0];
    assert_eq!(font["kind"], "font");
    assert_eq!(font["sha256"].as_str().unwrap().len(), 64);
    assert_eq!(draws[0]["kind"], "glyph_run");
    assert_eq!(draws[0]["font_id"], font["id"]);
    assert_eq!(draws[0]["face_index"], 0);
    assert_eq!(draws[0]["glyph_count"], 9);
    assert_eq!(draws[0]["pixel_snap"], "hinted");

    let image = &resources[1];
    assert_eq!(image["kind"], "image");
    assert_eq!(image["width"], 240);
    assert_eq!(image["height"], 160);
    assert_eq!(image["bytes"], 240 * 160 * 4);
    assert_eq!(image["format"], "Rgba8");
    assert_eq!(image["alpha_type"], "AlphaPremultiplied");
    let viewport = &draws[89];
    assert!(viewport["subscene"].is_null());
    assert_eq!(viewport["draw_index"], 89);
    assert_eq!(viewport["command_index"], 93);
    assert_eq!(viewport["brush"]["kind"], "image");
    assert_eq!(viewport["brush"]["image_id"], image["id"]);
    assert_eq!(
        viewport["transform"],
        serde_json::json!([1., 0., 0., 1., 694., 32.])
    );
    assert_eq!(
        viewport["context_command_index"],
        report["contexts"][0]["command_index"]
    );
    assert_eq!(report["contexts"][0]["value"], "capture check viewport");

    let mask = &draws[90];
    assert_eq!(mask["subscene"], report["masks"][0]["mask_subscene"]);
    assert_eq!(mask["draw_index"], 0);
    assert!(mask["context_command_index"].is_null());
    assert_eq!(
        mask["shape"]["radii"],
        serde_json::json!([12., 12., 12., 12.])
    );
}

#[test]
fn draw_details_and_resources_can_be_requested_independently() {
    let output = run_fixture(&["inspect", "--draws"], "overstory-dashboard.imgscene");
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("Draw: root command 93 (draw 89)"));
    assert!(text.contains("context command 88"));
    assert!(!text.contains("SHA-256"));
    let output = run_fixture(&["inspect", "--resources"], "overstory-dashboard.imgscene");
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("Image 0 (240 × 160 px"));
    assert!(text.contains("Font 0: fonts/"));
    assert!(!text.contains("Draw: root"));
}

#[test]
fn detailed_inspection_preserves_invalid_drawings_for_diagnosis() {
    let output = run_fixture(
        &["inspect", "--draws", "--resources", "--json"],
        "validation_error.imgscene",
    );
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["draws"], serde_json::json!([]));
    assert_eq!(report["resources"], serde_json::json!([]));
    assert_eq!(report["contexts"][0]["value"], "validation/root");
}

#[test]
fn text_requires_explicit_inspection_and_does_not_change_replay() {
    use imaging::{
        GlyphText, Painter, TextCluster, TextDirection,
        peniko::{Blob, Color, FontData},
        record::{Glyph, Scene},
    };
    use imaging_scene_io::SerializeConfig;
    use imaging_tiny_skia::TinySkiaRenderer;

    let source = GlyphText::new(
        "A\n",
        TextDirection::LeftToRight,
        [
            TextCluster {
                bytes: 1,
                glyphs: 1,
            },
            TextCluster {
                bytes: 1,
                glyphs: 0,
            },
        ],
    );
    let font = FontData::new(
        Blob::from(include_bytes!("../../test_assets/fonts/NotoSans-Regular.ttf").to_vec()),
        0,
    );
    let mut scene = Scene::new();
    Painter::new(&mut scene).with_context("label", None, |p| {
        p.glyphs(&font, Color::BLACK)
            .source_text(&source)
            .fill_glyphs([Glyph {
                id: 36,
                x: 3.,
                y: 18.,
            }]);
    });
    let archive = imaging_scene_io::SceneArchive::capture(&scene, 32, 24).unwrap();
    let plain = SerializeConfig::new()
        .with_source_text(false)
        .capture(&scene, 32, 24)
        .unwrap()
        .to_scene()
        .unwrap();
    let mut renderer = TinySkiaRenderer::new();
    let pixels = renderer.render_scene(&plain, 32, 24).unwrap();
    assert!(pixels.data.iter().any(|&c| c != 0));
    assert_eq!(
        renderer
            .render_scene(&archive.to_scene().unwrap(), 32, 24)
            .unwrap()
            .data,
        pixels.data
    );
    let path = std::env::temp_dir().join(format!(
        "imaging-inspect-text-{}.imgscene",
        std::process::id()
    ));
    archive
        .write_to(std::fs::File::create(&path).unwrap())
        .unwrap();
    let inspect = |args: &[&str]| {
        let result = Command::new(env!("CARGO_BIN_EXE_imaging"))
            .arg("inspect")
            .args(args)
            .arg(&path)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap()
    };
    let normal = inspect(&["--draws", "--json"]);
    assert!(!normal.contains(r#""A\n""#));
    assert!(!normal.contains(r#""text":"#));
    let text = inspect(&["--text"]);
    assert!(
        text.contains(r#"Text: root command 1 (draw 0): ltr "A\n""#),
        "{text}"
    );
    let report: serde_json::Value = serde_json::from_str(&inspect(&["--json", "--text"])).unwrap();
    let run = &report["text"][0];
    assert_eq!(run["context_command_index"], 0);
    assert_eq!(run["text"], "A\n");
    assert_eq!(run["direction"], "ltr");
    assert_eq!(run["clusters"], serde_json::json!([[1, 1], [1, 0]]));
    assert!(report.get("draws").is_none());
    std::fs::remove_file(path).unwrap();
}
