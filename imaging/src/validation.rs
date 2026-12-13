// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Validate streaming paint commands and retained scenes.
//!
//! [`ValidatingSink`] checks paint commands before forwarding them to a backend.
//! [`crate::record::Scene::validate`] checks recorded commands with the same rules.
//! Both report a [`ValidationError`] with the context stack active at the first failure.
//!
//! Close clips and groups in reverse order of opening. Diagnostic contexts are independent
//! and may span visual boundaries. Renderers may impose additional feature constraints.
//!
//! Paint colors must have finite components in their own color space. Extended-range
//! components are supported. A CSS [missing component] in a gradient stop is represented
//! by the color's missing flag and a zero component, as in [`DynamicColor`].
//!
//! [missing component]: https://www.w3.org/TR/css-color-4/#missing
//! [`DynamicColor`]: peniko::color::DynamicColor
//!
//! ```rust
//! use imaging::{
//!     record,
//!     validation::{ValidatingSink, ValidationErrorKind},
//!     Composite, Painter,
//! };
//! use kurbo::Rect;
//! use peniko::{BlendMode, Color};
//!
//! let mut sink = ValidatingSink::new(record::Scene::new());
//!
//! {
//!     let mut painter = Painter::new(&mut sink);
//!     painter
//!         .fill(Rect::new(0.0, 0.0, 32.0, 32.0), Color::from_rgb8(0x20, 0x40, 0x80))
//!         .composite(Composite {
//!             blend: BlendMode::default(),
//!             alpha: f32::NAN,
//!         })
//!         .draw();
//! }
//!
//! let error = sink.finish().unwrap_err();
//! match error.kind {
//!     ValidationErrorKind::InvalidAlpha { value } => assert!(value.get().is_nan()),
//!     _ => panic!("unexpected validation error: {error}"),
//! }
//!
//! let (scene, first_error) = sink.into_inner();
//! assert!(scene.commands().is_empty());
//! assert_eq!(first_error, Some(error));
//! ```
//!
//! ```rust
//! use imaging::{
//!     record,
//!     validation::ValidatingSink,
//!     PaintSink, Painter,
//! };
//! use kurbo::Rect;
//! use peniko::Color;
//!
//! let backend_sink = record::Scene::new();
//! let mut validating = ValidatingSink::new(backend_sink);
//!
//! {
//!     let sink: &mut dyn PaintSink = &mut validating;
//!     let mut painter = Painter::new(sink);
//!     painter
//!         .fill(Rect::new(0.0, 0.0, 8.0, 8.0), Color::BLACK)
//!         .draw();
//! }
//!
//! assert_eq!(validating.finish(), Ok(()));
//!
//! let (scene, first_error) = validating.into_inner();
//! assert!(first_error.is_none());
//! assert_eq!(scene.commands().len(), 1);
//! ```

use alloc::{boxed::Box, vec::Vec};

use crate::BrushRef;
use crate::{
    AppliedMaskRef, BlurredRoundedRect, ClipRef, Composite, ContextRef, FillRef, Filter,
    GeometryRef, GlyphRunRef, GlyphStyle, GroupRef, PaintSink, StrokeRef,
    filter::{FilterEffectsRef, FilterGraph, FilterGraphError},
    paint::NullSink,
    record::{self, ContextNote, Glyph},
};
use kurbo::{Affine, BezPath, Rect, RoundedRect, Stroke, Vec2};

/// Decision returned by a [`ValidatingSink`] violation hook.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ValidationDecision {
    /// Continue forwarding commands to the wrapped sink.
    ///
    /// Invalid draws and pushes are still forwarded; stack underflows are never forwarded.
    Continue,
    /// Abort: stop forwarding commands and record the first validation error.
    Abort,
}

/// A validation failure, with the context stack active where it occurred.
///
/// Returned by [`crate::record::Scene::validate`] and [`ValidatingSink::finish`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidationError {
    /// What was invalid.
    pub kind: ValidationErrorKind,
    /// Enclosing context stack at the point of failure, outermost first.
    ///
    /// For an unclosed clip or group this is the context of its outermost unmatched push.
    /// For unclosed contexts this is the context stack still open at the end of the stream.
    pub contexts: Vec<ContextNote>,
}

impl ValidationError {
    /// Create an error with an empty context stack.
    #[must_use]
    pub const fn new(kind: ValidationErrorKind) -> Self {
        Self {
            kind,
            contexts: Vec::new(),
        }
    }
}

/// An observed `f32` stored in a validation error.
///
/// Equality compares the original bits. Two observations of the same NaN compare equal,
/// and different NaN payloads remain distinguishable.
#[derive(Copy, Clone, PartialEq, Eq)]
pub struct ReportedF32(u32);

impl ReportedF32 {
    /// Recover the original floating-point value, including its NaN payload.
    #[must_use]
    pub const fn get(self) -> f32 {
        f32::from_bits(self.0)
    }
}

impl From<f32> for ReportedF32 {
    fn from(value: f32) -> Self {
        Self(value.to_bits())
    }
}

impl core::fmt::Display for ReportedF32 {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Display::fmt(&self.get(), f)
    }
}

impl core::fmt::Debug for ReportedF32 {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(&self.get(), f)
    }
}

