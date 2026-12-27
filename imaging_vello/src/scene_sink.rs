// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use super::Error;
use crate::vello::{self, Glyph as VelloGlyph};
use crate::{ExternalTexture, VelloScene};
use imaging::{
    BlurredRoundedRect, ClipRef, Composite, ContextRef, FillRef, GeometryRef, GlyphRunRef,
    GlyphStyle, GroupRef, MaskColorSpace, MaskMode, PaintSink, StrokeRef,
    record::{ContextNote, Scene, replay_transformed},
};
use kurbo::{Affine, Rect};
use peniko::{Brush, Fill};
use std::{boxed::Box, collections::HashMap, sync::Arc};

/// Borrowed adapter that streams `imaging` commands into an existing [`VelloScene`].
///
/// Use this when you want a backend-native retained scene without owning a full
/// [`crate::VelloRenderer`]. Call [`VelloSceneSink::finish`] after streaming to surface any
/// deferred translation errors and to confirm the Vello layer stack is balanced.
pub struct VelloSceneSink<'a> {
    scene: &'a mut vello::Scene,
    images: &'a mut Vec<Arc<ExternalTexture>>,
    renderer: &'a mut Option<Arc<()>>,
    binding_renderer: Option<&'a Arc<()>>,
    bindings: Option<&'a HashMap<imaging::ExternalImage, Arc<ExternalTexture>>>,
    finished: bool,
    surface_clip: Rect,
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

#[derive(Clone, Debug)]
struct PendingMask {
    scene: Scene,
    mode: MaskMode,
    transform: Affine,
    entry_contexts: Vec<ContextNote>,
}

#[derive(Clone, Debug)]
enum LayerFrame {
    Clip,
    Group { mask: Option<Box<PendingMask>> },
}

impl Drop for VelloSceneSink<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.scene.reset();
            self.images.clear();
            *self.renderer = None;
        }
    }
}

impl core::fmt::Debug for VelloSceneSink<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("VelloSceneSink")
            .field("surface_clip", &self.surface_clip)
            .field("error", &self.error)
            .field("layer_stack_depth", &self.layer_stack.len())
            .finish_non_exhaustive()
    }
}

impl<'a> VelloSceneSink<'a> {
    /// Wrap an existing [`VelloScene`].
    ///
    /// `surface_clip` is used as the fallback layer bounds for isolated groups that do not
    /// provide an explicit clip.
    pub fn new(scene: &'a mut VelloScene, surface_clip: Rect) -> Self {
        Self {
            scene: &mut scene.native,
            images: &mut scene.images,
            renderer: &mut scene.renderer,
            bindings: None,
            binding_renderer: None,
            finished: false,
            surface_clip,
            error: None,
            brushes: imaging::render::RasterBrushCache::default(),
            context_trace: None,
            layer_stack: Vec::new(),
        }
    }

    /// Record a scene using this renderer's external image bindings.
    pub fn with_renderer(
        scene: &'a mut VelloScene,
        surface_clip: Rect,
        renderer: &'a crate::VelloRenderer,
    ) -> Self {
        Self::with_bindings(
            scene,
            surface_clip,
            &renderer.state.external_images,
            &renderer.state.identity,
        )
    }

    pub(crate) fn with_bindings(
        scene: &'a mut VelloScene,
        surface_clip: Rect,
        bindings: &'a HashMap<imaging::ExternalImage, Arc<ExternalTexture>>,
        identity: &'a Arc<()>,
    ) -> Self {
        let wrong_renderer = scene
            .renderer
            .as_ref()
            .is_some_and(|held| !Arc::ptr_eq(held, identity));
        let mut sink = Self::new(scene, surface_clip);
        sink.bindings = Some(bindings);
        sink.binding_renderer = Some(identity);
        if wrong_renderer {
            sink.error = Some(Error::WrongRenderer);
        }
        sink
    }

    /// Complete recording and report translation or unbalanced-stack errors.
    ///
    /// Failed or unfinished recordings are discarded, releasing their image bindings.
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
            *self.renderer = None;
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

