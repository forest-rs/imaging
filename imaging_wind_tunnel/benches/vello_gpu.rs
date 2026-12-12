// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Measure CPU-side recording into a reusable Vello GPU scene with warm resources.

use std::hint::black_box;
use std::io::Cursor;

use criterion::{Criterion, criterion_group, criterion_main};
use imaging::{
    GlyphPixelSnap, Painter,
    kurbo::Affine,
    peniko::{Blob, Color, FontData, ImageAlphaType, ImageData, ImageFormat},
    record::{self, Glyph, Scene},
};
use imaging_scene_io::{SceneArchive, replay_dimensions};
use imaging_vello_gpu::{VelloGpuRenderer, VelloGpuScene, VelloGpuSceneSink};

fn grid(images: &[ImageData], count: usize) -> Scene {
    let mut scene = Scene::new();
    let mut painter = Painter::new(&mut scene);
    for (i, image) in images.iter().cycle().take(count).enumerate() {
        let i = u32::try_from(i).unwrap();
        let x = f64::from(i % 32 * 16);
        let y = f64::from(i / 32 * 16);
        painter.draw_image(image, Affine::translate((x, y)));
    }
    scene
}

fn text() -> Scene {
    let font = FontData::new(
        Blob::from(include_bytes!("../../test_assets/fonts/NotoSans-Regular.ttf").to_vec()),
        0,
    );
    let mut scene = Scene::new();
    let mut painter = Painter::new(&mut scene);
    for row in 0..32_u16 {
        painter
            .glyphs(&font, Color::BLACK)
            .font_size(14.0)
            .pixel_snap(GlyphPixelSnap::Hinted)
            .fill_glyphs((0..64_u16).map(|column| Glyph {
                id: 36 + u32::from(column % 26),
                x: f32::from(column * 14),
                y: f32::from(row * 20 + 16),
            }));
    }
    scene
}

fn encode(renderer: &mut VelloGpuRenderer, native: &mut VelloGpuScene, scene: &Scene) {
    native.reset();
    let mut sink = VelloGpuSceneSink::with_renderer(native, renderer);
    record::replay(black_box(scene), &mut sink);
    sink.finish().unwrap();
    black_box(native);
}

fn vello_gpu(c: &mut Criterion) {
    let gpu = pollster::block_on(imaging_wgpu::request_headless_device())
        .expect("the Vello GPU benchmark requires a GPU adapter");
    let mut group = c.benchmark_group("vello_gpu/encode");
    let mut benchmark = |name: &str, width, height, first: &Scene, second: &Scene| {
        group.bench_function(name, |b| {
            let mut renderer = VelloGpuRenderer::new(gpu.device.clone(), gpu.queue.clone());
            let mut native = VelloGpuScene::new(width, height).unwrap();
            encode(&mut renderer, &mut native, first);
            encode(&mut renderer, &mut native, second);
            let mut alternate = false;
            b.iter(|| {
                alternate = !alternate;
                encode(
                    &mut renderer,
                    &mut native,
                    if alternate { first } else { second },
                );
            });
        });
    };

    let images: Vec<_> = (0..1025_u32)
        .map(|i| {
            let [r, g, _, _] = i.to_le_bytes();
            ImageData {
                data: [r, g, 128, 255].repeat(16 * 16).into(),
                format: ImageFormat::Rgba8,
                alpha_type: ImageAlphaType::AlphaPremultiplied,
                width: 16,
                height: 16,
            }
        })
        .collect();
    for (name, distinct, count) in [
        ("one-image", 1, 251),
        ("distinct", 251, 251),
        ("scroll", 252, 251),
        ("scroll-large", 1025, 1024),
    ] {
        let first = grid(&images[..distinct], count);
        let second = grid(&images[usize::from(distinct > count)..distinct], count);
        benchmark(name, 512, 512, &first, &second);
    }

    let text = text();
    benchmark("text", 896, 640, &text, &text);

    let archive = SceneArchive::read_from(Cursor::new(include_bytes!(
        "../../test_assets/archives/overstory-dashboard.imgscene"
    )))
    .unwrap();
    let scene = archive.to_scene().unwrap();
    let [width, height] = archive.frame_size().unwrap();
    replay_dimensions(width, height).unwrap();
    benchmark("overstory-dashboard", width, height, &scene, &scene);
    group.finish();
}

criterion_group!(benches, vello_gpu);
criterion_main!(benches);
