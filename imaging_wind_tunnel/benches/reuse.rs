// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Stress repeated uses of a single resource within one recording or frame.

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use imaging::{
    GroupRef, MaskMode, MaskRef, Painter, Pattern, RgbaImage,
    kurbo::{BezPath, Rect},
    peniko::{Color, Extend, ImageAlphaType, ImageBrush, ImageData, ImageFormat},
    record::{self, Scene},
};
use imaging_vello_cpu::VelloCpuRenderer;

fn record_mask(c: &mut Criterion) {
    let mut mask = Scene::new();
    for i in 0..32 {
        let mut path = BezPath::new();
        path.move_to((0., 0.));
        path.line_to((0., 40.));
        path.line_to((10., 40.));
        path.line_to((10., f64::from(i)));
        path.close_path();
        Painter::new(&mut mask).fill(path, Color::WHITE).draw();
    }
    let mut source = Scene::new();
    for _ in 0..250 {
        let group = GroupRef::new().with_mask(MaskRef::new(MaskMode::Alpha, &mask));
        Painter::new(&mut source).with_group(group, |p| {
            p.fill_rect(Rect::new(0., 0., 20., 20.), Color::WHITE);
        });
    }

    let mut copy = Scene::new();
    record::replay(&source, &mut copy);
    assert_eq!(
        source, copy,
        "replay should preserve shared mask definitions"
    );
    c.bench_function("record/shared-mask", |b| {
        b.iter(|| {
            copy.clear();
            record::replay(black_box(&source), &mut copy);
            black_box(&copy);
        });
    });
}

fn render_tiles(c: &mut Criterion) {
    let bounds = Rect::new(0., 0., 64., 64.);
    let mut tile = Scene::new();
    Painter::new(&mut tile).fill_rect(bounds, Color::from_rgba8(13, 23, 43, 199));
    let pattern = Pattern::new(tile, bounds);
    let image = ImageBrush::new(ImageData {
        data: [13, 23, 43, 199].repeat(64 * 64).into(),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width: 64,
        height: 64,
    })
    .with_extend(Extend::Repeat);
    for (name, brush) in [
        ("pattern", imaging::BrushRef::from(&pattern)),
        ("image", (&image).into()),
    ] {
        let mut source = Scene::new();
        let mut painter = Painter::new(&mut source);
        for y in 0..32 {
            for x in 0..32 {
                let (x, y) = (f64::from(x * 16), f64::from(y * 16));
                painter.fill_rect(Rect::new(x, y, x + 16., y + 16.), brush);
            }
        }

        let mut renderer = VelloCpuRenderer::new(512, 512);
        let mut image = RgbaImage::new(512, 512);
        c.bench_function(&format!("vello-cpu/repeated-{name}"), |b| {
            b.iter(|| {
                renderer
                    .render_scene_into(black_box(&source), 512, 512, &mut image)
                    .unwrap();
                black_box(&image.data);
            });
        });
    }
}

criterion_group!(benches, record_mask, render_tiles);
criterion_main!(benches);
