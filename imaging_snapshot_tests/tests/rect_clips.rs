// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Compare rectangular clips with the equivalent path on the sparse Vello backends.

#![cfg(any(feature = "vello_cpu", feature = "vello_hybrid"))]

use imaging::{ClipRef, ImageRenderer, Painter, record::Scene};
use kurbo::{Affine, Rect, Shape};
use peniko::Color;

fn check_rect_clips(renderer: &mut dyn ImageRenderer) {
    let rect = Rect::new(0.0, 0.0, 6.0, 4.0);
    let path = rect.to_path(0.1);
    for transform in [
        Affine::translate((3.0, 2.0)),
        Affine::translate((3.5, 2.25)),
        Affine::rotate(0.2).then_translate((3.0, 2.0).into()),
    ] {
        for nested in [false, true] {
            let mut render = |clip: ClipRef<'_>| {
                let clip = clip.with_transform(transform);
                let mut scene = Scene::new();
                Painter::new(&mut scene).with_clip(clip.clone(), |p| {
                    let fill = |p: &mut Painter<'_, Scene>| {
                        p.fill_rect(Rect::new(0.0, 0.0, 16.0, 8.0), Color::WHITE);
                    };
                    if nested {
                        p.with_clip(clip, fill);
                    } else {
                        fill(p);
                    }
                });
                renderer.render_source(&mut &scene, 16, 8).unwrap().data
            };
            let reference = render(ClipRef::fill(&path));
            let actual = render(ClipRef::fill(rect));
            assert_eq!(reference[(4 * 16 + 5) * 4 + 3], 255, "interior coverage");
            assert_eq!(reference[3], 0, "exterior coverage");
            for (i, (&a, &b)) in actual.iter().zip(reference.iter()).enumerate() {
                assert_eq!(a, b, "byte {i}, {transform:?}, nested={nested}");
            }
        }
    }
}

#[cfg(feature = "vello_cpu")]
#[test]
fn cpu_rect_clips_match_paths() {
    check_rect_clips(&mut imaging_vello_cpu::VelloCpuRenderer::new(16, 8));
}

#[cfg(feature = "vello_hybrid")]
#[test]
fn hybrid_rect_clips_match_paths() {
    if let Some(mut renderer) = imaging_snapshot_tests::gpu::vello_hybrid() {
        check_rect_clips(&mut renderer);
    }
}
