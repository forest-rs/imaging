// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Rendered contracts for isolated groups, masks, and filters.

#![cfg(any(
    feature = "tiny_skia",
    feature = "vello_cpu",
    feature = "skia",
    feature = "vello",
    feature = "vello_gpu"
))]

use imaging::{
    Composite, GroupRef, ImageRenderer, MaskMode, MaskRef, Painter,
    filter::{
        FilterColorSpace, FilterGraph, FilterId, FilterInput, FilterPrimitive, FilterPrimitiveKind,
    },
    record::Scene,
    render::RenderUnsupportedError,
};
use kurbo::{Affine, Rect};
use peniko::{Blob, Color, Compose, ImageAlphaType, ImageData, ImageFormat};
use std::sync::Arc;

const SURFACE: Rect = Rect::new(0.0, 0.0, 16.0, 8.0);

#[cfg(any(feature = "tiny_skia", feature = "skia"))]
#[test]
fn mirrored_convolution_samples_in_reverse_across_the_edge() {
    use imaging::filter::EdgeMode;
    // Sample two pixels to the right. At x=14 and x=15 the reflected
    // coordinates are 15 and 14, distinguishing reflection from clamping.
    let graph = FilterGraph {
        region: SURFACE,
        primitives: vec![FilterPrimitive {
            working_region: None,
            output_region: None,
            color_space: FilterColorSpace::Srgb,
            kind: FilterPrimitiveKind::ConvolveMatrix {
                input: FilterInput::SourceGraphic,
                order: [5, 1],
                target: [2, 0],
                kernel: vec![1., 0., 0., 0., 0.],
                divisor: 1.,
                bias: 0.,
                edge_mode: EdgeMode::Mirror,
                preserve_alpha: true,
            },
        }],
        output: FilterInput::Result(FilterId(0)),
    };
    let mut scene = Scene::new();
    Painter::new(&mut scene).with_group(GroupRef::new().with_filter_graph(&graph), |p| {
        p.fill_rect(SURFACE, Color::BLACK);
        p.fill_rect(Rect::new(15., 0., 16., 8.), Color::WHITE);
    });
    let check = |renderer: &mut dyn ImageRenderer| {
        let image = renderer.render_source(&mut &scene, 16, 8).unwrap();
        let row = &image.data.as_chunks::<4>().0[64..80];
        assert_eq!(row[13], [255; 4]);
        assert_eq!(row[14], [255; 4]);
        assert_eq!(row[15], [0, 0, 0, 255]);
    };
    #[cfg(feature = "tiny_skia")]
    check(&mut imaging_tiny_skia::TinySkiaRenderer::new());
    #[cfg(feature = "skia")]
    check(&mut imaging_skia::SkiaCpuRenderer::new());
}

#[cfg(feature = "tiny_skia")]
#[test]
fn blend_can_keep_just_the_source_contribution() {
    let op = |kind| FilterPrimitive {
        working_region: None,
        output_region: Some(SURFACE),
        color_space: FilterColorSpace::Srgb,
        kind,
    };
    for (composite, alpha) in [(false, 128), (true, 255)] {
        let graph = FilterGraph {
            region: SURFACE,
            primitives: vec![
                op(FilterPrimitiveKind::Flood {
                    color: Color::BLACK,
                }),
                op(FilterPrimitiveKind::Blend {
                    source: FilterInput::SourceGraphic,
                    backdrop: FilterInput::Result(FilterId(0)),
                    mode: peniko::Mix::Multiply,
                    composite,
                }),
            ],
            output: FilterInput::Result(FilterId(1)),
        };
        let mut scene = Scene::new();
        Painter::new(&mut scene).with_group(GroupRef::new().with_filter_graph(&graph), |p| {
            p.fill_rect(SURFACE, Color::from_rgba8(255, 255, 255, 128));
        });
        let mut scene = imaging_scene_io::SceneArchive::capture(&scene, 16, 8)
            .unwrap()
            .to_scene()
            .unwrap();
        let image = imaging_tiny_skia::TinySkiaRenderer::new()
            .render_source(&mut scene, 16, 8)
            .unwrap();
        assert_eq!(&image.data[..4], &[0, 0, 0, alpha]);
    }
}

#[cfg(feature = "tiny_skia")]
#[test]
fn tiny_skia_tiles_the_natural_bounds_of_the_selected_result() {
    let graph = FilterGraph {
        region: SURFACE,
        primitives: vec![
            FilterPrimitive {
                working_region: None,
                output_region: Some(Rect::new(1.0, 0.0, 3.0, 8.0)),
                color_space: FilterColorSpace::Srgb,
                kind: FilterPrimitiveKind::Flood {
                    color: Color::WHITE,
                },
            },
            FilterPrimitive {
                working_region: None,
                output_region: None,
                color_space: FilterColorSpace::Srgb,
                kind: FilterPrimitiveKind::Offset {
                    input: FilterInput::Result(FilterId(0)),
                    offset: kurbo::Vec2::new(3.0, 0.0),
                },
            },
            FilterPrimitive {
                working_region: None,
                output_region: None,
                color_space: FilterColorSpace::Srgb,
                kind: FilterPrimitiveKind::ColorMatrix {
                    input: FilterInput::Result(FilterId(1)),
                    matrix: imaging::filter::ColorMatrix::Saturate(1.0),
                },
            },
            FilterPrimitive {
                working_region: None,
                output_region: None,
                color_space: FilterColorSpace::Srgb,
                kind: FilterPrimitiveKind::Tile {
                    input: FilterInput::Result(FilterId(2)),
                },
            },
            FilterPrimitive {
                working_region: None,
                output_region: None,
                color_space: FilterColorSpace::Srgb,
                kind: FilterPrimitiveKind::Flood {
                    color: Color::BLACK,
                },
            },
        ],
        output: FilterInput::Result(FilterId(3)),
    };
    let mut scene = Scene::new();
    Painter::new(&mut scene).with_group(GroupRef::new().with_filter_graph(&graph), |_| {});
    let image = imaging_tiny_skia::TinySkiaRenderer::new()
        .render_source(&mut &scene, 16, 8)
        .unwrap();
    assert!(image.data.iter().all(|&channel| channel == 255));
}

