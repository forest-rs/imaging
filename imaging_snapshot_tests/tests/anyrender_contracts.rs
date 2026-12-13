// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Verify mask scope through `AnyRender` recording, capture and CPU replay.

#![cfg(any(feature = "skia", feature = "tiny_skia", feature = "vello_cpu"))]

use anyrender_imaging::{
    anyrender::{AntiAliasing, MaskMode, PaintScene, Scene},
    from_scene,
};
use imaging::ImageRenderer;
use imaging_scene_io::SceneArchive;
use kurbo::{Affine, Rect};
use peniko::{Color, Fill, Mix};

fn check_mask(renderer: &mut dyn ImageRenderer) {
    let area = Rect::new(0., 0., 32., 8.);
    let mut source = Scene::new();
    let paint = |scene: &mut Scene, color, rect: &Rect| {
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            color,
            None,
            rect,
            AntiAliasing::Enabled,
        );
    };
    paint(&mut source, Color::BLACK, &area);
    source.push_layer(
        Fill::NonZero,
        Mix::Normal,
        1.,
        Affine::IDENTITY,
        &area,
        None,
        None,
    );
    paint(&mut source, Color::WHITE, &area);
    // Only earlier siblings in this layer are affected by the translated mask clip.
    source.push_mask_layer(
        Fill::NonZero,
        MaskMode::Alpha,
        Affine::translate((8., 0.)),
        &Rect::new(0., 0., 8., 8.),
    );
    paint(&mut source, Color::WHITE, &area);
    source.pop_layer();
    paint(
        &mut source,
        Color::from_rgb8(255, 0, 0),
        &Rect::new(24., 0., 32., 8.),
    );
    source.pop_layer();

    let scene = from_scene(&source).unwrap();
    let mut replay = SceneArchive::capture(&scene, 32, 8)
        .unwrap()
        .to_scene()
        .unwrap();
    let image = renderer.render_source(&mut replay, 32, 8).unwrap();
    let pixels = image.data.as_chunks::<4>().0;
    for (i, pixel) in pixels.iter().enumerate() {
        let expected = match i % 32 {
            8..16 => [255, 255, 255, 255],
            24..32 => [255, 0, 0, 255],
            _ => [0, 0, 0, 255],
        };
        assert_eq!(*pixel, expected, "pixel {i}");
    }
}

#[cfg(feature = "tiny_skia")]
#[test]
fn tiny_skia() {
    check_mask(&mut imaging_tiny_skia::TinySkiaRenderer::new());
}

#[cfg(feature = "skia")]
#[test]
fn skia() {
    check_mask(&mut imaging_skia::SkiaCpuRenderer::new());
}

#[cfg(feature = "vello_cpu")]
#[test]
fn vello_cpu() {
    check_mask(&mut imaging_vello_cpu::VelloCpuRenderer::default());
}
