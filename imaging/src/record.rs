// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Owned semantic recording types.
//!
//! This module contains the retained representation for imaging command streams. Use [`Scene`] when
//! you need an owned semantic recording you can retain, validate, and replay.

mod bounds;

pub use bounds::{PaintBounds, PaintBoundsEstimate};

use alloc::{boxed::Box, string::String, vec::Vec};

use crate::validation::ValidationError;

/// The shared error returned when validating a recording or command stream.
pub use crate::validation::ValidationError as ValidateError;

use crate::Brush;
use kurbo::{Affine, BezPath, Rect, RoundedRect, Shape as _, Stroke, Vec2};
use peniko::{Fill, FontData};

use crate::{
    AntiAliasing, BlurredRoundedRect, ClipRef, Composite, ContextKindRef, ContextRef,
    ContextValueRef, FillRef, GlyphPixelSnap, GlyphRunRef, GlyphStyle, GlyphText, GroupRef,
    MaskMode, MaskRef, NormalizedCoord, PaintSink, SourceLocationRef, StrokeRef,
    filter::{FilterEffects, FilterPrimitiveKind},
};

/// A geometry payload stored in a recording.
#[derive(Clone, Debug, PartialEq)]
pub enum Geometry {
    /// Axis-aligned rectangle.
    Rect(Rect),
    /// Axis-aligned rounded rectangle.
    RoundedRect(RoundedRect),
    /// General path.
    Path(BezPath),
}

impl Geometry {
    /// Convert a geometry payload into a path.
    ///
    /// This is intended for backends that need explicit path data.
    pub fn to_path(&self, tolerance: f64) -> BezPath {
        match self {
            Self::Rect(r) => r.to_path(tolerance),
            Self::RoundedRect(rr) => rr.to_path(tolerance),
            Self::Path(p) => p.clone(),
        }
    }
}

/// A low-level clip payload stored in a [`Scene`] recording.
///
/// Prefer using [`crate::Painter`] or borrowed [`crate::ClipRef`] values for normal command
/// authoring.
#[derive(Clone, Debug, PartialEq)]
pub enum Clip {
    /// Clip to the fill region of a shape.
    Fill {
        /// Transform applied to the clip shape.
        ///
        /// This does not affect subsequent draws; it only affects how the clip shape is interpreted.
        transform: Affine,
        /// Shape used to define the clip region.
        shape: Geometry,
        /// Fill rule used to determine the interior for path clips.
        fill_rule: Fill,
    },
    /// Clip to the filled outline of a stroked shape.
    Stroke {
        /// Transform applied to the clip shape.
        ///
        /// This does not affect subsequent draws; it only affects how the clip shape is interpreted.
        transform: Affine,
        /// Shape whose stroked outline defines the clip region.
        shape: Geometry,
        /// Stroke style used to compute the outline (including dashes).
        stroke: Stroke,
    },
}

/// Identifier for a clip payload stored in a [`Scene`].
#[repr(transparent)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct ClipId(pub(crate) u32);

/// Identifier for a group payload stored in a [`Scene`].
#[repr(transparent)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct GroupId(pub(crate) u32);

/// Identifier for a mask payload stored in a [`Scene`].
#[repr(transparent)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct MaskId(pub(crate) u32);

/// Identifier for a draw payload stored in a [`Scene`].
#[repr(transparent)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct DrawId(pub(crate) u32);

/// Identifier for an interned context string stored in a [`Scene`].
#[repr(transparent)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct LabelId(pub(crate) u32);

/// Identifier for an interned source file stored in a [`Scene`].
#[repr(transparent)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct FileId(pub(crate) u32);

/// Identifier for a context annotation stored in a [`Scene`].
#[repr(transparent)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct ContextId(pub(crate) u32);

/// Interned source location stored in a [`Scene`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceLocation {
    /// Interned file name.
    pub file: FileId,
    /// 1-based source line.
    pub line: u32,
    /// 1-based source column.
    pub column: u32,
}

/// Semantic kind for a context annotation stored in a [`Scene`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContextKind {
    /// Human-oriented freeform label.
    Label,
    /// Numeric widget identifier.
    Widget,
    /// Child index within a parent/container.
    ChildIndex,
    /// Named slot.
    Slot,
    /// User-defined named context kind.
    Named(LabelId),
}

/// Structured value for a context annotation stored in a [`Scene`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContextValue {
    /// String payload.
    Str(LabelId),
    /// Unsigned 64-bit payload.
    U64(u64),
    /// Signed 64-bit payload.
    I64(i64),
    /// Machine-word-sized unsigned payload.
    Usize(usize),
    /// Boolean payload.
    Bool(bool),
}

/// A context annotation stored in a [`Scene`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Context {
    /// Semantic kind of this context entry.
    pub kind: ContextKind,
    /// Structured value of this context entry.
    pub value: ContextValue,
    /// Optional source location associated with the context.
    pub source: Option<SourceLocation>,
}

impl Context {
    /// Borrow this context as a [`crate::ContextRef`].
    #[must_use]
    pub fn as_ref<'a>(&'a self, scene: &'a Scene) -> ContextRef<'a> {
        ContextRef {
            kind: self.kind.as_ref(scene),
            value: self.value.as_ref(scene),
            source: self.source.as_ref().map(|source| SourceLocationRef {
                file: scene.file(source.file),
                line: source.line,
                column: source.column,
            }),
        }
    }
}

impl ContextKind {
    #[must_use]
    fn as_ref<'a>(&'a self, scene: &'a Scene) -> ContextKindRef<'a> {
        match self {
            Self::Label => ContextKindRef::Label,
            Self::Widget => ContextKindRef::Widget,
            Self::ChildIndex => ContextKindRef::ChildIndex,
            Self::Slot => ContextKindRef::Slot,
            Self::Named(name) => ContextKindRef::Named(scene.label(*name)),
        }
    }
}

