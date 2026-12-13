// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Verify `AnyRender` recording, capture and replay.

#![cfg(any(
    feature = "skia",
    feature = "tiny_skia",
    feature = "vello_cpu",
    feature = "vello_gpu"
))]

use anyrender_imaging::{
    anyrender::{AntiAliasing, PaintScene, Scene},
    from_scene,
};
use imaging::ImageRenderer;
use imaging_scene_io::SceneArchive;
use kurbo::{Affine, Rect};
use peniko::{Color, Fill, Mix};

#[cfg(any(feature = "tiny_skia", feature = "skia"))]
#[test]
fn convolution_and_transfer_survive_capture() {
    use anyrender_imaging::anyrender::{
        Filter,
        filters::{FilterEffect, component_transfer::ComponentTransferFilter, convolution},
    };

    let area = Rect::new(0., 0., 32., 16.);
    let mut kernel = convolution::gaussian_3x3();
    kernel.divisor = 0.;
    let graph = Filter::linear_list(
        [
            FilterEffect::ConvolveMatrix(kernel),
            FilterEffect::ComponentTransfer(ComponentTransferFilter::invert(1.)),
        ],
        area,
    );
    let mut source = Scene::new();
    source.push_layer(
        Fill::NonZero,
        Mix::Normal,
        1.,
        Affine::IDENTITY,
        &area,
        Some(graph.into()),
        None,
    );
    for (x, color) in [(0., Color::BLACK), (16., Color::WHITE)] {
        source.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            color,
            None,
            &Rect::new(x, 0., x + 16., 16.),
            AntiAliasing::Enabled,
        );
    }
    source.pop_layer();
    let scene = from_scene(&source).unwrap();
    check_filter(scene, |row| {
        assert_eq!(row[4], [255; 4]);
        assert_eq!(row[28], [0, 0, 0, 255]);
        // The normalized kernel straddles the edge before inversion.
        assert!(row[15][0] > row[16][0] && row[15][0] < 255 && row[16][0] > 0);
    });
}

#[test]
fn changing_regions_crops_inputs_before_sampling() {
    use anyrender_imaging::anyrender::{
        Filter,
        filters::{FilterEffect, FilterInputs},
    };
    let area = Rect::new(0., 0., 32., 16.);
    let mut source = Scene::new();
    let mut graph = Filter::new(area);
    graph.add(FilterEffect::Offset(kurbo::Vec2::ZERO), FilterInputs::NONE);
    graph.set_region(Rect::new(12., 0., 28., 16.));
    graph.add(FilterEffect::blur(2.), FilterInputs::NONE);
    graph.set_region(area);
    graph.add(
        FilterEffect::Offset(kurbo::Vec2::new(2., 0.)),
        FilterInputs::NONE,
    );
    source.push_layer(
        Fill::NonZero,
        Mix::Normal,
        1.,
        Affine::IDENTITY,
        &area,
        Some(
            graph
                .with_color_space(anyrender_imaging::anyrender::filters::FilterColorSpace::Srgb)
                .into(),
        ),
        None,
    );
    for rect in [Rect::new(0., 0., 12., 16.), Rect::new(22., 0., 26., 16.)] {
        source.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::WHITE,
            None,
            &rect,
            AntiAliasing::Enabled,
        );
    }
    source.pop_layer();
    let scene = from_scene(&source).unwrap();
    let archive = SceneArchive::capture(&scene, 32, 16).unwrap();
    let mut replay = archive.to_scene().unwrap();
    let mut check = |renderer: &mut dyn ImageRenderer| {
        let image = renderer.render_source(&mut replay, 32, 16).unwrap();
        let row = &image.data.as_chunks::<4>().0[8 * 32..9 * 32];
        // The left rectangle ends where the blur region starts. The other
        // rectangle must contribute, including a halo, then move right.
        assert_eq!(row[14][3], 0);
        assert!(row[23][3] > 0 && row[23][3] < row[26][3]);
        assert!(row[29][3] > 0);
        assert_eq!(row[30][3], 0);
    };
    #[cfg(feature = "tiny_skia")]
    check(&mut imaging_tiny_skia::TinySkiaRenderer::new());
    #[cfg(feature = "skia")]
    check(&mut imaging_skia::SkiaCpuRenderer::new());
    #[cfg(feature = "vello_cpu")]
    check(&mut imaging_vello_cpu::VelloCpuRenderer::default());
    #[cfg(feature = "vello_gpu")]
    if let Some(mut renderer) = imaging_snapshot_tests::gpu::vello_gpu() {
        check(&mut renderer);
    }
}

#[cfg(any(feature = "tiny_skia", feature = "skia"))]
fn check_filter(scene: imaging::record::Scene, assert_row: impl Fn(&[[u8; 4]])) {
    let mut replay = SceneArchive::capture(&scene, 32, 16)
        .unwrap()
        .to_scene()
        .unwrap();
    let mut check = |renderer: &mut dyn ImageRenderer| {
        let image = renderer.render_source(&mut replay, 32, 16).unwrap();
        let row = &image.data.as_chunks::<4>().0[8 * 32..9 * 32];
        assert_row(row);
    };
    #[cfg(feature = "tiny_skia")]
    check(&mut imaging_tiny_skia::TinySkiaRenderer::new());
    #[cfg(feature = "skia")]
    check(&mut imaging_skia::SkiaCpuRenderer::new());
}

#[cfg(any(feature = "tiny_skia", feature = "skia"))]
#[test]
fn backdrop_graph_samples_the_parent_before_the_group_clip() {
    use anyrender_imaging::anyrender::{Filter, filters::FilterEffect};
    let area = Rect::new(0., 0., 32., 16.);
    let mut source = Scene::new();
    let fill = |scene: &mut Scene, rect, color| {
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            color,
            None,
            &rect,
            AntiAliasing::Enabled,
        );
    };
    fill(&mut source, area, Color::BLACK);
    fill(&mut source, Rect::new(0., 0., 8., 16.), Color::WHITE);
    let graph = Filter::linear_list(
        [
            FilterEffect::Offset(kurbo::Vec2::new(12., 0.)),
            FilterEffect::invert(1.),
        ],
        area,
    );
    source.push_layer(
        Fill::NonZero,
        Mix::Normal,
        1.,
        Affine::IDENTITY,
        &Rect::new(12., 0., 28., 16.),
        None,
        Some(graph.into()),
    );
    let red = Color::from_rgb8(255, 0, 0);
    fill(&mut source, Rect::new(16., 0., 20., 16.), red);
    source.pop_layer();
    let scene = from_scene(&source).unwrap();
    check_filter(scene, |row| {
        assert_eq!(row[4], [255; 4]); // Parent outside the clip.
        assert_eq!(row[14], [0, 0, 0, 255]); // White sampled from outside the clip, inverted.
        assert_eq!(row[18], [255, 0, 0, 255]); // Foreground unaffected.
        assert_eq!(row[24], [255; 4]); // Black backdrop, inverted.
        assert_eq!(row[30], [0, 0, 0, 255]); // Clip limits the result.
    });
}

#[cfg(any(feature = "skia", feature = "tiny_skia", feature = "vello_cpu"))]
fn check_mask(renderer: &mut dyn ImageRenderer) {
    use anyrender_imaging::anyrender::MaskMode;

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
