// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Preserve graph connections and clipping in foreground filters.

use anyrender::filters::{self as ar, FilterEffect};
use imaging::filter::{
    ColorChannel, ColorMatrix, CompositeOperator, EdgeMode, FilterColorSpace, FilterEffects,
    FilterGraph, FilterId, FilterInput, FilterPrimitive, FilterPrimitiveKind as Kind, LightSource,
    MorphologyOperator, TransferFunction, TurbulenceKind,
};
use imaging::kurbo::Vec2;

use crate::{Error, SceneBuilder};

impl SceneBuilder {
    pub(super) fn filters(&mut self, filter: &anyrender::Filter) -> Result<FilterEffects, Error> {
        let Some(first) = filter.nodes().first() else {
            return Ok(FilterEffects::default());
        };
        let mut primitives = Vec::with_capacity(filter.nodes().len());
        for (index, node) in filter.nodes().iter().enumerate() {
            // Imaging has one input region per graph. A primitive subregion
            // clips its result and cannot emulate a different input region.
            if node.region != first.region {
                return Err(Error::UnsupportedFilter { index });
            }
            let primary = || input(node.inputs.primary.as_ref(), index);
            let secondary = || input(node.inputs.secondary.as_ref(), index);
            let kind = match &node.effect {
                FilterEffect::Flood(color) => Kind::Flood { color: *color },
                FilterEffect::GaussianBlur(b) if b.edge_mode == ar::EdgeMode::None => {
                    Kind::GaussianBlur {
                        input: primary()?,
                        std_deviation: Vec2::new(
                            b.std_deviation_x.into(),
                            b.std_deviation_y.into(),
                        ),
                    }
                }
                FilterEffect::DropShadow(s) if s.edge_mode == ar::EdgeMode::None => {
                    Kind::DropShadow {
                        input: primary()?,
                        offset: Vec2::new(s.dx.into(), s.dy.into()),
                        std_deviation: Vec2::new(
                            s.std_deviation_x.into(),
                            s.std_deviation_y.into(),
                        ),
                        color: s.color,
                    }
                }
                FilterEffect::ColorMatrix(matrix) => Kind::ColorMatrix {
                    input: primary()?,
                    matrix: ColorMatrix::Matrix(matrix.0.map(f64::from)),
                },
                FilterEffect::ComponentTransfer(t) => Kind::ComponentTransfer {
                    input: primary()?,
                    functions: [
                        &t.red_function,
                        &t.green_function,
                        &t.blue_function,
                        &t.alpha_function,
                    ]
                    .map(transfer),
                },
                FilterEffect::ConvolveMatrix(c) => convolution(c, primary()?, index)?,
                FilterEffect::DisplacementMap(d) => Kind::DisplacementMap {
                    input: primary()?,
                    displacement: secondary()?,
                    scale: d.scale.into(),
                    x_channel: channel(d.x_channel),
                    y_channel: channel(d.y_channel),
                },
                FilterEffect::Turbulence(t) => Kind::Turbulence {
                    base_frequency: Vec2::new(t.base_frequency_x.into(), t.base_frequency_y.into()),
                    num_octaves: t.num_octaves,
                    seed: seed(t.seed).ok_or(Error::UnsupportedFilter { index })?,
                    stitch_tiles: t.stitch_tiles,
                    kind: match t.turbulence_type {
                        ar::turbulence::TurbulenceType::FractalNoise => {
                            TurbulenceKind::FractalNoise
                        }
                        ar::turbulence::TurbulenceType::Turbulence => TurbulenceKind::Turbulence,
                    },
                },
                // AnyRender's SVG adapter uses 1 for the default lighting kernel.
                FilterEffect::DiffuseLighting(l) if l.kernel_unit_length == 1.0 => {
                    Kind::DiffuseLighting {
                        input: primary()?,
                        surface_scale: l.surface_scale.into(),
                        diffuse_constant: l.diffuse_constant.into(),
                        lighting_color: l.lighting_color,
                        light: light(&l.light_source),
                    }
                }
                FilterEffect::SpecularLighting(l) if l.kernel_unit_length == 1.0 => {
                    Kind::SpecularLighting {
                        input: primary()?,
                        surface_scale: l.surface_scale.into(),
                        specular_constant: l.specular_constant.into(),
                        specular_exponent: l.specular_exponent.into(),
                        lighting_color: l.lighting_color,
                        light: light(&l.light_source),
                    }
                }
                FilterEffect::Offset(offset) => Kind::Offset {
                    input: primary()?,
                    offset: *offset,
                },
                FilterEffect::Blend(blend) => Kind::Blend {
                    source: primary()?,
                    backdrop: secondary()?,
                    mode: *blend,
                },
                FilterEffect::Composite(operator) => Kind::Composite {
                    source: primary()?,
                    backdrop: secondary()?,
                    operator: composite(operator),
                },
                FilterEffect::Morphology(m) => Kind::Morphology {
                    input: primary()?,
                    operator: match m.operator {
                        ar::morphology::MorphologyOperator::Erode => MorphologyOperator::Erode,
                        ar::morphology::MorphologyOperator::Dilate => MorphologyOperator::Dilate,
                    },
                    radius: Vec2::new(m.radius_x.into(), m.radius_y.into()),
                },
                FilterEffect::Image(image) => Kind::Image {
                    scene: Box::new(self.nested(&image.scene)?),
                },
                FilterEffect::Tile => Kind::Tile { input: primary()? },
                FilterEffect::GaussianBlur(_)
                | FilterEffect::DropShadow(_)
                | FilterEffect::DiffuseLighting(_)
                | FilterEffect::SpecularLighting(_) => {
                    return Err(Error::UnsupportedFilter { index });
                }
            };
            let color_space = match node.color_space {
                ar::FilterColorSpace::Srgb => FilterColorSpace::Srgb,
                ar::FilterColorSpace::LinearRgb => FilterColorSpace::LinearRgb,
            };
            primitives.push(FilterPrimitive {
                subregion: Some(node.subregion),
                color_space,
                kind,
            });
        }
        Ok(FilterEffects::Graph(Box::new(FilterGraph {
            region: first.region,
            primitives,
            output: FilterInput::Result(FilterId(usize::from(filter.output().0))),
        })))
    }
}