impl ContextValue {
    #[must_use]
    fn as_ref<'a>(&'a self, scene: &'a Scene) -> ContextValueRef<'a> {
        match self {
            Self::Str(value) => ContextValueRef::Str(scene.label(*value)),
            Self::U64(value) => ContextValueRef::U64(*value),
            Self::I64(value) => ContextValueRef::I64(*value),
            Self::Usize(value) => ContextValueRef::Usize(*value),
            Self::Bool(value) => ContextValueRef::Bool(*value),
        }
    }
}

/// An owned context annotation attached to a [`ValidationError`] or [`crate::diagnostics::Diagnostic`].
///
/// Use [`Self::as_ref`] to inspect the original kind and value after the source is dropped.
/// Use [`core::fmt::Display`] for the human-readable label and [`Self::source`] for its location.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextNote {
    kind: NoteKind,
    value: NoteValue,
    /// Optional source location.
    pub source: Option<ResolvedSourceLocation>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum NoteKind {
    Label,
    Widget,
    ChildIndex,
    Slot,
    Named(Box<str>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum NoteValue {
    Str(Box<str>),
    U64(u64),
    I64(i64),
    Usize(usize),
    Bool(bool),
}

impl From<ContextRef<'_>> for ContextNote {
    fn from(context: ContextRef<'_>) -> Self {
        let kind = match context.kind {
            ContextKindRef::Label => NoteKind::Label,
            ContextKindRef::Widget => NoteKind::Widget,
            ContextKindRef::ChildIndex => NoteKind::ChildIndex,
            ContextKindRef::Slot => NoteKind::Slot,
            ContextKindRef::Named(name) => NoteKind::Named(name.into()),
        };
        let value = match context.value {
            ContextValueRef::Str(text) => NoteValue::Str(text.into()),
            ContextValueRef::U64(number) => NoteValue::U64(number),
            ContextValueRef::I64(number) => NoteValue::I64(number),
            ContextValueRef::Usize(number) => NoteValue::Usize(number),
            ContextValueRef::Bool(flag) => NoteValue::Bool(flag),
        };
        Self {
            kind,
            value,
            source: context.source.map(|source| ResolvedSourceLocation {
                file: source.file.into(),
                line: source.line,
                column: source.column,
            }),
        }
    }
}

impl ContextNote {
    /// Borrow the original context kind, value, and source location from this note.
    #[must_use]
    pub fn as_ref(&self) -> ContextRef<'_> {
        let kind = match &self.kind {
            NoteKind::Label => ContextKindRef::Label,
            NoteKind::Widget => ContextKindRef::Widget,
            NoteKind::ChildIndex => ContextKindRef::ChildIndex,
            NoteKind::Slot => ContextKindRef::Slot,
            NoteKind::Named(name) => ContextKindRef::Named(name),
        };
        let value = match &self.value {
            NoteValue::Str(text) => ContextValueRef::Str(text),
            NoteValue::U64(number) => ContextValueRef::U64(*number),
            NoteValue::I64(number) => ContextValueRef::I64(*number),
            NoteValue::Usize(number) => ContextValueRef::Usize(*number),
            NoteValue::Bool(flag) => ContextValueRef::Bool(*flag),
        };
        ContextRef::new(
            kind,
            value,
            self.source
                .as_ref()
                .map(|source| SourceLocationRef::new(&source.file, source.line, source.column)),
        )
    }
}

impl core::fmt::Display for ContextNote {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.as_ref().fmt(f)
    }
}

/// Resolved source location attached to a context note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedSourceLocation {
    /// Source file name.
    pub file: String,
    /// 1-based source line.
    pub line: u32,
    /// 1-based source column.
    pub column: u32,
}

/// A retained mask definition.
#[derive(Clone, Debug, PartialEq)]
pub struct Mask {
    /// How this mask scene modulates masked content.
    pub mode: MaskMode,
    /// Scene that produces mask coverage values.
    pub scene: Scene,
}

impl Mask {
    /// Create a mask definition from a retained scene and interpretation mode.
    #[must_use]
    pub fn new(mode: MaskMode, scene: Scene) -> Self {
        Self { mode, scene }
    }
}

/// A use of a retained mask within an isolated group.
#[derive(Clone, Debug, PartialEq)]
pub struct AppliedMask {
    /// Referenced mask definition.
    pub mask: MaskId,
    /// Transform applied when realizing the mask scene.
    pub transform: Affine,
}

impl AppliedMask {
    /// Create a mask use with an identity transform.
    #[must_use]
    pub fn new(mask: MaskId) -> Self {
        Self {
            mask,
            transform: Affine::IDENTITY,
        }
    }
}

/// Parameters for an isolated group.
///
/// The group filters its isolated content, then draws it over any filtered backdrop.
/// The mask and isolated clip apply to the combined result before compositing into the
/// parent using [`Group::composite`].
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// Optional isolated clip applied to the group result.
    pub clip: Option<Clip>,
    /// Optional retained mask applied to the group result before compositing.
    pub mask: Option<AppliedMask>,
    /// Filters applied only to the isolated foreground content.
    pub filters: FilterEffects,
    /// Filters applied to parent-layer pixels at the start of this group.
    /// See [`GroupRef::with_backdrop_filters`] for sampling and clipping behavior.
    pub backdrop_filters: FilterEffects,
    /// Maps foreground and backdrop filter coordinates to the destination.
    ///
    /// Defaults to identity. Transformed replay prefixes this transform along with the content.
    /// Filter geometry and any embedded filter scenes stay in filter-local coordinates.
    pub filter_transform: Affine,
    /// Compositing parameters used when merging the group into its parent.
    pub composite: Composite,
}

impl Default for Group {
    #[inline]
    fn default() -> Self {
        Self {
            clip: None,
            mask: None,
            filters: FilterEffects::default(),
            backdrop_filters: FilterEffects::default(),
            filter_transform: Affine::IDENTITY,
            composite: Composite::default(),
        }
    }
}

/// Positioned glyph in a glyph run.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Glyph {
    /// Font-specific glyph identifier.
    ///
    /// This is a glyph index in the selected font, not a Unicode scalar value.
    pub id: u32,
    /// Horizontal offset within the run, relative to [`GlyphRun::transform`].
    pub x: f32,
    /// Vertical offset within the run, relative to [`GlyphRun::transform`].
    pub y: f32,
}

