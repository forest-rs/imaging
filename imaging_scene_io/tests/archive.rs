// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Integration tests for public `imaging_scene_io` archive roundtrips.

use std::io::Cursor;

use imaging::{
    ContextKindRef, ContextRef, ContextValueRef, ExternalImage, Filter, GroupRef, MaskMode,
    Painter, SourceLocationRef, record,
};
use imaging_scene_io::{ArchivedBrush, SerializeConfig};
use imaging_scene_io::{SceneArchive, SceneArchiveError, replay_dimensions};
use kurbo::{Affine, Rect, Stroke, Vec2};
use peniko::{Blob, Color, FontData, ImageAlphaType, ImageData, ImageFormat};

fn sample_font() -> FontData {
    FontData::new(Blob::from(vec![9_u8, 8, 7, 6, 5]), 0)
}

fn valid_font() -> FontData {
    FontData::new(
        Blob::from(include_bytes!("../../test_assets/fonts/NotoSans-Regular.ttf").to_vec()),
        0,
    )
}

#[test]
fn preserves_contexts_across_archive_roundtrip() {
    let mut scene = record::Scene::new();
    {
        let mut painter = Painter::new(&mut scene);
        let source = SourceLocationRef::new("editor.rs", 21, 6);
        painter.with_context_ref(ContextRef::widget(7, Some(source)), |p| {
            p.with_context_ref(ContextRef::child_index(3, None), |p| {
                p.with_context_ref(
                    ContextRef::new(
                        ContextKindRef::Named("editable"),
                        ContextValueRef::Bool(true),
                        None,
                    ),
                    |p| p.fill_rect(Rect::new(0.0, 0.0, 40.0, 20.0), Color::WHITE),
                );
            });
        });
    }

    assert_eq!(scene, zip_roundtrip(&scene).to_scene().unwrap());
}

#[test]
fn preserves_backdrop_filters_across_archive_roundtrip() {
    let mut scene = record::Scene::new();
    let bounds = Rect::new(0.0, 0.0, 8.0, 8.0);
    let mut painter = Painter::new(&mut scene);
    painter.fill_rect(bounds, Color::BLACK);
    painter.with_group(
        GroupRef::new()
            .with_clip(imaging::ClipRef::fill(bounds))
            .with_filters(&[Filter::blur(1.0)])
            .with_backdrop_filters(&[Filter::offset(2.0, 0.0), Filter::blur(2.0)])
            .with_filter_transform(Affine::scale(2.0)),
        |group| group.fill_rect(bounds, Color::WHITE),
    );

    assert_eq!(scene, zip_roundtrip(&scene).to_scene().unwrap());
}

#[test]
fn inventories_nested_draws_and_context_locations() {
    let mut scene = record::Scene::new();
    let root_context = ContextRef::label("surface", None);
    let mask_context = ContextRef::widget(42, Some(SourceLocationRef::new("mask.rs", 5, 2)));
    let bounds = Rect::new(0.0, 0.0, 8.0, 8.0);
    Painter::new(&mut scene).with_context_ref(root_context, |painter| {
        let mask = Painter::<record::Scene>::record_mask(MaskMode::Alpha, |mask| {
            mask.with_context_ref(mask_context, |mask| mask.fill_rect(bounds, Color::WHITE));
        });
        painter.with_group(GroupRef::new().with_mask(mask.as_ref()), |group| {
            group.fill_rect(bounds, Color::BLACK);
        });
    });

    let archive = zip_roundtrip(&scene);
    let summary = archive.summary();
    assert_eq!(
        (summary.subscenes, summary.commands, summary.draws),
        (1, 8, 2)
    );
    assert_eq!(archive.frame_size(), None);
    let contexts: Vec<_> = archive
        .contexts()
        .map(|entry| (entry.subscene, entry.command_index, entry.context))
        .collect();
    assert_eq!(
        contexts,
        [(None, 0, root_context), (Some(0), 0, mask_context)]
    );
}

