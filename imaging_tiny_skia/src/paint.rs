// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use kurbo::Stroke as KurboStroke;

// Portions of this file are derived from the Floem tiny-skia renderer,
// from the Floem project at https://github.com/lapce/floem, under the MIT license.

use super::brushes::brush_to_paint;
use super::composite::{BlendStrategy, TinyBlendMode, apply_layer, determine_blend_strategy};
use super::filters::{apply_group_filters, gaussian_box_radii, render_cached_blurred_rounded_rect};
use super::geometry::{
    affine_to_skia, f64_to_f32, f64_to_u32, is_axis_aligned, kurbo_stroke_to_tiny_stroke,
    rect_to_int_rect, shape_to_path, to_skia_rect,
};
use super::images::{cache_image_pixmap, image_brush_pixmap, render_cached_image_rect};
use super::layers::{ClipPath, GroupFrame, Layer, to_fill_rule};
use super::renderer::TinySkiaRender;
use super::text::draw_glyphs_into_layer;
use crate::Error;
use alloc::vec::Vec;
#[cfg(feature = "libm")]
#[allow(unused_imports, reason = "std provides inherent float methods")]
use core_maths::CoreFloat as _;
use imaging::filter::FilterEffectsRef;
use imaging::record::Scene;
use imaging::{
    BlurredRoundedRect, ClipRef, Composite, FillRef, Filter, GlyphRunRef, GroupRef, PaintSink,
    StrokeRef,
};
use kurbo::{Affine, Point, Rect, Shape};
use peniko::kurbo::Size;
use peniko::{BrushRef, Color};
use tiny_skia::{FillRule, Paint, Pixmap, Transform};

