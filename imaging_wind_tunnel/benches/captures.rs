// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Measure loading a capture and rendering a retained drawing into a reused target.

use std::hint::black_box;
use std::io::Cursor;
use std::path::Path;

use criterion::{Criterion, criterion_group, criterion_main};
use imaging::{ImageBufferTarget, ImageRenderer, RgbaImage};
use imaging_scene_io::{SceneArchive, replay_dimensions};
use imaging_tiny_skia::TinySkiaRenderer;
use imaging_vello_cpu::VelloCpuRenderer;

fn captures(c: &mut Criterion) {
    if let Some(path) = std::env::var_os("IMAGING_CAPTURE") {
        benchmark(c, Path::new(&path));
    } else {
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../test_assets/archives");
        for name in ["showcase.imgscene", "overstory-dashboard.imgscene"] {
            benchmark(c, &assets.join(name));
        }
    }
}

fn benchmark(c: &mut Criterion, path: &Path) {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let archive = SceneArchive::read_from(Cursor::new(&bytes)).expect("read capture");
    let [width, height] = archive
        .frame_size()
        .expect("capture must contain a frame size");
    let (w, h) = replay_dimensions(width, height).expect("supported frame dimensions");
    let scene = archive.to_scene().expect("rebuild capture");
    let mut group = c.benchmark_group(path.file_stem().unwrap().to_string_lossy());

    group.bench_function("decode", |b| {
        b.iter(|| {
            SceneArchive::read_from(Cursor::new(black_box(&bytes)))
                .unwrap()
                .to_scene()
                .unwrap()
        });
    });

    let mut measure = |name: &str, renderer: &mut dyn ImageRenderer| {
        group.bench_function(name, |b| {
            let mut target = RgbaImage::new(width, height);
            b.iter(|| {
                renderer
                    .render_source_into(
                        &mut &scene,
                        ImageBufferTarget::from_rgba_image(&mut target),
                    )
                    .unwrap_or_else(|e| panic!("{} ({name}): {e}", path.display()));
                black_box(&target.data);
            });
        });
    };
    measure("tiny-skia", &mut TinySkiaRenderer::new());
    measure("vello-cpu", &mut VelloCpuRenderer::new(w, h));
    group.finish();
}

criterion_group!(benches, captures);
criterion_main!(benches);
