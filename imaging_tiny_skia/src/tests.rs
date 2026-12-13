// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use kurbo::Shape as _;

// Portions of this file are derived from the Floem tiny-skia renderer,
// from the Floem project at https://github.com/lapce/floem, under the MIT license.

use super::composite::{TinyBlendMode, apply_layer};
use super::filters::{
    apply_group_filters, blur_pixmap, gaussian_box_radii, render_cached_blurred_rounded_rect,
};
use super::geometry::{affine_scale_components, integer_translation};
use super::images::{cache_scaled_image_pixmap, image_quality_to_filter_quality};
use super::layers::{ClipPath, Layer};
use super::pixels::{LayerPixmap, unpremultiply_channel};
use super::renderer::{
    CacheColor, CpuBufferFormat, CpuBufferTarget, CpuBufferTargetInfo, RendererCaches,
    TinySkiaRenderer,
};
use super::text::{
    GlyphCacheEntry, GlyphCacheKey, GlyphKeyInput, glyph_transform_components, normalize_affine,
    should_retain_glyph_entry,
};
use super::*;
use crate::Error;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use imaging::{BlurredRoundedRect, ClipRef, Composite, FillRef, Filter, PaintSink};
use kurbo::{Affine, BezPath, Point, Rect, Vec2};
use peniko::color::{DynamicColor, Srgb};
use peniko::{BlendMode, Color, Compose, Extend, Gradient, ImageQuality, Mix};
#[cfg(feature = "std")]
use std::time::{Duration, Instant};
use tiny_skia::{FillRule, FilterQuality, Mask, Paint, PathBuilder, Pixmap, Shader, Transform};

use imaging::{GroupRef, MaskMode, Painter, record::Scene};
use peniko::color::{ColorSpaceTag, HueDirection, palette::css};
use peniko::{Blob, ImageAlphaType, ImageData, ImageFormat};

fn ring_path() -> BezPath {
    let mut path = Rect::new(2.0, 2.0, 14.0, 14.0).to_path(0.1);
    path.extend(Rect::new(4.0, 4.0, 12.0, 12.0).to_path(0.1));
    path
}

#[test]
fn invalid_recording_leaves_direct_target_untouched() {
    let mut scene = Scene::new();
    Painter::new(&mut scene).fill_rect(Rect::new(0.0, 0.0, 2.0, 2.0), Color::BLACK);
    scene.pop_clip();
    let mut pixels = [0x5a; 16];
    let result = TinySkiaRenderer::new().render_scene_into_target(
        &scene,
        CpuBufferTarget {
            buffer: &mut pixels,
            width: 2,
            height: 2,
            bytes_per_row: 8,
            format: CpuBufferFormat::RGBA8_OPAQUE,
        },
    );
    let error = result.unwrap_err();
    assert!(matches!(error, Error::InvalidSource(_)));
    assert_eq!(
        alloc::format!("{error}"),
        "validation failed: pop_clip without matching push_clip"
    );
    let source = core::error::Error::source(&error).unwrap();
    assert!(source.is::<ValidateError>());
    assert_eq!(pixels, [0x5a; 16]);
}

#[test]
fn even_odd_fills_preserve_holes_across_brushes_and_composites() {
    let data = ImageData {
        data: Blob::from(vec![255; 4]),
        width: 1,
        height: 1,
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
    };
    let brushes = [
        imaging::Brush::Solid(Color::WHITE),
        imaging::Brush::Gradient(
            Gradient::new_linear((0.0, 0.0), (16.0, 0.0))
                .with_stops([Color::WHITE, Color::WHITE].as_slice()),
        ),
        imaging::Brush::Image(imaging::ImageBrush::new(data.clone())),
        imaging::Brush::Image(
            imaging::ImageBrush::new(data).with_sampler(
                peniko::ImageSampler::default()
                    .with_x_extend(Extend::Repeat)
                    .with_y_extend(Extend::Pad),
            ),
        ),
    ];
    let mut renderer = TinySkiaRenderer::new();
    for brush in brushes {
        for blend in [
            BlendMode::default(),
            Compose::Copy.into(),
            BlendMode::new(Mix::Multiply, Compose::Copy),
        ] {
            for rule in [peniko::Fill::NonZero, peniko::Fill::EvenOdd] {
                let mut scene = Scene::new();
                Painter::new(&mut scene)
                    .fill(ring_path(), &brush)
                    .fill_rule(rule)
                    .composite(Composite::new(blend, 1.0))
                    .draw();
                let image = renderer.render_source(&mut &scene, 16, 16).unwrap();
                assert_eq!(
                    image.data[(3 * 16 + 3) * 4 + 3],
                    255,
                    "ring must be painted"
                );
                let expected = if rule == peniko::Fill::EvenOdd {
                    0
                } else {
                    255
                };
                assert_eq!(
                    image.data[(8 * 16 + 8) * 4 + 3],
                    expected,
                    "hole for {rule:?}, {blend:?}, {brush:?}"
                );
            }
        }
    }
}