impl Layer<'_> {
    fn try_fill_solid_rect_fast(&mut self, rect: Rect, color: Color) -> bool {
        if self.active_mask().is_some() {
            return false;
        }

        let coeffs = self.device_transform().as_coeffs();
        if coeffs[0] != 1.0 || coeffs[1] != 0.0 || coeffs[2] != 0.0 || coeffs[3] != 1.0 {
            return false;
        }

        let c = color.to_rgba8();
        if c.a != 255 {
            return false;
        }

        let device = self.device_transform().transform_rect_bbox(rect);
        // Fractional edges need the rasterizer's coverage rule.
        if device != device.round() {
            return false;
        }
        let Some(device_rect) = rect_to_int_rect(device) else {
            return false;
        };

        let width = match i32::try_from(device_rect.width()) {
            Ok(value) => value,
            Err(_) => return false,
        };
        let height = match i32::try_from(device_rect.height()) {
            Ok(value) => value,
            Err(_) => return false,
        };
        let mut device_rect = Rect::new(
            f64::from(device_rect.x()),
            f64::from(device_rect.y()),
            f64::from(device_rect.x() + width),
            f64::from(device_rect.y() + height),
        );
        if let Some(simple_clip) = self.simple_clip {
            device_rect = device_rect.intersect(simple_clip);
            if device_rect.is_zero_area() {
                return true;
            }
        }

        let x0 = f64_to_u32(device_rect.x0.max(0.0));
        let y0 = f64_to_u32(device_rect.y0.max(0.0));
        let x1 = f64_to_u32(device_rect.x1.min(f64::from(self.pixmap.width())));
        let y1 = f64_to_u32(device_rect.y1.min(f64::from(self.pixmap.height())));

        if x0 >= x1 || y0 >= y1 {
            return true;
        }

        self.mark_drawn_local_rect(Rect::new(
            f64::from(x0),
            f64::from(y0),
            f64::from(x1),
            f64::from(y1),
        ));

        let fill = tiny_skia::Color::from_rgba8(c.r, c.g, c.b, c.a)
            .premultiply()
            .to_color_u8();
        let width = match usize::try_from(self.pixmap.width()) {
            Ok(value) => value,
            Err(_) => return false,
        };
        let pixels = self.pixmap.pixels_mut();
        let x0 = match usize::try_from(x0) {
            Ok(value) => value,
            Err(_) => return false,
        };
        let y0 = match usize::try_from(y0) {
            Ok(value) => value,
            Err(_) => return false,
        };
        let x1 = match usize::try_from(x1) {
            Ok(value) => value,
            Err(_) => return false,
        };
        let y1 = match usize::try_from(y1) {
            Ok(value) => value,
            Err(_) => return false,
        };
        for y in y0..y1 {
            let start = y * width + x0;
            let end = y * width + x1;
            pixels[start..end].fill(fill);
        }

        true
    }

    pub(super) fn try_fill_rect_with_paint_fast(&mut self, rect: Rect, paint: &Paint<'_>) -> bool {
        if !is_axis_aligned(self.device_transform()) {
            return false;
        }

        let Some(device_rect) = to_skia_rect(self.device_transform().transform_rect_bbox(rect))
        else {
            return false;
        };

        let mut paint = paint.clone();
        // The shader already contains the brush transform; only move it into device space.
        paint
            .shader
            .transform(affine_to_skia(self.device_transform()));
        self.materialize_simple_clip_mask();
        let clip_mask = self.clip.is_some().then_some(&self.mask);
        self.pixmap
            .fill_rect(device_rect, &paint, Transform::identity(), clip_mask);
        true
    }

    /// Renders the pixmap at the position and transforms it with the given transform.
    /// x and y should have already been scaled by the window scale
    fn stroke_with_brush_transform<'b, 's>(
        &mut self,
        shape: &impl Shape,
        brush: impl Into<BrushRef<'b>>,
        stroke: &'s KurboStroke,
        brush_transform: Option<Affine>,
    ) {
        self.stroke_with_brush_transform_and_mode(
            shape,
            brush,
            stroke,
            brush_transform,
            1.0,
            TinyBlendMode::SourceOver,
        );
    }

    fn stroke_with_brush_transform_and_mode<'b, 's>(
        &mut self,
        shape: &impl Shape,
        brush: impl Into<BrushRef<'b>>,
        stroke: &'s KurboStroke,
        brush_transform: Option<Affine>,
        opacity: f32,
        blend_mode: TinyBlendMode,
    ) {
        let path = try_ret!(shape_to_path(shape));
        let brush = brush.into();
        if let BrushRef::Image(image) = brush {
            let image_pixmap = try_ret!(image_brush_pixmap(&image));
            self.stroke_image_with_pixmap_and_mode(
                shape,
                &image_pixmap,
                &image,
                stroke,
                brush_transform,
                opacity,
                blend_mode,
            );
            return;
        }

        self.mark_stroke_bounds(shape, stroke);
        let stroke = kurbo_stroke_to_tiny_stroke(stroke);
        self.materialize_simple_clip_mask();
        let clip_mask = self.clip.is_some().then_some(&self.mask);
        let mut paint = try_ret!(brush_to_paint(brush, brush_transform, opacity, blend_mode));
        paint.anti_alias = self.anti_alias;
        self.pixmap
            .stroke_path(&path, &paint, &stroke, self.skia_transform(), clip_mask);
    }

    pub(super) fn fill<'b>(&mut self, shape: &impl Shape, brush: impl Into<BrushRef<'b>>) {
        self.fill_with_brush_transform(shape, FillRule::Winding, brush, None);
    }

    pub(super) fn fill_with_brush_transform<'b>(
        &mut self,
        shape: &impl Shape,
        fill_rule: FillRule,
        brush: impl Into<BrushRef<'b>>,
        brush_transform: Option<Affine>,
    ) {
        self.fill_with_brush_transform_and_mode(
            shape,
            fill_rule,
            brush,
            brush_transform,
            1.0,
            TinyBlendMode::SourceOver,
        );
    }

    pub(super) fn fill_with_brush_transform_and_mode<'b>(
        &mut self,
        shape: &impl Shape,
        fill_rule: FillRule,
        brush: impl Into<BrushRef<'b>>,
        brush_transform: Option<Affine>,
        opacity: f32,
        blend_mode: TinyBlendMode,
    ) {
        let brush = brush.into();
        if let BrushRef::Image(image) = brush {
            let image_pixmap = try_ret!(image_brush_pixmap(&image));
            self.fill_image_with_pixmap_and_mode(
                shape,
                fill_rule,
                &image_pixmap,
                &image,
                brush_transform,
                opacity,
                blend_mode,
            );
            return;
        }

        if let Some(rect) = shape.as_rect()
            && let BrushRef::Solid(color) = brush
            && blend_mode == TinyBlendMode::SourceOver
            && opacity >= 1.0
            && self.try_fill_solid_rect_fast(rect, color)
        {
            return;
        }

        let mut paint = try_ret!(brush_to_paint(brush, brush_transform, opacity, blend_mode));
        paint.anti_alias = self.anti_alias;
        self.mark_drawn_rect_inflated(shape.bounding_box(), self.transform, 2.0);
        // The native aliased rectangle shortcut truncates fractional edges.
        if self.anti_alias
            && let Some(rect) = shape.as_rect()
        {
            if !self.try_fill_rect_with_paint_fast(rect, &paint) {
                let rect = try_ret!(to_skia_rect(rect));
                self.materialize_simple_clip_mask();
                let clip_mask = self.clip.is_some().then_some(&self.mask);
                self.pixmap
                    .fill_rect(rect, &paint, self.skia_transform(), clip_mask);
            }
        } else {
            let path = try_ret!(shape_to_path(shape));
            self.materialize_simple_clip_mask();
            let clip_mask = self.clip.is_some().then_some(&self.mask);
            self.pixmap
                .fill_path(&path, &paint, fill_rule, self.skia_transform(), clip_mask);
        }
    }
}

