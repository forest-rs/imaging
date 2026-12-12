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
    check_stroke_bounds(renderer);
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

fn check_stroke_bounds(renderer: &mut dyn ImageRenderer) {
    use kurbo::{BezPath, Cap, Join};

    let mut scene = Scene::new();
    Painter::new(&mut scene)
        .stroke(
            Line::new((0., 0.), (20., 20.)),
            &Stroke::new(12.)
                .with_caps(Cap::Square)
                .with_join(Join::Round),
            Color::WHITE,
        )
        .transform(Affine::translate((32.25, 18.5)) * Affine::scale_non_uniform(3., 1.5))
        .draw();
    check_stroke_pixels(renderer, &scene);

    // The miter reaches almost four half-widths above the join at y=48.
    let mut path = BezPath::new();
    path.move_to((48., 108.));
    path.line_to((64., 48.));
    path.line_to((80., 108.));
    let mut scene = Scene::new();
    Painter::new(&mut scene)
        .stroke(
            &path,
            &Stroke::new(12.).with_join(Join::Miter).with_miter_limit(4.),
            Color::WHITE,
        )
        .draw();
    let top = check_stroke_pixels(renderer, &scene);
    assert!(top < 30, "expected a visible miter tip, got top row {top}");
}

fn check_stroke_pixels(renderer: &mut dyn ImageRenderer, mut scene: &Scene) -> usize {
    use imaging::record::PaintBounds;
    use kurbo::Point;

    let PaintBounds::Bounded(bounds) = scene.paint_bounds().unwrap() else {
        panic!("expected finite stroke bounds");
    };
    let pixels = renderer.render_source(&mut scene, 128, 128).unwrap();
    let mut top = None;
    for (i, pixel) in pixels.data.as_chunks::<4>().0.iter().enumerate() {
        if pixel[3] != 0 {
            let center = Point::new((i % 128) as f64 + 0.5, (i / 128) as f64 + 0.5);
            assert!(
                bounds.inflate(0.5, 0.5).contains(center),
                "{center:?} outside {bounds:?}"
            );
            top.get_or_insert(i / 128);
        }
    }
    top.expect("the stroke must produce visible pixels")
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
