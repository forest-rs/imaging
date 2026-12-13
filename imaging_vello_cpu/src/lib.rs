// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Vello CPU backend for `imaging`.
//!
//! This crate provides a CPU renderer that consumes `imaging::record::Scene` (or accepts commands
//! directly via `imaging::PaintSink`) and produces an RGBA8 image buffer using `vello_cpu`.
//!
//! The renderer uses Vello CPU's single-threaded dispatcher because it supports
//! filter layers. Enabling `vello_cpu/multithreading` elsewhere does not change this.
//!
//! Filter chains and sequential graphs use nested single-primitive layers. Graph
//! crops apply before sampling and between effects. Branching graphs and
//! linear-light blurs return [`Error::UnsupportedFilter`]. Gaussian blurs support independent
//! X/Y standard deviations in destination coordinates. Drop shadows require equal
//! deviations. Filters that require a non-axis-aligned blur kernel return
//! [`Error::UnsupportedFilter`].
//!
//! Synthetic emboldening expands the outline by the requested amount in font-size
//! pixels before the glyph and run transforms are applied.
//!
//! # Render A Recorded Scene
//!
//! Record commands into [`imaging::record::Scene`], then render them with [`VelloCpuRenderer`].
//!
//! ```no_run
//! use imaging::{Painter, record};
//! use imaging_vello_cpu::VelloCpuRenderer;
//! use imaging::kurbo::Rect;
//! use imaging::peniko::{Brush, Color};
//!
//! fn main() -> Result<(), imaging_vello_cpu::SceneRenderError> {
//!     let paint = Brush::Solid(Color::from_rgb8(0x2a, 0x6f, 0xdb));
//!     let mut scene = record::Scene::new();
//!
//!     {
//!         let mut painter = Painter::new(&mut scene);
//!         painter.fill_rect(Rect::new(0.0, 0.0, 128.0, 128.0), &paint);
//!     }
//!
//!     let mut renderer = VelloCpuRenderer::default();
//!     let image = renderer.render_scene(&scene, 128, 128)?;
//!     assert_eq!(image.data.len(), 128 * 128 * 4);
//!     Ok(())
//! }
//! ```
//!
//! # Stream Commands Directly
//!
//! [`VelloCpuRenderer`] also implements [`imaging::PaintSink`], so you can stream commands
//! directly and call [`VelloCpuRenderer::finish`] when the frame is complete.
//!
//! ```no_run
//! use imaging::Painter;
//! use imaging_vello_cpu::VelloCpuRenderer;
//! use imaging::kurbo::Rect;
//! use imaging::peniko::{Brush, Color};
//!
//! fn main() -> Result<(), imaging_vello_cpu::Error> {
//!     let paint = Brush::Solid(Color::from_rgb8(0xd9, 0x77, 0x06));
//!     let mut renderer = VelloCpuRenderer::new(128, 128)?;
//!
//!     {
//!         let mut painter = Painter::new(&mut renderer);
//!         painter.fill_rect(Rect::new(16.0, 16.0, 112.0, 112.0), &paint);
//!     }
//!
//!     let image = renderer.finish()?;
//!     assert_eq!(image.data.len(), 128 * 128 * 4);
//!     Ok(())
//! }
//! ```

#![deny(unsafe_code)]
#![cfg_attr(not(test), warn(unused_crate_dependencies))]
#![no_std]
extern crate alloc;

use alloc::collections::VecDeque;
use alloc::sync::{Arc, Weak};
use alloc::vec;
use alloc::vec::Vec;
use imaging::{
    BlurredRoundedRect, ClipRef, Composite, ContextRef, FillRef, Filter, GeometryRef, GlyphRunRef,
    GlyphStyle, GroupRef, MaskColorSpace, MaskMode, PaintSink, RgbaImage, StrokeRef,
    filter::{FilterEffectsRef, LinearFilterChain},
    record::{ContextNote, Scene, ValidateError, replay, replay_transformed},
    render::{
        ImageBufferFormat, ImageBufferTarget, ImageDataKey, ImageRenderer, ImageRendererError,
        ImageTargetError, RenderContentError, RenderSource, RenderUnsupportedError,
    },
};
use kurbo::{Affine, Shape as _};
use peniko::{BlendMode, Brush, Fill, ImageData};
use vello_common::filter_effects::{EdgeMode, Filter as VelloFilter, FilterPrimitive};
use vello_common::paint::{Image as VelloImage, ImageSource};
pub use vello_cpu::HintCacheConfig;
use vello_cpu::kurbo::{BezPath, StrokeOpts, stroke};
use vello_cpu::{
    Glyph as VelloGlyph, Pixmap, PixmapMut, RenderContext, RenderSettings, ResetOptions, Resources,
};

/// Errors that can occur when rendering via Vello CPU.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The requested dimensions exceed the backend's target limits.
    DimensionsTooLarge,
    /// The source failed shared paint validation.
    InvalidSource(ValidateError),
    /// This renderer cannot sample externally bound images.
    UnsupportedExternalImage,
    /// A filter configuration could not be translated.
    UnsupportedFilter,
    /// The tile exceeded the raster budget or its contents could not be rendered.
    Pattern(ImageRendererError),
    /// The requested backdrop filters cannot be rendered.
    UnsupportedBackdropFilter,
    /// An internal invariant was violated.
    Internal(&'static str),
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::InvalidSource(err) => core::fmt::Display::fmt(err, f),
            Self::UnsupportedExternalImage => {
                core::fmt::Display::fmt(&RenderUnsupportedError::ExternalImage, f)
            }
            Self::Pattern(err) => write!(f, "cannot render pattern tile: {err}"),
            Self::UnsupportedFilter => core::fmt::Display::fmt(&RenderUnsupportedError::Filter, f),
            Self::UnsupportedBackdropFilter => {
                core::fmt::Display::fmt(&RenderUnsupportedError::BackdropFilter, f)
            }
            Self::DimensionsTooLarge => f.write_str("render dimensions exceed backend limits"),
            Self::Internal(message) => write!(f, "Vello CPU renderer error: {message}"),
        }
    }
}

impl core::error::Error for Error {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::InvalidSource(error) => Some(error),
            Self::Pattern(error) => Some(error),
            _ => None,
        }
    }
}

/// A Vello CPU scene failure with authored context when a command could be attributed.
pub type SceneRenderError = imaging::render::SceneRenderError<Error>;

#[derive(Debug, Default)]
struct ContextTrace {
    active: Vec<ContextNote>,
    failure: Vec<ContextNote>,
}

// All entries have the same dimensions. Resizing clears the cache.
fn mask_cache_capacity(width: u16, height: u16) -> usize {
    const MAX_COVERAGE_BYTES: usize = 16 * 1024 * 1024;
    const MAX_ENTRIES: usize = 16;
    let bytes = usize::from(width) * usize::from(height);
    MAX_COVERAGE_BYTES
        .checked_div(bytes)
        .unwrap_or(0)
        .min(MAX_ENTRIES)
}

