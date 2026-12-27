// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Borrowed paint/streaming API.
//!
//! These types let callers stream imaging commands as borrowed data into a [`PaintSink`] without
//! first constructing owned recording payloads. [`crate::record::Scene`] remains the owned
//! semantic recording format.

use crate::{BrushRef, GlyphTextRef};
use alloc::string::{String, ToString};
use kurbo::{Affine, BezPath, Rect, RoundedRect, Shape as _, Stroke, Vec2};
use peniko::Fill;

use crate::{
    BlurredRoundedRect, Composite, Filter, MaskMode, NormalizedCoord,
    filter::{FilterEffectsRef, FilterGraph},
    record::{
        AppliedMask, Clip, Command, Draw, DrawId, Geometry, Glyph, GlyphRun, Group, Mask, MaskId,
        Scene,
    },
};

/// Edge coverage for a fill, stroke, or glyph run.
///
/// This controls geometry coverage only. Brush alpha, image sampling, clips,
/// masks and group opacity remain independent. Backends without per-draw
/// control can reject [`Self::Disabled`] as unsupported.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AntiAliasing {
    /// Use the renderer's normal antialiased edges.
    #[default]
    Enabled,
    /// Use binary coverage at geometry edges.
    Disabled,
}

impl AntiAliasing {
    /// Whether to smooth geometry edges.
    #[must_use]
    pub const fn is_enabled(self) -> bool {
        matches!(self, Self::Enabled)
    }
}

/// Borrowed geometry payload.
#[derive(Clone, Debug, PartialEq)]
pub enum GeometryRef<'a> {
    /// Axis-aligned rectangle.
    Rect(Rect),
    /// Axis-aligned rounded rectangle.
    RoundedRect(RoundedRect),
    /// General path.
    Path(&'a BezPath),
    /// Owned general path.
    OwnedPath(BezPath),
}

impl<'a> GeometryRef<'a> {
    /// Convert a borrowed geometry payload into an owned [`Geometry`].
    #[must_use]
    pub fn to_owned(self) -> Geometry {
        match self {
            Self::Rect(rect) => Geometry::Rect(rect),
            Self::RoundedRect(rounded_rect) => Geometry::RoundedRect(rounded_rect),
            Self::Path(path) => Geometry::Path(path.clone()),
            Self::OwnedPath(path) => Geometry::Path(path),
        }
    }

    /// Convert a geometry payload into a path.
    #[must_use]
    pub fn to_path(self, tolerance: f64) -> BezPath {
        match self {
            Self::Rect(rect) => rect.to_path(tolerance),
            Self::RoundedRect(rounded_rect) => rounded_rect.to_path(tolerance),
            Self::Path(path) => path.clone(),
            Self::OwnedPath(path) => path,
        }
    }
}

impl<'a> From<Rect> for GeometryRef<'a> {
    fn from(rect: Rect) -> Self {
        Self::Rect(rect)
    }
}

impl<'a> From<RoundedRect> for GeometryRef<'a> {
    fn from(rounded_rect: RoundedRect) -> Self {
        Self::RoundedRect(rounded_rect)
    }
}

impl<'a> From<&'a BezPath> for GeometryRef<'a> {
    fn from(path: &'a BezPath) -> Self {
        Self::Path(path)
    }
}

impl<'a> From<BezPath> for GeometryRef<'a> {
    fn from(path: BezPath) -> Self {
        Self::OwnedPath(path)
    }
}

impl<'a> From<Geometry> for GeometryRef<'a> {
    fn from(geometry: Geometry) -> Self {
        match geometry {
            Geometry::Rect(rect) => Self::Rect(rect),
            Geometry::RoundedRect(rounded_rect) => Self::RoundedRect(rounded_rect),
            Geometry::Path(path) => Self::OwnedPath(path),
        }
    }
}

impl<'a> From<&'a Geometry> for GeometryRef<'a> {
    fn from(geometry: &'a Geometry) -> Self {
        geometry.as_ref()
    }
}

/// Borrowed clip payload.
#[derive(Clone, Debug, PartialEq)]
pub enum ClipRef<'a> {
    /// Clip to the fill region of a shape.
    Fill {
        /// Transform applied to the clip shape.
        transform: Affine,
        /// Shape used to define the clip region.
        shape: GeometryRef<'a>,
        /// Fill rule used to determine the interior for path clips.
        fill_rule: Fill,
    },
    /// Clip to the filled outline of a stroked shape.
    Stroke {
        /// Transform applied to the clip shape.
        transform: Affine,
        /// Shape whose stroked outline defines the clip region.
        shape: GeometryRef<'a>,
        /// Stroke style used to compute the outline.
        stroke: &'a Stroke,
    },
}

impl<'a> ClipRef<'a> {
    /// Create a fill-style clip.
    ///
    /// Defaults:
    /// - clip transform: [`Affine::IDENTITY`]
    /// - fill rule: [`Fill::NonZero`]
    #[must_use]
    pub fn fill(shape: impl Into<GeometryRef<'a>>) -> Self {
        Self::Fill {
            transform: Affine::IDENTITY,
            shape: shape.into(),
            fill_rule: Fill::NonZero,
        }
    }

    /// Create a fill-style clip with an explicit fill rule.
    ///
    /// Default:
    /// - clip transform: [`Affine::IDENTITY`]
    #[must_use]
    pub fn fill_with_rule(shape: impl Into<GeometryRef<'a>>, fill_rule: Fill) -> Self {
        Self::Fill {
            transform: Affine::IDENTITY,
            shape: shape.into(),
            fill_rule,
        }
    }

    /// Create a stroke-style clip.
    ///
    /// Default:
    /// - clip transform: [`Affine::IDENTITY`]
    #[must_use]
    pub fn stroke(shape: impl Into<GeometryRef<'a>>, stroke: &'a Stroke) -> Self {
        Self::Stroke {
            transform: Affine::IDENTITY,
            shape: shape.into(),
            stroke,
        }
    }

    /// Set the transform applied to the clip shape.
    #[must_use]
    pub fn with_transform(self, transform: Affine) -> Self {
        match self {
            Self::Fill {
                shape, fill_rule, ..
            } => Self::Fill {
                transform,
                shape,
                fill_rule,
            },
            Self::Stroke { shape, stroke, .. } => Self::Stroke {
                transform,
                shape,
                stroke,
            },
        }
    }

    #[must_use]
    pub(crate) fn prepend_transform(self, prefix: Affine) -> Self {
        match self {
            Self::Fill {
                transform,
                shape,
                fill_rule,
            } => Self::Fill {
                transform: prefix * transform,
                shape,
                fill_rule,
            },
            Self::Stroke {
                transform,
                shape,
                stroke,
            } => Self::Stroke {
                transform: prefix * transform,
                shape,
                stroke,
            },
        }
    }

    /// Convert a borrowed clip payload into an owned [`Clip`].
    #[must_use]
    pub fn to_owned(self) -> Clip {
        match self {
            Self::Fill {
                transform,
                shape,
                fill_rule,
            } => Clip::Fill {
                transform,
                shape: shape.to_owned(),
                fill_rule,
            },
            Self::Stroke {
                transform,
                shape,
                stroke,
            } => Clip::Stroke {
                transform,
                shape: shape.to_owned(),
                stroke: stroke.clone(),
            },
        }
    }
}

