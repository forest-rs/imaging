// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use alloc::vec;
use core::cell::Cell;
use filtra::types as ft;
use imaging::filter::{
    ColorChannel, ColorMatrix, CompositeOperator, EdgeMode, FilterColorSpace, FilterGraph,
    FilterId, FilterInput, FilterPrimitiveKind, LightSource, MorphologyOperator, TransferFunction,
    TurbulenceKind,
};
use imaging::record::Scene;
use kurbo::Rect;
use peniko::{Color, Mix};

use crate::geometry::f64_to_f32;

pub(super) fn graph(graph: &FilterGraph) -> Option<ft::Filter<&Scene>> {
    graph.validate().ok()?;
    let overflow = Cell::new(false);
    let f = |value: f64| {
        if value.abs() <= f64::from(f32::MAX) {
            f64_to_f32(value)
        } else {
            overflow.set(true);
            0.0
        }
    };
    let region = rect(graph.region, &f);
    let mut filter = ft::Filter::new(region);
    let mut used = vec![false; graph.primitives.len()];
    let mut mapped = vec![None; graph.primitives.len()];
    if let FilterInput::Result(FilterId(index)) = graph.output {
        used[index] = true;
    }
    for (index, node) in graph.primitives.iter().enumerate().rev() {
        if used[index] {
            for input in node.kind.inputs() {
                if let FilterInput::Result(FilterId(input)) = input {
                    used[input] = true;
                }
            }
        }
    }
    for (index, node) in graph.primitives.iter().enumerate() {
        if !used[index] {
            continue;
        }
        let local = node
            .working_region
            .unwrap_or(graph.region)
            .intersect(graph.region);
        let source_bounds = |input| match input {
            FilterInput::Result(FilterId(index)) => mapped[index].and_then(|(_, bounds)| bounds),
            FilterInput::SourceGraphic | FilterInput::SourceAlpha => Some(graph.region),
        };
        let input_bounds = |input| source_bounds(input).map(|bounds: Rect| bounds.intersect(local));
        let natural_bounds = || match &node.kind {
            FilterPrimitiveKind::Offset { input, offset } => {
                input_bounds(*input).map(|bounds: Rect| bounds + *offset)
            }
            FilterPrimitiveKind::ColorMatrix { input, matrix } => match matrix {
                ColorMatrix::Matrix(values) if values[19] > 0.0 => Some(graph.region),
                _ => input_bounds(*input),
            },
            FilterPrimitiveKind::Flood { .. }
            | FilterPrimitiveKind::Tile { .. }
            | FilterPrimitiveKind::Turbulence { .. } => Some(graph.region),
            _ => None,
        };
        let bounds = node
            .output_region
            .or_else(natural_bounds)
            .map(|bounds| bounds.intersect(local));
        let output = bounds.unwrap_or(local);
        let mut converted = ft::Node::new(
            primitive(&node.kind, &f)?,
            node.kind.inputs().map(|input| {
                let id = convert_input(input, &mapped);
                let bounds = source_bounds(input).unwrap_or(graph.region);
                let clipped = bounds.intersect(local);
                if clipped == bounds {
                    id
                } else {
                    // Filtra has one graph region. Apply narrower input clips before sampling.
                    crop_or_pad(&mut filter, id, rect(clipped, &f))
                }
            }),
        );
        let kernel_bounds = match node.kind {
            FilterPrimitiveKind::Tile { input } => {
                // Tile observes the input dimensions. A conservative bound changes its period.
                input_bounds(input)?;
                output
            }
            FilterPrimitiveKind::ConvolveMatrix {
                input, edge_mode, ..
            } => {
                // Filtra samples edges at the destination boundary. Convolve over the
                // source domain before cropping. With transparent edges, the source
                // can also be padded to include output beyond its bounds.
                let input = input_bounds(input)?;
                if input.intersect(output) == output {
                    input
                } else if edge_mode == EdgeMode::None {
                    let padded = input.union(output);
                    converted.inputs[0] =
                        crop_or_pad(&mut filter, converted.inputs[0], rect(padded, &f));
                    padded
                } else {
                    return None;
                }
            }
            _ => output,
        };
        converted.subregion = rect(kernel_bounds, &f).into();
        converted.color_interpolation = match node.color_space {
            FilterColorSpace::Srgb => ft::ColorInterpolation::Srgb,
            FilterColorSpace::LinearRgb => ft::ColorInterpolation::LinearRgb,
        };
        let mut output_id = filter.push(converted);
        if kernel_bounds != output {
            output_id = crop_or_pad(&mut filter, output_id, rect(output, &f));
        }
        mapped[index] = Some((output_id, bounds));
    }
    if !matches!(graph.output, FilterInput::Result(_)) {
        let mut node = ft::Node::new(
            ft::Primitive::Offset(ft::Offset { dx: 0.0, dy: 0.0 }),
            [convert_input(graph.output, &mapped)],
        );
        node.color_interpolation = ft::ColorInterpolation::Srgb;
        filter.push(node);
    }
    (!overflow.get()).then_some(filter)
}