impl<'renderer, 'target> TinySkiaRender<'renderer, 'target> {
    fn brush_to_owned(
        &mut self,
        brush: imaging::BrushRef<'_>,
        transform: Affine,
        brush_transform: &mut Option<Affine>,
    ) -> Option<peniko::Brush> {
        if matches!(brush, imaging::BrushRef::Image(image) if image.as_raster().is_none()) {
            self.error = Some(Error::UnsupportedExternalImage);
            return None;
        }
        self.brushes
            .resolve(brush, transform, brush_transform, |_, _| {
                crate::TinySkiaRenderer::new()
            })
            .map_err(|error| self.error = Some(Error::Pattern(error)))
            .ok()
    }

    fn try_fill_cached_image_rect(
        &mut self,
        image: &peniko::ImageBrush,
        rect: Rect,
        draw: &FillRef<'_>,
    ) -> bool {
        if let BlendStrategy::SinglePass(blend_mode) =
            determine_blend_strategy(&draw.composite.blend)
        {
            let cache_color = self.cache_color;
            let transform = draw.transform;
            let brush_transform = draw.brush_transform;
            let (caches, layers) = (&mut self.caches, &mut self.layers);
            let layer = layers
                .last_mut()
                .expect("TinySkiaRenderer always has a root layer");
            layer.transform = transform;
            return render_cached_image_rect(
                caches,
                cache_color,
                layer,
                image,
                rect,
                transform,
                brush_transform,
                draw.composite.alpha,
                blend_mode,
            );
        }

        let Some(mut child) = self.new_composite_child_layer(draw.composite, draw.transform) else {
            return false;
        };
        if !render_cached_image_rect(
            self.caches,
            self.cache_color,
            &mut child,
            image,
            rect,
            draw.transform,
            draw.brush_transform,
            1.0,
            TinyBlendMode::SourceOver,
        ) {
            return false;
        }

        let parent = self.current_layer_mut();
        apply_layer(&child, parent);
        true
    }

