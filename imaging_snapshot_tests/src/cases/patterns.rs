// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use imaging::{PaintSink, Painter, Pattern, record::Scene};
use kurbo::{Affine, BezPath, Cap, Circle, Rect, RoundedRect, Stroke};
use peniko::Color;

use super::SnapshotCase;
use super::util::background;

pub(crate) struct GmScenePatterns;

impl SnapshotCase for GmScenePatterns {
    fn name(&self) -> &'static str {
        "gm_scene_patterns"
    }

    fn vello_max_diff_pixels(&self) -> u64 {
        // macOS GPUs differ by one channel level at four pixels on the round caps.
        4
    }

    fn run(&self, sink: &mut dyn PaintSink, width: f64, height: f64) {
        let paper = Color::from_rgb8(251, 239, 212);
        let ink = Color::from_rgb8(18, 45, 62);
        let teal = Color::from_rgb8(32, 166, 154);
        let coral = Color::from_rgb8(244, 92, 65);
        let gold = Color::from_rgb8(255, 183, 50);

        // The quarter circles must meet across all four edges of the tile.
        let bounds = Rect::new(0.0, 0.0, 56.0, 56.0);
        let mut tile = Scene::new();
        let mut motif = Painter::new(&mut tile);
        motif.fill_rect(bounds, ink);
        for corner in [(0.0, 0.0), (56.0, 0.0), (56.0, 56.0), (0.0, 56.0)] {
            motif.fill(Circle::new(corner, 26.0), teal).draw();
            motif.fill(Circle::new(corner, 18.0), ink).draw();
            motif.fill(Circle::new(corner, 14.0), coral).draw();
            motif.fill(Circle::new(corner, 6.0), paper).draw();
        }
        motif.fill(Circle::new((28.0, 28.0), 11.0), gold).draw();
        let pattern = Pattern::new(tile, bounds);

        background(sink, width, height, paper);
        let mut painter = Painter::new(sink);
        painter
            .fill(RoundedRect::new(16.0, 16.0, 240.0, 128.0, 28.0), &pattern)
            .brush_transform(Some(Affine::translate((16.0, 16.0))))
            .draw();

        // Reuse the scene at half scale with a different repeat origin.
        let mut wave = BezPath::new();
        wave.move_to((44.0, 208.0));
        wave.curve_to((100.0, 96.0), (156.0, 288.0), (212.0, 176.0));
        painter
            .stroke(wave, &Stroke::new(56.0).with_caps(Cap::Round), &pattern)
            .brush_transform(Some(Affine::translate((2.0, 10.0)) * Affine::scale(0.5)))
            .draw();
    }
}