#[cfg(feature = "tiny_skia")]
#[test]
fn tiny_skia_convolution_samples_the_input_outside_the_output_crop() {
    let graph = FilterGraph {
        region: SURFACE,
        primitives: vec![
            FilterPrimitive {
                working_region: None,
                output_region: Some(Rect::new(3.0, 0.0, 4.0, 8.0)),
                color_space: FilterColorSpace::Srgb,
                kind: FilterPrimitiveKind::Flood {
                    color: Color::WHITE,
                },
            },
            FilterPrimitive {
                working_region: None,
                output_region: Some(Rect::new(4.0, 0.0, 5.0, 8.0)),
                color_space: FilterColorSpace::Srgb,
                kind: FilterPrimitiveKind::ConvolveMatrix {
                    input: FilterInput::Result(FilterId(0)),
                    order: [3, 1],
                    target: [1, 0],
                    kernel: vec![0.0, 0.0, 1.0],
                    divisor: 1.0,
                    bias: 0.0,
                    edge_mode: imaging::filter::EdgeMode::None,
                    preserve_alpha: false,
                },
            },
        ],
        output: FilterInput::Result(FilterId(1)),
    };
    let mut scene = Scene::new();
    Painter::new(&mut scene).with_group(GroupRef::new().with_filter_graph(&graph), |_| {});
    let image = imaging_tiny_skia::TinySkiaRenderer::new()
        .render_source(&mut &scene, 16, 8)
        .unwrap();
    for (index, pixel) in image.data.as_chunks::<4>().0.iter().enumerate() {
        let expected = if index % 16 == 4 { [255; 4] } else { [0; 4] };
        assert_eq!(*pixel, expected, "pixel {index}");
    }
}

#[cfg(feature = "tiny_skia")]
#[test]
fn tiny_skia_rejects_clips_that_cross_filter_graph_groups() {
    let graph = FilterGraph {
        region: SURFACE,
        primitives: vec![],
        output: FilterInput::SourceGraphic,
    };
    let group = GroupRef::new().with_filter_graph(&graph);
    let clip = imaging::ClipRef::fill(Rect::new(2.0, 0.0, 4.0, 8.0));
    let mut renderer = imaging_tiny_skia::TinySkiaRenderer::new();
    for clip_first in [false, true] {
        let mut scene = Scene::new();
        let mut p = Painter::new(&mut scene);
        if clip_first {
            p.push_clip(clip.clone());
            p.push_group(group.clone());
            p.pop_clip();
            p.fill_rect(SURFACE, Color::WHITE);
            p.pop_group();
        } else {
            p.push_group(group.clone());
            p.push_clip(clip.clone());
            p.pop_group();
            p.fill_rect(SURFACE, Color::WHITE);
            p.pop_clip();
        }
        let err = scene.validate().unwrap_err();
        let expected = if clip_first {
            imaging::validation::ValidationErrorKind::PopClipInsideGroup
        } else {
            imaging::validation::ValidationErrorKind::PopGroupInsideClip
        };
        assert_eq!(err.kind, expected);
        assert!(matches!(
            renderer.render_source(&mut &scene, 16, 8),
            Err(imaging_tiny_skia::Error::InvalidSource(error)) if error == err
        ));
    }
    let mut corrected = Scene::new();
    Painter::new(&mut corrected).with_clip(clip, |p| {
        p.with_group(group, |p| p.fill_rect(SURFACE, Color::WHITE));
    });
    let image = renderer.render_source(&mut &corrected, 16, 8).unwrap();
    assert_eq!(image.data[3], 0);
    assert_eq!(image.data[2 * 4 + 3], 255);
}

#[cfg(feature = "tiny_skia")]
#[test]
fn tiny_skia_rejects_morphology_with_one_zero_radius() {
    for radius in [kurbo::Vec2::new(2.0, 0.0), kurbo::Vec2::new(0.0, 2.0)] {
        let graph = FilterGraph {
            region: SURFACE,
            primitives: vec![FilterPrimitive {
                working_region: None,
                output_region: None,
                color_space: FilterColorSpace::Srgb,
                kind: FilterPrimitiveKind::Morphology {
                    input: FilterInput::SourceGraphic,
                    operator: imaging::filter::MorphologyOperator::Dilate,
                    radius,
                },
            }],
            output: FilterInput::Result(FilterId(0)),
        };
        let mut scene = Scene::new();
        Painter::new(&mut scene).with_group(GroupRef::new().with_filter_graph(&graph), |p| {
            p.fill_rect(Rect::new(2.0, 2.0, 4.0, 4.0), Color::WHITE);
        });
        scene.validate().unwrap();
        assert!(matches!(
            imaging_tiny_skia::TinySkiaRenderer::new().render_source(&mut &scene, 16, 8),
            Err(imaging_tiny_skia::Error::UnsupportedFilter)
        ));
    }
}