/// Borrowed isolated group payload.
///
/// The group filters its isolated content, then draws it over any filtered backdrop.
/// The mask and isolated clip apply to the combined result before group compositing.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupRef<'a> {
    /// Optional isolated clip applied to the group result.
    pub clip: Option<ClipRef<'a>>,
    /// Optional retained mask applied to the group result before compositing.
    pub mask: Option<AppliedMaskRef<'a>>,
    /// Filters applied only to the isolated foreground content.
    pub filters: FilterEffectsRef<'a>,
    /// Filters applied to parent-layer pixels as they exist at the start of the group.
    /// The filtered pixels form the backdrop underneath the foreground content.
    pub backdrop_filters: FilterEffectsRef<'a>,
    /// Maps foreground and backdrop filter coordinates to the destination.
    ///
    /// Defaults to identity. Transformed replay prefixes this transform along with the content.
    /// Filter geometry and any embedded filter scenes stay in filter-local coordinates.
    pub filter_transform: Affine,
    /// Compositing parameters used when merging the group into its parent.
    pub composite: Composite,
}

impl<'a> GroupRef<'a> {
    /// Create a group with default compositing and no isolated clip or filters.
    #[must_use]
    pub fn new() -> Self {
        Self {
            clip: None,
            mask: None,
            filters: FilterEffectsRef::Chain(&[]),
            backdrop_filters: FilterEffectsRef::Chain(&[]),
            filter_transform: Affine::IDENTITY,
            composite: Composite::default(),
        }
    }

    /// Create an isolated group that composites its contents at the given opacity.
    ///
    /// The default blend mode applies `alpha` once to the combined result, including
    /// where draws overlap. The group remains isolated even at full opacity.
    /// Validation rejects nonfinite values and values outside `0..=1`.
    #[must_use]
    pub fn opacity(alpha: f32) -> Self {
        Self::new().with_composite(Composite::new(peniko::BlendMode::default(), alpha))
    }

    /// Set the isolated clip applied to the group result.
    #[must_use]
    pub fn with_clip(mut self, clip: ClipRef<'a>) -> Self {
        self.clip = Some(clip);
        self
    }

    /// Set the retained mask applied to the group result.
    ///
    /// The mask's interpretation comes from the [`MaskRef`] itself.
    #[must_use]
    pub fn with_mask(mut self, mask: MaskRef<'a>) -> Self {
        self.mask = Some(AppliedMaskRef::new(mask));
        self
    }

    /// Set the retained mask applied to the group result with an explicit mask transform.
    ///
    /// The mask's interpretation comes from the [`MaskRef`] itself.
    #[must_use]
    pub fn with_mask_transformed(mut self, mask: MaskRef<'a>, transform: Affine) -> Self {
        self.mask = Some(AppliedMaskRef::new(mask).transform(transform));
        self
    }

    /// Set the filter chain applied to the group result, replacing any previously set effects.
    #[must_use]
    pub fn with_filters(mut self, filters: &'a [Filter]) -> Self {
        self.filters = FilterEffectsRef::Chain(filters);
        self
    }

    /// Set the filter graph applied to the group result, replacing any previously set effects.
    #[must_use]
    pub fn with_filter_graph(mut self, graph: &'a FilterGraph) -> Self {
        self.filters = FilterEffectsRef::Graph(graph);
        self
    }

    /// Filter already-drawn pixels in the immediate parent layer behind this group.
    ///
    /// The backdrop can sample outside the group's isolated clip. The current canvas
    /// clip limits the result, and the isolated clip and mask further limit the
    /// combined foreground and backdrop before compositing into the parent. An empty
    /// chain leaves the group backdrop transparent.
    #[must_use]
    pub fn with_backdrop_filters(mut self, filters: &'a [Filter]) -> Self {
        self.backdrop_filters = FilterEffectsRef::Chain(filters);
        self
    }

    /// Filter the immediate parent layer with a graph, replacing any backdrop chain.
    ///
    /// The graph's source graphic is the parent as it was when the group began.
    /// Its source alpha comes from the same pixels. The graph region limits sampling
    /// before the isolated group clip and mask apply to the combined result.
    #[must_use]
    pub fn with_backdrop_filter_graph(mut self, graph: &'a FilterGraph) -> Self {
        self.backdrop_filters = FilterEffectsRef::Graph(graph);
        self
    }

    /// Set the transform from foreground and backdrop filter space to the destination.
    #[must_use]
    pub fn with_filter_transform(mut self, transform: Affine) -> Self {
        self.filter_transform = transform;
        self
    }

    /// Set the compositing parameters used when merging the group into its parent.
    #[must_use]
    pub fn with_composite(mut self, composite: Composite) -> Self {
        self.composite = composite;
        self
    }

    pub(crate) fn into_owned_with(
        self,
        define_mask: &mut impl FnMut(MaskRef<'_>) -> MaskId,
    ) -> Group {
        Group {
            clip: self.clip.map(ClipRef::to_owned),
            mask: self.mask.map(|mask| mask.into_owned_with(define_mask)),
            filters: self.filters.to_owned(),
            backdrop_filters: self.backdrop_filters.to_owned(),
            filter_transform: self.filter_transform,
            composite: self.composite,
        }
    }

    #[must_use]
    pub(crate) fn prepend_transform(self, prefix: Affine) -> Self {
        Self {
            clip: self.clip.map(|clip| clip.prepend_transform(prefix)),
            mask: self.mask.map(|mask| mask.prepend_transform(prefix)),
            filter_transform: prefix * self.filter_transform,
            ..self
        }
    }
}

impl<'a> Default for GroupRef<'a> {
    fn default() -> Self {
        Self::new()
    }
}

/// Borrowed retained mask definition.
#[derive(Clone, Debug, PartialEq)]
pub struct MaskRef<'a> {
    /// How this mask scene modulates masked content.
    pub mode: MaskMode,
    /// Scene that produces the mask values.
    pub scene: &'a Scene,
}

impl<'a> MaskRef<'a> {
    /// Create a borrowed mask definition.
    #[must_use]
    pub fn new(mode: MaskMode, scene: &'a Scene) -> Self {
        Self { mode, scene }
    }

    /// Convert a borrowed mask definition into an owned [`Mask`].
    #[must_use]
    pub fn to_owned(self) -> Mask {
        Mask {
            mode: self.mode,
            scene: self.scene.clone(),
        }
    }
}

/// Borrowed use of a retained mask within an isolated group.
#[derive(Clone, Debug, PartialEq)]
pub struct AppliedMaskRef<'a> {
    /// Referenced mask definition.
    pub mask: MaskRef<'a>,
    /// Transform applied when realizing the mask scene.
    pub transform: Affine,
}

impl<'a> AppliedMaskRef<'a> {
    /// Create a mask use with an identity transform.
    #[must_use]
    pub fn new(mask: MaskRef<'a>) -> Self {
        Self {
            mask,
            transform: Affine::IDENTITY,
        }
    }

    /// Set the transform applied when realizing the mask scene.
    #[must_use]
    pub fn transform(mut self, transform: Affine) -> Self {
        self.transform = transform;
        self
    }

    pub(crate) fn into_owned_with(
        self,
        define_mask: &mut impl FnMut(MaskRef<'_>) -> MaskId,
    ) -> AppliedMask {
        AppliedMask {
            mask: define_mask(self.mask),
            transform: self.transform,
        }
    }

    #[must_use]
    pub(crate) fn prepend_transform(self, prefix: Affine) -> Self {
        Self {
            transform: prefix * self.transform,
            ..self
        }
    }
}

/// Borrowed fill draw payload.
#[derive(Clone, Debug, PartialEq)]
pub struct FillRef<'a> {
    /// Geometry transform.
    pub transform: Affine,
    /// Fill rule used to determine inside/outside for paths.
    pub fill_rule: Fill,
    /// Brush used by this draw.
    pub brush: BrushRef<'a>,
    /// Optional brush-space transform for gradients, images and patterns.
    pub brush_transform: Option<Affine>,
    /// Edge coverage for this draw.
    pub anti_aliasing: AntiAliasing,
    /// Geometry to fill.
    pub shape: GeometryRef<'a>,
    /// Per-draw compositing.
    pub composite: Composite,
}

