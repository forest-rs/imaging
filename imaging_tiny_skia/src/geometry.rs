// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use kurbo::Stroke as KurboStroke;

// Portions of this file are derived from the Floem tiny-skia renderer,
// from the Floem project at https://github.com/lapce/floem, under the MIT license.

use alloc::vec::Vec;
#[cfg(feature = "libm")]
#[allow(unused_imports, reason = "std provides inherent float methods")]
use core_maths::CoreFloat as _;
use kurbo::{Affine, BezPath, Cap, Join, Point, Rect, Shape};
use peniko::kurbo::PathEl;
use tiny_skia::Stroke as TinyStroke;
use tiny_skia::{IntRect, LineCap, LineJoin, Path, PathBuilder, StrokeDash, Transform};

pub(super) fn to_point(point: Point) -> tiny_skia::Point {
    tiny_skia::Point::from_xy(f64_to_f32(point.x), f64_to_f32(point.y))
}

pub(super) fn is_axis_aligned(transform: Affine) -> bool {
    let coeffs = transform.as_coeffs();
    coeffs[1] == 0.0 && coeffs[2] == 0.0
}

pub(super) fn affine_scale_components(transform: Affine) -> (f64, f64, f64) {
    let coeffs = transform.as_coeffs();
    let scale_x = coeffs[0].hypot(coeffs[1]);
    let scale_y = coeffs[2].hypot(coeffs[3]);
    let uniform = (scale_x + scale_y) * 0.5;
    (scale_x, scale_y, uniform)
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "This helper is the centralized checked f32-to-i32 narrowing boundary"
)]
pub(super) fn f32_to_i32(value: f32) -> i32 {
    assert!(
        value.is_finite(),
        "value must be finite before narrowing to i32"
    );
    assert!(
        value >= i32::MIN as f32 && value <= i32::MAX as f32,
        "value must fit in i32 before narrowing"
    );
    value as i32
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "This helper is the centralized checked f64-to-f32 narrowing boundary"
)]
pub(super) fn f64_to_f32(value: f64) -> f32 {
    assert!(
        value.is_finite(),
        "value must be finite before narrowing to f32"
    );
    assert!(
        value >= f64::from(f32::MIN) && value <= f64::from(f32::MAX),
        "value must fit in f32 before narrowing"
    );
    value as f32
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "This helper is the centralized checked f64-to-i32 narrowing boundary"
)]
fn f64_to_i32(value: f64) -> i32 {
    assert!(
        value.is_finite(),
        "value must be finite before narrowing to i32"
    );
    assert!(
        value >= f64::from(i32::MIN) && value <= f64::from(i32::MAX),
        "value must fit in i32 before narrowing"
    );
    value as i32
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "This helper is the centralized checked f64-to-u32 narrowing boundary"
)]
pub(super) fn f64_to_u32(value: f64) -> u32 {
    assert!(
        value.is_finite(),
        "value must be finite before narrowing to u32"
    );
    assert!(
        value >= 0.0,
        "value must be non-negative before narrowing to u32"
    );
    assert!(
        value <= f64::from(u32::MAX),
        "value must fit in u32 before narrowing"
    );
    value as u32
}

pub(super) fn floor_to_i32(value: f64) -> i32 {
    f64_to_i32(value.floor())
}

fn ceil_to_i32(value: f64) -> i32 {
    f64_to_i32(value.ceil())
}

pub(super) fn round_to_i32(value: f64) -> i32 {
    f64_to_i32(value.round())
}

pub(super) fn transformed_axis_aligned_rect(shape: &impl Shape, transform: Affine) -> Option<Rect> {
    let rect = shape.as_rect()?;
    is_axis_aligned(transform).then(|| transform.transform_rect_bbox(rect))
}

pub(super) fn nearly_integral(value: f64) -> Option<i32> {
    let rounded = value.round();
    ((value - rounded).abs() <= 1e-6).then(|| round_to_i32(value))
}

pub(super) fn integer_translation(transform: Affine, x: f64, y: f64) -> Option<(i32, i32)> {
    let coeffs = transform.as_coeffs();
    (coeffs[0] == 1.0 && coeffs[1] == 0.0 && coeffs[2] == 0.0 && coeffs[3] == 1.0).then_some((
        nearly_integral(x + coeffs[4])?,
        nearly_integral(y + coeffs[5])?,
    ))
}