fn check_filter_graph_rejection(
    renderer: &mut dyn ImageRenderer,
    expected: RenderUnsupportedError,
) {
    let mut image = Scene::new();
    let brush = imaging::ImageBrush::new(imaging::ExternalImage::new(16, 8, ImageAlphaType::Alpha));
    Painter::new(&mut image).draw_image(&brush, Affine::IDENTITY);
    let graph = FilterGraph {
        region: SURFACE,
        primitives: vec![FilterPrimitive {
            working_region: None,
            output_region: Some(SURFACE),
            color_space: FilterColorSpace::Srgb,
            kind: FilterPrimitiveKind::Image {
                scene: Box::new(image),
            },
        }],
        output: FilterInput::Result(FilterId(0)),
    };
    let filtered = GroupRef::new().with_filter_graph(&graph);
    let mut filtered_scene = Scene::new();
    Painter::new(&mut filtered_scene).with_group(filtered.clone(), |_| {});
    let filtered_mask = MaskRef::new(MaskMode::Alpha, &filtered_scene);
    let mut solid_scene = Scene::new();
    Painter::new(&mut solid_scene).fill_rect(SURFACE, Color::WHITE);
    let solid_mask = MaskRef::new(MaskMode::Alpha, &solid_scene);

    for group in [
        filtered.clone(),
        filtered.with_mask(solid_mask),
        GroupRef::new().with_mask(filtered_mask),
    ] {
        let mut scene = Scene::new();
        Painter::new(&mut scene).with_group(group, |painter| {
            painter.fill_rect(SURFACE, Color::WHITE);
        });
        assert!(
            matches!(
                renderer.render_source(&mut &scene, 16, 8),
                Err(imaging::ImageRendererError::Unsupported(error))
                    if core::mem::discriminant(&error) == core::mem::discriminant(&expected)
            ),
            "filter graph requires an explicit capability error"
        );
    }
}

fn check_source_validation(renderer: &mut dyn ImageRenderer) {
    let mut calls = 0;
    let mut invalid = |sink: &mut dyn imaging::PaintSink| {
        calls += 1;
        Painter::new(sink).with_group(
            GroupRef::new()
                .with_filters(&[imaging::Filter::blur(f64::MAX)])
                .with_filter_transform(Affine::scale(2.0)),
            |p| p.fill_rect(SURFACE, Color::WHITE),
        );
    };
    let mut recording = Scene::new();
    invalid(&mut recording);
    let expected = recording.validate().unwrap_err();
    for source in [
        &mut recording as &mut dyn imaging::render::RenderSource,
        &mut invalid,
    ] {
        let Err(imaging::ImageRendererError::Content(
            imaging::render::RenderContentError::InvalidSource(error),
        )) = renderer.render_source(source, 16, 8)
        else {
            panic!("expected invalid filter parameters to fail shared validation");
        };
        assert_eq!(
            error, expected,
            "both source types must report the same error"
        );
    }
    assert_eq!(calls, 2, "one call to record and one call to render");
}

