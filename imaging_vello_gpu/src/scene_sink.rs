// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use super::Error;
use crate::{
    VelloGpuRenderer, VelloGpuScene,
    image_registry::{ImageTexture, ImageUploadSession},
    luminance::LuminanceMask,
};
use glifo::Glyph as VelloGlyph;
use imaging::{
    BlurredRoundedRect, ClipRef, Composite, ContextRef, FillRef, GeometryRef, GlyphRunRef,
    GlyphStyle, GroupRef, MaskMode, PaintSink, StrokeRef,
    filter::FilterEffectsRef,
    record::{ContextNote, Scene, replay_transformed},
};
use kurbo::{Affine, Shape as _};
use peniko::{Brush, ImageBrush};
use std::collections::HashMap;
use std::sync::Arc;
use vello_common::TextureId;
use vello_common::filter_effects::{EdgeMode, Filter as VelloFilter, FilterPrimitive};
use vello_common::paint::{Image as VelloImage, ImageSource, PaintType, TextureRegion};

/// Borrowed adapter that streams `imaging` commands into an existing [`VelloGpuScene`].
pub struct VelloGpuSceneSink<'a> {
    scene: &'a mut vello_gpu::Scene,
    level: vello_gpu::Level,
    masks: &'a mut Vec<LuminanceMask>,
    external_bindings: Option<&'a HashMap<imaging::ExternalImage, Arc<ImageTexture>>>,
    images: &'a mut HashMap<TextureId, Arc<ImageTexture>>,
    last_texture: Option<TextureId>,
    scene_renderer: &'a mut Option<Arc<()>>,
    finished: bool,
    resources: SceneSinkResources<'a>,
    image_upload: Option<ImageUploadSession<'a>>,
    tolerance: f64,
    error: Option<Error>,
    brushes: imaging::render::RasterBrushCache,
    context_trace: Option<ContextTrace>,
    layer_stack: Vec<LayerFrame>,
}

#[derive(Debug, Default)]
struct ContextTrace {
    active: Vec<ContextNote>,
    failure: Vec<ContextNote>,
}

#[derive(Debug)]
enum PendingMask {
    Alpha(Box<AlphaMask>),
    Luminance(TextureId),
}

#[derive(Debug)]
struct AlphaMask {
    scene: Scene,
    transform: Affine,
    entry_contexts: Vec<ContextNote>,
}

#[derive(Debug)]
enum LayerFrame {
    Clip,
    Group {
        mask: Option<PendingMask>,
        filter_layers: usize,
    },
}

enum SceneSinkResources<'a> {
    Owned(Box<glifo::GlyphPrepCache>),
    Borrowed(&'a mut vello_gpu::Resources),
}

// A standalone sink records glyph outlines without allocating renderer-owned atlas resources.
struct UncachedGlyphBackend<'a> {
    scene: &'a mut vello_gpu::Scene,
    cache: &'a mut glifo::GlyphPrepCache,
}

impl<'a> glifo::GlyphRunBackend<'a> for UncachedGlyphBackend<'a> {
    fn atlas_cache(self, _enabled: bool) -> Self {
        self
    }

    fn fill_glyphs<G>(
        self,
        run: glifo::GlyphRun<'a>,
        glyphs: G,
    ) -> Result<(), glifo::GlyphRenderError>
    where
        G: Iterator<Item = VelloGlyph> + Clone,
    {
        run.build(glyphs, self.cache.as_mut(), glifo::AtlasCacher::Disabled)
            .fill_glyphs(self.scene)
    }

    fn stroke_glyphs<G>(
        self,
        run: glifo::GlyphRun<'a>,
        glyphs: G,
    ) -> Result<(), glifo::GlyphRenderError>
    where
        G: Iterator<Item = VelloGlyph> + Clone,
    {
        let mut run = run.build(glyphs, self.cache.as_mut(), glifo::AtlasCacher::Disabled);
        let stroke = self.scene.stroke().clone();
        let mut adjusted = stroke.clone();
        adjusted.width *= run.stroke_adjustment();
        self.scene.set_stroke(adjusted);
        let result = run.stroke_glyphs(self.scene);
        self.scene.set_stroke(stroke);
        result
    }

    fn render_decoration<G>(
        self,
        run: glifo::GlyphRun<'a>,
        glyphs: G,
        x_range: core::ops::RangeInclusive<f32>,
        baseline_y: f32,
        offset: f32,
        size: f32,
        buffer: f32,
    ) where
        G: Iterator<Item = VelloGlyph> + Clone,
    {
        run.build(glyphs, self.cache.as_mut(), glifo::AtlasCacher::Disabled)
            .render_decoration(x_range, baseline_y, offset, size, buffer, self.scene);
    }
}