/// The rule a [`ValidationError`] reports as violated.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ValidationErrorKind {
    /// A value that must be finite was NaN or infinite.
    NonFinite {
        /// Short label describing what was invalid.
        what: &'static str,
    },
    /// A rectangle had inverted bounds.
    InvalidRect {
        /// Short label describing what was invalid.
        what: &'static str,
    },
    /// A rounded rectangle had negative radii.
    InvalidRoundedRect {
        /// Short label describing what was invalid.
        what: &'static str,
    },
    /// A composite alpha was not finite or outside `0..=1`.
    InvalidAlpha {
        /// The rejected composite alpha.
        value: ReportedF32,
    },
    /// A stroke style had invalid parameters.
    InvalidStroke,
    /// A filter's parameters were invalid under its filter transform.
    InvalidFilter,
    /// A filter graph was invalid under its filter transform.
    ///
    /// This includes an invalid scene retained by a [`crate::filter::FilterPrimitiveKind::Image`]
    /// primitive, reported as [`FilterGraphError::InvalidImage`].
    InvalidFilterGraph(FilterGraphError),
    /// A brush payload had invalid parameters.
    InvalidBrush {
        /// Short label describing what was invalid.
        what: &'static str,
    },
    /// A gradient has no color stops.
    EmptyGradientStops,
    /// A gradient stop offset was nonfinite or outside the normalized interval.
    #[non_exhaustive]
    InvalidGradientStopOffset {
        /// Zero-based index of the stop.
        stop: usize,
        /// The supplied offset. Accepted offsets are finite and in `0..=1`.
        offset: ReportedF32,
    },
    /// Two adjacent gradient stops had decreasing offsets.
    #[non_exhaustive]
    GradientStopsOutOfOrder {
        /// Zero-based index of the second stop in the pair.
        stop: usize,
        /// Offset of that stop.
        offset: ReportedF32,
        /// Offset of the immediately preceding stop.
        previous_offset: ReportedF32,
    },
    /// A gradient stop color contained a NaN or infinity.
    #[non_exhaustive]
    NonFiniteGradientStopColor {
        /// Zero-based index in the gradient's stop list.
        stop: usize,
        /// Zero-based index into the stop color's components. Index 3 is alpha.
        component: usize,
    },
    /// A glyph run had invalid parameters.
    InvalidGlyphRun {
        /// Short label describing what was invalid.
        what: &'static str,
    },
    /// A blurred rounded rect had invalid parameters.
    InvalidBlurredRoundedRect {
        /// Short label describing what was invalid.
        what: &'static str,
    },
    /// A group referenced a mask ID absent from this scene.
    UndefinedMask(record::MaskId),
    /// The scene of a group mask failed validation.
    ///
    /// The nested error carries the context stack inside the mask scene; the outer error carries
    /// the context stack where the masked group was pushed.
    InvalidMask(Box<ValidationError>),
    /// The pattern tile has a non-positive or non-finite extent.
    InvalidPatternTile,
    /// A pattern's recording failed validation in its own context.
    InvalidPattern(Box<ValidationError>),
    /// A context pop occurred without a matching push.
    UnbalancedPopContext,
    /// A clip pop occurred without a matching push.
    UnbalancedPopClip,
    /// A group pop occurred without a matching push.
    UnbalancedPopGroup,
    /// A clip pop would cross a group opened inside the clip.
    PopClipInsideGroup,
    /// A group pop would cross a clip opened inside the group.
    PopGroupInsideClip,
    /// The command stream ended with open contexts.
    UnclosedContexts {
        /// Remaining context depth.
        depth: u32,
    },
    /// The command stream ended with open clips.
    UnclosedClips {
        /// Remaining clip depth.
        depth: u32,
    },
    /// The command stream ended with open groups.
    UnclosedGroups {
        /// Remaining group depth.
        depth: u32,
    },
    /// A raster or external image brush has a zero width or height.
    InvalidImageDimensions {
        /// Image width in pixels.
        width: u32,
        /// Image height in pixels.
        height: u32,
    },
}

impl core::fmt::Display for ValidationErrorKind {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::NonFinite { what } => write!(f, "non-finite value in {what}"),
            Self::InvalidRect { what } => write!(f, "inverted rectangle in {what}"),
            Self::InvalidRoundedRect { what } => write!(f, "negative corner radius in {what}"),
            Self::InvalidAlpha { value } => {
                write!(f, "composite alpha {value} must be finite and in 0..=1")
            }
            Self::InvalidStroke => f.write_str("invalid stroke parameters"),
            Self::InvalidFilter => f.write_str("invalid filter parameters or transform"),
            Self::InvalidFilterGraph(error) => write!(f, "invalid filter graph: {error}"),
            Self::InvalidBrush { what } => write!(f, "invalid brush: {what}"),
            Self::EmptyGradientStops => f.write_str("gradient must have at least one color stop"),
            Self::InvalidGradientStopOffset { stop, offset } => {
                write!(
                    f,
                    "gradient stop[{stop}] offset {offset} must be finite and in 0..=1"
                )
            }
            Self::GradientStopsOutOfOrder {
                stop,
                offset,
                previous_offset,
            } => {
                let previous = stop.saturating_sub(1);
                write!(
                    f,
                    "gradient stop[{stop}] at {offset} precedes stop[{previous}] at {previous_offset}"
                )
            }
            Self::NonFiniteGradientStopColor { stop, component } => {
                write!(
                    f,
                    "gradient stop[{stop}] color component[{component}] is not finite"
                )
            }
            Self::InvalidGlyphRun { what } => write!(f, "invalid glyph run: {what}"),
            Self::InvalidBlurredRoundedRect { what } => {
                write!(f, "invalid blurred rounded rect: {what}")
            }
            Self::UndefinedMask(id) => write!(f, "undefined group mask {id:?}"),
            Self::InvalidPatternTile => {
                f.write_str("pattern tile requires positive finite dimensions")
            }
            Self::InvalidPattern(_) => f.write_str("pattern scene is invalid"),
            Self::InvalidMask(_) => f.write_str("group mask scene is invalid"),
            Self::UnbalancedPopContext => f.write_str("pop_context without matching push_context"),
            Self::UnbalancedPopClip => f.write_str("pop_clip without matching push_clip"),
            Self::PopClipInsideGroup => {
                f.write_str("pop_clip would cross a group, call pop_group first")
            }
            Self::PopGroupInsideClip => {
                f.write_str("pop_group would cross a clip, call pop_clip first")
            }
            Self::UnbalancedPopGroup => f.write_str("pop_group without matching push_group"),
            Self::UnclosedContexts { depth } => {
                write!(f, "stream ended with {depth} unclosed context(s)")
            }
            Self::UnclosedClips { depth } => {
                write!(f, "stream ended with {depth} unclosed clip(s)")
            }
            Self::UnclosedGroups { depth } => {
                write!(f, "stream ended with {depth} unclosed group(s)")
            }
            Self::InvalidImageDimensions { width, height } => {
                write!(
                    f,
                    "image brush dimensions must be nonzero, got {width} × {height}"
                )
            }
        }
    }
}

impl core::fmt::Display for ValidationError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "validation failed: {}", self.kind)?;
        for (index, note) in self.contexts.iter().enumerate() {
            f.write_str(if index == 0 { " in " } else { " > " })?;
            write!(f, "{note}")?;
            if let Some(source) = &note.source {
                write!(f, " ({}:{}:{})", source.file, source.line, source.column)?;
            }
        }
        Ok(())
    }
}

impl core::error::Error for ValidationError {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match &self.kind {
            ValidationErrorKind::InvalidMask(error)
            | ValidationErrorKind::InvalidPattern(error) => Some(error.as_ref()),
            ValidationErrorKind::InvalidFilterGraph(error) => Some(error),
            _ => None,
        }
    }
}

pub(crate) fn color_is_finite(color: &peniko::Color) -> bool {
    color.components.into_iter().all(f32::is_finite)
}

// Filter validity rule. Kept as a free function because it is the one rule that needs the
// combination of filter parameters and the group's filter transform.
pub(crate) fn filter_is_valid(filter: &Filter, transform: Affine) -> bool {
    let [a, b, c, d, ..] = transform.as_coeffs();
    let offset_is_valid = |dx: f64, dy: f64| {
        dx.is_finite()
            && dy.is_finite()
            && (a * dx + c * dy).is_finite()
            && (b * dx + d * dy).is_finite()
    };
    let blur_is_valid = |sx: f64, sy: f64| {
        sx.is_finite()
            && sy.is_finite()
            && sx >= 0.0
            && sy >= 0.0
            && Vec2::new(a * sx, c * sy).hypot().is_finite()
            && Vec2::new(b * sx, d * sy).hypot().is_finite()
    };
    match *filter {
        Filter::Flood { color } => color_is_finite(&color),
        Filter::ColorMatrix { coefficients } => coefficients.into_iter().all(f32::is_finite),
        Filter::Blur {
            std_deviation_x,
            std_deviation_y,
            ..
        } => blur_is_valid(std_deviation_x, std_deviation_y),
        Filter::DropShadow {
            dx,
            dy,
            std_deviation_x,
            std_deviation_y,
            color,
        } => {
            color_is_finite(&color)
                && offset_is_valid(dx, dy)
                && blur_is_valid(std_deviation_x, std_deviation_y)
        }
        Filter::Offset { dx, dy } => offset_is_valid(dx, dy),
    }
}

