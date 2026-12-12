// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use alloc::vec::Vec;
use kurbo::{Affine, Cap, Join, Rect, Stroke, Vec2};
use peniko::Compose;

use super::{Clip, Command, Draw, Geometry, Group, Scene, ValidationError};
use crate::{
    Filter,
    filter::{EdgeMode, FilterEffects},
};

/// Conservative geometric extent of a recording in scene coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PaintBounds {
    /// No geometric output.
    Empty,
    /// All geometric output lies within this rectangle. Allow for rasterization
    /// even when the rectangle has zero width or height.
    Bounded(Rect),
    /// No finite bound was established. Keep the scene when culling.
    Unknown,
}

/// Approximate output extent for inspection and previews.
///
/// An estimate may omit visible pixels. Use [`Scene::paint_bounds`] for culling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PaintBoundsEstimate {
    /// No geometric output.
    Empty,
    /// Estimated extent in scene coordinates.
    Estimated(Rect),
    /// The recording did not provide enough information to estimate a rectangle.
    Unknown,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Conservative,
    Estimate,
}

impl Scene {
    /// Validate this recording and compute its geometric output bounds on demand.
    ///
    /// Uses path control points and expands strokes for caps and joins before transforming
    /// them. Clips can bound otherwise unknown content, including text, hairlines, blurs
    /// and backdrop effects. Masks are ignored because they can only reduce coverage.
    /// Offsets and sharp shadows include possible pixel rounding at each filter.
    /// A flood or a color matrix that creates alpha can paint beyond the source.
    ///
    /// These bounds describe the output only. Filters can sample outside the result.
    /// The bounds exclude rasterization effects such as antialiasing and rounding.
    /// Allow for those in device space before using bounds to skip rendering.
    ///
    /// After validation, the walk uses space proportional to nesting depth. Nothing is cached.
    pub fn paint_bounds(&self) -> Result<PaintBounds, ValidationError> {
        self.bounds(Mode::Conservative)
    }

    /// Estimate the output extent for previews and diagnostics.
    ///
    /// This uses the same validation, transforms and clipping as [`Self::paint_bounds`].
    /// For Gaussian blurs and soft shadows it estimates three standard deviations
    /// of spread on each destination axis. Kernels can extend beyond this rectangle.
    /// Backdrop effects and effects that paint transparent input still need an output
    /// limit such as a clip. Never discard draws or size a render target from an estimate.
    ///
    /// The optional `glyph-bounds` feature uses Skrifa's glyph extents at the recorded
    /// variation coordinates. It applies baseline snapping and allows one device pixel
    /// for hinting differences. Missing metrics or a disabled feature leave text unknown
    /// unless an enclosing clip or filter region supplies a bound.
    pub fn estimate_paint_bounds(&self) -> Result<PaintBoundsEstimate, ValidationError> {
        Ok(match self.bounds(Mode::Estimate)? {
            PaintBounds::Empty => PaintBoundsEstimate::Empty,
            PaintBounds::Bounded(rect) => PaintBoundsEstimate::Estimated(rect),
            PaintBounds::Unknown => PaintBoundsEstimate::Unknown,
        })
    }

    fn bounds(&self, mode: Mode) -> Result<PaintBounds, ValidationError> {
        self.validate()?;
        let mut stack = Vec::new();
        let mut output = PaintBounds::Empty;
        for command in self.commands() {
            match *command {
                Command::PushContext(_) | Command::PopContext => {}
                Command::Draw(id) => output = output.union(draw_bounds(self.draw_op(id), mode)),
                Command::PushClip(_) | Command::PushGroup(_) => {
                    stack.push((command, output));
                    output = PaintBounds::Empty;
                }
                Command::PopClip | Command::PopGroup => {
                    let (open, parent) = stack.pop().expect("validated scope");
                    output = parent.union(match *open {
                        Command::PushClip(id) => output.intersect(clip_bounds(self.clip(id))),
                        Command::PushGroup(id) => group_bounds(self.group(id), output, mode),
                        _ => unreachable!(),
                    });
                }
            }
        }
        Ok(output)
    }
}