#[test]
fn empty_nested_clips_preserve_pixels_and_restore_the_outer_clip() {
    let bounds = Rect::new(0.0, 0.0, 8.0, 8.0);
    let no_path = BezPath::new();
    let mut renderer = TinySkiaRenderer::new();
    for (case, empty_clip) in [
        ("disjoint", ClipRef::fill(Rect::new(6.0, 0.0, 8.0, 8.0))),
        ("zero width", ClipRef::fill(Rect::new(1.5, 1.0, 1.5, 7.0))),
        ("empty path", ClipRef::fill(&no_path)),
    ] {
        let mut scene = Scene::new();
        let mut painter = Painter::new(&mut scene);
        painter.with_clip(ClipRef::fill(Rect::new(0.0, 0.0, 2.0, 8.0)), |p| {
            p.with_clip(empty_clip, |p| {
                p.fill_rect(Rect::new(0.0, 0.0, 8.0, 1.0), Color::WHITE);
                p.with_clip(ClipRef::fill(bounds), |p| {
                    p.fill_rect(Rect::new(0.0, 1.0, 8.0, 2.0), Color::WHITE);
                });
                p.fill_rect(Rect::new(0.0, 2.0, 8.0, 3.0), Color::WHITE);
            });
            p.fill_rect(Rect::new(0.0, 4.0, 8.0, 8.0), css::RED);
        });
        painter.fill_rect(Rect::new(7.0, 7.0, 8.0, 8.0), css::BLUE);

        let image = renderer.render_scene(&scene, 8, 8).unwrap();
        for (index, pixel) in image.data.as_chunks::<4>().0.iter().enumerate() {
            let (x, y) = (index % 8, index / 8);
            let expected = match (x, y) {
                (7, 7) => [0, 0, 255, 255],
                (0..=1, 4..=7) => [255, 0, 0, 255],
                _ => [0; 4],
            };
            assert_eq!(*pixel, expected, "{case} at ({x}, {y})");
        }
    }
}

#[test]
fn empty_clips_suppress_isolated_group_output() {
    let bounds = Rect::new(0.0, 0.0, 8.0, 8.0);
    let mut renderer = TinySkiaRenderer::new();
    for filters in [&[][..], &[Filter::blur(1.0)][..]] {
        for inherited in [false, true] {
            let empty_clip = ClipRef::fill(Rect::new(1.5, 1.0, 1.5, 7.0));
            let mut scene = Scene::new();
            let mut painter = Painter::new(&mut scene);
            let group = GroupRef::new().with_filters(filters);
            let draw = |p: &mut Painter<'_, Scene>| {
                p.with_clip(ClipRef::fill(bounds), |_| {});
                p.fill_rect(bounds, Color::WHITE);
            };
            if inherited {
                painter.with_clip(empty_clip, |p| p.with_group(group, draw));
            } else {
                painter.with_group(group.with_clip(empty_clip), draw);
            }

            let image = renderer.render_scene(&scene, 8, 8).unwrap();
            assert!(
                image.data.iter().all(|&value| value == 0),
                "inherited={inherited}, filters={filters:?}"
            );
        }
    }
}

#[test]
fn isolated_group_clip_pop_restores_inherited_clip() {
    let bounds = Rect::new(0.0, 0.0, 8.0, 8.0);
    let mut renderer = TinySkiaRenderer::new();
    let mut render = |push_local_clip| {
        let mut scene = Scene::new();
        let mut painter = Painter::new(&mut scene);
        painter.with_clip(ClipRef::fill(Rect::new(1.5, 0.0, 4.5, 8.0)), |p| {
            p.with_group(GroupRef::new(), |p| {
                if push_local_clip {
                    p.with_clip(ClipRef::fill(bounds), |_| {});
                }
                p.fill_rect(bounds, Color::WHITE);
            });
        });
        renderer.render_scene(&scene, 8, 8).unwrap().data
    };

    let actual = render(true);
    let expected = render(false);
    for (y, (actual, expected)) in actual
        .as_chunks::<{ 8 * 4 }>()
        .0
        .iter()
        .zip(expected.as_chunks::<{ 8 * 4 }>().0)
        .enumerate()
    {
        assert_eq!(actual, expected, "row {y}");
    }
}

#[test]
fn even_odd_clips_preserve_holes_in_nested_and_offset_groups() {
    let mut renderer = TinySkiaRenderer::new();
    for isolated in [false, true] {
        let mut scene = Scene::new();
        let path = ring_path();
        let mut painter = Painter::new(&mut scene);
        painter.with_group(
            GroupRef::new().with_clip(ClipRef::fill(Rect::new(1.0, 1.0, 15.0, 15.0))),
            |p| {
                let clip = ClipRef::fill_with_rule(&path, peniko::Fill::EvenOdd);
                if isolated {
                    p.with_group(GroupRef::new().with_clip(clip), |p| {
                        p.fill_rect(Rect::new(0.0, 0.0, 16.0, 16.0), Color::WHITE);
                    });
                } else {
                    p.with_clip(clip, |p| {
                        p.fill_rect(Rect::new(0.0, 0.0, 16.0, 16.0), Color::WHITE);
                    });
                }
            },
        );
        let image = renderer.render_source(&mut &scene, 16, 16).unwrap();
        assert_eq!(image.data[(3 * 16 + 3) * 4 + 3], 255);
        assert_eq!(image.data[(8 * 16 + 8) * 4 + 3], 0, "isolated={isolated}");
    }
}

