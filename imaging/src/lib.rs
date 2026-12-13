// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Draw and render 2D graphics across CPU and GPU backends.
//!
//! Use the same drawing API with renderer crates for Skia, Vello, and tiny-skia. Stream
//! borrowed commands into a renderer with [`Painter`] and [`PaintSink`], or retain a
//! [`record::Scene`] for validation, diagnostics, and replay.
//!
//! Start with [`guide::learning_path`] for runnable examples. Use [`guide::backends`] to
//! choose a renderer and [`guide::mental_model`] to understand the command stream.
//!
//! The root of the crate is intentionally focused on the streaming surface and the shared drawing
//! vocabulary. Retained scene data and low-level recording payloads live under [`record`].
//!
//! Optional scoped context annotations can be attached during painting with
//! [`Painter::with_context`], [`Painter::with_context_ref`], or the [`with_context!`] macro.
//! Recorded scenes intern context strings and file names only when contexts are actually emitted,
//! so structured context values like widget IDs or child indices do not require eager string
//! formatting on the hot path.
//!
//! # Painting
//!
//! Use [`Painter`] when you want to stream commands directly into a renderer, backend-native
//! recorder, validator, or any other [`PaintSink`] implementation without first constructing owned
//! retained payloads.
//!
//! ```rust
//! use imaging::{Painter, kurbo::Rect, peniko::Color, record::Scene};
//!
//! let mut scene = Scene::new();
//! let mut painter = Painter::new(&mut scene);
//! painter.fill_rect(Rect::new(0.0, 0.0, 64.0, 64.0), Color::WHITE);
//! painter.with_fill_clip(Rect::new(8.0, 8.0, 56.0, 56.0), |painter| {
//!     painter.fill_rect(Rect::new(16.0, 16.0, 48.0, 48.0), Color::from_rgb8(0x2a, 0x6f, 0xdb));
//! });
//! ```
//!
//! The [counting sink example] implements [`PaintSink`] to receive the same commands.
//!
//! [counting sink example]: https://github.com/forest-rs/imaging/blob/main/imaging_examples/examples/counting_sink.rs
//!
//! # Recording
//!
//! Use [`record::Scene`] when you want an owned, backend-agnostic recording you can retain,
//! validate, diagnose, compare in tests, and replay into another sink later.
//!
//! ```rust
//! use imaging::{record, Painter};
//! use imaging::kurbo::Rect;
//! use imaging::peniko::Color;
//!
//! let mut scene = record::Scene::new();
//!
//! {
//!     let mut painter = Painter::new(&mut scene);
//!     painter.fill_rect(Rect::new(0.0, 0.0, 64.0, 64.0), Color::from_rgb8(0x12, 0x34, 0x56));
//! }
//!
//! scene.validate()?;
//! assert!(scene.diagnose().is_empty());
//! assert_eq!(scene.commands().len(), 1);
//!
//! let mut replayed = record::Scene::new();
//! record::replay(&scene, &mut replayed);
//! assert_eq!(scene, replayed);
//! # Ok::<(), record::ValidateError>(())
//! ```
//!
//! Low-level retained payloads like [`record::Draw`], [`record::Clip`], and [`record::Group`] are
//! also public under [`record`] when you need exact control over the recorded representation.
//!
//! # Feature Flags
//!
//! The default feature set enables `std` support in the geometry and color dependencies. For
//! `no_std` builds, disable default features and enable `libm`:
//!
//! ```toml
//! imaging = { version = "0.0.3", default-features = false, features = ["libm"] }
//! ```
//!
//! Enable `glyph-bounds` to include variation-aware glyph ink in
//! [`record::Scene::estimate_paint_bounds`]. This adds Skrifa and leaves conservative bounds unchanged.
//!
//! # Images
//!
//! Images use [`ImageBrush`] and [`ImageBrushRef`] throughout fills, strokes, glyph runs, and
//! [`Painter::draw_image`]. [`Image::Raster`] holds shared [`peniko::ImageData`] pixels;
//! [`Image::External`] holds a typed resource handle bound by a renderer. Core recordings own
//! handles without depending on GPU types. Encoded scenes keep the backend resources they sample
//! alive, and unsupported or missing bindings produce explicit errors.
//!
//! The API is intentionally small and experimental; expect breaking changes while we iterate.

