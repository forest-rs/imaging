// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use kurbo::Stroke as KurboStroke;

// Portions of this file are derived from the Floem tiny-skia renderer,
// from the Floem project at https://github.com/lapce/floem, under the MIT license.

use super::composite::{
    BlendStrategy, apply_layer, determine_blend_strategy, draw_layer_pixmap,
    root_rect_to_local_int_rect,
};
use super::filters::{apply_group_filters, translate_rect};
use super::geometry::{
    affine_to_skia, f64_to_f32, kurbo_stroke_to_tiny_stroke, path_to_tiny_skia_path,
    rect_to_int_rect, round_to_i32, shape_to_path, skia_transform, to_skia_rect,
    transformed_axis_aligned_rect,
};
use super::pixels::{LayerPixmap, mul_div_255};
use super::renderer::{TinySkiaRender, TinySkiaRenderer};
use crate::{Error, Result};
use alloc::sync::Arc;
use alloc::vec::Vec;
#[cfg(feature = "libm")]
#[allow(unused_imports, reason = "std provides inherent float methods")]
use core_maths::CoreFloat as _;
use imaging::record::Scene;
use imaging::{ClipRef, Composite, Filter, MaskColorSpace, MaskMode};
use kurbo::{Affine, Point, Rect, Shape};
use peniko::kurbo::Size;
use peniko::{BlendMode, Mix};
use tiny_skia::Stroke as TinyStroke;
use tiny_skia::{
    FillRule, IntRect, Mask, MaskType, Paint, Path, Pixmap, PixmapMut, PixmapRef, Shader, Transform,
};

#[derive(Clone)]
pub(crate) struct ClipPath {
    pub(super) path: Option<Path>,
    pub(super) fill_rule: FillRule,
    pub(super) rect: Rect,
    pub(super) simple_rect: Option<Rect>,
    pub(super) stroke_source: Option<(Path, TinyStroke)>,
}

impl ClipPath {
    pub(super) const EMPTY: Self = Self {
        path: None,
        fill_rule: FillRule::Winding,
        rect: Rect::ZERO,
        simple_rect: Some(Rect::ZERO),
        stroke_source: None,
    };
}

pub(super) struct Layer<'a> {
    pub(super) pixmap: LayerPixmap<'a>,
    pub(super) origin: Point,
    pub(super) base_clip: Option<ClipPath>,
    pub(super) inherited_clips: Vec<ClipPath>,
    pub(super) clip_stack: Vec<ClipPath>,
    /// Device-space bounds of the active clip. A zero-area rectangle clips out every pixel.
    pub(super) clip: Option<Rect>,
    pub(super) simple_clip: Option<Rect>,
    pub(super) draw_bounds: Option<Rect>,
    pub(super) mask: Mask,
    pub(super) mask_valid: bool,
    /// this transform should generally only be used when making a draw call to skia
    pub(super) transform: Affine,
    pub(super) anti_alias: bool,
    pub(super) blend_mode: BlendMode,
    pub(super) alpha: f32,
    pub(super) group_mask: Option<PendingGroupMask>,
    pub(super) filters: Vec<Filter>,
    pub(super) clip_applied_in_content: bool,
    pub(super) deferred_group_clip: Option<ClipPath>,
}

pub(super) struct PendingGroupMask {
    scene: Scene,
    transform: Affine,
    mode: MaskMode,
}

struct GroupMask {
    pub(super) bounds: IntRect,
    pub(super) coverage: Arc<[u8]>,
}

#[derive(Clone, Debug)]
pub(super) struct CachedMask {
    scene: Scene,
    mode: MaskMode,
    transform: Affine,
    bounds: (i32, i32, u32, u32),
    coverage: Arc<[u8]>,
}

impl CachedMask {
    pub(super) fn matches(
        &self,
        scene: &Scene,
        mode: MaskMode,
        transform: Affine,
        bounds: IntRect,
    ) -> bool {
        self.scene == *scene
            && self.mode == mode
            && self.transform == transform
            && self.bounds == (bounds.x(), bounds.y(), bounds.width(), bounds.height())
    }
}
impl Layer<'static> {
    pub(super) fn new_root(width: u32, height: u32) -> Result<Self> {
        Ok(Self {
            pixmap: LayerPixmap::Owned(
                Pixmap::new(width, height).ok_or(Error::Internal("unable to create pixmap"))?,
            ),
            origin: Point::ZERO,
            base_clip: None,
            inherited_clips: Vec::new(),
            clip_stack: Vec::new(),
            clip: None,
            simple_clip: None,
            draw_bounds: None,
            mask: Mask::new(width, height).ok_or(Error::Internal("unable to create mask"))?,
            mask_valid: false,
            transform: Affine::IDENTITY,
            anti_alias: true,
            blend_mode: Mix::Normal.into(),
            alpha: 1.0,
            group_mask: None,
            filters: Vec::new(),
            clip_applied_in_content: false,
            deferred_group_clip: None,
        })
    }

    pub(super) fn new_with_base_clip(
        blend_mode: BlendMode,
        alpha: f32,
        clip: ClipPath,
        inherited_clips: Vec<ClipPath>,
        origin: Point,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        let mut layer = Self {
            pixmap: LayerPixmap::Owned(
                Pixmap::new(width, height).ok_or(Error::Internal("unable to create pixmap"))?,
            ),
            origin,
            base_clip: Some(clip),
            inherited_clips,
            clip_stack: Vec::new(),
            clip: None,
            simple_clip: None,
            draw_bounds: None,
            mask: Mask::new(width, height).ok_or(Error::Internal("unable to create mask"))?,
            mask_valid: false,
            transform: Affine::IDENTITY,
            anti_alias: true,
            blend_mode,
            alpha,
            group_mask: None,
            filters: Vec::new(),
            clip_applied_in_content: false,
            deferred_group_clip: None,
        };
        layer.rebuild_clip_mask();
        Ok(layer)
    }
}