#[test]
fn groups_clipped_beyond_the_surface_keep_their_destination_origin() {
    let mut renderer = TinySkiaRenderer::new();
    for blend in [BlendMode::default(), Mix::Multiply.into()] {
        let mut scene = Scene::new();
        let mut painter = Painter::new(&mut scene);
        painter.fill_rect(Rect::new(0.0, 0.0, 16.0, 16.0), Color::WHITE);
        painter.with_group(
            GroupRef::new()
                .with_clip(ClipRef::fill(Rect::new(-2.0, -2.0, 18.0, 18.0)))
                .with_composite(Composite::new(blend, 1.0)),
            |p| p.fill_rect(Rect::new(-4.0, -4.0, 20.0, 20.0), Color::BLACK),
        );
        let image = renderer.render_source(&mut &scene, 16, 16).unwrap();
        let expected = [0, 0, 0, 255];
        assert!(
            image
                .data
                .chunks_exact(expected.len())
                .all(|pixel| pixel == expected),
            "cropping must preserve source placement for {blend:?}"
        );
    }
}

#[test]
fn backdrop_filters_work_inside_alpha_masks() {
    let mut scene = Scene::new();
    let mask = Painter::<Scene>::record_mask(MaskMode::Alpha, |p| {
        p.fill_rect(Rect::new(1., 0., 3., 8.), Color::WHITE);
        p.with_group(
            GroupRef::new().with_backdrop_filters(&[Filter::offset(4., 0.)]),
            |_| {},
        );
    });
    Painter::new(&mut scene).with_group(GroupRef::new().with_mask(mask.as_ref()), |p| {
        p.fill_rect(Rect::new(0., 0., 8., 8.), Color::WHITE);
    });
    let image = TinySkiaRenderer::new().render_scene(&scene, 8, 8).unwrap();
    let row = &image.data[4 * 8 * 4..];
    for x in 0..8 {
        let expected = if matches!(x, 1 | 2 | 5 | 6) { 255 } else { 0 };
        assert_eq!(row[x * 4 + 3], expected, "mask coverage at x={x}");
    }
}

#[test]
fn reports_unsupported_backdrop_filters_in_mask_scenes() {
    let mut scene = Scene::new();
    let mask = Painter::<Scene>::record_mask(MaskMode::Alpha, |p| {
        p.with_group(
            GroupRef::new().with_backdrop_filters(&[Filter::ColorMatrix {
                coefficients: [0.; 20],
            }]),
            |_| {},
        );
    });
    Painter::new(&mut scene).with_group(GroupRef::new().with_mask(mask.as_ref()), |p| {
        p.fill_rect(Rect::new(0.0, 0.0, 8.0, 8.0), Color::WHITE);
    });
    assert!(matches!(
        TinySkiaRenderer::new().render_scene(&scene, 8, 8),
        Err(Error::UnsupportedBackdropFilter)
    ));
}

#[test]
fn unrepresentable_filter_transform_returns_unsupported_and_recovers() {
    let mut scene = Scene::new();
    Painter::new(&mut scene).with_group(
        GroupRef::new()
            .with_filters(&[Filter::blur(1.0)])
            .with_filter_transform(Affine::skew(0.5, 0.0)),
        |p| p.fill_rect(Rect::new(0.0, 0.0, 8.0, 8.0), Color::WHITE),
    );
    let mut renderer = TinySkiaRenderer::new();
    assert!(matches!(
        renderer.render_scene(&scene, 8, 8),
        Err(Error::UnsupportedFilter)
    ));
    assert!(renderer.render_scene(&Scene::new(), 8, 8).is_ok());
}

#[test]
fn large_box_blur_kernel_does_not_overflow_integer_arithmetic() {
    let pixmap = Pixmap::new(8, 8).unwrap();
    assert!(blur_pixmap(&pixmap, 100_000.0, 100_000.0).is_some());
    assert!(gaussian_box_radii(f32::MAX).is_none());
}

/// Creates a `Layer` directly without a window, for offscreen rendering.
fn make_layer(width: u32, height: u32) -> Layer<'static> {
    Layer {
        pixmap: LayerPixmap::Owned(Pixmap::new(width, height).expect("failed to create pixmap")),
        origin: Point::ZERO,
        base_clip: None,
        inherited_clips: Vec::new(),
        clip_stack: vec![],
        clip: None,
        simple_clip: None,
        draw_bounds: None,
        mask: Mask::new(width, height).expect("failed to create mask"),
        mask_valid: false,
        anti_alias: true,
        transform: Affine::IDENTITY,
        blend_mode: Mix::Normal.into(),
        alpha: 1.0,
        group_mask: None,
        filters: Vec::new(),
        clip_applied_in_content: false,
        deferred_group_clip: None,
    }
}

fn pixel_rgba(layer: &Layer<'_>, x: u32, y: u32) -> (u8, u8, u8, u8) {
    let idx = (y * layer.pixmap.width() + x) as usize;
    let data = layer.pixmap.data();
    let pixel = &data[idx * 4..idx * 4 + 4];
    (pixel[0], pixel[1], pixel[2], pixel[3])
}

