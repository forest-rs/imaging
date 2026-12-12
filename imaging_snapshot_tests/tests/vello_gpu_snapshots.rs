// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Image snapshot tests for `imaging_vello_gpu` using `kompari`.

#![cfg(feature = "vello_gpu")]

use std::sync::Arc;

use imaging::Painter;
use imaging_snapshot_tests::cases::{DEFAULT_HEIGHT, DEFAULT_WIDTH, build_scene};
use imaging_vello_gpu::{VelloGpuScene, VelloGpuSceneSink};
use kurbo::Rect;
use peniko::{Blob, Brush, ImageAlphaType, ImageBrush, ImageData, ImageFormat};

mod common;

use imaging_snapshot_tests::gpu;

#[test]
fn snapshots() {
    let width = u32::from(DEFAULT_WIDTH);
    let height = u32::from(DEFAULT_HEIGHT);
    let w = f64::from(width);
    let h = f64::from(height);

    let Some(mut renderer) = gpu::vello_gpu() else {
        return;
    };

    let mut errors = Vec::new();
    common::run_cases_with(
        "vello_gpu",
        |case| {
            let scene = build_scene(case, w, h);
            let native = renderer
                .encode_scene(&scene, width, height)
                .expect("encode scene");
            renderer
                .render(&native, width, height)
                .expect("render image")
        },
        |case| case.vello_gpu_max_diff_pixels(),
        &mut errors,
    );
    common::assert_no_snapshot_errors(errors);
}

#[test]
fn native_scene_sink_supports_image_brushes_with_renderer() {
    let Some(mut renderer) = gpu::vello_gpu() else {
        return;
    };

    let mut scene = VelloGpuScene::new(32, 32).unwrap();
    scene.reset();
    {
        let brush = Brush::Image(ImageBrush::new(ImageData {
            data: Blob::new(Arc::new([
                0xff, 0x20, 0x20, 0xff, 0x20, 0xff, 0x20, 0xff, 0x20, 0x20, 0xff, 0xff, 0xff, 0xff,
                0x20, 0xff,
            ])),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width: 2,
            height: 2,
        }));
        let mut sink = VelloGpuSceneSink::with_renderer(&mut scene, &mut renderer);
        let mut painter = Painter::new(&mut sink);
        painter.fill_rect(Rect::new(0.0, 0.0, 32.0, 32.0), &brush);
        sink.finish().expect("finish native scene sink");
    }

    let image = renderer
        .render(&scene, 32, 32)
        .expect("render native Vello GPU scene");
    let bytes = image.data.as_slice();
    assert_eq!(bytes.len(), 32 * 32 * 4);
    assert!(bytes.iter().any(|&channel| channel != 0));
}
