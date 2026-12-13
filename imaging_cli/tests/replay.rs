// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! End-to-end regression tests for the archive player.

use std::fs::File;
use std::io::Cursor;
use std::process::Command;

use imaging::{ContextRef, Filter, GroupRef, Painter, SourceLocationRef, peniko, record};
use imaging_scene_io::SceneArchive;

#[test]
fn archive_commands_are_discoverable_from_cli_help() {
    let help = Command::new(env!("CARGO_BIN_EXE_imaging"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(help.status.success());
    let help = String::from_utf8(help.stdout).unwrap();
    for command in ["inspect", "validate", "replay", "render-svg"] {
        assert!(help.contains(command), "{help}");
    }

    let replay_help = Command::new(env!("CARGO_BIN_EXE_imaging"))
        .args(["replay", "--help"])
        .output()
        .unwrap();
    assert!(replay_help.status.success());
    let help = String::from_utf8(replay_help.stdout).unwrap();
    assert!(help.contains("Usage: imaging replay"));
    assert!(help.contains("--backend"));
    assert!(help.contains("vello-gpu"));
}

#[test]
fn reproduces_backend_error_from_archive() {
    let rect = imaging::kurbo::Rect::new(0.0, 0.0, 8.0, 8.0);
    let mut scene = record::Scene::new();
    let filters = [Filter::ColorMatrix {
        coefficients: [0.25; 20],
    }];
    let source = SourceLocationRef::new("dashboard.rs", 42, 7);
    Painter::new(&mut scene).with_context_ref(ContextRef::widget(17, Some(source)), |painter| {
        painter.with_context_ref(ContextRef::slot("selection tint", None), |painter| {
            painter.with_group(GroupRef::new().with_filters(&filters), |group| {
                group.fill_rect(rect, peniko::Color::WHITE);
            });
        });
    });
    let archive = SceneArchive::capture(&scene, 8, 8).unwrap();
    let directory = std::env::temp_dir();
    let input = directory.join(format!("imaging-repro-{}.imgscene", std::process::id()));
    let output = input.with_extension("png");
    let writer = File::options()
        .write(true)
        .create_new(true)
        .open(&input)
        .unwrap();
    archive.write_to(writer).unwrap();

    let check = |backend: &str, label: &str| {
        let result = Command::new(env!("CARGO_BIN_EXE_imaging"))
            .args(["replay", "--backend", backend])
            .arg(&input)
            .arg(&output)
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(!output.exists());
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert!(stderr.contains(label), "{stderr}");
        assert!(stderr.contains("filter"), "{stderr}");
        assert!(stderr.contains("dashboard.rs:42:7"), "{stderr}");
        assert!(stderr.contains("selection tint"), "{stderr}");
    };
    check("vello-cpu", "Vello CPU failed to render scene");
    if std::env::var("IMAGING_CI_GPU_SUPPORT").as_deref() == Ok("yes") {
        check("vello-gpu", "Vello GPU failed to render scene");
    }
    std::fs::remove_file(&input).unwrap();
}

#[test]
fn default_backend_reports_authored_context_for_render_failures() {
    let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../test_assets/archives/diagnostics.imgscene");
    let output =
        std::env::temp_dir().join(format!("imaging-skia-error-{}.png", std::process::id()));
    let result = Command::new(env!("CARGO_BIN_EXE_imaging"))
        .arg("replay")
        .arg(input)
        .arg(output)
        .output()
        .unwrap();

    assert!(!result.status.success());
    let stderr = String::from_utf8(result.stderr).unwrap();
    let (_, error) = stderr
        .split_once("Skia CPU failed to render scene")
        .expect(&stderr);
    assert!(
        error.contains("diagnostics/root @ test_assets/archives/diagnostics:10:5"),
        "{stderr}"
    );
}

#[test]
fn opens_a_zip_named_capture_with_a_filter_graph_and_frozen_viewport() {
    use imaging::ExternalImage;
    use imaging::filter::{
        FilterColorSpace, FilterGraph, FilterId, FilterInput, FilterPrimitive, FilterPrimitiveKind,
    };
    use peniko::{Blob, ImageAlphaType, ImageData, ImageFormat};

    let handle = ExternalImage::new(2, 2, ImageAlphaType::AlphaPremultiplied);
    let mut viewport = record::Scene::new();
    Painter::new(&mut viewport).draw_image(&handle, imaging::kurbo::Affine::IDENTITY);
    let bounds = imaging::kurbo::Rect::new(0.0, 0.0, 2.0, 2.0);
    let graph = FilterGraph {
        region: bounds,
        primitives: vec![FilterPrimitive {
            working_region: None,
            output_region: None,
            color_space: FilterColorSpace::Srgb,
            kind: FilterPrimitiveKind::Image {
                scene: Box::new(viewport),
            },
        }],
        output: FilterInput::Result(FilterId(0)),
    };

    let mut scene = record::Scene::new();
    Painter::new(&mut scene).with_group(GroupRef::new().with_filter_graph(&graph), |group| {
        group.fill_rect(bounds, peniko::Color::WHITE);
    });
    let blue = [0, 0, 255, 255];
    let archive = SceneArchive::capture_with_images(&scene, 2, 2, |image| {
        assert_eq!(image, &handle);
        Some(ImageData {
            data: Blob::from(blue.repeat(4)),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::AlphaPremultiplied,
            width: 2,
            height: 2,
        })
    })
    .unwrap();

    let input = std::env::temp_dir().join(format!("imaging-graph-{}.zip", std::process::id()));
    let output = input.with_extension("png");
    let writer = File::options()
        .write(true)
        .create_new(true)
        .open(&input)
        .unwrap();
    archive.write_to(writer).unwrap();

    let result = Command::new(env!("CARGO_BIN_EXE_imaging"))
        .arg("replay")
        .arg(&input)
        .arg(&output)
        .output();
    std::fs::remove_file(&input).unwrap();
    let result = result.unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );

    let image = image::open(&output).unwrap().into_rgba8();
    std::fs::remove_file(&output).unwrap();
    assert_eq!(image.dimensions(), (2, 2));
    assert_eq!(image.as_raw(), &blue.repeat(4));
}

#[test]
fn captures_a_hinted_variable_font_from_a_nonzero_collection_face() {
    use imaging::kurbo::Affine;
    use imaging_skia::SkiaCpuRenderer;
    use imaging_vello_cpu::VelloCpuRenderer;
    use peniko::{Blob, FontData};

    let collection = include_bytes!("../../test_assets/fonts/NotoSans-RobotoFlex-test.ttc");
    let font = FontData::new(Blob::from(collection.to_vec()), 1);
    let draw = |coords: &[i16]| {
        let mut scene = record::Scene::new();
        Painter::new(&mut scene)
            .glyphs(&font, peniko::Color::BLACK)
            .font_size(42.0)
            .pixel_snap(imaging::GlyphPixelSnap::Hinted)
            .normalized_coords(coords)
            .transform(Affine::translate((4.0, 48.0)))
            .fill_glyphs([record::Glyph {
                id: 36,
                x: 0.0,
                y: 0.0,
            }]);
        scene
    };
    // Roboto Flex's second axis is weight. The face at index zero is static.
    let coords = [0, 16_384];
    let scene = draw(&coords);
    let archive = SceneArchive::capture(&scene, 56, 56).unwrap();
    let restored = archive_roundtrip(&archive).to_scene().unwrap();
    let [record::Command::Draw(id)] = restored.commands() else {
        panic!("expected one glyph run");
    };
    let record::Draw::GlyphRun(run) = restored.draw_op(*id) else {
        panic!("expected a glyph run");
    };
    assert_eq!(run.font.index, 1);
    assert!(run.font.data.data() == collection);
    assert_eq!(run.normalized_coords, coords);

    let render = |scene| SkiaCpuRenderer::new().render_scene(scene, 56, 56).unwrap();
    let neutral = draw(&[]);
    let expected = render(&scene);
    assert!(
        expected
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[3] > 0)
    );
    assert!(
        expected.data == render(&restored).data,
        "capture changed the variable glyph in Skia"
    );

    assert!(
        expected.data != render(&neutral).data,
        "the weight axis must affect rasterization in Skia"
    );
    let render = |scene| {
        VelloCpuRenderer::default()
            .render_scene(scene, 56, 56)
            .unwrap()
    };
    let expected = render(&scene);
    assert!(
        expected.data != render(&neutral).data,
        "the weight axis must affect rasterization in Vello CPU"
    );
    assert!(
        expected.data == render(&restored).data,
        "capture changed the variable glyph in Vello CPU"
    );
}