/// A positioned glyph run.
///
/// This records the final glyph IDs and positions. Shaping and line layout are intentionally out of
/// scope for `imaging`; callers are expected to provide already-shaped glyph runs.
#[derive(Clone, Debug, PartialEq)]
pub struct GlyphRun {
    /// Font for all glyphs in the run.
    pub font: FontData,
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
    /// Normalized variation coordinates for variable fonts.
    pub normalized_coords: Vec<NormalizedCoord>,
    /// Fill or stroke style for the glyphs.
    pub style: GlyphStyle,
    /// Optional logical text and shaping clusters. Rendering uses the positioned glyphs.
    pub source_text: Option<GlyphText>,
    /// Positioned glyphs in the run.
    pub glyphs: Vec<Glyph>,
    /// Brush used for the run.
    pub brush: Brush,
    /// Per-draw compositing.
    pub composite: Composite,
}

impl GlyphRun {
    /// Create a glyph run with default rendering parameters.
    #[must_use]
    pub fn new(font: FontData) -> Self {
        Self {
            font,
            transform: Affine::IDENTITY,
            glyph_transform: None,
            brush_transform: None,
            anti_aliasing: AntiAliasing::default(),
            font_size: 16.0,
            font_embolden: Vec2::ZERO,
            pixel_snap: GlyphPixelSnap::None,
            normalized_coords: Vec::new(),
            style: GlyphStyle::Fill,
            source_text: None,
            glyphs: Vec::new(),
            brush: Brush::Solid(peniko::Color::BLACK),
            composite: Composite::default(),
        }
    }
}

/// A low-level draw payload stored in a [`Scene`] recording.
///
/// Prefer using [`crate::Painter`] or borrowed draw payloads like [`crate::FillRef`] and
/// [`crate::StrokeRef`] for normal command authoring.
#[derive(Clone, Debug, PartialEq)]
pub enum Draw {
    /// Fill a shape.
    Fill {
        /// Geometry transform.
        transform: Affine,
        /// Fill rule used to determine inside/outside for paths.
        fill_rule: Fill,
        /// Brush used by this draw.
        brush: Brush,
        /// Optional brush-space transform for gradients, images and patterns.
        brush_transform: Option<Affine>,
        /// Edge coverage for this draw.
        anti_aliasing: AntiAliasing,
        /// Geometry to fill.
        shape: Geometry,
        /// Per-draw compositing.
        composite: Composite,
    },
    /// Stroke a shape.
    Stroke {
        /// Geometry transform.
        transform: Affine,
        /// Stroke style.
        stroke: Stroke,
        /// Brush used by this draw.
        brush: Brush,
        /// Optional brush-space transform for gradients, images and patterns.
        brush_transform: Option<Affine>,
        /// Edge coverage for this draw.
        anti_aliasing: AntiAliasing,
        /// Geometry to stroke.
        shape: Geometry,
        /// Per-draw compositing.
        composite: Composite,
    },
    /// Draw a positioned glyph run.
    GlyphRun(GlyphRun),
    /// Draw a solid-color rounded rectangle blurred with a gaussian filter.
    BlurredRoundedRect(BlurredRoundedRect),
}

impl Draw {
    /// The brush used by this operation. A blurred rounded rectangle carries its own color.
    #[must_use]
    pub fn brush(&self) -> Option<&Brush> {
        match self {
            Self::Fill { brush, .. } | Self::Stroke { brush, .. } => Some(brush),
            Self::GlyphRun(run) => Some(&run.brush),
            Self::BlurredRoundedRect(_) => None,
        }
    }
}

/// A single command in a [`Scene`].
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Push a context annotation onto the context stack.
    PushContext(ContextId),
    /// Pop the most recently pushed context annotation.
    PopContext,
    /// Push a non-isolated clip onto the clip stack.
    PushClip(ClipId),
    /// Pop the most recently pushed non-isolated clip.
    PopClip,
    /// Push an isolated group onto the group stack.
    PushGroup(GroupId),
    /// Pop the most recently pushed isolated group.
    PopGroup,
    /// Emit a draw command.
    Draw(DrawId),
}

/// An owned, backend-agnostic semantic recording.
///
/// [`Scene`] is the retained form of an imaging command stream. Use [`crate::Painter`] and
/// [`crate::PaintSink`] to author commands, then record them into a scene when you need
/// validation, replay, testing, or backend-independent storage.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    commands: Vec<Command>,
    labels: Vec<Box<str>>,
    files: Vec<Box<str>>,
    contexts: Vec<Context>,
    clips: Vec<Clip>,
    masks: Vec<Mask>,
    groups: Vec<Group>,
    draws: Vec<Draw>,
}

impl Scene {
    /// Whether this recording or any pattern, mask or filter image it uses
    /// references an external image.
    ///
    /// External pixels can change without changing scene equality. Renderers must not reuse
    /// cached rasterizations of such scenes solely because their commands compare equal.
    #[must_use]
    pub fn has_external_images(&self) -> bool {
        self.commands.iter().any(|command| match *command {
            Command::Draw(id) => match self.draw_op(id).brush() {
                Some(Brush::Pattern(pattern)) => pattern.has_external_images(),
                Some(Brush::Image(image)) => matches!(image.image, crate::Image::External(_)),
                _ => false,
            },
            Command::PushGroup(id) => {
                let group = self.group(id);
                let mask_has_external_images = group.mask.as_ref().is_some_and(|mask| {
                    self.mask(mask.mask).scene.has_external_images()
                });
                mask_has_external_images || [&group.filters, &group.backdrop_filters].into_iter().any(|effects| match effects {
                    FilterEffects::Chain(_) => false,
                    FilterEffects::Graph(graph) => graph.primitives.iter().any(|primitive| {
                        matches!(&primitive.kind, FilterPrimitiveKind::Image { scene } if scene.has_external_images())
                    }),
                })
            }
            _ => false,
        })
    }