fn crop_or_pad(filter: &mut ft::Filter<&Scene>, input: ft::Input, bounds: ft::Rect) -> ft::Input {
    let mut node = ft::Node::new(
        ft::Primitive::Offset(ft::Offset { dx: 0.0, dy: 0.0 }),
        [input],
    );
    node.subregion = bounds.into();
    filter.push(node)
}

fn convert_input(input: FilterInput, mapped: &[Option<(ft::Input, Option<Rect>)>]) -> ft::Input {
    match input {
        FilterInput::SourceGraphic => ft::Input::SourceGraphic,
        FilterInput::SourceAlpha => ft::Input::SourceAlpha,
        FilterInput::Result(FilterId(index)) => mapped[index].expect("validated dependency").0,
    }
}

fn rect(rect: Rect, f: &impl Fn(f64) -> f32) -> ft::Rect {
    ft::Rect::from_ltrb(f(rect.x0), f(rect.y0), f(rect.x1), f(rect.y1))
}

fn color(value: Color) -> ft::Color {
    let [r, g, b, a] = value.components;
    ft::Color::new(r, g, b, a)
}

fn primitive<'a>(
    kind: &'a FilterPrimitiveKind,
    f: &impl Fn(f64) -> f32,
) -> Option<ft::Primitive<&'a Scene>> {
    Some(match kind {
        FilterPrimitiveKind::Blend {
            mode, composite, ..
        } => ft::Primitive::Blend(ft::Blend {
            mode: blend(*mode),
            no_composite: !composite,
        }),
        FilterPrimitiveKind::ColorMatrix { matrix, .. } => {
            ft::Primitive::ColorMatrix(match matrix {
                ColorMatrix::Matrix(values) => ft::ColorMatrix::Matrix(values.map(f)),
                ColorMatrix::Saturate(value) => ft::ColorMatrix::Saturate(f(*value)),
                ColorMatrix::HueRotate(value) => ft::ColorMatrix::HueRotate(f(*value)),
                ColorMatrix::LuminanceToAlpha => ft::ColorMatrix::LuminanceToAlpha,
            })
        }
        FilterPrimitiveKind::ComponentTransfer {
            functions: [r, g, b, a],
            ..
        } => ft::Primitive::ComponentTransfer(ft::ComponentTransfer {
            red: transfer(r, f),
            green: transfer(g, f),
            blue: transfer(b, f),
            alpha: transfer(a, f),
        }),
        FilterPrimitiveKind::Composite { operator, .. } => {
            ft::Primitive::Composite(ft::Composite {
                operator: composite(*operator, f),
            })
        }
        FilterPrimitiveKind::ConvolveMatrix {
            order: [order_x, order_y],
            target: [target_x, target_y],
            kernel,
            divisor,
            bias,
            edge_mode,
            preserve_alpha,
            ..
        } => ft::Primitive::ConvolveMatrix(ft::ConvolveMatrix {
            order_x: *order_x,
            order_y: *order_y,
            kernel: kernel.iter().copied().map(f).collect(),
            divisor: Some(f(*divisor)),
            bias: f(*bias),
            target_x: Some(i32::try_from(*target_x).ok()?),
            target_y: Some(i32::try_from(*target_y).ok()?),
            edge_mode: edge(*edge_mode),
            kernel_unit_length: None,
            preserve_alpha: *preserve_alpha,
        }),
        FilterPrimitiveKind::DiffuseLighting {
            surface_scale,
            diffuse_constant,
            lighting_color,
            light,
            ..
        } => ft::Primitive::DiffuseLighting(ft::DiffuseLighting {
            surface_scale: f(*surface_scale),
            diffuse_constant: f(*diffuse_constant),
            kernel_unit_length: None,
            lighting_color: color(*lighting_color),
            light_source: light_source(*light, f),
        }),
        FilterPrimitiveKind::DisplacementMap {
            scale,
            x_channel,
            y_channel,
            ..
        } => ft::Primitive::DisplacementMap(ft::DisplacementMap {
            scale: f(*scale),
            x_channel: channel(*x_channel),
            y_channel: channel(*y_channel),
        }),
        FilterPrimitiveKind::DropShadow {
            offset,
            std_deviation,
            color: value,
            ..
        } => ft::Primitive::DropShadow(ft::DropShadow {
            dx: f(offset.x),
            dy: f(offset.y),
            std_dev_x: f(std_deviation.x),
            std_dev_y: f(std_deviation.y),
            color: color(*value),
            opacity: 1.0,
        }),
        FilterPrimitiveKind::Flood { color: value } => ft::Primitive::Flood(ft::Flood {
            color: color(*value),
            opacity: 1.0,
        }),
        FilterPrimitiveKind::GaussianBlur {
            std_deviation,
            edge_mode,
            ..
        } => {
            // Filtra 0.1 accepts edge_mode but drops it when planning a blur.
            if *edge_mode != EdgeMode::None {
                return None;
            }
            ft::Primitive::GaussianBlur(ft::GaussianBlur {
                std_dev_x: f(std_deviation.x),
                std_dev_y: f(std_deviation.y),
                edge_mode: ft::EdgeMode::None,
            })
        }
        FilterPrimitiveKind::Image { scene } => ft::Primitive::Image(scene.as_ref()),
        FilterPrimitiveKind::Merge { .. } => ft::Primitive::Merge(ft::Merge),
        FilterPrimitiveKind::Morphology {
            operator, radius, ..
        } => {
            // Filtra treats a zero radius on either axis as an identity. Imaging
            // uses independent radii, so the other axis can still change pixels.
            if (radius.x == 0.0) != (radius.y == 0.0) {
                return None;
            }
            ft::Primitive::Morphology(ft::Morphology {
                operator: match operator {
                    MorphologyOperator::Erode => ft::MorphologyOperator::Erode,
                    MorphologyOperator::Dilate => ft::MorphologyOperator::Dilate,
                },
                radius_x: f(radius.x),
                radius_y: f(radius.y),
            })
        }
        FilterPrimitiveKind::Offset { offset, .. } => ft::Primitive::Offset(ft::Offset {
            dx: f(offset.x),
            dy: f(offset.y),
        }),
        FilterPrimitiveKind::SpecularLighting {
            surface_scale,
            specular_constant,
            specular_exponent,
            lighting_color,
            light,
            ..
        } => ft::Primitive::SpecularLighting(ft::SpecularLighting {
            surface_scale: f(*surface_scale),
            specular_constant: f(*specular_constant),
            specular_exponent: f(*specular_exponent),
            kernel_unit_length: None,
            lighting_color: color(*lighting_color),
            light_source: light_source(*light, f),
        }),
        FilterPrimitiveKind::Tile { .. } => ft::Primitive::Tile(ft::Tile),
        FilterPrimitiveKind::Turbulence {
            base_frequency,
            num_octaves,
            seed,
            stitch_tiles,
            kind,
        } => ft::Primitive::Turbulence(ft::Turbulence {
            base_frequency_x: f(base_frequency.x),
            base_frequency_y: f(base_frequency.y),
            num_octaves: i32::try_from(*num_octaves).ok()?,
            seed: f(f64::from(*seed)),
            stitch_tiles: *stitch_tiles,
            kind: match kind {
                TurbulenceKind::FractalNoise => ft::TurbulenceType::FractalNoise,
                TurbulenceKind::Turbulence => ft::TurbulenceType::Turbulence,
            },
        }),
    })
}

