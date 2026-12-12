// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Compare binary and antialiased edge coverage in the same frame.
#![cfg(any(
    feature = "tiny_skia",
    feature = "vello_cpu",
    feature = "vello_hybrid",
    feature = "skia"
))]

use imaging::{
    AntiAliasing, ImageRenderer, Painter,
    record::{Glyph, Scene},
};
use kurbo::{Affine, Circle, Line, Stroke};
use peniko::{Blob, Color, FontData};

fn check(renderer: &mut dyn ImageRenderer) {
    let font = FontData::new(
        Blob::from(include_bytes!("../../test_assets/fonts/NotoSans-RobotoFlex-test.ttc").to_vec()),
        1,
    );
    let mut scene = Scene::new();
    let mut painter = Painter::new(&mut scene);
    let color = Color::from_rgba8(255, 0, 0, 255);
    for (x, aa) in [(0., AntiAliasing::Disabled), (64., AntiAliasing::Enabled)] {
        painter
            .fill(Circle::new((x + 24., 20.), 15.3), color)
            .anti_aliasing(aa)
            .draw();
        painter
            .stroke(
                Line::new((x + 5., 46.), (x + 48., 73.)),
                &Stroke::new(4.),
                color,
            )
            .anti_aliasing(aa)
            .draw();
        painter
            .glyphs(&font, color)
            .font_size(40.)
            .transform(Affine::translate((x + 7., 120.)))
            .anti_aliasing(aa)
            .fill_glyphs([Glyph {
                id: 36,
                x: 0.,
                y: 0.,
            }]);
    }
    let image = renderer.render_source(&mut &scene, 128, 128).unwrap();
    let mut full = [[false; 3]; 2];
    let mut partial = [[false; 3]; 2];
    for (i, pixel) in image.data.as_chunks::<4>().0.iter().enumerate() {
        let column = (i % 128) / 64;
        let row = (i / 128 / 40).min(2);
        let alpha = pixel[3];

        full[column][row] |= alpha == 255;
        partial[column][row] |= (1..255).contains(&alpha);
    }
    assert_eq!(full, [[true; 3]; 2], "missing interior coverage");
    assert_eq!(partial, [[false; 3], [true; 3]], "fill, stroke, glyph");
}
#[cfg(feature = "tiny_skia")]
#[test]
fn tiny_skia() {
    check(&mut imaging_tiny_skia::TinySkiaRenderer::new());
}
#[cfg(feature = "skia")]
#[test]
fn skia() {
    check(&mut imaging_skia::SkiaCpuRenderer::new());
}
#[cfg(feature = "vello_cpu")]
#[test]
fn vello_cpu() {
    check(&mut imaging_vello_cpu::VelloCpuRenderer::new(128, 128));
}
#[cfg(feature = "vello_hybrid")]
#[test]
fn hybrid() {
    if let Some(mut r) = imaging_snapshot_tests::gpu::vello_hybrid() {
        check(&mut r);
    }
}

#[cfg(feature = "tiny_skia")]
#[test]
fn fractional_rectangles_follow_the_same_coverage_rule_as_paths() {
    use kurbo::{Rect, Shape as _};
    let rect = Rect::new(2.25, 2.25, 12.75, 12.75);
    for aa in [AntiAliasing::Enabled, AntiAliasing::Disabled] {
        let mut scene = Scene::new();
        let mut p = Painter::new(&mut scene);
        p.fill(rect, Color::WHITE).anti_aliasing(aa).draw();
        p.fill(rect.to_path(0.1), Color::WHITE)
            .transform(Affine::translate((16., 0.)))
            .anti_aliasing(aa)
            .draw();
        let image = imaging_tiny_skia::TinySkiaRenderer::new()
            .render_scene(&scene, 32, 16)
            .unwrap();
        for row in image.data.as_chunks::<128>().0 {
            // Rect and path rasterizers round three-quarter coverage to 192 and 191.
            assert!(
                row[..64]
                    .iter()
                    .zip(&row[64..])
                    .all(|(a, b)| a.abs_diff(*b) <= 1)
            );
        }
    }
}
