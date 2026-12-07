// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use super::{SkCanvasSink, SkPictureRecorderSink};
use crate::{
    Error,
    brushes::map_blend_mode,
    caches::ImageCache,
    filters::{self, GroupFilter, save_filter_layer},
    geometry::{
        bez_to_sk_path, geometry_to_bez_path, geometry_to_sk_path, path_with_fill_rule, set_matrix,
    },
    text::SkiaFontCache,
};
use imaging::{
    ClipRef, GroupRef, MaskMode, PaintSink,
    filter::{FilterEffects, FilterEffectsRef},
    record::{self, replay_transformed},
};
use kurbo::Affine;
use skia_safe as sk;
use std::{cell::RefCell, rc::Rc};

#[derive(Debug)]
pub(super) struct StreamState {
    pub(super) tolerance: f64,
    pub(super) error: Option<Error>,
    pub(super) clip_depth: u32,
    group_stack: Vec<GroupFrame>,
}

#[derive(Debug)]
enum GroupFrame {
    Direct {
        restores: u8,
        clip: Option<record::Clip>,
    },
    Masked(Box<MaskedGroupFrame>),
}

#[derive(Debug)]
pub(super) struct MaskedGroupFrame {
    clip: Option<record::Clip>,
    filters: FilterEffects,
    filter_transform: Affine,
    composite: imaging::Composite,
    mode: MaskMode,
    transform: Affine,
    mask: record::Scene,
    pub(super) content: record::Scene,
    nested_group_depth: u32,
}

impl StreamState {
    pub(super) fn new() -> Self {
        Self {
            tolerance: 0.1,
            error: None,
            clip_depth: 0,
            group_stack: Vec::new(),
        }
    }

    pub(super) fn set_error_once(&mut self, err: Error) {
        if self.error.is_none() {
            self.error = Some(err);
        }
    }

    pub(super) fn group_depth(&self) -> usize {
        self.group_stack.len()
    }

    pub(super) fn finish(&mut self) -> Result<(), Error> {
        if let Some(err) = self.error.take() {
            return Err(err);
        }
        if self.clip_depth != 0 {
            return Err(Error::Internal("unbalanced clip stack"));
        }
        if !self.group_stack.is_empty() {
            return Err(Error::Internal("unbalanced group stack"));
        }
        Ok(())
    }
}

pub(super) fn active_masked_group_mut(state: &mut StreamState) -> Option<&mut MaskedGroupFrame> {
    match state.group_stack.last_mut() {
        Some(GroupFrame::Masked(frame)) => Some(frame.as_mut()),
        _ => None,
    }
}

fn clip_path(canvas: &sk::Canvas, state: &mut StreamState, clip: ClipRef<'_>) -> Option<sk::Path> {
    match clip {
        ClipRef::Fill {
            transform,
            shape,
            fill_rule,
        } => {
            let mut path = geometry_to_sk_path(shape, state.tolerance)?;
            set_matrix(canvas, transform);
            path = path_with_fill_rule(&path, fill_rule);
            Some(path)
        }
        ClipRef::Stroke {
            transform,
            shape,
            stroke,
        } => {
            let src = geometry_to_bez_path(shape, state.tolerance)?;
            let outline = kurbo::stroke(
                src.iter(),
                stroke,
                &kurbo::StrokeOpts::default(),
                state.tolerance,
            );
            set_matrix(canvas, transform);
            bez_to_sk_path(&outline)
        }
    }
}

fn push_group_impl(canvas: &sk::Canvas, group: GroupRef<'_>, filter: Option<GroupFilter>) -> u8 {
    let mut paint = sk::Paint::default();
    paint.set_blend_mode(map_blend_mode(&group.composite.blend));
    paint.set_alpha_f(group.composite.alpha.clamp(0.0, 1.0));
    set_matrix(canvas, Affine::IDENTITY);
    canvas.save_layer(&sk::canvas::SaveLayerRec::default().paint(&paint));
    let mut restores = 1_u8;
    if let Some(filter) = filter {
        save_filter_layer(canvas, &filter);
        restores += 1;
    }

    restores
}