impl Drop for VelloGpuSceneSink<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.scene.reset();
            self.images.clear();
            self.masks.clear();
            *self.scene_renderer = None;
        }
    }
}

impl core::fmt::Debug for VelloGpuSceneSink<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("VelloGpuSceneSink")
            .field("tolerance", &self.tolerance)
            .field("error", &self.error)
            .field("layer_stack_depth", &self.layer_stack.len())
            .finish_non_exhaustive()
    }
}

impl<'a> VelloGpuSceneSink<'a> {
    /// Wrap an existing [`VelloGpuScene`].
    pub fn new(scene: &'a mut VelloGpuScene) -> Self {
        Self {
            scene: &mut scene.native,
            level: scene.level,
            masks: &mut scene.masks,
            external_bindings: None,
            images: &mut scene.images,
            last_texture: None,
            scene_renderer: &mut scene.renderer,
            finished: false,
            resources: SceneSinkResources::Owned(Box::default()),
            image_upload: None,
            tolerance: 0.1,
            error: None,
            brushes: imaging::render::RasterBrushCache::default(),
            context_trace: None,
            layer_stack: Vec::new(),
        }
    }

    /// Wrap an existing [`VelloGpuScene`] and use `renderer` to upload image brushes on
    /// demand.
    ///
    /// This is the native-scene path for image brushes. Uploaded images are cached on the
    /// renderer and reused across subsequent recordings and renders.
    pub fn with_renderer(scene: &'a mut VelloGpuScene, renderer: &'a mut VelloGpuRenderer) -> Self {
        if let Some(identity) = &scene.renderer
            && !Arc::ptr_eq(identity, &renderer.state.identity)
        {
            let mut sink = Self::new(scene);
            sink.error = Some(Error::WrongRenderer);
            return sink;
        }
        scene.renderer = Some(Arc::clone(&renderer.state.identity));
        let state = &mut renderer.state;
        let image_upload = state
            .image_registry
            .begin_upload_session(&state.device, &state.queue);
        Self {
            scene: &mut scene.native,
            level: scene.level,
            masks: &mut scene.masks,
            external_bindings: Some(&state.external_images),
            images: &mut scene.images,
            last_texture: None,
            scene_renderer: &mut scene.renderer,
            finished: false,
            resources: SceneSinkResources::Borrowed(&mut state.resources),
            image_upload: Some(image_upload),
            tolerance: 0.1,
            error: None,
            brushes: imaging::render::RasterBrushCache::default(),
            context_trace: None,
            layer_stack: Vec::new(),
        }
    }

    /// Set the tolerance used when converting rounded rectangles to paths.
    pub fn set_tolerance(&mut self, tolerance: f64) {
        self.tolerance = tolerance;
    }

    /// Complete recording and report translation or unbalanced-stack errors.
    ///
    /// A failed recording clears the scene and releases its image references. Dropping the
    /// sink without calling this method also discards the recording.
    pub fn finish(self) -> Result<(), Error> {
        self.finish_impl(None)
    }

    pub(crate) fn enable_context_trace(&mut self) {
        self.context_trace = Some(ContextTrace::default());
    }

    pub(crate) fn finish_impl(
        mut self,
        error_contexts: Option<&mut Vec<ContextNote>>,
    ) -> Result<(), Error> {
        if let (Some(contexts), Some(trace)) = (error_contexts, self.context_trace.take()) {
            *contexts = trace.failure;
        }
        let result = if let Some(err) = self.error.take() {
            Err(err)
        } else if !self.layer_stack.is_empty() {
            Err(Error::Internal("unbalanced layer stack"))
        } else {
            Ok(())
        };

        if result.is_err() {
            self.scene.reset();
            self.images.clear();
            self.masks.clear();
            *self.scene_renderer = None;
        } else if let Some(image_upload) = self.image_upload.take() {
            image_upload.finish();
        }
        self.finished = true;
        result
    }

    fn set_error_once(&mut self, err: Error) {
        if self.error.is_none() {
            if let Some(trace) = &mut self.context_trace {
                trace.failure.clone_from(&trace.active);
            }
            self.error = Some(err);
        }
    }

    fn replay_mask(&mut self, mask: AlphaMask) {
        let previous_contexts = self
            .context_trace
            .as_mut()
            .map(|trace| std::mem::replace(&mut trace.active, mask.entry_contexts));
        replay_transformed(&mask.scene, self, mask.transform);
        if let (Some(trace), Some(previous)) = (&mut self.context_trace, previous_contexts) {
            trace.active = previous;
        }
    }