impl<'a> FillRef<'a> {
    /// Create a fill draw with default state.
    ///
    /// Defaults:
    /// - geometry transform: [`Affine::IDENTITY`]
    /// - fill rule: [`Fill::NonZero`]
    /// - brush transform: `None`
    /// - compositing: [`Composite::default()`]
    #[must_use]
    pub fn new(shape: impl Into<GeometryRef<'a>>, brush: impl Into<BrushRef<'a>>) -> Self {
        Self {
            transform: Affine::IDENTITY,
            fill_rule: Fill::NonZero,
            brush: brush.into(),
            brush_transform: None,
            anti_aliasing: AntiAliasing::default(),
            shape: shape.into(),
            composite: Composite::default(),
        }
    }

    /// Set the geometry transform.
    #[must_use]
    pub fn transform(mut self, transform: Affine) -> Self {
        self.transform = transform;
        self
    }

    /// Set the fill rule.
    #[must_use]
    pub fn fill_rule(mut self, fill_rule: Fill) -> Self {
        self.fill_rule = fill_rule;
        self
    }

    /// Set the optional brush-space transform.
    #[must_use]
    pub fn brush_transform(mut self, brush_transform: Option<Affine>) -> Self {
        self.brush_transform = brush_transform;
        self
    }

    /// Set edge coverage for this draw. Defaults to [`AntiAliasing::Enabled`].
    #[must_use]
    pub fn anti_aliasing(mut self, anti_aliasing: AntiAliasing) -> Self {
        self.anti_aliasing = anti_aliasing;
        self
    }

    /// Set the per-draw compositing state.
    #[must_use]
    pub fn composite(mut self, composite: Composite) -> Self {
        self.composite = composite;
        self
    }

    /// Convert a borrowed fill payload into an owned [`Draw`].
    #[must_use]
    pub fn to_owned(self) -> Draw {
        Draw::Fill {
            transform: self.transform,
            fill_rule: self.fill_rule,
            brush: self.brush.to_owned(),
            brush_transform: self.brush_transform,
            anti_aliasing: self.anti_aliasing,
            shape: self.shape.to_owned(),
            composite: self.composite,
        }
    }

    #[must_use]
    pub(crate) fn prepend_transform(self, prefix: Affine) -> Self {
        Self {
            transform: prefix * self.transform,
            ..self
        }
    }
}

/// Borrowed stroke draw payload.
#[derive(Clone, Debug, PartialEq)]
pub struct StrokeRef<'a> {
    /// Geometry transform.
    pub transform: Affine,
    /// Stroke style.
    pub stroke: &'a Stroke,
    /// Brush used by this draw.
    pub brush: BrushRef<'a>,
    /// Optional brush-space transform for gradients, images and patterns.
    pub brush_transform: Option<Affine>,
    /// Edge coverage for this draw.
    pub anti_aliasing: AntiAliasing,
    /// Geometry to stroke.
    pub shape: GeometryRef<'a>,
    /// Per-draw compositing.
    pub composite: Composite,
}

impl<'a> StrokeRef<'a> {
    /// Create a stroke draw with default state.
    ///
    /// Defaults:
    /// - geometry transform: [`Affine::IDENTITY`]
    /// - brush transform: `None`
    /// - compositing: [`Composite::default()`]
    #[must_use]
    pub fn new(
        shape: impl Into<GeometryRef<'a>>,
        stroke: &'a Stroke,
        brush: impl Into<BrushRef<'a>>,
    ) -> Self {
        Self {
            transform: Affine::IDENTITY,
            stroke,
            brush: brush.into(),
            brush_transform: None,
            anti_aliasing: AntiAliasing::default(),
            shape: shape.into(),
            composite: Composite::default(),
        }
    }

    /// Set the geometry transform.
    #[must_use]
    pub fn transform(mut self, transform: Affine) -> Self {
        self.transform = transform;
        self
    }

    /// Set the optional brush-space transform.
    #[must_use]
    pub fn brush_transform(mut self, brush_transform: Option<Affine>) -> Self {
        self.brush_transform = brush_transform;
        self
    }

    /// Set edge coverage for this draw. Defaults to [`AntiAliasing::Enabled`].
    #[must_use]
    pub fn anti_aliasing(mut self, anti_aliasing: AntiAliasing) -> Self {
        self.anti_aliasing = anti_aliasing;
        self
    }

    /// Set the per-draw compositing state.
    #[must_use]
    pub fn composite(mut self, composite: Composite) -> Self {
        self.composite = composite;
        self
    }

    /// Convert a borrowed stroke payload into an owned [`Draw`].
    #[must_use]
    pub fn to_owned(self) -> Draw {
        Draw::Stroke {
            transform: self.transform,
            stroke: self.stroke.clone(),
            brush: self.brush.to_owned(),
            brush_transform: self.brush_transform,
            anti_aliasing: self.anti_aliasing,
            shape: self.shape.to_owned(),
            composite: self.composite,
        }
    }

    #[must_use]
    pub(crate) fn prepend_transform(self, prefix: Affine) -> Self {
        Self {
            transform: prefix * self.transform,
            ..self
        }
    }
}

/// How to paint the glyph outlines in a run, with an owned or borrowed stroke.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GlyphStyle<S = Stroke> {
    /// Fill glyph outlines using nonzero winding.
    Fill,
    /// Stroke glyph outlines with this stroke style.
    Stroke(S),
}

impl<S> GlyphStyle<S> {
    /// Borrow the stroke style, if present.
    #[must_use]
    pub fn as_ref(&self) -> GlyphStyle<&S> {
        match self {
            Self::Fill => GlyphStyle::Fill,
            Self::Stroke(stroke) => GlyphStyle::Stroke(stroke),
        }
    }
}

impl GlyphStyle<&Stroke> {
    /// Copy this style into an owned glyph style.
    #[must_use]
    pub fn to_owned(self) -> GlyphStyle {
        match self {
            Self::Fill => GlyphStyle::Fill,
            Self::Stroke(stroke) => GlyphStyle::Stroke(stroke.clone()),
        }
    }
}

/// Borrowed glyph run payload.
#[derive(Clone, Debug, PartialEq)]
pub struct GlyphRunRef<'a> {
    /// Optional source text supplied by the shaping implementation.
    pub source_text: Option<GlyphTextRef<'a>>,
    /// Font for all glyphs in the run.
    pub font: &'a peniko::FontData,
    /// Global run transform.
    pub transform: Affine,
    /// Optional per-glyph transform applied before the glyph offset translation.
    ///
    /// It acts on each glyph's outline at the run's font size, in y-down coordinates relative
    /// to the glyph origin. A synthetic oblique therefore uses a negative horizontal skew,
    /// such as `Affine::skew(-0.2, 0.0)`.
    pub glyph_transform: Option<Affine>,
    /// Optional brush-space transform applied after the global run transform.
    ///
    /// This affects gradients, images and patterns. Solid colors ignore it.
    pub brush_transform: Option<Affine>,
    /// Edge coverage for this draw.
    pub anti_aliasing: AntiAliasing,
    /// Font size in pixels per em.
    pub font_size: f32,
    /// Outward expansion of glyph outlines along each glyph-local axis, in font-size pixels.
    ///
    /// Components must be finite and nonnegative. Expansion precedes the glyph and run
    /// transforms; zero leaves that axis unchanged. Bitmap and color glyphs are unaffected.
    pub font_embolden: Vec2,
    /// Vertical pixel alignment and outline hinting.
    pub pixel_snap: GlyphPixelSnap,
    /// Normalized variation coordinates for a variable font instance.
    pub normalized_coords: &'a [NormalizedCoord],
    /// Fill or stroke style for the glyphs.
    pub style: GlyphStyle<&'a Stroke>,
    /// Brush used for the run.
    pub brush: BrushRef<'a>,
    /// Per-draw compositing.
    pub composite: Composite,
}