    fn fill_geometry<'b>(
        layer: &mut Layer<'_>,
        shape: &imaging::GeometryRef<'_>,
        fill_rule: FillRule,
        brush: impl Into<BrushRef<'b>>,
        brush_transform: Option<Affine>,
    ) {
        match shape {
            imaging::GeometryRef::Rect(rect) => {
                layer.fill_with_brush_transform(rect, fill_rule, brush, brush_transform);
            }
            imaging::GeometryRef::RoundedRect(rect) => {
                layer.fill_with_brush_transform(rect, fill_rule, brush, brush_transform);
            }
            imaging::GeometryRef::Path(path) => {
                layer.fill_with_brush_transform(path, fill_rule, brush, brush_transform);
            }
            imaging::GeometryRef::OwnedPath(path) => {
                layer.fill_with_brush_transform(path, fill_rule, brush, brush_transform);
            }
        }
    }

    fn fill_geometry_with_mode<'b>(
        layer: &mut Layer<'_>,
        shape: &imaging::GeometryRef<'_>,
        fill_rule: FillRule,
        brush: impl Into<BrushRef<'b>>,
        brush_transform: Option<Affine>,
        opacity: f32,
        blend_mode: TinyBlendMode,
    ) {
        match shape {
            imaging::GeometryRef::Rect(rect) => layer.fill_with_brush_transform_and_mode(
                rect,
                fill_rule,
                brush,
                brush_transform,
                opacity,
                blend_mode,
            ),
            imaging::GeometryRef::RoundedRect(rect) => layer.fill_with_brush_transform_and_mode(
                rect,
                fill_rule,
                brush,
                brush_transform,
                opacity,
                blend_mode,
            ),
            imaging::GeometryRef::Path(path) => layer.fill_with_brush_transform_and_mode(
                path,
                fill_rule,
                brush,
                brush_transform,
                opacity,
                blend_mode,
            ),
            imaging::GeometryRef::OwnedPath(path) => layer.fill_with_brush_transform_and_mode(
                path,
                fill_rule,
                brush,
                brush_transform,
                opacity,
                blend_mode,
            ),
        }
    }

    fn fill_image_geometry_with_mode(
        layer: &mut Layer<'_>,
        shape: &imaging::GeometryRef<'_>,
        fill_rule: FillRule,
        image_pixmap: &Pixmap,
        image: &peniko::ImageBrush,
        brush_transform: Option<Affine>,
        opacity: f32,
        blend_mode: TinyBlendMode,
    ) {
        match shape {
            imaging::GeometryRef::Rect(rect) => layer.fill_image_with_pixmap_and_mode(
                rect,
                fill_rule,
                image_pixmap,
                image,
                brush_transform,
                opacity,
                blend_mode,
            ),
            imaging::GeometryRef::RoundedRect(rect) => layer.fill_image_with_pixmap_and_mode(
                rect,
                fill_rule,
                image_pixmap,
                image,
                brush_transform,
                opacity,
                blend_mode,
            ),
            imaging::GeometryRef::Path(path) => layer.fill_image_with_pixmap_and_mode(
                path,
                fill_rule,
                image_pixmap,
                image,
                brush_transform,
                opacity,
                blend_mode,
            ),
            imaging::GeometryRef::OwnedPath(path) => layer.fill_image_with_pixmap_and_mode(
                path,
                fill_rule,
                image_pixmap,
                image,
                brush_transform,
                opacity,
                blend_mode,
            ),
        }
    }

    fn stroke_geometry<'b>(
        layer: &mut Layer<'_>,
        shape: &imaging::GeometryRef<'_>,
        brush: impl Into<BrushRef<'b>>,
        stroke: &KurboStroke,
        brush_transform: Option<Affine>,
    ) {
        match shape {
            imaging::GeometryRef::Rect(rect) => {
                layer.stroke_with_brush_transform(rect, brush, stroke, brush_transform);
            }
            imaging::GeometryRef::RoundedRect(rect) => {
                layer.stroke_with_brush_transform(rect, brush, stroke, brush_transform);
            }
            imaging::GeometryRef::Path(path) => {
                layer.stroke_with_brush_transform(path, brush, stroke, brush_transform);
            }
            imaging::GeometryRef::OwnedPath(path) => {
                layer.stroke_with_brush_transform(path, brush, stroke, brush_transform);
            }
        }
    }

    fn stroke_geometry_with_mode<'b>(
        layer: &mut Layer<'_>,
        shape: &imaging::GeometryRef<'_>,
        brush: impl Into<BrushRef<'b>>,
        stroke: &KurboStroke,
        brush_transform: Option<Affine>,
        opacity: f32,
        blend_mode: TinyBlendMode,
    ) {
        match shape {
            imaging::GeometryRef::Rect(rect) => layer.stroke_with_brush_transform_and_mode(
                rect,
                brush,
                stroke,
                brush_transform,
                opacity,
                blend_mode,
            ),
            imaging::GeometryRef::RoundedRect(rect) => layer.stroke_with_brush_transform_and_mode(
                rect,
                brush,
                stroke,
                brush_transform,
                opacity,
                blend_mode,
            ),
            imaging::GeometryRef::Path(path) => layer.stroke_with_brush_transform_and_mode(
                path,
                brush,
                stroke,
                brush_transform,
                opacity,
                blend_mode,
            ),
            imaging::GeometryRef::OwnedPath(path) => layer.stroke_with_brush_transform_and_mode(
                path,
                brush,
                stroke,
                brush_transform,
                opacity,
                blend_mode,
            ),
        }
    }

    fn stroke_image_geometry_with_mode(
        layer: &mut Layer<'_>,
        shape: &imaging::GeometryRef<'_>,
        image_pixmap: &Pixmap,
        image: &peniko::ImageBrush,
        stroke: &KurboStroke,
        brush_transform: Option<Affine>,
        opacity: f32,
        blend_mode: TinyBlendMode,
    ) {
        match shape {
            imaging::GeometryRef::Rect(rect) => layer.stroke_image_with_pixmap_and_mode(
                rect,
                image_pixmap,
                image,
                stroke,
                brush_transform,
                opacity,
                blend_mode,
            ),
            imaging::GeometryRef::RoundedRect(rect) => layer.stroke_image_with_pixmap_and_mode(
                rect,
                image_pixmap,
                image,
                stroke,
                brush_transform,
                opacity,
                blend_mode,
            ),
            imaging::GeometryRef::Path(path) => layer.stroke_image_with_pixmap_and_mode(
                path,
                image_pixmap,
                image,
                stroke,
                brush_transform,
                opacity,
                blend_mode,
            ),
            imaging::GeometryRef::OwnedPath(path) => layer.stroke_image_with_pixmap_and_mode(
                path,
                image_pixmap,
                image,
                stroke,
                brush_transform,
                opacity,
                blend_mode,
            ),
        }
    }
}