#[test]
fn preserves_groups_masks_and_images() {
    let mut scene = record::Scene::new();
    let image = ImageData {
        data: Blob::from(vec![0xff, 0x00, 0x00, 0xff, 0x00, 0xff, 0x00, 0xff]),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width: 2,
        height: 1,
    };
    let image_brush = peniko::ImageBrush::new(image);
    {
        let mut painter = Painter::new(&mut scene);
        let mask = Painter::<record::Scene>::record_mask(
            MaskMode::Luminance {
                color_space: imaging::MaskColorSpace::LinearSrgb,
            },
            |p| {
                p.fill_rect(Rect::new(2.0, 2.0, 18.0, 18.0), Color::WHITE);
            },
        );
        painter.with_group(
            GroupRef::new()
                .with_mask(mask.as_ref())
                .with_filter_transform(Affine::scale_non_uniform(0.5, 2.0))
                .with_filters(&[Filter::Blur {
                    std_deviation_x: 1.234_567_890_123_456_7,
                    std_deviation_y: 3.5,
                    edge_mode: imaging::filter::EdgeMode::Duplicate,
                }]),
            |p| {
                p.fill(Rect::new(0.0, 0.0, 24.0, 24.0), &image_brush)
                    .brush_transform(Some(Affine::translate((3.0, 4.0))))
                    .draw();
            },
        );
    }

    let archive = SceneArchive::from_scene(&scene).unwrap();
    let rebuilt = zip_roundtrip(&scene).to_scene().unwrap();
    let reencoded = SceneArchive::from_scene(&rebuilt).unwrap();
    assert_eq!(archive, reencoded);
}

#[test]
fn preserves_glyph_runs_and_strokes() {
    let mut scene = record::Scene::new();
    let font = sample_font();
    let glyphs = [record::Glyph {
        id: 11,
        x: 3.0,
        y: 4.0,
    }];
    {
        let mut painter = Painter::new(&mut scene);
        painter
            .glyphs(&font, Color::BLACK)
            .font_size(18.0)
            .pixel_snap(imaging::GlyphPixelSnap::Hinted)
            .normalized_coords(&[120, -40])
            .brush_transform(Some(Affine::translate((2.0, 3.0))))
            .font_embolden(Vec2::new(0.9, 1.5))
            .fill_glyphs(glyphs);
        painter
            .glyphs(&font, Color::BLACK)
            .font_size(18.0)
            .pixel_snap(imaging::GlyphPixelSnap::Baseline)
            .stroke_glyphs(&Stroke::new(1.0), glyphs);
        painter
            .stroke(
                Rect::new(0.0, 0.0, 12.0, 8.0),
                &Stroke::new(2.0),
                Color::from_rgb8(0x66, 0x33, 0x11),
            )
            .draw();
    }

    let archive = SceneArchive::from_scene(&scene).unwrap();
    let rebuilt = zip_roundtrip(&scene).to_scene().unwrap();
    let reencoded = SceneArchive::from_scene(&rebuilt).unwrap();
    assert_eq!(archive, reencoded);
}

#[test]
fn supports_font_subsetting_via_public_config() {
    let mut scene = record::Scene::new();
    let font = valid_font();
    let glyphs = [
        record::Glyph {
            id: 3,
            x: 0.0,
            y: 0.0,
        },
        record::Glyph {
            id: 36,
            x: 16.0,
            y: 0.0,
        },
    ];
    {
        let mut painter = Painter::new(&mut scene);
        painter
            .glyphs(&font, Color::BLACK)
            .font_size(18.0)
            .fill_glyphs(glyphs);
    }

    let archive = SceneArchive::from_scene_with_config(
        &scene,
        &SerializeConfig::new().with_subset_fonts(true),
    )
    .unwrap();
    let rebuilt = archive.to_scene().unwrap();
    let reencoded = SceneArchive::from_scene_with_config(
        &rebuilt,
        &SerializeConfig::new().with_subset_fonts(true),
    )
    .unwrap();
    assert_eq!(archive, reencoded);
}

fn zip_roundtrip(scene: &record::Scene) -> SceneArchive {
    let archive = SceneArchive::from_scene(scene).unwrap();
    let mut bytes = Cursor::new(Vec::new());
    archive.write_to(&mut bytes).unwrap();
    bytes.set_position(0);
    SceneArchive::read_from(bytes).unwrap()
}