impl PaintBounds {
    fn union(self, other: Self) -> Self {
        match (self, other) {
            (Self::Unknown, _) | (_, Self::Unknown) => Self::Unknown,
            (Self::Empty, b) | (b, Self::Empty) => b,
            (Self::Bounded(a), Self::Bounded(b)) => Self::Bounded(a.union(b)),
        }
    }

    fn intersect(self, other: Self) -> Self {
        match (self, other) {
            (Self::Empty, _) | (_, Self::Empty) => Self::Empty,
            (Self::Unknown, b) | (b, Self::Unknown) => b,
            // Keep even a zero-area intersection. A shape and clip separated
            // by a fraction of a pixel can both cover the same raster cell.
            (Self::Bounded(a), Self::Bounded(b)) => Self::Bounded(a.intersect(b)),
        }
    }

    fn filtered(self, filter: Filter, transform: Affine, mode: Mode) -> Self {
        if filter.can_paint_transparent_black() {
            return Self::Unknown;
        }
        let Self::Bounded(rect) = self else {
            return self;
        };
        let [a, b, c, d, ..] = transform.as_coeffs();
        let offset = |rect: Rect, dx, dy| {
            let delta = Vec2::new(a * dx + c * dy, b * dx + d * dy);
            // A renderer may quantize each offset independently.
            let moved = (rect + delta.floor()).union(rect + delta.ceil());
            if moved.is_finite() {
                Self::Bounded(moved)
            } else {
                Self::Unknown
            }
        };
        match filter {
            Filter::Offset { dx, dy } => offset(rect, dx, dy),
            Filter::ColorMatrix { .. } => self,
            Filter::Blur {
                std_deviation_x,
                std_deviation_y,
                edge_mode,
            } => self.blurred(transform, std_deviation_x, std_deviation_y, edge_mode, mode),
            Filter::DropShadow {
                dx,
                dy,
                std_deviation_x,
                std_deviation_y,
                ..
            } => {
                let shadow = offset(rect, dx, dy).blurred(
                    transform,
                    std_deviation_x,
                    std_deviation_y,
                    EdgeMode::None,
                    mode,
                );
                self.union(shadow)
            }
            Filter::Flood { .. } => Self::Unknown,
        }
    }

    fn blurred(self, transform: Affine, sx: f64, sy: f64, edge: EdgeMode, mode: Mode) -> Self {
        let Self::Bounded(rect) = self else {
            return self;
        };
        if sx == 0.0 && sy == 0.0 {
            return self;
        }
        if mode == Mode::Conservative || edge != EdgeMode::None {
            return Self::Unknown;
        }
        // The lengths of the transformed kernel's rows give the marginal
        // standard deviations even when the two axes are correlated.
        let [a, b, c, d, ..] = transform.as_coeffs();
        let x = Vec2::new(a * sx, c * sy).hypot();
        let y = Vec2::new(b * sx, d * sy).hypot();
        let expanded = rect.inflate(3.0 * x, 3.0 * y);
        if expanded.is_finite() {
            Self::Bounded(expanded)
        } else {
            Self::Unknown
        }
    }

    fn transformed(rect: Rect, transform: Affine) -> Self {
        let bounds = transform.transform_rect_bbox(rect);
        if rect.is_finite() && bounds.is_finite() {
            Self::Bounded(bounds)
        } else {
            Self::Unknown
        }
    }
}