    fn brush_to_brush(
        &mut self,
        brush: imaging::BrushRef<'_>,
        transform: Affine,
        brush_transform: &mut Option<Affine>,
        composite: Composite,
    ) -> Option<Brush> {
        if let imaging::BrushRef::Image(imaging::ImageBrushRef {
            image: imaging::ImageRef::External(handle),
            mut sampler,
        }) = brush
        {
            let Some(binding) = self.bindings.and_then(|bindings| bindings.get(handle)) else {
                self.set_error_once(Error::UnboundImage(handle.clone()));
                return None;
            };
            *self.renderer = self.binding_renderer.cloned();
            if !self.images.iter().any(|held| Arc::ptr_eq(held, binding)) {
                self.images.push(Arc::clone(binding));
            }
            sampler.alpha *= composite.alpha;
            return Some(Brush::Image(peniko::ImageBrush {
                image: binding.image.clone(),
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
            Brush::Solid(_) | Brush::Gradient(_) | Brush::Image(_) => Some(brush),
        }
    }

    fn push_clip_frame(&mut self) {
        self.layer_stack.push(LayerFrame::Clip);
    }

    fn push_group_frame(&mut self, mask: Option<PendingMask>) {
        self.layer_stack.push(LayerFrame::Group {
            mask: mask.map(Box::new),
        });
    }

    fn pop_clip_frame(&mut self) -> bool {
        match self.layer_stack.pop() {
            Some(LayerFrame::Clip) => true,
            _ => {
                self.set_error_once(Error::UnbalancedLayerStack);
                false
            }
        }
    }

    fn pop_group_frame(&mut self) -> Option<Option<PendingMask>> {
        match self.layer_stack.pop() {
            Some(LayerFrame::Group { mask }) => Some(mask.map(|mask| *mask)),
            _ => {
                self.set_error_once(Error::UnbalancedLayerStack);
                None
            }
        }
    }

    fn draw_glyph_run(
        &mut self,
        mut glyph_run: GlyphRunRef<'_>,
        glyphs: &mut dyn Iterator<Item = imaging::record::Glyph>,
    ) {
        if glyph_run.composite.blend != peniko::BlendMode::default() {
            self.set_error_once(Error::UnsupportedGlyphBlend);
            return;
        }
        // The glyph builder applies composite alpha, including to color glyphs.
        let Some(paint) = self.brush_to_brush(
            glyph_run.brush,
            glyph_run.transform,
            &mut glyph_run.brush_transform,
            Composite::default(),
        ) else {
            return;
        };

        // Vello absorbs the run's uniform scale when hinting, but leaves the
        // embolden amount unchanged. Express expansion at that absorbed size.
        let [a, b, c, d, _, _] = glyph_run.transform.as_coeffs();
        let embolden_scale = if glyph_run.pixel_snap.hints() && a == d && b == 0.0 && c == 0.0 {
            a
        } else {
            1.0
        };
        let embolden = glyph_run.font_embolden * embolden_scale;
        let builder = self
            .scene
            .draw_glyphs(glyph_run.font)
            .transform(glyph_run.transform)
            .font_size(glyph_run.font_size)
            .font_embolden(vello::FontEmbolden::new(kurbo::Diagonal2::new(
                embolden.x, embolden.y,
            )))
            .hint(glyph_run.pixel_snap.hints())
            .normalized_coords(glyph_run.normalized_coords)
            .brush(&paint);
        let builder = builder.brush_transform(glyph_run.brush_transform);
        let builder = builder.brush_alpha(glyph_run.composite.alpha);
        // Vello applies the glyph transform to outlines in y-up font space,
        // before it flips them into the scene. Imaging specifies y-down space.
        let builder = builder.glyph_transform(
            glyph_run
                .glyph_transform
                .map(|transform| Affine::FLIP_Y * transform * Affine::FLIP_Y),
        );
        let glyphs = glyphs.map(|glyph| VelloGlyph {
            id: glyph.id,
            x: glyph.x,
            y: glyph_run.baseline_y(glyph.y),
        });
        let style = match glyph_run.style {
            GlyphStyle::Fill => peniko::StyleRef::Fill(Fill::NonZero),
            GlyphStyle::Stroke(stroke) => peniko::StyleRef::Stroke(stroke),
        };
        builder.draw(style, glyphs);
    }

    fn draw_blurred_rounded_rect(&mut self, draw: BlurredRoundedRect) {
        if draw.composite.blend != peniko::BlendMode::default() {
            self.set_error_once(Error::UnsupportedBlurredRoundedRectBlend);
            return;
        }
        self.scene.draw_blurred_rounded_rect(
            draw.transform,
            draw.rect,
            draw.color.multiply_alpha(draw.composite.alpha),
            draw.radius,
            draw.std_dev,
        );
    }

    fn replay_mask(&mut self, mask: PendingMask) {
        let previous_contexts = self
            .context_trace
            .as_mut()
            .map(|trace| std::mem::replace(&mut trace.active, mask.entry_contexts));
        replay_transformed(&mask.scene, self, mask.transform);
        if let (Some(trace), Some(previous)) = (&mut self.context_trace, previous_contexts) {
            trace.active = previous;
        }
    }
}

impl PaintSink for VelloSceneSink<'_> {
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

        match clip {
            ClipRef::Fill {
                transform,
                shape,
                fill_rule,
            } => match shape {
                GeometryRef::Rect(r) => self.scene.push_clip_layer(fill_rule, transform, &r),
                GeometryRef::RoundedRect(rr) => {
                    self.scene.push_clip_layer(fill_rule, transform, &rr);
                }
                GeometryRef::Path(p) => self.scene.push_clip_layer(fill_rule, transform, p),
                GeometryRef::OwnedPath(p) => self.scene.push_clip_layer(fill_rule, transform, &p),
            },
            ClipRef::Stroke {
                transform,
                shape,
                stroke,
            } => match shape {
                GeometryRef::Rect(r) => self.scene.push_clip_layer(stroke, transform, &r),
                GeometryRef::RoundedRect(rr) => self.scene.push_clip_layer(stroke, transform, &rr),
                GeometryRef::Path(p) => self.scene.push_clip_layer(stroke, transform, p),
                GeometryRef::OwnedPath(p) => self.scene.push_clip_layer(stroke, transform, &p),
            },
        }
        self.push_clip_frame();
    }

    fn pop_clip(&mut self) {
        if self.error.is_some() {
            return;
        }
        if !self.pop_clip_frame() {
            return;
        }
        self.scene.pop_layer();
    }

    fn push_group(&mut self, group: GroupRef<'_>) {
        if self.error.is_some() {
            return;
        }
        if !group.backdrop_filters.is_empty() {
            self.set_error_once(Error::UnsupportedBackdropFilter);
            return;
        }
        if !group.filters.is_empty() {
            self.set_error_once(Error::UnsupportedFilter);
            return;
        }
        if group.mask.as_ref().is_some_and(|mask| {
            matches!(
                mask.mask.mode,
                MaskMode::Luminance {
                    color_space: MaskColorSpace::LinearSrgb,
                }
            )
        }) {
            self.set_error_once(Error::UnsupportedMask);
            return;
        }
        if let Some(clip) = group.clip {
            match clip {
                ClipRef::Fill {
                    transform,
                    shape,
                    fill_rule,
                } => match shape {
                    GeometryRef::Rect(r) => self.scene.push_layer(
                        fill_rule,
                        group.composite.blend,
                        group.composite.alpha,
                        transform,
                        &r,
                    ),
                    GeometryRef::RoundedRect(rr) => self.scene.push_layer(
                        fill_rule,
                        group.composite.blend,
                        group.composite.alpha,
                        transform,
                        &rr,
                    ),
                    GeometryRef::Path(p) => self.scene.push_layer(
                        fill_rule,
                        group.composite.blend,
                        group.composite.alpha,
                        transform,
                        p,
                    ),
                    GeometryRef::OwnedPath(p) => self.scene.push_layer(
                        fill_rule,
                        group.composite.blend,
                        group.composite.alpha,
                        transform,
                        &p,
                    ),
                },
                ClipRef::Stroke {
                    transform,
                    shape,
                    stroke,
                } => match shape {
                    GeometryRef::Rect(r) => self.scene.push_layer(
                        stroke,
                        group.composite.blend,
                        group.composite.alpha,
                        transform,
                        &r,
                    ),
                    GeometryRef::RoundedRect(rr) => self.scene.push_layer(
                        stroke,
                        group.composite.blend,
                        group.composite.alpha,
                        transform,
                        &rr,
                    ),
                    GeometryRef::Path(p) => self.scene.push_layer(
                        stroke,
                        group.composite.blend,
                        group.composite.alpha,
                        transform,
                        p,
                    ),
                    GeometryRef::OwnedPath(p) => self.scene.push_layer(
                        stroke,
                        group.composite.blend,
                        group.composite.alpha,
                        transform,
                        &p,
                    ),
                },
            }
        } else {
            self.scene.push_layer(
                Fill::NonZero,
                group.composite.blend,
                group.composite.alpha,
                Affine::IDENTITY,
                &self.surface_clip,
            );
        }
        self.push_group_frame(group.mask.map(|mask| {
            PendingMask {
                scene: mask.mask.scene.clone(),
                mode: mask.mask.mode,
                transform: mask.transform,
                entry_contexts: self
                    .context_trace
                    .as_ref()
                    .map_or_else(Vec::new, |trace| trace.active.clone()),
            }
        }));
    }

    fn pop_group(&mut self) {
        if self.error.is_some() {
            return;
        }
        let Some(mask) = self.pop_group_frame() else {
            return;
        };
        if let Some(mask) = mask {
            match mask.mode {
                MaskMode::Alpha => self.scene.push_layer(
                    Fill::NonZero,
                    peniko::Compose::DestIn,
                    1.0,
                    Affine::IDENTITY,
                    &self.surface_clip,
                ),
                MaskMode::Luminance {
                    color_space: MaskColorSpace::Srgb,
                } => self.scene.push_luminance_mask_layer(
                    Fill::NonZero,
                    1.0,
                    Affine::IDENTITY,
                    &self.surface_clip,
                ),
                MaskMode::Luminance {
                    color_space: MaskColorSpace::LinearSrgb,
                } => unreachable!("rejected during group push"),
            }
            // Render the mask normally into an isolated source. DestIn uses its final alpha,
            // preserving overlap, blend modes, nested groups, and image sampling.
            self.replay_mask(mask);
            self.scene.pop_layer();
        }
        self.scene.pop_layer();
    }

    fn fill(&mut self, mut draw: FillRef<'_>) {
        if self.error.is_some() {
            return;
        }
        if !draw.anti_aliasing.is_enabled() {
            self.set_error_once(Error::UnsupportedAntiAliasing);
            return;
        }

        let Some(paint) = self.brush_to_brush(
            draw.brush,
            draw.transform,
            &mut draw.brush_transform,
            draw.composite,
        ) else {
            return;
        };

        let (blend, paint) = match (&paint, draw.composite.blend.compose) {
            (Brush::Solid(c), peniko::Compose::Copy) if c.components[3] == 0.0 => (
                peniko::BlendMode::new(peniko::Mix::Normal, peniko::Compose::DestOut),
                Brush::Solid(peniko::Color::from_rgba8(0, 0, 0, 255)),
            ),
            _ => (draw.composite.blend, paint),
        };

        if blend != peniko::BlendMode::default() {
            match &draw.shape {
                GeometryRef::Rect(r) => {
                    self.scene
                        .push_layer(draw.fill_rule, blend, 1.0, draw.transform, r);
                }
                GeometryRef::RoundedRect(rr) => {
                    self.scene
                        .push_layer(draw.fill_rule, blend, 1.0, draw.transform, rr);
                }
                GeometryRef::Path(p) => {
                    self.scene
                        .push_layer(draw.fill_rule, blend, 1.0, draw.transform, *p);
                }
                GeometryRef::OwnedPath(p) => {
                    self.scene
                        .push_layer(draw.fill_rule, blend, 1.0, draw.transform, p);
                }
            }
            self.push_group_frame(None);
        }

        match draw.shape {
            GeometryRef::Rect(r) => {
                self.scene.fill(
                    draw.fill_rule,
                    draw.transform,
                    &paint,
                    draw.brush_transform,
                    &r,
                );
            }
            GeometryRef::RoundedRect(rr) => {
                self.scene.fill(
                    draw.fill_rule,
                    draw.transform,
                    &paint,
                    draw.brush_transform,
                    &rr,
                );
            }
            GeometryRef::Path(p) => {
                self.scene.fill(
                    draw.fill_rule,
                    draw.transform,
                    &paint,
                    draw.brush_transform,
                    p,
                );
            }
            GeometryRef::OwnedPath(p) => {
                self.scene.fill(
                    draw.fill_rule,
                    draw.transform,
                    &paint,
                    draw.brush_transform,
                    &p,
                );
            }
        }

        if blend != peniko::BlendMode::default() {
            if self.pop_group_frame().is_none() {
                return;
            }
            self.scene.pop_layer();
        }
    }

    fn stroke(&mut self, mut draw: StrokeRef<'_>) {
        if self.error.is_some() {
            return;
        }
        if !draw.anti_aliasing.is_enabled() {
            self.set_error_once(Error::UnsupportedAntiAliasing);
            return;
        }

        let Some(paint) = self.brush_to_brush(
            draw.brush,
            draw.transform,
            &mut draw.brush_transform,
            draw.composite,
        ) else {
            return;
        };

        let (blend, paint) = match (&paint, draw.composite.blend.compose) {
            (Brush::Solid(c), peniko::Compose::Copy) if c.components[3] == 0.0 => (
                peniko::BlendMode::new(peniko::Mix::Normal, peniko::Compose::DestOut),
                Brush::Solid(peniko::Color::from_rgba8(0, 0, 0, 255)),
            ),
            _ => (draw.composite.blend, paint),
        };

        if blend != peniko::BlendMode::default() {
            match &draw.shape {
                GeometryRef::Rect(r) => {
                    self.scene
                        .push_layer(draw.stroke, blend, 1.0, draw.transform, r);
                }
                GeometryRef::RoundedRect(rr) => {
                    self.scene
                        .push_layer(draw.stroke, blend, 1.0, draw.transform, rr);
                }
                GeometryRef::Path(p) => {
                    self.scene
                        .push_layer(draw.stroke, blend, 1.0, draw.transform, *p);
                }
                GeometryRef::OwnedPath(p) => {
                    self.scene
                        .push_layer(draw.stroke, blend, 1.0, draw.transform, p);
                }
            }
            self.push_group_frame(None);
        }

        match draw.shape {
            GeometryRef::Rect(r) => {
                self.scene.stroke(
                    draw.stroke,
                    draw.transform,
                    &paint,
                    draw.brush_transform,
                    &r,
                );
            }
            GeometryRef::RoundedRect(rr) => {
                self.scene.stroke(
                    draw.stroke,
                    draw.transform,
                    &paint,
                    draw.brush_transform,
                    &rr,
                );
            }
            GeometryRef::Path(p) => {
                self.scene
                    .stroke(draw.stroke, draw.transform, &paint, draw.brush_transform, p);
            }
            GeometryRef::OwnedPath(p) => {
                self.scene.stroke(
                    draw.stroke,
                    draw.transform,
                    &paint,
                    draw.brush_transform,
                    &p,
                );
            }
        }

        if blend != peniko::BlendMode::default() {
            if self.pop_group_frame().is_none() {
                return;
            }
            self.scene.pop_layer();
        }
    }

    fn glyph_run(
        &mut self,
        draw: GlyphRunRef<'_>,
        glyphs: &mut dyn Iterator<Item = imaging::record::Glyph>,
    ) {
        if self.error.is_some() {
            return;
        }
        if !draw.anti_aliasing.is_enabled() {
            self.set_error_once(Error::UnsupportedAntiAliasing);
            return;
        }
        self.draw_glyph_run(draw, glyphs);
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
    use imaging::{Filter, MaskRef};
    use peniko::{Blob, Color, FontData};
    use std::sync::Arc;

    #[test]
    fn traces_deferred_mask_failure_at_group_entry() {
        use imaging::{
            ExternalImage, Painter, SourceLocationRef,
            record::{AppliedMask, Group, Mask, replay},
        };

        let outer = ContextRef::widget(72, Some(SourceLocationRef::new("viewport.rs", 8, 2)));
        let inner = ContextRef::slot("mask image", None);
        let external = ExternalImage::new(1, 1, peniko::ImageAlphaType::AlphaPremultiplied);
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
        Painter::new(&mut drawing).fill_rect(Rect::new(0.0, 0.0, 8.0, 8.0), Color::WHITE);
        drawing.pop_group();
        drawing.pop_context();

        let mut native = VelloScene::new();
        let mut sink = VelloSceneSink::new(&mut native, Rect::new(0.0, 0.0, 8.0, 8.0));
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
    fn vello_scene_sink_reports_unbalanced_layer_stack() {
        let mut scene = VelloScene::new();
        let mut sink = VelloSceneSink::new(&mut scene, Rect::new(0.0, 0.0, 32.0, 32.0));
        sink.pop_group();
        assert!(matches!(sink.finish(), Err(Error::UnbalancedLayerStack)));
    }

    #[test]
    fn reports_unsupported_binary_edges() {
        let mut scene = VelloScene::new();
        let mut sink = VelloSceneSink::new(&mut scene, Rect::new(0., 0., 32., 32.));
        sink.fill(
            FillRef::new(Rect::new(0., 0., 8., 8.), Color::WHITE)
                .anti_aliasing(imaging::AntiAliasing::Disabled),
        );
        assert!(matches!(sink.finish(), Err(Error::UnsupportedAntiAliasing)));
    }

    #[test]
    fn vello_scene_sink_rejects_filters() {
        let mut scene = VelloScene::new();
        let mut sink = VelloSceneSink::new(&mut scene, Rect::new(0.0, 0.0, 32.0, 32.0));
        sink.push_group(GroupRef::new().with_filters(&[Filter::blur(2.0)]));
        assert!(matches!(sink.finish(), Err(Error::UnsupportedFilter)));
    }

    #[test]
    fn vello_scene_sink_accepts_glyph_brush_transforms() {
        const TEST_FONT_BYTES: &[u8] = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../test_assets/fonts/NotoSans-Regular.ttf"
        ));

        let font = FontData::new(Blob::new(Arc::new(TEST_FONT_BYTES)), 0);
        let mut glyphs = [imaging::record::Glyph {
            id: 1,
            x: 0.0,
            y: 0.0,
        }]
        .into_iter();

        let mut scene = VelloScene::new();
        let mut sink = VelloSceneSink::new(&mut scene, Rect::new(0.0, 0.0, 32.0, 32.0));
        sink.glyph_run(
            GlyphRunRef::new(&font, GlyphStyle::Fill, Color::BLACK)
                .brush_transform(Some(Affine::translate((-200.0, 0.0)))),
            &mut glyphs,
        );
        sink.finish().expect("glyph brush transform should encode");
    }

    #[test]
    fn vello_scene_sink_supports_luminance_masks() {
        let mut mask = Scene::new();
        mask.fill(FillRef::new(Rect::new(0.0, 0.0, 16.0, 16.0), Color::WHITE));

        let mut scene = VelloScene::new();
        let mut sink = VelloSceneSink::new(&mut scene, Rect::new(0.0, 0.0, 32.0, 32.0));
        sink.push_group(GroupRef::new().with_mask(MaskRef::new(
            MaskMode::Luminance {
                color_space: MaskColorSpace::Srgb,
            },
            &mask,
        )));
        sink.fill(FillRef::new(Rect::new(4.0, 4.0, 20.0, 20.0), Color::BLACK));
        sink.pop_group();
        assert!(matches!(sink.finish(), Ok(())));
    }

    #[test]
    fn vello_scene_sink_rejects_linear_luminance_masks() {
        let mask = Scene::new();
        let mut scene = VelloScene::new();
        let mut sink = VelloSceneSink::new(&mut scene, Rect::new(0.0, 0.0, 32.0, 32.0));
        sink.push_group(GroupRef::new().with_mask(MaskRef::new(
            MaskMode::Luminance {
                color_space: MaskColorSpace::LinearSrgb,
            },
            &mask,
        )));
        sink.pop_group();
        assert!(matches!(sink.finish(), Err(Error::UnsupportedMask)));
    }

    #[test]
    fn vello_scene_sink_supports_alpha_masks() {
        let mut mask = Scene::new();
        mask.fill(FillRef::new(Rect::new(0.0, 0.0, 16.0, 16.0), Color::WHITE));

        let mut scene = VelloScene::new();
        let mut sink = VelloSceneSink::new(&mut scene, Rect::new(0.0, 0.0, 32.0, 32.0));
        sink.push_group(GroupRef::new().with_mask(MaskRef::new(MaskMode::Alpha, &mask)));
        sink.fill(FillRef::new(Rect::new(4.0, 4.0, 20.0, 20.0), Color::BLACK));
        sink.pop_group();
        sink.finish().unwrap();
    }
}