#[test]
fn roundtrips_edge_coverage() {
    let mut scene = record::Scene::new();
    let mut p = Painter::new(&mut scene);
    let rect = Rect::new(0., 0., 20., 20.);
    let aa = imaging::AntiAliasing::Disabled;
    p.fill(rect, Color::BLACK).anti_aliasing(aa).draw();
    p.stroke(rect, &Stroke::new(1.), Color::WHITE)
        .anti_aliasing(aa)
        .draw();
    p.glyphs(&valid_font(), Color::BLACK)
        .anti_aliasing(aa)
        .fill_glyphs([record::Glyph {
            id: 1,
            x: 1.,
            y: 2.,
        }]);
    let restored = zip_roundtrip(&scene).to_scene().unwrap();
    for cmd in restored.commands() {
        let record::Command::Draw(id) = *cmd else {
            panic!("expected a draw")
        };
        let actual = match restored.draw_op(id) {
            record::Draw::Fill { anti_aliasing, .. }
            | record::Draw::Stroke { anti_aliasing, .. } => *anti_aliasing,
            record::Draw::GlyphRun(run) => run.anti_aliasing,
            _ => panic!("unexpected draw"),
        };
        assert_eq!(actual, aa);
    }
    assert_eq!(restored.commands().len(), 3);
}

#[test]
fn reads_v1_archives() {
    let showcase = include_bytes!("../../test_assets/archives/showcase.imgscene");
    let showcase = SceneArchive::read_from(Cursor::new(showcase)).unwrap();
    assert_eq!(showcase.frame_size(), Some([512, 512]));
    showcase.to_scene().unwrap();

    let diagnostics = include_bytes!("../../test_assets/archives/diagnostics.imgscene");
    let scene = SceneArchive::read_from(Cursor::new(diagnostics))
        .unwrap()
        .to_scene()
        .unwrap();
    assert!(!scene.diagnose().is_empty());

    let invalid = include_bytes!("../../test_assets/archives/validation_error.imgscene");
    let error = SceneArchive::read_from(Cursor::new(invalid))
        .unwrap()
        .to_scene()
        .unwrap_err();
    let SceneArchiveError::InvalidScene(error) = error else {
        panic!("expected a scene validation error");
    };
    assert!(error.to_string().contains("validation/root"));
    assert!(
        error
            .to_string()
            .contains("test_assets/archives/validation_error:7:3")
    );
}

#[test]
fn rejects_live_image_in_mask() {
    let image = ExternalImage::new(2, 2, ImageAlphaType::AlphaPremultiplied);
    let mut scene = record::Scene::new();
    Painter::new(&mut scene).with_masked_group(
        MaskMode::Alpha,
        |mask| mask.draw_image(&image, Affine::IDENTITY),
        |group| group.fill_rect(Rect::new(0.0, 0.0, 2.0, 2.0), Color::WHITE),
    );
    assert!(matches!(
        SceneArchive::from_scene(&scene),
        Err(SceneArchiveError::ExternalImage(found)) if found == image
    ));
}

#[test]
fn shared_pixel_blob_keeps_distinct_image_metadata() {
    let bytes = Blob::from(vec![64, 0, 0, 128, 0, 128, 0, 128]);
    let image = |width, height, alpha_type| ImageData {
        data: bytes.clone(),
        format: ImageFormat::Rgba8,
        alpha_type,
        width,
        height,
    };
    let row = image(2, 1, ImageAlphaType::Alpha);
    let column = image(1, 2, ImageAlphaType::AlphaPremultiplied);
    let mut scene = record::Scene::new();
    let mut painter = Painter::new(&mut scene);
    painter.draw_image(&row, Affine::IDENTITY);
    painter.draw_image(&column, Affine::translate((3.0, 0.0)));

    let replay = zip_roundtrip(&scene).to_scene().unwrap();
    assert_eq!(replay.commands().len(), 2);
    for (command, expected) in replay.commands().iter().zip([row, column]) {
        let record::Command::Draw(draw) = command else {
            panic!("expected an image draw");
        };
        let record::Draw::Fill { brush, .. } = replay.draw_op(*draw) else {
            panic!("expected a fill");
        };
        let imaging::Brush::Image(imaging::ImageBrush {
            image: imaging::Image::Raster(image),
            ..
        }) = brush
        else {
            panic!("expected a raster image");
        };
        assert_eq!(
            (image.width, image.height),
            (expected.width, expected.height)
        );
        assert_eq!(image.alpha_type, expected.alpha_type);
        assert_eq!(image.data.data(), expected.data.data());
    }
}