#![no_std]

extern crate alloc;

use alloc::vec::Vec;
use kurbo::{Affine, Rect};
use peniko::BlendMode;

mod brush;
pub mod diagnostics;
#[cfg(doc)]
pub mod guide {
    //! Guides to drawing, rendering, and capturing scenes.

    #[doc = include_str!("guide/learning_path.md")]
    pub mod learning_path {}

    #[doc = include_str!("guide/mental_model.md")]
    pub mod mental_model {}

    #[doc = include_str!("guide/backends.md")]
    pub mod backends {}

    #[doc = include_str!("guide/captures.md")]
    pub mod captures {}
}
pub mod filter;
mod image;
mod paint;
mod painter;
pub mod record;
pub mod render;
mod text;
pub mod validation;

pub use brush::{Brush, BrushRef, ImageBrush, ImageBrushRef, Pattern};
pub use filter::Filter;
pub use image::{ExternalImage, Image, ImageFit, ImagePlacement, ImageRef};
pub use paint::{
    AntiAliasing, AppliedMaskRef, ClipRef, ContextKindRef, ContextRef, ContextValueRef, DrawRef,
    FillRef, GeometryRef, GlyphPixelSnap, GlyphRunRef, GlyphStyle, GroupRef, MaskRef, PaintSink,
    SourceLocationRef, StrokeRef,
};
pub use painter::{FillBuilder, GlyphRunBuilder, PaintShape, Painter, StrokeBuilder};
pub use render::{
    ImageBufferFormat, ImageBufferTarget, ImageRenderer, ImageRendererError, RenderSource,
};
pub use text::{GlyphText, GlyphTextRef, TextCluster, TextDirection};

pub use kurbo;
pub use peniko;

/// Run a painter closure inside a labeled context scope using the call-site source location.
///
/// This is shorthand for:
///
/// ```rust
/// # use imaging::{Painter, SourceLocationRef, record};
/// # let mut scene = record::Scene::new();
/// # let mut painter = Painter::new(&mut scene);
/// painter.with_context(
///     "toolbar/button",
///     Some(SourceLocationRef::new(file!(), line!(), column!())),
///     |p| {
///         let _ = p;
///     },
/// );
/// ```
///
/// The macro has two forms:
///
/// ```rust
/// # use imaging::{record, Painter};
/// # let mut scene = record::Scene::new();
/// # let mut painter = Painter::new(&mut scene);
/// imaging::with_context!(painter, "toolbar/button", |p| {
///     let _ = p;
/// });
///
/// imaging::with_context!(
///     painter,
///     "toolbar/button",
///     Some(imaging::SourceLocationRef::new("widgets.rs", 7, 3)),
///     |p| {
///         let _ = p;
///     }
/// );
/// ```
#[macro_export]
macro_rules! with_context {
    ($painter:expr, $label:expr, |$p:ident| $body:block) => {{
        $painter.with_context(
            $label,
            Some($crate::SourceLocationRef::new(file!(), line!(), column!())),
            |$p| $body,
        )
    }};
    ($painter:expr, $label:expr, $source:expr, |$p:ident| $body:block) => {{ $painter.with_context($label, $source, |$p| $body) }};
}

/// Owned unpremultiplied RGBA8 image data returned by renderers.
///
/// Readback uses [`render::ImageBufferFormat::Rgba8Unorm`] and preserves the
/// renderer’s output encoding. For image brushes and other inputs, use [`Image`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaImage {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Tightly packed RGBA8 pixels in row-major order.
    pub data: Vec<u8>,
}

impl RgbaImage {
    /// Create a zero-initialized RGBA8 image with the given dimensions.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            data: alloc::vec![0; rgba_image_len(width, height)],
        }
    }

    /// Resize the image, preserving existing bytes where possible.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
        self.data.resize(rgba_image_len(width, height), 0);
    }
}