fn apply_isolated_clip(canvas: &sk::Canvas, state: &mut StreamState, clip: ClipRef<'_>) {
    let Some(path) = clip_path(canvas, state, clip) else {
        return;
    };
    // A full isolated source clears the destination outside the clip path as well.
    let transform = canvas.local_to_device();
    set_matrix(canvas, Affine::IDENTITY);
    let mut mask_paint = sk::Paint::default();
    mask_paint.set_blend_mode(sk::BlendMode::DstIn);
    canvas.save_layer(&sk::canvas::SaveLayerRec::default().paint(&mask_paint));
    canvas.set_matrix(&transform);
    let mut paint = sk::Paint::default();
    paint.set_anti_alias(true);
    paint.set_color(sk::Color::WHITE);
    canvas.draw_path(&path, &paint);
    canvas.restore();
}

fn replay_scene_into_canvas(
    canvas: &sk::Canvas,
    state: &mut StreamState,
    image_cache: Option<&Rc<RefCell<ImageCache>>>,
    font_cache: Option<&SkiaFontCache>,
    scene: &record::Scene,
    transform: Affine,
) -> bool {
    let mut sink = match font_cache {
        Some(font_cache) => {
            SkCanvasSink::new_with_caches(canvas, image_cache.cloned(), font_cache.clone())
        }
        None => SkCanvasSink::new(canvas),
    };
    sink.set_tolerance(state.tolerance);
    replay_transformed(scene, &mut sink, transform);
    if let Err(err) = sink.finish() {
        state.set_error_once(err);
        return false;
    }
    true
}

fn build_group_filter(
    effects: FilterEffectsRef<'_>,
    transform: Affine,
    tolerance: f64,
    image_cache: Option<&Rc<RefCell<ImageCache>>>,
    font_cache: Option<&SkiaFontCache>,
) -> Result<Option<GroupFilter>, Error> {
    filters::build_group_filter(effects, transform, &mut |scene, bounds| {
        let mut recorder = SkPictureRecorderSink::new_with_options(
            bounds,
            false,
            image_cache.cloned(),
            font_cache.cloned(),
        );
        recorder.set_tolerance(tolerance);
        record::replay(scene, &mut recorder);
        recorder.finish_picture()
    })
}

fn draw_masked_group(
    canvas: &sk::Canvas,
    state: &mut StreamState,
    masked: MaskedGroupFrame,
    image_cache: Option<&Rc<RefCell<ImageCache>>>,
    font_cache: Option<&SkiaFontCache>,
) {
    let mut paint = sk::Paint::default();
    paint.set_anti_alias(true);
    paint.set_blend_mode(map_blend_mode(&masked.composite.blend));
    paint.set_alpha_f(masked.composite.alpha.clamp(0.0, 1.0));
    let filter = match build_group_filter(
        masked.filters.as_ref(),
        masked.filter_transform,
        state.tolerance,
        image_cache,
        font_cache,
    ) {
        Ok(filter) => filter,
        Err(err) => {
            state.set_error_once(err);
            return;
        }
    };

    set_matrix(canvas, Affine::IDENTITY);
    let bounds = canvas.local_clip_bounds();
    let mut content_layer = sk::canvas::SaveLayerRec::default();
    if let Some(bounds) = bounds.as_ref() {
        content_layer = content_layer.bounds(bounds);
    }
    content_layer = content_layer.paint(&paint);
    canvas.save_layer(&content_layer);

    // Filter the content before it is modulated by the fully rendered mask.
    if let Some(filter) = filter.as_ref() {
        save_filter_layer(canvas, filter);
    }

    if !replay_scene_into_canvas(
        canvas,
        state,
        image_cache,
        font_cache,
        &masked.content,
        Affine::IDENTITY,
    ) {
        if filter.is_some() {
            canvas.restore();
        }
        canvas.restore();
        return;
    }
    if filter.is_some() {
        canvas.restore();
    }

    set_matrix(canvas, Affine::IDENTITY);
    let mut mask_paint = sk::Paint::default();
    mask_paint.set_anti_alias(true);
    mask_paint.set_blend_mode(sk::BlendMode::DstIn);
    if masked.mode == MaskMode::Luminance {
        mask_paint.set_color_filter(sk::ColorFilter::luma());
    }
    let mut mask_layer = sk::canvas::SaveLayerRec::default();
    if let Some(bounds) = bounds.as_ref() {
        mask_layer = mask_layer.bounds(bounds);
    }
    mask_layer = mask_layer.paint(&mask_paint);
    canvas.save_layer(&mask_layer);

    if !replay_scene_into_canvas(
        canvas,
        state,
        image_cache,
        font_cache,
        &masked.mask,
        masked.transform,
    ) {
        canvas.restore();
        canvas.restore();
        return;
    }

    canvas.restore();
    if let Some(clip) = masked.clip.as_ref() {
        apply_isolated_clip(canvas, state, clip.as_ref());
    }
    canvas.restore();
}

