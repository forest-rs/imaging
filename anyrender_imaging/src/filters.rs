// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Preserve graph connections and clipping in foreground filters.

use anyrender::filters::{self as ar, FilterEffect};
use imaging::filter::{
    ColorMatrix, CompositeOperator, FilterColorSpace, FilterEffects, FilterGraph, FilterId,
    FilterInput, FilterPrimitive, FilterPrimitiveKind as Kind, MorphologyOperator,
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
                _ => return Err(Error::UnsupportedFilter { index }),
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