    fn brush_to_paint(
        &mut self,
        brush: imaging::BrushRef<'_>,
        transform: Affine,
        brush_transform: &mut Option<Affine>,
        composite: Composite,
    ) -> Option<PaintType> {
        if let imaging::BrushRef::Image(imaging::ImageBrushRef {
            image: imaging::ImageRef::External(image),
            mut sampler,
        }) = brush
        {
            let Some(binding) = self
                .external_bindings
                .and_then(|bindings| bindings.get(image))
            else {
                self.set_error_once(Error::UnboundImage(image.clone()));
                return None;
            };
            sampler.alpha *= composite.alpha;
            return Some(Brush::Image(VelloImage {
                image: self.retain_texture(Arc::clone(binding)),
                sampler,
            }));
        }
        let brush = self
            .brushes
            .resolve(brush, transform, brush_transform, |w, h| {
                imaging_vello_cpu::VelloCpuRenderer::new(w.into(), h.into())
                    .expect("pattern tiles are limited to 4096 pixels per axis")
            })
            .map_err(|error| self.set_error_once(Error::Pattern(error)))
            .ok()?
            .multiply_alpha(composite.alpha);
        match brush {
            Brush::Solid(color) => Some(Brush::Solid(color)),
            Brush::Gradient(gradient) => Some(Brush::Gradient(gradient)),
            Brush::Image(image) => self.resolve_image_brush(&image).map(Brush::Image),
        }
    }

    fn resolve_image_brush(&mut self, image: &ImageBrush) -> Option<VelloImage> {
        let texture = self
            .image_upload
            .as_mut()
            .ok_or(Error::UnsupportedImageBrush)
            .and_then(|upload| upload.resolve_image(&image.image));
        match texture {
            Ok(texture) => Some(VelloImage {
                image: self.retain_texture(texture),
                sampler: image.sampler,
            }),
            Err(error) => {
                self.set_error_once(error);
                None
            }
        }
    }

    fn retain_texture(&mut self, binding: Arc<ImageTexture>) -> ImageSource {
        let may_have_transparency = binding.may_have_transparency;
        let id = binding.id;
        // Adjacent draws often share a tile or sprite sheet.
        if self.last_texture != Some(id) {
            self.images.entry(id).or_insert(binding);
            self.last_texture = Some(id);
        }
        ImageSource::external_texture(id, TextureRegion::Full, may_have_transparency)
    }

    fn geometry_to_path(&self, geom: GeometryRef<'_>) -> kurbo::BezPath {
        match geom {
            GeometryRef::Rect(r) => r.to_path(self.tolerance),
            GeometryRef::RoundedRect(rr) => rr.to_path(self.tolerance),
            GeometryRef::Path(p) => p.clone(),
            GeometryRef::OwnedPath(p) => p,
        }
    }

    fn clip_to_path(&mut self, clip: ClipRef<'_>) -> (Affine, kurbo::BezPath, peniko::Fill) {
        match clip {
            ClipRef::Fill {
                transform,
                shape,
                fill_rule,
            } => (transform, self.geometry_to_path(shape), fill_rule),
            ClipRef::Stroke {
                transform,
                shape,
                stroke,
            } => {
                let path = self.geometry_to_path(shape);
                let outline = kurbo::stroke(
                    path.iter(),
                    stroke,
                    &kurbo::StrokeOpts::default(),
                    self.tolerance,
                );
                (transform, outline, peniko::Fill::NonZero)
            }
        }
    }