    /// Create an empty scene.
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    /// Return `true` when the recorded command stream is empty.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    /// Clear all recorded commands.
    #[inline]
    pub fn clear(&mut self) {
        self.commands.clear();
        self.labels.clear();
        self.files.clear();
        self.contexts.clear();
        self.clips.clear();
        self.masks.clear();
        self.groups.clear();
        self.draws.clear();
    }

    /// Reserve space for additional recorded payloads.
    ///
    /// This is useful when composing many retained scenes into one destination scene.
    #[inline]
    pub fn reserve_additional(
        &mut self,
        commands: usize,
        labels: usize,
        files: usize,
        contexts: usize,
        clips: usize,
        groups: usize,
        draws: usize,
        masks: usize,
    ) {
        self.commands.reserve(commands);
        self.labels.reserve(labels);
        self.files.reserve(files);
        self.contexts.reserve(contexts);
        self.clips.reserve(clips);
        self.masks.reserve(masks);
        self.groups.reserve(groups);
        self.draws.reserve(draws);
    }

    /// Reserve enough additional space to append another scene's current contents.
    #[inline]
    pub fn reserve_like(&mut self, other: &Self) {
        self.reserve_additional(
            other.commands.len(),
            other.labels.len(),
            other.files.len(),
            other.contexts.len(),
            other.clips.len(),
            other.groups.len(),
            other.draws.len(),
            other.masks.len(),
        );
    }

    /// Borrow the recorded command stream.
    #[inline]
    pub fn commands(&self) -> &[Command] {
        &self.commands
    }

    /// Resolve a clip payload by ID.
    #[inline]
    pub fn clip(&self, id: ClipId) -> &Clip {
        &self.clips[id.0 as usize]
    }

    /// Resolve a context annotation by ID.
    #[inline]
    pub fn context(&self, id: ContextId) -> &Context {
        &self.contexts[id.0 as usize]
    }

    /// Resolve an interned context string by ID.
    #[inline]
    pub fn label(&self, id: LabelId) -> &str {
        &self.labels[id.0 as usize]
    }

    /// Resolve an interned file string by ID.
    #[inline]
    pub fn file(&self, id: FileId) -> &str {
        &self.files[id.0 as usize]
    }

    /// Resolve a mask payload by ID.
    #[inline]
    pub fn mask(&self, id: MaskId) -> &Mask {
        &self.masks[id.0 as usize]
    }

    pub(crate) fn masks(&self) -> &[Mask] {
        &self.masks
    }

    /// Resolve a group payload by ID.
    #[inline]
    pub fn group(&self, id: GroupId) -> &Group {
        &self.groups[id.0 as usize]
    }

    /// Borrow the draws recorded directly in this scene, in paint order.
    ///
    /// Includes draws inside groups but does not descend into masks, pattern tiles
    /// or filter inputs. Use [`Self::commands`] and [`Self::draw_op`] instead when
    /// the surrounding clips, groups or context annotations matter.
    #[inline]
    pub fn draws(&self) -> &[Draw] {
        &self.draws
    }

    /// Resolve a draw payload by ID.
    #[inline]
    pub fn draw_op(&self, id: DrawId) -> &Draw {
        &self.draws[id.0 as usize]
    }

    /// Push a non-isolated clip.
    #[inline]
    pub fn push_clip(&mut self, clip: Clip) -> ClipId {
        let idx = u32::try_from(self.clips.len()).expect("scene clip table overflow");
        let id = ClipId(idx);
        self.clips.push(clip);
        self.commands.push(Command::PushClip(id));
        id
    }

    /// Pop a non-isolated clip.
    #[inline]
    pub fn pop_clip(&mut self) {
        self.commands.push(Command::PopClip);
    }

    /// Push a context annotation.
    #[inline]
    pub fn push_context(
        &mut self,
        label: &str,
        source: Option<SourceLocationRef<'_>>,
    ) -> ContextId {
        self.push_context_ref(ContextRef::label(label, source))
    }

    /// Push a structured context annotation.
    #[inline]
    pub fn push_context_ref(&mut self, context: ContextRef<'_>) -> ContextId {
        let kind = match context.kind {
            ContextKindRef::Label => ContextKind::Label,
            ContextKindRef::Widget => ContextKind::Widget,
            ContextKindRef::ChildIndex => ContextKind::ChildIndex,
            ContextKindRef::Slot => ContextKind::Slot,
            ContextKindRef::Named(name) => ContextKind::Named(self.define_label(name)),
        };
        let value = match context.value {
            ContextValueRef::Str(value) => ContextValue::Str(self.define_label(value)),
            ContextValueRef::U64(value) => ContextValue::U64(value),
            ContextValueRef::I64(value) => ContextValue::I64(value),
            ContextValueRef::Usize(value) => ContextValue::Usize(value),
            ContextValueRef::Bool(value) => ContextValue::Bool(value),
        };
        let source = context.source.map(|source| SourceLocation {
            file: self.define_file(source.file),
            line: source.line,
            column: source.column,
        });
        let idx = u32::try_from(self.contexts.len()).expect("scene context table overflow");
        let id = ContextId(idx);
        self.contexts.push(Context {
            kind,
            value,
            source,
        });
        self.commands.push(Command::PushContext(id));
        id
    }

    /// Pop the most recently pushed context annotation.
    #[inline]
    pub fn pop_context(&mut self) {
        self.commands.push(Command::PopContext);
    }

    /// Push an isolated group.
    #[inline]
    pub fn push_group(&mut self, group: Group) -> GroupId {
        let idx = u32::try_from(self.groups.len()).expect("scene group table overflow");
        let id = GroupId(idx);
        self.groups.push(group);
        self.commands.push(Command::PushGroup(id));
        id
    }

    /// Pop an isolated group.
    #[inline]
    pub fn pop_group(&mut self) {
        self.commands.push(Command::PopGroup);
    }

    /// Record a draw command.
    #[inline]
    pub fn draw(&mut self, draw: Draw) -> DrawId {
        let idx = u32::try_from(self.draws.len()).expect("scene draw table overflow");
        let id = DrawId(idx);
        self.draws.push(draw);
        self.commands.push(Command::Draw(id));
        id
    }