impl<'a> Layer<'a> {
    fn all_clips(&self) -> impl Iterator<Item = &ClipPath> {
        self.base_clip
            .iter()
            .chain(self.inherited_clips.iter())
            .chain(self.clip_stack.iter())
    }

    pub(super) fn active_mask(&self) -> Option<&Mask> {
        (self.clip.is_some() && self.mask_valid).then_some(&self.mask)
    }

    pub(super) fn new_root_borrowed(data: &'a mut [u8], width: u32, height: u32) -> Result<Self> {
        Ok(Self {
            pixmap: LayerPixmap::Borrowed(
                PixmapMut::from_bytes(data, width, height)
                    .ok_or(Error::Internal("unable to wrap target pixmap"))?,
            ),
            origin: Point::ZERO,
            base_clip: None,
            inherited_clips: Vec::new(),
            clip_stack: Vec::new(),
            clip: None,
            simple_clip: None,
            draw_bounds: None,
            mask: Mask::new(width, height).ok_or(Error::Internal("unable to create mask"))?,
            mask_valid: false,
            transform: Affine::IDENTITY,
            anti_alias: true,
            blend_mode: Mix::Normal.into(),
            alpha: 1.0,
            group_mask: None,
            filters: Vec::new(),
            clip_applied_in_content: false,
            deferred_group_clip: None,
        })
    }

    fn clip_rect_to_mask_bounds_for(
        mask: &Mask,
        rect: Rect,
    ) -> Option<(usize, usize, usize, usize)> {
        let rect = rect_to_int_rect(rect)?;
        let x0 = rect.x().max(0) as usize;
        let y0 = rect.y().max(0) as usize;
        let x1 = (rect.x() + rect.width() as i32).min(mask.width() as i32) as usize;
        let y1 = (rect.y() + rect.height() as i32).min(mask.height() as i32) as usize;
        (x0 < x1 && y0 < y1).then_some((x0, y0, x1, y1))
    }

    fn write_mask_rect(&mut self, rect: Rect) {
        Self::write_mask_rect_to(&mut self.mask, rect);
    }

    fn write_mask_rect_to(mask: &mut Mask, rect: Rect) {
        let Some((x0, y0, x1, y1)) = Self::clip_rect_to_mask_bounds_for(mask, rect) else {
            return;
        };

        let width = mask.width() as usize;
        let data = mask.data_mut();
        for y in y0..y1 {
            let row = y * width;
            data[row + x0..row + x1].fill(255);
        }
    }

    fn fill_mask_rect(&mut self, rect: Rect) {
        self.mask.clear();
        self.write_mask_rect(rect);
        self.mask_valid = true;
    }

    pub(super) fn materialize_simple_clip_mask(&mut self) {
        if self.clip.is_some()
            && !self.mask_valid
            && let Some(simple_clip) = self.simple_clip
        {
            self.fill_mask_rect(simple_clip);
        }
    }

    fn intersect_mask_rect_in(mask: &mut Mask, rect: Rect) {
        let Some((x0, y0, x1, y1)) = Self::clip_rect_to_mask_bounds_for(mask, rect) else {
            mask.clear();
            return;
        };

        let width = mask.width() as usize;
        let height = mask.height() as usize;
        let data = mask.data_mut();
        for y in 0..height {
            let row = y * width;
            if y < y0 || y >= y1 {
                data[row..row + width].fill(0);
                continue;
            }

            data[row..row + x0].fill(0);
            data[row + x1..row + width].fill(0);
        }
    }

    fn clip_mask_from_stroke_source(mask: &Mask, path: &Path, stroke: &TinyStroke) -> Option<Mask> {
        let mut pixmap = Pixmap::new(mask.width(), mask.height())?;
        let paint = Paint {
            shader: Shader::SolidColor(tiny_skia::Color::WHITE),
            anti_alias: true,
            ..Default::default()
        };
        pixmap.stroke_path(path, &paint, stroke, Transform::identity(), None);
        Some(Mask::from_pixmap(pixmap.as_ref(), MaskType::Alpha))
    }