fn check_alpha_mask_contract(renderer: &mut dyn ImageRenderer) {
    check_source_validation(renderer);

    // Two placements overlap in the middle. Group opacity must be applied once,
    // including in the overlap, when streaming directly to the renderer.
    let mut tile = Scene::new();
    Painter::new(&mut tile).fill_rect(Rect::new(0., 0., 8., 8.), Color::WHITE);
    let mut frame = |sink: &mut dyn imaging::PaintSink| {
        Painter::new(sink).with_group(GroupRef::opacity(0.5), |p| {
            p.replay_transformed(&tile, Affine::translate((2., 0.)));
            p.replay_transformed(&tile, Affine::translate((6., 0.)));
        });
    };
    let image = renderer.render_source(&mut frame, 16, 8).unwrap();
    for (i, pixel) in image.data.as_chunks::<4>().0.iter().enumerate() {
        let x = i % 16;
        let alpha = if (2..14).contains(&x) { 128 } else { 0 };
        assert!(pixel[3].abs_diff(alpha) <= 1, "pixel {i}: {pixel:?}");
    }

    let mut isolated = Scene::new();
    let mut p = Painter::new(&mut isolated);
    p.fill_rect(SURFACE, Color::from_rgb8(0, 0, 255));
    p.with_group(GroupRef::new(), |p| {
        p.fill(SURFACE, Color::from_rgb8(255, 0, 0))
            .composite(Composite::new(peniko::Mix::Multiply.into(), 1.0))
            .draw();
    });
    let image = renderer.render_source(&mut &isolated, 16, 8).unwrap();
    let expected = [255, 0, 0, 255];
    assert!(
        image
            .data
            .chunks_exact(expected.len())
            .all(|pixel| pixel == expected),
        "default groups must isolate child blending from the parent backdrop: {:?}",
        &image.data[..4]
    );

    let mut empty = Scene::new();
    let mut p = Painter::new(&mut empty);
    p.with_group(GroupRef::new(), |p| {
        p.with_group(
            GroupRef::new().with_clip(imaging::ClipRef::fill(Rect::ZERO)),
            |p| {
                p.fill_rect(SURFACE, Color::BLACK);
                p.with_group(GroupRef::new(), |p| p.fill_rect(SURFACE, Color::BLACK));
            },
        );
        p.fill_rect(Rect::new(0.0, 0.0, 4.0, 8.0), Color::WHITE);
    });
    let image = renderer.render_source(&mut &empty, 16, 8).unwrap();
    assert_eq!(
        image.data[(4 * 16 + 2) * 4 + 3],
        255,
        "empty nested groups must preserve the parent layer"
    );
    assert_eq!(
        image.data[(4 * 16 + 12) * 4 + 3],
        0,
        "empty group clips must discard their content"
    );

    // A cropped glyph mask must preserve the image brush's run and brush transforms.
    use skrifa::MetadataProvider as _;
    let bytes = include_bytes!("../../test_assets/fonts/NotoSans-Regular.ttf");
    let glyph = skrifa::FontRef::new(bytes)
        .unwrap()
        .charmap()
        .map('M')
        .unwrap();
    let font = peniko::FontData::new(Blob::new(Arc::new(bytes)), 0);
    let image = imaging::ImageBrush::new(ImageData {
        data: Blob::new(Arc::new([255_u8, 0, 0, 255, 0, 0, 255, 255])),
        width: 2,
        height: 1,
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
    })
    .with_sampler(peniko::ImageSampler::default().with_quality(peniko::ImageQuality::Low));
    let mut text = Scene::new();
    Painter::new(&mut text).with_group(
        GroupRef::new().with_clip(imaging::ClipRef::fill(Rect::new(2.0, 1.0, 14.0, 8.0))),
        |p| {
            p.glyphs(&font, &image)
                .font_size(8.0)
                .transform(Affine::translate((3.0, 7.0)))
                .brush_transform(Some(Affine::scale(4.0)))
                .fill_glyphs([imaging::record::Glyph {
                    id: glyph.to_u32(),
                    x: 0.0,
                    y: 0.0,
                }]);
        },
    );
    let image = renderer.render_source(&mut &text, 16, 8).unwrap();
    let mut painted = 0;
    let (pixels, _) = image.data.as_chunks::<4>();
    for (index, pixel) in pixels.iter().enumerate() {
        if pixel[3] < 32 {
            continue;
        }
        painted += 1;
        let x = index % 16;
        let expected = if x < 7 { [255, 0, 0] } else { [0, 0, 255] };
        assert!(
            pixel[..3]
                .iter()
                .zip(expected)
                .all(|(a, b)| a.abs_diff(b) <= 2),
            "glyph brush at x={x}: {pixel:?}, expected {expected:?}"
        );
    }
    assert!(painted > 0, "glyphs inside an offset group must render");

    let mut mask = Scene::new();
    let mut painter = Painter::new(&mut mask);
    painter.fill_rect(
        Rect::new(0.0, 0.0, 8.0, 8.0),
        Color::from_rgba8(0, 0, 255, 128),
    );
    painter.fill_rect(
        Rect::new(4.0, 0.0, 12.0, 8.0),
        Color::from_rgba8(255, 0, 0, 128),
    );
    // The alpha of the isolated mask must include destructive composition.
    painter
        .fill(Rect::new(6.0, 0.0, 8.0, 8.0), Color::WHITE)
        .composite(Composite::new(Compose::DestOut.into(), 1.0))
        .draw();

    let mut scene = Scene::new();
    Painter::new(&mut scene).with_group(
        GroupRef::new()
            .with_mask_transformed(
                MaskRef::new(MaskMode::Alpha, &mask),
                Affine::translate((2.0, 0.0)),
            )
            .with_composite(Composite::new(Compose::SrcOver.into(), 0.5)),
        |content| content.fill_rect(SURFACE, Color::WHITE),
    );
    let image = renderer.render_source(&mut &scene, 16, 8).unwrap();
    for y in 0..8 {
        for x in 0..16 {
            let expected: u8 = match x {
                2..=5 | 10..=13 => 64,
                6..=7 => 96,
                _ => 0,
            };
            let pixel = &image.data[(y * 16 + x) * 4..][..4];
            assert!(
                pixel[3].abs_diff(expected) <= 1,
                "mask alpha at ({x}, {y}): {pixel:?}, expected {expected}"
            );
            if expected != 0 {
                assert_eq!(
                    &pixel[..3],
                    &[255; 3],
                    "mask RGB must not color the content"
                );
            }
        }
    }

    // A premultiplied BGRA image inside a nested mask uses the same image path as normal paint.
    let image = ImageData {
        data: Blob::new(Arc::new([128_u8, 0, 0, 128].repeat(4))),
        width: 2,
        height: 2,
        format: ImageFormat::Bgra8,
        alpha_type: ImageAlphaType::AlphaPremultiplied,
    };
    let inner = Painter::<Scene>::record_mask(MaskMode::Alpha, |p| {
        p.draw_image(&image, Affine::scale(4.0));
    });
    let outer = Painter::<Scene>::record_mask(MaskMode::Alpha, |p| {
        p.with_group(GroupRef::new().with_mask(inner.as_ref()), |p| {
            p.fill_rect(SURFACE, Color::BLACK);
        });
    });
    let mut scene = Scene::new();
    Painter::new(&mut scene).with_group(GroupRef::new().with_mask(outer.as_ref()), |p| {
        p.fill_rect(SURFACE, Color::WHITE);
    });
    let image = renderer.render_source(&mut &scene, 16, 8).unwrap();
    assert!(
        image.data[(4 * 16 + 4) * 4 + 3].abs_diff(128) <= 1,
        "nested image mask preserves alpha"
    );
    assert_eq!(
        image.data[(4 * 16 + 12) * 4 + 3],
        0,
        "outside nested mask is transparent"
    );

    let mask = Painter::<Scene>::record_mask(MaskMode::Alpha, |p| {
        p.fill_rect(Rect::new(4.0, 4.0, 12.0, 6.0), Color::WHITE);
    });
    let mut nested = Scene::new();
    Painter::new(&mut nested).with_group(
        GroupRef::new().with_clip(imaging::ClipRef::fill(Rect::new(2.0, 2.0, 14.0, 8.0))),
        |p| {
            p.with_group(GroupRef::new().with_mask(mask.as_ref()), |p| {
                p.fill_rect(SURFACE, Color::WHITE);
            });
        },
    );
    let image = renderer.render_source(&mut &nested, 16, 8).unwrap();
    assert_eq!(
        image.data[(5 * 16 + 6) * 4 + 3],
        255,
        "localized masks stay aligned inside an offset parent layer"
    );
    assert_eq!(
        image.data[(5 * 16 + 13) * 4 + 3],
        0,
        "localized mask bounds stay in scene coordinates"
    );

    let empty = Scene::new();
    let mut scene = Scene::new();
    Painter::new(&mut scene).with_group(
        GroupRef::new().with_mask(MaskRef::new(MaskMode::Alpha, &empty)),
        |p| p.fill_rect(SURFACE, Color::WHITE),
    );
    let image = renderer.render_source(&mut &scene, 16, 8).unwrap();
    let (pixels, _) = image.data.as_chunks::<4>();
    assert!(
        pixels.iter().all(|pixel| pixel[3] == 0),
        "an empty mask must clear the entire group"
    );
}