    /// Define a reusable retained mask.
    #[inline]
    pub fn define_mask(&mut self, mask: Mask) -> MaskId {
        self.find_mask(&mask.as_ref())
            .unwrap_or_else(|| self.insert_mask(mask))
    }

    fn find_mask(&self, mask: &MaskRef<'_>) -> Option<MaskId> {
        self.masks
            .iter()
            .position(|existing| existing.as_ref() == *mask)
            .map(|idx| MaskId(u32::try_from(idx).expect("scene mask table overflow")))
    }

    fn insert_mask(&mut self, mask: Mask) -> MaskId {
        let idx = u32::try_from(self.masks.len()).expect("scene mask table overflow");
        let id = MaskId(idx);
        self.masks.push(mask);
        id
    }

    fn define_label(&mut self, label: &str) -> LabelId {
        if let Some(idx) = self
            .labels
            .iter()
            .position(|existing| existing.as_ref() == label)
        {
            return LabelId(u32::try_from(idx).expect("scene label table overflow"));
        }
        let idx = u32::try_from(self.labels.len()).expect("scene label table overflow");
        self.labels.push(label.into());
        LabelId(idx)
    }

    fn define_file(&mut self, file: &str) -> FileId {
        if let Some(idx) = self
            .files
            .iter()
            .position(|existing| existing.as_ref() == file)
        {
            return FileId(u32::try_from(idx).expect("scene file table overflow"));
        }
        let idx = u32::try_from(self.files.len()).expect("scene file table overflow");
        self.files.push(file.into());
        FileId(idx)
    }

    /// Validate this scene against the shared `imaging` validity rules.
    ///
    /// Checks commands with [`crate::validation::ValidatingSink`]. Masks and filter image
    /// scenes report errors in the context where they are used. Unused mask definitions are also checked.
    ///
    /// Close clips and groups in reverse order of opening. Contexts nest independently.
    pub fn validate(&self) -> Result<(), ValidationError> {
        crate::validation::validate_scene(self)
    }

    /// Append another retained scene with an extra transform applied to its commands.
    ///
    /// As in [`replay_transformed`], the extra transform prefixes clip, draw, mask, and filter
    /// transforms. Brush transforms are preserved.
    pub fn append_transformed(&mut self, other: &Self, transform: Affine) {
        self.reserve_like(other);
        replay_transformed(other, self, transform);
    }
}

impl PaintSink for Scene {
    #[inline]
    fn push_context(&mut self, context: ContextRef<'_>) {
        let _ = Self::push_context_ref(self, context);
    }

    #[inline]
    fn pop_context(&mut self) {
        Self::pop_context(self);
    }

    #[inline]
    fn push_clip(&mut self, clip: ClipRef<'_>) {
        let _ = Self::push_clip(self, clip.to_owned());
    }

    #[inline]
    fn pop_clip(&mut self) {
        Self::pop_clip(self);
    }

    #[inline]
    fn push_group(&mut self, group: GroupRef<'_>) {
        let group = group.into_owned_with(&mut |mask| {
            self.find_mask(&mask)
                .unwrap_or_else(|| self.insert_mask(mask.to_owned()))
        });
        let _ = Self::push_group(self, group);
    }

    #[inline]
    fn pop_group(&mut self) {
        Self::pop_group(self);
    }

    #[inline]
    fn fill(&mut self, draw: FillRef<'_>) {
        let _ = Self::draw(self, draw.to_owned());
    }

    #[inline]
    fn stroke(&mut self, draw: StrokeRef<'_>) {
        let _ = Self::draw(self, draw.to_owned());
    }

    #[inline]
    fn glyph_run(&mut self, draw: GlyphRunRef<'_>, glyphs: &mut dyn Iterator<Item = Glyph>) {
        let _ = Self::draw(self, Draw::GlyphRun(draw.to_owned(glyphs)));
    }

    #[inline]
    fn blurred_rounded_rect(&mut self, draw: BlurredRoundedRect) {
        let _ = Self::draw(self, Draw::BlurredRoundedRect(draw));
    }
}

/// Replay a recorded [`Scene`] into a [`crate::PaintSink`].
pub fn replay<S>(scene: &Scene, sink: &mut S)
where
    S: PaintSink + ?Sized,
{
    crate::paint::replay(scene, sink);
}