/// Vertical pixel alignment of positioned text. Horizontal positions stay fractional.
///
/// Snapping applies to glyph origins in device space for axis-aligned runs.
/// Half-pixel ties round toward positive Y, so integer scrolling preserves placement.
/// It leaves the glyph-local transform and the brush transform alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GlyphPixelSnap {
    /// Keep fractional origins and unhinted outlines, for example during animation.
    #[default]
    None,
    /// Round each baseline to the nearest device pixel without hinting outlines.
    Baseline,
    /// Snap baselines and request hinted outlines where the font and backend support it.
    Hinted,
}

impl GlyphPixelSnap {
    /// Whether the renderer should request hinted glyph outlines.
    #[must_use]
    pub const fn hints(self) -> bool {
        matches!(self, Self::Hinted)
    }
}

impl<'a> GlyphRunRef<'a> {
    /// Resolve a glyph's run-space Y position when rendering at the final transform.
    ///
    /// Recorders should preserve the authored position. Backends should call this
    /// after any replay transform has been applied, before drawing the glyph.
    #[must_use]
    pub fn baseline_y(&self, y: f32) -> f32 {
        if self.pixel_snap == GlyphPixelSnap::None {
            return y;
        }
        let [_, b, c, d, _, ty] = self.transform.as_coeffs();
        if b != 0.0 || c != 0.0 || d == 0.0 {
            return y;
        }
        let device_y = d * f64::from(y) + ty;
        // Rounding ties away from zero would move -0.5 to -1 but +0.5 to +1.
        let floor = kurbo::Point::new(0.0, device_y).floor().y;
        let snapped = if device_y - floor < 0.5 {
            floor
        } else {
            floor + 1.0
        };
        let offset = (snapped - ty) / d;
        if offset.abs() > f64::from(f32::MAX) || !offset.is_finite() {
            return y;
        }
        #[allow(
            clippy::cast_possible_truncation,
            reason = "glyph positions are stored as f32"
        )]
        {
            offset as f32
        }
    }

    /// Create a glyph run with default state.
    ///
    /// Defaults:
    /// - run transform: [`Affine::IDENTITY`]
    /// - per-glyph transform: `None`
    /// - brush transform: `None`
    /// - font size: `16.0`
    /// - pixel snapping: [`GlyphPixelSnap::None`]
    /// - normalized variation coordinates: `&[]`
    /// - compositing: [`Composite::default()`]
    #[must_use]
    pub fn new(
        font: &'a peniko::FontData,
        style: GlyphStyle<&'a Stroke>,
        brush: impl Into<BrushRef<'a>>,
    ) -> Self {
        Self {
            font,
            transform: Affine::IDENTITY,
            glyph_transform: None,
            brush_transform: None,
            anti_aliasing: AntiAliasing::default(),
            font_size: 16.0,
            font_embolden: Vec2::ZERO,
            pixel_snap: GlyphPixelSnap::None,
            source_text: None,
            normalized_coords: &[],
            style,
            brush: brush.into(),
            composite: Composite::default(),
        }
    }

    /// Set the optional brush-space transform.
    #[must_use]
    pub fn brush_transform(mut self, brush_transform: Option<Affine>) -> Self {
        self.brush_transform = brush_transform;
        self
    }

    /// Set edge coverage for this draw. Defaults to [`AntiAliasing::Enabled`].
    #[must_use]
    pub fn anti_aliasing(mut self, anti_aliasing: AntiAliasing) -> Self {
        self.anti_aliasing = anti_aliasing;
        self
    }

    /// Convert a borrowed glyph run into an owned [`GlyphRun`].
    #[must_use]
    pub fn to_owned(self, glyphs: impl IntoIterator<Item = Glyph>) -> GlyphRun {
        GlyphRun {
            font: self.font.clone(),
            transform: self.transform,
            glyph_transform: self.glyph_transform,
            brush_transform: self.brush_transform,
            anti_aliasing: self.anti_aliasing,
            font_size: self.font_size,
            font_embolden: self.font_embolden,
            pixel_snap: self.pixel_snap,
            source_text: self.source_text.map(GlyphTextRef::to_owned),
            normalized_coords: self.normalized_coords.to_vec(),
            style: self.style.to_owned(),
            glyphs: glyphs.into_iter().collect(),
            brush: self.brush.to_owned(),
            composite: self.composite,
        }
    }

    #[must_use]
    pub(crate) fn prepend_transform(self, prefix: Affine) -> Self {
        Self {
            transform: prefix * self.transform,
            ..self
        }
    }
}

/// Borrowed draw payload.
#[derive(Clone, Debug, PartialEq)]
pub enum DrawRef<'a> {
    /// Fill a shape.
    Fill(FillRef<'a>),
    /// Stroke a shape.
    Stroke(StrokeRef<'a>),
    /// Draw a positioned glyph run.
    GlyphRun(GlyphRunRef<'a>),
    /// Draw a solid-color rounded rectangle blurred with a gaussian filter.
    BlurredRoundedRect(BlurredRoundedRect),
}

/// Borrowed source location carried by a context annotation.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct SourceLocationRef<'a> {
    /// Internable file identifier string.
    pub file: &'a str,
    /// 1-based source line.
    pub line: u32,
    /// 1-based source column.
    pub column: u32,
}

impl<'a> SourceLocationRef<'a> {
    /// Create a borrowed source location.
    #[must_use]
    pub const fn new(file: &'a str, line: u32, column: u32) -> Self {
        Self { file, line, column }
    }
}

/// Borrowed semantic kind for a context annotation.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ContextKindRef<'a> {
    /// Human-oriented freeform label.
    Label,
    /// Numeric widget identifier.
    Widget,
    /// Child index within a parent/container.
    ChildIndex,
    /// Named slot.
    Slot,
    /// User-defined named context kind.
    Named(&'a str),
}

/// Borrowed structured value for a context annotation.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ContextValueRef<'a> {
    /// String payload.
    Str(&'a str),
    /// Unsigned 64-bit payload.
    U64(u64),
    /// Signed 64-bit payload.
    I64(i64),
    /// Machine-word-sized unsigned payload.
    Usize(usize),
    /// Boolean payload.
    Bool(bool),
}

/// Borrowed context annotation emitted through [`PaintSink`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ContextRef<'a> {
    /// Semantic kind of this context entry.
    pub kind: ContextKindRef<'a>,
    /// Structured value of this context entry.
    pub value: ContextValueRef<'a>,
    /// Optional source location associated with the scope.
    pub source: Option<SourceLocationRef<'a>>,
}