fn rgba_distance(a: (u8, u8, u8, u8), b: (u8, u8, u8, u8)) -> u32 {
    a.0.abs_diff(b.0) as u32
        + a.1.abs_diff(b.1) as u32
        + a.2.abs_diff(b.2) as u32
        + a.3.abs_diff(b.3) as u32
}

fn interpolated_midpoint(
    start: DynamicColor,
    end: DynamicColor,
    color_space: ColorSpaceTag,
    hue_direction: HueDirection,
) -> (u8, u8, u8, u8) {
    let color = start
        .interpolate(end, color_space, hue_direction)
        .eval(0.5)
        .to_alpha_color::<Srgb>()
        .to_rgba8();
    (color.r, color.g, color.b, color.a)
}

fn masked_scene(mode: MaskMode) -> Scene {
    let mask = Painter::<Scene>::record_mask(mode, |mask| {
        mask.fill(
            Rect::new(8.0, 8.0, 56.0, 56.0),
            Color::from_rgba8(255, 255, 255, 160),
        )
        .draw();
    });

    let mut scene = Scene::new();
    {
        let mut painter = Painter::new(&mut scene);
        painter.with_group(GroupRef::new().with_mask(mask.as_ref()), |content| {
            content
                .fill(
                    Rect::new(0.0, 0.0, 64.0, 64.0),
                    Color::from_rgb8(0x2a, 0x6f, 0xdb),
                )
                .draw();
        });
    }

    scene
}

#[test]
fn render_pixmap_rect_uses_transform_and_mask() {
    let mut layer = make_layer(12, 12);
    layer.transform = Affine::translate((4.0, 0.0));
    layer.clip(&Rect::new(1.0, 0.0, 3.0, 4.0));

    let mut src = Pixmap::new(2, 2).expect("failed to create src pixmap");
    src.fill(tiny_skia::Color::from_rgba8(255, 0, 0, 255));

    layer.render_pixmap_rect(
        &src,
        Rect::new(0.0, 0.0, 4.0, 4.0),
        layer.device_transform(),
        ImageQuality::Medium,
    );

    assert_eq!(pixel_rgba(&layer, 3, 1), (0, 0, 0, 0));
    assert_eq!(pixel_rgba(&layer, 4, 1), (0, 0, 0, 0));
    assert_eq!(pixel_rgba(&layer, 5, 1), (255, 0, 0, 255));
    assert_eq!(pixel_rgba(&layer, 6, 1), (255, 0, 0, 255));
    assert_eq!(pixel_rgba(&layer, 7, 1), (0, 0, 0, 0));
    assert_eq!(pixel_rgba(&layer, 8, 1), (0, 0, 0, 0));
}

#[test]
fn rect_clip_avoids_materializing_mask() {
    let mut renderer = TinySkiaRenderer::new_with_size(8, 8).expect("renderer");
    let mut render = renderer.begin(8, 8).expect("render");

    PaintSink::push_clip(&mut render, ClipRef::fill(Rect::new(2.0, 2.0, 6.0, 6.0)));
    PaintSink::push_clip(&mut render, ClipRef::fill(Rect::new(3.0, 1.0, 7.0, 5.0)));
    PaintSink::fill(
        &mut render,
        FillRef::new(Rect::new(0.0, 0.0, 8.0, 8.0), Color::from_rgb8(255, 0, 0)),
    );

    let root = &render.layers[0];
    assert!(root.clip_mask_is_empty());
    assert_eq!(pixel_rgba(root, 2, 2), (0, 0, 0, 0));
    assert_eq!(pixel_rgba(root, 3, 2), (255, 0, 0, 255));
    assert_eq!(pixel_rgba(root, 5, 4), (255, 0, 0, 255));
    assert_eq!(pixel_rgba(root, 6, 5), (0, 0, 0, 0));
}

#[test]
fn render_pixmap_rect_detects_exact_device_blit_when_scale_cancels() {
    let rect = Rect::new(1.0, 2.0, 2.0, 3.0);
    let pixmap = Pixmap::new(2, 2).expect("failed to create src pixmap");
    let local_transform = Affine::translate((rect.x0, rect.y0)).then_scale_non_uniform(
        rect.width() / pixmap.width() as f64,
        rect.height() / pixmap.height() as f64,
    );
    let composite_transform = Affine::scale(2.0) * local_transform;

    assert_eq!(
        integer_translation(composite_transform, 0.0, 0.0),
        Some((1, 2))
    );
}

#[test]
fn image_quality_low_maps_to_nearest_filtering() {
    assert_eq!(
        image_quality_to_filter_quality(ImageQuality::Low),
        FilterQuality::Nearest
    );
    assert_eq!(
        image_quality_to_filter_quality(ImageQuality::Medium),
        FilterQuality::Bilinear
    );
    assert_eq!(
        image_quality_to_filter_quality(ImageQuality::High),
        FilterQuality::Bilinear
    );
}