    fn fill_mask_from_clip(mask: &mut Mask, clip: &ClipPath) {
        if let Some((path, stroke)) = &clip.stroke_source {
            mask.clear();
            if let Some(stroke_mask) = Self::clip_mask_from_stroke_source(mask, path, stroke) {
                mask.data_mut().copy_from_slice(stroke_mask.data());
            }
            return;
        }

        if clip.simple_rect.is_some() {
            Self::write_mask_rect_to(mask, clip.rect);
        } else {
            let path = clip
                .path
                .as_ref()
                .expect("non-rectangular fill clip has a path");
            mask.fill_path(path, clip.fill_rule, true, Transform::identity());
        }
    }

    fn intersect_mask_with_clip(mask: &mut Mask, clip: &ClipPath) {
        if let Some(simple_rect) = clip.simple_rect {
            Self::intersect_mask_rect_in(mask, simple_rect);
            return;
        }
        if let Some((path, stroke)) = &clip.stroke_source {
            let Some(stroke_mask) = Self::clip_mask_from_stroke_source(mask, path, stroke) else {
                mask.clear();
                return;
            };
            for (dst, src) in mask.data_mut().iter_mut().zip(stroke_mask.data().iter()) {
                *dst = mul_div_255(*dst, *src);
            }
            return;
        }
        let path = clip
            .path
            .as_ref()
            .expect("non-rectangular fill clip has a path");
        mask.intersect_path(path, clip.fill_rule, true, Transform::identity());
    }

    fn set_empty_clip(&mut self) {
        self.clip = Some(Rect::ZERO);
        self.simple_clip = Some(Rect::ZERO);
        self.mask_valid = false;
    }

    pub(super) fn intersect_clip_path(&mut self, clip: &ClipPath) {
        let prior_simple_clip = self.simple_clip;
        let clip_rect = self
            .clip
            .map(|rect| rect.intersect(clip.rect))
            .unwrap_or(clip.rect);
        if clip_rect.is_zero_area() {
            self.set_empty_clip();
            return;
        }

        let next_simple_clip = match (prior_simple_clip, clip.simple_rect) {
            (Some(current), Some(next)) => Some(current.intersect(next)),
            (None, Some(next)) if self.clip.is_none() => Some(next),
            _ => None,
        };

        if let Some(simple_clip) = next_simple_clip {
            self.clip = Some(clip_rect);
            self.simple_clip = Some(simple_clip);
            self.mask.clear();
            self.mask_valid = false;
            return;
        }

        if self.active_mask().is_some() {
            Self::intersect_mask_with_clip(&mut self.mask, clip);
        } else {
            if let Some(simple_clip) = prior_simple_clip {
                self.fill_mask_rect(simple_clip);
                Self::intersect_mask_with_clip(&mut self.mask, clip);
            } else {
                Self::fill_mask_from_clip(&mut self.mask, clip);
            }
        }

        self.clip = Some(clip_rect);
        self.simple_clip = None;
        self.mask_valid = true;
    }

    pub(super) fn rebuild_clip_mask(&mut self) {
        let mut clips = self
            .base_clip
            .iter()
            .chain(self.inherited_clips.iter())
            .chain(self.clip_stack.iter());
        let Some(first) = clips.next() else {
            self.clip = None;
            self.simple_clip = None;
            self.mask.clear();
            self.mask_valid = false;
            return;
        };

        let mut clip_rect = first.rect;
        let mut simple_clip = first.simple_rect;
        for clip in clips.clone() {
            clip_rect = clip_rect.intersect(clip.rect);
            simple_clip = simple_clip
                .zip(clip.simple_rect)
                .map(|(current, next)| current.intersect(next));
        }

        if clip_rect.is_zero_area() {
            self.set_empty_clip();
            return;
        }
        self.clip = Some(clip_rect);
        self.simple_clip = simple_clip;
        self.mask.clear();
        self.mask_valid = false;
        if self.simple_clip.is_some() {
            return;
        }

        Self::fill_mask_from_clip(&mut self.mask, first);
        for clip in clips {
            Self::intersect_mask_with_clip(&mut self.mask, clip);
        }
        self.mask_valid = true;
    }

    #[cfg(test)]
    pub(super) fn set_base_clip(&mut self, clip: Option<ClipPath>) {
        self.base_clip = clip;
        self.rebuild_clip_mask();
    }

    #[cfg(test)]
    pub(super) fn clip_mask_is_empty(&self) -> bool {
        self.mask.data().iter().all(|&value| value == 0)
    }

    pub(super) fn effective_clips(&self) -> Vec<ClipPath> {
        self.all_clips().cloned().collect()
    }

    pub(super) fn effective_clips_in_root(&self) -> Vec<ClipPath> {
        self.all_clips()
            .map(|clip| translate_clip_path(clip, self.origin.x, self.origin.y))
            .collect()
    }

    pub(super) fn clip_in_root(&self) -> Option<Rect> {
        self.clip
            .map(|clip| translate_rect(clip, self.origin.x, self.origin.y))
    }

    pub(super) fn mark_drawn_local_rect(&mut self, rect: Rect) {
        let mut root_rect = translate_rect(rect, self.origin.x, self.origin.y);
        if let Some(clip) = self.clip_in_root() {
            root_rect = root_rect.intersect(clip);
        }

        if root_rect.is_zero_area() {
            return;
        }

        self.draw_bounds = Some(
            self.draw_bounds
                .map(|bounds| bounds.union(root_rect))
                .unwrap_or(root_rect),
        );
    }