#[test]
fn roundtrips_filter_dependencies_and_parameters() {
    use imaging::filter::{
        ColorMatrix, FilterColorSpace, FilterGraph, FilterId, FilterInput, FilterPrimitive,
        FilterPrimitiveKind, TransferFunction,
    };

    let rect = Rect::new(0.0, 0.0, 32.0, 24.0);
    let graph = FilterGraph {
        region: rect,
        primitives: vec![
            FilterPrimitive {
                working_region: None,
                output_region: None,
                color_space: FilterColorSpace::Srgb,
                kind: FilterPrimitiveKind::ColorMatrix {
                    input: FilterInput::SourceAlpha,
                    matrix: ColorMatrix::Saturate(0.6),
                },
            },
            FilterPrimitive {
                working_region: Some(Rect::new(2.0, 1.0, 30.0, 22.0)),
                output_region: Some(Rect::new(4.0, 2.0, 24.0, 20.0)),
                color_space: FilterColorSpace::LinearRgb,
                kind: FilterPrimitiveKind::ComponentTransfer {
                    input: FilterInput::Result(FilterId(0)),
                    functions: [
                        TransferFunction::Identity,
                        TransferFunction::Table(vec![0.2, 0.5, 1.0]),
                        TransferFunction::Linear {
                            slope: 0.6,
                            intercept: 0.2,
                        },
                        TransferFunction::Gamma {
                            amplitude: 1.0,
                            exponent: 2.0,
                            offset: 0.0,
                        },
                    ],
                },
            },
        ],
        output: FilterInput::Result(FilterId(1)),
    };
    let mut scene = record::Scene::new();
    Painter::new(&mut scene).with_group(
        GroupRef::new()
            .with_filter_graph(&graph)
            .with_backdrop_filter_graph(&graph)
            .with_filter_transform(Affine::scale(2.0)),
        |group| group.fill_rect(rect, Color::WHITE),
    );
    assert_eq!(zip_roundtrip(&scene).to_scene().unwrap(), scene);
}

#[test]
fn snapshots_each_live_resource_once_and_checks_pixel_layout() {
    let handle = ExternalImage::new(1, 1, ImageAlphaType::AlphaPremultiplied);
    let mut scene = record::Scene::new();
    let mut painter = Painter::new(&mut scene);
    painter.draw_image(&handle, Affine::IDENTITY);
    painter.draw_image(&handle, Affine::translate((1.0, 0.0)));

    let mut snapshot = ImageData {
        data: Blob::from(vec![90, 0, 0, 128]),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::AlphaPremultiplied,
        width: 1,
        height: 1,
    };
    let mut calls = 0;
    let archive = SceneArchive::capture_with_images(&scene, 2, 1, |_| {
        calls += 1;
        Some(snapshot.clone())
    })
    .unwrap();

    assert_eq!(calls, 1);
    assert_eq!(archive.frame_size(), Some([2, 1]));
    let replay = archive.to_scene().unwrap();
    assert!(!replay.has_external_images());
    assert_eq!(replay.commands().len(), 2);

    snapshot.alpha_type = ImageAlphaType::Alpha;
    assert!(matches!(
        SceneArchive::capture_with_images(&scene, 2, 1, |_| Some(snapshot.clone())),
        Err(SceneArchiveError::InvalidExternalSnapshot(image)) if image == handle
    ));
}

#[test]
fn freezes_live_images_inside_shared_patterns() {
    let handle = ExternalImage::new(1, 1, ImageAlphaType::Alpha);
    let bounds = Rect::new(0., 0., 1., 1.);
    let mut tile = record::Scene::new();
    Painter::new(&mut tile).draw_image(&handle, Affine::IDENTITY);
    let pattern = imaging::Pattern::new(tile, bounds);
    let mut scene = record::Scene::new();
    let mut p = Painter::new(&mut scene);
    p.fill_rect(bounds, &pattern);
    p.fill_rect(bounds, &pattern);
    assert!(scene.has_external_images());
    assert!(matches!(
        SceneArchive::capture(&scene, 1, 1),
        Err(SceneArchiveError::ExternalImage(_))
    ));
    let mut calls = 0;
    let archive = SceneArchive::capture_with_images(&scene, 1, 1, |_| {
        calls += 1;
        Some(ImageData {
            data: Blob::from(vec![255, 0, 0, 255]),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width: 1,
            height: 1,
        })
    })
    .unwrap();
    assert_eq!(calls, 1);
    assert_eq!(archive.summary().subscenes, 1);
    let mut draws = archive.draws();
    for index in 0..2 {
        let draw = draws.next().unwrap();
        assert_eq!((draw.subscene, draw.draw_index), (None, index));
        assert!(matches!(draw.brush,ArchivedBrush::Pattern{subscene:0,tile} if tile==bounds));
    }
    let image = draws.next().unwrap();
    assert_eq!((image.subscene, image.draw_index), (Some(0), 0));
    assert!(matches!(
        image.brush,
        ArchivedBrush::Image { image_id: 0, .. }
    ));
    assert!(draws.next().is_none());
    assert!(!archive.to_scene().unwrap().has_external_images());
}