/// Renderer that executes `imaging` commands using `vello_cpu`.
#[derive(Debug)]
pub struct VelloCpuRenderer {
    ctx: RenderContext,
    resources: Resources,
    hint_cache_config: HintCacheConfig,
    width: u16,
    height: u16,
    tolerance: f64,
    error: Option<Error>,
    brushes: imaging::render::RasterBrushCache,
    // Reuse a conversion while a paint owns the pixmap, without retaining either buffer.
    last_image: Option<(ImageDataKey, Weak<Pixmap>)>,
    context_trace: Option<ContextTrace>,
    clip_depth: u32,
    group_layers: Vec<usize>,
    mask_cache: VecDeque<CachedMask>,
}

#[derive(Clone, Debug)]
struct CachedMask {
    scene: Scene,
    mode: MaskMode,
    transform: Affine,
    mask: vello_cpu::Mask,
}

/// A minimal initial target for scene rendering, which resizes on demand.
impl Default for VelloCpuRenderer {
    fn default() -> Self {
        Self::from_size(1, 1, HintCacheConfig::default())
    }
}

impl VelloCpuRenderer {
    fn checked_size(width: u32, height: u32) -> Result<(u16, u16), Error> {
        // The packed RGBA output length must also fit in u32.
        width
            .checked_mul(4)
            .and_then(|n| n.checked_mul(height))
            .and_then(|bytes| isize::try_from(bytes).ok())
            .ok_or(Error::DimensionsTooLarge)?;
        let width = u16::try_from(width).map_err(|_| Error::DimensionsTooLarge)?;
        let height = u16::try_from(height).map_err(|_| Error::DimensionsTooLarge)?;
        Ok((width, height))
    }

    /// Create a renderer with an initial target size.
    ///
    /// Scene rendering methods resize this target on demand. The renderer uses Vello CPU's
    /// `OptimizeSpeed` mode by default to keep snapshots stable.
    ///
    /// Returns [`Error::DimensionsTooLarge`] if either axis exceeds `u16::MAX`
    /// or the RGBA byte count exceeds `u32::MAX`. Use [`Self::default`] when
    /// the first scene will set the size.
    pub fn new(width: u32, height: u32) -> Result<Self, Error> {
        Self::new_with_hint_cache_config(width, height, HintCacheConfig::default())
    }

    /// Create a renderer with an explicit cache limit for glyph hinting instances.
    ///
    /// Glifo caches separate instances for combinations of font, size, and variation
    /// coordinates. Increase the limit when a regular workload uses more combinations
    /// than the default can retain. This setting survives resizes and
    /// [`Self::reset_and_shrink`].
    pub fn new_with_hint_cache_config(
        width: u32,
        height: u32,
        hint_cache_config: HintCacheConfig,
    ) -> Result<Self, Error> {
        let (width, height) = Self::checked_size(width, height)?;
        Ok(Self::from_size(width, height, hint_cache_config))
    }

    fn from_size(width: u16, height: u16, hint_cache_config: HintCacheConfig) -> Self {
        // Vello CPU 0.5 panics on filter layers in the multithreaded dispatcher.
        // Cargo can enable it through another dependency on vello_cpu.
        let settings = RenderSettings {
            num_threads: 0,
            ..RenderSettings::default()
        };
        let ctx = RenderContext::new_with(width, height, settings);
        Self {
            ctx,
            resources: Resources::with_hint_cache_config(hint_cache_config),
            hint_cache_config,
            width,
            height,
            tolerance: 0.1,
            error: None,
            brushes: imaging::render::RasterBrushCache::default(),
            last_image: None,
            context_trace: None,
            clip_depth: 0,
            group_layers: Vec::new(),
            mask_cache: VecDeque::new(),
        }
    }

    /// Set the tolerance used when converting shapes to paths.
    pub fn set_tolerance(&mut self, tolerance: f64) {
        if self.tolerance != tolerance {
            self.tolerance = tolerance;
            self.clear_cached_masks();
        }
    }

    /// Clear the current drawing and error state while retaining reusable allocations.
    pub fn reset(&mut self) {
        self.reset_with(ResetOptions::default());
    }

    /// Clear the drawing and release allocations and cached resources from earlier renders.
    ///
    /// The renderer keeps its current target dimensions.
    pub fn reset_and_shrink(&mut self) {
        self.reset_with(ResetOptions {
            shrink: true,
            ..ResetOptions::default()
        });
    }

    /// Drop any realized mask artifacts cached by the renderer.
    ///
    /// The renderer retains up to 16 recently used masks across frames, with at most
    /// 16 MiB of coverage data in total. Each mask also retains its source scene.
    /// Larger masks are rendered on demand without caching.
    /// Call this if you need to release memory aggressively or after changing assumptions that
    /// affect mask realization outside the recorded scene itself.
    pub fn clear_cached_masks(&mut self) {
        self.mask_cache.clear();
    }

    fn reset_with(&mut self, options: ResetOptions) {
        let size = options.size.unwrap_or((self.width, self.height));
        if options.shrink {
            self.resources = Resources::with_hint_cache_config(self.hint_cache_config);
            self.mask_cache = VecDeque::new();
            self.group_layers = Vec::new();
        } else if size != (self.width, self.height) {
            self.clear_cached_masks();
        }
        self.brushes = imaging::render::RasterBrushCache::default();
        self.last_image = None;
        self.ctx.reset_with(options);
        (self.width, self.height) = size;
        self.error = None;
        if let Some(trace) = &mut self.context_trace {
            trace.active.clear();
            trace.failure.clear();
        }
        self.clip_depth = 0;
        self.group_layers.clear();
    }

    /// Render a recorded scene into an RGBA8 image (unpremultiplied).
    ///
    /// Backend command failures include authored scopes, including those in applied masks.
    /// Validation carries its own context in [`Error::InvalidSource`].
    pub fn render_scene_into(
        &mut self,
        scene: &Scene,
        width: u32,
        height: u32,
        image: &mut RgbaImage,
    ) -> Result<(), SceneRenderError> {
        let (width, height) = Self::checked_size(width, height)?;
        scene.validate().map_err(Error::InvalidSource)?;
        self.reset_with(ResetOptions {
            size: Some((width, height)),
            shrink: false,
        });
        self.context_trace = Some(ContextTrace::default());
        replay(scene, self);
        let result = self.finish_into(image);
        let trace = self.context_trace.take().unwrap_or_default();
        result.map_err(|error| SceneRenderError {
            error,
            contexts: trace.failure,
        })
    }

    /// Render a recorded scene and return an RGBA8 image (unpremultiplied).
    ///
    /// Reports authored scopes on backend command failures, as in [`Self::render_scene_into`].
    pub fn render_scene(
        &mut self,
        scene: &Scene,
        width: u32,
        height: u32,
    ) -> Result<RgbaImage, SceneRenderError> {
        let mut image = RgbaImage::new(0, 0);
        self.render_scene_into(scene, width, height, &mut image)?;
        Ok(image)
    }

