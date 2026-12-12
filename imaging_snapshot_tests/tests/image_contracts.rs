// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Pixel contracts shared by raster image consumers.

#![cfg(any(
    feature = "tiny_skia",
    feature = "vello_cpu",
    feature = "skia",
    feature = "vello",
    feature = "vello_hybrid"
))]

use imaging::{Painter, RgbaImage, record::Scene};
use kurbo::Affine;
use peniko::{Blob, ImageAlphaType, ImageData, ImageFormat};
use std::sync::Arc;

fn image_scene(data: ImageData) -> Scene {
    let mut scene = Scene::new();
    Painter::new(&mut scene).draw_image(&data, Affine::IDENTITY);
    scene
}

fn assert_pixels(image: RgbaImage, expected: [u8; 4]) {
    for pixel in image.data.chunks_exact(expected.len()) {
        assert_eq!(
            pixel, expected,
            "image pixels must honor channel order and alpha metadata"
        );
    }
}

fn check_raster_contract(mut render: impl FnMut(&Scene) -> RgbaImage) {
    for (format, alpha_type, pixel) in [
        (ImageFormat::Rgba8, ImageAlphaType::Alpha, [255, 0, 0, 128]),
        (ImageFormat::Bgra8, ImageAlphaType::Alpha, [0, 0, 255, 128]),
        (
            ImageFormat::Rgba8,
            ImageAlphaType::AlphaPremultiplied,
            [128, 0, 0, 128],
        ),
        (
            ImageFormat::Bgra8,
            ImageAlphaType::AlphaPremultiplied,
            [0, 0, 128, 128],
        ),
    ] {
        let scene = image_scene(ImageData {
            data: Blob::new(Arc::new(pixel.repeat(4))),
            format,
            alpha_type,
            width: 2,
            height: 2,
        });
        assert_pixels(render(&scene), [255, 0, 0, 128]);
    }
    // Metadata participates in cache identity even when the pixel blob is shared.
    let blob = Blob::new(Arc::new([255_u8, 0, 0, 255].repeat(4)));
    for (format, expected) in [
        (ImageFormat::Rgba8, [255, 0, 0, 255]),
        (ImageFormat::Bgra8, [0, 0, 255, 255]),
    ] {
        let scene = image_scene(ImageData {
            data: blob.clone(),
            format,
            alpha_type: ImageAlphaType::Alpha,
            width: 2,
            height: 2,
        });
        assert_pixels(render(&scene), expected);
    }
}

// Check the complete output, including untouched margins and both crop edges.
fn check_image_placement(renderer: &mut dyn imaging::ImageRenderer) {
    use imaging::{ImageBrush, ImageFit, ImagePlacement};
    use kurbo::Rect;
    use peniko::{ImageQuality, ImageSampler};

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    let brush = ImageBrush::new(ImageData {
        data: Blob::new(Arc::new([RED, BLUE].concat())),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width: 2,
        height: 1,
    })
    .with_sampler(ImageSampler::new().with_quality(ImageQuality::Low));
    let mut scene = Scene::new();
    let mut painter = Painter::new(&mut scene);
    // Use an opaque background so the uncovered pixels have defined RGB values.
    painter.fill_rect(Rect::new(0., 0., 14., 6.), peniko::Color::WHITE);
    painter.draw_image_in(&brush, Rect::new(1., 1., 5., 5.));
    painter.draw_image_in(
        &brush,
        ImagePlacement::new(Rect::new(6., 1., 10., 5.), ImageFit::Cover).align(1., 0.5),
    );
    painter.draw_image_in(
        &brush,
        ImagePlacement::new(Rect::new(11., 1., 13., 5.), ImageFit::Stretch)
            .source(Rect::new(0., 0., 1., 1.)),
    );
    let image = renderer.render_source(&mut &scene, 14, 6).unwrap();
    for (index, pixel) in image.data.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = (index % 14, index / 14);
        let expected = match (x, y) {
            (1..=2, 2..=3) | (11..=12, 1..=4) => RED,
            (3..=4, 2..=3) | (6..=9, 1..=4) => BLUE,
            _ => [255; 4],
        };
        assert_eq!(*pixel, expected, "pixel ({x}, {y})");
    }
}

