// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

#[cfg(feature = "gpu")]
use super::ganesh::GaneshBackend;

use skia_safe as sk;

use super::caches::{SkiaCacheConfig, SkiaCaches, SkiaConfig};
use super::geometry::{affine_to_matrix, apply_stroke_style};
#[cfg(feature = "gpu")]
use super::gpu_readback::read_texture_into;
use super::renderer::SkiaCpuRenderer;
use super::sinks::SkPictureRecorderSink;
use super::target::supported_image_formats;
use super::text::SkiaFontCache;
use super::*;
use imaging::record::{Scene, replay};
use imaging::render::{ImageBufferFormat, ImageRenderer, ImageRendererError};
use imaging::{Filter, RgbaImage};
#[cfg(feature = "gpu")]
use imaging_wgpu::TextureRenderer;
use kurbo::Affine;

use imaging::{
    GroupRef, MaskColorSpace, MaskMode, Painter,
    record::Glyph,
    render::{ImageBufferTarget, ImageTargetError},
};
use kurbo::Rect;
use peniko::{Blob, Brush, Color, FontData, ImageAlphaType, ImageData, ImageFormat};
use std::sync::{Arc, OnceLock};

const SRGB_LUMINANCE: MaskMode = MaskMode::Luminance {
    color_space: MaskColorSpace::Srgb,
};

const TEST_FONT_BYTES: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../test_assets/fonts/NotoSans-Regular.ttf"
));

fn test_font() -> FontData {
    static FONT: OnceLock<FontData> = OnceLock::new();
    FONT.get_or_init(|| FontData::new(Blob::new(Arc::new(TEST_FONT_BYTES)), 0))
        .clone()
}