pub(super) fn paint_sink_push_clip(
    canvas: &sk::Canvas,
    state: &mut StreamState,
    clip: ClipRef<'_>,
) {
    if state.error.is_some() {
        return;
    }
    if let Some(frame) = active_masked_group_mut(state) {
        PaintSink::push_clip(&mut frame.content, clip);
        return;
    }
    let Some(path) = clip_path(canvas, state, clip) else {
        return;
    };
    canvas.save();
    canvas.clip_path(&path, None, true);
    state.clip_depth += 1;
}

pub(super) fn paint_sink_pop_clip(canvas: &sk::Canvas, state: &mut StreamState) {
    if state.error.is_some() {
        return;
    }
    if let Some(frame) = active_masked_group_mut(state) {
        frame.content.pop_clip();
        return;
    }
    if state.clip_depth == 0 {
        state.set_error_once(Error::Internal("pop_clip underflow"));
        return;
    }
    canvas.restore();
    state.clip_depth -= 1;
}

pub(super) fn paint_sink_push_group(
    canvas: &sk::Canvas,
    state: &mut StreamState,
    image_cache: Option<&Rc<RefCell<ImageCache>>>,
    font_cache: Option<&SkiaFontCache>,
    group: GroupRef<'_>,
) {
    if state.error.is_some() {
        return;
    }
    if let Some(frame) = active_masked_group_mut(state) {
        PaintSink::push_group(&mut frame.content, group);
        frame.nested_group_depth += 1;
        return;
    }
    if let Some(mask) = group.mask {
        state
            .group_stack
            .push(GroupFrame::Masked(Box::new(MaskedGroupFrame {
                clip: group.clip.map(ClipRef::to_owned),
                filters: group.filters.to_owned(),
                filter_transform: group.filter_transform,
                composite: group.composite,
                mode: mask.mask.mode,
                transform: mask.transform,
                mask: mask.mask.scene.clone(),
                content: record::Scene::new(),
                nested_group_depth: 0,
            })));
        return;
    }
    let filter = match build_group_filter(
        group.filters,
        group.filter_transform,
        state.tolerance,
        image_cache,
        font_cache,
    ) {
        Ok(filter) => filter,
        Err(err) => {
            state.set_error_once(err);
            return;
        }
    };
    let clip = group.clip.as_ref().map(|clip| clip.clone().to_owned());
    let restores = push_group_impl(canvas, group, filter);
    state
        .group_stack
        .push(GroupFrame::Direct { restores, clip });
}

pub(super) fn paint_sink_pop_group(
    canvas: &sk::Canvas,
    state: &mut StreamState,
    image_cache: Option<&Rc<RefCell<ImageCache>>>,
    font_cache: Option<&SkiaFontCache>,
) {
    if state.error.is_some() {
        return;
    }
    let Some(frame) = state.group_stack.pop() else {
        state.set_error_once(Error::Internal("pop_group underflow"));
        return;
    };
    match frame {
        GroupFrame::Direct { restores, clip } => {
            for _ in 1..restores {
                canvas.restore();
            }
            if let Some(clip) = clip.as_ref() {
                apply_isolated_clip(canvas, state, clip.as_ref());
            }
            canvas.restore();
        }
        GroupFrame::Masked(mut frame) => {
            if frame.nested_group_depth != 0 {
                frame.content.pop_group();
                frame.nested_group_depth -= 1;
                state.group_stack.push(GroupFrame::Masked(frame));
                return;
            }
            draw_masked_group(canvas, state, *frame, image_cache, font_cache);
        }
    }
}