pub(super) fn kurbo_stroke_to_tiny_stroke(stroke: &KurboStroke) -> TinyStroke {
    let line_cap = match stroke.end_cap {
        Cap::Butt => LineCap::Butt,
        Cap::Square => LineCap::Square,
        Cap::Round => LineCap::Round,
    };
    let line_join = match stroke.join {
        Join::Bevel => LineJoin::Bevel,
        Join::Miter => LineJoin::Miter,
        Join::Round => LineJoin::Round,
    };
    TinyStroke {
        width: f64_to_f32(stroke.width),
        miter_limit: f64_to_f32(stroke.miter_limit),
        line_cap,
        line_join,
        dash: if stroke.dash_pattern.is_empty() {
            None
        } else {
            let mut intervals: Vec<_> =
                stroke.dash_pattern.iter().map(|v| f64_to_f32(*v)).collect();
            // An odd pattern swaps dashes and gaps on the second traversal.
            if intervals.len() % 2 == 1 {
                intervals.extend_from_within(..);
            }
            StrokeDash::new(intervals, f64_to_f32(stroke.dash_offset))
        },
    }
}

pub(super) fn shape_to_path(shape: &impl Shape) -> Option<Path> {
    let mut builder = PathBuilder::new();
    for element in shape.path_elements(0.1) {
        match element {
            PathEl::ClosePath => builder.close(),
            PathEl::MoveTo(p) => builder.move_to(f64_to_f32(p.x), f64_to_f32(p.y)),
            PathEl::LineTo(p) => builder.line_to(f64_to_f32(p.x), f64_to_f32(p.y)),
            PathEl::QuadTo(p1, p2) => {
                builder.quad_to(
                    f64_to_f32(p1.x),
                    f64_to_f32(p1.y),
                    f64_to_f32(p2.x),
                    f64_to_f32(p2.y),
                );
            }
            PathEl::CurveTo(p1, p2, p3) => {
                builder.cubic_to(
                    f64_to_f32(p1.x),
                    f64_to_f32(p1.y),
                    f64_to_f32(p2.x),
                    f64_to_f32(p2.y),
                    f64_to_f32(p3.x),
                    f64_to_f32(p3.y),
                );
            }
        }
    }
    builder.finish()
}

pub(super) fn path_to_tiny_skia_path(path: &BezPath) -> Option<Path> {
    let mut builder = PathBuilder::new();
    for element in path.elements() {
        match element {
            PathEl::ClosePath => builder.close(),
            PathEl::MoveTo(p) => builder.move_to(f64_to_f32(p.x), f64_to_f32(p.y)),
            PathEl::LineTo(p) => builder.line_to(f64_to_f32(p.x), f64_to_f32(p.y)),
            PathEl::QuadTo(p1, p2) => {
                builder.quad_to(
                    f64_to_f32(p1.x),
                    f64_to_f32(p1.y),
                    f64_to_f32(p2.x),
                    f64_to_f32(p2.y),
                );
            }
            PathEl::CurveTo(p1, p2, p3) => {
                builder.cubic_to(
                    f64_to_f32(p1.x),
                    f64_to_f32(p1.y),
                    f64_to_f32(p2.x),
                    f64_to_f32(p2.y),
                    f64_to_f32(p3.x),
                    f64_to_f32(p3.y),
                );
            }
        }
    }
    builder.finish()
}

pub(super) fn translation_components_if_axis_aligned(affine: Affine) -> Option<(f64, f64)> {
    let [xx, yx, xy, yy, dx, dy] = affine.as_coeffs();
    (xx == 1.0 && yx == 0.0 && xy == 0.0 && yy == 1.0).then_some((dx, dy))
}

pub(super) fn to_skia_rect(rect: Rect) -> Option<tiny_skia::Rect> {
    tiny_skia::Rect::from_ltrb(
        f64_to_f32(rect.x0),
        f64_to_f32(rect.y0),
        f64_to_f32(rect.x1),
        f64_to_f32(rect.y1),
    )
}

pub(super) fn rect_to_int_rect(rect: Rect) -> Option<IntRect> {
    IntRect::from_ltrb(
        floor_to_i32(rect.x0),
        floor_to_i32(rect.y0),
        ceil_to_i32(rect.x1),
        ceil_to_i32(rect.y1),
    )
}

pub(super) fn affine_to_skia(affine: Affine) -> Transform {
    let transform = affine.as_coeffs();
    Transform::from_row(
        f64_to_f32(transform[0]),
        f64_to_f32(transform[1]),
        f64_to_f32(transform[2]),
        f64_to_f32(transform[3]),
        f64_to_f32(transform[4]),
        f64_to_f32(transform[5]),
    )
}

pub(super) fn skia_transform(affine: Affine) -> Transform {
    affine_to_skia(affine)
}