fn input(input: Option<&ar::FilterInput>, index: usize) -> Result<FilterInput, Error> {
    Ok(match input {
        None if index == 0 => FilterInput::SourceGraphic,
        None => FilterInput::Result(FilterId(index - 1)),
        Some(ar::FilterInput::Result(id)) => FilterInput::Result(FilterId(usize::from(id.0))),
        Some(ar::FilterInput::Source(ar::FilterSource::SourceGraphic)) => {
            FilterInput::SourceGraphic
        }
        Some(ar::FilterInput::Source(ar::FilterSource::SourceAlpha)) => FilterInput::SourceAlpha,
        Some(ar::FilterInput::Source(_)) => return Err(Error::UnsupportedFilter { index }),
    })
}

fn convolution(
    c: &ar::convolution::ConvolutionKernel,
    input: FilterInput,
    index: usize,
) -> Result<Kind, Error> {
    let edge_mode = match c.edge_mode {
        ar::EdgeMode::None => EdgeMode::None,
        ar::EdgeMode::Duplicate => EdgeMode::Duplicate,
        ar::EdgeMode::Wrap => EdgeMode::Wrap,
        ar::EdgeMode::Mirror => return Err(Error::UnsupportedFilter { index }),
    };
    let kernel: Vec<_> = c.values.iter().copied().map(f64::from).collect();
    // A zero divisor requests the kernel sum, with a fallback for zero-sum kernels.
    let divisor = if c.divisor == 0.0 {
        kernel.iter().sum()
    } else {
        f64::from(c.divisor)
    };
    Ok(Kind::ConvolveMatrix {
        input,
        order: [c.columns, c.rows],
        target: [c.target_x, c.target_y],
        kernel,
        divisor: if divisor == 0.0 { 1.0 } else { divisor },
        bias: c.bias.into(),
        edge_mode,
        preserve_alpha: c.preserve_alpha,
    })
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "SVG truncates seeds toward zero, after checking the representable range"
)]
fn seed(value: f32) -> Option<i32> {
    (f64::from(i32::MIN)..=f64::from(i32::MAX))
        .contains(&f64::from(value))
        .then_some(value as i32)
}

fn transfer(function: &ar::component_transfer::TransferFunction) -> TransferFunction {
    use ar::component_transfer::TransferFunction as T;
    match function {
        T::Identity => TransferFunction::Identity,
        T::Table(values) => {
            TransferFunction::Table(values.iter().copied().map(f64::from).collect())
        }
        T::Discrete(values) => {
            TransferFunction::Discrete(values.iter().copied().map(f64::from).collect())
        }
        T::Linear(l) => TransferFunction::Linear {
            slope: l.slope.into(),
            intercept: l.intercept.into(),
        },
        T::Gamma(g) => TransferFunction::Gamma {
            amplitude: g.amplitude.into(),
            exponent: g.exponent.into(),
            offset: g.offset.into(),
        },
    }
}

fn channel(channel: ar::displacement::ColorChannel) -> ColorChannel {
    use ar::displacement::ColorChannel as C;
    match channel {
        C::Red => ColorChannel::Red,
        C::Green => ColorChannel::Green,
        C::Blue => ColorChannel::Blue,
        C::Alpha => ColorChannel::Alpha,
    }
}

fn light(source: &ar::lighting::LightSource) -> LightSource {
    use ar::lighting::LightSource as L;
    match source {
        L::Distant(l) => LightSource::Distant {
            azimuth: l.azimuth.into(),
            elevation: l.elevation.into(),
        },
        L::Point(l) => LightSource::Point {
            position: [l.x, l.y, l.z].map(f64::from),
        },
        L::Spot(l) => LightSource::Spot {
            position: [l.x, l.y, l.z].map(f64::from),
            points_at: [l.points_at_x, l.points_at_y, l.points_at_z].map(f64::from),
            specular_exponent: l.specular_exponent.into(),
            limiting_cone_angle: l.limiting_cone_angle.map(f64::from),
        },
    }
}

fn composite(operator: &ar::composite::CompositeOperator) -> CompositeOperator {
    use ar::composite::CompositeOperator as Op;
    match operator {
        Op::Over => CompositeOperator::Over,
        Op::In => CompositeOperator::In,
        Op::Out => CompositeOperator::Out,
        Op::Atop => CompositeOperator::Atop,
        Op::Xor => CompositeOperator::Xor,
        Op::Lighter => CompositeOperator::Lighter,
        Op::Arithmetic(c) => CompositeOperator::Arithmetic {
            k1: c.k1.into(),
            k2: c.k2.into(),
            k3: c.k3.into(),
            k4: c.k4.into(),
        },
    }
}
