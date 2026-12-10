// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// Portions of this file are derived from the Floem tiny-skia renderer,
// from the Floem project at https://github.com/lapce/floem, under the MIT license.

use super::composite::TinyBlendMode;
use super::geometry::{affine_to_skia, f32_to_i32, to_point};
use super::pixels::mul_div_255;
use alloc::vec;
use alloc::vec::Vec;
#[cfg(feature = "libm")]
#[allow(unused_imports, reason = "std provides inherent float methods")]
use core_maths::CoreFloat as _;
use kurbo::Affine;
use peniko::color;
use peniko::color::{ColorSpaceTag, DynamicColor, Srgb};
use peniko::{
    BrushRef, Color, Extend, Gradient, GradientKind, InterpolationAlphaSpace,
    RadialGradientPosition,
};
use tiny_skia::{
    GradientStop, LinearGradient, Paint, RadialGradient, Shader, SpreadMode, SweepGradient,
};

pub(super) fn to_color(color: Color) -> tiny_skia::Color {
    let c = color.to_rgba8();
    tiny_skia::Color::from_rgba8(c.r, c.g, c.b, c.a)
}

pub(super) fn brush_to_paint<'b>(
    brush: impl Into<BrushRef<'b>>,
    brush_transform: Option<Affine>,
    opacity: f32,
    blend_mode: TinyBlendMode,
) -> Option<Paint<'static>> {
    let shader_transform = affine_to_skia(brush_transform.unwrap_or(Affine::IDENTITY));
    let opacity = opacity.clamp(0.0, 1.0);
    let shader = match brush.into() {
        BrushRef::Solid(c) => Shader::SolidColor(scale_tiny_skia_color_alpha(to_color(c), opacity)),
        BrushRef::Gradient(g) => {
            let stops = expand_gradient_stops(g, opacity);
            let tiny_stops = stops
                .iter()
                .map(|stop| GradientStop::new(stop.offset, stop.color))
                .collect();
            let spread_mode = to_spread_mode(g.extend);
            match g.kind {
                GradientKind::Linear(linear) => LinearGradient::new(
                    to_point(linear.start),
                    to_point(linear.end),
                    tiny_stops,
                    spread_mode,
                    shader_transform,
                )?,
                GradientKind::Radial(RadialGradientPosition {
                    start_center,
                    start_radius,
                    end_center,
                    end_radius,
                }) => RadialGradient::new(
                    to_point(start_center),
                    start_radius,
                    to_point(end_center),
                    end_radius,
                    tiny_stops,
                    spread_mode,
                    shader_transform,
                )?,
                GradientKind::Sweep(sweep) => SweepGradient::new(
                    to_point(sweep.center),
                    sweep.start_angle.to_degrees(),
                    sweep.end_angle.to_degrees(),
                    tiny_stops,
                    spread_mode,
                    shader_transform,
                )?,
            }
        }
        BrushRef::Image(_) => return None,
    };
    Some(Paint {
        shader,
        blend_mode,
        ..Default::default()
    })
}

const GRADIENT_TOLERANCE: f32 = 0.01;
// Leave half an 8-bit channel step for the approximation and half for rounding.
const PREMULTIPLIED_RAMP_TOLERANCE: f32 = 0.5 / 255.0;
// Bound the cost of very narrow or highly curved segments.
const MAX_RAMP_SUBDIVISION_DEPTH: u8 = 8;

#[derive(Clone, Copy)]
struct ExpandedGradientStop {
    offset: f32,
    color: tiny_skia::Color,
}

#[derive(Clone, Copy)]
struct GradientSegment {
    start_offset: f32,
    start_color: DynamicColor,
    end_offset: f32,
    end_color: DynamicColor,
}