#[test]
fn replays_and_recaptures_an_overstory_dashboard() {
    use imaging_skia::SkiaCpuRenderer;
    use imaging_vello_cpu::VelloCpuRenderer;

    let fixture = include_bytes!("../../test_assets/archives/overstory-dashboard.imgscene");
    let archive = SceneArchive::read_from(Cursor::new(fixture)).unwrap();
    assert_eq!(archive.frame_size(), Some([960, 720]));
    let initial = archive.to_scene().unwrap();
    assert!(!initial.has_external_images());
    let glyph_count = initial
        .draws()
        .iter()
        .filter(|draw| matches!(draw, record::Draw::GlyphRun(_)))
        .count();
    assert_eq!(glyph_count, 88);
    let recapture = SceneArchive::capture(&initial, 960, 720).unwrap();
    let restored = archive_roundtrip(&recapture).to_scene().unwrap();
    let skia = |scene| {
        SkiaCpuRenderer::new()
            .render_scene(scene, 960, 720)
            .unwrap()
    };
    let vello = |scene| {
        VelloCpuRenderer::default()
            .render_scene(scene, 960, 720)
            .unwrap()
    };
    let original_skia = skia(&initial);
    let original_vello = vello(&initial);
    let viewport_pixel = 4 * (60 * 960 + 700);
    assert_eq!(
        &original_skia.data[viewport_pixel..][..4],
        &[20, 45, 75, 255]
    );
    assert_eq!(
        &original_vello.data[viewport_pixel..][..4],
        &[20, 45, 75, 255]
    );
    assert!(
        original_skia.data == skia(&restored).data,
        "recapture changed Skia output"
    );
    assert!(
        original_vello.data == vello(&restored).data,
        "recapture changed Vello output"
    );
}

fn archive_roundtrip(archive: &SceneArchive) -> SceneArchive {
    let mut bytes = Cursor::new(Vec::new());
    archive.write_to(&mut bytes).unwrap();
    bytes.set_position(0);
    SceneArchive::read_from(bytes).unwrap()
}