    pub(super) fn device_transform(&self) -> Affine {
        Affine::translate((-self.origin.x, -self.origin.y)) * self.transform
    }

    pub(super) fn intersects_clip(&self, img_rect: Rect, transform: Affine) -> bool {
        let device_rect = transform.transform_rect_bbox(img_rect);
        self.clip
            .map(|clip| to_skia_rect(clip.intersect(device_rect)).is_some())
            .unwrap_or(true)
    }

    pub(super) fn mark_drawn_rect_inflated(&mut self, rect: Rect, transform: Affine, pad: f64) {
        let mut root_rect = transform.transform_rect_bbox(rect).inflate(pad, pad);
        if let Some(clip) = self.clip_in_root() {
            root_rect = root_rect.intersect(clip);
        }
        if root_rect.is_zero_area() {
            return;
        }
        self.draw_bounds = Some(
            self.draw_bounds
                .map(|bounds| bounds.union(root_rect))
                .unwrap_or(root_rect),
        );
    }

    pub(super) fn mark_stroke_bounds(&mut self, shape: &impl Shape, stroke: &KurboStroke) {
        if let Some(clip) = self.clip_in_root() {
            self.mark_drawn_rect_inflated(clip, Affine::IDENTITY, 0.0);
            return;
        }

        let stroke_pad = stroke.width + stroke.miter_limit.max(1.0) + 4.0;
        self.mark_drawn_rect_inflated(
            shape.bounding_box().inflate(stroke_pad, stroke_pad),
            self.transform,
            4.0,
        );
    }

