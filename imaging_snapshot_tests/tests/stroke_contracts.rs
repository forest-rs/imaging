// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Stroke semantics that single-cap and even-dash native APIs cannot express directly.

#![cfg(any(feature = "skia", feature = "tiny_skia"))]

use imaging::{ImageRenderer, Painter, record::Scene};
use kurbo::{Cap, Line, Rect, Shape, Stroke};
use peniko::Color;

fn check_strokes(renderer: &mut dyn ImageRenderer) {
    for clip in [false, true] {
        let mut render = |style: Stroke| {
            let mut scene = Scene::new();
            let mut painter = Painter::new(&mut scene);
            let path = Line::new((10., 10.), (90., 10.)).to_path(0.1);
            if clip {
                painter.with_stroke_clip(&path, &style, |p| {
                    p.fill_rect(Rect::new(0., 0., 100., 20.), Color::WHITE);
                });
            } else {
                painter.stroke(&path, &style, Color::WHITE).draw();
            }
            let image = renderer.render_source(&mut &scene, 100, 20).unwrap();
            // Alpha along the horizontal centerline.
            core::array::from_fn::<_, 100, _>(|x| image.data[4 * (10 * 100 + x) + 3])
        };
        let base = Stroke::new(8.).with_caps(Cap::Butt);
        let odd = render(base.clone().with_dashes(0., [6., 3., 2.]));
        let even = render(base.clone().with_dashes(0., [6., 3., 2., 6., 3., 2.]));
        assert_eq!(odd, even, "odd dash cycle, clip={clip}");
        assert_eq!([odd[12], odd[17]], [255, 0], "dash and gap, clip={clip}");

        let caps = render(base.with_end_cap(Cap::Square));
        assert_eq!(
            [caps[8], caps[92]],
            [0, 255],
            "butt then square, clip={clip}"
        );
    }
}

#[cfg(feature = "skia")]
#[test]
fn skia_strokes() {
    check_strokes(&mut imaging_skia::SkiaCpuRenderer::new());
}

#[cfg(feature = "tiny_skia")]
#[test]
fn tiny_skia_strokes() {
    check_strokes(&mut imaging_tiny_skia::TinySkiaRenderer::new());
}