    fn draw_glyph_run(
        &mut self,
        mut glyph_run: GlyphRunRef<'_>,
        glyphs: &mut dyn Iterator<Item = imaging::record::Glyph>,
    ) {
        if glyph_run.composite.blend.is_destructive() {
            self.set_error_once(Error::UnsupportedGlyphBlend);
            return;
        }
        let Some(paint) = self.brush_to_paint(
            glyph_run.brush,
            glyph_run.transform,
            &mut glyph_run.brush_transform,
            glyph_run.composite,
        ) else {
            return;
        };
        self.scene.set_transform(glyph_run.transform);
        self.scene
            .set_paint_transform(glyph_run.brush_transform.unwrap_or(Affine::IDENTITY));
        self.scene.set_blend_mode(glyph_run.composite.blend);
        self.scene.set_paint(paint);
        // Buffer the one-shot `PaintSink` iterator so Glifo can clone a slice
        // iterator without copying the glyph buffer.
        let glyphs = glyphs
            .map(|glyph| VelloGlyph {
                id: glyph.id,
                x: glyph.x,
                y: glyph_run.baseline_y(glyph.y),
            })
            .collect::<Vec<_>>();

        match glyph_run.style {
            GlyphStyle::Fill => self.scene.set_fill_rule(peniko::Fill::NonZero),
            GlyphStyle::Stroke(stroke) => self.scene.set_stroke(stroke.clone()),
        }
        let result = match &mut self.resources {
            SceneSinkResources::Borrowed(resources) => {
                let builder = self
                    .scene
                    .glyph_run(resources, glyph_run.font)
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
                match glyph_run.style {
                    GlyphStyle::Fill => builder.fill_glyphs(glyphs.iter().copied()),
                    GlyphStyle::Stroke(_) => builder.stroke_glyphs(glyphs.iter().copied()),
                }
            }
            SceneSinkResources::Owned(cache) => {
                let builder = glifo::GlyphRunBuilder::new(
                    glyph_run.font.clone(),
                    glyph_run.transform,
                    glyph_run.brush_transform.unwrap_or(Affine::IDENTITY),
                    UncachedGlyphBackend {
                        scene: self.scene,
                        cache,
                    },
                )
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
                match glyph_run.style {
                    GlyphStyle::Fill => builder.fill_glyphs(glyphs.iter().copied()),
                    GlyphStyle::Stroke(_) => builder.stroke_glyphs(glyphs.iter().copied()),
                }
            }
        };
        if result.is_err() {
            self.set_error_once(Error::Internal("glyph rendering failed"));
        }
    }