    pub(super) fn skia_transform(&self) -> Transform {
        skia_transform(self.device_transform())
    }
}
impl Layer<'_> {
    #[cfg(test)]
    pub(super) fn clip(&mut self, shape: &impl Shape) {
        let path =
            try_ret!(shape_to_path(shape).and_then(|path| path.transform(self.skia_transform())));
        self.set_base_clip(Some(ClipPath {
            path: Some(path),
            fill_rule: FillRule::Winding,
            rect: self
                .device_transform()
                .transform_rect_bbox(shape.bounding_box()),
            simple_rect: transformed_axis_aligned_rect(shape, self.device_transform()),
            stroke_source: None,
        }));
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GroupFrame {
    Empty,
    Isolated,
    // Below the foreground frame (or active graph) of a single authored group.
    Backdrop,
}

pub(super) fn to_fill_rule(rule: peniko::Fill) -> FillRule {
    match rule {
        peniko::Fill::NonZero => FillRule::Winding,
        peniko::Fill::EvenOdd => FillRule::EvenOdd,
    }
}

pub(super) fn translate_clip_path(clip: &ClipPath, dx: f64, dy: f64) -> ClipPath {
    let path = clip.path.clone().map(|path| {
        path.transform(Transform::from_translate(f64_to_f32(dx), f64_to_f32(dy)))
            .expect("translation should preserve clip path")
    });
    let stroke_source = clip.stroke_source.as_ref().map(|(path, stroke)| {
        (
            path.clone()
                .transform(Transform::from_translate(f64_to_f32(dx), f64_to_f32(dy)))
                .expect("translation should preserve stroke clip path"),
            stroke.clone(),
        )
    });
    ClipPath {
        path,
        fill_rule: clip.fill_rule,
        rect: translate_rect(clip.rect, dx, dy),
        simple_rect: clip.simple_rect.map(|rect| translate_rect(rect, dx, dy)),
        stroke_source,
    }
}

fn translate_clip_path_in_place(clip: &mut ClipPath, dx: f64, dy: f64) {
    *clip = translate_clip_path(clip, dx, dy);
}

fn translate_clip_paths_in_place(clips: &mut [ClipPath], dx: f64, dy: f64) {
    for clip in clips {
        translate_clip_path_in_place(clip, dx, dy);
    }
}

impl<'renderer, 'target> TinySkiaRender<'renderer, 'target> {
    pub(super) fn simple_inherited_clips(clips: &[ClipPath]) -> Vec<ClipPath> {
        clips
            .iter()
            .filter(|clip| clip.simple_rect.is_some())
            .cloned()
            .collect()
    }

    pub(super) fn discarding_group(&self) -> bool {
        self.group_frames.last() == Some(&GroupFrame::Empty)
    }

    fn default_group_clip(&self) -> Option<ClipPath> {
        let rect = self.canvas_size().to_rect();
        self.clip_path_for_geometry(
            imaging::GeometryRef::Rect(rect),
            Affine::IDENTITY,
            FillRule::Winding,
        )
    }

    pub(super) fn group_clip_path(&self, clip: Option<ClipRef<'_>>) -> Option<ClipPath> {
        match clip {
            Some(clip) => self.clip_path_for_clip(clip),
            None => self.default_group_clip(),
        }
    }

    pub(super) fn pending_group_mask(
        &self,
        mask: Option<imaging::AppliedMaskRef<'_>>,
    ) -> Option<PendingGroupMask> {
        mask.map(|mask| PendingGroupMask {
            scene: mask.mask.scene.clone(),
            transform: mask.transform,
            mode: mask.mask.mode,
        })
    }

    pub(super) fn build_group_child_layer(
        &self,
        composite: Composite,
        filters: &[Filter],
        group_mask: Option<PendingGroupMask>,
        clip: ClipPath,
    ) -> Option<Layer<'static>> {
        let parent_origin = self.current_layer().origin;
        let clip = translate_clip_path(&clip, parent_origin.x, parent_origin.y);
        if !filters.is_empty() {
            // Filters can move source pixels into the isolated clip. Keep their input unclipped;
            // the group's clip and the parent's clip constrain the result at composition time.
            let mut child = Layer::new_root(
                self.layers[0].pixmap.width(),
                self.layers[0].pixmap.height(),
            )
            .ok()?;
            child.blend_mode = composite.blend;
            child.alpha = composite.alpha;
            child.group_mask = group_mask;
            child.filters = filters.to_vec();
            child.deferred_group_clip = Some(clip);
            return Some(child);
        }
        let inherited_clips = self.current_layer().effective_clips_in_root();
        let mut group_bounds = clip.rect;
        for inherited in &inherited_clips {
            group_bounds = group_bounds.intersect(inherited.rect);
        }
        group_bounds = group_bounds.intersect(self.canvas_size().to_rect());
        if group_bounds.is_zero_area() {
            return None;
        }
        let group_bounds = rect_to_int_rect(group_bounds)?;
        let group_origin = Point::new(f64::from(group_bounds.x()), f64::from(group_bounds.y()));
        let clip = translate_clip_path(&clip, -group_origin.x, -group_origin.y);
        let mut applied_inherited_clips = Self::simple_inherited_clips(&inherited_clips);
        let omitted_non_simple = applied_inherited_clips.len() != inherited_clips.len();
        translate_clip_paths_in_place(
            &mut applied_inherited_clips,
            -group_origin.x,
            -group_origin.y,
        );
        let mut child = Layer::new_with_base_clip(
            composite.blend,
            composite.alpha,
            clip,
            applied_inherited_clips,
            group_origin,
            group_bounds.width(),
            group_bounds.height(),
        )
        .ok()?;
        child.group_mask = group_mask;
        child.filters = filters.to_vec();
        child.clip_applied_in_content = !omitted_non_simple;
        Some(child)
    }

    pub(super) fn build_backdrop_layer(
        &self,
        composite: Composite,
        filters: &[Filter],
        mask: Option<PendingGroupMask>,
        clip: ClipPath,
    ) -> Result<Layer<'static>> {
        let parent = self.current_layer();
        // Start with the immediate parent, including pixels beyond the output clip.
        // Nested parents can be cropped and have a nonzero origin in the root.
        let mut layer = self
            .build_group_child_layer(composite, filters, mask, clip)
            .ok_or(Error::Internal("unable to allocate backdrop layer"))?;
        layer.pixmap.draw_pixmap(
            round_to_i32(parent.origin.x),
            round_to_i32(parent.origin.y),
            parent.pixmap.as_ref(),
            &tiny_skia::PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        // The copy may include pixels supplied by the caller. Filter the full
        // surface, then let the output clip and mask constrain the composite.
        apply_group_filters(&mut layer);
        layer.filters.clear();
        layer.draw_bounds = Some(self.canvas_size().to_rect());
        Ok(layer)
    }

    pub(super) fn finish_backdrop(&mut self) {
        if self.group_frames.last() == Some(&GroupFrame::Backdrop) {
            self.group_frames.pop();
            let layer = self.layers.pop().expect("backdrop layer");
            self.finish_popped_group(layer);
        }
    }

    pub(super) fn finish_popped_group(&mut self, mut child: Layer<'_>) {
        apply_group_filters(&mut child);
        let mask_bounds = child
            .group_mask
            .as_ref()
            .and_then(|_| group_mask_bounds(&child));

        if self.try_pop_group_with_localized_mask(&mut child, mask_bounds) {
            return;
        }

        self.apply_deferred_group_mask(&mut child, mask_bounds);
        if let Some(clip) = child.deferred_group_clip.take() {
            if clip.rect.is_zero_area() {
                return;
            }
            child.base_clip = Some(clip);
            child.rebuild_clip_mask();
            child.materialize_simple_clip_mask();
            if let LayerPixmap::Owned(pixmap) = &mut child.pixmap {
                pixmap.apply_mask(&child.mask);
            }
        }
        let parent = self.current_layer_mut();
        apply_layer(&child, parent);
    }

    fn try_pop_group_with_localized_mask(
        &mut self,
        child: &mut Layer<'_>,
        mask_bounds: Option<IntRect>,
    ) -> bool {
        if child.deferred_group_clip.is_some() {
            return false;
        }
        let Some(group_mask) = child.group_mask.take() else {
            return false;
        };
        let Some(bounds) = mask_bounds else {
            return false;
        };
        let BlendStrategy::SinglePass(blend_mode) = determine_blend_strategy(&child.blend_mode)
        else {
            child.group_mask = Some(group_mask);
            return false;
        };
        let Some(local_bounds) = root_rect_to_local_int_rect(child, bounds) else {
            child.group_mask = Some(group_mask);
            return false;
        };
        let Some(mut localized_child) = clone_pixmap_region(child.pixmap.as_ref(), local_bounds)
        else {
            child.group_mask = Some(group_mask);
            return false;
        };
        let Some(localized_mask) = self.realize_group_mask(
            &group_mask.scene,
            group_mask.mode,
            group_mask.transform,
            bounds,
        ) else {
            child.group_mask = Some(group_mask);
            return false;
        };

        let local_bounds = IntRect::from_xywh(
            0,
            0,
            localized_mask.bounds.width(),
            localized_mask.bounds.height(),
        )
        .expect("localized mask bounds must be valid");
        apply_group_mask_to_pixmap(
            &mut localized_child,
            &GroupMask {
                bounds: local_bounds,
                coverage: localized_mask.coverage,
            },
        );
        let parent = self.current_layer_mut();
        draw_layer_pixmap(
            &localized_child,
            bounds.x() - round_to_i32(parent.origin.x),
            bounds.y() - round_to_i32(parent.origin.y),
            parent,
            blend_mode,
            child.alpha,
            false,
        );
        true
    }

    fn apply_deferred_group_mask(&mut self, child: &mut Layer<'_>, mask_bounds: Option<IntRect>) {
        let Some(group_mask) = child.group_mask.take() else {
            return;
        };
        let Some(bounds) = mask_bounds else {
            return;
        };
        let Some(localized_mask) = self.realize_group_mask(
            &group_mask.scene,
            group_mask.mode,
            group_mask.transform,
            bounds,
        ) else {
            return;
        };
        apply_group_mask(child, &localized_mask);
    }

    fn lookup_cached_mask(
        &mut self,
        scene: &Scene,
        mode: MaskMode,
        transform: Affine,
        bounds: IntRect,
    ) -> Option<Arc<[u8]>> {
        let index = self
            .mask_cache
            .iter()
            .position(|entry| entry.matches(scene, mode, transform, bounds))?;
        let coverage = self.mask_cache.get(index)?.coverage.clone();
        if index + 1 != self.mask_cache.len()
            && let Some(entry) = self.mask_cache.remove(index)
        {
            self.mask_cache.push_back(entry);
        }
        Some(coverage)
    }

    fn store_cached_mask(
        &mut self,
        scene: &Scene,
        mode: MaskMode,
        transform: Affine,
        bounds: IntRect,
        coverage: Arc<[u8]>,
    ) {
        if let Some(index) = self
            .mask_cache
            .iter()
            .position(|entry| entry.matches(scene, mode, transform, bounds))
        {
            let _ = self.mask_cache.remove(index);
        }
        self.mask_cache.push_back(CachedMask {
            scene: scene.clone(),
            mode,
            transform,
            bounds: (bounds.x(), bounds.y(), bounds.width(), bounds.height()),
            coverage,
        });
        while self.mask_cache.len() > 16 {
            let _ = self.mask_cache.pop_front();
        }
    }

    fn realize_group_mask(
        &mut self,
        scene: &Scene,
        mode: MaskMode,
        transform: Affine,
        bounds: IntRect,
    ) -> Option<GroupMask> {
        if let Some(coverage) = self.lookup_cached_mask(scene, mode, transform, bounds) {
            return Some(GroupMask { bounds, coverage });
        }
        let pixmap = match rasterize_scene_mask(scene, bounds, transform) {
            Ok(pixmap) => pixmap,
            Err(error) => {
                self.error.get_or_insert(error);
                return None;
            }
        };
        let coverage = coverage_from_mask_pixmap(&pixmap, mode);
        self.store_cached_mask(scene, mode, transform, bounds, coverage.clone());
        Some(GroupMask { bounds, coverage })
    }

    pub(super) fn clip_path_for_clip(&self, clip: ClipRef<'_>) -> Option<ClipPath> {
        match clip {
            ClipRef::Fill {
                transform,
                shape,
                fill_rule,
            } => self.clip_path_for_geometry(shape, transform, to_fill_rule(fill_rule)),
            ClipRef::Stroke {
                transform,
                shape,
                stroke,
            } => {
                // PathStroker ignores dashes and accepts only one cap.
                if stroke.start_cap != stroke.end_cap || !stroke.dash_pattern.is_empty() {
                    let outline = kurbo::stroke(
                        shape.to_path(0.1).iter(),
                        stroke,
                        &kurbo::StrokeOpts::default(),
                        0.1,
                    );
                    return self.clip_path_for_geometry(
                        outline.into(),
                        transform,
                        FillRule::Winding,
                    );
                }
                let origin = self.current_layer().origin;
                let transform = Affine::translate((-origin.x, -origin.y)) * transform;
                let shape_path = match shape {
                    imaging::GeometryRef::Rect(rect) => shape_to_path(&rect)?,
                    imaging::GeometryRef::RoundedRect(rect) => shape_to_path(&rect)?,
                    imaging::GeometryRef::Path(path) => path_to_tiny_skia_path(path)?,
                    imaging::GeometryRef::OwnedPath(ref path) => path_to_tiny_skia_path(path)?,
                };
                let tiny_stroke = kurbo_stroke_to_tiny_stroke(stroke);
                let res_scale =
                    tiny_skia::PathStroker::compute_resolution_scale(&affine_to_skia(transform));
                let stroked =
                    tiny_skia::PathStroker::new().stroke(&shape_path, &tiny_stroke, res_scale)?;
                let rect = Rect::new(
                    f64::from(stroked.bounds().left()),
                    f64::from(stroked.bounds().top()),
                    f64::from(stroked.bounds().right()),
                    f64::from(stroked.bounds().bottom()),
                );
                let path = stroked.transform(affine_to_skia(transform))?;
                Some(ClipPath {
                    path: Some(path),
                    fill_rule: FillRule::Winding,
                    rect: transform.transform_rect_bbox(rect),
                    simple_rect: None,
                    stroke_source: Some((
                        shape_path.transform(affine_to_skia(transform))?,
                        tiny_stroke,
                    )),
                })
            }
        }
    }

    pub(super) fn clip_path_for_geometry(
        &self,
        shape: imaging::GeometryRef<'_>,
        transform: Affine,
        fill_rule: FillRule,
    ) -> Option<ClipPath> {
        let origin = self.current_layer().origin;
        let transform = Affine::translate((-origin.x, -origin.y)) * transform;
        let bounds = match shape {
            imaging::GeometryRef::Rect(rect) => rect.bounding_box(),
            imaging::GeometryRef::RoundedRect(rect) => rect.bounding_box(),
            imaging::GeometryRef::Path(path) => path.bounding_box(),
            imaging::GeometryRef::OwnedPath(ref path) => path.bounding_box(),
        };
        if bounds.is_zero_area() {
            return None;
        }
        let path = match shape {
            imaging::GeometryRef::Rect(rect) => shape_to_path(&rect)?,
            imaging::GeometryRef::RoundedRect(rect) => shape_to_path(&rect)?,
            imaging::GeometryRef::Path(path) => path_to_tiny_skia_path(path)?,
            imaging::GeometryRef::OwnedPath(ref path) => path_to_tiny_skia_path(path)?,
        }
        .transform(affine_to_skia(transform))?;
        let simple_rect = match shape {
            imaging::GeometryRef::Rect(rect) => transformed_axis_aligned_rect(&rect, transform),
            imaging::GeometryRef::RoundedRect(_) => None,
            imaging::GeometryRef::Path(_) => None,
            imaging::GeometryRef::OwnedPath(_) => None,
        };

        Some(ClipPath {
            path: Some(path),
            fill_rule,
            rect: transform.transform_rect_bbox(bounds),
            simple_rect,
            stroke_source: None,
        })
    }

    pub(super) fn clear_root_layer(&mut self) {
        let first_layer = &mut self.layers[0];
        first_layer.pixmap.fill(tiny_skia::Color::TRANSPARENT);
        first_layer.base_clip = None;
        first_layer.inherited_clips.clear();
        first_layer.clip_stack.clear();
        first_layer.clip = None;
        first_layer.simple_clip = None;
        first_layer.draw_bounds = None;
        first_layer.transform = Affine::IDENTITY;
        first_layer.mask.clear();
        first_layer.mask_valid = false;
        first_layer.group_mask = None;
        first_layer.filters.clear();
        first_layer.deferred_group_clip = None;
    }

    pub(super) fn current_layer_mut(&mut self) -> &mut Layer<'target> {
        self.layers
            .last_mut()
            .expect("TinySkiaRender always has a root layer")
    }

    pub(super) fn current_layer(&self) -> &Layer<'target> {
        self.layers
            .last()
            .expect("TinySkiaRender always has a root layer")
    }

    pub(super) fn new_composite_child_layer(
        &mut self,
        composite: Composite,
        transform: Affine,
    ) -> Option<Layer<'static>> {
        let width = self.layers[0].pixmap.width();
        let height = self.layers[0].pixmap.height();
        let inherited_clips = {
            let layer = self.current_layer_mut();
            layer.effective_clips()
        };
        let omitted_non_simple = inherited_clips
            .iter()
            .any(|clip| clip.simple_rect.is_none());
        let applied_inherited_clips = Self::simple_inherited_clips(&inherited_clips);

        let mut child = Layer::new_root(width, height).ok()?;
        child.blend_mode = composite.blend;
        child.alpha = composite.alpha;
        child.transform = transform;
        child.inherited_clips = applied_inherited_clips;
        child.rebuild_clip_mask();
        child.clip_applied_in_content = !omitted_non_simple;
        Some(child)
    }
}
pub(super) fn rasterize_scene_pixmap(
    scene: &Scene,
    width: u32,
    height: u32,
    transform: Affine,
) -> Result<Pixmap> {
    let mut renderer = TinySkiaRenderer::new();
    let mut render = renderer.begin(width, height)?;
    imaging::record::replay_transformed(scene, &mut render, transform);
    if let Some(error) = render.error {
        return Err(error);
    }
    let layer = render
        .layers
        .into_iter()
        .next()
        .ok_or(Error::Internal("missing root layer"))?;
    match layer.pixmap {
        LayerPixmap::Owned(pixmap) => Ok(pixmap),
        LayerPixmap::Borrowed(_) => Err(Error::Internal("expected owned pixmap")),
    }
}