fn expand_gradient_stops(gradient: &Gradient, opacity: f32) -> Vec<ExpandedGradientStop> {
    if gradient.stops.is_empty() {
        return Vec::new();
    }

    if gradient.stops.len() == 1 {
        let stop = &gradient.stops[0];
        let color = stop.color.to_alpha_color::<Srgb>().convert::<Srgb>();
        return vec![ExpandedGradientStop {
            offset: stop.offset,
            color: scale_tiny_skia_color_alpha(alpha_color_to_tiny_skia(color), opacity),
        }];
    }

    let mut expanded = Vec::new();
    for segment in gradient.stops.windows(2) {
        let segment = GradientSegment {
            start_offset: segment[0].offset,
            start_color: segment[0].color,
            end_offset: segment[1].offset,
            end_color: segment[1].color,
        };
        if segment.start_offset == segment.end_offset {
            push_gradient_stop(
                &mut expanded,
                segment.start_offset,
                segment.start_color.to_alpha_color::<Srgb>(),
                opacity,
            );
            push_gradient_stop(
                &mut expanded,
                segment.end_offset,
                segment.end_color.to_alpha_color::<Srgb>(),
                opacity,
            );
            continue;
        }

        expand_gradient_segment(&mut expanded, segment, gradient, opacity);
    }

    expanded
}

fn expand_gradient_segment(
    expanded: &mut Vec<ExpandedGradientStop>,
    segment: GradientSegment,
    gradient: &Gradient,
    opacity: f32,
) {
    if gradient.interpolation_alpha_space == InterpolationAlphaSpace::Premultiplied
        && segment.start_color.components[3] != segment.end_color.components[3]
    {
        expand_varying_alpha_segment(expanded, segment, gradient, opacity);
        return;
    }
    let tolerance = if gradient.interpolation_cs == ColorSpaceTag::LinearSrgb {
        // Preserve the transfer curve to approximately one output level in sRGB8.
        0.0005
    } else {
        GRADIENT_TOLERANCE
    };
    let mut push_sample = |(t, color): (f32, color::AlphaColor<Srgb>)| {
        let offset = if t == 0.0 {
            if !expanded.is_empty() {
                return;
            }
            segment.start_offset
        } else if t == 1.0 {
            segment.end_offset
        } else {
            let offset = segment.start_offset + (segment.end_offset - segment.start_offset) * t;
            // Tiny-skia treats repeated offsets as hard stops. A generated sample may
            // round onto an authored stop when the segment spans few f32 values.
            if offset <= segment.start_offset || offset >= segment.end_offset {
                return;
            }
            offset
        };
        push_gradient_stop(expanded, offset, color, opacity);
    };
    match gradient.interpolation_alpha_space {
        InterpolationAlphaSpace::Premultiplied => color::gradient::<Srgb>(
            segment.start_color,
            segment.end_color,
            gradient.interpolation_cs,
            gradient.hue_direction,
            tolerance,
        )
        .map(|(t, color)| (t, color.un_premultiply()))
        .for_each(&mut push_sample),
        InterpolationAlphaSpace::Unpremultiplied => color::gradient_unpremultiplied::<Srgb>(
            segment.start_color,
            segment.end_color,
            gradient.interpolation_cs,
            gradient.hue_direction,
            tolerance,
        )
        .for_each(&mut push_sample),
    }
}

fn expand_varying_alpha_segment(
    expanded: &mut Vec<ExpandedGradientStop>,
    segment: GradientSegment,
    gradient: &Gradient,
    opacity: f32,
) {
    let interpolation = segment.start_color.interpolate(
        segment.end_color,
        gradient.interpolation_cs,
        gradient.hue_direction,
    );
    let sample = |offset| {
        let t = (offset - segment.start_offset) / (segment.end_offset - segment.start_offset);
        let color = if t == 0.0 && segment.start_color.flags.missing().is_empty() {
            segment.start_color
        } else if t == 1.0 && segment.end_color.flags.missing().is_empty() {
            segment.end_color
        } else {
            interpolation.eval(t)
        };
        let [r, g, b, a] = color.to_alpha_color::<Srgb>().components;
        // Keep the sample in float until rasterization. Quantizing straight RGB and
        // alpha at each stop compounds the error when tiny-skia premultiplies them.
        let color = tiny_skia::Color::from_rgba(
            r.clamp(0.0, 1.0),
            g.clamp(0.0, 1.0),
            b.clamp(0.0, 1.0),
            a.clamp(0.0, 1.0) * opacity,
        )
        .unwrap_or(tiny_skia::Color::TRANSPARENT);
        ExpandedGradientStop { offset, color }
    };
    let start = if let Some(previous) = expanded.last() {
        *previous
    } else {
        let start = sample(segment.start_offset);
        expanded.push(start);
        start
    };
    let end = sample(segment.end_offset);
    subdivide_varying_alpha_segment(expanded, &sample, start, end, MAX_RAMP_SUBDIVISION_DEPTH);
}