fn device_filters(filters: &[Filter], transform: Affine) -> Option<Vec<Filter>> {
    let supports_blur = |sx, sy| {
        // The box blur's window widths must fit in i32.
        let max_sigma = f64::from(i32::MAX - 2) / 2.0;
        [sx, sy].into_iter().all(|sigma| {
            (0.0..=max_sigma).contains(&sigma)
                && (sigma == 0.0 || gaussian_box_radii(f64_to_f32(sigma)).is_some())
        })
    };
    let supports_offset = |dx: f64, dy: f64| {
        [dx.round(), dy.round()]
            .into_iter()
            .all(|value| (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&value))
    };
    filters
        .iter()
        .copied()
        .map(|filter| {
            let filter = filter.in_device_space(transform)?;
            let supported = match filter {
                Filter::Blur {
                    std_deviation_x,
                    std_deviation_y,
                    edge_mode,
                } => {
                    edge_mode == imaging::filter::EdgeMode::None
                        && supports_blur(std_deviation_x, std_deviation_y)
                }
                Filter::DropShadow {
                    dx,
                    dy,
                    std_deviation_x,
                    std_deviation_y,
                    ..
                } => supports_blur(std_deviation_x, std_deviation_y) && supports_offset(dx, dy),
                Filter::Offset { dx, dy } => supports_offset(dx, dy),
                Filter::Flood { .. } => true,
                Filter::ColorMatrix { .. } => false,
            };
            supported.then_some(filter)
        })
        .collect::<Option<Vec<_>>>()
}

impl PaintSink for TinySkiaRender<'_, '_> {
    fn push_clip(&mut self, clip: ClipRef<'_>) {
        #[cfg(feature = "std")]
        if let Some(group) = &mut self.graph_group {
            PaintSink::push_clip(&mut group.content, clip);
            group.clip_depth += 1;
            return;
        }
        if self.discarding_group() {
            return;
        }
        let clip_path = self.clip_path_for_clip(clip).unwrap_or(ClipPath::EMPTY);
        let layer = self.current_layer_mut();
        layer.intersect_clip_path(&clip_path);
        layer.clip_stack.push(clip_path);
    }

    fn pop_clip(&mut self) {
        #[cfg(feature = "std")]
        if let Some(group) = &mut self.graph_group {
            if let Some(depth) = group.clip_depth.checked_sub(1) {
                group.content.pop_clip();
                group.clip_depth = depth;
            } else {
                self.error.get_or_insert(Error::UnsupportedFilter);
            }
            return;
        }
        if self.discarding_group() {
            return;
        }
        let layer = self.current_layer_mut();
        if layer.clip_stack.pop().is_some() {
            layer.rebuild_clip_mask();
        }
    }