    fn draw_blurred_rounded_rect(&mut self, draw: BlurredRoundedRect) {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "native blur parameters use f32"
        )]
        let (radius, std_dev) = (draw.radius as f32, draw.std_dev as f32);
        if !radius.is_finite() || !std_dev.is_finite() {
            self.set_error_once(Error::UnsupportedBlurredRoundedRect);
            return;
        }
        self.scene.set_transform(draw.transform);
        self.scene.set_paint_transform(Affine::IDENTITY);
        self.scene.set_blend_mode(draw.composite.blend);
        self.scene.set_paint(Brush::Solid(
            draw.color.multiply_alpha(draw.composite.alpha),
        ));
        self.scene
            .fill_blurred_rounded_rect(&draw.rect, radius, std_dev);
    }

    fn fill_destructive(
        &mut self,
        clip: ClipRef<'_>,
        blend: peniko::BlendMode,
        paint: PaintType,
        paint_transform: Affine,
    ) {
        let (transform, path, fill_rule) = self.clip_to_path(clip);
        self.scene.set_transform(transform);
        self.scene.set_fill_rule(fill_rule);
        self.scene
            .push_layer(Some(&path), Some(blend), None, None, None);
        self.scene.set_blend_mode(peniko::BlendMode::default());
        self.scene.set_transform(Affine::IDENTITY);
        self.scene.set_paint_transform(paint_transform);
        self.scene.set_paint(paint);
        // The layer clip supplies shape coverage. Painting the whole layer avoids applying
        // antialiasing twice and keeps destructive composition confined to the draw geometry.
        self.scene.fill_rect(&kurbo::Rect::new(
            0.0,
            0.0,
            f64::from(self.scene.width()),
            f64::from(self.scene.height()),
        ));
        self.scene.pop_layer();
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "native filter parameters use f32"
)]
fn filter_to_vello(filter: imaging::Filter) -> Result<VelloFilter, Error> {
    let primitive = match filter {
        imaging::Filter::Flood { color } => FilterPrimitive::Flood { color },
        imaging::Filter::Blur {
            std_deviation_x,
            std_deviation_y,
            edge_mode,
        } => {
            let (sigma_x, sigma_y) = (std_deviation_x as f32, std_deviation_y as f32);
            // Native blur planning computes its variance in f32.
            if !(sigma_x * sigma_x).is_finite() || !(sigma_y * sigma_y).is_finite() {
                return Err(Error::UnsupportedFilter);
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
        imaging::Filter::DropShadow {
            dx,
            dy,
            std_deviation_x,
            std_deviation_y,
            color,
        } => {
            let (sigma_x, sigma_y) = (std_deviation_x as f32, std_deviation_y as f32);
            // Native blur planning computes its variance in f32.
            if sigma_x != sigma_y || !(sigma_x * sigma_x).is_finite() {
                return Err(Error::UnsupportedFilter);
            }
            let (dx, dy) = (dx as f32, dy as f32);
            if !dx.is_finite() || !dy.is_finite() {
                return Err(Error::UnsupportedFilter);
            }
            FilterPrimitive::DropShadow {
                dx,
                dy,
                std_deviation: sigma_x,
                color,
                edge_mode: EdgeMode::None,
            }
        }
        imaging::Filter::Offset { dx, dy } => {
            let (dx, dy) = (dx as f32, dy as f32);
            if !dx.is_finite() || !dy.is_finite() {
                return Err(Error::UnsupportedFilter);
            }
            FilterPrimitive::Offset { dx, dy }
        }
        imaging::Filter::ColorMatrix { .. } => return Err(Error::UnsupportedFilter),
    };
    Ok(VelloFilter::from_primitive(primitive))
}

impl PaintSink for VelloGpuSceneSink<'_> {
    fn push_context(&mut self, context: ContextRef<'_>) {
        if let Some(trace) = &mut self.context_trace {
            trace.active.push(ContextNote::from(context));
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
            self.scene.set_transform(transform);
            self.scene.set_fill_rule(fill_rule);
            self.scene.push_clip_rect(&rect);
        } else {
            let (transform, path, fill_rule) = self.clip_to_path(clip);
            self.scene.set_transform(transform);
            self.scene.set_fill_rule(fill_rule);
            self.scene.push_clip_path(&path);
        }
        self.layer_stack.push(LayerFrame::Clip);
    }

    fn pop_clip(&mut self) {
        if self.error.is_some() {
            return;
        }
        if !matches!(self.layer_stack.pop(), Some(LayerFrame::Clip)) {
            self.set_error_once(Error::Internal("unbalanced clip stack"));
            return;
        }
        self.scene.pop_clip();
    }

    fn push_group(&mut self, group: GroupRef<'_>) {
        if self.error.is_some() {
            return;
        }
        if !group.backdrop_filters.is_empty() {
            self.set_error_once(Error::UnsupportedBackdropFilter);
            return;
        }
        let FilterEffectsRef::Chain(filters) = group.filters else {
            self.set_error_once(Error::UnsupportedFilter);
            return;
        };
        let filters = match filters
            .iter()
            .copied()
            .map(|filter| {
                filter
                    .in_device_space(group.filter_transform)
                    .ok_or(Error::UnsupportedFilter)
                    .and_then(filter_to_vello)
            })
            .collect::<Result<Vec<_>, _>>()
        {
            Ok(filters) => filters,
            Err(error) => {
                self.set_error_once(error);
                return;
            }
        };
        let mask = group.mask.map(|mask| match mask.mask.mode {
            MaskMode::Alpha => PendingMask::Alpha(Box::new(AlphaMask {
                scene: mask.mask.scene.clone(),
                transform: mask.transform,
                entry_contexts: self
                    .context_trace
                    .as_ref()
                    .map_or_else(Vec::new, |trace| trace.active.clone()),
            })),
            MaskMode::Luminance { color_space } => {
                // Record independently of the parent's clip and blend state. Replaying now
                // borrows the mask scene and records nested masks before their consumers.
                let mut native =
                    vello_gpu::Scene::new_with(self.scene.width(), self.scene.height(), self.level);
                std::mem::swap(self.scene, &mut native);
                replay_transformed(mask.mask.scene, self, mask.transform);
                std::mem::swap(self.scene, &mut native);
                let id = LuminanceMask::texture_id(self.masks.len());
                self.masks.push(LuminanceMask {
                    native,
                    color_space,
                });
                PendingMask::Luminance(id)
            }
        });
        if self.error.is_some() {
            return;
        }
        self.scene.set_transform(Affine::IDENTITY);
        let clip_path = group.clip.map(|clip| {
            let (xf, path, fill_rule) = self.clip_to_path(clip);
            self.scene.set_transform(xf);
            self.scene.set_fill_rule(fill_rule);
            path
        });

        let blend = Some(group.composite.blend);
        let opacity = Some(group.composite.alpha);
        self.scene
            .push_layer(clip_path.as_ref(), blend, opacity, None, None);
        self.scene.set_transform(Affine::IDENTITY);
        let filter_layers = filters.len();
        for filter in filters.into_iter().rev() {
            let flood = matches!(filter.graph.primitives()[0], FilterPrimitive::Flood { .. });
            self.scene.push_filter_layer(filter);
            if flood {
                // Flood has no source dependency. Seed full-surface bounds even for empty content.
                self.scene.set_fill_rule(peniko::Fill::NonZero);
                self.scene.set_blend_mode(peniko::BlendMode::default());
                self.scene.set_paint_transform(Affine::IDENTITY);
                self.scene.set_paint(Brush::Solid(peniko::Color::WHITE));
                self.scene.fill_rect(&kurbo::Rect::new(
                    0.0,
                    0.0,
                    f64::from(self.scene.width()),
                    f64::from(self.scene.height()),
                ));
            }
        }
        self.layer_stack.push(LayerFrame::Group {
            filter_layers,
            mask,
        });
    }

    fn pop_group(&mut self) {
        if self.error.is_some() {
            return;
        }
        let Some(LayerFrame::Group {
            mask,
            filter_layers,
        }) = self.layer_stack.pop()
        else {
            self.set_error_once(Error::Internal("unbalanced group stack"));
            return;
        };
        for _ in 0..filter_layers {
            self.scene.pop_layer();
        }
        if let Some(mask) = mask {
            // Keep the mask's original paints: only the alpha of the fully composited mask
            // participates in DestIn. Converting individual draws changes blend semantics.
            self.scene.set_transform(Affine::IDENTITY);
            self.scene.push_blend_layer(peniko::Compose::DestIn.into());
            match mask {
                PendingMask::Alpha(mask) => self.replay_mask(*mask),
                PendingMask::Luminance(id) => {
                    self.scene.set_paint_transform(Affine::IDENTITY);
                    self.scene.set_fill_rule(peniko::Fill::NonZero);
                    self.scene.set_blend_mode(peniko::BlendMode::default());
                    self.scene.set_paint(Brush::Image(VelloImage {
                        image: ImageSource::external_texture(id, TextureRegion::Full, true),
                        sampler: peniko::ImageSampler::default()
                            .with_quality(peniko::ImageQuality::Low),
                    }));
                    self.scene.fill_rect(&kurbo::Rect::new(
                        0.,
                        0.,
                        f64::from(self.scene.width()),
                        f64::from(self.scene.height()),
                    ));
                }
            }
            self.scene.pop_layer();
        }
        self.scene.pop_layer();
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
        self.scene
            .set_aliasing_threshold((!draw.anti_aliasing.is_enabled()).then_some(127));
        self.scene.set_transform(draw.transform);
        self.scene.set_fill_rule(draw.fill_rule);
        self.scene
            .set_paint_transform(draw.brush_transform.unwrap_or(Affine::IDENTITY));

        let (blend, paint) = match (&paint, draw.composite.blend.compose) {
            (Brush::Solid(c), peniko::Compose::Copy) if c.components[3] == 0.0 => (
                peniko::BlendMode::new(peniko::Mix::Normal, peniko::Compose::Clear),
                Brush::Solid(peniko::Color::from_rgba8(0, 0, 0, 255)),
            ),
            _ => (draw.composite.blend, paint),
        };

        if blend.is_destructive() {
            self.fill_destructive(
                ClipRef::Fill {
                    transform: draw.transform,
                    shape: draw.shape,
                    fill_rule: draw.fill_rule,
                },
                blend,
                paint,
                draw.transform * draw.brush_transform.unwrap_or(Affine::IDENTITY),
            );
            self.scene.set_aliasing_threshold(None);
            return;
        }
        self.scene.set_blend_mode(blend);
        self.scene.set_paint(paint);

        match draw.shape {
            GeometryRef::Rect(r) => self.scene.fill_rect(&r),
            GeometryRef::RoundedRect(rr) => {
                let path = rr.to_path(self.tolerance);
                self.scene.fill_path(&path);
            }
            GeometryRef::Path(p) => self.scene.fill_path(p),
            GeometryRef::OwnedPath(p) => self.scene.fill_path(&p),
        }
        self.scene.set_aliasing_threshold(None);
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
        self.scene
            .set_aliasing_threshold((!draw.anti_aliasing.is_enabled()).then_some(127));
        self.scene.set_transform(draw.transform);
        self.scene.set_stroke(draw.stroke.clone());
        self.scene
            .set_paint_transform(draw.brush_transform.unwrap_or(Affine::IDENTITY));

        let (blend, paint) = match (&paint, draw.composite.blend.compose) {
            (Brush::Solid(c), peniko::Compose::Copy) if c.components[3] == 0.0 => (
                peniko::BlendMode::new(peniko::Mix::Normal, peniko::Compose::Clear),
                Brush::Solid(peniko::Color::from_rgba8(0, 0, 0, 255)),
            ),
            _ => (draw.composite.blend, paint),
        };

        if blend.is_destructive() {
            self.fill_destructive(
                ClipRef::Stroke {
                    transform: draw.transform,
                    shape: draw.shape,
                    stroke: draw.stroke,
                },
                blend,
                paint,
                draw.transform * draw.brush_transform.unwrap_or(Affine::IDENTITY),
            );
            self.scene.set_aliasing_threshold(None);
            return;
        }
        self.scene.set_blend_mode(blend);
        self.scene.set_paint(paint);

        match draw.shape {
            GeometryRef::Rect(r) => self.scene.stroke_rect(&r),
            GeometryRef::RoundedRect(rr) => {
                let path = rr.to_path(self.tolerance);
                self.scene.stroke_path(&path);
            }
            GeometryRef::Path(p) => self.scene.stroke_path(p),
            GeometryRef::OwnedPath(p) => self.scene.stroke_path(&p),
        }
        self.scene.set_aliasing_threshold(None);
    }

    fn glyph_run(
        &mut self,
        draw: GlyphRunRef<'_>,
        glyphs: &mut dyn Iterator<Item = imaging::record::Glyph>,
    ) {
        if self.error.is_some() {
            return;
        }
        self.scene
            .set_aliasing_threshold((!draw.anti_aliasing.is_enabled()).then_some(127));
        self.draw_glyph_run(draw, glyphs);
        self.scene.set_aliasing_threshold(None);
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
    use imaging::{Filter, MaskColorSpace, MaskMode, MaskRef, record};
    use peniko::{Blob, ImageAlphaType, ImageData, ImageFormat};
    use std::sync::Arc;

    #[test]
    fn traces_deferred_mask_failure_at_group_entry() {
        use imaging::{
            ExternalImage, Painter, SourceLocationRef,
            record::{AppliedMask, Group, Mask, replay},
        };

        let outer = ContextRef::widget(72, Some(SourceLocationRef::new("viewport.rs", 8, 2)));
        let inner = ContextRef::slot("mask image", None);
        let external = ExternalImage::new(1, 1, ImageAlphaType::AlphaPremultiplied);
        let mut mask = Scene::new();
        Painter::new(&mut mask).with_context_ref(inner, |mask| {
            mask.draw_image(&external, Affine::IDENTITY);
        });

        let mut drawing = Scene::new();
        let mask = drawing.define_mask(Mask::new(MaskMode::Alpha, mask));
        drawing.push_context_ref(outer);
        drawing.push_group(Group {
            mask: Some(AppliedMask::new(mask)),
            ..Group::default()
        });
        drawing.pop_context();
        drawing.push_context_ref(ContextRef::label("group exit", None));
        Painter::new(&mut drawing)
            .fill_rect(kurbo::Rect::new(0.0, 0.0, 8.0, 8.0), peniko::Color::WHITE);
        drawing.pop_group();
        drawing.pop_context();

        let mut native = VelloGpuScene::new(8, 8).unwrap();
        let mut sink = VelloGpuSceneSink::new(&mut native);
        sink.enable_context_trace();
        replay(&drawing, &mut sink);
        let mut contexts = Vec::new();
        assert!(matches!(
            sink.finish_impl(Some(&mut contexts)),
            Err(Error::UnboundImage(image)) if image == external
        ));
        assert_eq!(
            contexts,
            [ContextNote::from(outer), ContextNote::from(inner)]
        );
    }

    #[test]
    fn scene_sink_reports_clip_underflow() {
        let mut scene = VelloGpuScene::new(32, 32).unwrap();
        scene.reset();
        let mut sink = VelloGpuSceneSink::new(&mut scene);
        sink.pop_clip();
        assert!(matches!(
            sink.finish(),
            Err(Error::Internal("unbalanced clip stack"))
        ));
    }

    #[test]
    fn scene_sink_rejects_crossed_clip_and_group_stacks() {
        let mut scene = VelloGpuScene::new(32, 32).unwrap();
        let mut sink = VelloGpuSceneSink::new(&mut scene);
        sink.push_group(GroupRef::new());
        sink.push_clip(ClipRef::fill(kurbo::Rect::new(0.0, 0.0, 16.0, 16.0)));
        sink.pop_group();
        assert!(matches!(
            sink.finish(),
            Err(Error::Internal("unbalanced group stack"))
        ));
    }

    #[test]
    fn scene_sink_rejects_unsupported_filters() {
        for (filter, transform) in [
            (Filter::blur(1.0), Affine::skew(0.5, 0.0)),
            (Filter::blur_xy(1.0, f64::from(f32::MAX)), Affine::IDENTITY),
            (
                Filter::DropShadow {
                    dx: 0.0,
                    dy: 0.0,
                    std_deviation_x: 2.0,
                    std_deviation_y: 1.0,
                    color: peniko::Color::BLACK,
                },
                Affine::IDENTITY,
            ),
            (Filter::offset(f64::from(f32::MAX), 0.0), Affine::scale(2.0)),
        ] {
            let mut scene = VelloGpuScene::new(32, 32).unwrap();
            let mut sink = VelloGpuSceneSink::new(&mut scene);
            sink.push_group(
                GroupRef::new()
                    .with_filters(&[filter])
                    .with_filter_transform(transform),
            );
            sink.pop_group();
            assert!(matches!(sink.finish(), Err(Error::UnsupportedFilter)));
        }
    }

    #[test]
    fn scene_sink_rejects_unrepresentable_blur_parameters() {
        let mut scene = VelloGpuScene::new(32, 32).unwrap();
        let mut sink = VelloGpuSceneSink::new(&mut scene);
        sink.blurred_rounded_rect(BlurredRoundedRect {
            transform: Affine::IDENTITY,
            rect: kurbo::Rect::new(4.0, 4.0, 28.0, 28.0),
            color: peniko::Color::BLACK,
            radius: 4.0,
            std_dev: f64::MAX,
            composite: Composite::default(),
        });
        assert!(matches!(
            sink.finish(),
            Err(Error::UnsupportedBlurredRoundedRect)
        ));
    }

    #[test]
    fn scene_sink_rejects_image_brushes_without_resolver() {
        let mut scene = VelloGpuScene::new(32, 32).unwrap();
        scene.reset();
        let mut sink = VelloGpuSceneSink::new(&mut scene);
        let image = Brush::Image(ImageBrush::new(ImageData {
            data: Blob::new(Arc::new([255_u8; 16])),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width: 2,
            height: 2,
        }));
        sink.fill(FillRef::new(kurbo::Rect::new(0.0, 0.0, 8.0, 8.0), &image));
        assert!(matches!(sink.finish(), Err(Error::UnsupportedImageBrush)));
    }

    #[test]
    fn scene_sink_reports_unrenderable_glyphs() {
        let font = peniko::FontData::new(
            Blob::new(Arc::new(include_bytes!(
                "../../test_assets/fonts/NotoSans-Regular.ttf"
            ))),
            0,
        );
        let mut scene = VelloGpuScene::new(32, 32).unwrap();
        let mut sink = VelloGpuSceneSink::new(&mut scene);
        imaging::Painter::new(&mut sink)
            .glyphs(&font, peniko::Color::BLACK)
            .fill_glyphs([record::Glyph {
                id: u32::MAX,
                x: 0.0,
                y: 0.0,
            }]);
        assert!(matches!(
            sink.finish(),
            Err(Error::Internal("glyph rendering failed"))
        ));
    }

    #[test]
    fn scene_sink_rejects_destructive_glyph_blends() {
        let font = peniko::FontData::new(Blob::new(Arc::new([0_u8; 4])), 0);
        let mut scene = VelloGpuScene::new(32, 32).unwrap();
        let mut sink = VelloGpuSceneSink::new(&mut scene);
        imaging::Painter::new(&mut sink)
            .glyphs(&font, peniko::Color::BLACK)
            .composite(Composite::new(peniko::Compose::Copy.into(), 1.0))
            .fill_glyphs(core::iter::empty::<record::Glyph>());
        assert!(matches!(sink.finish(), Err(Error::UnsupportedGlyphBlend)));
    }

    #[test]
    fn standalone_sink_records_and_resets_luminance_masks() {
        let mut mask = Scene::new();
        mask.fill(FillRef::new(
            kurbo::Rect::new(0.0, 0.0, 8.0, 8.0),
            peniko::Color::WHITE,
        ));
        let mut scene = VelloGpuScene::new(32, 32).unwrap();
        scene.reset();
        let mut sink = VelloGpuSceneSink::new(&mut scene);
        sink.push_group(GroupRef::new().with_mask(MaskRef::new(
            MaskMode::Luminance {
                color_space: MaskColorSpace::Srgb,
            },
            &mask,
        )));
        sink.fill(FillRef::new(
            kurbo::Rect::new(1.0, 1.0, 7.0, 7.0),
            peniko::Color::BLACK,
        ));
        sink.pop_group();
        sink.finish().unwrap();
        assert_eq!(scene.masks.len(), 1);
        scene.reset();
        assert!(scene.masks.is_empty());
    }
}