fn rasterize_scene_mask(scene: &Scene, bounds: IntRect, transform: Affine) -> Result<Pixmap> {
    let width = bounds.width();
    let height = bounds.height();
    let origin = Affine::translate((-f64::from(bounds.x()), -f64::from(bounds.y())));
    rasterize_scene_pixmap(scene, width, height, origin * transform)
}

pub(super) fn clone_pixmap_region(pixmap: PixmapRef<'_>, bounds: IntRect) -> Option<Pixmap> {
    pixmap.clone_rect(bounds)
}

pub(super) fn apply_alpha_mask_from_pixmap(target: &mut Pixmap, mask_source: PixmapRef<'_>) {
    let mask = Mask::from_pixmap(mask_source, MaskType::Alpha);
    target.apply_mask(&mask);
}

fn coverage_from_mask_pixmap(pixmap: &Pixmap, mode: MaskMode) -> Arc<[u8]> {
    let (pixels, _) = pixmap.data().as_chunks::<4>();
    match mode {
        MaskMode::Alpha => pixels.iter().map(|px| px[3]).collect::<Vec<_>>().into(),
        MaskMode::Luminance {
            color_space: MaskColorSpace::Srgb,
        } => pixels
            .iter()
            .map(|px| {
                let coverage =
                    (u16::from(px[0]) * 54 + u16::from(px[1]) * 183 + u16::from(px[2]) * 19 + 127)
                        / 255;
                u8::try_from(coverage.min(u16::from(u8::MAX)))
                    .expect("luminance coverage must fit in u8")
            })
            .collect::<Vec<_>>()
            .into(),
        MaskMode::Luminance {
            color_space: MaskColorSpace::LinearSrgb,
        } => pixels
            .iter()
            .map(|pixel| {
                let color =
                    peniko::color::PremulColor::new(pixel.map(|value| f32::from(value) / 255.0));
                let coverage = MaskColorSpace::LinearSrgb.coverage(color);
                peniko::Color::TRANSPARENT.with_alpha(coverage).to_rgba8().a
            })
            .collect::<Vec<_>>()
            .into(),
    }
}