/// Check the command stream and each retained mask definition once.
pub(crate) fn validate_scene(scene: &record::Scene) -> Result<(), ValidationError> {
    let mut sink = ValidatingSink::new(NullSink);
    let mut checked_masks = alloc::vec![false; scene.masks().len()];
    for command in scene.commands() {
        if let record::Command::PushGroup(id) = command {
            let group = scene.group(*id);
            match group.try_as_ref_with(scene) {
                Ok(borrowed) => {
                    // Mask transforms belong to the application and are checked at every use.
                    let already_checked = group.mask.as_ref().is_some_and(|applied| {
                        core::mem::replace(&mut checked_masks[applied.mask.0 as usize], true)
                    });
                    sink.push_group_with_mask_state(borrowed, already_checked);
                }
                Err(id) => sink.note_error(ValidationErrorKind::UndefinedMask(id)),
            }
        } else {
            crate::paint::replay_command(scene, command, &mut sink);
        }
        if sink.first_error().is_some() {
            return sink.finish();
        }
    }
    sink.finish()?;
    for (mask, checked) in scene.masks().iter().zip(checked_masks) {
        if !checked {
            mask.scene.validate().map_err(|err| {
                ValidationError::new(ValidationErrorKind::InvalidMask(Box::new(err)))
            })?;
        }
    }
    Ok(())
}

/// Default violation hook for [`ValidatingSink`].
#[inline]
pub fn default_validation_hook(_: &ValidationError) -> ValidationDecision {
    ValidationDecision::Abort
}

// Only the outermost unmatched push can be reported by finish(). Its context is a
// prefix of the live context stack until a pop would remove part of that prefix.
#[derive(Debug, Default)]
struct OpenScopes {
    depth: u32,
    opening_context_depth: usize,
    saved_contexts: Option<Vec<ContextNote>>,
}

impl OpenScopes {
    fn push(&mut self, context_depth: usize) {
        if self.depth == 0 {
            self.opening_context_depth = context_depth;
        }
        self.depth += 1;
    }

    fn pop(&mut self) {
        self.depth -= 1;
        if self.depth == 0 {
            self.saved_contexts = None;
        }
    }

    fn before_context_pop(&mut self, contexts: &[ContextNote]) {
        if self.depth != 0 && self.opening_context_depth == contexts.len() {
            self.saved_contexts.get_or_insert_with(|| contexts.to_vec());
        }
    }

    fn opening_contexts<'a>(&'a self, contexts: &'a [ContextNote]) -> &'a [ContextNote] {
        self.saved_contexts
            .as_deref()
            .unwrap_or_else(|| &contexts[..self.opening_context_depth])
    }
}

/// A [`PaintSink`] wrapper that validates commands before forwarding them.
///
/// This type defines what valid `imaging` content is; see the [module docs](self) for the rules.
/// The usual flow is: create the backend sink, wrap it in `ValidatingSink`, paint through
/// [`crate::Painter`], call [`Self::finish`] to get the final validation result for the whole
/// stream, then unwrap the backend sink with [`Self::into_inner`] and finish or consume it
/// normally.
///
/// With the default hook, the first violation stops forwarding, so the wrapped sink only ever
/// receives a valid prefix of the stream (which may still have open contexts, clips, or groups).
#[derive(Debug)]
pub struct ValidatingSink<S, H = fn(&ValidationError) -> ValidationDecision> {
    inner: S,
    hook: H,
    first_error: Option<ValidationError>,
    aborted: bool,
    contexts: Vec<ContextNote>,
    clips: OpenScopes,
    groups: OpenScopes,
    // Each group saves the surrounding clip depth. Clip-only streams need no stack.
    group_clip_depths: Vec<u32>,
    glyphs: Vec<Glyph>,
}

impl<S> ValidatingSink<S> {
    /// Wrap a sink using the [`default_validation_hook`] (abort on first error).
    #[inline]
    pub fn new(inner: S) -> Self {
        Self::with_hook(inner, default_validation_hook)
    }
}