    fn push_group(&mut self, mut group: GroupRef<'_>) {
        #[cfg(feature = "std")]
        if let Some(active) = &mut self.graph_group {
            PaintSink::push_group(&mut active.content, group);
            active.depth += 1;
            return;
        }
        let mask_scene = group.mask.as_ref().map(|mask| mask.mask.scene);
        if mask_scene.is_some_and(Scene::has_external_images) {
            self.error = Some(Error::UnsupportedExternalImage);
        }
        if self.discarding_group() {
            self.group_frames.push(GroupFrame::Empty);
            return;
        }
        if !group.backdrop_filters.is_empty() {
            let Some(clip) = self.group_clip_path(group.clip.take()) else {
                self.group_frames.push(GroupFrame::Empty);
                return;
            };
            let mask = self.pending_group_mask(group.mask.take());
            let composite = core::mem::take(&mut group.composite);
            let backdrop = match group.backdrop_filters {
                FilterEffectsRef::Chain(chain) => device_filters(chain, group.filter_transform)
                    .ok_or(Error::UnsupportedBackdropFilter)
                    .and_then(|filters| self.build_backdrop_layer(composite, &filters, mask, clip)),
                #[cfg(feature = "std")]
                FilterEffectsRef::Graph(graph) => {
                    self.build_graph_backdrop(graph, group.filter_transform, composite, mask, clip)
                }
                #[cfg(not(feature = "std"))]
                FilterEffectsRef::Graph(_) => Err(Error::UnsupportedBackdropFilter),
            };
            match backdrop {
                Ok(layer) => {
                    // The ordinary foreground group draws into this filtered copy.
                    // Its own filters and blends still see an isolated transparent source.
                    self.layers.push(layer);
                    self.group_frames.push(GroupFrame::Backdrop);
                }
                Err(error) => {
                    self.error.get_or_insert(error);
                    self.group_frames.push(GroupFrame::Empty);
                    return;
                }
            }
        }
        let filters = match group.filters {
            FilterEffectsRef::Chain(filters) => filters,
            FilterEffectsRef::Graph(graph) => {
                #[cfg(feature = "std")]
                if let Some(clip) = self.group_clip_path(group.clip) {
                    self.graph_group = Some(crate::filter_graph::GraphGroup {
                        content: Scene::new(),
                        depth: 0,
                        clip_depth: 0,
                        transform: group.filter_transform,
                        graph: graph.clone(),
                        composite: group.composite,
                        mask: self.pending_group_mask(group.mask),
                        clip,
                    });
                    return;
                }
                #[cfg(not(feature = "std"))]
                {
                    let _ = graph;
                    self.error.get_or_insert(Error::UnsupportedFilter);
                }
                self.group_frames.push(GroupFrame::Empty);
                return;
            }
        };

        let Some(filters) = device_filters(filters, group.filter_transform) else {
            self.error = Some(Error::UnsupportedFilter);
            self.group_frames.push(GroupFrame::Empty);
            return;
        };
        if let Some(clip) = self.group_clip_path(group.clip)
            && let Some(child) = self.build_group_child_layer(
                group.composite,
                &filters,
                self.pending_group_mask(group.mask),
                clip,
            )
        {
            self.layers.push(child);
            self.group_frames.push(GroupFrame::Isolated);
        } else {
            self.group_frames.push(GroupFrame::Empty);
        }
    }

    fn pop_group(&mut self) {
        #[cfg(feature = "std")]
        if let Some(active) = &mut self.graph_group {
            if active.depth != 0 {
                active.content.pop_group();
                active.depth -= 1;
                return;
            }
            let active = self.graph_group.take().expect("checked graph group");
            if let Err(error) = self.finish_graph_group(active) {
                self.error.get_or_insert(error);
            }
            self.finish_backdrop();
            return;
        }
        let Some(frame) = self.group_frames.pop() else {
            return;
        };
        if frame == GroupFrame::Isolated {
            let child = self.layers.pop().expect("isolated foreground");
            self.finish_popped_group(child);
        }
        self.finish_backdrop();
    }