fn edge(mode: EdgeMode) -> ft::EdgeMode {
    match mode {
        EdgeMode::None => ft::EdgeMode::None,
        EdgeMode::Duplicate => ft::EdgeMode::Duplicate,
        EdgeMode::Wrap => ft::EdgeMode::Wrap,
        EdgeMode::Mirror => ft::EdgeMode::Mirror,
    }
}

fn channel(channel: ColorChannel) -> ft::ColorChannel {
    match channel {
        ColorChannel::Red => ft::ColorChannel::R,
        ColorChannel::Green => ft::ColorChannel::G,
        ColorChannel::Blue => ft::ColorChannel::B,
        ColorChannel::Alpha => ft::ColorChannel::A,
    }
}

fn blend(mode: Mix) -> ft::BlendMode {
    match mode {
        Mix::Normal => ft::BlendMode::Normal,
        Mix::Multiply => ft::BlendMode::Multiply,
        Mix::Screen => ft::BlendMode::Screen,
        Mix::Overlay => ft::BlendMode::Overlay,
        Mix::Darken => ft::BlendMode::Darken,
        Mix::Lighten => ft::BlendMode::Lighten,
        Mix::ColorDodge => ft::BlendMode::ColorDodge,
        Mix::ColorBurn => ft::BlendMode::ColorBurn,
        Mix::HardLight => ft::BlendMode::HardLight,
        Mix::SoftLight => ft::BlendMode::SoftLight,
        Mix::Difference => ft::BlendMode::Difference,
        Mix::Exclusion => ft::BlendMode::Exclusion,
        Mix::Hue => ft::BlendMode::Hue,
        Mix::Saturation => ft::BlendMode::Saturation,
        Mix::Color => ft::BlendMode::Color,
        Mix::Luminosity => ft::BlendMode::Luminosity,
    }
}