impl<S, H> ValidatingSink<S, H>
where
    H: FnMut(&ValidationError) -> ValidationDecision,
{
    /// Wrap a sink with a custom validation hook.
    #[inline]
    pub fn with_hook(inner: S, hook: H) -> Self {
        Self {
            inner,
            hook,
            first_error: None,
            aborted: false,
            contexts: Vec::new(),
            clips: OpenScopes::default(),
            groups: OpenScopes::default(),
            group_clip_depths: Vec::new(),
            glyphs: Vec::new(),
        }
    }

    /// Borrow the wrapped sink.
    #[inline]
    pub fn inner(&self) -> &S {
        &self.inner
    }

    /// Mutably borrow the wrapped sink.
    #[inline]
    pub fn inner_mut(&mut self) -> &mut S {
        &mut self.inner
    }

    /// Return the first validation error, if any.
    #[inline]
    pub fn first_error(&self) -> Option<&ValidationError> {
        self.first_error.as_ref()
    }

    /// Unwrap the sink, returning the inner sink and the first validation error (if any).
    #[inline]
    pub fn into_inner(self) -> (S, Option<ValidationError>) {
        (self.inner, self.first_error)
    }

    /// Return the final validation result for the stream.
    ///
    /// This checks end-of-stream context, clip, and group balance and also returns any earlier
    /// validation error recorded while forwarding commands.
    pub fn finish(&mut self) -> Result<(), ValidationError> {
        if let Some(err) = &self.first_error {
            return Err(err.clone());
        }
        let (kind, contexts) = if !self.contexts.is_empty() {
            let depth = u32::try_from(self.contexts.len()).unwrap_or(u32::MAX);
            (
                ValidationErrorKind::UnclosedContexts { depth },
                self.contexts.as_slice(),
            )
        } else if self.clips.depth != 0 {
            (
                ValidationErrorKind::UnclosedClips {
                    depth: self.clips.depth,
                },
                self.clips.opening_contexts(&self.contexts),
            )
        } else if self.groups.depth != 0 {
            (
                ValidationErrorKind::UnclosedGroups {
                    depth: self.groups.depth,
                },
                self.groups.opening_contexts(&self.contexts),
            )
        } else {
            return Ok(());
        };
        let err = ValidationError {
            kind,
            contexts: contexts.to_vec(),
        };
        self.first_error = Some(err.clone());
        Err(err)
    }

    fn note_error(&mut self, kind: ValidationErrorKind) {
        if self.first_error.is_none() {
            self.first_error = Some(ValidationError {
                kind,
                contexts: self.contexts.clone(),
            });
        }
    }

    /// Report a violation. Returns `true` when forwarding should stop.
    #[cold]
    fn violate(&mut self, kind: ValidationErrorKind) -> bool {
        let err = ValidationError {
            kind,
            contexts: self.contexts.clone(),
        };
        let decision = (self.hook)(&err);
        if self.first_error.is_none() {
            self.first_error = Some(err);
        }
        match decision {
            ValidationDecision::Continue => false,
            ValidationDecision::Abort => {
                self.aborted = true;
                true
            }
        }
    }

    /// Check one rule. Returns `true` when the command may still be forwarded.
    #[inline]
    fn check(&mut self, ok: bool, kind: impl FnOnce() -> ValidationErrorKind) -> bool {
        ok || !self.violate(kind())
    }

    fn validate_affine(&mut self, what: &'static str, xf: &Affine) -> bool {
        self.check(xf.is_finite(), || ValidationErrorKind::NonFinite { what })
    }

    fn validate_rect(&mut self, what: &'static str, rect: &Rect) -> bool {
        if !rect.is_finite() {
            return !self.violate(ValidationErrorKind::NonFinite { what });
        }
        self.check(rect.x0 <= rect.x1 && rect.y0 <= rect.y1, || {
            ValidationErrorKind::InvalidRect { what }
        })
    }

    fn validate_rounded_rect(&mut self, what: &'static str, rounded_rect: &RoundedRect) -> bool {
        if !rounded_rect.is_finite() {
            return !self.violate(ValidationErrorKind::NonFinite { what });
        }
        let radii = rounded_rect.radii();
        self.check(
            radii.top_left >= 0.0
                && radii.top_right >= 0.0
                && radii.bottom_right >= 0.0
                && radii.bottom_left >= 0.0,
            || ValidationErrorKind::InvalidRoundedRect { what },
        )
    }

    fn validate_path(&mut self, what: &'static str, path: &BezPath) -> bool {
        self.check(path.is_finite(), || ValidationErrorKind::NonFinite { what })
    }

    fn validate_geometry(&mut self, geometry: &GeometryRef<'_>) -> bool {
        match geometry {
            GeometryRef::Rect(rect) => self.validate_rect("Geometry::Rect", rect),
            GeometryRef::RoundedRect(rounded_rect) => {
                self.validate_rounded_rect("Geometry::RoundedRect", rounded_rect)
            }
            GeometryRef::Path(path) => self.validate_path("Geometry::Path", path),
            GeometryRef::OwnedPath(path) => self.validate_path("Geometry::Path", path),
        }
    }

    fn validate_stroke(&mut self, stroke: &Stroke) -> bool {
        let ok = stroke.width.is_finite()
            && stroke.width >= 0.0
            && stroke.miter_limit.is_finite()
            && stroke.dash_offset.is_finite()
            && stroke
                .dash_pattern
                .iter()
                .all(|value| value.is_finite() && *value >= 0.0);
        self.check(ok, || ValidationErrorKind::InvalidStroke)
    }

    fn validate_composite(&mut self, composite: &Composite) -> bool {
        // `contains` is false for NaN, so this also rejects non-finite alpha.
        self.check((0.0..=1.0).contains(&composite.alpha), || {
            ValidationErrorKind::InvalidAlpha {
                value: composite.alpha.into(),
            }
        })
    }

    fn validate_filter_graph(&mut self, graph: &FilterGraph, transform: Affine) -> bool {
        match graph.validate_transformed(transform) {
            Ok(()) => true,
            Err(error) => !self.violate(ValidationErrorKind::InvalidFilterGraph(error)),
        }
    }

    fn validate_brush(&mut self, brush: BrushRef<'_>) -> bool {
        match brush {
            BrushRef::Solid(color) => {
                self.check(color_is_finite(&color), || ValidationErrorKind::NonFinite {
                    what: "Brush::Solid::color",
                })
            }
            BrushRef::Pattern(pattern) => {
                let tile = pattern.tile();
                if !tile.is_finite()
                    || !tile.size().is_finite()
                    || tile.width() <= 0.
                    || tile.height() <= 0.
                {
                    return !self.violate(ValidationErrorKind::InvalidPatternTile);
                }
                match pattern.validation_error() {
                    None => true,
                    Some(error) => {
                        !self.violate(ValidationErrorKind::InvalidPattern(Box::new(error.clone())))
                    }
                }
            }
            BrushRef::Gradient(gradient) => self.validate_gradient(gradient),
            BrushRef::Image(image_brush) => self.validate_image_brush(image_brush),
        }
    }

    fn validate_gradient(&mut self, gradient: &peniko::Gradient) -> bool {
        if gradient.stops.is_empty() {
            return !self.violate(ValidationErrorKind::EmptyGradientStops);
        }
        for (index, stop) in gradient.stops.iter().enumerate() {
            if !stop.offset.is_finite() {
                return !self.violate(ValidationErrorKind::InvalidGradientStopOffset {
                    stop: index,
                    offset: stop.offset.into(),
                });
            }
            if let Some(component) = stop.color.components.iter().position(|v| !v.is_finite()) {
                return !self.violate(ValidationErrorKind::NonFiniteGradientStopColor {
                    stop: index,
                    component,
                });
            }
        }
        for (index, pair) in gradient.stops.windows(2).enumerate() {
            if pair[1].offset < pair[0].offset {
                return !self.violate(ValidationErrorKind::GradientStopsOutOfOrder {
                    stop: index + 1,
                    offset: pair[1].offset.into(),
                    previous_offset: pair[0].offset.into(),
                });
            }
        }
        for (index, stop) in gradient.stops.iter().enumerate() {
            if !(0.0..=1.0).contains(&stop.offset) {
                return !self.violate(ValidationErrorKind::InvalidGradientStopOffset {
                    stop: index,
                    offset: stop.offset.into(),
                });
            }
        }

        let kind_ok = match &gradient.kind {
            peniko::GradientKind::Linear(line) => {
                line.start.x.is_finite()
                    && line.start.y.is_finite()
                    && line.end.x.is_finite()
                    && line.end.y.is_finite()
            }
            peniko::GradientKind::Radial(radial) => {
                radial.start_center.x.is_finite()
                    && radial.start_center.y.is_finite()
                    && radial.end_center.x.is_finite()
                    && radial.end_center.y.is_finite()
                    && radial.start_radius.is_finite()
                    && radial.start_radius >= 0.0
                    && radial.end_radius.is_finite()
                    && radial.end_radius >= 0.0
            }
            peniko::GradientKind::Sweep(sweep) => {
                sweep.center.x.is_finite()
                    && sweep.center.y.is_finite()
                    && sweep.start_angle.is_finite()
                    && sweep.end_angle.is_finite()
            }
        };
        self.check(kind_ok, || ValidationErrorKind::InvalidBrush {
            what: "Brush::Gradient::kind",
        })
    }

    fn validate_image_brush(&mut self, image_brush: crate::ImageBrushRef<'_>) -> bool {
        let invalid = |what| ValidationErrorKind::InvalidBrush { what };
        if !(image_brush.sampler.alpha.is_finite() && image_brush.sampler.alpha >= 0.0) {
            return !self.violate(invalid("Brush::Image::alpha"));
        }

        let width = image_brush.image.width();
        let height = image_brush.image.height();
        if width == 0 || height == 0 {
            return !self.violate(ValidationErrorKind::InvalidImageDimensions { width, height });
        }
        let crate::ImageRef::Raster(image) = image_brush.image else {
            return true;
        };
        self.check(
            image
                .format
                .size_in_bytes(image.width, image.height)
                .is_some_and(|expected| expected == image.data.len()),
            || invalid("Brush::Image::data_len"),
        )
    }

    fn validate_glyph_run(&mut self, glyph_run: &GlyphRunRef<'_>, glyphs: &[Glyph]) -> bool {
        let invalid = |what| ValidationErrorKind::InvalidGlyphRun { what };
        self.validate_affine("GlyphRun::transform", &glyph_run.transform)
            && glyph_run.glyph_transform.as_ref().is_none_or(|transform| {
                self.validate_affine("GlyphRun::glyph_transform", transform)
            })
            && glyph_run.brush_transform.as_ref().is_none_or(|transform| {
                self.validate_affine("GlyphRun::brush_transform", transform)
            })
            && self.check(
                glyph_run.font_size.is_finite() && glyph_run.font_size >= 0.0,
                || invalid("GlyphRun::font_size"),
            )
            && self.check(
                glyph_run.font_embolden.is_finite()
                    && glyph_run.font_embolden.x >= 0.0
                    && glyph_run.font_embolden.y >= 0.0,
                || invalid("GlyphRun::font_embolden"),
            )
            && self.check(
                glyphs
                    .iter()
                    .all(|glyph| glyph.x.is_finite() && glyph.y.is_finite()),
                || invalid("GlyphRun::glyphs"),
            )
            && self.check(
                glyph_run
                    .source_text
                    .is_none_or(|source| source.mapped_clusters(glyphs.len()).is_some()),
                || invalid("GlyphRun::source_text"),
            )
            && self.validate_brush(glyph_run.brush)
            && match glyph_run.style {
                GlyphStyle::Fill => true,
                GlyphStyle::Stroke(stroke) => self.validate_stroke(stroke),
            }
            && self.validate_composite(&glyph_run.composite)
    }

    fn validate_blurred_rounded_rect(&mut self, draw: &BlurredRoundedRect) -> bool {
        let invalid = |what| ValidationErrorKind::InvalidBlurredRoundedRect { what };
        self.validate_affine("BlurredRoundedRect::transform", &draw.transform)
            && self.validate_rect("BlurredRoundedRect::rect", &draw.rect)
            && self.validate_composite(&draw.composite)
            && self.check(draw.radius.is_finite() && draw.radius >= 0.0, || {
                invalid("BlurredRoundedRect::radius")
            })
            && self.check(draw.std_dev.is_finite() && draw.std_dev >= 0.0, || {
                invalid("BlurredRoundedRect::std_dev")
            })
            && self.check(color_is_finite(&draw.color), || {
                ValidationErrorKind::NonFinite {
                    what: "BlurredRoundedRect::color",
                }
            })
    }

    fn validate_clip(&mut self, clip: &ClipRef<'_>, transform_name: &'static str) -> bool {
        match clip {
            ClipRef::Fill {
                transform, shape, ..
            } => self.validate_affine(transform_name, transform) && self.validate_geometry(shape),
            ClipRef::Stroke {
                transform,
                shape,
                stroke,
            } => {
                self.validate_affine(transform_name, transform)
                    && self.validate_geometry(shape)
                    && self.validate_stroke(stroke)
            }
        }
    }

    fn validate_group_mask(&mut self, mask: &AppliedMaskRef<'_>, already_checked: bool) -> bool {
        self.validate_affine("Group::mask::transform", &mask.transform)
            && (already_checked
                || match mask.mask.scene.validate() {
                    Ok(()) => true,
                    Err(err) => !self.violate(ValidationErrorKind::InvalidMask(Box::new(err))),
                })
    }

    fn validate_group(&mut self, group: &GroupRef<'_>, mask_scene_checked: bool) -> bool {
        self.validate_composite(&group.composite)
            && self.validate_affine("Group::filter_transform", &group.filter_transform)
            && group
                .clip
                .as_ref()
                .is_none_or(|clip| self.validate_clip(clip, "Group::clip::transform"))
            && group
                .mask
                .as_ref()
                .is_none_or(|mask| self.validate_group_mask(mask, mask_scene_checked))
            && group.backdrop_filters.iter().all(|filter| {
                self.check(filter_is_valid(filter, group.filter_transform), || {
                    ValidationErrorKind::InvalidFilter
                })
            })
            && match group.filters {
                FilterEffectsRef::Chain(filters) => filters.iter().all(|filter| {
                    self.check(filter_is_valid(filter, group.filter_transform), || {
                        ValidationErrorKind::InvalidFilter
                    })
                }),
                FilterEffectsRef::Graph(graph) => {
                    self.validate_filter_graph(graph, group.filter_transform)
                }
            }
    }
    fn push_group_with_mask_state(&mut self, group: GroupRef<'_>, mask_scene_checked: bool)
    where
        S: PaintSink,
    {
        if self.aborted || !self.validate_group(&group, mask_scene_checked) {
            return;
        }
        self.groups.push(self.contexts.len());
        self.group_clip_depths.push(self.clips.depth);
        self.inner.push_group(group);
    }
}

impl<S, H> PaintSink for ValidatingSink<S, H>
where
    S: PaintSink,
    H: FnMut(&ValidationError) -> ValidationDecision,
{
    fn push_context(&mut self, context: ContextRef<'_>) {
        if self.aborted {
            return;
        }
        self.contexts.push(context.into());
        self.inner.push_context(context);
    }

    fn pop_context(&mut self) {
        if self.aborted {
            return;
        }
        if self.contexts.is_empty() {
            let _ = self.violate(ValidationErrorKind::UnbalancedPopContext);
            return;
        }
        self.clips.before_context_pop(&self.contexts);
        self.groups.before_context_pop(&self.contexts);
        self.contexts.pop();
        self.inner.pop_context();
    }

    fn push_clip(&mut self, clip: ClipRef<'_>) {
        if self.aborted || !self.validate_clip(&clip, "Clip::transform") {
            return;
        }
        self.clips.push(self.contexts.len());
        self.inner.push_clip(clip);
    }

    fn pop_clip(&mut self) {
        if self.aborted {
            return;
        }
        if self.clips.depth == 0 {
            let _ = self.violate(ValidationErrorKind::UnbalancedPopClip);
            return;
        }
        if self.group_clip_depths.last() == Some(&self.clips.depth) {
            let _ = self.violate(ValidationErrorKind::PopClipInsideGroup);
            return;
        }
        self.clips.pop();
        self.inner.pop_clip();
    }

    fn push_group(&mut self, group: GroupRef<'_>) {
        self.push_group_with_mask_state(group, false);
    }

    fn pop_group(&mut self) {
        if self.aborted {
            return;
        }
        let Some(&surrounding) = self.group_clip_depths.last() else {
            let _ = self.violate(ValidationErrorKind::UnbalancedPopGroup);
            return;
        };
        if self.clips.depth != surrounding {
            let _ = self.violate(ValidationErrorKind::PopGroupInsideClip);
            return;
        }
        self.group_clip_depths.pop();
        self.groups.pop();
        self.inner.pop_group();
    }

    fn fill(&mut self, draw: FillRef<'_>) {
        if self.aborted {
            return;
        }
        let ok = self.validate_affine("Draw::Fill::transform", &draw.transform)
            && self.validate_brush(draw.brush)
            && draw
                .brush_transform
                .as_ref()
                .is_none_or(|xf| self.validate_affine("Draw::Fill::brush_transform", xf))
            && self.validate_geometry(&draw.shape)
            && self.validate_composite(&draw.composite);
        if ok {
            self.inner.fill(draw);
        }
    }

    fn stroke(&mut self, draw: StrokeRef<'_>) {
        if self.aborted {
            return;
        }
        let ok = self.validate_affine("Draw::Stroke::transform", &draw.transform)
            && self.validate_brush(draw.brush)
            && draw
                .brush_transform
                .as_ref()
                .is_none_or(|xf| self.validate_affine("Draw::Stroke::brush_transform", xf))
            && self.validate_stroke(draw.stroke)
            && self.validate_geometry(&draw.shape)
            && self.validate_composite(&draw.composite);
        if ok {
            self.inner.stroke(draw);
        }
    }

    fn glyph_run(&mut self, draw: GlyphRunRef<'_>, glyphs: &mut dyn Iterator<Item = Glyph>) {
        if self.aborted {
            return;
        }
        // Glyphs must be checked before the inner sink consumes them. Buffer them in a reusable
        // scratch vector so steady-state glyph runs do not allocate.
        let mut buffered = core::mem::take(&mut self.glyphs);
        buffered.clear();
        buffered.extend(glyphs);
        if self.validate_glyph_run(&draw, &buffered) {
            self.inner.glyph_run(draw, &mut buffered.iter().copied());
        }
        self.glyphs = buffered;
    }

    fn blurred_rounded_rect(&mut self, draw: BlurredRoundedRect) {
        if self.aborted || !self.validate_blurred_rounded_rect(&draw) {
            return;
        }
        self.inner.blurred_rounded_rect(draw);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ClipRef, Composite, FillRef, GlyphRunRef, MaskMode, MaskRef, SourceLocationRef,
        record::{Geometry, Glyph, Scene},
    };
    use alloc::sync::Arc;
    use alloc::vec;
    use kurbo::Rect;
    use peniko::{
        Blob, Brush, Color, FontData, ImageAlphaType, ImageBrush, ImageData, ImageFormat,
    };

    fn first_kind<S, H>(sink: &ValidatingSink<S, H>) -> Option<&ValidationErrorKind>
    where
        H: FnMut(&ValidationError) -> ValidationDecision,
    {
        sink.first_error().map(|err| &err.kind)
    }

    #[test]
    fn group_filter_transform_must_be_finite() {
        let mut sink = ValidatingSink::new(Scene::new());
        sink.push_group(GroupRef::new().with_filter_transform(Affine::scale(f64::NAN)));
        assert!(matches!(
            first_kind(&sink),
            Some(ValidationErrorKind::NonFinite { .. })
        ));
        assert!(sink.inner().commands().is_empty());
    }

    #[test]
    fn invalid_filters_are_rejected_before_forwarding() {
        for (filter, transform) in [
            (Filter::blur(-1.0), Affine::IDENTITY),
            (Filter::blur(f64::NAN), Affine::IDENTITY),
            (Filter::offset(f64::INFINITY, 0.0), Affine::IDENTITY),
            (Filter::blur(f64::MAX), Affine::scale(2.0)),
            (Filter::offset(f64::MAX, 0.0), Affine::scale(2.0)),
            // Check numeric validity even when the kernel is not axis-aligned.
            (
                Filter::blur(2.0),
                Affine::new([f64::MAX, 1.0, 1.0, 1.0, 0.0, 0.0]),
            ),
        ] {
            let mut sink = ValidatingSink::new(Scene::new());
            sink.push_group(
                GroupRef::new()
                    .with_filters(&[filter])
                    .with_filter_transform(transform),
            );
            assert_eq!(first_kind(&sink), Some(&ValidationErrorKind::InvalidFilter));
            assert!(sink.inner().commands().is_empty());

            let mut scene = Scene::new();
            PaintSink::push_group(
                &mut scene,
                GroupRef::new()
                    .with_filters(&[filter])
                    .with_filter_transform(transform),
            );
            PaintSink::pop_group(&mut scene);
            assert_eq!(
                scene.validate(),
                Err(ValidationError::new(ValidationErrorKind::InvalidFilter))
            );
        }
    }

    #[test]
    fn filter_validation_does_not_impose_backend_limits() {
        let filters = [
            Filter::blur(f64::from(f32::MAX)),
            Filter::offset(f64::from(f32::MAX), 0.0),
        ];
        let mut sink = ValidatingSink::new(Scene::new());
        sink.push_group(
            GroupRef::new()
                .with_filters(&filters)
                .with_filter_transform(Affine::scale(2.0)),
        );
        sink.pop_group();
        assert_eq!(sink.finish(), Ok(()));
        assert_eq!(sink.inner().commands().len(), 2);
        assert_eq!(sink.inner().validate(), Ok(()));
    }

    #[test]
    fn validating_sink_records_nan_and_aborts_by_default() {
        let inner = Scene::new();
        let mut sink = ValidatingSink::new(inner);
        let paint = Brush::default();
        sink.fill(
            FillRef::new(Geometry::Rect(Rect::new(0.0, 0.0, 1.0, 1.0)), &paint)
                .transform(Affine::translate((f64::NAN, 0.0))),
        );
        assert!(matches!(
            first_kind(&sink),
            Some(ValidationErrorKind::NonFinite { .. })
        ));
        assert!(sink.inner().commands().is_empty());
        assert!(matches!(
            sink.finish().map_err(|err| err.kind),
            Err(ValidationErrorKind::NonFinite { .. })
        ));
    }

    #[test]
    fn validating_sink_hook_can_continue() {
        let inner = Scene::new();
        let mut sink = ValidatingSink::with_hook(inner, |_err| ValidationDecision::Continue);
        let paint = Brush::default();
        sink.fill(
            FillRef::new(Geometry::Rect(Rect::new(0.0, 0.0, 1.0, 1.0)), &paint)
                .transform(Affine::translate((f64::NAN, 0.0))),
        );
        assert!(sink.first_error().is_some());
        assert_eq!(sink.inner().commands().len(), 1);
        assert!(matches!(
            sink.finish().map_err(|err| err.kind),
            Err(ValidationErrorKind::NonFinite { .. })
        ));
    }

    #[test]
    fn finish_catches_unclosed_stacks() {
        let inner = Scene::new();
        let mut sink = ValidatingSink::new(inner);
        sink.push_clip(ClipRef::fill(Geometry::Rect(Rect::new(0.0, 0.0, 1.0, 1.0))));
        let expected = ValidationError::new(ValidationErrorKind::UnclosedClips { depth: 1 });
        assert_eq!(sink.finish(), Err(expected.clone()));
        assert_eq!(sink.first_error(), Some(&expected));
    }

    #[test]
    fn unclosed_scopes_report_the_outermost_unmatched_opening_context() {
        let rect = Rect::new(0.0, 0.0, 8.0, 8.0);
        for (leave_clip, expected_kind) in [
            (true, ValidationErrorKind::UnclosedClips { depth: 2 }),
            (false, ValidationErrorKind::UnclosedGroups { depth: 2 }),
        ] {
            let mut sink = ValidatingSink::new(Scene::new());
            let opener = ContextRef::widget(42, Some(SourceLocationRef::new("widget.rs", 5, 7)));
            let phase = ContextRef::named_str("phase", "paint", None);
            sink.push_context(opener);
            sink.push_context(phase);
            if leave_clip {
                sink.push_clip(ClipRef::fill(rect));
                sink.push_group(GroupRef::new());
            } else {
                sink.push_group(GroupRef::new());
                sink.push_clip(ClipRef::fill(rect));
            }
            sink.pop_context();
            sink.pop_context();

            sink.push_context(ContextRef::widget(99, None));
            sink.push_context(ContextRef::named_str("phase", "post_paint", None));
            if leave_clip {
                sink.pop_group();
                sink.push_clip(ClipRef::fill(rect));
            } else {
                sink.pop_clip();
                sink.push_group(GroupRef::new());
            }
            sink.pop_context();
            sink.pop_context();

            let mut frame = Scene::new();
            frame.append_transformed(sink.inner(), Affine::translate((4.0, 4.0)));
            let error = sink.finish().unwrap_err();
            assert_eq!(error.kind, expected_kind);
            assert_eq!(
                alloc::format!("{error}"),
                alloc::format!(
                    "validation failed: {expected_kind} in widget=42 (widget.rs:5:7) > phase=paint"
                ),
            );
            assert_eq!(frame.validate(), Err(error));
        }
    }

    #[test]
    fn finish_returns_first_error_even_if_stacks_are_balanced() {
        let inner = Scene::new();
        let mut sink = ValidatingSink::new(inner);
        let paint = Brush::default();
        sink.fill(
            FillRef::new(Geometry::Rect(Rect::new(0.0, 0.0, 1.0, 1.0)), &paint)
                .transform(Affine::translate((f64::NAN, 0.0))),
        );

        assert!(matches!(
            sink.finish().map_err(|err| err.kind),
            Err(ValidationErrorKind::NonFinite { .. })
        ));
    }

    #[test]
    fn contexts_are_forwarded_and_attached_to_errors() {
        let mut sink = ValidatingSink::new(Scene::new());
        sink.push_context(ContextRef::label(
            "toolbar",
            Some(SourceLocationRef::new("widgets.rs", 3, 7)),
        ));
        sink.push_context(ContextRef::widget(42, None));
        sink.pop_context();
        sink.push_context(ContextRef::named_str("slot-kind", "icon", None));
        sink.pop_clip();

        assert_eq!(
            sink.first_error(),
            Some(&ValidationError {
                kind: ValidationErrorKind::UnbalancedPopClip,
                contexts: vec![
                    ContextNote::from(ContextRef::label(
                        "toolbar",
                        Some(SourceLocationRef::new("widgets.rs", 3, 7))
                    )),
                    ContextNote::from(ContextRef::named_str("slot-kind", "icon", None)),
                ],
            })
        );
        // Contexts reach the wrapped sink; the invalid pop does not.
        assert_eq!(sink.inner().commands().len(), 4);
    }

    #[test]
    fn unbalanced_and_unclosed_contexts_are_rejected() {
        let mut sink = ValidatingSink::new(Scene::new());
        sink.pop_context();
        assert_eq!(
            sink.finish(),
            Err(ValidationError::new(
                ValidationErrorKind::UnbalancedPopContext
            ))
        );

        let mut sink = ValidatingSink::new(Scene::new());
        sink.push_context(ContextRef::label("open", None));
        assert_eq!(
            sink.finish().map_err(|err| err.kind),
            Err(ValidationErrorKind::UnclosedContexts { depth: 1 })
        );
    }

    #[test]
    fn crossed_pops_are_diagnosed_without_corrupting_the_forwarded_stream() {
        let mut errors = Vec::new();
        let mut sink = ValidatingSink::with_hook(Scene::new(), |error| {
            errors.push(error.clone());
            ValidationDecision::Continue
        });
        let clip = ClipRef::fill(Rect::new(0.0, 0.0, 1.0, 1.0));
        sink.push_clip(clip.clone());
        sink.push_group(GroupRef::new());
        let context = ContextRef::label("selection", None);
        sink.push_context(context);
        sink.pop_clip(); // crosses the group
        sink.push_clip(clip);
        sink.pop_group(); // crosses the inner clip
        sink.pop_clip();
        sink.pop_group();
        sink.pop_context();
        sink.pop_clip();
        assert_eq!(sink.into_inner().0.validate(), Ok(()));
        assert_eq!(errors.len(), 2);
        assert_eq!(errors[0].kind, ValidationErrorKind::PopClipInsideGroup);
        assert_eq!(errors[1].kind, ValidationErrorKind::PopGroupInsideClip);
        assert_eq!(errors[0].contexts, [ContextNote::from(context)]);
        assert_eq!(errors[1].contexts, errors[0].contexts);
    }

    #[test]
    fn invalid_mask_scene_reports_nested_error() {
        let mut mask = Scene::new();
        mask.push_context("mask", None);
        mask.pop_group();
        mask.pop_context();

        let mut sink = ValidatingSink::new(Scene::new());
        sink.push_context(ContextRef::label("outer", None));
        sink.push_group(GroupRef::new().with_mask(MaskRef::new(MaskMode::Alpha, &mask)));

        let nested = ValidationError {
            kind: ValidationErrorKind::UnbalancedPopGroup,
            contexts: vec![ContextNote::from(ContextRef::label("mask", None))],
        };
        assert_eq!(
            sink.first_error(),
            Some(&ValidationError {
                kind: ValidationErrorKind::InvalidMask(Box::new(nested)),
                contexts: vec![ContextNote::from(ContextRef::label("outer", None))],
            })
        );
    }

    #[test]
    fn glyph_runs_validate_positions_and_font_size() {
        let inner = Scene::new();
        let mut sink = ValidatingSink::new(inner);
        let font = FontData::new(Blob::new(Arc::new([0_u8, 1_u8, 2_u8, 3_u8])), 0);
        let glyphs = vec![Glyph {
            id: 1,
            x: 0.0,
            y: f32::NAN,
        }];
        let paint = Brush::Solid(Color::BLACK);
        sink.glyph_run(
            GlyphRunRef {
                source_text: None,
                font: &font,
                transform: Affine::IDENTITY,
                glyph_transform: None,
                brush_transform: None,
                anti_aliasing: crate::AntiAliasing::Enabled,
                font_size: -1.0,
                font_embolden: Vec2::ZERO,
                pixel_snap: crate::GlyphPixelSnap::None,
                normalized_coords: &[],
                style: GlyphStyle::Fill,
                brush: (&paint).into(),
                composite: Composite::default(),
            },
            &mut glyphs.into_iter(),
        );
        assert_eq!(
            first_kind(&sink),
            Some(&ValidationErrorKind::InvalidGlyphRun {
                what: "GlyphRun::font_size",
            })
        );
    }

    #[test]
    fn glyph_runs_forward_buffered_glyphs() {
        let mut sink = ValidatingSink::new(Scene::new());
        let font = FontData::new(Blob::new(Arc::new([0_u8; 4])), 0);
        let glyphs = [
            Glyph {
                id: 1,
                x: 0.0,
                y: 0.0,
            },
            Glyph {
                id: 2,
                x: 4.0,
                y: 0.0,
            },
        ];
        for _ in 0..2 {
            sink.glyph_run(
                GlyphRunRef::new(&font, GlyphStyle::Fill, Color::BLACK),
                &mut glyphs.iter().copied(),
            );
        }
        assert_eq!(sink.finish(), Ok(()));
        let scene = sink.inner();
        assert_eq!(scene.commands().len(), 2);
        for id in 0..2 {
            let record::Draw::GlyphRun(run) = scene.draw_op(record::DrawId(id)) else {
                panic!("expected glyph run");
            };
            assert_eq!(run.glyphs, glyphs);
        }
    }

    #[test]
    fn glyph_runs_validate_embolden() {
        let font = FontData::new(Blob::new(Arc::new([0_u8; 4])), 0);
        for amount in [
            Vec2::new(-1.0, 0.0),
            Vec2::new(0.0, -1.0),
            Vec2::new(f64::NAN, 0.0),
            Vec2::new(0.0, f64::INFINITY),
        ] {
            let mut sink = ValidatingSink::new(Scene::new());
            let mut run = GlyphRunRef::new(&font, GlyphStyle::Fill, Color::BLACK);
            run.font_embolden = amount;
            sink.glyph_run(run, &mut core::iter::empty());
            assert_eq!(
                first_kind(&sink),
                Some(&ValidationErrorKind::InvalidGlyphRun {
                    what: "GlyphRun::font_embolden",
                })
            );
        }
    }

    #[test]
    fn glyph_runs_validate_brush_transform() {
        let inner = Scene::new();
        let mut sink = ValidatingSink::new(inner);
        let font = FontData::new(Blob::new(Arc::new([0_u8, 1_u8, 2_u8, 3_u8])), 0);
        let glyphs = vec![Glyph {
            id: 1,
            x: 0.0,
            y: 0.0,
        }];
        let paint = Brush::Solid(Color::BLACK);
        sink.glyph_run(
            GlyphRunRef::new(&font, GlyphStyle::Fill, &paint)
                .brush_transform(Some(Affine::translate((f64::NAN, 0.0)))),
            &mut glyphs.into_iter(),
        );

        assert_eq!(
            first_kind(&sink),
            Some(&ValidationErrorKind::NonFinite {
                what: "GlyphRun::brush_transform"
            })
        );
    }

    #[test]
    fn blurred_rounded_rect_validates_sigma() {
        let inner = Scene::new();
        let mut sink = ValidatingSink::new(inner);
        sink.blurred_rounded_rect(BlurredRoundedRect {
            transform: Affine::IDENTITY,
            rect: Rect::new(0.0, 0.0, 10.0, 10.0),
            color: Color::BLACK,
            radius: 4.0,
            std_dev: -1.0,
            composite: Composite::default(),
        });
        assert_eq!(
            first_kind(&sink),
            Some(&ValidationErrorKind::InvalidBlurredRoundedRect {
                what: "BlurredRoundedRect::std_dev",
            })
        );
    }

    #[test]
    fn image_brushes_validate_byte_length() {
        let inner = Scene::new();
        let mut sink = ValidatingSink::new(inner);
        let paint = Brush::Image(ImageBrush::new(ImageData {
            data: Blob::from(vec![0_u8; 3]),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width: 1,
            height: 1,
        }));
        sink.fill(FillRef::new(
            Geometry::Rect(Rect::new(0.0, 0.0, 10.0, 10.0)),
            &paint,
        ));
        assert_eq!(
            first_kind(&sink),
            Some(&ValidationErrorKind::InvalidBrush {
                what: "Brush::Image::data_len",
            })
        );
    }

    #[test]
    fn image_dimensions_must_be_nonzero_for_raster_and_external_brushes() {
        for (width, height) in [(0, 5), (7, 0), (0, 0), (1, 1)] {
            let raster = ImageData {
                width,
                height,
                format: ImageFormat::Rgba8,
                alpha_type: ImageAlphaType::Alpha,
                data: Blob::from(vec![0; (width * height * 4) as usize]),
            };
            let external = crate::ExternalImage::new(width, height, ImageAlphaType::Alpha);
            for image in [crate::Image::from(raster), external.into()] {
                let mut scene = Scene::new();
                crate::Painter::new(&mut scene).draw_image(&image, Affine::IDENTITY);
                let mut stream = ValidatingSink::new(Scene::new());
                crate::Painter::new(&mut stream).draw_image(&image, Affine::IDENTITY);
                let retained = scene.validate();
                assert_eq!(stream.finish(), retained);
                if width == 0 || height == 0 {
                    let error = retained.unwrap_err();
                    assert_eq!(
                        error.kind,
                        ValidationErrorKind::InvalidImageDimensions { width, height }
                    );
                    assert_eq!(
                        alloc::format!("{error}"),
                        alloc::format!(
                            "validation failed: image brush dimensions must be nonzero, got {width} × {height}"
                        )
                    );
                    assert!(stream.inner().is_empty());
                } else {
                    retained.unwrap();
                }
            }
        }
    }

    #[test]
    fn display_includes_context_stack() {
        let err = ValidationError {
            kind: ValidationErrorKind::InvalidAlpha { value: 1.25.into() },
            contexts: vec![
                ContextNote::from(ContextRef::label("window", None)),
                ContextNote::from(ContextRef::label(
                    "button",
                    Some(SourceLocationRef::new("widgets.rs", 4, 2)),
                )),
            ],
        };
        assert_eq!(
            alloc::format!("{err}"),
            "validation failed: composite alpha 1.25 must be finite and in 0..=1 \
             in window > button (widgets.rs:4:2)"
        );
    }
}
