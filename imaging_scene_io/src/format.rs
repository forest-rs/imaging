// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use imaging::filter::EdgeMode;
use imaging::record;
use imaging::{
    BlurredRoundedRect, Composite, ContextKindRef, ContextRef, ContextValueRef, Filter, GlyphStyle,
    MaskColorSpace, MaskMode, SourceLocationRef,
};
use kurbo::{Affine, BezPath, Rect, RoundedRect, Stroke, Vec2};
use peniko::{BlendMode, Color, Fill, Gradient, ImageAlphaType, ImageBrush, ImageFormat};
use serde::{Deserialize, Serialize};

mod filter_graph;

pub(crate) use filter_graph::FilterGraphDto;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct ResourceId(pub(crate) u32);

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FontResourceId {
    pub(crate) resource_id: ResourceId,
    pub(crate) index: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum SerializableBrush {
    Solid(Color),
    Gradient(Gradient),
    Image(ImageBrush<ResourceId>),
    Pattern { scene: SubsceneId, tile: Rect },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct SceneDocument {
    pub(crate) root: SerializableScene,
    pub(crate) subscenes: Vec<SerializableScene>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct SubsceneId(pub(crate) u32);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct SerializableScene {
    pub(crate) commands: Vec<CommandDto>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum CommandDto {
    PushContext(ContextDto),
    PopContext,
    PushClip(ClipDto),
    PopClip,
    PushGroup(GroupDto),
    PopGroup,
    Draw(DrawDto),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ContextDto {
    kind: ContextKindDto,
    value: ContextValueDto,
    source: Option<SourceLocationDto>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ContextKindDto {
    Label,
    Widget,
    ChildIndex,
    Slot,
    Named(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ContextValueDto {
    Str(String),
    U64(u64),
    I64(i64),
    Usize(usize),
    Bool(bool),
}

impl From<ContextRef<'_>> for ContextDto {
    fn from(context: ContextRef<'_>) -> Self {
        let kind = match context.kind {
            ContextKindRef::Label => ContextKindDto::Label,
            ContextKindRef::Widget => ContextKindDto::Widget,
            ContextKindRef::ChildIndex => ContextKindDto::ChildIndex,
            ContextKindRef::Slot => ContextKindDto::Slot,
            ContextKindRef::Named(name) => ContextKindDto::Named(name.into()),
        };
        let value = match context.value {
            ContextValueRef::Str(text) => ContextValueDto::Str(text.into()),
            ContextValueRef::U64(number) => ContextValueDto::U64(number),
            ContextValueRef::I64(number) => ContextValueDto::I64(number),
            ContextValueRef::Usize(number) => ContextValueDto::Usize(number),
            ContextValueRef::Bool(value) => ContextValueDto::Bool(value),
        };
        let source = context.source.map(|source| SourceLocationDto {
            file: source.file.into(),
            line: source.line,
            column: source.column,
        });
        Self {
            kind,
            value,
            source,
        }
    }
}

impl ContextDto {
    pub(crate) fn as_ref(&self) -> ContextRef<'_> {
        let kind = match &self.kind {
            ContextKindDto::Label => ContextKindRef::Label,
            ContextKindDto::Widget => ContextKindRef::Widget,
            ContextKindDto::ChildIndex => ContextKindRef::ChildIndex,
            ContextKindDto::Slot => ContextKindRef::Slot,
            ContextKindDto::Named(name) => ContextKindRef::Named(name),
        };
        let value = match &self.value {
            ContextValueDto::Str(text) => ContextValueRef::Str(text),
            ContextValueDto::U64(number) => ContextValueRef::U64(*number),
            ContextValueDto::I64(number) => ContextValueRef::I64(*number),
            ContextValueDto::Usize(number) => ContextValueRef::Usize(*number),
            ContextValueDto::Bool(value) => ContextValueRef::Bool(*value),
        };
        let source = self.source.as_ref().map(|source| SourceLocationRef {
            file: &source.file,
            line: source.line,
            column: source.column,
        });
        ContextRef::new(kind, value, source)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SourceLocationDto {
    pub(crate) line: u32,
    pub(crate) column: u32,
    pub(crate) file: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum GeometryDto {
    Rect(Rect),
    RoundedRect(RoundedRect),
    Path(BezPath),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum ClipDto {
    Fill {
        transform: Affine,
        shape: GeometryDto,
        fill_rule: Fill,
    },
    Stroke {
        transform: Affine,
        shape: GeometryDto,
        stroke: Stroke,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct GroupDto {
    pub(crate) clip: Option<ClipDto>,
    pub(crate) mask: Option<AppliedMaskDto>,
    pub(crate) filters: FiltersDto,
    #[serde(default, skip_serializing_if = "FiltersDto::is_empty")]
    pub(crate) backdrop_filters: FiltersDto,
    pub(crate) filter_transform: Affine,
    pub(crate) composite: CompositeDto,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum FiltersDto {
    Chain(Vec<FilterDto>),
    Graph(Box<FilterGraphDto>),
}

impl Default for FiltersDto {
    fn default() -> Self {
        Self::Chain(Vec::new())
    }
}

impl FiltersDto {
    fn is_empty(&self) -> bool {
        matches!(self, Self::Chain(chain) if chain.is_empty())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct AppliedMaskDto {
    pub(crate) mode: MaskModeDto,
    pub(crate) scene: SubsceneId,
    pub(crate) transform: Affine,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MaskModeDto {
    Alpha,
    Luminance,
    LinearLuminance,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum DrawDto {
    Fill {
        transform: Affine,
        fill_rule: Fill,
        brush: SerializableBrush,
        brush_transform: Option<Affine>,
        #[serde(default)]
        aliased: bool,
        shape: GeometryDto,
        composite: CompositeDto,
    },
    Stroke {
        transform: Affine,
        stroke: Stroke,
        brush: SerializableBrush,
        brush_transform: Option<Affine>,
        #[serde(default)]
        aliased: bool,
        shape: GeometryDto,
        composite: CompositeDto,
    },
    GlyphRun(GlyphRunDto),
    BlurredRoundedRect(BlurredRoundedRectDto),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct GlyphRunDto {
    pub(crate) font: FontResourceId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) source_text: Option<StoredGlyphText>,
    pub(crate) transform: Affine,
    pub(crate) glyph_transform: Option<Affine>,
    pub(crate) brush_transform: Option<Affine>,
    #[serde(default)]
    pub(crate) aliased: bool,
    pub(crate) font_embolden: Vec2,
    pub(crate) font_size: f32,
    pub(crate) pixel_snap: GlyphPixelSnapDto,
    pub(crate) normalized_coords: Vec<imaging::NormalizedCoord>,
    pub(crate) style: GlyphStyleDto,
    pub(crate) glyphs: Vec<GlyphDto>,
    pub(crate) brush: SerializableBrush,
    pub(crate) composite: CompositeDto,
}

// Share the in-memory attachment with the scene. Only the wire format
// represents clusters as compact [byte_count, glyph_count] pairs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "GlyphTextDto", into = "GlyphTextDto")]
pub(crate) struct StoredGlyphText(pub(crate) imaging::GlyphText);

#[derive(Serialize, Deserialize)]
struct GlyphTextDto {
    text: String,
    #[serde(with = "Direction")]
    direction: imaging::TextDirection,
    clusters: Vec<[u32; 2]>,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "imaging::TextDirection")]
enum Direction {
    #[serde(rename = "ltr")]
    LeftToRight,
    #[serde(rename = "rtl")]
    RightToLeft,
}

impl From<StoredGlyphText> for GlyphTextDto {
    fn from(StoredGlyphText(source): StoredGlyphText) -> Self {
        Self {
            text: source.text().into(),
            direction: source.direction(),
            clusters: source
                .clusters()
                .iter()
                .map(|c| [c.bytes, c.glyphs])
                .collect(),
        }
    }
}

impl From<GlyphTextDto> for StoredGlyphText {
    fn from(dto: GlyphTextDto) -> Self {
        Self(imaging::GlyphText::new(
            dto.text,
            dto.direction,
            dto.clusters
                .into_iter()
                .map(|[bytes, glyphs]| imaging::TextCluster { bytes, glyphs })
                .collect::<Vec<_>>(),
        ))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GlyphPixelSnapDto {
    None,
    Baseline,
    Hinted,
}

impl From<imaging::GlyphPixelSnap> for GlyphPixelSnapDto {
    fn from(value: imaging::GlyphPixelSnap) -> Self {
        match value {
            imaging::GlyphPixelSnap::None => Self::None,
            imaging::GlyphPixelSnap::Baseline => Self::Baseline,
            imaging::GlyphPixelSnap::Hinted => Self::Hinted,
        }
    }
}

impl From<GlyphPixelSnapDto> for imaging::GlyphPixelSnap {
    fn from(value: GlyphPixelSnapDto) -> Self {
        match value {
            GlyphPixelSnapDto::None => Self::None,
            GlyphPixelSnapDto::Baseline => Self::Baseline,
            GlyphPixelSnapDto::Hinted => Self::Hinted,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum GlyphStyleDto {
    Fill,
    Stroke(Stroke),
}

impl From<GlyphStyle<&Stroke>> for GlyphStyleDto {
    fn from(value: GlyphStyle<&Stroke>) -> Self {
        match value {
            GlyphStyle::Fill => Self::Fill,
            GlyphStyle::Stroke(stroke) => Self::Stroke(stroke.clone()),
        }
    }
}

impl From<&GlyphStyleDto> for GlyphStyle {
    fn from(value: &GlyphStyleDto) -> Self {
        match value {
            GlyphStyleDto::Fill => Self::Fill,
            GlyphStyleDto::Stroke(stroke) => Self::Stroke(stroke.clone()),
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct GlyphDto {
    pub(crate) id: u32,
    pub(crate) x: f32,
    pub(crate) y: f32,
}

#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct BlurredRoundedRectDto {
    pub(crate) transform: Affine,
    pub(crate) rect: Rect,
    pub(crate) color: Color,
    pub(crate) radius: f64,
    pub(crate) std_dev: f64,
    pub(crate) composite: CompositeDto,
}

#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct CompositeDto {
    pub(crate) blend: BlendMode,
    pub(crate) alpha: f32,
}

#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum FilterDto {
    Flood {
        color: Color,
    },
    Blur {
        std_deviation_x: f64,
        std_deviation_y: f64,
        edge_mode: EdgeModeDto,
    },
    ColorMatrix {
        coefficients: [f32; 20],
    },
    DropShadow {
        dx: f64,
        dy: f64,
        std_deviation_x: f64,
        std_deviation_y: f64,
        color: Color,
    },
    Offset {
        dx: f64,
        dy: f64,
    },
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum EdgeModeDto {
    #[default]
    None,
    Duplicate,
    Wrap,
    Mirror,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ResourceManifest {
    pub(crate) version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) frame_size: Option<[u32; 2]>,
    pub(crate) fonts: Vec<FontMetadata>,
    pub(crate) images: Vec<ImageMetadata>,
}

impl ResourceManifest {
    pub(crate) const VERSION: u32 = 1;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct FontMetadata {
    pub(crate) entry: ResourceEntry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) stored_face: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ImageMetadata {
    pub(crate) entry: ResourceEntry,
    pub(crate) format: ImageFormat,
    pub(crate) alpha_type: ImageAlphaType,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ResourceEntry {
    pub(crate) id: ResourceId,
    pub(crate) kind: ResourceKind,
    pub(crate) size: usize,
    pub(crate) sha256_hash: String,
    pub(crate) path: String,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ResourceKind {
    Font,
    Image,
}

impl From<Composite> for CompositeDto {
    fn from(value: Composite) -> Self {
        Self {
            blend: value.blend,
            alpha: value.alpha,
        }
    }
}

impl From<CompositeDto> for Composite {
    fn from(value: CompositeDto) -> Self {
        Self::new(value.blend, value.alpha)
    }
}

impl From<Filter> for FilterDto {
    fn from(value: Filter) -> Self {
        match value {
            Filter::Flood { color } => Self::Flood { color },
            Filter::Blur {
                std_deviation_x,
                std_deviation_y,
                edge_mode,
            } => Self::Blur {
                std_deviation_x,
                std_deviation_y,
                edge_mode: edge_mode.into(),
            },
            Filter::ColorMatrix { coefficients } => Self::ColorMatrix { coefficients },
            Filter::DropShadow {
                dx,
                dy,
                std_deviation_x,
                std_deviation_y,
                color,
            } => Self::DropShadow {
                dx,
                dy,
                std_deviation_x,
                std_deviation_y,
                color,
            },
            Filter::Offset { dx, dy } => Self::Offset { dx, dy },
        }
    }
}

impl From<FilterDto> for Filter {
    fn from(value: FilterDto) -> Self {
        match value {
            FilterDto::Flood { color } => Self::Flood { color },
            FilterDto::Blur {
                std_deviation_x,
                std_deviation_y,
                edge_mode,
            } => Self::Blur {
                std_deviation_x,
                std_deviation_y,
                edge_mode: edge_mode.into(),
            },
            FilterDto::ColorMatrix { coefficients } => Self::ColorMatrix { coefficients },
            FilterDto::DropShadow {
                dx,
                dy,
                std_deviation_x,
                std_deviation_y,
                color,
            } => Self::DropShadow {
                dx,
                dy,
                std_deviation_x,
                std_deviation_y,
                color,
            },
            FilterDto::Offset { dx, dy } => Self::Offset { dx, dy },
        }
    }
}

impl From<EdgeMode> for EdgeModeDto {
    fn from(value: EdgeMode) -> Self {
        match value {
            EdgeMode::None => Self::None,
            EdgeMode::Duplicate => Self::Duplicate,
            EdgeMode::Wrap => Self::Wrap,
            EdgeMode::Mirror => Self::Mirror,
        }
    }
}

impl From<EdgeModeDto> for EdgeMode {
    fn from(value: EdgeModeDto) -> Self {
        match value {
            EdgeModeDto::None => Self::None,
            EdgeModeDto::Duplicate => Self::Duplicate,
            EdgeModeDto::Wrap => Self::Wrap,
            EdgeModeDto::Mirror => Self::Mirror,
        }
    }
}

impl From<MaskMode> for MaskModeDto {
    fn from(value: MaskMode) -> Self {
        match value {
            MaskMode::Alpha => Self::Alpha,
            MaskMode::Luminance {
                color_space: MaskColorSpace::Srgb,
            } => Self::Luminance,
            MaskMode::Luminance {
                color_space: MaskColorSpace::LinearSrgb,
            } => Self::LinearLuminance,
        }
    }
}

impl From<MaskModeDto> for MaskMode {
    fn from(value: MaskModeDto) -> Self {
        match value {
            MaskModeDto::Alpha => Self::Alpha,
            MaskModeDto::Luminance => Self::Luminance {
                color_space: MaskColorSpace::Srgb,
            },
            MaskModeDto::LinearLuminance => Self::Luminance {
                color_space: MaskColorSpace::LinearSrgb,
            },
        }
    }
}

impl From<record::Glyph> for GlyphDto {
    fn from(value: record::Glyph) -> Self {
        Self {
            id: value.id,
            x: value.x,
            y: value.y,
        }
    }
}

impl From<GlyphDto> for record::Glyph {
    fn from(value: GlyphDto) -> Self {
        Self {
            id: value.id,
            x: value.x,
            y: value.y,
        }
    }
}

impl From<BlurredRoundedRect> for BlurredRoundedRectDto {
    fn from(value: BlurredRoundedRect) -> Self {
        Self {
            transform: value.transform,
            rect: value.rect,
            color: value.color,
            radius: value.radius,
            std_dev: value.std_dev,
            composite: value.composite.into(),
        }
    }
}

impl From<BlurredRoundedRectDto> for BlurredRoundedRect {
    fn from(value: BlurredRoundedRectDto) -> Self {
        Self {
            transform: value.transform,
            rect: value.rect,
            color: value.color,
            radius: value.radius,
            std_dev: value.std_dev,
            composite: value.composite.into(),
        }
    }
}

impl From<&record::Geometry> for GeometryDto {
    fn from(value: &record::Geometry) -> Self {
        match value {
            record::Geometry::Rect(rect) => Self::Rect(*rect),
            record::Geometry::RoundedRect(rect) => Self::RoundedRect(*rect),
            record::Geometry::Path(path) => Self::Path(path.clone()),
        }
    }
}

impl From<GeometryDto> for record::Geometry {
    fn from(value: GeometryDto) -> Self {
        match value {
            GeometryDto::Rect(rect) => Self::Rect(rect),
            GeometryDto::RoundedRect(rect) => Self::RoundedRect(rect),
            GeometryDto::Path(path) => Self::Path(path),
        }
    }
}

impl ClipDto {
    pub(crate) fn into_record(self) -> record::Clip {
        match self {
            Self::Fill {
                transform,
                shape,
                fill_rule,
            } => record::Clip::Fill {
                transform,
                shape: shape.into(),
                fill_rule,
            },
            Self::Stroke {
                transform,
                shape,
                stroke,
            } => record::Clip::Stroke {
                transform,
                shape: shape.into(),
                stroke,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_styles_encode_fill_or_stroke() {
        let stroke = Stroke::new(2.0);
        for (style, wire) in [
            (GlyphStyle::Fill, serde_json::json!("Fill")),
            (
                GlyphStyle::Stroke(stroke.clone()),
                serde_json::json!({ "Stroke": stroke }),
            ),
        ] {
            assert_eq!(
                serde_json::to_value(GlyphStyleDto::from(style.as_ref())).unwrap(),
                wire
            );
            let decoded = serde_json::from_value::<GlyphStyleDto>(wire).unwrap();
            assert_eq!(GlyphStyle::from(&decoded), style);
        }
    }

    #[test]
    fn luminance_mask_modes_keep_their_v1_tags() {
        for (color_space, tag) in [
            (MaskColorSpace::Srgb, "\"luminance\""),
            (MaskColorSpace::LinearSrgb, "\"linear_luminance\""),
        ] {
            let mode = MaskMode::Luminance { color_space };
            assert_eq!(
                serde_json::to_string(&MaskModeDto::from(mode)).unwrap(),
                tag
            );
            let decoded = serde_json::from_str::<MaskModeDto>(tag).unwrap();
            assert_eq!(MaskMode::from(decoded), mode);
        }
    }
}