#[test]
fn scaled_image_cache_is_used_for_rect_image_fills() {
    let image = ImageData {
        data: Blob::new(Arc::new([
            255_u8, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ])),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width: 2,
        height: 2,
    };
    let brush = peniko::ImageBrush::new(image)
        .with_extend(Extend::Pad)
        .with_quality(ImageQuality::Medium);

    let mut caches = RendererCaches::new();
    let first = cache_scaled_image_pixmap(&mut caches, CacheColor(false), &brush, 8, 8)
        .expect("scale image");
    assert_eq!(caches.image_cache.len(), 1);
    assert_eq!(caches.scaled_image_cache.len(), 1);

    let second = cache_scaled_image_pixmap(&mut caches, CacheColor(true), &brush, 8, 8)
        .expect("reuse scaled image");
    assert!(Arc::ptr_eq(&first, &second));
    assert_eq!(caches.image_cache.len(), 1);
    assert_eq!(caches.scaled_image_cache.len(), 1);
}

#[test]
fn blurred_rrect_cache_is_used_for_translation_only_draws() {
    let mut caches = RendererCaches::new();
    let draw = BlurredRoundedRect {
        transform: Affine::translate((0.0, 8.0)),
        rect: Rect::new(8.5, 10.25, 40.5, 46.25),
        color: Color::from_rgba8(23, 33, 66, 150),
        radius: 12.0,
        std_dev: 6.0,
        composite: Composite::default(),
    };

    let mut first_layer = make_layer(64, 64);
    assert!(render_cached_blurred_rounded_rect(
        &mut caches,
        CacheColor(false),
        &mut first_layer,
        &draw,
        TinyBlendMode::SourceOver,
    ));
    assert_eq!(caches.blurred_rrect_cache.len(), 1);
    let cached = caches
        .blurred_rrect_cache
        .values()
        .next()
        .expect("cached blurred rounded rect")
        .1
        .clone();

    let mut second_layer = make_layer(64, 64);
    assert!(render_cached_blurred_rounded_rect(
        &mut caches,
        CacheColor(true),
        &mut second_layer,
        &draw,
        TinyBlendMode::SourceOver,
    ));
    let reused = caches
        .blurred_rrect_cache
        .values()
        .next()
        .expect("cached blurred rounded rect")
        .1
        .clone();
    assert!(Arc::ptr_eq(&cached, &reused));
}

#[test]
fn mixed_axis_image_extend_does_not_collapse_to_pad() {
    let image = ImageData {
        data: Blob::new(Arc::new([
            255_u8, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ])),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width: 2,
        height: 2,
    };
    let brush = peniko::ImageBrush::new(image)
        .with_quality(ImageQuality::Low)
        .with_x_extend(Extend::Repeat)
        .with_y_extend(Extend::Pad);

    let mut layer = make_layer(6, 4);
    layer.fill(&Rect::new(0.0, 0.0, 6.0, 4.0), &brush);

    assert_eq!(pixel_rgba(&layer, 0, 0), (255, 0, 0, 255));
    assert_eq!(pixel_rgba(&layer, 2, 0), (255, 0, 0, 255));
    assert_eq!(pixel_rgba(&layer, 4, 0), (255, 0, 0, 255));
    assert_eq!(pixel_rgba(&layer, 2, 3), (0, 0, 255, 255));
}

#[test]
fn nested_layer_marks_parent_draw_bounds() {
    let mut root = make_layer(8, 8);
    let mut parent = make_layer(8, 8);
    let mut child = make_layer(8, 8);

    child.fill(&Rect::new(2.0, 2.0, 4.0, 4.0), Color::from_rgb8(255, 0, 0));

    apply_layer(&child, &mut parent);
    assert!(parent.draw_bounds.is_some());

    apply_layer(&parent, &mut root);
    assert_eq!(pixel_rgba(&root, 3, 3), (255, 0, 0, 255));
}

#[test]
fn blur_pixmap_spreads_alpha_outside_source_pixels() {
    let mut pixmap = Pixmap::new(7, 7).expect("pixmap");
    pixmap.fill_rect(
        tiny_skia::Rect::from_xywh(3.0, 3.0, 1.0, 1.0).expect("rect"),
        &Paint {
            shader: Shader::SolidColor(tiny_skia::Color::BLACK),
            ..Default::default()
        },
        Transform::identity(),
        None,
    );

    let blurred = blur_pixmap(&pixmap, 1.5, 1.5).expect("blurred pixmap");
    let neighbor = blurred.pixel(2, 3).expect("neighbor pixel");
    assert!(neighbor.alpha() > 0);
}

#[test]
fn apply_group_filters_expands_blur_beyond_original_draw_bounds() {
    let mut layer = make_layer(32, 32);
    layer.fill(&Rect::new(12.0, 12.0, 20.0, 20.0), Color::BLACK);
    layer.filters.push(Filter::blur(3.0));

    apply_group_filters(&mut layer);

    let outside = pixel_rgba(&layer, 9, 16);
    assert!(outside.3 > 0);
    let bounds = layer.draw_bounds.expect("filtered draw bounds");
    assert!(bounds.x0 < 12.0);
    assert!(bounds.x1 > 20.0);
}