fn subdivide_varying_alpha_segment(
    expanded: &mut Vec<ExpandedGradientStop>,
    sample: &impl Fn(f32) -> ExpandedGradientStop,
    start: ExpandedGradientStop,
    end: ExpandedGradientStop,
    remaining_depth: u8,
) {
    let middle = start.offset.midpoint(end.offset);
    if remaining_depth > 0 && start.offset < middle && middle < end.offset {
        let midpoint = sample(middle);
        // Test the midpoint and both quarter points before accepting a segment.
        // Compute offsets in the shader's f32 domain so no sample becomes a hard stop.
        if [
            midpoint,
            sample(start.offset.midpoint(middle)),
            sample(middle.midpoint(end.offset)),
        ]
        .into_iter()
        .any(|target| {
            straight_interpolation_error(start, end, target) > PREMULTIPLIED_RAMP_TOLERANCE
        }) {
            subdivide_varying_alpha_segment(expanded, sample, start, midpoint, remaining_depth - 1);
            subdivide_varying_alpha_segment(expanded, sample, midpoint, end, remaining_depth - 1);
            return;
        }
    }
    expanded.push(end);
}

fn straight_interpolation_error(
    start: ExpandedGradientStop,
    end: ExpandedGradientStop,
    target: ExpandedGradientStop,
) -> f32 {
    let t = (target.offset - start.offset) / (end.offset - start.offset);
    let lerp = |a: f32, b: f32| a + (b - a) * t;
    let alpha = lerp(start.color.alpha(), end.color.alpha());
    let target_alpha = target.color.alpha();
    let mut error = (alpha - target_alpha).abs();
    for (a, b, expected) in [
        (start.color.red(), end.color.red(), target.color.red()),
        (start.color.green(), end.color.green(), target.color.green()),
        (start.color.blue(), end.color.blue(), target.color.blue()),
    ] {
        // The native shader interpolates straight RGB and alpha, then multiplies.
        error = error.max((lerp(a, b) * alpha - expected * target_alpha).abs());
    }
    error
}

fn push_gradient_stop(
    expanded: &mut Vec<ExpandedGradientStop>,
    offset: f32,
    color: color::AlphaColor<Srgb>,
    opacity: f32,
) {
    let tiny_color = scale_tiny_skia_color_alpha(alpha_color_to_tiny_skia(color), opacity);
    if let Some(previous) = expanded.last()
        && previous.offset == offset
        && previous.color == tiny_color
    {
        return;
    }
    expanded.push(ExpandedGradientStop {
        offset,
        color: tiny_color,
    });
}

fn alpha_color_to_tiny_skia(color: color::AlphaColor<Srgb>) -> tiny_skia::Color {
    let color = color.to_rgba8();
    tiny_skia::Color::from_rgba8(color.r, color.g, color.b, color.a)
}

pub(super) fn opacity_to_u8(opacity: f32) -> u8 {
    let scaled = (opacity.clamp(0.0, 1.0) * 255.0).round();
    if scaled <= 0.0 {
        0
    } else if scaled >= f32::from(u8::MAX) {
        u8::MAX
    } else {
        u8::try_from(f32_to_i32(scaled)).expect("rounded opacity must fit in u8")
    }
}

fn scale_tiny_skia_color_alpha(color: tiny_skia::Color, opacity: f32) -> tiny_skia::Color {
    let rgba = color.to_color_u8();
    tiny_skia::Color::from_rgba8(
        rgba.red(),
        rgba.green(),
        rgba.blue(),
        mul_div_255(rgba.alpha(), opacity_to_u8(opacity)),
    )
}

pub(super) fn to_spread_mode(extend: Extend) -> SpreadMode {
    match extend {
        Extend::Pad => SpreadMode::Pad,
        Extend::Repeat => SpreadMode::Repeat,
        Extend::Reflect => SpreadMode::Reflect,
    }
}