fn composite(op: CompositeOperator, f: &impl Fn(f64) -> f32) -> ft::CompositeOperator {
    match op {
        CompositeOperator::Over => ft::CompositeOperator::Over,
        CompositeOperator::In => ft::CompositeOperator::In,
        CompositeOperator::Out => ft::CompositeOperator::Out,
        CompositeOperator::Atop => ft::CompositeOperator::Atop,
        CompositeOperator::Xor => ft::CompositeOperator::Xor,
        CompositeOperator::Lighter => ft::CompositeOperator::Lighter,
        CompositeOperator::Arithmetic { k1, k2, k3, k4 } => ft::CompositeOperator::Arithmetic {
            k1: f(k1),
            k2: f(k2),
            k3: f(k3),
            k4: f(k4),
        },
    }
}

fn transfer(transfer: &TransferFunction, f: &impl Fn(f64) -> f32) -> ft::TransferFunction {
    match transfer {
        TransferFunction::Identity => ft::TransferFunction::Identity,
        TransferFunction::Table(values) => {
            ft::TransferFunction::Table(values.iter().copied().map(f).collect())
        }
        TransferFunction::Discrete(values) => {
            ft::TransferFunction::Discrete(values.iter().copied().map(f).collect())
        }
        TransferFunction::Linear { slope, intercept } => ft::TransferFunction::Linear {
            slope: f(*slope),
            intercept: f(*intercept),
        },
        TransferFunction::Gamma {
            amplitude,
            exponent,
            offset,
        } => ft::TransferFunction::Gamma {
            amplitude: f(*amplitude),
            exponent: f(*exponent),
            offset: f(*offset),
        },
    }
}

fn light_source(light: LightSource, f: &impl Fn(f64) -> f32) -> ft::LightSource {
    match light {
        LightSource::Distant { azimuth, elevation } => ft::LightSource::Distant(ft::DistantLight {
            azimuth: f(azimuth),
            elevation: f(elevation),
        }),
        LightSource::Point {
            position: [x, y, z],
        } => ft::LightSource::Point(ft::PointLight {
            x: f(x),
            y: f(y),
            z: f(z),
        }),
        LightSource::Spot {
            position: [x, y, z],
            points_at: [px, py, pz],
            specular_exponent,
            limiting_cone_angle,
        } => ft::LightSource::Spot(ft::SpotLight {
            x: f(x),
            y: f(y),
            z: f(z),
            points_at_x: f(px),
            points_at_y: f(py),
            points_at_z: f(pz),
            specular_exponent: f(specular_exponent),
            limiting_cone_angle: limiting_cone_angle.map(f),
        }),
    }
}