fn group_bounds(group: &Group, content: PaintBounds, mode: Mode) -> PaintBounds {
    // Some operators modify the destination even where the source is transparent.
    if group.composite.blend.compose != Compose::SrcOver {
        return PaintBounds::Unknown;
    }
    let output = if group.backdrop_filters.is_empty() {
        match &group.filters {
            FilterEffects::Chain(chain) => chain.iter().fold(content, |bounds, filter| {
                bounds.filtered(*filter, group.filter_transform, mode)
            }),
            FilterEffects::Graph(graph) => {
                PaintBounds::transformed(graph.region, group.filter_transform)
            }
        }
    } else {
        PaintBounds::Unknown
    };
    match &group.clip {
        Some(clip) => output.intersect(clip_bounds(clip)),
        None => output,
    }
}

fn draw_bounds(draw: &Draw, mode: Mode) -> PaintBounds {
    match draw {
        Draw::Fill {
            shape,
            transform,
            composite,
            ..
        } if composite.blend.compose == Compose::SrcOver => {
            geometry_bounds(shape, *transform, None)
        }
        Draw::Stroke {
            shape,
            transform,
            stroke,
            composite,
            ..
        } if composite.blend.compose == Compose::SrcOver => {
            geometry_bounds(shape, *transform, Some(stroke))
        }
        Draw::GlyphRun(run) if run.glyphs.is_empty() => PaintBounds::Empty,
        #[cfg(feature = "glyph-bounds")]
        Draw::GlyphRun(run)
            if mode == Mode::Estimate && run.composite.blend.compose == Compose::SrcOver =>
        {
            estimate_glyphs(run)
        }
        Draw::BlurredRoundedRect(draw) if draw.composite.blend.compose == Compose::SrcOver => {
            PaintBounds::transformed(draw.rect, draw.transform).blurred(
                draw.transform,
                draw.std_dev,
                draw.std_dev,
                EdgeMode::None,
                mode,
            )
        }
        Draw::Fill { .. }
        | Draw::Stroke { .. }
        | Draw::GlyphRun(_)
        | Draw::BlurredRoundedRect(_) => PaintBounds::Unknown,
    }
}

#[cfg(feature = "glyph-bounds")]
fn estimate_glyphs(run: &super::GlyphRun) -> PaintBounds {
    use crate::GlyphStyle;
    use skrifa::{Font, GlyphId, font::NormalizedCoord};

    let (data, _) = run.font.data.clone().into_raw_parts();
    let Some(mut font) = Font::new(data, run.font.index) else {
        return PaintBounds::Unknown;
    };
    if !run.normalized_coords.is_empty() {
        font = font
            .instance_builder()
            .normalized_coords(
                run.normalized_coords
                    .iter()
                    .copied()
                    .map(NormalizedCoord::from_bits),
            )
            .build();
    }
    let metrics = font.glyph_metrics().scaled_f32(run.font_size);
    let glyph_transform = run.glyph_transform.unwrap_or(Affine::IDENTITY);
    let stroke = match &run.style {
        GlyphStyle::Fill => None,
        GlyphStyle::Stroke(stroke) => Some(stroke),
    };
    let borrowed = run.as_ref();
    let mut bounds = PaintBounds::Empty;
    for glyph in &run.glyphs {
        let Some(ink) = metrics.extents(GlyphId::new(glyph.id)) else {
            return PaintBounds::Unknown;
        };
        if ink.width == 0. && ink.height == 0. {
            continue;
        }
        // Bearings are y-up, but height extends down from the top bearing.
        let x = f64::from(ink.x_bearing);
        let y = -f64::from(ink.y_bearing);
        let rect = Rect::new(x, y, x + f64::from(ink.width), y + f64::from(ink.height))
            .inflate(run.font_embolden.x, run.font_embolden.y);
        // Embolden in glyph space and stroke in run space.
        let offset = Vec2::new(f64::from(glyph.x), f64::from(borrowed.baseline_y(glyph.y)));
        let positioned = glyph_transform.transform_rect_bbox(rect) + offset;
        bounds = bounds.union(geometry_bounds(
            &Geometry::Rect(positioned),
            run.transform,
            stroke,
        ));
    }
    if let PaintBounds::Bounded(rect) = bounds
        && run.pixel_snap.hints()
    {
        return PaintBounds::Bounded(rect.inflate(1., 1.));
    }
    bounds
}