    fn fill(&mut self, mut draw: FillRef<'_>) {
        #[cfg(feature = "std")]
        if let Some(group) = &mut self.graph_group {
            group.content.fill(draw);
            return;
        }
        let fill_rule = to_fill_rule(draw.fill_rule);
        if self.discarding_group() {
            return;
        }
        let Some(brush) =
            self.brush_to_owned(draw.brush, draw.transform, &mut draw.brush_transform)
        else {
            return;
        };
        if let peniko::Brush::Image(image) = &brush {
            let Some(image_pixmap) = cache_image_pixmap(self.caches, self.cache_color, image)
            else {
                return;
            };
            if let imaging::GeometryRef::Rect(rect) = draw.shape
                && draw.anti_aliasing.is_enabled()
                && self.try_fill_cached_image_rect(image, rect, &draw)
            {
                return;
            }

            if let BlendStrategy::SinglePass(blend_mode) =
                determine_blend_strategy(&draw.composite.blend)
            {
                let layer = self.current_layer_mut();
                layer.anti_alias = draw.anti_aliasing.is_enabled();
                layer.transform = draw.transform;
                Self::fill_image_geometry_with_mode(
                    layer,
                    &draw.shape,
                    fill_rule,
                    &image_pixmap,
                    image,
                    draw.brush_transform,
                    draw.composite.alpha,
                    blend_mode,
                );
                return;
            }

            let Some(mut child) = self.new_composite_child_layer(draw.composite, draw.transform)
            else {
                return;
            };
            child.anti_alias = draw.anti_aliasing.is_enabled();
            Self::fill_image_geometry_with_mode(
                &mut child,
                &draw.shape,
                fill_rule,
                &image_pixmap,
                image,
                draw.brush_transform,
                1.0,
                TinyBlendMode::SourceOver,
            );
            let parent = self.current_layer_mut();
            apply_layer(&child, parent);
            return;
        }

        if let BlendStrategy::SinglePass(blend_mode) =
            determine_blend_strategy(&draw.composite.blend)
        {
            let layer = self.current_layer_mut();
            layer.anti_alias = draw.anti_aliasing.is_enabled();
            layer.transform = draw.transform;
            Self::fill_geometry_with_mode(
                layer,
                &draw.shape,
                fill_rule,
                &brush,
                draw.brush_transform,
                draw.composite.alpha,
                blend_mode,
            );
            return;
        }

        let transform = draw.transform;
        let brush_transform = draw.brush_transform;
        self.draw_with_composite(draw.composite, |layer| {
            layer.anti_alias = draw.anti_aliasing.is_enabled();
            layer.transform = transform;
            Self::fill_geometry(layer, &draw.shape, fill_rule, &brush, brush_transform);
        });
    }

    fn stroke(&mut self, mut draw: StrokeRef<'_>) {
        // tiny-skia draws a hairline for a zero-width stroke.
        if draw.stroke.width <= 0.0 {
            return;
        }
        #[cfg(feature = "std")]
        if let Some(group) = &mut self.graph_group {
            group.content.stroke(draw);
            return;
        }
        if self.discarding_group() {
            return;
        }
        // The native stroke has a single cap for both ends.
        if draw.stroke.start_cap != draw.stroke.end_cap {
            let outline = kurbo::stroke(
                draw.shape.to_path(0.1).iter(),
                draw.stroke,
                &kurbo::StrokeOpts::default(),
                0.1,
            );
            let fill = FillRef::new(outline, draw.brush)
                .anti_aliasing(draw.anti_aliasing)
                .transform(draw.transform)
                .brush_transform(draw.brush_transform)
                .composite(draw.composite);
            self.fill(fill);
            return;
        }
        let Some(brush) =
            self.brush_to_owned(draw.brush, draw.transform, &mut draw.brush_transform)
        else {
            return;
        };
        if let peniko::Brush::Image(image) = &brush {
            let Some(image_pixmap) = cache_image_pixmap(self.caches, self.cache_color, image)
            else {
                return;
            };
            if let BlendStrategy::SinglePass(blend_mode) =
                determine_blend_strategy(&draw.composite.blend)
            {
                let layer = self.current_layer_mut();
                layer.anti_alias = draw.anti_aliasing.is_enabled();
                layer.transform = draw.transform;
                Self::stroke_image_geometry_with_mode(
                    layer,
                    &draw.shape,
                    &image_pixmap,
                    image,
                    draw.stroke,
                    draw.brush_transform,
                    draw.composite.alpha,
                    blend_mode,
                );
                return;
            }

            let Some(mut child) = self.new_composite_child_layer(draw.composite, draw.transform)
            else {
                return;
            };
            child.anti_alias = draw.anti_aliasing.is_enabled();
            Self::stroke_image_geometry_with_mode(
                &mut child,
                &draw.shape,
                &image_pixmap,
                image,
                draw.stroke,
                draw.brush_transform,
                1.0,
                TinyBlendMode::SourceOver,
            );
            let parent = self.current_layer_mut();
            apply_layer(&child, parent);
            return;
        }

        if let BlendStrategy::SinglePass(blend_mode) =
            determine_blend_strategy(&draw.composite.blend)
        {
            let layer = self.current_layer_mut();
            layer.anti_alias = draw.anti_aliasing.is_enabled();
            layer.transform = draw.transform;
            Self::stroke_geometry_with_mode(
                layer,
                &draw.shape,
                &brush,
                draw.stroke,
                draw.brush_transform,
                draw.composite.alpha,
                blend_mode,
            );
            return;
        }

        let transform = draw.transform;
        let brush_transform = draw.brush_transform;
        self.draw_with_composite(draw.composite, |layer| {
            layer.anti_alias = draw.anti_aliasing.is_enabled();
            layer.transform = transform;
            Self::stroke_geometry(layer, &draw.shape, &brush, draw.stroke, brush_transform);
        });
    }