    /// Finish rendering the current command stream into an RGBA8 image (unpremultiplied).
    pub fn finish_into(&mut self, image: &mut RgbaImage) -> Result<(), Error> {
        if let Some(err) = self.error.take() {
            return Err(err);
        }
        if self.clip_depth != 0 {
            return Err(Error::Internal("unbalanced clip stack"));
        }
        if !self.group_layers.is_empty() {
            return Err(Error::Internal("unbalanced group stack"));
        }

        image.resize(u32::from(self.width), u32::from(self.height));
        self.ctx.flush();
        self.ctx.render(
            PixmapMut::new(self.width, self.height, image.data.as_mut_slice())
                .expect("image buffer matches render dimensions"),
            &mut self.resources,
        );
        unpremultiply_rgba8_in_place(image.data.as_mut_slice());
        Ok(())
    }

    fn finish_into_target(&mut self, target: ImageBufferTarget<'_>) -> Result<(), Error> {
        if let Some(err) = self.error.take() {
            return Err(err);
        }
        if self.clip_depth != 0 {
            return Err(Error::Internal("unbalanced clip stack"));
        }
        if !self.group_layers.is_empty() {
            return Err(Error::Internal("unbalanced group stack"));
        }
        if target.width != u32::from(self.width) || target.height != u32::from(self.height) {
            return Err(Error::Internal(
                "image target dimensions do not match renderer output",
            ));
        }
        let width_bytes = usize::from(self.width) * 4;
        if target.bytes_per_row != width_bytes {
            return Err(Error::Internal(
                "image target row stride must be tightly packed",
            ));
        }
        let required_len = target
            .bytes_per_row
            .checked_mul(usize::from(self.height))
            .expect("image target byte length should fit in usize");
        if target.data.len() < required_len {
            return Err(Error::Internal("image target buffer is too small"));
        }

        self.ctx.flush();
        self.ctx.render(
            PixmapMut::new(self.width, self.height, &mut target.data[..required_len])
                .expect("validated target matches render dimensions"),
            &mut self.resources,
        );
        unpremultiply_rgba8_in_place(&mut target.data[..required_len]);
        Ok(())
    }

    /// Finish rendering the current command stream and return an RGBA8 image (unpremultiplied).
    pub fn finish(&mut self) -> Result<RgbaImage, Error> {
        let mut image = RgbaImage::new(u32::from(self.width), u32::from(self.height));
        self.finish_into(&mut image)?;
        Ok(image)
    }

    fn set_error_once(&mut self, err: Error) {
        if self.error.is_none() {
            if let Some(trace) = &mut self.context_trace {
                trace.failure.clone_from(&trace.active);
            }
            self.error = Some(err);
        }
    }

    fn image_source(&mut self, image: &ImageData) -> ImageSource {
        let key = ImageDataKey::from(image);
        if let Some((last, pixmap)) = &self.last_image
            && *last == key
            && let Some(pixmap) = pixmap.upgrade()
        {
            return ImageSource::Pixmap(pixmap);
        }
        let source = ImageSource::from_peniko_image_data(image);
        if let ImageSource::Pixmap(pixmap) = &source {
            self.last_image = Some((key, Arc::downgrade(pixmap)));
        }
        source
    }

    fn brush_to_paint(
        &mut self,
        brush: imaging::BrushRef<'_>,
        transform: Affine,
        brush_transform: &mut Option<Affine>,
        composite: Composite,
    ) -> Option<vello_cpu::PaintType> {
        if matches!(brush, imaging::BrushRef::Image(image) if image.as_raster().is_none()) {
            self.set_error_once(Error::UnsupportedExternalImage);
            return None;
        }
        let brush = self
            .brushes
            .resolve(brush, transform, brush_transform, |w, h| {
                Self::from_size(w, h, HintCacheConfig::default())
            })
            .map_err(|error| self.set_error_once(Error::Pattern(error)))
            .ok()?
            .multiply_alpha(composite.alpha);
        let paint: vello_cpu::PaintType = match brush {
            Brush::Solid(c) => Brush::Solid(c),
            Brush::Gradient(g) => Brush::Gradient(g),
            Brush::Image(image) => Brush::Image(VelloImage {
                image: self.image_source(&image.image),
                sampler: image.sampler,
            }),
        };
        Some(paint)
    }

    fn geometry_to_path(&self, geom: GeometryRef<'_>) -> BezPath {
        match geom {
            GeometryRef::Rect(r) => r.to_path(self.tolerance),
            GeometryRef::RoundedRect(rr) => rr.to_path(self.tolerance),
            GeometryRef::Path(p) => p.clone(),
            GeometryRef::OwnedPath(p) => p,
        }
    }

    fn clip_to_path(&mut self, clip: ClipRef<'_>) -> (Affine, BezPath, Fill) {
        match clip {
            ClipRef::Fill {
                transform,
                shape,
                fill_rule,
            } => (transform, self.geometry_to_path(shape), fill_rule),
            ClipRef::Stroke {
                transform,
                shape,
                stroke: style,
            } => {
                let path = self.geometry_to_path(shape);
                let outline = stroke(path.iter(), style, &StrokeOpts::default(), self.tolerance);
                (transform, outline, Fill::NonZero)
            }
        }
    }

    fn draw_glyph_run(
        &mut self,
        mut glyph_run: GlyphRunRef<'_>,
        glyphs: &mut dyn Iterator<Item = imaging::record::Glyph>,
    ) {
        let Some(paint) = self.brush_to_paint(
            glyph_run.brush,
            glyph_run.transform,
            &mut glyph_run.brush_transform,
            glyph_run.composite,
        ) else {
            return;
        };
        self.ctx.set_transform(glyph_run.transform);
        self.ctx
            .set_paint_transform(glyph_run.brush_transform.unwrap_or(Affine::IDENTITY));
        self.ctx.set_paint(paint);
        self.ctx.set_blend_mode(glyph_run.composite.blend);
        // Buffer the one-shot `PaintSink` iterator so Glifo can clone a slice
        // iterator without copying the glyph buffer.
        let glyphs = glyphs
            .map(|glyph| VelloGlyph {
                id: glyph.id,
                x: glyph.x,
                y: glyph_run.baseline_y(glyph.y),
            })
            .collect::<Vec<_>>();

        let result = match glyph_run.style {
            GlyphStyle::Fill => {
                self.ctx.set_fill_rule(Fill::NonZero);
                let builder = self
                    .ctx
                    .glyph_run(&mut self.resources, glyph_run.font)
                    .font_size(glyph_run.font_size)
                    .font_embolden(glifo::FontEmbolden::new(kurbo::Diagonal2::new(
                        glyph_run.font_embolden.x,
                        glyph_run.font_embolden.y,
                    )))
                    .hint(glyph_run.pixel_snap.hints())
                    .normalized_coords(glyph_run.normalized_coords);
                let builder = if let Some(transform) = glyph_run.glyph_transform {
                    builder.glyph_transform(transform)
                } else {
                    builder
                };
                builder.fill_glyphs(glyphs.iter().copied())
            }
            GlyphStyle::Stroke(stroke) => {
                self.ctx.set_stroke(stroke.clone());
                let builder = self
                    .ctx
                    .glyph_run(&mut self.resources, glyph_run.font)
                    .font_size(glyph_run.font_size)
                    .font_embolden(glifo::FontEmbolden::new(kurbo::Diagonal2::new(
                        glyph_run.font_embolden.x,
                        glyph_run.font_embolden.y,
                    )))
                    .hint(glyph_run.pixel_snap.hints())
                    .normalized_coords(glyph_run.normalized_coords);
                let builder = if let Some(transform) = glyph_run.glyph_transform {
                    builder.glyph_transform(transform)
                } else {
                    builder
                };
                builder.stroke_glyphs(glyphs.iter().copied())
            }
        };
        if result.is_err() {
            self.set_error_once(Error::Internal("glyph rendering failed"));
        }
    }