#[cfg(any(
    feature = "tiny_skia",
    feature = "vello_cpu",
    feature = "skia",
    feature = "vello_gpu"
))]
fn check_filter_contract(renderer: &mut dyn ImageRenderer) {
    check_filter_coordinates(renderer);
    check_filter_regions(renderer);
    // Finite core geometry can exceed a backend's numeric or kernel limits.
    for filter in [
        imaging::Filter::blur(f64::from(f32::MAX) * 2.0),
        imaging::Filter::offset(f64::from(f32::MAX) * 2.0, 0.0),
    ] {
        let mut unsupported = Scene::new();
        Painter::new(&mut unsupported).with_group(GroupRef::new().with_filters(&[filter]), |p| {
            p.fill_rect(SURFACE, Color::WHITE);
        });
        unsupported.validate().unwrap();
        assert!(
            matches!(
                renderer.render_source(&mut &unsupported, 16, 8),
                Err(imaging::ImageRendererError::Unsupported(
                    RenderUnsupportedError::Filter
                ))
            ),
            "backend limits must be reported separately from invalid source parameters"
        );
    }
    let mask = Painter::<Scene>::record_mask(MaskMode::Alpha, |p| {
        p.fill_rect(Rect::new(0.0, 0.0, 4.0, 8.0), Color::WHITE);
    });
    let mut scene = Scene::new();
    Painter::new(&mut scene).with_group(
        GroupRef::new()
            .with_mask(mask.as_ref())
            .with_filters(&[imaging::Filter::offset(4.0, 0.0)]),
        |p| p.fill_rect(Rect::new(0.0, 0.0, 4.0, 8.0), Color::WHITE),
    );
    let image = renderer.render_source(&mut &scene, 16, 8).unwrap();
    let (pixels, _) = image.data.as_chunks::<4>();
    assert!(
        pixels.iter().all(|pixel| pixel[3] == 0),
        "filters must run before masks: the offset moves all content outside the mask"
    );

    let mut scene = Scene::new();
    Painter::new(&mut scene).with_group(
        GroupRef::new()
            .with_filters(&[
                imaging::Filter::offset(2.0, 0.0),
                imaging::Filter::offset(2.0, 0.0),
            ])
            .with_composite(Composite::new(Compose::SrcOver.into(), 0.5)),
        |p| p.fill_rect(Rect::new(0.0, 0.0, 4.0, 8.0), Color::WHITE),
    );
    let image = renderer.render_source(&mut &scene, 16, 8).unwrap();
    for y in 0..8 {
        for x in 0..16 {
            let expected = if (4..8).contains(&x) { 128 } else { 0 };
            let alpha = image.data[(y * 16 + x) * 4 + 3];
            assert!(
                alpha.abs_diff(expected) <= 1,
                "filter chain at ({x}, {y}): {alpha}, expected {expected}; group alpha applies once after both offsets"
            );
        }
    }
    // The isolated clip constrains the filtered result, not the filter's input.
    let mut scene = Scene::new();
    Painter::new(&mut scene).with_group(
        GroupRef::new()
            .with_clip(imaging::ClipRef::fill(Rect::new(4.0, 0.0, 8.0, 8.0)))
            .with_filters(&[imaging::Filter::offset(4.0, 0.0)]),
        |p| p.fill_rect(Rect::new(0.0, 0.0, 4.0, 8.0), Color::WHITE),
    );
    let image = renderer.render_source(&mut &scene, 16, 8).unwrap();
    assert_eq!(
        image.data[(4 * 16 + 6) * 4 + 3],
        255,
        "source outside the isolated clip can contribute to its filtered result"
    );
    assert_eq!(
        image.data[(4 * 16 + 2) * 4 + 3],
        0,
        "the isolated clip constrains the result"
    );

    // Flood replaces the source even when there are no draws to provide content bounds.
    let mut scene = Scene::new();
    Painter::new(&mut scene).with_group(
        GroupRef::new().with_filters(&[imaging::Filter::flood(Color::from_rgba8(255, 0, 0, 128))]),
        |_| {},
    );
    let image = renderer.render_source(&mut &scene, 16, 8).unwrap();
    let expected = [255, 0, 0, 128];
    for pixel in image.data.chunks_exact(expected.len()) {
        assert_eq!(
            pixel, expected,
            "flood must not depend on source draw bounds"
        );
    }

    // These filters do not commute: the second flood must replace the first.
    let mut scene = Scene::new();
    Painter::new(&mut scene).with_group(
        GroupRef::new().with_filters(&[
            imaging::Filter::flood(Color::from_rgb8(255, 0, 0)),
            imaging::Filter::flood(Color::from_rgba8(0, 0, 255, 128)),
        ]),
        |_| {},
    );
    let image = renderer.render_source(&mut &scene, 16, 8).unwrap();
    let expected = [0, 0, 255, 128];
    for pixel in image.data.chunks_exact(expected.len()) {
        assert_eq!(pixel, expected, "filters must run in slice order");
    }
}

#[cfg(any(
    feature = "skia",
    feature = "tiny_skia",
    feature = "vello_cpu",
    feature = "vello_gpu"
))]
fn check_filter_regions(renderer: &mut dyn ImageRenderer) {
    let graph = FilterGraph {
        region: SURFACE,
        primitives: vec![FilterPrimitive {
            working_region: Some(Rect::new(4., 0., 12., 8.)),
            output_region: Some(Rect::new(6., 2., 14., 6.)),
            color_space: FilterColorSpace::Srgb,
            kind: FilterPrimitiveKind::Offset {
                input: FilterInput::SourceGraphic,
                offset: kurbo::Vec2::new(4., 0.),
            },
        }],
        output: FilterInput::Result(FilterId(0)),
    };
    let mut scene = Scene::new();
    Painter::new(&mut scene).with_group(GroupRef::new().with_filter_graph(&graph), |p| {
        p.fill_rect(SURFACE, Color::WHITE);
    });
    let mut scene = imaging_scene_io::SceneArchive::capture(&scene, 16, 8)
        .unwrap()
        .to_scene()
        .unwrap();
    let image = renderer.render_source(&mut scene, 16, 8).unwrap();
    let alpha = |x: usize, y: usize| image.data[(y * 16 + x) * 4 + 3];
    assert_eq!(
        alpha(7, 3),
        0,
        "working region must exclude the read at x=3"
    );
    assert_eq!(alpha(8, 3), 255, "output region must allow the read at x=4");
    assert_eq!(
        alpha(12, 3),
        0,
        "working region must exclude the write at x=12"
    );
    assert_eq!(
        alpha(8, 1),
        0,
        "output region must exclude the write at y=1"
    );
}

