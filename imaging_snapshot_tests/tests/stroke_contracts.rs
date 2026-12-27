// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Stroke semantics that native stroking APIs cannot express directly.

#![cfg(any(
    feature = "tiny_skia",
    feature = "vello_cpu",
    feature = "skia",
    feature = "vello",
    feature = "vello_gpu"
))]

use imaging::{ClipRef, GroupRef, ImageRenderer, Painter, RgbaImage, record::Scene};
use kurbo::{Cap, Line, Rect, RoundedRect, Shape, Stroke};
use peniko::{Blob, Color, FontData};
use skrifa::MetadataProvider as _;
use std::sync::Arc;

#[cfg(any(feature = "skia", feature = "tiny_skia"))]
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

/// A zero-width stroke paints nothing, and a zero-width stroke clip excludes everything.
///
/// Each case is also rendered with a nonzero width to show that it would paint.
fn check_zero_width_strokes(renderer: &mut dyn ImageRenderer) {
    let font = FontData::new(
        Blob::new(Arc::new(include_bytes!(
            "../../test_assets/fonts/NotoSans-Regular.ttf"
        ))),
        0,
    );
    let glyph = imaging::record::Glyph {
        id: skrifa::FontRef::new(font.data.as_ref())
            .unwrap()
            .charmap()
            .map('H')
            .unwrap()
            .to_u32(),
        x: 16.,
        y: 28.,
    };
    let line = Line::new((4., 16.), (60., 16.)).to_path(0.1);
    let rect = Rect::new(8., 8., 56., 24.);
    let rounded = RoundedRect::from_rect(rect, 4.);
    let everything = Rect::new(0., 0., 64., 32.);
    let mut render = |width: f64, case: &str| -> RgbaImage {
        let stroke = Stroke::new(width);
        let mut scene = Scene::new();
        let mut painter = Painter::new(&mut scene);
        match case {
            "line" => painter.stroke(&line, &stroke, Color::WHITE).draw(),
            "rect" => painter.stroke(rect, &stroke, Color::WHITE).draw(),
            "rounded rect" => painter.stroke(rounded, &stroke, Color::WHITE).draw(),
            "mixed caps" => {
                let stroke = stroke.with_start_cap(Cap::Butt).with_end_cap(Cap::Square);
                painter.stroke(&line, &stroke, Color::WHITE).draw();
            }
            "dashes" => {
                let stroke = stroke.with_dashes(0., [4., 2.]);
                painter.stroke(&line, &stroke, Color::WHITE).draw();
            }
            "glyphs" => painter
                .glyphs(&font, Color::WHITE)
                .font_size(24.)
                .stroke_glyphs(&stroke, [glyph]),
            "clip" => painter.with_stroke_clip(&line, &stroke, |p| {
                p.fill_rect(everything, Color::WHITE);
            }),
            "group clip" => painter.with_group(
                GroupRef::new().with_clip(ClipRef::stroke(&line, &stroke)),
                |p| p.fill_rect(everything, Color::WHITE),
            ),
            _ => unreachable!(),
        }
        renderer.render_source(&mut &scene, 64, 32).unwrap()
    };
    let ink = |image: &RgbaImage| {
        image
            .data
            .iter()
            .skip(3)
            .step_by(4)
            .filter(|a| **a != 0)
            .count()
    };
    let cases = [
        "line",
        "rect",
        "rounded rect",
        "mixed caps",
        "dashes",
        "glyphs",
        "clip",
        "group clip",
    ];
    let mut failures = Vec::new();
    for case in cases {
        assert!(ink(&render(2., case)) > 0, "{case}: a 2px stroke paints");
        let inked = ink(&render(0., case));
        if inked != 0 {
            failures.push(format!("{case}: {inked} pixels"));
        }
    }
    assert!(
        failures.is_empty(),
        "zero-width strokes painted: {failures:?}"
    );
}

#[cfg(feature = "tiny_skia")]
#[test]
fn tiny_skia_zero_width_strokes() {
    check_zero_width_strokes(&mut imaging_tiny_skia::TinySkiaRenderer::new());
}

#[cfg(feature = "vello_cpu")]
#[test]
fn vello_cpu_zero_width_strokes() {
    check_zero_width_strokes(&mut imaging_vello_cpu::VelloCpuRenderer::default());
}

#[cfg(feature = "skia")]
#[test]
fn skia_zero_width_strokes() {
    check_zero_width_strokes(&mut imaging_skia::SkiaCpuRenderer::new());
}

#[cfg(any(feature = "skia_gpu", feature = "vello", feature = "vello_gpu"))]
fn check_gpu_zero_width_strokes<R: imaging_wgpu::TextureRenderer>() {
    if let Some(mut renderer) = imaging_snapshot_tests::gpu::renderer::<R>() {
        check_zero_width_strokes(&mut renderer);
    }
}

#[cfg(feature = "skia_gpu")]
#[test]
fn skia_gpu_zero_width_strokes() {
    check_gpu_zero_width_strokes::<imaging_skia::SkiaRenderer>();
}

#[cfg(feature = "vello")]
#[test]
fn vello_zero_width_strokes() {
    check_gpu_zero_width_strokes::<imaging_vello::VelloRenderer>();
}

#[cfg(feature = "vello_gpu")]
#[test]
fn vello_gpu_zero_width_strokes() {
    check_gpu_zero_width_strokes::<imaging_vello_gpu::VelloGpuRenderer>();
}