fn rgba_image_len(width: u32, height: u32) -> usize {
    checked_rgba_image_len(width, height).expect("RGBA image dimensions should fit in memory")
}

fn checked_rgba_image_len(width: u32, height: u32) -> Option<usize> {
    width
        .checked_mul(4)
        .and_then(|stride| stride.checked_mul(height))
        .and_then(|bytes| usize::try_from(bytes).ok())
        .filter(|&bytes| bytes <= isize::MAX as usize)
}

/// Normalized variable-font coordinate value.
pub type NormalizedCoord = i16;

/// How a mask scene modulates a masked content scene.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum MaskMode {
    /// Use the mask scene's alpha channel.
    Alpha,
    /// Weight the mask scene's RGB channels and multiply by its alpha.
    Luminance {
        /// Color space in which the luminance weights are applied.
        color_space: MaskColorSpace,
    },
}

/// RGB encoding used to compute luminance mask coverage.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum MaskColorSpace {
    /// Weight the nonlinear sRGB channels, as in an SVG mask with the default color interpolation.
    Srgb,
    /// Convert the RGB channels to linear-light sRGB before weighting them.
    LinearSrgb,
}

impl MaskColorSpace {
    /// Compute luminance mask coverage from a composited premultiplied sRGB pixel.
    ///
    /// The result includes the pixel's alpha. Linear-light conversion first recovers the
    /// straight RGB channels so alpha stays independent of the transfer curve.
    #[must_use]
    pub fn coverage(self, pixel: peniko::color::PremulColor<peniko::color::Srgb>) -> f32 {
        let weighted_rgb = |[r, g, b, _]: [f32; 4]| 0.2126 * r + 0.7152 * g + 0.0722 * b;
        match self {
            Self::Srgb => weighted_rgb(pixel.components),
            Self::LinearSrgb => {
                let linear = pixel
                    .un_premultiply()
                    .convert::<peniko::color::LinearSrgb>();
                weighted_rgb(linear.components) * linear.components[3]
            }
        }
    }
}

/// A solid-color rounded rectangle blurred with a gaussian filter.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct BlurredRoundedRect {
    /// Geometry transform.
    pub transform: Affine,
    /// Unblurred rectangle bounds.
    pub rect: Rect,
    /// Solid color used by the blurred rectangle.
    pub color: peniko::Color,
    /// Uniform corner radius in user-space units.
    pub radius: f64,
    /// Gaussian standard deviation in user-space units.
    pub std_dev: f64,
    /// Per-draw compositing.
    pub composite: Composite,
}

impl BlurredRoundedRect {
    pub(crate) fn prepend_transform(self, prefix: Affine) -> Self {
        Self {
            transform: prefix * self.transform,
            ..self
        }
    }
}

/// Canvas-style compositing state.
///
/// This corresponds to HTML Canvas 2D's `globalCompositeOperation` (blend) plus `globalAlpha`
/// (alpha), applied per draw. The [Canvas `globalAlpha` specification] accepts finite values
/// in `0..=1` and ignores invalid assignments. Imaging preserves the supplied alpha in each
/// command and reports invalid values during validation.
///
/// [Canvas `globalAlpha` specification]: https://html.spec.whatwg.org/multipage/canvas.html#dom-context-2d-globalalpha
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Composite {
    /// Blend mode used by the draw.
    pub blend: BlendMode,
    /// Alpha multiplier. Validation requires a finite value in `0..=1`.
    pub alpha: f32,
}

impl Composite {
    /// Create compositing state, preserving the supplied alpha for validation.
    ///
    /// An alpha outside `0..=1` or a NaN produces
    /// [`ValidationErrorKind::InvalidAlpha`](crate::validation::ValidationErrorKind::InvalidAlpha)
    /// when the command is validated.
    #[inline]
    pub const fn new(blend: BlendMode, alpha: f32) -> Self {
        Self { blend, alpha }
    }
}

impl Default for Composite {
    #[inline]
    fn default() -> Self {
        Self::new(BlendMode::default(), 1.0)
    }
}