fn test_typeface() -> sk::Typeface {
    sk::FontMgr::default()
        .new_from_data(sk::Data::new_copy(TEST_FONT_BYTES), 0)
        .unwrap()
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

fn test_image() -> ImageData {
    ImageData {
        data: Blob::new(Arc::new([
            0xff, 0x00, 0x00, 0xff, 0x00, 0xff, 0x00, 0xff, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff,
            0x00, 0xff,
        ])),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width: 2,
        height: 2,
    }
}

fn image_scene() -> Scene {
    let brush = Brush::Image(peniko::ImageBrush::new(test_image()));
    let mut scene = Scene::new();
    {
        let mut painter = Painter::new(&mut scene);
        painter.fill(Rect::new(0.0, 0.0, 32.0, 32.0), &brush).draw();
    }
    scene
}

#[test]
fn render_picture_renders_native_picture() {
    let mut sink = SkPictureRecorderSink::new(Rect::new(0.0, 0.0, 32.0, 32.0));
    let paint = Brush::Solid(Color::from_rgb8(0x22, 0x66, 0xaa));
    {
        let mut painter = Painter::new(&mut sink);
        painter.fill_rect(Rect::new(0.0, 0.0, 32.0, 32.0), &paint);
    }

    let picture = sink.finish_picture().unwrap();
    let mut renderer = SkiaCpuRenderer::new();
    let image = renderer.render_picture(&picture, 32, 32).unwrap();

    assert_eq!(image.data.len(), 32 * 32 * 4);
    assert_eq!(&image.data[..4], &[0x22, 0x66, 0xaa, 0xff]);
}

fn image_pixel(image: &RgbaImage, x: u32, y: u32) -> [u8; 4] {
    let width = usize::try_from(image.width).expect("image width fits usize");
    let idx = (usize::try_from(y).expect("y fits usize") * width
        + usize::try_from(x).expect("x fits usize"))
        * 4;
    image.data[idx..idx + 4].try_into().expect("RGBA pixel")
}

fn assert_masked_scene_renders(mode: MaskMode) {
    let scene = masked_scene(mode);
    let mut renderer = SkiaCpuRenderer::new();

    let image = renderer.render_scene(&scene, 64, 64).unwrap();

    assert_eq!(image_pixel(&image, 4, 4), [0, 0, 0, 0]);
    assert!(image_pixel(&image, 16, 16)[3] > 0);
}

#[test]
fn render_scene_renders_alpha_masks() {
    assert_masked_scene_renders(MaskMode::Alpha);
}

#[test]
fn render_scene_renders_luminance_masks() {
    assert_masked_scene_renders(SRGB_LUMINANCE);
}

#[test]
fn luminance_mask_uses_its_working_space_on_srgb_and_linear_targets() {
    let rect = Rect::new(0.0, 0.0, 4.0, 4.0);
    for (color_space, expected) in [
        (MaskColorSpace::Srgb, 128),
        (MaskColorSpace::LinearSrgb, 55),
    ] {
        let mask = Painter::<Scene>::record_mask(MaskMode::Luminance { color_space }, |p| {
            p.fill_rect(rect, Color::from_rgb8(128, 128, 128));
        });
        for target_space in [
            sk::ColorSpace::new_srgb(),
            sk::ColorSpace::new_srgb_linear(),
        ] {
            let info = sk::ImageInfo::new(
                (4, 4),
                sk::ColorType::RGBA8888,
                sk::AlphaType::Premul,
                target_space,
            );
            let mut surface = sk::surfaces::raster(&info, None, None).unwrap();
            let mut sink = SkCanvasSink::new(surface.canvas());
            Painter::new(&mut sink).with_group(GroupRef::new().with_mask(mask.as_ref()), |p| {
                p.fill_rect(rect, Color::WHITE);
            });
            sink.finish().unwrap();
            let pixels = surface.peek_pixels().unwrap();
            assert_eq!(pixels.bytes().unwrap()[3], expected, "{color_space:?}");
        }
    }
}

fn filtered_mask_scene(mode: MaskMode) -> Scene {
    let mask = Painter::<Scene>::record_mask(mode, |p| {
        p.fill_rect(
            Rect::new(0.0, 0.0, 8.0, 8.0),
            Color::from_rgba8(0, 0, 255, 128),
        );
    });
    let mut scene = Scene::new();
    Painter::new(&mut scene).with_group(
        GroupRef::new()
            .with_filters(&[Filter::offset(2.0, 0.0)])
            .with_filter_transform(Affine::scale(2.0))
            .with_mask(mask.as_ref())
            .with_clip(imaging::ClipRef::fill(Rect::new(5.0, 0.0, 7.0, 8.0)))
            .with_composite(imaging::Composite::new(peniko::BlendMode::default(), 0.5)),
        |p| p.fill_rect(Rect::new(0.0, 0.0, 4.0, 8.0), Color::WHITE),
    );
    scene
}

fn assert_filtered_mask(image: &RgbaImage, mode: MaskMode) {
    for y in 0..8 {
        for x in 0..16 {
            let pixel = image_pixel(image, x, y);
            let expected = if (5..7).contains(&x) {
                match mode {
                    MaskMode::Alpha => 64,
                    MaskMode::Luminance { .. } => 5,
                }
            } else {
                0
            };
            assert!(
                pixel[3].abs_diff(expected) <= 1,
                "filtered {mode:?} mask at ({x}, {y}): {pixel:?}, expected alpha {expected}"
            );
            if expected != 0 {
                assert_eq!(&pixel[..3], &[255; 3], "mask colors must not tint content");
            }
        }
    }
}

#[test]
fn recorded_pictures_preserve_filtered_masks_and_clips() {
    let mut renderer = SkiaCpuRenderer::new();
    for mode in [MaskMode::Alpha, SRGB_LUMINANCE] {
        let scene = filtered_mask_scene(mode);
        let mut sink = SkPictureRecorderSink::new(Rect::new(0.0, 0.0, 16.0, 8.0));
        replay(&scene, &mut sink);
        let picture = sink.finish_picture().unwrap();
        assert_filtered_mask(&renderer.render_picture(&picture, 16, 8).unwrap(), mode);
        assert_filtered_mask(&renderer.render_scene(&scene, 16, 8).unwrap(), mode);
    }
}

#[test]
fn singular_non_axis_aligned_filter_returns_unsupported() {
    let mut scene = Scene::new();
    Painter::new(&mut scene).with_group(
        GroupRef::new()
            .with_filters(&[Filter::blur(1.0)])
            .with_filter_transform(Affine::new([1.0, 1.0, 0.0, 0.0, 0.0, 0.0])),
        |p| p.fill_rect(Rect::new(0.0, 0.0, 8.0, 8.0), Color::WHITE),
    );
    assert!(matches!(
        SkiaCpuRenderer::new().render_scene(&scene, 8, 8),
        Err(SceneRenderError {
            error: Error::UnsupportedFilter,
            ..
        })
    ));
}

#[test]
#[cfg(feature = "gpu")]
fn gpu_sources_and_pictures_preserve_filtered_masks_and_clips() {
    let Some(mut renderer) = try_init_gpu_renderer() else {
        return;
    };
    for mode in [MaskMode::Alpha, SRGB_LUMINANCE] {
        let scene = filtered_mask_scene(mode);
        let image = ImageRenderer::render_source(&mut renderer, &mut &scene, 16, 8).unwrap();
        assert_filtered_mask(&image, mode);
        let mut sink = SkPictureRecorderSink::new(Rect::new(0.0, 0.0, 16.0, 8.0));
        replay(&scene, &mut sink);
        let picture = sink.finish_picture().unwrap();
        assert_filtered_mask(&renderer.render_picture(&picture, 16, 8).unwrap(), mode);
    }
}

#[test]
fn render_scene_reuses_cached_images_for_identical_scenes() {
    let scene = image_scene();
    let mut renderer = SkiaCpuRenderer::new();

    renderer.render_scene(&scene, 32, 32).unwrap();
    assert_eq!(renderer.caches.image_cache().borrow().len(), 1);

    renderer.render_scene(&scene, 32, 32).unwrap();
    assert_eq!(renderer.caches.image_cache().borrow().len(), 1);
}

#[test]
fn clear_cached_images_drops_realized_images() {
    let scene = image_scene();
    let mut renderer = SkiaCpuRenderer::new();

    renderer.render_scene(&scene, 32, 32).unwrap();
    assert_eq!(renderer.caches.image_cache().borrow().len(), 1);

    renderer.clear_cached_images();
    assert_eq!(renderer.caches.image_cache().borrow().len(), 0);
}

#[test]
fn changing_tolerance_keeps_masked_rendering_working() {
    let scene = masked_scene(SRGB_LUMINANCE);
    let mut renderer = SkiaCpuRenderer::new();

    renderer.render_scene(&scene, 64, 64).unwrap();

    renderer.set_tolerance(0.25);
    renderer.render_scene(&scene, 64, 64).unwrap();
}

#[test]
fn config_can_disable_realized_image_retention() {
    let scene = image_scene();
    let config = SkiaConfig::new()
        .with_cache_config(SkiaCacheConfig::new().with_image_cache_total_bytes_limit(0));
    let mut renderer = SkiaCpuRenderer::new_with_config(config);

    renderer.render_scene(&scene, 32, 32).unwrap();
    assert_eq!(renderer.caches.image_cache().borrow().len(), 0);
}

#[test]
fn render_scene_renders_image() {
    let mut renderer = SkiaCpuRenderer::new();
    let mut scene = Scene::new();
    {
        let mut painter = Painter::new(&mut scene);
        painter
            .fill(
                Rect::new(0.0, 0.0, 64.0, 64.0),
                Color::from_rgb8(0x2a, 0x6f, 0xdb),
            )
            .draw();
    }
    let image = renderer.render_scene(&scene, 64, 64).unwrap();
    assert_eq!(image.width, 64);
    assert_eq!(image.height, 64);
}

#[test]
fn render_source_renders_image() {
    let mut renderer = SkiaCpuRenderer::new();
    let mut scene = Scene::new();
    {
        let mut painter = Painter::new(&mut scene);
        painter
            .fill(
                Rect::new(0.0, 0.0, 48.0, 48.0),
                Color::from_rgb8(0x2a, 0x6f, 0xdb),
            )
            .draw();
    }

    let mut source = &scene;
    let image = ImageRenderer::render_source(&mut renderer, &mut source, 48, 48).unwrap();
    assert_eq!(image.width, 48);
    assert_eq!(image.height, 48);
}

#[test]
fn cpu_renderer_reports_supported_image_formats() {
    let renderer = SkiaCpuRenderer::new();
    assert_eq!(
        renderer.supported_image_formats(),
        supported_image_formats()
    );
}

#[test]
fn cpu_readback_preserves_srgb_channels_and_straight_alpha() {
    use ImageBufferFormat::{Bgra8Unorm, Bgra8UnormSrgb, Rgba8Unorm, Rgba8UnormSrgb};
    let mut renderer = SkiaCpuRenderer::new();
    for alpha in [255, 128] {
        let mut scene = Scene::new();
        Painter::new(&mut scene).fill_rect(
            Rect::new(0.0, 0.0, 4.0, 4.0),
            Color::from_rgba8(42, 128, 218, alpha),
        );
        for format in [Rgba8Unorm, Rgba8UnormSrgb, Bgra8Unorm, Bgra8UnormSrgb] {
            let mut data = [0; 4 * 4 * 4];
            renderer
                .render_source_into(
                    &mut &scene,
                    ImageBufferTarget {
                        data: &mut data,
                        width: 4,
                        height: 4,
                        bytes_per_row: 16,
                        format,
                    },
                )
                .unwrap();
            let expected = if matches!(format, Rgba8Unorm | Rgba8UnormSrgb) {
                [42, 128, 218, alpha]
            } else {
                [218, 128, 42, alpha]
            };
            assert_eq!(data[3], alpha);
            // A round trip through premultiplied bytes can cost one level.
            for (&actual, wanted) in data[..3].iter().zip(expected) {
                assert!(
                    actual.abs_diff(wanted) <= 1,
                    "{format:?} returned {:?}, expected {expected:?}",
                    &data[..4]
                );
            }
        }
    }
}

#[test]
fn cpu_renderer_rejects_short_row_stride_as_target_error() {
    let mut renderer = SkiaCpuRenderer::new();
    let scene = image_scene();
    let mut data = vec![0; 4 * 4 * 4];
    let mut source = &scene;

    let error = ImageRenderer::render_source_into(
        &mut renderer,
        &mut source,
        ImageBufferTarget {
            data: &mut data,
            width: 4,
            height: 4,
            bytes_per_row: 12,
            format: ImageBufferFormat::Rgba8Unorm,
        },
    )
    .unwrap_err();

    assert!(matches!(
        error,
        ImageRendererError::Target(ImageTargetError::InvalidTarget(
            "image target row stride is smaller than the rendered width",
        ))
    ));
}

#[test]
fn cpu_renderer_rejects_short_buffer_as_target_error() {
    let mut renderer = SkiaCpuRenderer::new();
    let scene = image_scene();
    let mut data = vec![0; 15];
    let mut source = &scene;

    let error = ImageRenderer::render_source_into(
        &mut renderer,
        &mut source,
        ImageBufferTarget {
            data: &mut data,
            width: 4,
            height: 4,
            bytes_per_row: 16,
            format: ImageBufferFormat::Rgba8Unorm,
        },
    )
    .unwrap_err();

    assert!(matches!(
        error,
        ImageRendererError::Target(ImageTargetError::InvalidTargetBuffer)
    ));
}

#[test]
fn normalized_coords_on_non_variable_font_render_and_cache() {
    let font = test_font();
    let glyphs = [Glyph {
        id: 0,
        x: 8.0,
        y: 24.0,
    }];
    let normalized_coords = [2048_i16];

    let mut scene = Scene::new();
    {
        let mut painter = Painter::new(&mut scene);
        painter
            .glyphs(&font, &Brush::Solid(Color::from_rgb8(0x22, 0x66, 0xaa)))
            .font_size(18.0)
            .normalized_coords(&normalized_coords)
            .fill_glyphs(glyphs);
    }

    let caches = SkiaCaches::new().with_font_cache(SkiaFontCache::new());
    let config = SkiaConfig::new().with_caches(caches.clone());
    let mut renderer = SkiaCpuRenderer::new_with_config(config.clone());
    renderer.render_scene(&scene, 48, 48).unwrap();
    let counts = caches.font_cache().counts();
    assert_eq!(counts, (1, 1, 1));

    let mut second_renderer = SkiaCpuRenderer::new_with_config(config);
    second_renderer.render_scene(&scene, 48, 48).unwrap();
    assert_eq!(caches.font_cache().counts(), counts);
}

#[test]
fn glyph_transform_precedes_placement_and_keeps_brush_in_run_space() {
    let font = test_font();
    let id = u32::from(test_typeface().unichar_to_glyph('H' as i32));
    let glyphs = [
        Glyph {
            id,
            x: 20.0,
            y: 32.0,
        },
        Glyph {
            id,
            x: 60.0,
            y: 46.0,
        },
    ];
    let run_transform = Affine::translate((7.0, 11.0));
    let brush_transform = Affine::translate((15.0, 0.0)) * Affine::scale(2.0);
    let gradient = peniko::Gradient::new_linear((0.0, 0.0), (40.0, 0.0))
        .with_stops([Color::from_rgb8(255, 0, 0), Color::from_rgb8(0, 0, 255)]);
    let mut renderer = SkiaCpuRenderer::new();

    for glyph_transform in [
        Affine::translate((4.0, -2.0)),
        Affine::new([1.0, 0.5, -0.25, 1.0, 4.0, -2.0]),
        Affine::new([0.0, 1.0, -1.0, 0.0, 0.0, 0.0]),
        Affine::scale_non_uniform(1.0, -1.0),
    ] {
        let mut actual_scene = Scene::new();
        Painter::new(&mut actual_scene)
            .glyphs(&font, &gradient)
            .font_size(22.0)
            .transform(run_transform)
            .glyph_transform(Some(glyph_transform))
            .brush_transform(Some(brush_transform))
            .fill_glyphs(glyphs);

        let mut expected_scene = Scene::new();
        let mut painter = Painter::new(&mut expected_scene);
        for glyph in glyphs {
            let glyph_to_run =
                Affine::translate((f64::from(glyph.x), f64::from(glyph.y))) * glyph_transform;
            painter
                .glyphs(&font, &gradient)
                .font_size(22.0)
                .transform(run_transform * glyph_to_run)
                .brush_transform(Some(glyph_to_run.inverse() * brush_transform))
                .fill_glyphs([Glyph { id, x: 0.0, y: 0.0 }]);
        }

        let expected = renderer.render_scene(&expected_scene, 112, 112).unwrap();
        assert!(
            expected
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| pixel[3] > 0)
        );
        let actual = renderer.render_scene(&actual_scene, 112, 112).unwrap();
        assert!(
            actual.data == expected.data,
            "direct draw for {glyph_transform:?}"
        );

        let mut picture = SkPictureRecorderSink::new(Rect::new(0.0, 0.0, 112.0, 112.0));
        replay(&actual_scene, &mut picture);
        let actual = renderer
            .render_picture(&picture.finish_picture().unwrap(), 112, 112)
            .unwrap();
        assert!(
            actual.data == expected.data,
            "picture draw for {glyph_transform:?}"
        );
    }
}

