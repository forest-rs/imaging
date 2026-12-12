// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Verify `TinySkia` glyph coverage through the public drawing API.

#![cfg(feature = "tiny_skia")]

use imaging::{
    Painter,
    record::{Glyph, Scene},
};
use imaging_tiny_skia::TinySkiaRenderer;
use kurbo::{Affine, Stroke};
use peniko::{Blob, Color, FontData};

fn render(local: Affine, stroke: bool) -> Vec<u8> {
    let font = FontData::new(
        Blob::from(include_bytes!("../../test_assets/fonts/NotoSans-RobotoFlex-test.ttc").to_vec()),
        1,
    );
    let mut scene = Scene::new();
    let mut painter = Painter::new(&mut scene);
    let run = painter
        .glyphs(&font, Color::BLACK)
        .font_size(64.0)
        .transform(Affine::translate((56., 56.)))
        .glyph_transform(Some(local));
    let glyph = [Glyph {
        id: 36,
        x: 8.,
        y: 8.,
    }];
    if stroke {
        run.stroke_glyphs(&Stroke::new(1.), glyph);
    } else {
        run.fill_glyphs(glyph);
    }
    let pixels = TinySkiaRenderer::new()
        .render_source(&mut &scene, 128, 128)
        .unwrap();
    pixels.data.iter().skip(3).step_by(4).copied().collect()
}

#[test]
fn glyph_stroke_has_an_inner_and_outer_edge() {
    let fill = render(Affine::IDENTITY, false);
    let stroke = render(Affine::IDENTITY, true);
    assert!(fill.iter().zip(&stroke).any(|(&a, &b)| a == 255 && b == 0));
    assert!(fill.iter().zip(&stroke).any(|(&a, &b)| a == 0 && b > 32));
}

#[test]
fn glyph_transform_is_relative_to_each_glyph_origin() {
    for stroke in [false, true] {
        let original = render(Affine::IDENTITY, stroke);
        // A half turn around the positioned glyph at (64,64), then shift by 4 px.
        let moved = render(Affine::new([-1., 0., 0., -1., 4., 0.]), stroke);
        // Compare the center of coverage to allow for edge antialiasing.
        let center = |alpha: &[u8]| {
            let mut sum = 0.;
            let mut x = 0.;
            let mut y = 0.;
            for (i, &a) in alpha.iter().enumerate() {
                sum += f64::from(a);
                x += f64::from(a) * ((i % 128) as f64 + 0.5);
                y += f64::from(a) * ((i / 128) as f64 + 0.5);
            }
            (x / sum, y / sum)
        };
        let (x, y) = center(&original);
        let (mx, my) = center(&moved);
        assert!((x + mx - 132.).abs() < 0.5);
        assert!((y + my - 128.).abs() < 0.5);
    }
}