fn clip_bounds(clip: &Clip) -> PaintBounds {
    match clip {
        Clip::Fill {
            shape, transform, ..
        } => geometry_bounds(shape, *transform, None),
        Clip::Stroke {
            shape,
            transform,
            stroke,
        } => geometry_bounds(shape, *transform, Some(stroke)),
    }
}

fn geometry_bounds(shape: &Geometry, transform: Affine, stroke: Option<&Stroke>) -> PaintBounds {
    let mut rect = match shape {
        Geometry::Rect(r) => *r,
        Geometry::RoundedRect(r) => r.rect(),
        Geometry::Path(path) => path.control_box(),
    };
    if let Some(stroke) = stroke {
        if stroke.width == 0.0 {
            return PaintBounds::Unknown;
        }
        // A square cap's corner is a diagonal away from the endpoint.
        let mut scale = if stroke.start_cap == Cap::Square || stroke.end_cap == Cap::Square {
            core::f64::consts::SQRT_2
        } else {
            1.0
        };
        if stroke.join == Join::Miter {
            scale = scale.max(stroke.miter_limit.abs());
        }
        let radius = 0.5 * stroke.width * scale;
        rect = rect.inflate(radius, radius);
    }
    PaintBounds::transformed(rect, transform)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClipRef, Composite, GroupRef, Painter};
    use kurbo::{BezPath, Line};
    use peniko::{BlendMode, Color, Mix};

    #[test]
    fn paths_and_strokes_expand_before_the_transform() {
        let mut scene = Scene::new();
        assert_eq!(scene.paint_bounds(), Ok(PaintBounds::Empty));
        let mut path = BezPath::new();
        path.move_to((0., 0.));
        path.quad_to((5., 20.), (10., 0.));
        let stroke = Stroke::new(2.).with_join(Join::Miter).with_miter_limit(4.);
        Painter::new(&mut scene)
            .stroke(&path, &stroke, Color::BLACK)
            .transform(Affine::scale_non_uniform(-2., 3.))
            .draw();
        assert_eq!(
            scene.paint_bounds(),
            Ok(PaintBounds::Bounded(Rect::new(-28., -12., 8., 72.)))
        );

        let mut translated = Scene::new();
        translated.append_transformed(&scene, Affine::translate((100., 0.)));
        Painter::new(&mut translated).fill_rect(Rect::new(2., 2., 3., 3.), Color::BLACK);
        assert_eq!(
            translated.paint_bounds(),
            Ok(PaintBounds::Bounded(Rect::new(2., -12., 108., 72.)))
        );
    }

    #[test]
    fn square_caps_extend_beyond_half_the_width() {
        let mut scene = Scene::new();
        let stroke = Stroke::new(10.)
            .with_caps(Cap::Square)
            .with_join(Join::Round);
        Painter::new(&mut scene)
            .stroke(Line::new((0., 0.), (4., 4.)), &stroke, Color::BLACK)
            .draw();
        let PaintBounds::Bounded(rect) = scene.paint_bounds().unwrap() else {
            panic!()
        };
        assert!(rect.x0 <= -7. && rect.y1 >= 11.);
    }

    #[test]
    fn isolated_clip_limits_output_even_when_input_is_unknown() {
        let mut scene = Scene::new();
        let panel = Rect::new(2., 2., 10., 10.);
        let filters = [Filter::blur(2.)];
        let group = GroupRef::new().with_backdrop_filters(&filters);
        Painter::new(&mut scene).with_group(group.clone(), |_| {});
        assert_eq!(scene.paint_bounds(), Ok(PaintBounds::Unknown));

        let mut clipped = Scene::new();
        Painter::new(&mut clipped).with_clip(ClipRef::fill(Rect::new(6., 0., 20., 20.)), |p| {
            p.with_group(group.with_clip(ClipRef::fill(panel)), |_| {});
        });
        assert_eq!(
            clipped.paint_bounds(),
            Ok(PaintBounds::Bounded(Rect::new(6., 2., 10., 10.)))
        );
    }

    #[test]
    fn a_filter_graph_bounds_its_output_in_filter_space() {
        use crate::filter::{FilterGraph, FilterInput};

        let mut scene = Scene::new();
        let graph = FilterGraph {
            region: Rect::new(1., 2., 3., 4.),
            primitives: Vec::new(),
            output: FilterInput::SourceGraphic,
        };
        Painter::new(&mut scene).with_group(
            GroupRef::new()
                .with_filter_graph(&graph)
                .with_filter_transform(Affine::scale(3.)),
            |p| p.fill_rect(Rect::new(0., 0., 20., 20.), Color::BLACK),
        );
        assert_eq!(
            scene.paint_bounds(),
            Ok(PaintBounds::Bounded(Rect::new(3., 6., 9., 12.)))
        );
    }

    fn filtered(chain: &[Filter], transform: Affine, source: Option<Rect>) -> Scene {
        let mut scene = Scene::new();
        Painter::new(&mut scene).with_group(
            GroupRef::new()
                .with_filters(chain)
                .with_filter_transform(transform),
            |p| {
                if let Some(rect) = source {
                    p.fill_rect(rect, Color::BLACK);
                }
            },
        );
        scene
    }

    #[test]
    fn filter_chain_maps_vectors_in_order_and_keeps_the_shadow_source() {
        let source = Rect::new(0., 1., 10., 11.);
        let transform = Affine::new([0., 2., -3., 0., 100., 200.]);
        let scene = filtered(
            &[
                Filter::offset(2., 1.),
                Filter::DropShadow {
                    dx: -1.,
                    dy: -2.,
                    std_deviation_x: 0.,
                    std_deviation_y: 0.,
                    color: Color::BLACK,
                },
                Filter::blur(0.),
            ],
            transform,
            Some(source),
        );
        // Offset by (-3, 4), then union with a shadow at (6, -2) relative to that result.
        assert_eq!(
            scene.paint_bounds(),
            Ok(PaintBounds::Bounded(Rect::new(-3., 3., 13., 15.)))
        );
    }

    #[test]
    fn fractional_offsets_allow_rounding_at_each_step() {
        let scene = filtered(
            &[Filter::offset(0.6, -0.6); 3],
            Affine::IDENTITY,
            Some(Rect::new(0., 0., 4., 4.)),
        );
        let PaintBounds::Bounded(rect) = scene.paint_bounds().unwrap() else {
            panic!()
        };
        assert!(rect.contains_rect(Rect::new(1.8, -3., 7., 2.2)));
    }

    #[test]
    fn filters_that_create_pixels_need_an_output_limit() {
        let mut matrix = [0.; 20];
        matrix[18] = 1.;
        let source = Rect::new(2., 4., 6., 8.);
        let scene = filtered(
            &[Filter::ColorMatrix {
                coefficients: matrix,
            }],
            Affine::IDENTITY,
            Some(source),
        );
        assert_eq!(scene.paint_bounds(), Ok(PaintBounds::Bounded(source)));
        matrix[19] = 0.5;
        for filter in [
            Filter::ColorMatrix {
                coefficients: matrix,
            },
            Filter::flood(Color::BLACK),
        ] {
            let scene = filtered(&[filter], Affine::IDENTITY, None);
            assert_eq!(scene.paint_bounds(), Ok(PaintBounds::Unknown));
            let mut clipped = Scene::new();
            Painter::new(&mut clipped).with_fill_clip(source, |p| p.replay(&scene));
            assert_eq!(clipped.paint_bounds(), Ok(PaintBounds::Bounded(source)));
        }
        assert_eq!(
            filtered(&[Filter::blur(2.)], Affine::IDENTITY, None).paint_bounds(),
            Ok(PaintBounds::Empty)
        );
        assert_eq!(
            filtered(&[Filter::blur(2.)], Affine::IDENTITY, Some(source)).paint_bounds(),
            Ok(PaintBounds::Unknown)
        );
    }

    #[test]
    fn estimates_keep_blur_and_shadow_spread_out_of_culling_bounds() {
        let source = Rect::new(0., 0., 10., 10.);
        let transform = Affine::new([0., 2., -3., 0., 100., 200.]);
        let scene = filtered(
            &[
                Filter::blur_xy(1., 2.),
                Filter::DropShadow {
                    dx: 5.,
                    dy: 4.,
                    std_deviation_x: 1.,
                    std_deviation_y: 0.,
                    color: Color::BLACK,
                },
            ],
            transform,
            Some(source),
        );
        assert_eq!(scene.paint_bounds(), Ok(PaintBounds::Unknown));
        // Blur grows the source by (18, 6). Shadow moves by (-12, 10)
        // and grows by (0, 6) before union with the source.
        assert_eq!(
            scene.estimate_paint_bounds(),
            Ok(PaintBoundsEstimate::Estimated(Rect::new(
                -30., -6., 28., 32.
            )))
        );
    }

    #[test]
    fn estimates_respect_kernel_orientation_and_output_limits() {
        let source = Rect::new(0., 0., 10., 10.);
        let transform = Affine::new([3., 0., 4., 1., 0., 0.]);
        let scene = filtered(&[Filter::blur(1.)], transform, Some(source));
        assert_eq!(
            scene.estimate_paint_bounds(),
            Ok(PaintBoundsEstimate::Estimated(Rect::new(
                -15., -3., 25., 13.
            )))
        );
        for filter in [
            Filter::flood(Color::BLACK),
            Filter::Blur {
                std_deviation_x: 1.,
                std_deviation_y: 2.,
                edge_mode: EdgeMode::Wrap,
            },
        ] {
            let scene = filtered(&[filter], transform, Some(source));
            assert_eq!(
                scene.estimate_paint_bounds(),
                Ok(PaintBoundsEstimate::Unknown)
            );
        }
    }

    #[test]
    fn missing_glyph_metrics_need_an_output_limit() {
        use super::super::{Glyph, GlyphRun};
        use peniko::{Blob, FontData};

        let mut scene = Scene::new();
        let mut run = GlyphRun::new(FontData::new(Blob::from(Vec::new()), 0));
        run.glyphs.push(Glyph {
            id: 1,
            x: 0.,
            y: 0.,
        });
        scene.draw(Draw::GlyphRun(run));
        assert_eq!(
            scene.estimate_paint_bounds(),
            Ok(PaintBoundsEstimate::Unknown)
        );
        let clip = Rect::new(1., 2., 3., 4.);
        let mut clipped = Scene::new();
        Painter::new(&mut clipped).with_fill_clip(clip, |p| p.replay(&scene));
        assert_eq!(
            clipped.estimate_paint_bounds(),
            Ok(PaintBoundsEstimate::Estimated(clip))
        );
        assert_eq!(clipped.paint_bounds(), Ok(PaintBounds::Bounded(clip)));
    }

    #[test]
    fn destination_changes_and_invalid_scopes_are_not_empty() {
        let mut scene = Scene::new();
        let group = GroupRef::new().with_composite(Composite::new(
            BlendMode::new(Mix::Normal, Compose::Clear),
            1.,
        ));
        Painter::new(&mut scene).with_group(group, |_| {});
        assert_eq!(scene.paint_bounds(), Ok(PaintBounds::Unknown));
        scene.pop_clip();
        assert!(scene.paint_bounds().is_err());
    }
}