/// Replay a recorded [`Scene`] into a [`crate::PaintSink`] with an extra transform.
///
/// The extra transform prefixes clip, draw, mask, and filter transforms.
/// Existing brush transforms are preserved as-is.
pub fn replay_transformed<S>(scene: &Scene, sink: &mut S, transform: Affine)
where
    S: PaintSink + ?Sized,
{
    crate::paint::replay_transformed(scene, sink, transform);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validation::ValidationErrorKind;
    use alloc::sync::Arc;
    use alloc::vec;

    #[test]
    fn draws_follow_paint_order_without_descending_into_masks() {
        use crate::{MaskMode, Painter};
        let rect = Rect::new(0., 0., 4., 4.);
        let mut scene = Scene::new();
        let mut painter = Painter::new(&mut scene);
        painter.fill_rect(rect, peniko::Color::BLACK);
        painter.with_masked_group(
            MaskMode::Alpha,
            |mask| mask.fill_rect(rect, peniko::Color::WHITE),
            |group| group.fill_rect(rect, peniko::Color::TRANSPARENT),
        );
        let expected = scene.commands().iter().filter_map(|cmd| match cmd {
            Command::Draw(id) => Some(scene.draw_op(*id)),
            _ => None,
        });
        assert_eq!(scene.draws().len(), 2);
        assert!(scene.draws().iter().eq(expected));
        scene.clear();
        assert!(scene.draws().is_empty());
    }

    #[test]
    fn filter_graph_replay_preserves_local_coordinates_and_external_resources() {
        use crate::filter::{
            FilterColorSpace, FilterEffectsRef, FilterGraph, FilterId, FilterInput, FilterPrimitive,
        };
        use crate::{ExternalImage, ImageBrush, Painter};

        let mut image = Scene::new();
        let brush = ImageBrush::new(ExternalImage::new(
            2,
            3,
            peniko::ImageAlphaType::AlphaPremultiplied,
        ));
        Painter::new(&mut image).draw_image(&brush, Affine::translate((4.0, 5.0)));
        let region = Rect::new(0.0, 0.0, 10.0, 10.0);
        let graph = FilterGraph {
            region,
            primitives: vec![FilterPrimitive {
                working_region: None,
                output_region: Some(Rect::new(3.0, 3.0, 8.0, 9.0)),
                color_space: FilterColorSpace::Srgb,
                kind: FilterPrimitiveKind::Image {
                    scene: Box::new(image),
                },
            }],
            output: FilterInput::Result(FilterId(0)),
        };
        let mut backdrop = Scene::new();
        Painter::new(&mut backdrop)
            .with_group(GroupRef::new().with_backdrop_filter_graph(&graph), |_| {});
        assert!(backdrop.has_external_images());
        assert_eq!(backdrop.validate(), Ok(()));

        let mut source = Scene::new();
        let local = Affine::translate((10.0, 3.0));
        Painter::new(&mut source).with_group(
            GroupRef::new()
                .with_filter_graph(&graph)
                .with_filter_transform(local),
            |_| {},
        );
        assert_eq!(source.validate(), Ok(()));
        assert!(source.has_external_images());

        let mut copy = Scene::new();
        let prefix = Affine::scale_non_uniform(2.0, 3.0);
        replay_transformed(&source, &mut copy, prefix);
        let Command::PushGroup(id) = copy.commands()[0] else {
            panic!("expected a group");
        };
        let group = copy.group(id);
        assert_eq!(group.filter_transform, prefix * local);
        assert_eq!(group.filters.as_ref(), FilterEffectsRef::Graph(&graph));
        assert!(copy.has_external_images());
        assert_eq!(copy.validate(), Ok(()));
    }

    #[test]
    fn scene_is_empty_tracks_recorded_commands() {
        let mut scene = Scene::new();
        assert!(scene.is_empty());

        scene.draw(Draw::Fill {
            transform: Affine::IDENTITY,
            fill_rule: Fill::NonZero,
            brush: Brush::Solid(peniko::Color::WHITE),
            brush_transform: None,
            anti_aliasing: AntiAliasing::default(),
            shape: Geometry::Rect(Rect::new(0.0, 0.0, 1.0, 1.0)),
            composite: Composite::default(),
        });
        assert!(!scene.is_empty());

        scene.clear();
        assert!(scene.is_empty());
    }

    #[test]
    fn validate_balanced() {
        let mut s = Scene::new();
        let _clip = s.push_clip(Clip::Fill {
            transform: Affine::IDENTITY,
            shape: Geometry::Rect(Rect::new(0.0, 0.0, 10.0, 10.0)),
            fill_rule: Fill::NonZero,
        });
        let _group = s.push_group(Group::default());
        s.pop_group();
        s.pop_clip();
        assert_eq!(s.validate(), Ok(()));
    }

    #[test]
    fn validate_catches_pop_underflow() {
        let mut s = Scene::new();
        s.pop_clip();
        assert_eq!(
            s.validate(),
            Err(ValidationError::new(ValidationErrorKind::UnbalancedPopClip))
        );
    }

    #[test]
    fn replay_round_trip() {
        let mut a = Scene::new();
        let _ = a.push_clip(Clip::Fill {
            transform: Affine::IDENTITY,
            shape: Geometry::Rect(Rect::new(0.0, 0.0, 1.0, 1.0)),
            fill_rule: Fill::NonZero,
        });
        let _ = a.push_group(Group::default());
        a.draw(Draw::Fill {
            transform: Affine::IDENTITY,
            fill_rule: Fill::NonZero,
            brush: Brush::Solid(peniko::Color::WHITE),
            brush_transform: None,
            anti_aliasing: AntiAliasing::default(),
            shape: Geometry::Rect(Rect::new(0.0, 0.0, 1.0, 1.0)),
            composite: Composite::default(),
        });
        let font = FontData::new(peniko::Blob::new(Arc::new([0_u8, 1_u8, 2_u8, 3_u8])), 0);
        a.draw(Draw::GlyphRun(GlyphRun {
            font,
            transform: Affine::IDENTITY,
            glyph_transform: None,
            brush_transform: None,
            anti_aliasing: AntiAliasing::default(),
            font_size: 12.0,
            font_embolden: Vec2::ZERO,
            pixel_snap: GlyphPixelSnap::None,
            normalized_coords: Vec::new(),
            style: GlyphStyle::Fill,
            source_text: None,
            glyphs: vec![Glyph {
                id: 7,
                x: 0.0,
                y: 0.0,
            }],
            brush: Brush::Solid(peniko::Color::BLACK),
            composite: Composite::default(),
        }));
        a.draw(Draw::BlurredRoundedRect(BlurredRoundedRect {
            transform: Affine::IDENTITY,
            rect: Rect::new(0.0, 0.0, 4.0, 3.0),
            color: peniko::Color::BLACK,
            radius: 1.0,
            std_dev: 2.0,
            composite: Composite::default(),
        }));
        a.pop_group();
        a.pop_clip();
        assert_eq!(a.validate(), Ok(()));

        let mut b = Scene::new();
        replay(&a, &mut b);
        assert_eq!(a, b);
    }

    #[test]
    fn append_transformed_reserves_and_appends() {
        let mut source = Scene::new();
        source.draw(Draw::Fill {
            transform: Affine::translate((1.0, 2.0)),
            fill_rule: Fill::NonZero,
            brush: Brush::Solid(peniko::Color::WHITE),
            brush_transform: None,
            anti_aliasing: AntiAliasing::default(),
            shape: Geometry::Rect(Rect::new(0.0, 0.0, 3.0, 4.0)),
            composite: Composite::default(),
        });

        let mut dest = Scene::new();
        dest.reserve_like(&source);
        dest.append_transformed(&source, Affine::translate((5.0, 6.0)));

        assert_eq!(dest.commands().len(), 1);
        assert_eq!(
            dest.draw_op(DrawId(0)),
            &Draw::Fill {
                transform: Affine::translate((6.0, 8.0)),
                fill_rule: Fill::NonZero,
                brush: Brush::Solid(peniko::Color::WHITE),
                brush_transform: None,
                anti_aliasing: AntiAliasing::default(),
                shape: Geometry::Rect(Rect::new(0.0, 0.0, 3.0, 4.0)),
                composite: Composite::default(),
            }
        );
    }

    #[test]
    fn append_transformed_preserves_context_annotations() {
        let mut source = Scene::new();
        source.push_context(
            "toolbar/button",
            Some(SourceLocationRef::new("widgets.rs", 9, 2)),
        );
        source.draw(Draw::Fill {
            transform: Affine::translate((1.0, 2.0)),
            fill_rule: Fill::NonZero,
            brush: Brush::Solid(peniko::Color::WHITE),
            brush_transform: None,
            anti_aliasing: AntiAliasing::default(),
            shape: Geometry::Rect(Rect::new(0.0, 0.0, 3.0, 4.0)),
            composite: Composite::default(),
        });
        source.pop_context();

        let mut dest = Scene::new();
        dest.reserve_like(&source);
        dest.append_transformed(&source, Affine::translate((5.0, 6.0)));

        assert_eq!(
            dest.commands(),
            &[
                Command::PushContext(ContextId(0)),
                Command::Draw(DrawId(0)),
                Command::PopContext,
            ]
        );
        assert_eq!(dest.context(ContextId(0)).kind, ContextKind::Label);
        assert_eq!(
            dest.context(ContextId(0)).value,
            ContextValue::Str(LabelId(0))
        );
        assert_eq!(dest.label(LabelId(0)), "toolbar/button");
        let source = dest
            .context(ContextId(0))
            .source
            .as_ref()
            .expect("expected source location");
        assert_eq!(dest.file(source.file), "widgets.rs");
        assert_eq!(
            dest.draw_op(DrawId(0)),
            &Draw::Fill {
                transform: Affine::translate((6.0, 8.0)),
                fill_rule: Fill::NonZero,
                brush: Brush::Solid(peniko::Color::WHITE),
                brush_transform: None,
                anti_aliasing: AntiAliasing::default(),
                shape: Geometry::Rect(Rect::new(0.0, 0.0, 3.0, 4.0)),
                composite: Composite::default(),
            }
        );
    }

    #[test]
    fn validates_backdrop_filters_and_keeps_empty_foreground_groups() {
        let mut scene = Scene::new();
        crate::Painter::new(&mut scene).with_group(
            GroupRef::new().with_backdrop_filters(&[crate::Filter::blur(1.0)]),
            |_| {},
        );
        assert!(scene.validate().is_ok());
        assert!(scene.diagnose().is_empty());

        crate::Painter::new(&mut scene).with_group(
            GroupRef::new().with_backdrop_filters(&[crate::Filter::blur(f64::NAN)]),
            |_| {},
        );
        assert_eq!(
            scene.validate().unwrap_err().kind,
            ValidationErrorKind::InvalidFilter
        );
    }

    #[test]
    fn validate_rejects_invalid_nested_mask_scene() {
        let mut invalid_mask = Scene::new();
        invalid_mask.pop_clip();

        let mut scene = Scene::new();
        let mask = scene.define_mask(Mask::new(MaskMode::Alpha, invalid_mask));
        scene.push_group(Group {
            mask: Some(AppliedMask::new(mask)),
            ..Group::default()
        });
        scene.pop_group();

        assert_eq!(
            scene.validate(),
            Err(ValidationError::new(ValidationErrorKind::InvalidMask(
                Box::new(ValidationError::new(ValidationErrorKind::UnbalancedPopClip))
            )))
        );
    }

    #[test]
    fn validate_reports_a_missing_mask_in_context() {
        let mut scene = Scene::new();
        let mask = scene.define_mask(Mask::new(MaskMode::Alpha, Scene::new()));
        scene.clear();
        scene.push_context("panel", None);
        scene.push_group(Group {
            mask: Some(AppliedMask::new(mask)),
            ..Group::default()
        });
        scene.pop_group();
        scene.pop_context();

        let err = scene.validate().unwrap_err();
        assert_eq!(err.kind, ValidationErrorKind::UndefinedMask(mask));
        assert_eq!(
            err.contexts.as_slice(),
            &[ContextNote::from(ContextRef::label("panel", None))]
        );
    }

    #[test]
    fn validate_checks_each_application_of_a_shared_mask() {
        let mut scene = Scene::new();
        let mask = scene.define_mask(Mask::new(MaskMode::Alpha, Scene::new()));
        for transform in [Affine::IDENTITY, Affine::scale(f64::NAN)] {
            scene.push_group(Group {
                mask: Some(AppliedMask { mask, transform }),
                ..Group::default()
            });
            scene.pop_group();
        }
        assert_eq!(
            scene.validate().unwrap_err().kind,
            ValidationErrorKind::NonFinite {
                what: "Group::mask::transform"
            }
        );
    }

    #[test]
    fn validate_checks_unapplied_mask_definitions() {
        let mut invalid_mask = Scene::new();
        invalid_mask.pop_clip();

        let mut scene = Scene::new();
        scene.define_mask(Mask::new(MaskMode::Alpha, invalid_mask));

        assert_eq!(
            scene.validate().unwrap_err().kind,
            ValidationErrorKind::InvalidMask(Box::new(ValidationError::new(
                ValidationErrorKind::UnbalancedPopClip
            )))
        );
    }

    #[test]
    fn validate_checks_draw_payloads() {
        let mut scene = Scene::new();
        scene.draw(Draw::Fill {
            transform: Affine::translate((f64::NAN, 0.0)),
            fill_rule: Fill::NonZero,
            brush: Brush::Solid(peniko::Color::WHITE),
            brush_transform: None,
            anti_aliasing: AntiAliasing::default(),
            shape: Geometry::Rect(Rect::new(0.0, 0.0, 1.0, 1.0)),
            composite: Composite::default(),
        });
        assert_eq!(
            scene.validate(),
            Err(ValidationError::new(ValidationErrorKind::NonFinite {
                what: "Draw::Fill::transform"
            }))
        );

        let mut scene = Scene::new();
        scene.draw(Draw::Fill {
            transform: Affine::IDENTITY,
            fill_rule: Fill::NonZero,
            brush: Brush::Solid(peniko::Color::WHITE),
            brush_transform: None,
            anti_aliasing: AntiAliasing::default(),
            shape: Geometry::Rect(Rect::new(0.0, 0.0, 1.0, 1.0)),
            composite: Composite::new(peniko::BlendMode::default(), 2.0),
        });
        assert_eq!(
            scene.validate(),
            Err(ValidationError::new(ValidationErrorKind::InvalidAlpha {
                value: 2.0.into()
            }))
        );
    }

    #[test]
    fn replay_round_trip_preserves_context_annotations() {
        let mut source = Scene::new();
        source.push_context(
            "toolbar/button",
            Some(SourceLocationRef::new("widgets.rs", 12, 8)),
        );
        source.draw(Draw::Fill {
            transform: Affine::IDENTITY,
            fill_rule: Fill::NonZero,
            brush: Brush::Solid(peniko::Color::WHITE),
            brush_transform: None,
            anti_aliasing: AntiAliasing::default(),
            shape: Geometry::Rect(Rect::new(0.0, 0.0, 1.0, 1.0)),
            composite: Composite::default(),
        });
        source.pop_context();

        let mut replayed = Scene::new();
        replay(&source, &mut replayed);

        assert_eq!(source, replayed);
    }

    #[test]
    fn validate_reports_active_context_stack() {
        let mut scene = Scene::new();
        scene.push_context("window", None);
        scene.push_context(
            "toolbar/button",
            Some(SourceLocationRef::new("widgets.rs", 42, 9)),
        );
        scene.pop_clip();

        assert_eq!(
            scene.validate(),
            Err(ValidationError {
                kind: ValidationErrorKind::UnbalancedPopClip,
                contexts: vec![
                    ContextNote::from(ContextRef::label("window", None)),
                    ContextNote::from(ContextRef::label(
                        "toolbar/button",
                        Some(SourceLocationRef::new("widgets.rs", 42, 9))
                    )),
                ],
            })
        );
    }

    #[test]
    fn recording_groups_with_same_mask_ref_shares_one_mask_definition() {
        let mut mask_scene = Scene::new();
        mask_scene.draw(Draw::Fill {
            transform: Affine::IDENTITY,
            fill_rule: Fill::NonZero,
            brush: Brush::Solid(peniko::Color::WHITE),
            brush_transform: None,
            anti_aliasing: AntiAliasing::default(),
            shape: Geometry::Rect(Rect::new(0.0, 0.0, 4.0, 4.0)),
            composite: Composite::default(),
        });

        let mut scene = Scene::new();
        let mask = MaskRef::new(MaskMode::Alpha, &mask_scene);
        let group = GroupRef::new().with_mask(mask);

        PaintSink::push_group(&mut scene, group.clone());
        scene.pop_group();
        PaintSink::push_group(&mut scene, group);
        scene.pop_group();

        assert_eq!(scene.masks.len(), 1);
        let first = scene
            .group(GroupId(0))
            .mask
            .as_ref()
            .expect("expected mask")
            .mask;
        let second = scene
            .group(GroupId(1))
            .mask
            .as_ref()
            .expect("expected mask")
            .mask;
        assert_eq!(first, second);
        assert_eq!(
            first,
            scene.define_mask(Mask::new(MaskMode::Alpha, mask_scene.clone()))
        );

        // An equal drawing interpreted as luminance is a different definition.
        let mode = MaskMode::Luminance {
            color_space: crate::MaskColorSpace::Srgb,
        };
        let other = scene.define_mask(Mask::new(mode, mask_scene.clone()));
        assert_ne!(first, other);
        PaintSink::push_group(
            &mut scene,
            GroupRef::new().with_mask(MaskRef::new(mode, &mask_scene)),
        );
        scene.pop_group();
        assert_eq!(scene.masks.len(), 2);
        let mut copy = Scene::new();
        replay(&scene, &mut copy);
        assert_eq!(copy, scene);
    }

    #[test]
    fn append_transformed_prefixes_group_mask_transform() {
        let mut mask = Scene::new();
        mask.draw(Draw::Fill {
            transform: Affine::IDENTITY,
            fill_rule: Fill::NonZero,
            brush: Brush::Solid(peniko::Color::WHITE),
            brush_transform: None,
            anti_aliasing: AntiAliasing::default(),
            shape: Geometry::Rect(Rect::new(0.0, 0.0, 4.0, 4.0)),
            composite: Composite::default(),
        });
        let mut source = Scene::new();
        let mode = MaskMode::Luminance {
            color_space: crate::MaskColorSpace::Srgb,
        };
        let mask_id = source.define_mask(Mask::new(mode, mask));
        let group = Group {
            mask: Some(AppliedMask {
                mask: mask_id,
                transform: Affine::translate((1.0, 2.0)),
            }),
            ..Group::default()
        };
        source.push_group(group);
        source.draw(Draw::Fill {
            transform: Affine::IDENTITY,
            fill_rule: Fill::NonZero,
            brush: Brush::Solid(peniko::Color::BLACK),
            brush_transform: None,
            anti_aliasing: AntiAliasing::default(),
            shape: Geometry::Rect(Rect::new(1.0, 1.0, 3.0, 3.0)),
            composite: Composite::default(),
        });
        source.pop_group();

        let mut dest = Scene::new();
        dest.reserve_like(&source);
        dest.append_transformed(&source, Affine::translate((5.0, 6.0)));

        let group = dest.group(GroupId(0));
        let mask = group.mask.as_ref().expect("expected group mask");
        assert_eq!(mask.transform, Affine::translate((6.0, 8.0)));
        assert_eq!(dest.masks.len(), 1);
        assert_eq!(dest.mask(mask.mask).mode, mode);
    }
}