#[test]
fn transformed_glyph_outline_is_stroked_in_run_space() {
    let font = test_font();
    let typeface = test_typeface();
    let id = typeface.unichar_to_glyph('H' as i32);
    let glyph = Glyph {
        id: u32::from(id),
        x: 24.0,
        y: 48.0,
    };
    let font_size = 22.0;
    let stroke = kurbo::Stroke::new(3.0).with_dashes(0.0, [4.0, 3.0]);
    let run_transform = Affine::translate((7.0, 11.0));
    let glyph_transform = Affine::new([2.0, 0.5, 0.0, 1.0, 4.0, -2.0]);
    let mut scene = Scene::new();
    Painter::new(&mut scene)
        .glyphs(&font, Color::WHITE)
        .font_size(font_size)
        .transform(run_transform)
        .glyph_transform(Some(glyph_transform))
        .stroke_glyphs(&stroke, [glyph]);

    let mut native_font = sk::Font::from_typeface(typeface, font_size);
    native_font
        .set_hinting(sk::FontHinting::None)
        .set_subpixel(true);
    let path = native_font
        .get_path(id)
        .unwrap()
        .with_transform(&affine_to_matrix(
            Affine::translate((f64::from(glyph.x), f64::from(glyph.y))) * glyph_transform,
        ));
    let mut paint = sk::Paint::default();
    paint.set_anti_alias(true).set_color(sk::Color::WHITE);
    apply_stroke_style(&mut paint, &stroke);

    let mut renderer = SkiaCpuRenderer::new();
    renderer.resize(112, 112);
    renderer
        .surface
        .canvas()
        .concat(&affine_to_matrix(run_transform))
        .draw_path(&path, &paint);
    let mut expected = RgbaImage::new(112, 112);
    renderer
        .read_into_target(ImageBufferTarget::from_rgba_image(&mut expected))
        .unwrap();
    assert!(
        expected
            .data
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[3] > 0)
    );
    let actual = renderer.render_scene(&scene, 112, 112).unwrap();
    assert!(
        actual.data == expected.data,
        "affine glyph stroke width and dashes"
    );
}