#[test]
fn unpremultiply_lookup_matches_exact_formula() {
    for alpha in 0..=u8::MAX {
        for channel in 0..=u8::MAX {
            let expected = if alpha == 0 {
                0
            } else if alpha == u8::MAX {
                channel
            } else {
                let value = (u32::from(channel) * 255 + u32::from(alpha) / 2) / u32::from(alpha);
                u8::try_from(value.min(u32::from(u8::MAX))).expect("fits u8")
            };
            assert_eq!(unpremultiply_channel(channel, alpha), expected);
        }
    }
}

#[test]
fn multipass_blend_respects_non_rect_clip_coverage() {
    let mut parent = make_layer(8, 8);
    parent.fill(&Rect::new(0.0, 0.0, 8.0, 8.0), Color::from_rgb8(0, 0, 255));

    let mut child = make_layer(8, 8);
    child.blend_mode = BlendMode {
        mix: Mix::Difference,
        compose: Compose::SrcIn,
    };

    let mut builder = PathBuilder::new();
    builder.move_to(3.0, 0.0);
    builder.line_to(6.0, 3.0);
    builder.line_to(3.0, 6.0);
    builder.line_to(0.0, 3.0);
    builder.close();
    let clip_path = builder.finish().expect("failed to create clip path");
    child.set_base_clip(Some(ClipPath {
        path: Some(clip_path),
        fill_rule: FillRule::Winding,
        rect: Rect::new(0.0, 0.0, 6.0, 6.0),
        simple_rect: None,
        stroke_source: None,
    }));

    child.fill(&Rect::new(0.0, 0.0, 6.0, 6.0), Color::from_rgb8(255, 0, 0));

    apply_layer(&child, &mut parent);

    assert_ne!(pixel_rgba(&parent, 3, 3), (0, 0, 255, 255));
    // (1, 1) straddles the diamond's antialiased boundary; (0, 0) is fully outside.
    assert_ne!(pixel_rgba(&parent, 1, 1), (0, 0, 255, 255));
    assert_eq!(pixel_rgba(&parent, 0, 0), (0, 0, 255, 255));
    assert_eq!(pixel_rgba(&parent, 6, 6), (0, 0, 255, 255));
}

#[test]
fn path_clip_does_not_fall_back_to_bounding_box() {
    let mut renderer = TinySkiaRenderer::new_with_size(8, 8).expect("renderer");
    let mut render = renderer.begin(8, 8).expect("render");

    let mut clip = BezPath::new();
    clip.move_to((4.0, 0.0));
    clip.line_to((8.0, 4.0));
    clip.line_to((4.0, 8.0));
    clip.line_to((0.0, 4.0));
    clip.close_path();

    PaintSink::push_clip(&mut render, ClipRef::fill(clip));
    PaintSink::fill(
        &mut render,
        FillRef::new(Rect::new(0.0, 0.0, 8.0, 8.0), Color::from_rgb8(255, 0, 0)),
    );
    PaintSink::pop_clip(&mut render);

    let root = &render.layers[0];
    assert_eq!(pixel_rgba(root, 0, 0), (0, 0, 0, 0));
    assert_eq!(pixel_rgba(root, 7, 7), (0, 0, 0, 0));
    assert_eq!(pixel_rgba(root, 4, 4), (255, 0, 0, 255));
}

#[test]
fn brush_transform_changes_gradient_sampling() {
    let gradient = Gradient::new_linear((0.0, 0.0), (8.0, 0.0)).with_stops([
        peniko::ColorStop {
            offset: 0.0,
            color: DynamicColor::from_alpha_color(Color::from_rgb8(255, 0, 0)),
        },
        peniko::ColorStop {
            offset: 1.0,
            color: DynamicColor::from_alpha_color(Color::from_rgb8(0, 0, 255)),
        },
    ]);

    let mut plain = make_layer(8, 2);
    plain.fill(&Rect::new(0.0, 0.0, 8.0, 2.0), &gradient);

    let mut transformed = make_layer(8, 2);
    transformed.fill_with_brush_transform(
        &Rect::new(0.0, 0.0, 8.0, 2.0),
        FillRule::Winding,
        &gradient,
        Some(Affine::translate((2.0, 0.0))),
    );

    assert_ne!(pixel_rgba(&plain, 2, 0), pixel_rgba(&transformed, 2, 0));
    assert_ne!(pixel_rgba(&plain, 6, 0), pixel_rgba(&transformed, 6, 0));
}

#[test]
fn render_pixmap_direct_blends_premultiplied_pixels() {
    let mut layer = make_layer(4, 4);
    layer
        .pixmap
        .fill(tiny_skia::Color::from_rgba8(0, 0, 255, 255));

    let mut src = Pixmap::new(1, 1).expect("failed to create src pixmap");
    src.fill(tiny_skia::Color::from_rgba8(255, 0, 0, 128));

    layer.render_pixmap_direct(&src, 1.0, 1.0, Affine::IDENTITY, FilterQuality::Nearest);

    assert_eq!(pixel_rgba(&layer, 1, 1), (128, 0, 127, 255));
}