fn group_mask_bounds(layer: &Layer<'_>) -> Option<IntRect> {
    let mut bounds = layer.draw_bounds?;
    if let Some(clip) = layer.clip_in_root() {
        bounds = bounds.intersect(clip);
    }
    let surface_bounds = Rect::from_origin_size(
        layer.origin,
        Size::new(
            f64::from(layer.pixmap.width()),
            f64::from(layer.pixmap.height()),
        ),
    );
    bounds = bounds.intersect(surface_bounds);
    if bounds.is_zero_area() {
        return None;
    }
    rect_to_int_rect(bounds)
}

fn apply_group_mask_to_pixmap(target: &mut Pixmap, group_mask: &GroupMask) {
    let mask_source = group_mask.coverage.as_ref();
    let target_width = usize::try_from(target.width()).expect("pixmap width must fit in usize");
    let target_bytes = target.data_mut();
    let mask_width =
        usize::try_from(group_mask.bounds.width()).expect("bounds width must fit in usize");
    let width = usize::try_from(group_mask.bounds.width()).expect("bounds width must fit in usize");
    let height =
        usize::try_from(group_mask.bounds.height()).expect("bounds height must fit in usize");
    let origin_x = usize::try_from(group_mask.bounds.x()).expect("bounds x must fit in usize");
    let origin_y = usize::try_from(group_mask.bounds.y()).expect("bounds y must fit in usize");

    for y in 0..height {
        let target_row = ((origin_y + y) * target_width + origin_x) * 4;
        let mask_row = y * mask_width;
        let target_row_bytes = &mut target_bytes[target_row..target_row + width * 4];
        let mask_row_bytes = &mask_source[mask_row..mask_row + width];
        let (pixels, _) = target_row_bytes.as_chunks_mut::<4>();
        for (pixel, &coverage) in pixels.iter_mut().zip(mask_row_bytes) {
            if coverage == 255 {
                continue;
            }
            pixel[0] = mul_div_255(pixel[0], coverage);
            pixel[1] = mul_div_255(pixel[1], coverage);
            pixel[2] = mul_div_255(pixel[2], coverage);
            pixel[3] = mul_div_255(pixel[3], coverage);
        }
    }
}

fn apply_group_mask(layer: &mut Layer<'_>, group_mask: &GroupMask) {
    let target = match &mut layer.pixmap {
        LayerPixmap::Owned(pixmap) => pixmap,
        LayerPixmap::Borrowed(_) => return,
    };
    let local_bounds = IntRect::from_xywh(
        group_mask.bounds.x() - round_to_i32(layer.origin.x),
        group_mask.bounds.y() - round_to_i32(layer.origin.y),
        group_mask.bounds.width(),
        group_mask.bounds.height(),
    )
    .expect("group mask local bounds must be valid");

    apply_group_mask_to_pixmap(
        target,
        &GroupMask {
            bounds: local_bounds,
            coverage: group_mask.coverage.clone(),
        },
    );
}