    fn glyph_run(
        &mut self,
        draw: GlyphRunRef<'_>,
        glyphs: &mut dyn Iterator<Item = imaging::record::Glyph>,
    ) {
        #[cfg(feature = "std")]
        if let Some(group) = &mut self.graph_group {
            group.content.glyph_run(draw, glyphs);
            return;
        }
        if self.discarding_group() {
            return;
        }
        let tile;
        let mut draw = draw;
        if let imaging::BrushRef::Pattern(_) = draw.brush {
            let Some(brush) =
                self.brush_to_owned(draw.brush, draw.transform, &mut draw.brush_transform)
            else {
                return;
            };
            tile = brush;
            draw.brush = (&tile).into();
        }
        if draw.brush.as_raster().is_none() {
            self.error = Some(Error::UnsupportedExternalImage);
            return;
        }
        let cache_color = self.cache_color;
        if draw.composite == Composite::default() {
            let transform = self.transform;
            let (caches, layers) = (&mut self.caches, &mut self.layers);
            let layer = layers
                .last_mut()
                .expect("TinySkiaRenderer always has a root layer");
            layer.transform = transform;
            draw_glyphs_into_layer(caches, layer, cache_color, Point::ZERO, &draw, glyphs);
            return;
        }

        let Some(mut child) = self.new_composite_child_layer(draw.composite, self.transform) else {
            return;
        };
        draw_glyphs_into_layer(
            self.caches,
            &mut child,
            cache_color,
            Point::ZERO,
            &draw,
            glyphs,
        );

        let parent = self.current_layer_mut();
        apply_layer(&child, parent);
    }

    fn blurred_rounded_rect(&mut self, draw: BlurredRoundedRect) {
        #[cfg(feature = "std")]
        if let Some(group) = &mut self.graph_group {
            group.content.blurred_rounded_rect(draw);
            return;
        }
        if self.discarding_group() {
            return;
        }
        if let BlendStrategy::SinglePass(blend_mode) =
            determine_blend_strategy(&draw.composite.blend)
        {
            let cache_color = self.cache_color;
            let (caches, layers) = (&mut self.caches, &mut self.layers);
            let layer = layers
                .last_mut()
                .expect("TinySkiaRenderer always has a root layer");
            if render_cached_blurred_rounded_rect(caches, cache_color, layer, &draw, blend_mode) {
                return;
            }
        }

        let Some(mut child) = self.new_composite_child_layer(draw.composite, draw.transform) else {
            return;
        };
        let shape = draw.rect.to_rounded_rect(draw.radius);
        child.fill(&shape, draw.color);
        child.filters.push(Filter::blur(draw.std_dev));
        apply_group_filters(&mut child);

        let parent = self.current_layer_mut();
        apply_layer(&child, parent);
    }
}

impl<'renderer, 'target> TinySkiaRender<'renderer, 'target> {
    pub(super) fn canvas_size(&self) -> Size {
        Size::new(
            self.layers[0].pixmap.width() as f64,
            self.layers[0].pixmap.height() as f64,
        )
    }

    fn draw_with_composite(&mut self, composite: Composite, draw: impl FnOnce(&mut Layer<'_>)) {
        if composite == Composite::default() {
            let transform = self.transform;
            let layer = self.current_layer_mut();
            layer.transform = transform;
            draw(layer);
            return;
        }

        let Some(mut child) = self.new_composite_child_layer(composite, self.transform) else {
            return;
        };
        draw(&mut child);

        let parent = self.current_layer_mut();
        apply_layer(&child, parent);
    }
}