#[test]
fn normalized_text_transform_keeps_translation_and_rotation_separate() {
    let transform = Affine::translate((30.0, 20.0))
        * Affine::rotate(core::f64::consts::FRAC_PI_2)
        * Affine::scale(2.0);

    let normalized = normalize_affine(transform, true);
    let (_, _, raster_scale) = affine_scale_components(transform);
    let device_origin = normalized * Point::new(5.0 * raster_scale, 0.0);

    assert!((device_origin.x - 30.0).abs() < 1e-6);
    assert!((device_origin.y - 30.0).abs() < 1e-6);
}

#[test]
fn glyph_transform_components_match_skia_semantics() {
    let transform = Affine::new([1.2, 0.0, 0.28, 1.5, 0.0, 0.0]);
    let components =
        glyph_transform_components(transform).expect("horizontal scale/skew is supported");
    assert!((components.font_size_scale - 1.5).abs() < 1e-6);
    assert!((components.scale_x - 0.8).abs() < 1e-6);
    assert!((components.skew_x_degrees - 10.573523).abs() < 1e-4);
}

#[test]
fn glyph_cache_key_preserves_subpixel_bins() {
    let (cache_key, x, y) = GlyphCacheKey::new(GlyphKeyInput {
        font_blob_id: 1,
        font_index: 0,
        normalized_coords: None,
        glyph_id: 7,
        font_size: 13.0,
        x: 12.2,
        y: 19.8,
        hint: true,
        embolden: Vec2::ZERO,
        skew: None,
    });
    assert_eq!(cache_key.x_bin, 2);
    assert_eq!(cache_key.y_bin, 0);
    assert_eq!(x, 12.0);
    assert_eq!(y, 20.0);
}

#[cfg(feature = "std")]
#[test]
fn glyph_cache_entries_get_a_minimum_ttl() {
    let now = Instant::now();
    let stale_but_recent = GlyphCacheEntry {
        cache_color: CacheColor(true),
        glyph: None,
        last_touched: now - Duration::from_millis(50),
    };
    let stale_and_old = GlyphCacheEntry {
        cache_color: CacheColor(true),
        glyph: None,
        last_touched: now - Duration::from_millis(150),
    };

    assert!(should_retain_glyph_entry(
        &stale_but_recent,
        CacheColor(false),
        now
    ));
    assert!(!should_retain_glyph_entry(
        &stale_and_old,
        CacheColor(false),
        now
    ));
    assert!(should_retain_glyph_entry(
        &stale_and_old,
        CacheColor(true),
        now
    ));
}

#[cfg(not(feature = "std"))]
#[test]
fn glyph_cache_retains_entries_used_in_the_current_frame() {
    let entry = GlyphCacheEntry {
        cache_color: CacheColor(true),
        glyph: None,
    };
    assert!(should_retain_glyph_entry(&entry, CacheColor(true)));
    assert!(!should_retain_glyph_entry(&entry, CacheColor(false)));
}

#[test]
fn gradient_premultiplies_stops_with_different_alphas() {
    use peniko::InterpolationAlphaSpace;

    for end_alpha in [0, 64] {
        let mut layer = make_layer(65, 1);
        let blue = Color::from_rgba8(0, 0, 255, end_alpha);
        let gradient = Gradient::new_linear((0.0, 0.0), (65.0, 0.0))
            .with_interpolation_cs(ColorSpaceTag::Srgb)
            .with_interpolation_alpha_space(InterpolationAlphaSpace::Premultiplied)
            .with_stops([(0.0, css::RED), (1.0, blue)]);
        layer.fill(&Rect::new(0.0, 0.0, 65.0, 1.0), &gradient);

        for x in 0_u16..65 {
            let t = (f32::from(x) + 0.5) / 65.0;
            let expected_red = 255.0 * (1.0 - t);
            let expected_blue = f32::from(end_alpha) * t;
            let (red, green, blue, alpha) = pixel_rgba(&layer, x.into(), 0);
            assert!(
                (f32::from(red) - expected_red).abs() <= 1.5
                    && green == 0
                    && (f32::from(blue) - expected_blue).abs() <= 1.5
                    && (f32::from(alpha) - (expected_red + expected_blue)).abs() <= 1.0,
                "end alpha {end_alpha}, pixel {x}: got {red}, {green}, {blue}, {alpha}"
            );
        }
    }
}

#[test]
fn premultiplied_gradient_with_varying_alpha_uses_its_interpolation_space() {
    let red = css::RED.with_alpha(0.25);
    let blue = css::BLUE;
    let interpolation = DynamicColor::from(red).interpolate(
        blue.into(),
        ColorSpaceTag::LinearSrgb,
        HueDirection::Shorter,
    );
    let gradient = Gradient::new_linear((0.0, 0.0), (65.0, 0.0))
        .with_interpolation_cs(ColorSpaceTag::LinearSrgb)
        .with_interpolation_alpha_space(peniko::InterpolationAlphaSpace::Premultiplied)
        .with_stops([(0.0, red), (1.0, blue)]);
    let mut layer = make_layer(65, 1);
    layer.fill(&Rect::new(0.0, 0.0, 65.0, 1.0), &gradient);

    for x in 0_u16..65 {
        let t = (f32::from(x) + 0.5) / 65.0;
        let expected = interpolation
            .eval(t)
            .to_alpha_color::<Srgb>()
            .premultiply()
            .to_rgba8();
        let (r, g, b, a) = pixel_rgba(&layer, x.into(), 0);
        assert!(
            r.abs_diff(expected.r) <= 2
                && g == expected.g
                && b.abs_diff(expected.b) <= 2
                && a.abs_diff(expected.a) <= 1,
            "pixel {x}: got {r}, {g}, {b}, {a}, expected {expected:?}"
        );
    }
}