#[cfg(any(
    feature = "tiny_skia",
    feature = "vello_cpu",
    feature = "skia",
    feature = "vello_gpu"
))]
fn check_filter_coordinates(renderer: &mut dyn ImageRenderer) {
    // Prefixing a recorded scene must transform the effect along with its source and mask.
    for masked in [false, true] {
        let mask = Painter::<Scene>::record_mask(MaskMode::Alpha, |p| {
            p.fill_rect(Rect::new(2.0, 0.0, 4.0, 4.0), Color::WHITE);
        });
        let mut source = Scene::new();
        let filters = [imaging::Filter::offset(1.0, 0.0)];
        let mut group = GroupRef::new()
            .with_filters(&filters)
            .with_filter_transform(Affine::translate((50.0, 50.0)) * Affine::scale(2.0));
        if masked {
            group = group.with_mask(mask.as_ref());
        }
        Painter::new(&mut source).with_group(group, |p| {
            p.fill_rect(Rect::new(0.0, 0.0, 2.0, 4.0), Color::WHITE);
        });
        let mut scene = Scene::new();
        imaging::record::replay_transformed(&source, &mut scene, Affine::scale(2.0));
        assert_eq!(
            scene.paint_bounds().unwrap(),
            imaging::record::PaintBounds::Bounded(Rect::new(4., 0., 8., 8.)),
            "the transformed offset must predict the rendered strip, masked={masked}"
        );
        let image = renderer.render_source(&mut &scene, 16, 8).unwrap();
        let (pixels, _) = image.data.as_chunks::<4>();
        for (index, pixel) in pixels.iter().enumerate() {
            let expected = if (4..8).contains(&(index % 16)) {
                255
            } else {
                0
            };
            assert_eq!(
                pixel[3], expected,
                "transformed filter at pixel {index}, masked={masked}"
            );
        }
    }

    // A singular filter transform collapses the offset, without hiding the source.
    let mut scene = Scene::new();
    Painter::new(&mut scene).with_group(
        GroupRef::new()
            .with_filters(&[imaging::Filter::offset(4.0, 0.0)])
            .with_filter_transform(Affine::scale(0.0)),
        |p| p.fill_rect(Rect::new(0.0, 0.0, 2.0, 8.0), Color::WHITE),
    );
    let image = renderer.render_source(&mut &scene, 16, 8).unwrap();
    assert_eq!(
        image.data[(4 * 16 + 1) * 4 + 3],
        255,
        "collapsed filter coordinates preserve the source"
    );
    assert_eq!(
        image.data[(4 * 16 + 5) * 4 + 3],
        0,
        "a collapsed offset must not move the source"
    );

    // Scaling an effect's coordinates must agree with specifying its device-space parameters.
    for shadow in [false, true] {
        let effect = |sigma, dx| {
            if shadow {
                imaging::Filter::DropShadow {
                    dx,
                    dy: 0.0,
                    std_deviation_x: sigma,
                    std_deviation_y: sigma,
                    color: Color::from_rgba8(255, 0, 0, 128),
                }
            } else {
                imaging::Filter::blur(sigma)
            }
        };
        let mut images = Vec::new();
        for (sigma, dx, transform, replay) in [
            (1.0, 1.0, Affine::scale(2.0), false),
            (2.0, 2.0, Affine::IDENTITY, false),
            (1.0, 1.0, Affine::IDENTITY, true),
        ] {
            let mut scene = Scene::new();
            let rect = if replay {
                Rect::new(3.0, 1.0, 5.0, 3.0)
            } else {
                Rect::new(6.0, 2.0, 10.0, 6.0)
            };
            Painter::new(&mut scene).with_group(
                GroupRef::new()
                    .with_filters(&[effect(sigma, dx)])
                    .with_filter_transform(transform),
                |p| p.fill_rect(rect, Color::WHITE),
            );
            if replay {
                let mut transformed = Scene::new();
                imaging::record::replay_transformed(&scene, &mut transformed, Affine::scale(2.0));
                scene = transformed;
            }
            images.push(renderer.render_source(&mut &scene, 16, 8).unwrap());
        }
        for image in &images[1..] {
            for (a, b) in images[0].data.iter().zip(&image.data) {
                assert!(
                    a.abs_diff(*b) <= 1,
                    "scaled filter differs: {a} vs {b}, shadow={shadow}"
                );
            }
        }
    }
}

#[test]
#[cfg(feature = "skia")]
fn skia_rotated_anisotropic_blur() {
    let mut renderer = imaging_skia::SkiaCpuRenderer::new();
    for masked in [false, true] {
        let mask = Painter::<Scene>::record_mask(MaskMode::Alpha, |p| {
            p.fill_rect(Rect::new(0.0, 0.0, 32.0, 32.0), Color::WHITE);
        });
        let filters = [imaging::Filter::blur_xy(4.0, 0.5)];
        let mut group = GroupRef::new()
            .with_filters(&filters)
            .with_filter_transform(Affine::rotate(core::f64::consts::FRAC_PI_4));
        if masked {
            group = group.with_mask(mask.as_ref());
        }
        let mut scene = Scene::new();
        Painter::new(&mut scene).with_group(group, |p| {
            p.fill_rect(Rect::new(15.0, 15.0, 17.0, 17.0), Color::WHITE);
        });
        let image = renderer.render_source(&mut &scene, 32, 32).unwrap();
        let along = image.data[(19 * 32 + 19) * 4 + 3];
        let across = image.data[(12 * 32 + 19) * 4 + 3];
        assert!(
            along > across + 5,
            "anisotropic blur must rotate its kernel: {along} vs {across}, masked={masked}"
        );
    }
}