fn nested_masks(depth: usize) -> record::Scene {
    let mut scene = record::Scene::new();
    let bounds = Rect::new(0.0, 0.0, 8.0, 8.0);
    Painter::new(&mut scene).fill_rect(bounds, Color::WHITE);
    for _ in 0..depth {
        let mut parent = record::Scene::new();
        let mask = parent.define_mask(record::Mask {
            mode: MaskMode::Alpha,
            scene,
        });
        parent.push_group(record::Group {
            mask: Some(record::AppliedMask {
                mask,
                transform: Affine::IDENTITY,
            }),
            ..record::Group::default()
        });
        Painter::new(&mut parent).fill_rect(bounds, Color::WHITE);
        parent.pop_group();
        scene = parent;
    }
    scene
}

#[test]
fn shared_masks_are_stored_once_and_keep_each_transform() {
    let mut scene = record::Scene::new();
    let mask = scene.define_mask(record::Mask::new(MaskMode::Alpha, nested_masks(1)));
    for offset in 0..100 {
        scene.push_group(record::Group {
            mask: Some(record::AppliedMask {
                mask,
                transform: Affine::translate((f64::from(offset), 0.)),
            }),
            ..record::Group::default()
        });
        Painter::new(&mut scene).fill_rect(Rect::new(0., 0., 128., 8.), Color::WHITE);
        scene.pop_group();
    }
    let archive = zip_roundtrip(&scene);
    // One shared mask and its own nested mask.
    assert_eq!(archive.summary().subscenes, 2);
    assert_eq!(archive.to_scene().unwrap(), scene);
}

#[test]
fn deeply_nested_masks_roundtrip_through_zip() {
    let scene = nested_masks(32);
    assert_eq!(zip_roundtrip(&scene).to_scene().unwrap(), scene);
}

#[test]
fn capture_rejects_subscenes_beyond_the_depth_limit() {
    let rect = Rect::new(0., 0., 8., 8.);
    let mut scene = record::Scene::new();
    let tile = imaging::Pattern::new(nested_masks(32), rect);
    Painter::new(&mut scene).fill_rect(rect, &tile);
    assert!(matches!(
        SceneArchive::capture(&scene, 8, 8),
        Err(SceneArchiveError::SubsceneDepthExceeded)
    ));
    let scene = nested_masks(33);
    assert!(matches!(
        SceneArchive::capture(&scene, 8, 8),
        Err(SceneArchiveError::SubsceneDepthExceeded)
    ));
}

#[test]
fn capture_and_replay_share_frame_size_limits() {
    let scene = record::Scene::new();
    for (width, height) in [(1, 1), (65_535, 1), (16_384, 8192)] {
        assert!(replay_dimensions(width, height).is_ok());
        let archive = SceneArchive::capture(&scene, width, height).unwrap();
        assert_eq!(archive.frame_size(), Some([width, height]));
    }
    for (width, height) in [(0, 1), (1, 0), (65_536, 1), (1, 65_536), (16_384, 8193)] {
        for result in [
            replay_dimensions(width, height).map(|_| ()),
            SceneArchive::capture(&scene, width, height).map(|_| ()),
        ] {
            assert!(
                matches!(result, Err(SceneArchiveError::InvalidFrameSize { width: w, height: h }) if (w, h) == (width, height))
            );
        }
    }
}