    fn draw_blurred_rounded_rect(&mut self, draw: BlurredRoundedRect) {
        self.ctx.set_transform(draw.transform);
        self.ctx
            .set_paint(draw.color.multiply_alpha(draw.composite.alpha));
        self.ctx.set_blend_mode(draw.composite.blend);
        self.ctx.fill_blurred_rounded_rect(
            &draw.rect,
            f64_to_f32(draw.radius),
            f64_to_f32(draw.std_dev),
        );
    }

    fn render_mask(
        &mut self,
        scene: &Scene,
        mode: MaskMode,
        transform: Affine,
    ) -> Option<vello_cpu::Mask> {
        if let Some(mask) = self.lookup_cached_mask(scene, mode, transform) {
            return Some(mask);
        }

        let mut renderer = Self::from_size(self.width, self.height, HintCacheConfig::default());
        renderer.set_tolerance(self.tolerance);
        if self.context_trace.is_some() {
            renderer.context_trace = Some(ContextTrace::default());
        }
        replay_transformed(scene, &mut renderer, transform);
        if let Some(err) = renderer.error.take() {
            self.set_error_once(err);
            if let (Some(trace), Some(mask_trace)) =
                (&mut self.context_trace, renderer.context_trace.take())
            {
                trace.failure.extend(mask_trace.failure);
            }
            return None;
        }
        if renderer.clip_depth != 0 {
            self.set_error_once(Error::Internal("unbalanced clip stack in mask scene"));
            return None;
        }
        if !renderer.group_layers.is_empty() {
            self.set_error_once(Error::Internal("unbalanced group stack in mask scene"));
            return None;
        }

        let mut pixmap = Pixmap::new(self.width, self.height);
        renderer.ctx.flush();
        renderer.ctx.render(&mut pixmap, &mut renderer.resources);
        let mask = match mode {
            MaskMode::Alpha => vello_cpu::Mask::new_alpha(&pixmap),
            MaskMode::Luminance {
                color_space: MaskColorSpace::Srgb,
            } => vello_cpu::Mask::new_luminance(&pixmap),
            MaskMode::Luminance {
                color_space: MaskColorSpace::LinearSrgb,
            } => {
                let coverage = pixmap
                    .data()
                    .iter()
                    .map(|pixel| {
                        let color = peniko::color::PremulColor::new(
                            [pixel.r, pixel.g, pixel.b, pixel.a]
                                .map(|value| f32::from(value) / 255.0),
                        );
                        let coverage = MaskColorSpace::LinearSrgb.coverage(color);
                        peniko::Color::TRANSPARENT.with_alpha(coverage).to_rgba8().a
                    })
                    .collect();
                vello_cpu::Mask::from_parts(coverage, self.width, self.height)
            }
        };
        self.store_cached_mask(scene, mode, transform, mask.clone());
        Some(mask)
    }

    fn lookup_cached_mask(
        &mut self,
        scene: &Scene,
        mode: MaskMode,
        transform: Affine,
    ) -> Option<vello_cpu::Mask> {
        let index = self.mask_cache.iter().position(|entry| {
            entry.mode == mode && entry.transform == transform && entry.scene == *scene
        })?;
        let entry = self.mask_cache.remove(index)?;
        let mask = entry.mask.clone();
        self.mask_cache.push_back(entry);
        Some(mask)
    }

    fn store_cached_mask(
        &mut self,
        scene: &Scene,
        mode: MaskMode,
        transform: Affine,
        mask: vello_cpu::Mask,
    ) {
        let capacity = mask_cache_capacity(self.width, self.height);
        if capacity == 0 {
            return;
        }
        if self.mask_cache.len() == capacity {
            self.mask_cache.pop_front();
        }
        // TODO: If more backends end up wanting realized-mask caches, add a portable scene/cache
        // key at the imaging layer instead of retaining whole scenes in backend-local caches.
        self.mask_cache.push_back(CachedMask {
            scene: scene.clone(),
            mode,
            transform,
            mask,
        });
    }
}

impl ImageRenderer for VelloCpuRenderer {
    fn supported_image_formats(&self) -> Vec<ImageBufferFormat> {
        vec![ImageBufferFormat::Rgba8Unorm]
    }

    fn render_source_into(
        &mut self,
        source: &mut dyn RenderSource,
        target: ImageBufferTarget<'_>,
    ) -> Result<(), ImageRendererError> {
        if target.format != ImageBufferFormat::Rgba8Unorm {
            return Err(ImageRendererError::Target(
                ImageTargetError::UnsupportedTargetFormat,
            ));
        }
        let (width, height) =
            Self::checked_size(target.width, target.height).map_err(map_image_renderer_error)?;
        source
            .validate()
            .map_err(Error::InvalidSource)
            .map_err(map_image_renderer_error)?;
        self.reset_with(ResetOptions {
            size: Some((width, height)),
            shrink: false,
        });
        source
            .paint_after_validation(self)
            .map_err(Error::InvalidSource)
            .map_err(map_image_renderer_error)?;
        self.finish_into_target(target)
            .map_err(map_image_renderer_error)
    }
}

fn map_image_renderer_error(error: Error) -> ImageRendererError {
    match error {
        Error::InvalidSource(error) => {
            ImageRendererError::Content(RenderContentError::InvalidSource(error))
        }
        Error::UnsupportedExternalImage => {
            ImageRendererError::Unsupported(RenderUnsupportedError::ExternalImage)
        }
        Error::Pattern(error) => error,
        Error::UnsupportedBackdropFilter => {
            ImageRendererError::Unsupported(RenderUnsupportedError::BackdropFilter)
        }
        Error::UnsupportedFilter => ImageRendererError::Unsupported(RenderUnsupportedError::Filter),
        Error::Internal("image target dimensions do not match renderer output") => {
            ImageRendererError::Target(ImageTargetError::InvalidTarget(
                "image target dimensions do not match renderer output",
            ))
        }
        Error::Internal("image target row stride must be tightly packed") => {
            ImageRendererError::Target(ImageTargetError::InvalidTarget(
                "image target row stride must be tightly packed",
            ))
        }
        Error::Internal("image target buffer is too small") => {
            ImageRendererError::Target(ImageTargetError::InvalidTargetBuffer)
        }
        Error::DimensionsTooLarge => {
            ImageRendererError::Target(ImageTargetError::DimensionsTooLarge)
        }
        other => ImageRendererError::backend(other),
    }
}

#[inline]
#[allow(
    clippy::cast_possible_truncation,
    reason = "Backend API consumes f32 blur parameters; truncation from finite f64 IR values is acceptable."
)]
fn f64_to_f32(v: f64) -> f32 {
    v as f32
}