#[cfg(any(feature = "tiny_skia", feature = "skia"))]
fn check_backdrop(renderer: &mut dyn ImageRenderer) {
    use imaging::{ClipRef, Filter};

    let red = Color::from_rgb8(255, 0, 0);
    let blue = Color::from_rgb8(0, 0, 255);
    let panel = Rect::new(8., 0., 12., 8.);
    let backdrop_graph = FilterGraph {
        region: Rect::new(0., 0., 8., 4.),
        primitives: vec![FilterPrimitive {
            working_region: None,
            output_region: None,
            color_space: FilterColorSpace::Srgb,
            kind: FilterPrimitiveKind::Offset {
                input: FilterInput::SourceGraphic,
                offset: kurbo::Vec2::new(2., 0.),
            },
        }],
        output: FilterInput::Result(FilterId(0)),
    };
    let chain = [Filter::offset(1., 0.), Filter::offset(1., 0.)];
    for backdrop in [
        GroupRef::new().with_backdrop_filters(&chain),
        GroupRef::new().with_backdrop_filter_graph(&backdrop_graph),
    ] {
        // Read outside the output clip, keep foreground filters separate, and
        // apply the mask and group opacity to the combined result exactly once.
        let mask = Painter::<Scene>::record_mask(MaskMode::Alpha, |p| {
            p.fill_rect(Rect::new(7., 0., 10., 8.), Color::WHITE);
        });
        let mut scene = Scene::new();
        let mut p = Painter::new(&mut scene);
        p.fill_rect(SURFACE, Color::WHITE);
        p.with_group(
            GroupRef::new().with_clip(ClipRef::fill(Rect::new(3., 0., 14., 8.))),
            |p| {
                p.fill_rect(Rect::new(4., 0., 8., 8.), red);
                p.with_group(
                    backdrop
                        .with_clip(ClipRef::fill(panel))
                        .with_mask(mask.as_ref())
                        .with_filter_transform(Affine::scale(2.))
                        .with_filters(&[Filter::offset(0.5, 0.)])
                        .with_composite(Composite::new(Compose::SrcOver.into(), 0.5)),
                    |p| p.fill_rect(Rect::new(8., 0., 9., 8.), blue),
                );
            },
        );
        let image = renderer.render_source(&mut &scene, 16, 8).unwrap();
        let row = &image.data[4 * 16 * 4..];
        for (x, expected) in [
            (7, [255_u8, 0, 0, 255]),
            (8, [255, 128, 128, 255]),
            (9, [128, 128, 255, 255]),
            (10, [255; 4]),
        ] {
            let pixel = &row[x * 4..x * 4 + 4];
            assert!(
                pixel.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 1),
                "backdrop x={x} got {pixel:?}, expected {expected:?}"
            );
        }
    }

    // The graph crops only its own foreground, leaving the rest of the panel
    // backed by the filtered parent. A nested group must close inside the graph.
    let graph = FilterGraph {
        region: Rect::new(8., 0., 10., 8.),
        primitives: vec![FilterPrimitive {
            working_region: None,
            output_region: None,
            color_space: FilterColorSpace::Srgb,
            kind: FilterPrimitiveKind::Offset {
                input: FilterInput::SourceGraphic,
                offset: kurbo::Vec2::new(1., 0.),
            },
        }],
        output: FilterInput::Result(FilterId(0)),
    };
    let mut scene = Scene::new();
    let mut p = Painter::new(&mut scene);
    p.fill_rect(SURFACE, Color::WHITE);
    p.fill_rect(Rect::new(4., 0., 8., 8.), red);
    p.with_group(
        GroupRef::new()
            .with_clip(ClipRef::fill(panel))
            .with_backdrop_filters(&[Filter::offset(4., 0.)])
            .with_filter_graph(&graph),
        |p| {
            p.with_group(GroupRef::new(), |p| {
                p.fill_rect(Rect::new(8., 0., 9., 8.), blue);
            });
        },
    );
    p.fill_rect(Rect::new(13., 0., 14., 8.), Color::BLACK);
    let image = renderer.render_source(&mut &scene, 16, 8).unwrap();
    let row = &image.data[4 * 16 * 4..];
    assert_eq!(&row[9 * 4..10 * 4], &[0, 0, 255, 255], "graph output");
    assert_eq!(
        &row[11 * 4..12 * 4],
        &[255, 0, 0, 255],
        "outside graph, inside panel"
    );
    assert_eq!(
        &row[13 * 4..14 * 4],
        &[0, 0, 0, 255],
        "later draws reach the parent"
    );

    // The inner backdrop samples the isolated foreground. Red pixels from the
    // root are visible through it, but must never enter its filter input.
    let mut scene = Scene::new();
    let mut p = Painter::new(&mut scene);
    p.fill_rect(SURFACE, Color::WHITE);
    p.fill_rect(Rect::new(4., 0., 8., 8.), red);
    p.with_group(
        GroupRef::new().with_backdrop_filters(&[Filter::offset(0., 0.)]),
        |p| {
            p.fill_rect(Rect::new(4., 0., 6., 8.), blue);
            p.with_group(
                GroupRef::new()
                    .with_clip(ClipRef::fill(panel))
                    .with_backdrop_filters(&[Filter::offset(4., 0.)]),
                |_| {},
            );
        },
    );
    let image = renderer.render_source(&mut &scene, 16, 8).unwrap();
    let row = &image.data[4 * 16 * 4..];
    assert_eq!(&row[8 * 4..9 * 4], &[0, 0, 255, 255], "inner foreground");
    assert_eq!(&row[10 * 4..11 * 4], &[255; 4], "isolated from the root");

    // An empty foreground can still paint. Source-over composites the
    // filtered half-opaque red over the unchanged half-opaque parent.
    let mut scene = Scene::new();
    let mut p = Painter::new(&mut scene);
    p.fill_rect(SURFACE, Color::from_rgba8(255, 0, 0, 128));
    p.with_group(
        GroupRef::new()
            .with_clip(ClipRef::fill(panel))
            .with_backdrop_filters(&[Filter::offset(1., 0.)]),
        |_| {},
    );
    let image = renderer.render_source(&mut &scene, 16, 8).unwrap();
    assert_eq!(image.data[7 * 4 + 3], 128, "outside the panel");
    assert_eq!(
        image.data[8 * 4 + 3],
        192,
        "composite filtered alpha over parent"
    );

    // A clear in the foreground must leave the filtered parent visible.
    let mut scene = Scene::new();
    let mut p = Painter::new(&mut scene);
    p.fill_rect(SURFACE, Color::WHITE);
    p.fill_rect(Rect::new(0., 0., 8., 8.), red);
    p.with_group(
        GroupRef::new()
            .with_clip(ClipRef::fill(panel))
            .with_backdrop_filters(&[Filter::blur(1.)]),
        |p| {
            p.fill(panel, blue)
                .composite(Composite::new(Compose::Clear.into(), 1.))
                .draw();
        },
    );
    let image = renderer.render_source(&mut &scene, 16, 8).unwrap();
    let row = &image.data[4 * 16 * 4..];
    assert_eq!(&row[7 * 4..8 * 4], &[255, 0, 0, 255], "isolated clip");
    assert!((1..255).contains(&row[8 * 4 + 1]), "blur crosses clip edge");
}