impl<'a> ContextRef<'a> {
    /// Create a context annotation with an optional source location.
    #[must_use]
    pub const fn new(
        kind: ContextKindRef<'a>,
        value: ContextValueRef<'a>,
        source: Option<SourceLocationRef<'a>>,
    ) -> Self {
        Self {
            kind,
            value,
            source,
        }
    }

    /// Create a freeform label context entry.
    #[must_use]
    pub const fn label(label: &'a str, source: Option<SourceLocationRef<'a>>) -> Self {
        Self::new(ContextKindRef::Label, ContextValueRef::Str(label), source)
    }

    /// Create a widget-ID context entry.
    #[must_use]
    pub const fn widget(id: u64, source: Option<SourceLocationRef<'a>>) -> Self {
        Self::new(ContextKindRef::Widget, ContextValueRef::U64(id), source)
    }

    /// Create a child-index context entry.
    #[must_use]
    pub const fn child_index(index: usize, source: Option<SourceLocationRef<'a>>) -> Self {
        Self::new(
            ContextKindRef::ChildIndex,
            ContextValueRef::Usize(index),
            source,
        )
    }

    /// Create a slot-name context entry.
    #[must_use]
    pub const fn slot(name: &'a str, source: Option<SourceLocationRef<'a>>) -> Self {
        Self::new(ContextKindRef::Slot, ContextValueRef::Str(name), source)
    }

    /// Create a user-defined string-valued context entry.
    #[must_use]
    pub const fn named_str(
        kind: &'a str,
        value: &'a str,
        source: Option<SourceLocationRef<'a>>,
    ) -> Self {
        Self::new(
            ContextKindRef::Named(kind),
            ContextValueRef::Str(value),
            source,
        )
    }

    /// Create a user-defined `u64`-valued context entry.
    #[must_use]
    pub const fn named_u64(
        kind: &'a str,
        value: u64,
        source: Option<SourceLocationRef<'a>>,
    ) -> Self {
        Self::new(
            ContextKindRef::Named(kind),
            ContextValueRef::U64(value),
            source,
        )
    }

    /// Create a user-defined `i64`-valued context entry.
    #[must_use]
    pub const fn named_i64(
        kind: &'a str,
        value: i64,
        source: Option<SourceLocationRef<'a>>,
    ) -> Self {
        Self::new(
            ContextKindRef::Named(kind),
            ContextValueRef::I64(value),
            source,
        )
    }

    /// Create a user-defined `usize`-valued context entry.
    #[must_use]
    pub const fn named_usize(
        kind: &'a str,
        value: usize,
        source: Option<SourceLocationRef<'a>>,
    ) -> Self {
        Self::new(
            ContextKindRef::Named(kind),
            ContextValueRef::Usize(value),
            source,
        )
    }

    /// Create a user-defined boolean context entry.
    #[must_use]
    pub const fn named_bool(
        kind: &'a str,
        value: bool,
        source: Option<SourceLocationRef<'a>>,
    ) -> Self {
        Self::new(
            ContextKindRef::Named(kind),
            ContextValueRef::Bool(value),
            source,
        )
    }

    /// Format this context annotation for human-facing diagnostics.
    #[must_use]
    pub fn format(self) -> String {
        self.to_string()
    }
}

impl core::fmt::Display for ContextRef<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self.kind {
            ContextKindRef::Label => {}
            ContextKindRef::Widget => f.write_str("widget=")?,
            ContextKindRef::ChildIndex => f.write_str("child_index=")?,
            ContextKindRef::Slot => f.write_str("slot=")?,
            ContextKindRef::Named(kind) => write!(f, "{kind}=")?,
        }
        match self.value {
            ContextValueRef::Str(value) => f.write_str(value),
            ContextValueRef::U64(value) => write!(f, "{value}"),
            ContextValueRef::I64(value) => write!(f, "{value}"),
            ContextValueRef::Usize(value) => write!(f, "{value}"),
            ContextValueRef::Bool(value) => write!(f, "{value}"),
        }
    }
}

impl<'a> DrawRef<'a> {
    /// Convert a borrowed draw payload into an owned [`Draw`].
    #[must_use]
    pub fn to_owned(self, glyphs: impl IntoIterator<Item = Glyph>) -> Draw {
        match self {
            Self::Fill(draw) => draw.to_owned(),
            Self::Stroke(draw) => draw.to_owned(),
            Self::GlyphRun(draw) => Draw::GlyphRun(draw.to_owned(glyphs)),
            Self::BlurredRoundedRect(draw) => Draw::BlurredRoundedRect(draw),
        }
    }
}