#[test]
fn links_draws_to_nested_contexts_and_restores_the_parent() {
    let mut scene = record::Scene::new();
    let mut painter = Painter::new(&mut scene);
    let rect = Rect::new(0., 0., 10., 10.);
    painter.with_context_ref(ContextRef::label("outer", None), |outer| {
        outer.with_context_ref(ContextRef::label("inner", None), |inner| {
            inner.fill_rect(rect, Color::WHITE);
        });
        outer.fill_rect(rect, Color::BLACK);
    });
    painter.fill_rect(rect, Color::WHITE);
    let archive = zip_roundtrip(&scene);
    let links: Vec<_> = archive
        .contexts()
        .map(|c| (c.command_index, c.parent_command_index))
        .collect();
    assert_eq!(links, [(0, None), (1, Some(0))]);
    let draws: Vec<_> = archive
        .draws()
        .map(|d| (d.command_index, d.draw_index, d.context_command_index))
        .collect();
    assert_eq!(draws, [(2, 0, Some(1)), (4, 1, Some(0)), (6, 2, None)]);
}

#[test]
fn source_text_survives_transformed_replay_and_nested_captures_by_default() {
    use imaging::{GlyphText, Pattern, TextCluster, TextDirection};
    use imaging_scene_io::ArchivedDrawKind;

    let source = GlyphText::new(
        "שָם",
        TextDirection::RightToLeft,
        [
            TextCluster {
                bytes: 4,
                glyphs: 2,
            },
            TextCluster {
                bytes: 2,
                glyphs: 1,
            },
        ],
    );
    let mut original = record::Scene::new();
    Painter::new(&mut original)
        .glyphs(&sample_font(), Color::BLACK)
        .source_text(&source)
        .fill_glyphs(
            [record::Glyph {
                id: 1,
                x: 0.,
                y: 8.,
            }; 3],
        );
    let mut scene = record::Scene::new();
    scene.append_transformed(&original, Affine::translate((10., 4.)));
    let area = Rect::new(0., 0., 32., 16.);
    Painter::new(&mut scene).fill_rect(area, &Pattern::new(original, area));
    let record::Draw::GlyphRun(run) = &scene.draws()[0] else {
        panic!()
    };
    assert_eq!(run.source_text.as_ref(), Some(&source));
    assert!(core::ptr::eq(
        run.source_text.as_ref().unwrap().text(),
        source.text()
    ));
    let drawing = SceneArchive::from_scene(&scene).unwrap();
    let restored = drawing.to_scene().unwrap();
    let record::Draw::GlyphRun(restored_run) = &restored.draws()[0] else {
        panic!()
    };
    assert_eq!(restored_run.source_text.as_ref(), Some(&source));

    for keep in [false, true] {
        let archive = if keep {
            SceneArchive::capture(&scene, 32, 16).unwrap()
        } else {
            SerializeConfig::new()
                .with_source_text(false)
                .capture(&scene, 32, 16)
                .unwrap()
        };
        let mut bytes = Cursor::new(Vec::new());
        archive.write_to(&mut bytes).unwrap();
        bytes.set_position(0);
        let archive = SceneArchive::read_from(bytes).unwrap();
        assert_eq!(archive.frame_size(), Some([32, 16]));
        let mut count = 0;
        for draw in archive.draws() {
            if let ArchivedDrawKind::GlyphRun { source_text, .. } = draw.kind {
                count += 1;
                assert_eq!(source_text, keep.then_some(&source));
            }
        }
        assert_eq!(count, 2);
        let rebuilt = archive.to_scene().unwrap();
        let record::Draw::GlyphRun(run) = &rebuilt.draws()[0] else {
            panic!()
        };
        assert_eq!(run.source_text.as_ref(), keep.then_some(&source));
        // Reloading a font allocates a fresh blob ID. Compare portable contents.
        let recaptured = SceneArchive::capture(&rebuilt, 32, 16).unwrap();
        assert_eq!(archive, recaptured);
    }
}

#[test]
fn invalid_mapping_is_rejected_in_its_context_even_when_omitted() {
    let mut scene = record::Scene::new();
    let source = imaging::GlyphText::new(
        "ffi",
        imaging::TextDirection::LeftToRight,
        [imaging::TextCluster {
            bytes: 3,
            glyphs: 1,
        }],
    );
    Painter::new(&mut scene).with_context("title", None, |p| {
        p.glyphs(&sample_font(), Color::BLACK)
            .source_text(&source)
            .fill_glyphs(
                [record::Glyph {
                    id: 1,
                    x: 0.,
                    y: 8.,
                }; 2],
            );
    });
    let err = scene.validate().unwrap_err();
    assert!(err.to_string().contains("title"));
    assert!(err.to_string().contains("GlyphRun::source_text"));
    assert!(
        SerializeConfig::new()
            .with_source_text(false)
            .capture(&scene, 32, 16)
            .is_err()
    );
}