#[cfg(feature = "tiny_skia")]
#[test]
fn tiny_skia_backdrop() {
    check_backdrop(&mut imaging_tiny_skia::TinySkiaRenderer::new());
}

#[cfg(feature = "skia")]
#[test]
fn skia_backdrop() {
    check_backdrop(&mut imaging_skia::SkiaCpuRenderer::new());
}

#[test]
#[cfg(feature = "tiny_skia")]
fn tiny_skia_alpha_masks() {
    let mut renderer = imaging_tiny_skia::TinySkiaRenderer::new();
    check_alpha_mask_contract(&mut renderer);
    check_filter_contract(&mut renderer);
    check_filter_graph_rejection(&mut renderer, RenderUnsupportedError::ExternalImage);
}

#[cfg(any(feature = "vello_cpu", feature = "vello_gpu"))]
fn check_vello_offset_chain(renderer: &mut dyn ImageRenderer) {
    let mask = Painter::<Scene>::record_mask(MaskMode::Alpha, |p| {
        p.fill_rect(Rect::new(4.0, 2.0, 16.0, 8.0), Color::WHITE);
    });
    let mut scene = Scene::new();
    Painter::new(&mut scene).with_group(
        GroupRef::new()
            .with_clip(imaging::ClipRef::fill(Rect::new(3.0, 1.0, 8.0, 5.0)))
            .with_mask(mask.as_ref())
            .with_filters(&[
                imaging::Filter::offset(2.0, 1.0),
                imaging::Filter::offset(4.0, 1.0),
            ])
            .with_composite(Composite::new(Compose::SrcOver.into(), 0.5)),
        |p| p.fill_rect(Rect::new(-4.0, -2.0, 4.0, 4.0), Color::WHITE),
    );
    let image = renderer.render_source(&mut &scene, 16, 8).unwrap();
    for y in 0..8 {
        for x in 0..16 {
            let expected = if (4..8).contains(&x) && (2..5).contains(&y) {
                128
            } else {
                0
            };
            let alpha = image.data[(y * 16 + x) * 4 + 3];
            assert!(
                alpha.abs_diff(expected) <= 1,
                "chain at ({x}, {y}): {alpha}, expected {expected}"
            );
        }
    }
}

#[test]
#[cfg(feature = "vello_cpu")]
fn vello_cpu_alpha_masks() {
    let mut renderer = imaging_vello_cpu::VelloCpuRenderer::default();
    check_alpha_mask_contract(&mut renderer);
    check_vello_offset_chain(&mut renderer);
    check_filter_contract(&mut renderer);
    check_filter_graph_rejection(&mut renderer, RenderUnsupportedError::Filter);
}

#[test]
#[cfg(feature = "skia")]
fn skia_alpha_masks() {
    let mut renderer = imaging_skia::SkiaCpuRenderer::new();
    check_alpha_mask_contract(&mut renderer);
    check_filter_contract(&mut renderer);
}

#[cfg(any(feature = "vello", feature = "vello_gpu"))]
use imaging_snapshot_tests::gpu;

#[test]
#[cfg(feature = "vello")]
fn vello_alpha_masks() {
    let Some(mut renderer) = gpu::vello() else {
        return;
    };
    check_alpha_mask_contract(&mut renderer);
    check_filter_graph_rejection(&mut renderer, RenderUnsupportedError::Filter);
}

#[test]
#[cfg(feature = "vello_gpu")]
fn vello_gpu_alpha_masks() {
    let Some(mut renderer) = gpu::vello_gpu() else {
        return;
    };
    check_alpha_mask_contract(&mut renderer);
    check_vello_offset_chain(&mut renderer);
    check_filter_contract(&mut renderer);
    check_filter_graph_rejection(&mut renderer, RenderUnsupportedError::Filter);
}