/// A backend that can accept borrowed imaging commands.
///
/// This trait is intended for streaming authoring APIs and backend/native recorders that can
/// consume borrowed input directly.
pub trait PaintSink {
    /// Push a context annotation onto the context stack.
    ///
    /// Default implementation: ignored.
    fn push_context(&mut self, _context: ContextRef<'_>) {}
    /// Pop the most recently pushed context annotation.
    ///
    /// Default implementation: ignored.
    fn pop_context(&mut self) {}
    /// Push a non-isolated clip onto the clip stack.
    fn push_clip(&mut self, clip: ClipRef<'_>);
    /// Pop the most recently pushed non-isolated clip.
    fn pop_clip(&mut self);
    /// Push an isolated group onto the group stack.
    fn push_group(&mut self, group: GroupRef<'_>);
    /// Pop the most recently pushed isolated group.
    fn pop_group(&mut self);
    /// Emit a fill draw.
    fn fill(&mut self, draw: FillRef<'_>);
    /// Emit a stroke draw.
    fn stroke(&mut self, draw: StrokeRef<'_>);
    /// Emit a glyph run draw.
    fn glyph_run(&mut self, draw: GlyphRunRef<'_>, glyphs: &mut dyn Iterator<Item = Glyph>);
    /// Emit a blurred rounded rect draw.
    fn blurred_rounded_rect(&mut self, draw: BlurredRoundedRect);
}

/// Forward every command to the referenced sink.
///
/// This lets wrappers such as [`crate::validation::ValidatingSink`] wrap a borrowed backend sink.
impl<S> PaintSink for &mut S
where
    S: PaintSink + ?Sized,
{
    #[inline]
    fn push_context(&mut self, context: ContextRef<'_>) {
        (**self).push_context(context);
    }

    #[inline]
    fn pop_context(&mut self) {
        (**self).pop_context();
    }

    #[inline]
    fn push_clip(&mut self, clip: ClipRef<'_>) {
        (**self).push_clip(clip);
    }

    #[inline]
    fn pop_clip(&mut self) {
        (**self).pop_clip();
    }

    #[inline]
    fn push_group(&mut self, group: GroupRef<'_>) {
        (**self).push_group(group);
    }

    #[inline]
    fn pop_group(&mut self) {
        (**self).pop_group();
    }

    #[inline]
    fn fill(&mut self, draw: FillRef<'_>) {
        (**self).fill(draw);
    }

    #[inline]
    fn stroke(&mut self, draw: StrokeRef<'_>) {
        (**self).stroke(draw);
    }

    #[inline]
    fn glyph_run(&mut self, draw: GlyphRunRef<'_>, glyphs: &mut dyn Iterator<Item = Glyph>) {
        (**self).glyph_run(draw, glyphs);
    }

    #[inline]
    fn blurred_rounded_rect(&mut self, draw: BlurredRoundedRect) {
        (**self).blurred_rounded_rect(draw);
    }
}

/// A sink that discards every command.
#[derive(Copy, Clone, Debug, Default)]
pub(crate) struct NullSink;

impl PaintSink for NullSink {
    fn push_clip(&mut self, _clip: ClipRef<'_>) {}

    fn pop_clip(&mut self) {}

    fn push_group(&mut self, _group: GroupRef<'_>) {}

    fn pop_group(&mut self) {}

    fn fill(&mut self, _draw: FillRef<'_>) {}

    fn stroke(&mut self, _draw: StrokeRef<'_>) {}

    fn glyph_run(&mut self, _draw: GlyphRunRef<'_>, _glyphs: &mut dyn Iterator<Item = Glyph>) {}

    fn blurred_rounded_rect(&mut self, _draw: BlurredRoundedRect) {}
}

impl Geometry {
    /// Borrow this geometry as a [`GeometryRef`].
    #[must_use]
    pub fn as_ref(&self) -> GeometryRef<'_> {
        match self {
            Self::Rect(rect) => GeometryRef::Rect(*rect),
            Self::RoundedRect(rounded_rect) => GeometryRef::RoundedRect(*rounded_rect),
            Self::Path(path) => GeometryRef::Path(path),
        }
    }
}

impl Clip {
    /// Borrow this clip as a [`ClipRef`].
    #[must_use]
    pub fn as_ref(&self) -> ClipRef<'_> {
        match self {
            Self::Fill {
                transform,
                shape,
                fill_rule,
            } => ClipRef::Fill {
                transform: *transform,
                shape: shape.as_ref(),
                fill_rule: *fill_rule,
            },
            Self::Stroke {
                transform,
                shape,
                stroke,
            } => ClipRef::Stroke {
                transform: *transform,
                shape: shape.as_ref(),
                stroke,
            },
        }
    }
}

impl Group {
    /// Borrow this group as a [`GroupRef`].
    ///
    /// # Panics
    ///
    /// Panics if the group references a mask ID absent from `scene`.
    #[must_use]
    pub fn as_ref_with<'a>(&'a self, scene: &'a Scene) -> GroupRef<'a> {
        self.try_as_ref_with(scene)
            .expect("group mask is not defined in this scene")
    }

    pub(crate) fn try_as_ref_with<'a>(&'a self, scene: &'a Scene) -> Result<GroupRef<'a>, MaskId> {
        let mask = match &self.mask {
            Some(applied) => {
                let mask = scene
                    .masks()
                    .get(applied.mask.0 as usize)
                    .ok_or(applied.mask)?;
                Some(applied.as_ref(mask))
            }
            None => None,
        };
        Ok(GroupRef {
            clip: self.clip.as_ref().map(Clip::as_ref),
            mask,
            filters: self.filters.as_ref(),
            backdrop_filters: self.backdrop_filters.as_ref(),
            filter_transform: self.filter_transform,
            composite: self.composite,
        })
    }
}

impl Mask {
    /// Borrow this mask as a [`MaskRef`].
    #[must_use]
    pub fn as_ref(&self) -> MaskRef<'_> {
        MaskRef {
            mode: self.mode,
            scene: &self.scene,
        }
    }
}

impl AppliedMask {
    /// Borrow this mask use as an [`AppliedMaskRef`].
    #[must_use]
    pub fn as_ref<'a>(&self, mask: &'a Mask) -> AppliedMaskRef<'a> {
        AppliedMaskRef {
            mask: mask.as_ref(),
            transform: self.transform,
        }
    }
}

impl GlyphRun {
    /// Borrow this glyph run as a [`GlyphRunRef`].
    #[must_use]
    pub fn as_ref(&self) -> GlyphRunRef<'_> {
        GlyphRunRef {
            font: &self.font,
            transform: self.transform,
            glyph_transform: self.glyph_transform,
            brush_transform: self.brush_transform,
            anti_aliasing: self.anti_aliasing,
            font_size: self.font_size,
            font_embolden: self.font_embolden,
            pixel_snap: self.pixel_snap,
            source_text: self.source_text.as_ref().map(Into::into),
            normalized_coords: &self.normalized_coords,
            style: self.style.as_ref(),
            brush: (&self.brush).into(),
            composite: self.composite,
        }
    }
}

impl Draw {
    /// Borrow this draw as a [`DrawRef`].
    #[must_use]
    pub fn as_ref(&self) -> DrawRef<'_> {
        match self {
            Self::Fill {
                transform,
                fill_rule,
                brush,
                brush_transform,
                anti_aliasing,
                shape,
                composite,
            } => DrawRef::Fill(FillRef {
                transform: *transform,
                fill_rule: *fill_rule,
                brush: brush.into(),
                brush_transform: *brush_transform,
                anti_aliasing: *anti_aliasing,
                shape: shape.as_ref(),
                composite: *composite,
            }),
            Self::Stroke {
                transform,
                stroke,
                brush,
                brush_transform,
                anti_aliasing,
                shape,
                composite,
            } => DrawRef::Stroke(StrokeRef {
                transform: *transform,
                stroke,
                brush: brush.into(),
                brush_transform: *brush_transform,
                anti_aliasing: *anti_aliasing,
                shape: shape.as_ref(),
                composite: *composite,
            }),
            Self::GlyphRun(glyph_run) => DrawRef::GlyphRun(glyph_run.as_ref()),
            Self::BlurredRoundedRect(draw) => DrawRef::BlurredRoundedRect(*draw),
        }
    }
}

struct TransformingSink<'a, S: ?Sized> {
    inner: &'a mut S,
    transform: Affine,
}

impl<S> PaintSink for TransformingSink<'_, S>
where
    S: PaintSink + ?Sized,
{
    fn push_context(&mut self, context: ContextRef<'_>) {
        self.inner.push_context(context);
    }

    fn pop_context(&mut self) {
        self.inner.pop_context();
    }

    fn push_clip(&mut self, clip: ClipRef<'_>) {
        self.inner.push_clip(clip.prepend_transform(self.transform));
    }

    fn pop_clip(&mut self) {
        self.inner.pop_clip();
    }

    fn push_group(&mut self, group: GroupRef<'_>) {
        self.inner
            .push_group(group.prepend_transform(self.transform));
    }

    fn pop_group(&mut self) {
        self.inner.pop_group();
    }

    fn fill(&mut self, draw: FillRef<'_>) {
        self.inner.fill(draw.prepend_transform(self.transform));
    }

    fn stroke(&mut self, draw: StrokeRef<'_>) {
        self.inner.stroke(draw.prepend_transform(self.transform));
    }

    fn glyph_run(&mut self, draw: GlyphRunRef<'_>, glyphs: &mut dyn Iterator<Item = Glyph>) {
        self.inner
            .glyph_run(draw.prepend_transform(self.transform), glyphs);
    }

    fn blurred_rounded_rect(&mut self, draw: BlurredRoundedRect) {
        self.inner
            .blurred_rounded_rect(draw.prepend_transform(self.transform));
    }
}

fn replay_draw<S>(scene: &Scene, id: DrawId, sink: &mut S)
where
    S: PaintSink + ?Sized,
{
    match scene.draw_op(id) {
        Draw::GlyphRun(glyph_run) => {
            let mut glyphs = glyph_run.glyphs.iter().copied();
            sink.glyph_run(glyph_run.as_ref(), &mut glyphs);
        }
        draw => match draw.as_ref() {
            DrawRef::Fill(draw) => sink.fill(draw),
            DrawRef::Stroke(draw) => sink.stroke(draw),
            DrawRef::BlurredRoundedRect(draw) => sink.blurred_rounded_rect(draw),
            DrawRef::GlyphRun(_) => {
                unreachable!("glyph runs are handled using the owned glyph slice")
            }
        },
    }
}

/// Replay a recorded [`crate::record::Scene`] into a [`PaintSink`].
pub(crate) fn replay<S>(scene: &Scene, sink: &mut S)
where
    S: PaintSink + ?Sized,
{
    replay_transformed(scene, sink, Affine::IDENTITY);
}

/// Replay a recorded [`crate::record::Scene`] into a [`PaintSink`] with an extra transform.
pub(crate) fn replay_transformed<S>(scene: &Scene, sink: &mut S, transform: Affine)
where
    S: PaintSink + ?Sized,
{
    let mut sink = TransformingSink {
        inner: sink,
        transform,
    };
    for cmd in scene.commands() {
        replay_command(scene, cmd, &mut sink);
    }
}

pub(crate) fn replay_command<S: PaintSink + ?Sized>(scene: &Scene, cmd: &Command, sink: &mut S) {
    match *cmd {
        Command::PushContext(id) => sink.push_context(scene.context(id).as_ref(scene)),
        Command::PopContext => sink.pop_context(),
        Command::PushClip(id) => sink.push_clip(scene.clip(id).as_ref()),
        Command::PopClip => sink.pop_clip(),
        Command::PushGroup(id) => sink.push_group(scene.group(id).as_ref_with(scene)),
        Command::PopGroup => sink.pop_group(),
        Command::Draw(id) => replay_draw(scene, id, sink),
    }
}

#[cfg(test)]
mod tests {
    use alloc::sync::Arc;
    use alloc::vec;

    use super::*;
    use crate::Brush;
    use crate::{Composite, record::Geometry};
    use peniko::FontData;

    #[test]
    fn context_ref_format_covers_builtin_and_named_values() {
        assert_eq!(ContextRef::label("toolbar", None).format(), "toolbar");
        assert_eq!(ContextRef::widget(42, None).format(), "widget=42");
        assert_eq!(ContextRef::child_index(7, None).format(), "child_index=7");
        assert_eq!(ContextRef::slot("leading", None).format(), "slot=leading");
        assert_eq!(
            ContextRef::named_str("row", "header", None).format(),
            "row=header"
        );
        assert_eq!(ContextRef::named_u64("id", 99, None).format(), "id=99");
        assert_eq!(
            ContextRef::named_i64("offset", -4, None).format(),
            "offset=-4"
        );
        assert_eq!(
            ContextRef::named_usize("index", 3, None).format(),
            "index=3"
        );
        assert_eq!(
            ContextRef::named_bool("selected", true, None).format(),
            "selected=true"
        );
    }

    #[test]
    fn clip_ref_prepend_transform_prefixes_clip_transform() {
        let clip = ClipRef::fill(Rect::new(0.0, 0.0, 3.0, 4.0))
            .with_transform(Affine::translate((1.0, 2.0)));

        assert_eq!(
            clip.prepend_transform(Affine::translate((5.0, 6.0))),
            ClipRef::Fill {
                transform: Affine::translate((6.0, 8.0)),
                shape: GeometryRef::Rect(Rect::new(0.0, 0.0, 3.0, 4.0)),
                fill_rule: Fill::NonZero,
            }
        );
    }

    #[test]
    fn group_ref_prepend_transform_prefixes_isolated_clip() {
        let stroke = Stroke::new(2.0);
        let group = GroupRef::new().with_clip(
            ClipRef::stroke(Rect::new(0.0, 0.0, 3.0, 4.0), &stroke)
                .with_transform(Affine::translate((1.0, 2.0))),
        );

        assert_eq!(
            group.prepend_transform(Affine::translate((5.0, 6.0))),
            GroupRef {
                clip: Some(ClipRef::Stroke {
                    transform: Affine::translate((6.0, 8.0)),
                    shape: GeometryRef::Rect(Rect::new(0.0, 0.0, 3.0, 4.0)),
                    stroke: &stroke,
                }),
                mask: None,
                filters: FilterEffectsRef::Chain(&[]),
                backdrop_filters: FilterEffectsRef::Chain(&[]),
                filter_transform: Affine::translate((5.0, 6.0)),
                composite: Composite::default(),
            }
        );
    }

    #[test]
    fn group_ref_mask_helpers_set_transform() {
        let mask_scene = Scene::new();
        let mode = MaskMode::Luminance {
            color_space: crate::MaskColorSpace::Srgb,
        };
        let group = GroupRef::new().with_mask_transformed(
            MaskRef::new(mode, &mask_scene),
            Affine::translate((3.0, 4.0)),
        );

        let mask = group.mask.expect("expected mask");
        assert_eq!(mask.transform, Affine::translate((3.0, 4.0)));
        assert_eq!(mask.mask, MaskRef::new(mode, &mask_scene));
    }

    #[test]
    fn fill_ref_prepend_transform_prefixes_draw_transform_only() {
        let draw = FillRef::new(Rect::new(0.0, 0.0, 3.0, 4.0), peniko::Color::WHITE)
            .transform(Affine::translate((1.0, 2.0)))
            .brush_transform(Some(Affine::translate((3.0, 4.0))));

        assert_eq!(
            draw.prepend_transform(Affine::translate((5.0, 6.0))),
            FillRef {
                transform: Affine::translate((6.0, 8.0)),
                fill_rule: Fill::NonZero,
                brush: BrushRef::Solid(peniko::Color::WHITE),
                brush_transform: Some(Affine::translate((3.0, 4.0))),
                anti_aliasing: AntiAliasing::default(),
                shape: GeometryRef::Rect(Rect::new(0.0, 0.0, 3.0, 4.0)),
                composite: Composite::default(),
            }
        );
    }

    #[test]
    fn fill_ref_prepend_transform_preserves_missing_brush_transform() {
        let draw = FillRef::new(Rect::new(0.0, 0.0, 3.0, 4.0), peniko::Color::WHITE);

        assert_eq!(
            draw.prepend_transform(Affine::translate((5.0, 6.0)))
                .brush_transform,
            None
        );
    }

    #[test]
    fn snapped_baselines_move_by_whole_pixels_across_zero() {
        let font = FontData::new(peniko::Blob::from(alloc::vec![0_u8]), 0);
        let mut run = GlyphRunRef::new(&font, GlyphStyle::Fill, peniko::Color::BLACK);
        for mode in [GlyphPixelSnap::Baseline, GlyphPixelSnap::Hinted] {
            run.pixel_snap = mode;
            for y in [-1.5, -0.5, 0.5] {
                assert_eq!(run.baseline_y(y + 1.) - run.baseline_y(y), 1.);
            }
            assert_eq!(run.baseline_y(-0.5), 0.);
            assert_eq!(run.baseline_y(-0.500_001), -1.);
        }
    }

    #[test]
    fn baseline_snapping_uses_the_final_axis_aligned_transform() {
        let font = FontData::new(peniko::Blob::from(alloc::vec![0_u8]), 0);
        let mut run = GlyphRunRef::new(&font, GlyphStyle::Fill, peniko::Color::BLACK);
        run.pixel_snap = GlyphPixelSnap::Baseline;
        run.transform = Affine::translate((0., 0.25)) * Affine::scale(2.);
        assert_eq!(run.baseline_y(0.25), 0.375);
        for transform in [
            Affine::rotate(0.1),
            Affine::skew(0.5, 0.),
            Affine::scale(0.),
        ] {
            run.transform = transform;
            assert_eq!(run.baseline_y(0.25), 0.25);
        }
    }

    #[test]
    fn glyph_run_ref_prepend_transform_only_prefixes_run_transform() {
        let font = FontData::new(peniko::Blob::new(Arc::new([0_u8, 1_u8, 2_u8, 3_u8])), 0);
        let draw = GlyphRunRef::new(&font, GlyphStyle::Fill, peniko::Color::BLACK);
        let draw = GlyphRunRef {
            transform: Affine::translate((1.0, 2.0)),
            glyph_transform: Some(Affine::translate((3.0, 4.0))),
            brush_transform: Some(Affine::translate((7.0, 8.0))),
            anti_aliasing: AntiAliasing::default(),
            font_size: 12.0,
            font_embolden: Vec2::new(0.5, 1.5),
            ..draw
        };

        let transformed = draw.prepend_transform(Affine::translate((5.0, 6.0)));
        assert_eq!(transformed.transform, Affine::translate((6.0, 8.0)));
        assert_eq!(
            transformed.glyph_transform,
            Some(Affine::translate((3.0, 4.0)))
        );
        assert_eq!(
            transformed.brush_transform,
            Some(Affine::translate((7.0, 8.0)))
        );
    }

    #[test]
    fn replay_transformed_prefixes_recorded_transforms() {
        let mut source = Scene::new();
        let clip_id = source.push_clip(Clip::Fill {
            transform: Affine::translate((1.0, 2.0)),
            shape: Geometry::Rect(Rect::new(0.0, 0.0, 3.0, 4.0)),
            fill_rule: Fill::NonZero,
        });
        let group_id = source.push_group(Group {
            clip: Some(Clip::Stroke {
                transform: Affine::translate((5.0, 6.0)),
                shape: Geometry::Rect(Rect::new(0.0, 0.0, 7.0, 8.0)),
                stroke: Stroke::new(2.0),
            }),
            mask: None,
            filters: crate::filter::FilterEffects::Chain(vec![Filter::offset(2.0, 3.0)]),
            backdrop_filters: crate::filter::FilterEffects::Chain(vec![Filter::blur(2.0)]),
            filter_transform: Affine::scale(2.0),
            composite: Composite::default(),
        });
        let fill_id = source.draw(Draw::Fill {
            transform: Affine::translate((9.0, 10.0)),
            fill_rule: Fill::NonZero,
            brush: Brush::Solid(peniko::Color::WHITE),
            brush_transform: Some(Affine::translate((11.0, 12.0))),
            anti_aliasing: AntiAliasing::default(),
            shape: Geometry::Rect(Rect::new(0.0, 0.0, 13.0, 14.0)),
            composite: Composite::default(),
        });
        let stroke_id = source.draw(Draw::Stroke {
            transform: Affine::translate((15.0, 16.0)),
            stroke: Stroke::new(3.0),
            brush: Brush::Solid(peniko::Color::BLACK),
            brush_transform: None,
            anti_aliasing: AntiAliasing::default(),
            shape: Geometry::Rect(Rect::new(0.0, 0.0, 17.0, 18.0)),
            composite: Composite::default(),
        });
        let font = FontData::new(peniko::Blob::new(Arc::new([0_u8, 1_u8, 2_u8, 3_u8])), 0);
        let glyph_id = source.draw(Draw::GlyphRun(GlyphRun {
            font,
            transform: Affine::translate((19.0, 20.0)),
            glyph_transform: Some(Affine::translate((21.0, 22.0))),
            brush_transform: Some(Affine::translate((11.0, 12.0))),
            anti_aliasing: AntiAliasing::default(),
            font_size: 12.0,
            font_embolden: Vec2::new(1.0, 2.0),
            pixel_snap: GlyphPixelSnap::None,
            source_text: None,
            normalized_coords: vec![],
            style: GlyphStyle::Fill,
            glyphs: vec![Glyph {
                id: 7,
                x: 0.0,
                y: 0.0,
            }],
            brush: Brush::Solid(peniko::Color::BLACK),
            composite: Composite::default(),
        }));
        let blur_id = source.draw(Draw::BlurredRoundedRect(BlurredRoundedRect {
            transform: Affine::translate((23.0, 24.0)),
            rect: Rect::new(0.0, 0.0, 4.0, 3.0),
            color: peniko::Color::BLACK,
            radius: 1.0,
            std_dev: 2.0,
            composite: Composite::default(),
        }));
        source.pop_group();
        source.pop_clip();

        let transform = Affine::translate((100.0, 200.0));
        let mut replayed = Scene::new();
        replay_transformed(&source, &mut replayed, transform);

        assert_eq!(replayed.commands(), source.commands());
        assert_eq!(
            replayed.clip(clip_id),
            &Clip::Fill {
                transform: transform * Affine::translate((1.0, 2.0)),
                shape: Geometry::Rect(Rect::new(0.0, 0.0, 3.0, 4.0)),
                fill_rule: Fill::NonZero,
            }
        );
        assert_eq!(
            replayed.group(group_id),
            &Group {
                clip: Some(Clip::Stroke {
                    transform: transform * Affine::translate((5.0, 6.0)),
                    shape: Geometry::Rect(Rect::new(0.0, 0.0, 7.0, 8.0)),
                    stroke: Stroke::new(2.0),
                }),
                mask: None,
                filters: crate::filter::FilterEffects::Chain(vec![Filter::offset(2.0, 3.0)]),
                backdrop_filters: crate::filter::FilterEffects::Chain(vec![Filter::blur(2.0)]),
                filter_transform: transform * Affine::scale(2.0),
                composite: Composite::default(),
            }
        );
        assert_eq!(
            replayed.draw_op(fill_id),
            &Draw::Fill {
                transform: transform * Affine::translate((9.0, 10.0)),
                fill_rule: Fill::NonZero,
                brush: Brush::Solid(peniko::Color::WHITE),
                brush_transform: Some(Affine::translate((11.0, 12.0))),
                anti_aliasing: AntiAliasing::default(),
                shape: Geometry::Rect(Rect::new(0.0, 0.0, 13.0, 14.0)),
                composite: Composite::default(),
            }
        );
        assert_eq!(
            replayed.draw_op(stroke_id),
            &Draw::Stroke {
                transform: transform * Affine::translate((15.0, 16.0)),
                stroke: Stroke::new(3.0),
                brush: Brush::Solid(peniko::Color::BLACK),
                brush_transform: None,
                anti_aliasing: AntiAliasing::default(),
                shape: Geometry::Rect(Rect::new(0.0, 0.0, 17.0, 18.0)),
                composite: Composite::default(),
            }
        );
        match replayed.draw_op(glyph_id) {
            Draw::GlyphRun(glyph_run) => {
                assert_eq!(
                    glyph_run.transform,
                    transform * Affine::translate((19.0, 20.0))
                );
                assert_eq!(
                    glyph_run.glyph_transform,
                    Some(Affine::translate((21.0, 22.0)))
                );
                assert_eq!(
                    glyph_run.brush_transform,
                    Some(Affine::translate((11.0, 12.0)))
                );
                assert_eq!(glyph_run.brush, Brush::Solid(peniko::Color::BLACK));
            }
            other => panic!("expected glyph run draw, got {other:?}"),
        }
        assert_eq!(
            replayed.draw_op(blur_id),
            &Draw::BlurredRoundedRect(BlurredRoundedRect {
                transform: transform * Affine::translate((23.0, 24.0)),
                rect: Rect::new(0.0, 0.0, 4.0, 3.0),
                color: peniko::Color::BLACK,
                radius: 1.0,
                std_dev: 2.0,
                composite: Composite::default(),
            })
        );
    }
}