#[test]
fn linear_gradient_honors_interpolation_color_space() {
    let mut layer = make_layer(101, 1);
    let gradient = Gradient::new_linear(Point::new(0.0, 0.0), Point::new(101.0, 0.0))
        .with_interpolation_cs(ColorSpaceTag::Oklab)
        .with_stops([(0.0, css::RED), (1.0, css::BLUE)]);

    layer.fill(&Rect::new(0.0, 0.0, 101.0, 1.0), &gradient);

    let rendered = pixel_rgba(&layer, 50, 0);
    let expected_oklab = interpolated_midpoint(
        css::RED.into(),
        css::BLUE.into(),
        ColorSpaceTag::Oklab,
        HueDirection::Shorter,
    );
    let expected_srgb = interpolated_midpoint(
        css::RED.into(),
        css::BLUE.into(),
        ColorSpaceTag::Srgb,
        HueDirection::Shorter,
    );

    assert!(rgba_distance(rendered, expected_oklab) <= 10);
    assert!(rgba_distance(rendered, expected_srgb) >= 30);
}

#[test]
fn linear_gradient_honors_hue_direction() {
    let mut layer = make_layer(101, 1);
    let gradient = Gradient::new_linear(Point::new(0.0, 0.0), Point::new(101.0, 0.0))
        .with_interpolation_cs(ColorSpaceTag::Oklch)
        .with_hue_direction(HueDirection::Longer)
        .with_stops([(0.0, css::RED), (1.0, css::BLUE)]);

    layer.fill(&Rect::new(0.0, 0.0, 101.0, 1.0), &gradient);

    let rendered = pixel_rgba(&layer, 50, 0);
    let expected_longer = interpolated_midpoint(
        css::RED.into(),
        css::BLUE.into(),
        ColorSpaceTag::Oklch,
        HueDirection::Longer,
    );
    let expected_shorter = interpolated_midpoint(
        css::RED.into(),
        css::BLUE.into(),
        ColorSpaceTag::Oklch,
        HueDirection::Shorter,
    );

    assert!(rgba_distance(rendered, expected_longer) <= 10);
    assert!(rgba_distance(rendered, expected_shorter) >= 40);
}

#[test]
fn renderer_supports_only_packed_rgba8_bound_targets() {
    assert!(
        TinySkiaRenderer::supports_target_info(&CpuBufferTargetInfo {
            width: 2,
            height: 2,
            bytes_per_row: 8,
            format: CpuBufferFormat::RGBA8_OPAQUE,
        })
        .is_ok()
    );

    assert!(
        TinySkiaRenderer::supports_target_info(&CpuBufferTargetInfo {
            width: 2,
            height: 2,
            bytes_per_row: 8,
            format: CpuBufferFormat::BGRA8_OPAQUE,
        })
        .is_err()
    );

    assert!(
        TinySkiaRenderer::supports_target_info(&CpuBufferTargetInfo {
            width: 2,
            height: 2,
            bytes_per_row: 16,
            format: CpuBufferFormat::RGBA8_OPAQUE,
        })
        .is_err()
    );
}

#[test]
fn render_scene_replays_masked_group_content() {
    let scene = masked_scene(MaskMode::Alpha);
    let mut renderer = TinySkiaRenderer::new_with_size(64, 64).expect("renderer");
    let mut render = renderer.begin(64, 64).expect("render");

    imaging::record::replay(&scene, &mut render);

    let root = &render.layers[0];
    assert_eq!(pixel_rgba(root, 4, 4), (0, 0, 0, 0));
    let center = pixel_rgba(root, 16, 16);
    assert!(center.0 > 0 || center.1 > 0 || center.2 > 0);
    assert!(center.3 > 0);
}

#[test]
fn invalid_frame_sizes_leave_renderer_and_image_usable() {
    let scene = Scene::new();
    let mut renderer = TinySkiaRenderer::new();
    let mut image = imaging::RgbaImage::new(1, 1);
    for (w, h) in [(0, 1), (1, 0), (32768, 32768), (u32::MAX, 1)] {
        let failure = renderer.render_scene(&scene, w, h).unwrap_err();
        assert!(matches!(failure, Error::Target(_)));
        assert!(
            renderer
                .render_scene_into(&scene, w, h, &mut image)
                .is_err()
        );
        assert_eq!((image.width, image.height), (1, 1));
    }
    renderer
        .render_scene_into(&scene, 3, 2, &mut image)
        .unwrap();
    assert_eq!((image.width, image.height), (3, 2));
    assert_eq!(image.data, [0; 24]);
}
