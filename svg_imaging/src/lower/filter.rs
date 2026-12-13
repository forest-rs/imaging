// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Lower normalized SVG filter definitions into shared imaging graphs.

use imaging::{
    Painter,
    filter::{
        ColorChannel, ColorMatrix, CompositeOperator, EdgeMode, FilterColorSpace, FilterGraph,
        FilterId, FilterInput, FilterPrimitive, FilterPrimitiveKind, LightSource,
        MorphologyOperator, TransferFunction, TurbulenceKind,
    },
    record::Scene,
};
use kurbo::{Affine, Rect, Vec2};
use peniko::Mix;
use usvg::filtra_types::{self as svg_filter, Input, Primitive};

use super::lower_root;

pub(super) fn lower_graphs(group: &usvg::Group) -> Option<Vec<FilterGraph>> {
    group
        .filters()
        .iter()
        .map(|filter| lower_graph(filter))
        .collect()
}

fn lower_graph(filter: &usvg::filter::Filter) -> Option<FilterGraph> {
    let region = convert_rect(filter.region);
    let primitives = filter
        .nodes()
        .iter()
        .zip(filter.subregions())
        .map(|(node, subregion)| {
            let subregion = convert_rect(subregion);
            Some(FilterPrimitive {
                region: None,
                subregion: Some(subregion.intersect(region)),
                color_space: match node.color_interpolation {
                    svg_filter::ColorInterpolation::Srgb | svg_filter::ColorInterpolation::Auto => {
                        FilterColorSpace::Srgb
                    }
                    svg_filter::ColorInterpolation::LinearRgb => FilterColorSpace::LinearRgb,
                },
                kind: lower_kind(node, subregion.origin().to_vec2())?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let output = primitives
        .len()
        .checked_sub(1)
        .map_or(FilterInput::SourceGraphic, |index| {
            FilterInput::Result(FilterId(index))
        });
    let graph = FilterGraph {
        region,
        primitives,
        output,
    };
    graph.validate().ok()?;
    Some(graph)
}

fn filter_input(input: Input) -> FilterInput {
    match input {
        Input::SourceGraphic => FilterInput::SourceGraphic,
        Input::SourceAlpha => FilterInput::SourceAlpha,
        Input::Result(index) => FilterInput::Result(FilterId(index)),
    }
}

fn lower_kind(node: &svg_filter::Node<usvg::Group>, origin: Vec2) -> Option<FilterPrimitiveKind> {
    let input = |index| node.inputs.get(index).copied().map(filter_input);
    Some(match &node.primitive {
        Primitive::Blend(fe) if !fe.no_composite => FilterPrimitiveKind::Blend {
            source: input(0)?,
            backdrop: input(1)?,
            mode: blend_mode(fe.mode),
        },
        Primitive::ColorMatrix(fe) => FilterPrimitiveKind::ColorMatrix {
            input: input(0)?,
            matrix: match *fe {
                svg_filter::ColorMatrix::Matrix(values) => {
                    ColorMatrix::Matrix(values.map(f64::from))
                }
                svg_filter::ColorMatrix::Saturate(amount) => {
                    ColorMatrix::Saturate(f64::from(amount))
                }
                svg_filter::ColorMatrix::HueRotate(degrees) => {
                    ColorMatrix::HueRotate(f64::from(degrees))
                }
                svg_filter::ColorMatrix::LuminanceToAlpha => ColorMatrix::LuminanceToAlpha,
            },
        },
        Primitive::ComponentTransfer(fe) => FilterPrimitiveKind::ComponentTransfer {
            input: input(0)?,
            functions: [&fe.red, &fe.green, &fe.blue, &fe.alpha].map(transfer_function),
        },
        Primitive::Composite(fe) => FilterPrimitiveKind::Composite {
            source: input(0)?,
            backdrop: input(1)?,
            operator: composite_operator(fe.operator),
        },
        Primitive::ConvolveMatrix(fe) if fe.kernel_unit_length.is_none() => {
            let target = |value: Option<i32>, order| {
                value.map_or(Some(order / 2), |value| u32::try_from(value).ok())
            };
            let kernel: Vec<_> = fe.kernel.iter().copied().map(f64::from).collect();
            let divisor = fe
                .divisor
                .filter(|divisor| *divisor != 0.0 && divisor.is_finite())
                .map_or_else(|| kernel.iter().sum(), f64::from);
            FilterPrimitiveKind::ConvolveMatrix {
                input: input(0)?,
                order: [fe.order_x, fe.order_y],
                target: [
                    target(fe.target_x, fe.order_x)?,
                    target(fe.target_y, fe.order_y)?,
                ],
                kernel,
                divisor: if divisor == 0.0 { 1.0 } else { divisor },
                bias: f64::from(fe.bias),
                edge_mode: edge_mode(fe.edge_mode)?,
                preserve_alpha: fe.preserve_alpha,
            }
        }
        Primitive::DiffuseLighting(fe) if fe.kernel_unit_length.is_none() => {
            FilterPrimitiveKind::DiffuseLighting {
                input: input(0)?,
                surface_scale: f64::from(fe.surface_scale),
                diffuse_constant: f64::from(fe.diffuse_constant),
                lighting_color: convert_color(fe.lighting_color, 1.0),
                light: light_source(fe.light_source),
            }
        }
        Primitive::DisplacementMap(fe) => FilterPrimitiveKind::DisplacementMap {
            input: input(0)?,
            displacement: input(1)?,
            scale: f64::from(fe.scale),
            x_channel: color_channel(fe.x_channel),
            y_channel: color_channel(fe.y_channel),
        },
        Primitive::DropShadow(fe) => FilterPrimitiveKind::DropShadow {
            input: input(0)?,
            offset: vector(fe.dx, fe.dy),
            std_deviation: vector(fe.std_dev_x, fe.std_dev_y),
            color: convert_color(fe.color, fe.opacity),
        },
        Primitive::Flood(fe) => FilterPrimitiveKind::Flood {
            color: convert_color(fe.color, fe.opacity),
        },
        Primitive::GaussianBlur(fe) if fe.edge_mode == svg_filter::EdgeMode::None => {
            FilterPrimitiveKind::GaussianBlur {
                input: input(0)?,
                std_deviation: vector(fe.std_dev_x, fe.std_dev_y),
            }
        }
        Primitive::Image(root) => FilterPrimitiveKind::Image {
            scene: lower_image(root, origin)?,
        },
        Primitive::Merge(_) => FilterPrimitiveKind::Merge {
            inputs: node.inputs.iter().copied().map(filter_input).collect(),
        },
        Primitive::Morphology(fe) => FilterPrimitiveKind::Morphology {
            input: input(0)?,
            operator: match fe.operator {
                svg_filter::MorphologyOperator::Erode => MorphologyOperator::Erode,
                svg_filter::MorphologyOperator::Dilate => MorphologyOperator::Dilate,
            },
            radius: vector(fe.radius_x, fe.radius_y),
        },
        Primitive::Offset(fe) => FilterPrimitiveKind::Offset {
            input: input(0)?,
            offset: vector(fe.dx, fe.dy),
        },
        Primitive::SpecularLighting(fe) if fe.kernel_unit_length.is_none() => {
            FilterPrimitiveKind::SpecularLighting {
                input: input(0)?,
                surface_scale: f64::from(fe.surface_scale),
                specular_constant: f64::from(fe.specular_constant),
                specular_exponent: f64::from(fe.specular_exponent),
                lighting_color: convert_color(fe.lighting_color, 1.0),
                light: light_source(fe.light_source),
            }
        }
        Primitive::Tile(_) => FilterPrimitiveKind::Tile { input: input(0)? },
        Primitive::Turbulence(fe) => FilterPrimitiveKind::Turbulence {
            base_frequency: vector(fe.base_frequency_x, fe.base_frequency_y),
            num_octaves: u32::try_from(fe.num_octaves).ok()?,
            seed: turbulence_seed(fe.seed),
            stitch_tiles: fe.stitch_tiles,
            kind: match fe.kind {
                svg_filter::TurbulenceType::FractalNoise => TurbulenceKind::FractalNoise,
                svg_filter::TurbulenceType::Turbulence => TurbulenceKind::Turbulence,
            },
        },
        Primitive::Blend(_)
        | Primitive::ConvolveMatrix(_)
        | Primitive::DiffuseLighting(_)
        | Primitive::GaussianBlur(_)
        | Primitive::SpecularLighting(_) => return None,
    })
}

fn lower_image(root: &usvg::Group, position: Vec2) -> Option<Box<Scene>> {
    // The parser places the image at the origin of its primitive subregion.
    let plan = lower_root(root, Affine::translate(position));
    if !plan.report.is_fully_supported() {
        return None;
    }
    let mut scene = Scene::new();
    crate::emit::emit_plan(&plan, &mut Painter::new(&mut scene));
    Some(Box::new(scene))
}

fn convert_color(color: svg_filter::Color, opacity: f32) -> peniko::Color {
    let color = color.with_opacity(opacity);
    peniko::Color::new([color.r, color.g, color.b, color.a])
}

fn convert_rect(rect: svg_filter::Rect) -> Rect {
    let x = f64::from(rect.x);
    let y = f64::from(rect.y);
    Rect::new(x, y, x + f64::from(rect.width), y + f64::from(rect.height))
}

fn edge_mode(mode: svg_filter::EdgeMode) -> Option<EdgeMode> {
    Some(match mode {
        svg_filter::EdgeMode::None => EdgeMode::None,
        svg_filter::EdgeMode::Duplicate => EdgeMode::Duplicate,
        svg_filter::EdgeMode::Wrap => EdgeMode::Wrap,
        svg_filter::EdgeMode::Mirror => return None,
    })
}

fn blend_mode(mode: svg_filter::BlendMode) -> Mix {
    match mode {
        svg_filter::BlendMode::Normal => Mix::Normal,
        svg_filter::BlendMode::Multiply => Mix::Multiply,
        svg_filter::BlendMode::Screen => Mix::Screen,
        svg_filter::BlendMode::Overlay => Mix::Overlay,
        svg_filter::BlendMode::Darken => Mix::Darken,
        svg_filter::BlendMode::Lighten => Mix::Lighten,
        svg_filter::BlendMode::ColorDodge => Mix::ColorDodge,
        svg_filter::BlendMode::ColorBurn => Mix::ColorBurn,
        svg_filter::BlendMode::HardLight => Mix::HardLight,
        svg_filter::BlendMode::SoftLight => Mix::SoftLight,
        svg_filter::BlendMode::Difference => Mix::Difference,
        svg_filter::BlendMode::Exclusion => Mix::Exclusion,
        svg_filter::BlendMode::Hue => Mix::Hue,
        svg_filter::BlendMode::Saturation => Mix::Saturation,
        svg_filter::BlendMode::Color => Mix::Color,
        svg_filter::BlendMode::Luminosity => Mix::Luminosity,
    }
}

fn composite_operator(operator: svg_filter::CompositeOperator) -> CompositeOperator {
    match operator {
        svg_filter::CompositeOperator::Over => CompositeOperator::Over,
        svg_filter::CompositeOperator::In => CompositeOperator::In,
        svg_filter::CompositeOperator::Out => CompositeOperator::Out,
        svg_filter::CompositeOperator::Atop => CompositeOperator::Atop,
        svg_filter::CompositeOperator::Xor => CompositeOperator::Xor,
        svg_filter::CompositeOperator::Lighter => CompositeOperator::Lighter,
        svg_filter::CompositeOperator::Arithmetic { k1, k2, k3, k4 } => {
            CompositeOperator::Arithmetic {
                k1: f64::from(k1),
                k2: f64::from(k2),
                k3: f64::from(k3),
                k4: f64::from(k4),
            }
        }
    }
}

fn transfer_function(function: &svg_filter::TransferFunction) -> TransferFunction {
    match function {
        svg_filter::TransferFunction::Identity => TransferFunction::Identity,
        svg_filter::TransferFunction::Table(values) => {
            TransferFunction::Table(values.iter().copied().map(f64::from).collect())
        }
        svg_filter::TransferFunction::Discrete(values) => {
            TransferFunction::Discrete(values.iter().copied().map(f64::from).collect())
        }
        svg_filter::TransferFunction::Linear { slope, intercept } => TransferFunction::Linear {
            slope: f64::from(*slope),
            intercept: f64::from(*intercept),
        },
        svg_filter::TransferFunction::Gamma {
            amplitude,
            exponent,
            offset,
        } => TransferFunction::Gamma {
            amplitude: f64::from(*amplitude),
            exponent: f64::from(*exponent),
            offset: f64::from(*offset),
        },
    }
}

fn color_channel(channel: svg_filter::ColorChannel) -> ColorChannel {
    match channel {
        svg_filter::ColorChannel::R => ColorChannel::Red,
        svg_filter::ColorChannel::G => ColorChannel::Green,
        svg_filter::ColorChannel::B => ColorChannel::Blue,
        svg_filter::ColorChannel::A => ColorChannel::Alpha,
    }
}

fn light_source(light: svg_filter::LightSource) -> LightSource {
    match light {
        svg_filter::LightSource::Distant(light) => LightSource::Distant {
            azimuth: f64::from(light.azimuth),
            elevation: f64::from(light.elevation),
        },
        svg_filter::LightSource::Point(light) => LightSource::Point {
            position: [light.x, light.y, light.z].map(f64::from),
        },
        svg_filter::LightSource::Spot(light) => LightSource::Spot {
            position: [light.x, light.y, light.z].map(f64::from),
            points_at: [light.points_at_x, light.points_at_y, light.points_at_z].map(f64::from),
            specular_exponent: f64::from(light.specular_exponent),
            limiting_cone_angle: light.limiting_cone_angle.map(f64::from),
        },
    }
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "SVG truncates the noise seed towards zero"
)]
fn turbulence_seed(seed: f32) -> i32 {
    seed as i32
}

fn vector(x: f32, y: f32) -> Vec2 {
    Vec2::new(f64::from(x), f64::from(y))
}
