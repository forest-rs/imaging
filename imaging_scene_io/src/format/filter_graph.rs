// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! The archive representation of filter graphs. Image primitives reference the same scene
//! table as masks and retain their filter-local coordinates.

use imaging::filter::{self, FilterGraph, FilterId, FilterPrimitive, FilterPrimitiveKind};
use kurbo::{Rect, Vec2};
use peniko::{Color, Mix};
use serde::{Deserialize, Serialize};

use crate::{ResourceCollector, SceneArchiveError, SceneDecoder};

use super::{EdgeModeDto, SubsceneId};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct FilterGraphDto {
    region: Rect,
    primitives: Vec<PrimitiveDto>,
    #[serde(with = "FilterInputDef")]
    output: filter::FilterInput,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PrimitiveDto {
    #[serde(skip_serializing_if = "Option::is_none")]
    working_region: Option<Rect>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_region: Option<Rect>,
    #[serde(with = "FilterColorSpaceDef")]
    color_space: filter::FilterColorSpace,
    kind: PrimitiveKindDto,
}

impl FilterGraphDto {
    pub(crate) fn capture(
        graph: &FilterGraph,
        resources: &mut ResourceCollector<'_>,
    ) -> Result<Self, SceneArchiveError> {
        let primitives = graph
            .primitives
            .iter()
            .map(|primitive| {
                Ok(PrimitiveDto {
                    working_region: primitive.working_region,
                    output_region: primitive.output_region,
                    color_space: primitive.color_space,
                    kind: PrimitiveKindDto::capture(&primitive.kind, resources)?,
                })
            })
            .collect::<Result<_, SceneArchiveError>>()?;

        Ok(Self {
            region: graph.region,
            primitives,
            output: graph.output,
        })
    }

    pub(crate) fn restore(
        &self,
        decoder: &mut SceneDecoder<'_>,
        depth: usize,
    ) -> Result<FilterGraph, SceneArchiveError> {
        let primitives = self
            .primitives
            .iter()
            .map(|primitive| {
                Ok(FilterPrimitive {
                    working_region: primitive.working_region,
                    output_region: primitive.output_region,
                    color_space: primitive.color_space,
                    kind: primitive.kind.restore(decoder, depth)?,
                })
            })
            .collect::<Result<_, SceneArchiveError>>()?;

        Ok(FilterGraph {
            region: self.region,
            primitives,
            output: self.output,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum PrimitiveKindDto {
    Blend {
        #[serde(with = "FilterInputDef")]
        source: filter::FilterInput,
        #[serde(with = "FilterInputDef")]
        backdrop: filter::FilterInput,
        mode: Mix,
        composite: bool,
    },
    ColorMatrix {
        #[serde(with = "FilterInputDef")]
        input: filter::FilterInput,
        #[serde(with = "ColorMatrixDef")]
        matrix: filter::ColorMatrix,
    },
    ComponentTransfer {
        #[serde(with = "FilterInputDef")]
        input: filter::FilterInput,
        functions: [TransferFunctionDto; 4],
    },
    Composite {
        #[serde(with = "FilterInputDef")]
        source: filter::FilterInput,
        #[serde(with = "FilterInputDef")]
        backdrop: filter::FilterInput,
        #[serde(with = "CompositeOperatorDef")]
        operator: filter::CompositeOperator,
    },
    ConvolveMatrix {
        #[serde(with = "FilterInputDef")]
        input: filter::FilterInput,
        order: [u32; 2],
        target: [u32; 2],
        kernel: Vec<f64>,
        divisor: f64,
        bias: f64,
        edge_mode: EdgeModeDto,
        preserve_alpha: bool,
    },
    DiffuseLighting {
        #[serde(with = "FilterInputDef")]
        input: filter::FilterInput,
        surface_scale: f64,
        diffuse_constant: f64,
        lighting_color: Color,
        #[serde(with = "LightSourceDef")]
        light: filter::LightSource,
    },
    DisplacementMap {
        #[serde(with = "FilterInputDef")]
        input: filter::FilterInput,
        #[serde(with = "FilterInputDef")]
        displacement: filter::FilterInput,
        scale: f64,
        #[serde(with = "ColorChannelDef")]
        x_channel: filter::ColorChannel,
        #[serde(with = "ColorChannelDef")]
        y_channel: filter::ColorChannel,
    },
    DropShadow {
        #[serde(with = "FilterInputDef")]
        input: filter::FilterInput,
        offset: Vec2,
        std_deviation: Vec2,
        color: Color,
    },
    Flood {
        color: Color,
    },
    GaussianBlur {
        #[serde(default)]
        edge_mode: EdgeModeDto,
        #[serde(with = "FilterInputDef")]
        input: filter::FilterInput,
        std_deviation: Vec2,
    },
    Image {
        scene: SubsceneId,
    },
    Merge {
        inputs: Vec<FilterInputDto>,
    },
    Morphology {
        #[serde(with = "FilterInputDef")]
        input: filter::FilterInput,
        #[serde(with = "MorphologyOperatorDef")]
        operator: filter::MorphologyOperator,
        radius: Vec2,
    },
    Offset {
        #[serde(with = "FilterInputDef")]
        input: filter::FilterInput,
        offset: Vec2,
    },
    SpecularLighting {
        #[serde(with = "FilterInputDef")]
        input: filter::FilterInput,
        surface_scale: f64,
        specular_constant: f64,
        specular_exponent: f64,
        lighting_color: Color,
        #[serde(with = "LightSourceDef")]
        light: filter::LightSource,
    },
    Tile {
        #[serde(with = "FilterInputDef")]
        input: filter::FilterInput,
    },
    Turbulence {
        base_frequency: Vec2,
        num_octaves: u32,
        seed: i32,
        stitch_tiles: bool,
        #[serde(with = "TurbulenceKindDef")]
        kind: filter::TurbulenceKind,
    },
}

impl PrimitiveKindDto {
    fn capture(
        kind: &FilterPrimitiveKind,
        resources: &mut ResourceCollector<'_>,
    ) -> Result<Self, SceneArchiveError> {
        Ok(match kind {
            FilterPrimitiveKind::Blend {
                source,
                backdrop,
                mode,
                composite,
            } => Self::Blend {
                source: *source,
                backdrop: *backdrop,
                mode: *mode,
                composite: *composite,
            },
            FilterPrimitiveKind::ColorMatrix { input, matrix } => Self::ColorMatrix {
                input: *input,
                matrix: matrix.clone(),
            },
            FilterPrimitiveKind::ComponentTransfer { input, functions } => {
                Self::ComponentTransfer {
                    input: *input,
                    functions: functions.clone().map(TransferFunctionDto),
                }
            }
            FilterPrimitiveKind::Composite {
                source,
                backdrop,
                operator,
            } => Self::Composite {
                source: *source,
                backdrop: *backdrop,
                operator: *operator,
            },
            FilterPrimitiveKind::ConvolveMatrix {
                input,
                order,
                target,
                kernel,
                divisor,
                bias,
                edge_mode,
                preserve_alpha,
            } => Self::ConvolveMatrix {
                input: *input,
                order: *order,
                target: *target,
                kernel: kernel.clone(),
                divisor: *divisor,
                bias: *bias,
                edge_mode: (*edge_mode).into(),
                preserve_alpha: *preserve_alpha,
            },
            FilterPrimitiveKind::DiffuseLighting {
                input,
                surface_scale,
                diffuse_constant,
                lighting_color,
                light,
            } => Self::DiffuseLighting {
                input: *input,
                surface_scale: *surface_scale,
                diffuse_constant: *diffuse_constant,
                lighting_color: *lighting_color,
                light: *light,
            },
            FilterPrimitiveKind::DisplacementMap {
                input,
                displacement,
                scale,
                x_channel,
                y_channel,
            } => Self::DisplacementMap {
                input: *input,
                displacement: *displacement,
                scale: *scale,
                x_channel: *x_channel,
                y_channel: *y_channel,
            },
            FilterPrimitiveKind::DropShadow {
                input,
                offset,
                std_deviation,
                color,
            } => Self::DropShadow {
                input: *input,
                offset: *offset,
                std_deviation: *std_deviation,
                color: *color,
            },
            FilterPrimitiveKind::Flood { color } => Self::Flood { color: *color },
            FilterPrimitiveKind::GaussianBlur {
                edge_mode,
                input,
                std_deviation,
            } => Self::GaussianBlur {
                edge_mode: (*edge_mode).into(),
                input: *input,
                std_deviation: *std_deviation,
            },
            FilterPrimitiveKind::Image { scene } => Self::Image {
                scene: resources.add_subscene(scene)?,
            },
            FilterPrimitiveKind::Merge { inputs } => Self::Merge {
                inputs: inputs.iter().copied().map(FilterInputDto).collect(),
            },
            FilterPrimitiveKind::Morphology {
                input,
                operator,
                radius,
            } => Self::Morphology {
                input: *input,
                operator: *operator,
                radius: *radius,
            },
            FilterPrimitiveKind::Offset { input, offset } => Self::Offset {
                input: *input,
                offset: *offset,
            },
            FilterPrimitiveKind::SpecularLighting {
                input,
                surface_scale,
                specular_constant,
                specular_exponent,
                lighting_color,
                light,
            } => Self::SpecularLighting {
                input: *input,
                surface_scale: *surface_scale,
                specular_constant: *specular_constant,
                specular_exponent: *specular_exponent,
                lighting_color: *lighting_color,
                light: *light,
            },
            FilterPrimitiveKind::Tile { input } => Self::Tile { input: *input },
            FilterPrimitiveKind::Turbulence {
                base_frequency,
                num_octaves,
                seed,
                stitch_tiles,
                kind,
            } => Self::Turbulence {
                base_frequency: *base_frequency,
                num_octaves: *num_octaves,
                seed: *seed,
                stitch_tiles: *stitch_tiles,
                kind: *kind,
            },
        })
    }

    fn restore(
        &self,
        decoder: &mut SceneDecoder<'_>,
        depth: usize,
    ) -> Result<FilterPrimitiveKind, SceneArchiveError> {
        Ok(match self {
            Self::Blend {
                source,
                backdrop,
                mode,
                composite,
            } => FilterPrimitiveKind::Blend {
                source: *source,
                backdrop: *backdrop,
                mode: *mode,
                composite: *composite,
            },
            Self::ColorMatrix { input, matrix } => FilterPrimitiveKind::ColorMatrix {
                input: *input,
                matrix: matrix.clone(),
            },
            Self::ComponentTransfer { input, functions } => {
                FilterPrimitiveKind::ComponentTransfer {
                    input: *input,
                    functions: functions.clone().map(|function| function.0),
                }
            }
            Self::Composite {
                source,
                backdrop,
                operator,
            } => FilterPrimitiveKind::Composite {
                source: *source,
                backdrop: *backdrop,
                operator: *operator,
            },
            Self::ConvolveMatrix {
                input,
                order,
                target,
                kernel,
                divisor,
                bias,
                edge_mode,
                preserve_alpha,
            } => FilterPrimitiveKind::ConvolveMatrix {
                input: *input,
                order: *order,
                target: *target,
                kernel: kernel.clone(),
                divisor: *divisor,
                bias: *bias,
                edge_mode: (*edge_mode).into(),
                preserve_alpha: *preserve_alpha,
            },
            Self::DiffuseLighting {
                input,
                surface_scale,
                diffuse_constant,
                lighting_color,
                light,
            } => FilterPrimitiveKind::DiffuseLighting {
                input: *input,
                surface_scale: *surface_scale,
                diffuse_constant: *diffuse_constant,
                lighting_color: *lighting_color,
                light: *light,
            },
            Self::DisplacementMap {
                input,
                displacement,
                scale,
                x_channel,
                y_channel,
            } => FilterPrimitiveKind::DisplacementMap {
                input: *input,
                displacement: *displacement,
                scale: *scale,
                x_channel: *x_channel,
                y_channel: *y_channel,
            },
            Self::DropShadow {
                input,
                offset,
                std_deviation,
                color,
            } => FilterPrimitiveKind::DropShadow {
                input: *input,
                offset: *offset,
                std_deviation: *std_deviation,
                color: *color,
            },
            Self::Flood { color } => FilterPrimitiveKind::Flood { color: *color },
            Self::GaussianBlur {
                edge_mode,
                input,
                std_deviation,
            } => FilterPrimitiveKind::GaussianBlur {
                edge_mode: (*edge_mode).into(),
                input: *input,
                std_deviation: *std_deviation,
            },
            Self::Image { scene } => FilterPrimitiveKind::Image {
                scene: Box::new(decoder.subscene(*scene, depth + 1)?),
            },
            Self::Merge { inputs } => FilterPrimitiveKind::Merge {
                inputs: inputs.iter().map(|input| input.0).collect(),
            },
            Self::Morphology {
                input,
                operator,
                radius,
            } => FilterPrimitiveKind::Morphology {
                input: *input,
                operator: *operator,
                radius: *radius,
            },
            Self::Offset { input, offset } => FilterPrimitiveKind::Offset {
                input: *input,
                offset: *offset,
            },
            Self::SpecularLighting {
                input,
                surface_scale,
                specular_constant,
                specular_exponent,
                lighting_color,
                light,
            } => FilterPrimitiveKind::SpecularLighting {
                input: *input,
                surface_scale: *surface_scale,
                specular_constant: *specular_constant,
                specular_exponent: *specular_exponent,
                lighting_color: *lighting_color,
                light: *light,
            },
            Self::Tile { input } => FilterPrimitiveKind::Tile { input: *input },
            Self::Turbulence {
                base_frequency,
                num_octaves,
                seed,
                stitch_tiles,
                kind,
            } => FilterPrimitiveKind::Turbulence {
                base_frequency: *base_frequency,
                num_octaves: *num_octaves,
                seed: *seed,
                stitch_tiles: *stitch_tiles,
                kind: *kind,
            },
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
struct FilterInputDto(#[serde(with = "FilterInputDef")] filter::FilterInput);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
struct TransferFunctionDto(#[serde(with = "TransferFunctionDef")] filter::TransferFunction);

#[derive(Serialize, Deserialize)]
#[serde(remote = "FilterId")]
struct FilterIdDef(usize);

#[derive(Serialize, Deserialize)]
#[serde(remote = "filter::FilterInput")]
enum FilterInputDef {
    SourceGraphic,
    SourceAlpha,
    Result(#[serde(with = "FilterIdDef")] FilterId),
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "filter::FilterColorSpace")]
enum FilterColorSpaceDef {
    Srgb,
    LinearRgb,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "filter::ColorMatrix")]
enum ColorMatrixDef {
    Matrix([f64; 20]),
    Saturate(f64),
    HueRotate(f64),
    LuminanceToAlpha,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "filter::TransferFunction")]
enum TransferFunctionDef {
    Identity,
    Table(Vec<f64>),
    Discrete(Vec<f64>),
    Linear {
        slope: f64,
        intercept: f64,
    },
    Gamma {
        amplitude: f64,
        exponent: f64,
        offset: f64,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "filter::CompositeOperator")]
enum CompositeOperatorDef {
    Over,
    In,
    Out,
    Atop,
    Xor,
    Lighter,
    Arithmetic { k1: f64, k2: f64, k3: f64, k4: f64 },
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "filter::ColorChannel")]
enum ColorChannelDef {
    Red,
    Green,
    Blue,
    Alpha,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "filter::LightSource")]
enum LightSourceDef {
    Distant {
        azimuth: f64,
        elevation: f64,
    },
    Point {
        position: [f64; 3],
    },
    Spot {
        position: [f64; 3],
        points_at: [f64; 3],
        specular_exponent: f64,
        limiting_cone_angle: Option<f64>,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "filter::MorphologyOperator")]
enum MorphologyOperatorDef {
    Erode,
    Dilate,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "filter::TurbulenceKind")]
enum TurbulenceKindDef {
    FractalNoise,
    Turbulence,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primitive_regions_have_distinct_wire_names() {
        let working = Rect::new(0., 0., 40., 24.);
        let output = Rect::new(8., 2., 32., 20.);
        let primitive = PrimitiveDto {
            working_region: Some(working),
            output_region: Some(output),
            color_space: filter::FilterColorSpace::Srgb,
            kind: PrimitiveKindDto::Tile {
                input: filter::FilterInput::SourceGraphic,
            },
        };
        let mut wire = serde_json::to_value(&primitive).unwrap();
        assert_eq!(wire["working_region"], serde_json::json!(working));
        assert_eq!(wire["output_region"], serde_json::json!(output));
        // A misspelled crop would otherwise silently change the replay.
        wire["subregion"] = wire
            .as_object_mut()
            .unwrap()
            .remove("output_region")
            .unwrap();
        assert!(serde_json::from_value::<PrimitiveDto>(wire).is_err());
    }
}