#[cfg(any(feature = "tiny_skia", feature = "vello_cpu", feature = "skia"))]
fn check_external_rejection(renderer: &mut dyn imaging::ImageRenderer) {
    use imaging::render::{ImageRendererError, RenderUnsupportedError};
    let image = imaging::ExternalImage::new(2, 2, ImageAlphaType::AlphaPremultiplied);
    let mut scene = Scene::new();
    Painter::new(&mut scene).draw_image(&image, Affine::IDENTITY);
    let mut source = &scene;
    assert!(
        matches!(
            renderer.render_source(&mut source, 2, 2),
            Err(ImageRendererError::Unsupported(
                RenderUnsupportedError::ExternalImage
            ))
        ),
        "external images must fail explicitly on raster backends"
    );
    let mut masked = Scene::new();
    Painter::new(&mut masked).with_masked_group(
        imaging::MaskMode::Alpha,
        |mask| mask.draw_image(&image, Affine::IDENTITY),
        |content| content.fill_rect(kurbo::Rect::new(0.0, 0.0, 2.0, 2.0), peniko::Color::WHITE),
    );
    assert!(
        masked.has_external_images(),
        "external images inside masks must be discoverable"
    );
    let mut source = &masked;
    assert!(
        matches!(
            renderer.render_source(&mut source, 2, 2),
            Err(ImageRendererError::Unsupported(
                RenderUnsupportedError::ExternalImage
            ))
        ),
        "mask images must fail explicitly on raster backends"
    );
}

#[test]
#[cfg(feature = "tiny_skia")]
fn tiny_skia_raster_images() {
    let mut renderer = imaging_tiny_skia::TinySkiaRenderer::new();
    check_raster_contract(|scene| renderer.render_scene(scene, 2, 2).unwrap());
    check_image_placement(&mut renderer);
    check_external_rejection(&mut renderer);
}

#[test]
#[cfg(feature = "vello_cpu")]
fn vello_cpu_raster_images() {
    let mut renderer = imaging_vello_cpu::VelloCpuRenderer::new(2, 2);
    check_raster_contract(|scene| renderer.render_scene(scene, 2, 2).unwrap());
    check_image_placement(&mut renderer);
    check_external_rejection(&mut renderer);
}

#[test]
#[cfg(feature = "skia")]
fn skia_raster_images() {
    let mut renderer = imaging_skia::SkiaCpuRenderer::new();
    check_raster_contract(|scene| renderer.render_scene(scene, 2, 2).unwrap());
    check_image_placement(&mut renderer);
    check_external_rejection(&mut renderer);
}

#[cfg(any(feature = "skia_gpu", feature = "vello", feature = "vello_hybrid"))]
fn check_gpu_raster_images<R: imaging_wgpu::TextureRenderer>() {
    let Some(mut renderer) = imaging_snapshot_tests::gpu::renderer::<R>() else {
        return;
    };
    check_raster_contract(|mut scene| renderer.render_source(&mut scene, 2, 2).unwrap());
    check_image_placement(&mut renderer);
}

#[test]
#[cfg(feature = "skia_gpu")]
fn skia_gpu_raster_images() {
    check_gpu_raster_images::<imaging_skia::SkiaRenderer>();
}

#[test]
#[cfg(feature = "vello")]
fn vello_raster_images() {
    check_gpu_raster_images::<imaging_vello::VelloRenderer>();
}

#[test]
#[cfg(feature = "vello_hybrid")]
fn hybrid_raster_images() {
    check_gpu_raster_images::<imaging_vello_hybrid::VelloHybridRenderer>();
}