fn unpremultiply_rgba8_in_place(bytes: &mut [u8]) {
    let (pixels, _) = bytes.as_chunks_mut::<4>();
    for rgba in pixels {
        let alpha = rgba[3];
        if alpha == 0 || alpha == u8::MAX {
            continue;
        }
        rgba[0] = unpremultiply_channel(rgba[0], alpha);
        rgba[1] = unpremultiply_channel(rgba[1], alpha);
        rgba[2] = unpremultiply_channel(rgba[2], alpha);
    }
}

fn unpremultiply_channel(channel: u8, alpha: u8) -> u8 {
    if alpha == 0 {
        return 0;
    }
    if alpha == u8::MAX {
        return channel;
    }

    let value = (u32::from(channel) * 255 + u32::from(alpha) / 2) / u32::from(alpha);
    u8::try_from(value.min(u32::from(u8::MAX))).expect("unpremultiplied channel must fit in u8")
}

/// One native layer in the Vello CPU and GPU realization of group filters.
#[derive(Debug)]
pub enum FilterLayer {
    /// Clip the current image in the group's filter-local coordinates.
    Clip(kurbo::Rect),
    /// Apply a native effect in destination coordinates.
    Effect(FilterPrimitive),
}

/// Prepare the complete layer sequence for either Vello sparse-strips backend.
///
/// The returned layers are in execution order. Push them in reverse, with the
/// group transform on clips and an identity transform on effects. Returns
/// `None` if any part of the chain or graph cannot be represented.
#[must_use]
pub fn filter_layers(effects: FilterEffectsRef<'_>, transform: Affine) -> Option<Vec<FilterLayer>> {
    let prepare = |filter: Filter| {
        Some(FilterLayer::Effect(filter_to_vello(
            filter.in_device_space(transform)?,
        )?))
    };
    match effects {
        FilterEffectsRef::Chain(filters) => filters.iter().copied().map(prepare).collect(),
        FilterEffectsRef::Graph(graph) => {
            let chain = LinearFilterChain::from_graphs(core::slice::from_ref(graph))?;
            let mut layers = Vec::with_capacity(1 + 2 * chain.steps.len());
            layers.push(FilterLayer::Clip(chain.source_region));
            for step in chain.steps {
                layers.push(prepare(step.effect)?);
                layers.push(FilterLayer::Clip(step.output_region));
            }
            Some(layers)
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "native filter parameters use f32"
)]
fn filter_to_vello(filter: Filter) -> Option<FilterPrimitive> {
    let primitive = match filter {
        Filter::Flood { color } => FilterPrimitive::Flood { color },
        Filter::Blur {
            std_deviation_x,
            std_deviation_y,
            edge_mode,
        } => {
            let (sigma_x, sigma_y) = (std_deviation_x as f32, std_deviation_y as f32);
            // Native blur planning computes its variance in f32.
            if !(sigma_x * sigma_x).is_finite() || !(sigma_y * sigma_y).is_finite() {
                return None;
            }
            FilterPrimitive::GaussianBlur {
                std_deviation_x: sigma_x,
                std_deviation_y: sigma_y,
                edge_mode: match edge_mode {
                    imaging::filter::EdgeMode::None => EdgeMode::None,
                    imaging::filter::EdgeMode::Duplicate => EdgeMode::Duplicate,
                    imaging::filter::EdgeMode::Wrap => EdgeMode::Wrap,
                    imaging::filter::EdgeMode::Mirror => EdgeMode::Mirror,
                },
            }
        }
        Filter::DropShadow {
            dx,
            dy,
            std_deviation_x,
            std_deviation_y,
            color,
        } => {
            let (sigma_x, sigma_y) = (std_deviation_x as f32, std_deviation_y as f32);
            // Native blur planning computes its variance in f32.
            if sigma_x != sigma_y || !(sigma_x * sigma_x).is_finite() {
                return None;
            }
            let (dx, dy) = (dx as f32, dy as f32);
            if !dx.is_finite() || !dy.is_finite() {
                return None;
            }
            FilterPrimitive::DropShadow {
                dx,
                dy,
                std_deviation: sigma_x,
                color,
                edge_mode: EdgeMode::None,
            }
        }
        Filter::Offset { dx, dy } => {
            let (dx, dy) = (dx as f32, dy as f32);
            if !dx.is_finite() || !dy.is_finite() {
                return None;
            }
            FilterPrimitive::Offset { dx, dy }
        }
        Filter::ColorMatrix { .. } => return None,
    };
    Some(primitive)
}

impl PaintSink for VelloCpuRenderer {
    fn push_context(&mut self, context: ContextRef<'_>) {
        if let Some(trace) = &mut self.context_trace {
            trace.active.push(context.into());
        }
    }

    fn pop_context(&mut self) {
        if let Some(trace) = &mut self.context_trace {
            trace.active.pop();
        }
    }

    fn push_clip(&mut self, clip: ClipRef<'_>) {
        if self.error.is_some() {
            return;
        }
        // Vello intersects rectangular clips geometrically. Fractional clip edges
        // need the path route to preserve their accumulated antialiasing coverage.
        if let ClipRef::Fill {
            transform,
            shape: GeometryRef::Rect(rect),
            fill_rule,
        } = clip
            && matches!(transform.as_coeffs(), [_, 0.0, 0.0, ..])
            && {
                let bounds = transform.transform_rect_bbox(rect);
                bounds.is_finite() && bounds == bounds.round()
            }
        {
            self.ctx.set_transform(transform);
            self.ctx.set_fill_rule(fill_rule);
            self.ctx.push_clip_rect(&rect);
        } else {
            let (transform, path, fill_rule) = self.clip_to_path(clip);
            self.ctx.set_transform(transform);
            self.ctx.set_fill_rule(fill_rule);
            self.ctx.push_clip_path(&path);
        }
        self.clip_depth += 1;
    }

    fn pop_clip(&mut self) {
        if self.error.is_some() {
            return;
        }
        if self.clip_depth == 0 {
            self.set_error_once(Error::Internal("pop_clip underflow"));
            return;
        }
        self.ctx.pop_clip();
        self.clip_depth -= 1;
    }

    fn push_group(&mut self, group: GroupRef<'_>) {
        if self.error.is_some() {
            return;
        }
        if !group.backdrop_filters.is_empty() {
            self.set_error_once(Error::UnsupportedBackdropFilter);
            return;
        }
        let transform = group.filter_transform;
        let Some(filters) = filter_layers(group.filters, transform) else {
            self.set_error_once(Error::UnsupportedFilter);
            return;
        };
        let (clip_path, clip_transform) = match group.clip {
            None => (None, Affine::IDENTITY),
            Some(clip) => {
                let (xf, path, fill_rule) = self.clip_to_path(clip);
                self.ctx.set_fill_rule(fill_rule);
                (Some(path), xf)
            }
        };

        self.ctx.set_transform(clip_transform);

        let blend: Option<BlendMode> = Some(group.composite.blend);
        let opacity: Option<f32> = Some(group.composite.alpha);
        let mask = group
            .mask
            .and_then(|mask| self.render_mask(mask.mask.scene, mask.mask.mode, mask.transform));
        self.ctx
            .push_layer(clip_path.as_ref(), blend, opacity, mask, None);
        self.ctx.set_transform(Affine::IDENTITY);
        let filter_layers = filters.len();
        // Nest in reverse so the innermost source crop runs first.
        for layer in filters.into_iter().rev() {
            let primitive = match layer {
                FilterLayer::Clip(region) => {
                    self.ctx.set_transform(transform);
                    self.ctx.set_fill_rule(Fill::NonZero);
                    self.ctx.push_clip_layer(&region.to_path(0.1));
                    self.ctx.set_transform(Affine::IDENTITY);
                    continue;
                }
                FilterLayer::Effect(primitive) => primitive,
            };
            let flood = matches!(primitive, FilterPrimitive::Flood { .. });
            self.ctx
                .push_filter_layer(VelloFilter::from_primitive(primitive));
            if flood {
                // Flood has no source dependency. Seed full-surface bounds even for empty content.
                self.ctx.set_fill_rule(Fill::NonZero);
                self.ctx.set_blend_mode(BlendMode::default());
                self.ctx.set_paint_transform(Affine::IDENTITY);
                self.ctx.set_paint(Brush::Solid(peniko::Color::WHITE));
                self.ctx.fill_rect(&kurbo::Rect::new(
                    0.0,
                    0.0,
                    f64::from(self.width),
                    f64::from(self.height),
                ));
            }
        }
        self.group_layers.push(filter_layers);
    }

    fn pop_group(&mut self) {
        if self.error.is_some() {
            return;
        }
        let Some(filter_layers) = self.group_layers.pop() else {
            self.set_error_once(Error::Internal("pop_group underflow"));
            return;
        };
        for _ in 0..filter_layers {
            self.ctx.pop_layer();
        }
        self.ctx.pop_layer();
    }

    fn fill(&mut self, mut draw: FillRef<'_>) {
        if self.error.is_some() {
            return;
        }

        let Some(paint) = self.brush_to_paint(
            draw.brush,
            draw.transform,
            &mut draw.brush_transform,
            draw.composite,
        ) else {
            return;
        };
        self.ctx
            .set_aliasing_threshold((!draw.anti_aliasing.is_enabled()).then_some(127));
        self.ctx.set_transform(draw.transform);
        self.ctx.set_fill_rule(draw.fill_rule);
        self.ctx
            .set_paint_transform(draw.brush_transform.unwrap_or(Affine::IDENTITY));
        self.ctx.set_blend_mode(draw.composite.blend);
        self.ctx.set_paint(paint);

        match draw.shape {
            GeometryRef::Rect(r) => self.ctx.fill_rect(&r),
            GeometryRef::RoundedRect(rr) => {
                let path = rr.to_path(self.tolerance);
                self.ctx.fill_path(&path);
            }
            GeometryRef::Path(p) => self.ctx.fill_path(p),
            GeometryRef::OwnedPath(p) => self.ctx.fill_path(&p),
        }
        self.ctx.set_aliasing_threshold(None);
    }

    fn stroke(&mut self, mut draw: StrokeRef<'_>) {
        if self.error.is_some() {
            return;
        }

        let Some(paint) = self.brush_to_paint(
            draw.brush,
            draw.transform,
            &mut draw.brush_transform,
            draw.composite,
        ) else {
            return;
        };
        self.ctx
            .set_aliasing_threshold((!draw.anti_aliasing.is_enabled()).then_some(127));
        self.ctx.set_transform(draw.transform);
        self.ctx.set_stroke(draw.stroke.clone());
        self.ctx
            .set_paint_transform(draw.brush_transform.unwrap_or(Affine::IDENTITY));
        self.ctx.set_blend_mode(draw.composite.blend);
        self.ctx.set_paint(paint);

        match draw.shape {
            GeometryRef::Rect(r) => self.ctx.stroke_rect(&r),
            GeometryRef::RoundedRect(rr) => {
                let path = rr.to_path(self.tolerance);
                self.ctx.stroke_path(&path);
            }
            GeometryRef::Path(p) => self.ctx.stroke_path(p),
            GeometryRef::OwnedPath(p) => self.ctx.stroke_path(&p),
        }
        self.ctx.set_aliasing_threshold(None);
    }

    fn glyph_run(
        &mut self,
        draw: GlyphRunRef<'_>,
        glyphs: &mut dyn Iterator<Item = imaging::record::Glyph>,
    ) {
        if self.error.is_some() {
            return;
        }
        self.ctx
            .set_aliasing_threshold((!draw.anti_aliasing.is_enabled()).then_some(127));
        self.draw_glyph_run(draw, glyphs);
        self.ctx.set_aliasing_threshold(None);
    }

    fn blurred_rounded_rect(&mut self, draw: BlurredRoundedRect) {
        if self.error.is_some() {
            return;
        }
        self.draw_blurred_rounded_rect(draw);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use imaging::{
        Painter,
        render::{ImageBufferTarget, ImageTargetError},
    };
    use kurbo::Rect;
    use peniko::Color;

    #[test]
    fn dimensions_are_checked_before_resizing_or_allocating() {
        assert!(matches!(
            VelloCpuRenderer::new(65536, 1),
            Err(Error::DimensionsTooLarge)
        ));
        assert!(matches!(
            VelloCpuRenderer::new(32768, 32768),
            Err(Error::DimensionsTooLarge)
        ));
        let scene = Scene::new();
        let mut renderer = VelloCpuRenderer::default();
        let mut image = RgbaImage::new(2, 3);
        let error = renderer
            .render_scene_into(&scene, 1, u32::MAX, &mut image)
            .unwrap_err();
        assert!(matches!(error.error, Error::DimensionsTooLarge));
        assert_eq!((image.width, image.height), (2, 3));
        assert!(matches!(
            renderer.render_source(&mut &scene, u32::MAX, 2),
            Err(ImageRendererError::Target(
                ImageTargetError::DimensionsTooLarge
            ))
        ));
        renderer
            .render_scene_into(&scene, 5_u32, 7_u32, &mut image)
            .unwrap();
        assert_eq!((image.width, image.height), (5, 7));
    }

    #[test]
    fn rendering_reports_unsupported_backdrop_filters() {
        let mut scene = Scene::new();
        Painter::new(&mut scene).with_group(
            GroupRef::new().with_backdrop_filters(&[Filter::blur(1.0)]),
            |_| {},
        );

        assert!(matches!(
            ImageRenderer::render_source(
                &mut VelloCpuRenderer::new(8, 8).unwrap(),
                &mut &scene,
                8,
                8
            ),
            Err(ImageRendererError::Unsupported(
                RenderUnsupportedError::BackdropFilter
            ))
        ));
    }

    fn masked_scene(mode: MaskMode) -> Scene {
        let mut mask = Scene::new();
        {
            let mut painter = Painter::new(&mut mask);
            painter
                .fill(
                    Rect::new(8.0, 8.0, 56.0, 56.0),
                    Color::from_rgba8(255, 255, 255, 160),
                )
                .draw();
        }

        let mut content = Scene::new();
        {
            let mut painter = Painter::new(&mut content);
            painter
                .fill(
                    Rect::new(0.0, 0.0, 64.0, 64.0),
                    Color::from_rgb8(0x2a, 0x6f, 0xdb),
                )
                .draw();
        }

        let mut scene = Scene::new();
        let mask_id = scene.define_mask(imaging::record::Mask::new(mode, mask));
        let group = imaging::record::Group {
            mask: Some(imaging::record::AppliedMask::new(mask_id)),
            ..imaging::record::Group::default()
        };
        scene.push_group(group);
        replay(&content, &mut scene);
        scene.pop_group();
        scene
    }

    #[test]
    fn renderer_reports_parent_and_mask_context_for_first_failure() {
        use imaging::{ContextRef, GroupRef, MaskMode, Painter, SourceLocationRef};

        let mut scene = Scene::new();
        let bounds = Rect::new(0.0, 0.0, 8.0, 8.0);
        let widget = ContextRef::widget(21, Some(SourceLocationRef::new("widget.rs", 37, 5)));
        let mask_scope = ContextRef::slot("selection mask", None);
        let filter = Filter::ColorMatrix {
            coefficients: [0.25; 20],
        };
        Painter::new(&mut scene).with_context_ref(widget, |painter| {
            painter.with_masked_group(
                MaskMode::Alpha,
                |mask| {
                    mask.with_context_ref(mask_scope, |mask| {
                        mask.with_group(GroupRef::new().with_filters(&[filter]), |group| {
                            group.fill_rect(bounds, Color::WHITE);
                        });
                    });
                },
                |content| content.fill_rect(bounds, Color::WHITE),
            );
        });

        let mut renderer = VelloCpuRenderer::new(8, 8).unwrap();
        let failure = renderer.render_scene(&scene, 8, 8).unwrap_err();
        assert!(matches!(failure.error, Error::UnsupportedFilter));
        assert_eq!(
            failure.contexts,
            [ContextNote::from(widget), ContextNote::from(mask_scope)]
        );
        let unscoped = Scene::new();
        assert!(renderer.render_scene(&unscoped, 8, 8).is_ok());
        assert!(renderer.context_trace.is_none());
    }

    #[test]
    fn render_scene_reuses_cached_masks_for_identical_scenes() {
        let scene = masked_scene(MaskMode::Alpha);
        let mut renderer = VelloCpuRenderer::new(64, 64).unwrap();

        renderer.render_scene(&scene, 64, 64).unwrap();
        assert_eq!(renderer.mask_cache.len(), 1);

        renderer.render_scene(&scene, 64, 64).unwrap();
        assert_eq!(renderer.mask_cache.len(), 1);
    }

    #[test]
    fn mask_cache_bounds_coverage_and_retains_recent_transforms() {
        assert_eq!(mask_cache_capacity(3840, 2160), 2);
        assert_eq!(mask_cache_capacity(8192, 4096), 0);
        let mut renderer = VelloCpuRenderer::new(64, 64).unwrap();
        let mask = masked_scene(MaskMode::Alpha);
        let translate = |frame: i32| Affine::translate((f64::from(frame), 0.0));
        for frame in 0..16 {
            renderer
                .render_mask(&mask, MaskMode::Alpha, translate(frame))
                .unwrap();
        }
        let first = renderer
            .render_mask(&mask, MaskMode::Alpha, translate(0))
            .unwrap();
        renderer
            .render_mask(&mask, MaskMode::Alpha, translate(16))
            .unwrap();
        assert_eq!(renderer.mask_cache.len(), 16);
        assert!(
            renderer
                .lookup_cached_mask(&mask, MaskMode::Alpha, translate(1))
                .is_none()
        );
        assert_eq!(
            renderer.lookup_cached_mask(&mask, MaskMode::Alpha, translate(0)),
            Some(first)
        );
    }

    #[test]
    fn clear_cached_masks_drops_realized_masks() {
        let scene = masked_scene(MaskMode::Luminance {
            color_space: MaskColorSpace::Srgb,
        });
        let mut renderer = VelloCpuRenderer::new(64, 64).unwrap();

        renderer.render_scene(&scene, 64, 64).unwrap();
        assert_eq!(renderer.mask_cache.len(), 1);

        renderer.clear_cached_masks();
        assert!(renderer.mask_cache.is_empty());

        renderer.render_scene(&scene, 64, 64).unwrap();
        assert_eq!(renderer.mask_cache.len(), 1);
    }

    #[test]
    fn resizing_and_shrinking_rebuild_size_dependent_masks() {
        let scene = masked_scene(MaskMode::Alpha);
        let hint_cache_config = HintCacheConfig { max_instances: 48 };
        let mut renderer =
            VelloCpuRenderer::new_with_hint_cache_config(64, 64, hint_cache_config).unwrap();

        renderer.render_scene(&scene, 64, 64).unwrap();
        assert_eq!(renderer.mask_cache.len(), 1);

        let expected = VelloCpuRenderer::new(80, 72)
            .unwrap()
            .render_scene(&scene, 80, 72)
            .unwrap();
        let resized = renderer.render_scene(&scene, 80, 72).unwrap();
        assert!(
            resized.data == expected.data,
            "resize changed the masked drawing"
        );
        assert_eq!(renderer.mask_cache.len(), 1);

        renderer.reset_and_shrink();
        assert!(renderer.mask_cache.is_empty());
        assert_eq!((renderer.width, renderer.height), (80, 72));
        assert_eq!(renderer.hint_cache_config, hint_cache_config);
        let rebuilt = renderer.render_scene(&scene, 80, 72).unwrap();
        assert!(
            rebuilt.data == expected.data,
            "shrink changed the masked drawing"
        );
    }

    #[test]
    fn changing_tolerance_clears_cached_masks() {
        let scene = masked_scene(MaskMode::Alpha);
        let mut renderer = VelloCpuRenderer::new(64, 64).unwrap();

        renderer.render_scene(&scene, 64, 64).unwrap();
        assert_eq!(renderer.mask_cache.len(), 1);

        renderer.set_tolerance(0.25);
        assert!(renderer.mask_cache.is_empty());
    }

    #[test]
    fn render_scene_handles_rects_below_viewport_without_panicking() {
        let mut scene = Scene::new();
        {
            let mut painter = Painter::new(&mut scene);
            painter
                .fill(
                    Rect::new(8.0, 48.0, 56.0, 52.0),
                    Color::from_rgba8(0x14, 0x50, 0xc8, 0xff),
                )
                .transform(Affine::translate((0.0, 24.0)))
                .draw();
        }

        let mut renderer = VelloCpuRenderer::new(64, 64).unwrap();
        let image = renderer.render_scene(&scene, 64, 64).unwrap();
        assert_eq!(image.data.len(), 64 * 64 * 4);
    }

    #[test]
    fn reuses_only_live_pixmaps_in_the_current_frame() {
        use peniko::{ImageAlphaType, ImageFormat};

        let mut renderer = VelloCpuRenderer::new(2, 2).unwrap();
        let mut image = ImageData {
            data: [12, 34, 56, 128].repeat(2).into(),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width: 2,
            height: 1,
        };
        let pixmap = |renderer: &mut VelloCpuRenderer, image: &ImageData| {
            let ImageSource::Pixmap(pixmap) = renderer.image_source(image) else {
                panic!("expected a pixmap");
            };
            pixmap
        };
        let first = pixmap(&mut renderer, &image);
        assert!(Arc::ptr_eq(&first, &pixmap(&mut renderer, &image)));
        image.format = ImageFormat::Bgra8;
        let fresh = pixmap(&mut renderer, &image);
        assert!(!Arc::ptr_eq(&first, &fresh));
        let weak = Arc::downgrade(&fresh);
        drop(fresh);
        assert!(weak.upgrade().is_none());
        let live = pixmap(&mut renderer, &image);
        renderer.reset();
        assert!(!Arc::ptr_eq(&live, &pixmap(&mut renderer, &image)));
    }

    #[test]
    fn render_scene_renders_image() {
        let mut renderer = VelloCpuRenderer::new(64, 64).unwrap();
        let mut scene = Scene::new();
        {
            let mut painter = Painter::new(&mut scene);
            painter
                .fill(
                    Rect::new(0.0, 0.0, 64.0, 64.0),
                    Color::from_rgb8(0x2a, 0x6f, 0xdb),
                )
                .draw();
        }
        let image = renderer.render_scene(&scene, 64, 64).unwrap();
        assert_eq!(image.width, 64);
        assert_eq!(image.height, 64);
    }

    #[test]
    fn render_reports_unrenderable_glyphs() {
        let font = peniko::FontData::new(
            peniko::Blob::new(Arc::new(include_bytes!(
                "../../test_assets/fonts/NotoSans-Regular.ttf"
            ))),
            0,
        );
        let mut renderer = VelloCpuRenderer::new(32, 32).unwrap();
        Painter::new(&mut renderer)
            .glyphs(&font, Color::BLACK)
            .fill_glyphs([imaging::record::Glyph {
                id: u32::MAX,
                x: 0.0,
                y: 0.0,
            }]);
        assert!(matches!(
            renderer.finish(),
            Err(Error::Internal("glyph rendering failed"))
        ));
    }

    #[test]
    fn render_source_renders_image() {
        let mut renderer = VelloCpuRenderer::new(48, 48).unwrap();
        let mut scene = Scene::new();
        {
            let mut painter = Painter::new(&mut scene);
            painter
                .fill(
                    Rect::new(0.0, 0.0, 48.0, 48.0),
                    Color::from_rgb8(0x2a, 0x6f, 0xdb),
                )
                .draw();
        }

        let mut source = &scene;
        let image = renderer.render_source(&mut source, 48, 48).unwrap();
        assert_eq!(image.width, 48);
        assert_eq!(image.height, 48);
    }

    #[test]
    fn render_source_into_rejects_short_row_stride_as_target_error() {
        let mut renderer = VelloCpuRenderer::new(4, 4).unwrap();
        let mut scene = Scene::new();
        {
            let mut painter = Painter::new(&mut scene);
            painter
                .fill(
                    Rect::new(0.0, 0.0, 4.0, 4.0),
                    Color::from_rgb8(0x2a, 0x6f, 0xdb),
                )
                .draw();
        }

        let mut data = vec![0; 4 * 4 * 4];
        let mut source = &scene;
        let error = ImageRenderer::render_source_into(
            &mut renderer,
            &mut source,
            ImageBufferTarget {
                data: &mut data,
                width: 4,
                height: 4,
                bytes_per_row: 12,
                format: ImageBufferFormat::Rgba8Unorm,
            },
        )
        .unwrap_err();

        assert!(matches!(
            error,
            ImageRendererError::Target(ImageTargetError::InvalidTarget(
                "image target row stride must be tightly packed",
            ))
        ));
    }

    #[test]
    fn render_source_into_rejects_short_buffer_as_target_error() {
        let mut renderer = VelloCpuRenderer::new(4, 4).unwrap();
        let mut scene = Scene::new();
        {
            let mut painter = Painter::new(&mut scene);
            painter
                .fill(
                    Rect::new(0.0, 0.0, 4.0, 4.0),
                    Color::from_rgb8(0x2a, 0x6f, 0xdb),
                )
                .draw();
        }

        let mut data = vec![0; 15];
        let mut source = &scene;
        let error = ImageRenderer::render_source_into(
            &mut renderer,
            &mut source,
            ImageBufferTarget {
                data: &mut data,
                width: 4,
                height: 4,
                bytes_per_row: 16,
                format: ImageBufferFormat::Rgba8Unorm,
            },
        )
        .unwrap_err();

        assert!(matches!(
            error,
            ImageRendererError::Target(ImageTargetError::InvalidTargetBuffer)
        ));
    }
    #[test]
    fn one_axis_gaussian_blur_renders_in_device_space() {
        let mut renderer = VelloCpuRenderer::new(64, 64).unwrap();
        for (filter_transform, blurred, sharp) in [
            (Affine::IDENTITY, (21, 32), (32, 21)),
            (
                Affine::new([0.0, 1.0, -1.0, 0.0, 0.0, 0.0]),
                (32, 21),
                (21, 32),
            ),
        ] {
            let mut scene = Scene::new();
            Painter::new(&mut scene).with_group(
                GroupRef::new()
                    .with_filters(&[Filter::blur_xy(4.0, 0.0)])
                    .with_filter_transform(filter_transform),
                |p| p.fill_rect(Rect::new(24.0, 24.0, 40.0, 40.0), Color::WHITE),
            );
            let image = renderer.render_scene(&scene, 64, 64).unwrap();
            let alpha = |(x, y): (usize, usize)| image.data[(y * 64 + x) * 4 + 3];
            assert!(
                alpha(blurred) > 0,
                "the blurred axis must extend past the source"
            );
            assert_eq!(alpha(sharp), 0, "the other axis must remain sharp");
        }
    }

    #[test]
    fn unsupported_group_filters_do_not_poison_the_next_frame() {
        let mut renderer = VelloCpuRenderer::new(32, 32).unwrap();
        for (filter, filter_transform) in [
            (Filter::blur(1.0), Affine::skew(0.5, 0.0)),
            (Filter::blur_xy(1.0, f64::from(f32::MAX)), Affine::IDENTITY),
            (
                Filter::DropShadow {
                    dx: 0.0,
                    dy: 0.0,
                    std_deviation_x: 2.0,
                    std_deviation_y: 1.0,
                    color: Color::BLACK,
                },
                Affine::IDENTITY,
            ),
            (Filter::offset(f64::from(f32::MAX), 0.0), Affine::scale(2.0)),
        ] {
            let mut scene = Scene::new();
            scene.push_group(imaging::record::Group {
                filters: imaging::filter::FilterEffects::Chain(vec![Filter::blur(1.0), filter]),
                filter_transform,
                ..Default::default()
            });
            Painter::new(&mut scene).fill_rect(Rect::new(8.0, 8.0, 24.0, 24.0), Color::WHITE);
            scene.pop_group();
            scene.validate().unwrap();
            assert!(matches!(
                renderer.render_scene(&scene, 32, 32),
                Err(SceneRenderError {
                    error: Error::UnsupportedFilter,
                    ..
                })
            ));
        }
        assert!(
            renderer.render_scene(&Scene::new(), 32, 32).is_ok(),
            "renderer must recover on the next frame"
        );
    }
}