#[cfg(feature = "gpu")]
pub(super) fn try_init_gpu_renderer() -> Option<SkiaRenderer> {
    try_init_gpu_renderer_with_device().map(|(renderer, _)| renderer)
}

#[cfg(feature = "gpu")]
fn try_init_gpu_renderer_with_device() -> Option<(SkiaRenderer, wgpu::Device)> {
    let result = (|| -> Result<_, Box<dyn core::error::Error>> {
        let gpu = pollster::block_on(imaging_wgpu::request_headless_device())?;
        let renderer = SkiaRenderer::new(gpu.adapter, gpu.device.clone(), gpu.queue)?;
        Ok((renderer, gpu.device))
    })();
    match result {
        Ok(renderer) => Some(renderer),
        Err(error) => {
            assert!(
                std::env::var("IMAGING_CI_GPU_SUPPORT").as_deref() != Ok("yes"),
                "Skia GPU initialization failed: {error}"
            );
            eprintln!("skipping Skia GPU test: {error}");
            None
        }
    }
}

#[cfg(feature = "gpu")]
fn gpu_render_target_texture(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("imaging_skia gpu target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

#[cfg(feature = "gpu")]
fn solid_scene(width: u32, height: u32, color: Color) -> Scene {
    let mut scene = Scene::new();
    {
        let mut painter = Painter::new(&mut scene);
        painter.fill_rect(
            Rect::new(0.0, 0.0, f64::from(width), f64::from(height)),
            &Brush::Solid(color),
        );
    }
    scene
}

#[cfg(feature = "gpu")]
fn solid_picture(width: u32, height: u32, color: Color) -> sk::Picture {
    let mut sink =
        SkPictureRecorderSink::new(Rect::new(0.0, 0.0, f64::from(width), f64::from(height)));
    {
        let mut painter = Painter::new(&mut sink);
        painter.fill_rect(
            Rect::new(0.0, 0.0, f64::from(width), f64::from(height)),
            &Brush::Solid(color),
        );
    }
    sink.finish_picture().unwrap()
}

#[cfg(feature = "gpu")]
fn assert_solid_rgba_image(image: &RgbaImage, expected: [u8; 4]) {
    assert_eq!(
        image.data.len(),
        usize::try_from(image.width).unwrap() * usize::try_from(image.height).unwrap() * 4
    );
    for (index, pixel) in image.data.chunks_exact(expected.len()).enumerate() {
        assert_eq!(pixel, expected, "pixel {index} did not match");
    }
}

#[cfg(feature = "gpu")]
#[test]
fn gpu_renderer_reports_supported_texture_formats() {
    let Some((renderer, _device)) = try_init_gpu_renderer_with_device() else {
        return;
    };
    let expected: Vec<_> = GaneshBackend::CANDIDATE_TEXTURE_FORMATS
        .iter()
        .copied()
        .filter(|format| {
            renderer
                .state
                .backend
                .can_wrap_texture_format(*format)
                .is_ok()
        })
        .collect();
    assert_eq!(renderer.supported_texture_formats(), expected);
}

#[cfg(feature = "gpu")]
#[test]
fn gpu_renderer_reports_supported_image_formats() {
    let Some(renderer) = try_init_gpu_renderer() else {
        return;
    };
    assert_eq!(
        renderer.supported_image_formats(),
        supported_image_formats()
    );
}

#[cfg(feature = "gpu")]
#[test]
fn gpu_readback_returns_unpremultiplied_pixels_and_rejects_short_targets() {
    let Some(mut renderer) = try_init_gpu_renderer() else {
        return;
    };
    let scene = solid_scene(2, 2, Color::from_rgba8(255, 0, 0, 128));
    let mut source = &scene;
    let image = ImageRenderer::render_source(&mut renderer, &mut source, 2, 2).unwrap();
    assert_solid_rgba_image(&image, [255, 0, 0, 128]);
    let mut bgra = [0_u8; 16];
    let mut source = &scene;
    ImageRenderer::render_source_into(
        &mut renderer,
        &mut source,
        ImageBufferTarget {
            data: &mut bgra,
            width: 2,
            height: 2,
            bytes_per_row: 8,
            format: ImageBufferFormat::Bgra8Unorm,
        },
    )
    .unwrap();
    assert_eq!(bgra, [0, 0, 255, 128].repeat(4).as_slice());
    let mut float = [0_u8; 32];
    let mut source = &scene;
    ImageRenderer::render_source_into(
        &mut renderer,
        &mut source,
        ImageBufferTarget {
            data: &mut float,
            width: 2,
            height: 2,
            bytes_per_row: 16,
            format: ImageBufferFormat::Rgba16Float,
        },
    )
    .unwrap();
    let (pixels, _) = float.as_chunks::<8>();
    for pixel in pixels {
        assert_eq!(u16::from_le_bytes([pixel[0], pixel[1]]), 0x3c00);
        assert_eq!(&pixel[2..6], &[0; 4]);
        assert_eq!(u16::from_le_bytes([pixel[6], pixel[7]]), 0x3804);
    }
    let mut bytes = [0_u8; 16];
    for (stride, len) in [(7, 16), (8, 15)] {
        let mut source = &scene;
        let result = ImageRenderer::render_source_into(
            &mut renderer,
            &mut source,
            ImageBufferTarget {
                data: &mut bytes[..len],
                width: 2,
                height: 2,
                bytes_per_row: stride,
                format: ImageBufferFormat::Rgba8Unorm,
            },
        );
        assert!(matches!(result, Err(ImageRendererError::Target(_))));
    }
}

#[cfg(feature = "gpu")]
#[test]
fn gpu_renderer_renders_picture_to_image() {
    let Some(mut renderer) = try_init_gpu_renderer() else {
        return;
    };

    let mut sink = SkPictureRecorderSink::new(Rect::new(0.0, 0.0, 16.0, 16.0));
    {
        let mut painter = Painter::new(&mut sink);
        painter.fill_rect(
            Rect::new(0.0, 0.0, 16.0, 16.0),
            &Brush::Solid(Color::from_rgb8(0x11, 0x22, 0x33)),
        );
    }

    let picture = sink.finish_picture().unwrap();
    let image = renderer.render_picture(&picture, 16, 16).unwrap();

    assert_eq!(image.width, 16);
    assert_eq!(image.height, 16);
    assert_solid_rgba_image(&image, [0x11, 0x22, 0x33, 0xff]);
}

#[cfg(feature = "gpu")]
#[test]
fn abandoned_context_reports_flush_failure() {
    let Some((mut renderer, device)) = try_init_gpu_renderer_with_device() else {
        return;
    };
    let texture = gpu_render_target_texture(&device, 8, 8);
    let backend = &mut renderer.state.backend;
    let mut surface = backend.wrap_texture(&texture).unwrap();
    backend.direct_context().release_resources_and_abandon();
    for sync_cpu in [sk::gpu::SyncCpu::No, sk::gpu::SyncCpu::Yes] {
        assert!(matches!(
            backend.flush_surface(&mut surface, sync_cpu),
            Err(Error::FlushGpuSurface(_))
        ));
    }
}

#[cfg(feature = "gpu")]
#[test]
fn gpu_renderer_renders_source_to_texture() {
    let Some((mut renderer, device)) = try_init_gpu_renderer_with_device() else {
        return;
    };
    let texture = gpu_render_target_texture(&device, 24, 24);
    let scene = solid_scene(24, 24, Color::from_rgb8(0x2a, 0x6f, 0xdb));

    let mut source = &scene;
    TextureRenderer::render_source_into_texture(&mut renderer, &mut source, texture.clone())
        .unwrap();

    let mut image = RgbaImage::new(24, 24);
    read_texture_into(&device, &renderer.state.queue, &texture, 24, 24, &mut image).unwrap();
    assert_solid_rgba_image(&image, [0x2a, 0x6f, 0xdb, 0xff]);
}

#[cfg(feature = "gpu")]
#[test]
fn gpu_renderer_renders_picture_to_texture_visible_to_wgpu() {
    let Some((mut renderer, device)) = try_init_gpu_renderer_with_device() else {
        return;
    };
    let texture = gpu_render_target_texture(&device, 32, 18);
    let picture = solid_picture(32, 18, Color::from_rgb8(0x11, 0x44, 0xaa));

    renderer
        .render_picture_to_texture(&picture, &texture)
        .unwrap();

    let mut image = RgbaImage::new(32, 18);
    read_texture_into(&device, &renderer.state.queue, &texture, 32, 18, &mut image).unwrap();
    assert_solid_rgba_image(&image, [0x11, 0x44, 0xaa, 0xff]);
}

#[cfg(feature = "gpu")]
#[test]
fn gpu_renderer_readback_survives_scratch_texture_resize() {
    let Some(mut renderer) = try_init_gpu_renderer() else {
        return;
    };
    let mut image = RgbaImage::new(1, 1);

    let first = solid_picture(8, 8, Color::from_rgb8(0xff, 0x00, 0x00));
    renderer
        .render_picture_into(&first, 8, 8, &mut image)
        .unwrap();
    assert_eq!((image.width, image.height), (8, 8));
    assert_solid_rgba_image(&image, [0xff, 0x00, 0x00, 0xff]);

    let resized = solid_picture(13, 9, Color::from_rgb8(0x00, 0xff, 0x00));
    renderer
        .render_picture_into(&resized, 13, 9, &mut image)
        .unwrap();
    assert_eq!((image.width, image.height), (13, 9));
    assert_solid_rgba_image(&image, [0x00, 0xff, 0x00, 0xff]);
}

#[cfg(feature = "gpu")]
#[test]
fn gpu_renderer_source_to_image_survives_scratch_texture_resize() {
    let Some(mut renderer) = try_init_gpu_renderer() else {
        return;
    };

    let first = solid_scene(7, 7, Color::from_rgb8(0xff, 0x00, 0x00));
    let mut first_source = &first;
    let image = ImageRenderer::render_source(&mut renderer, &mut first_source, 7, 7).unwrap();
    assert_eq!((image.width, image.height), (7, 7));
    assert_solid_rgba_image(&image, [0xff, 0x00, 0x00, 0xff]);

    let resized = solid_scene(11, 5, Color::from_rgb8(0x00, 0xff, 0x00));
    let mut resized_source = &resized;
    let image = ImageRenderer::render_source(&mut renderer, &mut resized_source, 11, 5).unwrap();
    assert_eq!((image.width, image.height), (11, 5));
    assert_solid_rgba_image(&image, [0x00, 0xff, 0x00, 0xff]);
}

#[cfg(feature = "gpu")]
#[test]
fn gpu_renderer_render_source_texture_returns_independent_texture() {
    let Some((mut renderer, device)) = try_init_gpu_renderer_with_device() else {
        return;
    };

    let mut first_scene = Scene::new();
    {
        let mut painter = Painter::new(&mut first_scene);
        painter.fill_rect(
            Rect::new(0.0, 0.0, 8.0, 8.0),
            &Brush::Solid(Color::from_rgb8(0xff, 0x00, 0x00)),
        );
    }

    let mut second_scene = Scene::new();
    {
        let mut painter = Painter::new(&mut second_scene);
        painter.fill_rect(
            Rect::new(0.0, 0.0, 8.0, 8.0),
            &Brush::Solid(Color::from_rgb8(0x00, 0xff, 0x00)),
        );
    }

    let mut first_source = &first_scene;
    let first_texture =
        TextureRenderer::render_source_texture(&mut renderer, &mut first_source, 8, 8).unwrap();

    let mut second_source = &second_scene;
    let _second_texture =
        TextureRenderer::render_source_texture(&mut renderer, &mut second_source, 8, 8).unwrap();

    let mut image = RgbaImage::new(8, 8);
    read_texture_into(
        &device,
        &renderer.state.queue,
        &first_texture,
        8,
        8,
        &mut image,
    )
    .unwrap();
    assert_solid_rgba_image(&image, [0xff, 0x00, 0x00, 0xff]);
}

#[cfg(all(feature = "gpu", target_os = "macos"))]
#[test]
fn gpu_external_image_bindings_keep_live_pixels_after_unbind_and_rebind() {
    use imaging::ExternalImage;
    use imaging::filter::{
        FilterColorSpace, FilterGraph, FilterId, FilterInput, FilterPrimitive, FilterPrimitiveKind,
    };
    use imaging::render::RenderContentError;
    use imaging_wgpu::{TextureImageError, TextureImageRenderer, TextureRendererError};

    let Some((mut renderer, device)) = try_init_gpu_renderer_with_device() else {
        return;
    };
    let descriptor = wgpu::TextureDescriptor {
        label: Some("external image test"),
        size: wgpu::Extent3d {
            width: 2,
            height: 2,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    };
    let source = device.create_texture(&descriptor);
    let target = gpu_render_target_texture(&device, 2, 2);
    let queue = renderer.state.queue.clone();
    let write = |texture: &wgpu::Texture, pixels: [[u8; 4]; 4]| {
        queue.write_texture(
            texture.as_image_copy(),
            pixels.as_flattened(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(8),
                rows_per_image: None,
            },
            texture.size(),
        );
        queue.submit([]);
    };
    let read_target = || {
        let mut image = RgbaImage::new(2, 2);
        read_texture_into(&device, &queue, &target, 2, 2, &mut image).unwrap();
        image
    };
    let handle = ExternalImage::new(2, 2, ImageAlphaType::AlphaPremultiplied);
    let mut scene = Scene::new();
    Painter::new(&mut scene).draw_image(&handle, Affine::IDENTITY);
    assert!(matches!(
        renderer.encode_scene_with_external_images(&scene),
        Err(Error::UnboundImage(image)) if image == handle
    ));
    assert!(matches!(
        renderer.render_source_into_texture(&mut &scene, target.clone()),
        Err(TextureRendererError::Content(RenderContentError::UnboundImage(image))) if image == handle
    ));

    let straight_alpha = ExternalImage::new(2, 2, ImageAlphaType::Alpha);
    assert_eq!(
        renderer.bind_image(&straight_alpha, &source),
        Err(TextureImageError::UnsupportedAlphaType)
    );
    let wrong_usage = device.create_texture(&wgpu::TextureDescriptor {
        usage: wgpu::TextureUsages::COPY_DST,
        ..descriptor.clone()
    });
    assert!(matches!(
        renderer.bind_image(&handle, &wrong_usage),
        Err(TextureImageError::InvalidTexture(_))
    ));
    renderer.bind_image(&handle, &source).unwrap();
    assert_eq!(
        renderer.bind_image(&handle, &source),
        Err(TextureImageError::AlreadyBound)
    );

    let red_half_alpha = [128, 0, 0, 128];
    let blue = [0, 0, 255, 255];
    let green = [0, 255, 0, 255];
    write(&source, [red_half_alpha, red_half_alpha, blue, blue]);
    let encoded = renderer.encode_scene_with_external_images(&scene).unwrap();
    renderer
        .render_encoded_scene_to_texture(&encoded, &target)
        .unwrap();
    assert_eq!(
        read_target().data,
        [[255, 0, 0, 128], [255, 0, 0, 128], blue, blue].as_flattened()
    );

    let mut masked_scene = Scene::new();
    Painter::new(&mut masked_scene).with_masked_group(
        MaskMode::Alpha,
        |mask| mask.draw_image(&handle, Affine::IDENTITY),
        |content| content.fill_rect(Rect::new(0.0, 0.0, 2.0, 2.0), Color::WHITE),
    );
    let masked = renderer
        .encode_scene_with_external_images(&masked_scene)
        .unwrap();

    let rect = Rect::new(0.0, 0.0, 2.0, 2.0);
    let mut unused = Scene::new();
    let unbound = ExternalImage::new(2, 2, ImageAlphaType::AlphaPremultiplied);
    Painter::new(&mut unused).draw_image(&unbound, Affine::IDENTITY);
    let graph = FilterGraph {
        region: rect,
        primitives: [unused, scene.clone()]
            .into_iter()
            .map(|scene| FilterPrimitive {
                subregion: None,
                color_space: FilterColorSpace::Srgb,
                kind: FilterPrimitiveKind::Image {
                    scene: Box::new(scene),
                },
            })
            .collect(),
        output: FilterInput::Result(FilterId(1)),
    };
    let mut filtered_scene = Scene::new();
    Painter::new(&mut filtered_scene).with_group(GroupRef::new().with_filter_graph(&graph), |p| {
        p.fill_rect(rect, Color::WHITE);
    });
    let filtered = renderer
        .encode_scene_with_external_images(&filtered_scene)
        .unwrap();

    assert!(renderer.unbind_image(&handle));
    assert!(!renderer.unbind_image(&handle));
    assert!(matches!(
        renderer.encode_scene_with_external_images(&scene),
        Err(Error::UnboundImage(_))
    ));

    let replacement = device.create_texture(&wgpu::TextureDescriptor {
        format: wgpu::TextureFormat::Bgra8Unorm,
        ..descriptor
    });
    let bgra_red = [0, 0, 255, 255];
    write(&replacement, [bgra_red; 4]);
    renderer.bind_image(&handle, &replacement).unwrap();

    // The ImageRenderer path accepts immediate commands and runs the callback only once.
    let mut callbacks = 0;
    let mut paint = |sink: &mut dyn imaging::PaintSink| {
        callbacks += 1;
        Painter::new(sink).draw_image(&handle, Affine::IDENTITY);
    };
    let image = renderer.render_source(&mut paint, 2, 2).unwrap();
    assert_eq!(callbacks, 1);
    assert_solid_rgba_image(&image, [255, 0, 0, 255]);

    write(&source, [green, green, red_half_alpha, red_half_alpha]);
    renderer
        .render_encoded_scene_to_texture(&encoded, &target)
        .unwrap();
    assert_eq!(
        read_target().data,
        [green, green, [255, 0, 0, 128], [255, 0, 0, 128]].as_flattened()
    );
    renderer
        .render_encoded_scene_to_texture(&masked, &target)
        .unwrap();
    assert_eq!(
        read_target().data,
        [
            [255; 4],
            [255; 4],
            [255, 255, 255, 128],
            [255, 255, 255, 128]
        ]
        .as_flattened()
    );

    renderer
        .render_encoded_scene_to_texture(&filtered, &target)
        .unwrap();
    assert_eq!(
        read_target().data,
        [green, green, [255, 0, 0, 128], [255, 0, 0, 128]].as_flattened()
    );

    source.destroy();
    assert!(matches!(
        renderer.render_encoded_scene_to_texture(&encoded, &target),
        Err(Error::CopyExternalImage(_))
    ));
}
